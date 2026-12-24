//! An independent inventory of already-registered work within the OPC scope.
//! A task not chosen for this round remains visible; no claims about unknown
//! real-world work or later additions are made.
use super::*;
use workgraph_schema::{provenance::ScopedReference, EntityKind};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExpectedTask {
    pub task_id: Uuid,
    pub title: String,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Cutoff {
    RoundClose,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Expectation {
    pub project_id: Uuid,
    pub baseline_revision: u64,
    pub source_note: Option<ScopedReference>,
    pub expected: Vec<ExpectedTask>,
    pub cutoff: Cutoff,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<String>,
}
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExpectationStatus {
    Omitted,
    Pending,
    Attested,
    Cancelled,
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct ExpectedOutcome {
    pub task_id: Uuid,
    pub title: String,
    pub status: ExpectationStatus,
    pub selected: bool,
    pub ordinary_acceptance: bool,
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct LaterTask {
    pub task_id: Uuid,
    pub registered_revision: u64,
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct ExpectationReport {
    pub cutoff_revision: Option<u64>,
    pub items: Vec<ExpectedOutcome>,
    pub outside_frozen_scope: Vec<LaterTask>,
}

impl Desk {
    pub(super) fn freeze_expectation(
        &self,
        owner: &str,
        source: Option<Uuid>,
        deadline: Option<String>,
    ) -> Result<Expectation> {
        let project = self.business().ok_or_else(absent)?;
        let source_note = source
            .map(|id| {
                if !self
                    .inbox
                    .notes
                    .iter()
                    .any(|n| n.id == id && n.project_id == Some(project.id))
                {
                    return Err(absent());
                }
                self.note_origin(owner, id)
            })
            .transpose()?;
        let expected = project
            .tasks
            .iter()
            .filter(|t| !t.cancelled && t.status != TaskStatus::Done)
            .map(|t| ExpectedTask {
                task_id: t.id,
                title: t.brief.title.clone(),
            })
            .collect();
        Ok(Expectation {
            project_id: project.id,
            baseline_revision: self.revision,
            source_note,
            expected,
            cutoff: Cutoff::RoundClose,
            deadline: dated::normalize_deadline(deadline)?,
        })
    }
    fn inventory_before(&self, p: &Project, rev: u64) -> Result<Vec<Uuid>> {
        let events = self
            .events
            .get(..rev as usize)
            .ok_or_else(|| invalid("invalid inventory cutoff"))?;
        let task_ids: BTreeSet<_> = p.tasks.iter().map(|t| t.id).collect();
        let runs: BTreeMap<_, _> = p
            .tasks
            .iter()
            .flat_map(|t| t.runs.iter().map(move |r| (r.id, t.id)))
            .collect();
        let mut created = BTreeSet::new();
        let mut terminal = BTreeSet::new();
        for e in events {
            match e.action.as_str() {
                "personal.delegation.plan" if task_ids.contains(&e.target) => {
                    created.insert(e.target);
                }
                "personal.run.cancel" if task_ids.contains(&e.target) => {
                    terminal.insert(e.target);
                }
                "personal.review.accept" | "personal.round.verify" => {
                    if let Some(id) = runs.get(&e.target) {
                        terminal.insert(*id);
                    }
                }
                _ => {}
            }
        }
        Ok(p.tasks
            .iter()
            .filter_map(|t| (created.contains(&t.id) && !terminal.contains(&t.id)).then_some(t.id))
            .collect())
    }
    pub(super) fn validate_expectation(
        &self,
        round: &Round,
        owner: &str,
        e: &Expectation,
    ) -> Result<()> {
        let project = self.business().ok_or_else(absent)?;
        if e.project_id != project.id
            || e.baseline_revision.checked_add(1) != Some(round.opened)
            || e.expected
                .iter()
                .map(|x| x.task_id)
                .ne(self.inventory_before(project, e.baseline_revision)?)
            || round
                .tasks
                .iter()
                .any(|id| !e.expected.iter().any(|x| x.task_id == *id))
        {
            return Err(invalid("invalid frozen expected inventory"));
        }
        if dated::normalize_deadline(e.deadline.clone())? != e.deadline {
            return Err(invalid("invalid frozen deadline"));
        }
        for item in &e.expected {
            field(&item.title, 140)?;
        }
        if let Some(r) = &e.source_note {
            if !r.valid()
                || r.deleted
                || r.scope != owner
                || r.entity.kind != EntityKind::Note
                || r.revision > e.baseline_revision
            {
                return Err(invalid("invalid goal source version"));
            }
            let id = Uuid::parse_str(&r.entity.id)
                .map_err(|_| invalid("invalid goal source identifier"))?;
            let before = self
                .events
                .get(..e.baseline_revision as usize)
                .ok_or_else(absent)?;
            let first = before
                .iter()
                .any(|event| event.target == id && event.action == "personal.inbox.capture");
            let last = before.iter().rev().find(|event| {
                event.target == id
                    && matches!(
                        event.action.as_str(),
                        "personal.inbox.capture"
                            | "personal.inbox.label"
                            | "personal.inbox.resolve"
                            | "personal.inbox.forget"
                    )
            });
            if !first
                || last.is_none_or(|event| {
                    event.revision != r.revision || event.action == "personal.inbox.forget"
                })
                || self
                    .inbox
                    .notes
                    .iter()
                    .find(|n| n.id == id)
                    .is_some_and(|n| n.project_id != Some(project.id))
            {
                return Err(invalid("inconsistent goal source history"));
            }
        }
        Ok(())
    }
    pub fn expectations(&self) -> Result<BTreeMap<Uuid, ExpectationReport>> {
        self.rounds
            .iter()
            .filter_map(|r| {
                r.contract
                    .as_ref()
                    .and_then(|c| c.expectation.as_ref().map(|e| (r, c, e)))
            })
            .map(|(r, c, e)| {
                let till = r.closed.as_ref().map_or(self.revision, |v| v.revision);
                let events = self
                    .events
                    .get(r.opened as usize..till as usize)
                    .ok_or_else(|| invalid("invalid expectation cutoff"))?;
                let cancelled: BTreeSet<_> = events
                    .iter()
                    .filter(|event| event.action == "personal.run.cancel")
                    .map(|event| event.target)
                    .collect();
                let project = self.business().ok_or_else(absent)?;
                let runs: BTreeMap<_, _> = project
                    .tasks
                    .iter()
                    .flat_map(|t| t.runs.iter().map(move |run| (run.id, t.id)))
                    .collect();
                let ordinary: BTreeSet<_> = events
                    .iter()
                    .filter(|event| event.action == "personal.review.accept")
                    .filter_map(|event| runs.get(&event.target).copied())
                    .collect();
                let outside_frozen_scope = events
                    .iter()
                    .filter(|event| {
                        event.action == "personal.delegation.plan"
                            && project.tasks.iter().any(|task| task.id == event.target)
                    })
                    .map(|event| LaterTask {
                        task_id: event.target,
                        registered_revision: event.revision,
                    })
                    .collect();
                let items = e
                    .expected
                    .iter()
                    .map(|x| {
                        let selected = r.tasks.contains(&x.task_id);
                        let status = if cancelled.contains(&x.task_id) {
                            ExpectationStatus::Cancelled
                        } else if !selected {
                            ExpectationStatus::Omitted
                        } else if c.attestations.iter().any(|a| a.task_id == x.task_id) {
                            ExpectationStatus::Attested
                        } else {
                            ExpectationStatus::Pending
                        };
                        ExpectedOutcome {
                            task_id: x.task_id,
                            title: x.title.clone(),
                            status,
                            selected,
                            ordinary_acceptance: ordinary.contains(&x.task_id),
                        }
                    })
                    .collect();
                Ok((
                    r.id,
                    ExpectationReport {
                        cutoff_revision: r.closed.as_ref().map(|v| v.revision),
                        items,
                        outside_frozen_scope,
                    },
                ))
            })
            .collect()
    }
}
