//! Optional contracts for internal operating rounds. The human principal owns
//! the goal and reviews the product of the offline rules executor. This is
//! role separation, not a claim of two independent people.
use super::*;
use waybook_eval::obligations::{reconcile, Reconciliation};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FrozenTask {
    pub task_id: Uuid,
    pub brief: Brief,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Attestation {
    pub task_id: Uuid,
    pub run_id: Uuid,
    pub artifact_id: Uuid,
    pub reviewer: String,
    pub note: String,
    pub revision: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    /// Trusted owner, not a caller-supplied responsibility label.
    pub owner: String,
    pub frozen: Vec<FrozenTask>,
    /// Detects inconsistent snapshots; not a signature against hostile storage.
    pub binding: String,
    pub attestations: Vec<Attestation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expectation: Option<Expectation>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Assessment {
    pub task_id: Uuid,
    pub run_id: Option<Uuid>,
    pub artifact_id: Option<Uuid>,
    pub checks: Reconciliation,
    /// Eligible for review, never an automatic acceptance.
    pub ready: bool,
}

impl Contract {
    pub(super) fn new(
        round: &Round,
        owner: &str,
        frozen: Vec<FrozenTask>,
        expectation: Option<Expectation>,
    ) -> Result<Self> {
        Ok(Self {
            binding: Self::binding(round, owner, &frozen, expectation.as_ref())?,
            owner: owner.into(),
            frozen,
            attestations: Vec::new(),
            expectation,
        })
    }

    fn binding(
        round: &Round,
        owner: &str,
        frozen: &[FrozenTask],
        expectation: Option<&Expectation>,
    ) -> Result<String> {
        let mut data = serde_json::json!({
            "schema":1,"round":round.id,"revision":round.opened,"owner":owner,"goal":round.goal,
            "tasks":round.tasks,"attempt_limit":round.attempts.limit,"planned_minutes":round.minutes,
            "executor":"offline_rules","expected":frozen
        });
        if let Some(e) = expectation {
            data["schema"] = 2.into();
            data["inventory"] =
                serde_json::to_value(e).map_err(|_| invalid("invalid expectation"))?;
        }
        Ok(cordon_core::canonical_json_digest(&data)?)
    }
}

impl FrozenTask {
    fn assess(&self, run: Option<&Run>, active: bool) -> Result<Assessment> {
        let expected = &self.brief.changes;
        let found = run
            .and_then(|r| r.draft.as_ref())
            .into_iter()
            .flat_map(|d| &d.entries);
        let checks = reconcile(
            expected.iter().map(|s| s.id.as_str()),
            found.map(|entry| {
                let good = expected
                    .iter()
                    .find(|c| c.id == entry.source)
                    .is_some_and(|s| {
                        s.text == entry.text
                            && s.route() == entry.group
                            && entry.proof.as_ref().is_none_or(|p| p == &s.evidence)
                    });
                (entry.source.as_str(), good)
            }),
        )
        .map_err(|_| invalid("invalid frozen source set"))?;
        let ready = active
            && checks.satisfied()
            && run.is_some_and(|r| {
                r.input == self.brief
                    && r.status == RunStatus::Review
                    && r.mode == ExecutionMode::Rules
            });
        Ok(Assessment {
            task_id: self.task_id,
            run_id: run.map(|r| r.id),
            artifact_id: run.and_then(|r| r.draft.as_ref().map(|_| r.artifact_id)),
            checks,
            ready,
        })
    }
}

impl Desk {
    pub(super) fn was_governed(&self, task: Uuid) -> bool {
        self.rounds
            .iter()
            .any(|r| r.contract.is_some() && r.tasks.contains(&task))
    }
    pub(super) fn in_governed_round(&self, task: Uuid) -> bool {
        self.rounds
            .last()
            .is_some_and(|r| r.closed.is_none() && r.contract.is_some() && r.tasks.contains(&task))
    }

    fn governed_rows(&self, round: &Round) -> Result<Vec<Assessment>> {
        let contract = round.contract.as_ref().ok_or_else(absent)?;
        let project = self.business().ok_or_else(absent)?;
        let end = round.closed.as_ref().map_or(self.revision, |c| c.revision);
        let events = self
            .events
            .get(round.opened as usize..end as usize)
            .ok_or_else(|| invalid("invalid governed event range"))?;
        let starts: BTreeSet<_> = events
            .iter()
            .filter(|e| e.action == "personal.run.start")
            .map(|e| e.target)
            .collect();
        contract
            .frozen
            .iter()
            .map(|expected| {
                let task = project
                    .tasks
                    .iter()
                    .find(|t| t.id == expected.task_id)
                    .ok_or_else(absent)?;
                let run = task.runs.iter().rev().find(|r| starts.contains(&r.id));
                expected.assess(run, round.closed.is_none() && !task.cancelled)
            })
            .collect()
    }

    /// Rebuild evidence by round; an unexecuted task reports every expected
    /// source as missing. Do not attach later rounds' artifacts to old goals.
    pub fn governance(&self) -> Result<BTreeMap<Uuid, Vec<Assessment>>> {
        self.rounds
            .iter()
            .filter(|r| r.contract.is_some())
            .map(|r| Ok((r.id, self.governed_rows(r)?)))
            .collect()
    }

    pub(super) fn verify_governed(
        &mut self,
        owner: &str,
        id: Uuid,
        run_id: Uuid,
        artifact_id: Uuid,
        note: &str,
        revision: u64,
    ) -> Result<Uuid> {
        field(note, 500)?;
        let round = self
            .rounds
            .last()
            .filter(|r| r.closed.is_none() && r.id == id)
            .ok_or_else(|| conflict("round is not active"))?;
        let c = round
            .contract
            .as_ref()
            .filter(|c| c.owner == owner)
            .ok_or_else(|| conflict("not the contract owner"))?;
        let row = self
            .governed_rows(round)?
            .into_iter()
            .find(|a| a.ready && a.run_id == Some(run_id) && a.artifact_id == Some(artifact_id))
            .ok_or_else(|| conflict("current artifact is missing or failed its frozen checks"))?;
        if c.attestations.iter().any(|a| a.task_id == row.task_id) {
            return Err(conflict("task already verified"));
        }
        let project = self.project_for_run(run_id)?.id;
        self.project_mut(project)?
            .review(run_id, artifact_id, None)?;
        let c = self
            .rounds
            .last_mut()
            .and_then(|r| r.contract.as_mut())
            .ok_or_else(absent)?;
        c.attestations.push(Attestation {
            task_id: row.task_id,
            run_id,
            artifact_id,
            reviewer: owner.into(),
            note: note.trim().into(),
            revision,
        });
        Ok(run_id)
    }

    pub(super) fn validate_contract(
        &self,
        owner: &str,
        round: &Round,
        contract: &Contract,
        end: u64,
    ) -> Result<()> {
        if contract.owner != owner
            || contract
                .frozen
                .iter()
                .map(|f| &f.task_id)
                .ne(round.tasks.iter())
            || contract.binding
                != Contract::binding(
                    round,
                    owner,
                    &contract.frozen,
                    contract.expectation.as_ref(),
                )?
        {
            return Err(invalid("inconsistent governed contract"));
        }
        if let Some(e) = &contract.expectation {
            self.validate_expectation(round, owner, e)?;
        }
        let project = self.business().ok_or_else(absent)?;
        let events = &self.events[round.opened as usize..end as usize];
        let starts: BTreeSet<_> = events
            .iter()
            .filter(|e| e.action == "personal.run.start")
            .map(|e| e.target)
            .collect();
        let reviews: BTreeSet<_> = events
            .iter()
            .filter(|e| e.action == "personal.round.verify")
            .map(|e| (e.revision, e.target))
            .collect();
        if reviews.len() != contract.attestations.len() {
            return Err(invalid("missing governed review"));
        }
        let mut seen = BTreeSet::new();
        for f in &contract.frozen {
            f.brief.validate()?;
            let task = project
                .tasks
                .iter()
                .find(|t| t.id == f.task_id)
                .ok_or_else(absent)?;
            if round.closed.is_none() && task.brief != f.brief {
                return Err(invalid("contract brief changed during active round"));
            }
            for r in task.runs.iter().filter(|r| starts.contains(&r.id)) {
                if r.mode != ExecutionMode::Rules || r.input != f.brief {
                    return Err(invalid("run does not match approved contract"));
                }
                if (r.status == RunStatus::Accepted)
                    != contract
                        .attestations
                        .iter()
                        .any(|a| a.task_id == f.task_id && a.run_id == r.id)
                {
                    return Err(invalid("accepted governed run requires an attestation"));
                }
                if r.feedback
                    .as_ref()
                    .is_some_and(|f| f.change.is_some() || f.replay_after_acceptance)
                {
                    return Err(invalid("governed return cannot change rules"));
                }
            }
        }
        let rows = self.governed_rows(round)?;
        for a in &contract.attestations {
            field(&a.note, 500)?;
            if a.reviewer != owner
                || !seen.insert(a.task_id)
                || !reviews.contains(&(a.revision, a.run_id))
            {
                return Err(invalid("invalid governed attestation"));
            }
            let row = rows
                .iter()
                .find(|r| r.task_id == a.task_id)
                .ok_or_else(absent)?;
            if !row.checks.satisfied()
                || row.run_id != Some(a.run_id)
                || row.artifact_id != Some(a.artifact_id)
                || !project.tasks.iter().any(|t| {
                    t.id == a.task_id
                        && t.runs
                            .iter()
                            .any(|r| r.id == a.run_id && r.status == RunStatus::Accepted)
                })
            {
                return Err(invalid("attestation does not match inspected artifact"));
            }
        }
        Ok(())
    }

    pub(super) fn validate_governance_events(&self) -> Result<()> {
        let mut protected = BTreeSet::new();
        let mut active: Option<&Round> = None;
        let rounds: BTreeMap<_, _> = self.rounds.iter().map(|r| (r.id, r)).collect();
        let project = self.business().ok_or_else(absent)?;
        let tasks_for_runs: BTreeMap<_, _> = project
            .tasks
            .iter()
            .flat_map(|t| t.runs.iter().map(move |r| (r.id, t.id)))
            .collect();
        for e in &self.events {
            match e.action.as_str() {
                "personal.round.open" | "personal.round.govern" | "personal.round.account" => {
                    let round = rounds.get(&e.target).copied().ok_or_else(absent)?;
                    if e.revision != round.opened || active.is_some() {
                        return Err(invalid("inconsistent round opening"));
                    }
                    if round.contract.is_some() {
                        protected.extend(round.tasks.iter().copied());
                    } else if round.tasks.iter().any(|t| protected.contains(t)) {
                        return Err(invalid("governed task downgraded"));
                    }
                    active = Some(round);
                }
                "personal.round.close" => {
                    if active.is_none_or(|r| {
                        r.id != e.target
                            || r.closed.as_ref().is_none_or(|c| c.revision != e.revision)
                    }) {
                        return Err(invalid("inconsistent round closing"));
                    }
                    active = None;
                }
                "personal.delegation.edit"
                    if active
                        .is_some_and(|r| r.contract.is_some() && r.tasks.contains(&e.target)) =>
                {
                    return Err(invalid("active contract edited"))
                }
                "personal.run.start"
                | "personal.run.delegate"
                | "personal.review.accept"
                | "personal.round.verify" => {
                    let task = tasks_for_runs.get(&e.target);
                    if task.is_some_and(|t| protected.contains(t)) {
                        if !task.is_some_and(|t| {
                            active.is_some_and(|r| r.contract.is_some() && r.tasks.contains(t))
                        }) || matches!(
                            e.action.as_str(),
                            "personal.run.delegate" | "personal.review.accept"
                        ) {
                            return Err(invalid("governed action outside approved contract"));
                        }
                    } else if e.action == "personal.round.verify" {
                        return Err(invalid("review without contract"));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}
