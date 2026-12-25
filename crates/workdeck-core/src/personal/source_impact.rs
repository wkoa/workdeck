//! Metadata-only impact preview. Without a detached authority anchor, the
//! workspace snapshot is not an independent revocation watermark and no current
//! body/reference resolution is authorized. With a verified detached
//! [`crate::authority::AuthorityAnchorManager`], [`Desk::source_impact_with_anchor`]
//! checks anti-rollback and the live `RevocationGraph`.
use super::*;
use crate::authority::AuthorityAnchorManager;
use workgraph_schema::{
    authority_log::AuthorityPayload,
    provenance::ScopedReference,
    revocation_graph::{
        Audit, Change, Invalidated, JournalEntry, JournalHead, RevocationGraph, SourceState,
    },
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
    /// Returns the current owner-scoped [`ScopedReference`] for a present inbox note.
    pub fn note_source_origin(&self, owner: &str, id: Uuid) -> Result<ScopedReference> {
        self.note_origin(owner, id)
    }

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

    /// Evaluates metadata-only source impact against a physically detached
    /// [`AuthorityAnchorManager`], verifying the Ed25519-signed authority head, checking
    /// anti-rollback, and inspecting the live `RevocationGraph`.
    ///
    /// Never exposes note bodies and never mutates workspace state (`read_only: true`,
    /// `action_taken: false`).
    pub fn source_impact_with_anchor(
        &self,
        owner: &str,
        id: Uuid,
        anchor: &AuthorityAnchorManager,
        snapshot_anchor_seq: Option<u64>,
    ) -> Result<SourceImpact> {
        let mut impact = self.source_impact(owner, id)?;
        let effective_snap_seq = snapshot_anchor_seq.or(self.authority_anchor_seq);

        let loaded = anchor.load_verified_log(owner)?;
        let Some((log, _head)) = loaded else {
            if effective_snap_seq.is_some_and(|seq| seq > 0) {
                impact.trust_state = "rollback_detected";
                impact.can_resolve = false;
            }
            return Ok(impact);
        };

        let graph = log.build_revocation_graph()?;
        let journal_head = log.journal_head();
        let note_entity = EntityRef::new(EntityKind::Note, id.to_string())?;

        // Detect whether ANY revision of this note has been withdrawn in the detached RevocationGraph.
        let withdrawn_in_authority = log.records().iter().any(|rec| {
            if let AuthorityPayload::SourceChange {
                change:
                    Change::Invalidate {
                        reference,
                        reason: Invalidated::Withdrawn,
                    },
            } = &rec.payload
            {
                reference.entity == note_entity
                    && matches!(
                        graph
                            .audit(&journal_head, reference, |r| r.scope == owner)
                            .map(|a| a.state),
                        Some(SourceState::Invalidated {
                            reason: Invalidated::Withdrawn,
                            ..
                        })
                    )
            } else {
                false
            }
        });

        // If the detached authority says the note was withdrawn EVEN THOUGH this restored
        // workspace snapshot still contains it, fail closed as rollback_detected + Withdrawn.
        if impact.observed_note_status == NoteStatus::Present && withdrawn_in_authority {
            impact.evidence_kind = "detached_authority_log";
            impact.trust_state = "rollback_detected";
            impact.observed_note_status = NoteStatus::Withdrawn;
            impact.current_revision = None;
            impact.can_resolve = false;
            for round in &mut impact.rounds {
                round.current_source_state = SourceStatus::Withdrawn;
            }
            return Ok(impact);
        }

        // Check sequence-lag anti-rollback when a snapshot anchor sequence is present.
        if let Some(snap_seq) = effective_snap_seq {
            if log.check_anti_rollback(log.generation(), snap_seq).is_err() {
                impact.evidence_kind = "detached_authority_log";
                impact.trust_state = "rollback_detected";
                impact.can_resolve = false;
                return Ok(impact);
            }
        }

        match impact.current_revision {
            Some(rev) => {
                let candidate = planner::origin(owner, EntityKind::Note, id, rev)?;
                match graph
                    .audit(&journal_head, &candidate, |r| r.scope == owner)
                    .map(|a| a.state)
                {
                    Some(SourceState::Current) => {
                        impact.evidence_kind = "detached_authority_log";
                        impact.trust_state = "detached_authority_verified";
                        impact.can_resolve = true;
                    }
                    Some(SourceState::Invalidated {
                        reason: Invalidated::Withdrawn,
                        ..
                    }) => {
                        impact.evidence_kind = "detached_authority_log";
                        impact.trust_state = "rollback_detected";
                        impact.observed_note_status = NoteStatus::Withdrawn;
                        impact.current_revision = None;
                        impact.can_resolve = false;
                        for round in &mut impact.rounds {
                            round.current_source_state = SourceStatus::Withdrawn;
                        }
                    }
                    Some(SourceState::Superseded) => {
                        // Snapshot claims an older revision is current while detached authority moved on.
                        impact.evidence_kind = "detached_authority_log";
                        impact.trust_state = "rollback_detected";
                        impact.can_resolve = false;
                    }
                    Some(
                        SourceState::Invalidated {
                            reason: Invalidated::Expired,
                            ..
                        }
                        | SourceState::DependencyUnavailable,
                    ) => {
                        impact.evidence_kind = "detached_authority_log";
                        impact.trust_state = "detached_authority_verified";
                        impact.can_resolve = false;
                    }
                    None => {
                        // Untracked note has no independent authority entry: fail closed.
                        impact.trust_state = "independent_head_unavailable";
                        impact.can_resolve = false;
                    }
                }
            }
            None => {
                // Note is already observed as withdrawn in the workspace snapshot.
                if withdrawn_in_authority {
                    impact.evidence_kind = "detached_authority_log";
                    impact.trust_state = "detached_authority_verified";
                    impact.can_resolve = false;
                } else {
                    impact.trust_state = "independent_head_unavailable";
                    impact.can_resolve = false;
                }
            }
        }

        Ok(impact)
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
