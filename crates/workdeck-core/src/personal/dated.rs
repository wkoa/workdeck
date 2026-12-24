//! Read-only date projection for exactly the selected internal attestation
//! obligations. Only explicit dates and the host's already recorded events are
//! used. No wall clock, timer, calendar or external delivery semantics.
use super::*;
use chrono::{DateTime, SecondsFormat, Utc};
use dated::{
    Claim, Deadline, EventInterval, EvidenceEvent, FrozenExpectation, RecordRef, Scope, SourceRef,
};
use waybook_eval::dated_expectations as dated;

pub(super) fn normalize_deadline(value: Option<String>) -> Result<Option<String>> {
    let Some(value) = value else {
        return Ok(None);
    };
    field(&value, 80)?;
    let frozen = FrozenExpectation {
        scope: Scope {
            workspace: "local-validation".into(),
            contract_id: "contract".into(),
            contract_revision: 1,
            obligation_id: "obligation".into(),
        },
        deadline: Deadline::At { rfc3339: value },
        evidence_type: "internal_attestation".into(),
        allowed_sources: BTreeSet::from([SourceRef {
            id: "ledger".into(),
            revision: 1,
        }]),
    };
    dated::evaluate(&frozen, "2000-01-01T00:00:00Z", &[])
        .deadline_utc
        .map(Some)
        .ok_or_else(|| invalid("deadline requires an explicit RFC3339 date and UTC offset"))
}
fn instant(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DatedItem {
    pub task_id: Uuid,
    pub title: String,
    pub report: dated::Report,
}
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DatedPreview {
    pub read_only: bool,
    pub action_taken: bool,
    pub trust_state: &'static str,
    pub round_id: Uuid,
    pub opened_at: String,
    pub as_of_utc: Option<String>,
    pub last_recorded_at: String,
    pub deadline_utc: Option<String>,
    pub as_of_before_approval: bool,
    pub as_of_after_last_record: bool,
    pub items: Vec<DatedItem>,
}
struct EvidenceBuilder {
    scope: Scope,
    source: SourceRef,
    rows: Vec<EvidenceEvent>,
    pending: Option<RecordRef>,
}
impl EvidenceBuilder {
    fn event(&mut self, event: &Event, kind: &str, claim: Claim, occurrence: bool) -> RecordRef {
        let reference = RecordRef {
            source: self.source.clone(),
            id: format!("event-{}-{kind}", event.revision),
            revision: event.revision,
        };
        let recorded_at = instant(event.at);
        let occurred = occurrence.then(|| EventInterval {
            earliest: recorded_at.clone(),
            latest: recorded_at.clone(),
        });
        self.rows.push(EvidenceEvent {
            scope: self.scope.clone(),
            record: reference.clone(),
            evidence_type: "internal_owner_attestation".into(),
            recorded_at,
            occurred,
            claim,
        });
        reference
    }
    fn retire_pending(&mut self, event: &Event) {
        if let Some(target) = self.pending.take() {
            self.event(event, "retire-pending", Claim::Withdraw { target }, true);
        }
    }
}
impl Desk {
    pub fn dated_preview(&self, owner: &str, id: Uuid, as_of: &str) -> Result<DatedPreview> {
        if as_of.len() > 80 {
            return Err(invalid("invalid as_of text"));
        }
        let r = self.rounds.iter().find(|r| r.id == id).ok_or_else(absent)?;
        let c = r
            .contract
            .as_ref()
            .filter(|c| c.owner == owner)
            .ok_or_else(absent)?;
        let inventory = c
            .expectation
            .as_ref()
            .ok_or_else(|| conflict("no independent accounted contract"))?;
        let project = self.business().ok_or_else(absent)?;
        let opened = self
            .events
            .get(r.opened as usize - 1)
            .ok_or_else(absent)?
            .at;
        let last = self.events.iter().map(|e| e.at).max().ok_or_else(absent)?;
        let until = r.closed.as_ref().map_or(self.revision, |v| v.revision);
        let events = self
            .events
            .get(r.opened as usize..until as usize)
            .ok_or_else(absent)?;
        let deadline = inventory
            .deadline
            .as_ref()
            .map_or(Deadline::NoDeadline, |d| Deadline::At {
                rfc3339: d.clone(),
            });
        let source = SourceRef {
            id: "owner-attestation-journal".into(),
            revision: r.opened,
        };
        let mut items = Vec::new();
        let mut as_of_utc = None;
        for f in &c.frozen {
            let task = project
                .tasks
                .iter()
                .find(|t| t.id == f.task_id)
                .ok_or_else(absent)?;
            let scope = Scope {
                workspace: owner.into(),
                contract_id: r.id.to_string(),
                contract_revision: r.opened,
                obligation_id: f.task_id.to_string(),
            };
            let mut builder = EvidenceBuilder {
                scope: scope.clone(),
                source: source.clone(),
                rows: vec![],
                pending: None,
            };
            for e in events {
                let is_run = task.runs.iter().any(|run| run.id == e.target);
                if is_run && e.action == "personal.run.start" {
                    builder.retire_pending(e);
                    builder.pending =
                        Some(builder.event(e, "pending", Claim::PendingVerification, false));
                } else if is_run && e.action == "personal.review.return"
                    || e.action == "personal.run.cancel" && e.target == task.id
                    || e.action == "personal.round.close" && e.target == r.id
                {
                    builder.retire_pending(e);
                } else if is_run
                    && e.action == "personal.round.verify"
                    && c.attestations.iter().any(|a| {
                        a.task_id == f.task_id && a.run_id == e.target && a.revision == e.revision
                    })
                {
                    builder.retire_pending(e);
                    // An internal confirmation actually recorded by the
                    // service at this event, not external completion data.
                    builder.event(e, "owner-confirmed", Claim::Completion, true);
                }
            }
            let frozen = FrozenExpectation {
                scope,
                deadline: deadline.clone(),
                evidence_type: "internal_owner_attestation".into(),
                allowed_sources: BTreeSet::from([source.clone()]),
            };
            let report = dated::evaluate(&frozen, as_of, &builder.rows);
            as_of_utc = report.as_of_utc.clone();
            items.push(DatedItem {
                task_id: f.task_id,
                title: f.brief.title.clone(),
                report,
            });
        }
        let cutoff = as_of_utc
            .as_ref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.with_timezone(&Utc));
        let as_of_before_approval = cutoff.is_some_and(|d| d < opened);
        let as_of_after_last_record = cutoff.is_some_and(|d| d > last);
        if as_of_before_approval {
            items.clear();
        }
        Ok(DatedPreview {
            read_only: true,
            action_taken: false,
            trust_state: "loaded_workspace_records_only",
            round_id: id,
            opened_at: instant(opened),
            as_of_utc,
            last_recorded_at: instant(last),
            deadline_utc: inventory.deadline.clone(),
            as_of_before_approval,
            as_of_after_last_record,
            items,
        })
    }
}
