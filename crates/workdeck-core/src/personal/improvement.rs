//! Project-local, versioned recursive improvement. Only a human can promote a
//! revision. Replays use deterministic rendering, with no external calls.
use super::release::{checks, render, Change};
use super::{
    conflict, invalid, Brief, Group, Language, Project, Result, Rule, Rules, Run, RunStatus,
    Verification,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;
use waybook_eval::improvement::{
    compare_replays, observe_returns, Comparison, FirstReviews, Observation, Partition, ReplayCase,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalState {
    Pending,
    Enabled,
    Dismissed,
    Superseded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub id: Uuid,
    pub source_run: Uuid,
    pub base_version: u32,
    pub rule: Rule,
    pub created_at: DateTime<Utc>,
    pub state: ProposalState,
    pub comparison: Comparison,
    pub preview: String,
    pub previous: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub version: u32,
    pub rules: Rules,
    pub created_at: DateTime<Utc>,
    pub approved_by: String,
    pub proposal: Option<Uuid>,
    pub restored_from: Option<u32>,
}

impl Version {
    pub(super) fn initial(owner: &str) -> Self {
        Self {
            version: 1,
            rules: Rules::new(),
            created_at: Utc::now(),
            approved_by: owner.into(),
            proposal: None,
            restored_from: None,
        }
    }
}

/// Deliberately independent of the editable pilot sample, with no account or customer data.
fn holdout() -> Brief {
    Brief {
        goal: "Hardware build".into(),
        title: "Fixture".into(),
        language: Language::En,
        acceptance: "Trace all changes".into(),
        constraints: "Offline".into(),
        changes: vec![
            Change {
                id: "H01".into(),
                group: Group::Fix,
                text: "Fix LED".into(),
                verification: Verification::Passed,
                evidence: "Bench 7".into(),
            },
            Change {
                id: "H02".into(),
                group: Group::Feature,
                text: "Serial export".into(),
                verification: Verification::Failed,
                evidence: "Timeout".into(),
            },
            Change {
                id: "H03".into(),
                group: Group::Feature,
                text: "Camera sync".into(),
                verification: Verification::Passed,
                evidence: String::new(),
            },
        ],
    }
}

fn pair(id: String, partition: Partition, input: &Brief, base: &Rules, next: &Rules) -> ReplayCase {
    ReplayCase {
        id,
        partition,
        before: checks(input, &render(input, base)),
        after: checks(input, &render(input, next)),
    }
}

/// Live first-review measurements are distinct from offline replay scores.
/// Only metadata from this project is returned to the caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Outcomes {
    pub current: FirstReviews,
    pub previous: FirstReviews,
    pub observation: Observation,
    pub minimum: u32,
    pub versions: Vec<FirstReviews>,
}

fn input_signature(brief: &Brief) -> Vec<&str> {
    let mut items: Vec<_> = brief.changes.iter().map(|c| c.text.trim()).collect();
    items.sort_unstable();
    items
}

impl Project {
    /// A repeated run, cloned sample, cancelled job or unreviewed task
    /// cannot inflate evidence for promotion. Group by first review time.
    pub fn outcomes(&self) -> Outcomes {
        let mut seen = BTreeSet::new();
        let samples = [
            Brief::sample(Language::Zh),
            Brief::sample(Language::En),
            holdout(),
        ];
        for sample in &samples {
            seen.insert(input_signature(sample));
        }
        let mut versions = vec![FirstReviews::default(); self.versions.len()];
        let mut reviewed: Vec<_> = self
            .tasks
            .iter()
            .filter_map(|task| {
                task.runs
                    .iter()
                    .find(|r| matches!(r.status, RunStatus::Accepted | RunStatus::Returned))
            })
            .collect();
        reviewed.sort_by_key(|r| r.reviewed_at);
        for r in reviewed {
            if !seen.insert(input_signature(&r.input)) {
                continue;
            }
            if let Some(counts) = versions.get_mut((r.policy_version as usize).saturating_sub(1)) {
                if r.status == RunStatus::Accepted {
                    counts.accepted += 1;
                } else {
                    counts.returned += 1;
                }
            }
        }
        let mut recent = versions.iter().rev().copied();
        let current = recent.next().unwrap_or_default();
        let previous = recent.next().unwrap_or_default();
        let minimum = std::num::NonZeroU32::MIN.saturating_add(2);
        Outcomes {
            current,
            previous,
            observation: observe_returns(previous, current, minimum),
            minimum: minimum.get(),
            versions,
        }
    }

    pub fn current(&self) -> Result<&Version> {
        self.versions
            .last()
            .ok_or_else(|| invalid("project has no published revision"))
    }

    fn accepted_runs(&self) -> impl Iterator<Item = &Run> {
        self.tasks
            .iter()
            .flat_map(|t| &t.runs)
            .filter(|r| r.status == RunStatus::Accepted)
    }

    pub(super) fn experiment(&self, run: &Run, rule: Rule) -> Result<Proposal> {
        let base = self.current()?;
        if run.status != RunStatus::Accepted || run.policy_version != base.version {
            return Err(conflict(
                "only a reviewed run of the current version can be used",
            ));
        }
        if base.rules.contains(&rule) {
            return Err(conflict("rule already enabled"));
        }
        let mut candidate = base.rules.clone();
        candidate.insert(rule);
        let mut cases = vec![
            pair(
                run.id.to_string(),
                Partition::Correction,
                &run.input,
                &base.rules,
                &candidate,
            ),
            pair(
                "fixed-holdout-1".into(),
                Partition::Holdout,
                &holdout(),
                &base.rules,
                &candidate,
            ),
        ];
        for older in self.accepted_runs().filter(|r| r.id != run.id) {
            cases.push(pair(
                older.id.to_string(),
                Partition::History,
                &older.input,
                &base.rules,
                &candidate,
            ));
        }
        let comparison = compare_replays(
            &["coverage", "routing"],
            &["inline_evidence", "risks_first", "followup_checklist"],
            cases,
        );
        Ok(Proposal {
            id: Uuid::new_v4(),
            source_run: run.id,
            base_version: base.version,
            rule,
            created_at: Utc::now(),
            state: ProposalState::Pending,
            comparison,
            preview: render(&run.input, &candidate).markdown,
            previous: render(&run.input, &base.rules).markdown,
        })
    }

    /// A corrected and accepted attempt supplies a supervised example. Never
    /// learn free-form text, tool arguments or credentials as executable rules.
    pub(super) fn suggest(&mut self, run_id: Uuid, rule: Rule) -> Result<Uuid> {
        let run = self
            .accepted_runs()
            .find(|r| r.id == run_id)
            .ok_or_else(|| invalid("reviewed example not found"))?;
        let proposal = self.experiment(run, rule)?;
        for old in &mut self.proposals {
            if old.state == ProposalState::Pending && old.rule == rule {
                old.state = ProposalState::Superseded;
            }
        }
        let id = proposal.id;
        self.proposals.push(proposal);
        Ok(id)
    }

    pub(super) fn decide(&mut self, owner: &str, id: Uuid, enable: bool) -> Result<()> {
        let pos = self
            .proposals
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| invalid("proposal not found"))?;
        let proposal = &self.proposals[pos];
        if proposal.state != ProposalState::Pending
            || proposal.base_version != self.current()?.version
        {
            return Err(conflict("proposal no longer current"));
        }
        if !enable {
            self.proposals[pos].state = ProposalState::Dismissed;
            return Ok(());
        }
        if self.outcomes().observation == Observation::ReviewRegression {
            return Err(conflict(
                "first-review returns increased; review the current rules before promoting",
            ));
        }
        // Scores and previews never come from the client. A changed evaluation
        // set or baseline requires another review, even if it still passes.
        let run = self
            .accepted_runs()
            .find(|r| r.id == proposal.source_run)
            .ok_or_else(|| conflict("review source unavailable"))?;
        let fresh = self.experiment(run, proposal.rule)?;
        if fresh.comparison != proposal.comparison
            || !fresh.comparison.reviewable()
            || fresh.preview != proposal.preview
            || fresh.previous != proposal.previous
        {
            return Err(conflict(
                "replay failed or evidence changed; rerun the comparison",
            ));
        }
        let mut next = self.current()?.rules.clone();
        next.insert(proposal.rule);
        self.proposals[pos].state = ProposalState::Enabled;
        self.publish(owner, next, Some(id), None)
    }

    pub(super) fn rollback(&mut self, owner: &str, target: u32) -> Result<()> {
        let v = self
            .versions
            .iter()
            .find(|v| v.version == target)
            .ok_or_else(|| invalid("unknown revision"))?;
        if v.version >= self.current()?.version || v.rules == self.current()?.rules {
            return Err(conflict("select a different historical version"));
        }
        self.publish(owner, v.rules.clone(), None, Some(target))
    }

    fn publish(
        &mut self,
        owner: &str,
        rules: Rules,
        proposal: Option<Uuid>,
        restored_from: Option<u32>,
    ) -> Result<()> {
        let version = self
            .current()?
            .version
            .checked_add(1)
            .ok_or_else(|| conflict("version limit"))?;
        for p in &mut self.proposals {
            if p.state == ProposalState::Pending {
                p.state = ProposalState::Superseded
            }
        }
        self.versions.push(Version {
            version,
            rules,
            created_at: Utc::now(),
            approved_by: owner.into(),
            proposal,
            restored_from,
        });
        Ok(())
    }

    pub(super) fn validate_versions(&self, owner: &str) -> Result<()> {
        let mut proposals = BTreeSet::new();
        for idea in &self.proposals {
            if !proposals.insert(idea.id)
                || !self
                    .accepted_runs()
                    .any(|r| r.id == idea.source_run && r.policy_version == idea.base_version)
            {
                return Err(invalid("orphan or duplicate proposal"));
            }
        }
        self.current()?;
        for (i, version) in self.versions.iter().enumerate() {
            if version.version as usize != i + 1 || version.approved_by != owner {
                return Err(invalid("invalid version history"));
            }
            let expected = match (version.proposal, version.restored_from) {
                (None, None) if i == 0 => Rules::new(),
                (Some(id), None) if i > 0 => {
                    let change = self
                        .proposals
                        .iter()
                        .find(|x| {
                            x.id == id
                                && x.base_version as usize == i
                                && x.state == ProposalState::Enabled
                        })
                        .ok_or_else(|| invalid("missing promoted revision"))?;
                    let mut rules = self.versions[i - 1].rules.clone();
                    rules.insert(change.rule);
                    rules
                }
                (None, Some(v)) if v > 0 && v as usize <= i => {
                    self.versions[v as usize - 1].rules.clone()
                }
                _ => return Err(invalid("invalid version ancestry")),
            };
            if version.rules != expected {
                return Err(invalid("invalid rule history"));
            }
        }
        Ok(())
    }
}
