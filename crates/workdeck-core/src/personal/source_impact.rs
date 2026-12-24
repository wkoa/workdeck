//! Metadata-only impact preview. The existing workspace snapshot is not an
//! independent revocation watermark; no current body/reference resolution is
//! authorized here, even if this snapshot still has the note.
use super::*;
use workgraph_schema::{
    provenance::ScopedReference,
    revocation_graph::{Audit, Change, Invalidated, JournalEntry, JournalHead, RevocationGraph},
    EntityKind, EntityRef,
};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NoteStatus {
    Present,
    Withdrawn,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SourceStatus {
    PresentUnverified,
    Superseded,
    Withdrawn,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RoundSourceImpact {
    pub round_id: Uuid,
    pub source_revision: u64,
    pub current_source_state: SourceStatus,
    pub historical_attestations: usize,
}
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SourceImpact {
    pub read_only: bool,
    pub action_taken: bool,
    pub evidence_kind: &'static str,
    pub trust_state: &'static str,
    pub can_resolve: bool,
    pub note_id: Uuid,
    pub observed_note_status: NoteStatus,
    pub current_revision: Option<u64>,
    pub observed_at_revision: u64,
    pub withdrawal_revision: Option<u64>,
    pub affected_active_rules: usize,
    pub pending_candidate_affected: bool,
    pub rounds: Vec<RoundSourceImpact>,
}
impl Desk {
    pub fn source_impact(&self, owner: &str, id: Uuid) -> Result<SourceImpact> {
        if !self
            .events
            .iter()
            .any(|e| e.target == id && e.action == "personal.inbox.capture")
        {
            return Err(absent());
        }
        let present = self.inbox.notes.iter().any(|n| n.id == id);
        let withdrawal_revision = self
            .events
            .iter()
            .rev()
            .find(|e| e.target == id && e.action == "personal.inbox.forget")
            .map(|e| e.revision);
        let current_revision = if present {
            Some(self.note_origin(owner, id)?.revision)
        } else {
            if withdrawal_revision.is_none() {
                return Err(absent());
            }
            None
        };
        let first = self
            .inbox
            .rules
            .iter()
            .position(|r| r.evidence.contains(&id));
        let affected_active_rules = first.map_or(0, |i| self.inbox.rules.len() - i);
        let pending_candidate_affected = self.inbox.pending.as_ref().is_some_and(|p| {
            p.seed == id
                || first.is_some()
                || self.inbox.notes.iter().any(|n| {
                    n.id == id && n.learn && n.label.is_some() && n.project_id == p.project_id
                })
        });
        let rounds = self
            .rounds
            .iter()
            .filter_map(|r| {
                let c = r.contract.as_ref()?;
                let source = c.expectation.as_ref()?.source_note.as_ref()?;
                if source.entity.kind != EntityKind::Note
                    || source.scope != owner
                    || source.entity.id != id.to_string()
                {
                    return None;
                }
                Some(RoundSourceImpact {
                    round_id: r.id,
                    source_revision: source.revision,
                    current_source_state: if !present {
                        SourceStatus::Withdrawn
                    } else if current_revision != Some(source.revision) {
                        SourceStatus::Superseded
                    } else {
                        SourceStatus::PresentUnverified
                    },
                    historical_attestations: c.attestations.len(),
                })
            })
            .collect();
        Ok(SourceImpact {
            read_only: true,
            action_taken: false,
            evidence_kind: "workspace_records",
            trust_state: "independent_head_unavailable",
            can_resolve: false,
            note_id: id,
            observed_note_status: if present {
                NoteStatus::Present
            } else {
                NoteStatus::Withdrawn
            },
            current_revision,
            observed_at_revision: self.revision,
            withdrawal_revision,
            affected_active_rules,
            pending_candidate_affected,
            rounds,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct FixtureImpact {
    pub read_only: bool,
    pub action_taken: bool,
    pub evidence_kind: &'static str,
    pub trust_state: &'static str,
    /// This preview doesn't expose or materialize any body.
    pub can_resolve: bool,
    pub before: Vec<Audit>,
    pub affected: Vec<ScopedReference>,
    pub after: Vec<Audit>,
    pub missing_log_rejected: bool,
    pub rolled_back_log_rejected: bool,
    pub withdrawn_body_blocked: bool,
}
pub fn fixture_source_impact() -> Result<FixtureImpact> {
    // Independent synthetic scenario, not a real workspace journal.
    let scope = "synthetic-scope";
    let reference = |kind, id: &str, revision| -> Result<ScopedReference> {
        Ok(ScopedReference {
            entity: EntityRef::new(kind, id)?,
            scope: scope.into(),
            revision,
            deleted: false,
        })
    };
    let source = reference(EntityKind::Note, "source", 1)?;
    let derived = reference(EntityKind::Document, "summary", 2)?;
    let artifact = reference(EntityKind::Artifact, "delivery", 3)?;
    let outside = reference(EntityKind::Note, "independent", 4)?;
    let refs = [
        source.clone(),
        derived.clone(),
        artifact.clone(),
        outside.clone(),
    ];
    let initial = vec![
        JournalEntry {
            generation: 1,
            sequence: 1,
            action: Change::Register {
                reference: source.clone(),
                derives_from: vec![],
                replaces: None,
            },
        },
        JournalEntry {
            generation: 1,
            sequence: 2,
            action: Change::Register {
                reference: derived.clone(),
                derives_from: vec![source.clone()],
                replaces: None,
            },
        },
        JournalEntry {
            generation: 1,
            sequence: 3,
            action: Change::Register {
                reference: artifact.clone(),
                derives_from: vec![derived.clone()],
                replaces: None,
            },
        },
        JournalEntry {
            generation: 1,
            sequence: 4,
            action: Change::Register {
                reference: outside,
                derives_from: vec![],
                replaces: None,
            },
        },
    ];
    let head = JournalHead {
        scope: scope.into(),
        generation: 1,
        sequence: 4,
    };
    // This is a fixed synthetic expected journal, not a production proof oracle.
    let graph = RevocationGraph::restore(&head, Some(&initial), |entry| {
        initial.get(entry.sequence as usize - 1) == Some(entry)
    })
    .map_err(|_| invalid("invalid fixture journal"))?;
    let inspect = |r: &ScopedReference| refs.contains(r);
    let before = refs
        .iter()
        .map(|r| graph.audit(&head, r, inspect).ok_or_else(absent))
        .collect::<Result<Vec<_>>>()?;
    let affected = graph
        .withdrawal_preview(&head, &source, inspect)
        .ok_or_else(absent)?;
    let mut withdrawn = initial.clone();
    withdrawn.push(JournalEntry {
        generation: 1,
        sequence: 5,
        action: Change::Invalidate {
            reference: source.clone(),
            reason: Invalidated::Withdrawn,
        },
    });
    let latest = JournalHead {
        sequence: 5,
        ..head.clone()
    };
    let after_graph = RevocationGraph::restore(&latest, Some(&withdrawn), |entry| {
        withdrawn.get(entry.sequence as usize - 1) == Some(entry)
    })
    .map_err(|_| invalid("invalid fixture withdrawal"))?;
    let after = refs
        .iter()
        .map(|r| after_graph.audit(&latest, r, inspect).ok_or_else(absent))
        .collect::<Result<Vec<_>>>()?;
    let mut body_called = false;
    let body = after_graph.resolve_current::<()>(&latest, &artifact, inspect, |_| {
        body_called = true;
        None
    });
    Ok(FixtureImpact {
        read_only: true,
        action_taken: false,
        evidence_kind: "synthetic_fixture_only",
        trust_state: "synthetic_fixture",
        can_resolve: false,
        before,
        affected,
        after,
        missing_log_rejected: RevocationGraph::restore(&latest, None, |_| false).is_err(),
        rolled_back_log_rejected: RevocationGraph::restore(&latest, Some(&initial), |entry| {
            initial.get(entry.sequence as usize - 1) == Some(entry)
        })
        .is_err(),
        withdrawn_body_blocked: body.is_none() && !body_called,
    })
}
