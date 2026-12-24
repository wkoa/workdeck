//! A round scopes an internal review, never an external grant. Existing
//! assignments supply the evidence. No caller supplies a score or balance.
use super::*;
use waybook_eval::progress::{evaluate, Allowance, Milestone, Progress};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Round {
    pub id: Uuid,
    pub goal: String,
    pub tasks: Vec<Uuid>,
    pub attempts: Allowance,
    pub minutes: u32,
    pub opened: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<Contract>,
    pub closed: Option<Review>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Review {
    pub revision: u64,
    pub accepted: Vec<Uuid>,
    pub carry: Vec<Uuid>,
    pub cancelled: Vec<Uuid>,
    pub actual_minutes: Option<u32>,
    pub lesson: String,
    pub next: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum RoundCommand {
    Open {
        goal: String,
        tasks: Vec<Uuid>,
        attempts: u32,
        minutes: u32,
    },
    OpenGoverned {
        goal: String,
        tasks: Vec<Uuid>,
        attempts: u32,
        minutes: u32,
    },
    OpenAccounted {
        goal: String,
        tasks: Vec<Uuid>,
        attempts: u32,
        minutes: u32,
        source_note_id: Option<Uuid>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        deadline: Option<String>,
    },
    Verify {
        id: Uuid,
        run_id: Uuid,
        artifact_id: Uuid,
        note: String,
    },
    Close {
        id: Uuid,
        actual_minutes: Option<u32>,
        lesson: String,
        next: String,
    },
}
impl RoundCommand {
    pub(super) fn action(&self) -> &'static str {
        match self {
            Self::Open { .. } => "personal.round.open",
            Self::OpenGoverned { .. } => "personal.round.govern",
            Self::OpenAccounted { .. } => "personal.round.account",
            Self::Verify { .. } => "personal.round.verify",
            Self::Close { .. } => "personal.round.close",
        }
    }
}

impl Desk {
    pub(super) fn business(&self) -> Option<&Project> {
        let id = self.inbox.opc?;
        self.projects.iter().find(|p| p.id == id)
    }

    /// Readiness for the internal project only. No cross-project evidence,
    /// API privileges, model quality claims, simulated income or repeat points.
    pub fn capabilities(&self) -> Result<Vec<Progress<'static>>> {
        let Some(project) = self.business() else {
            return Ok(vec![]);
        };
        let count = |b: bool| u32::from(b);
        let reviewed = project
            .tasks
            .iter()
            .any(|t| t.runs.iter().any(|r| r.status == RunStatus::Accepted));
        let captured = self
            .inbox
            .notes
            .iter()
            .any(|n| n.project_id == Some(project.id));
        let learned = self
            .inbox
            .rules
            .iter()
            .any(|r| r.project_id == Some(project.id));
        let closed = self.rounds.iter().filter_map(|r| r.closed.as_ref());
        let mut seen = BTreeSet::new();
        let deliveries = closed
            .filter(|review| {
                review
                    .accepted
                    .iter()
                    .filter_map(|id| project.tasks.iter().find(|t| t.id == *id))
                    .fold(false, |gain, t| {
                        let distinct = t
                            .brief
                            .changes
                            .iter()
                            .map(|c| c.text.trim().to_lowercase())
                            .collect::<BTreeSet<_>>();
                        seen.insert(distinct) || gain
                    })
            })
            .count();
        let improved = !project.current()?.rules.is_empty();
        let step = |key, requires, observed| Milestone {
            key,
            requires,
            observed: count(observed),
            target: 1,
        };
        evaluate(&[
            step("capture", &[], captured),
            step("classify", &["capture"], learned),
            step("plan", &[], project.tasks.iter().any(|t| !t.cancelled)),
            step("deliver", &["plan"], reviewed),
            step("refine", &["deliver"], improved),
            step("review", &["deliver"], deliveries > 0),
            Milestone {
                key: "adapt",
                requires: &["review", "refine"],
                observed: deliveries as u32,
                target: 2,
            },
        ])
        .map_err(|_| invalid("invalid capability graph"))
    }

    pub(super) fn reserve_attempt(&mut self, id: Uuid, mode: ExecutionMode) -> Result<()> {
        if self.was_governed(id) && (!self.in_governed_round(id) || mode != ExecutionMode::Rules) {
            return Err(conflict("governed task requires a scoped offline round"));
        }
        let Some(round) = self.rounds.last().filter(|r| r.closed.is_none()) else {
            return Ok(());
        };
        if !self
            .business()
            .is_some_and(|p| p.tasks.iter().any(|t| t.id == id))
        {
            return Ok(());
        }
        if !round.tasks.contains(&id) {
            return Err(conflict("outside active round"));
        }
        self.rounds
            .last_mut()
            .ok_or_else(absent)?
            .attempts
            .reserve(1)
            .map_err(|_| conflict("round attempt budget exhausted"))
    }

    pub(super) fn round(&mut self, owner: &str, command: RoundCommand) -> Result<Uuid> {
        let project = self.business().ok_or_else(absent)?;
        let get = |id: &Uuid| {
            project
                .tasks
                .iter()
                .find(|t| t.id == *id)
                .ok_or_else(absent)
        };
        let revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| conflict("revision limit"))?;
        let governed = matches!(
            command,
            RoundCommand::OpenGoverned { .. } | RoundCommand::OpenAccounted { .. }
        );
        let expectation = if let RoundCommand::OpenAccounted {
            source_note_id,
            deadline,
            ..
        } = &command
        {
            Some(self.freeze_expectation(owner, *source_note_id, deadline.clone())?)
        } else {
            None
        };
        match command {
            RoundCommand::Verify {
                id,
                run_id,
                artifact_id,
                note,
            } => self.verify_governed(owner, id, run_id, artifact_id, &note, revision),
            RoundCommand::Open {
                goal,
                tasks,
                attempts,
                minutes,
            }
            | RoundCommand::OpenGoverned {
                goal,
                tasks,
                attempts,
                minutes,
            }
            | RoundCommand::OpenAccounted {
                goal,
                tasks,
                attempts,
                minutes,
                ..
            } => {
                if self.rounds.len() >= 500
                    || self.rounds.last().is_some_and(|r| r.closed.is_none())
                {
                    return Err(conflict("finish the current round first"));
                }
                field(&goal, 160)?;
                validate_limits(&tasks, attempts, minutes)?;
                let mut frozen = Vec::new();
                for task in &tasks {
                    let t = get(task)?;
                    if governed {
                        if t.status != TaskStatus::Backlog || t.cancelled {
                            return Err(conflict("governed round requires a pending assignment"));
                        }
                        frozen.push(FrozenTask {
                            task_id: *task,
                            brief: t.brief.clone(),
                        });
                    } else if self.was_governed(*task) {
                        return Err(conflict("assignment requires a governed round"));
                    }
                    if t.cancelled || matches!(t.status, TaskStatus::Done | TaskStatus::InProgress)
                    {
                        return Err(conflict(
                            "choose an open assignment or a draft awaiting review",
                        ));
                    }
                }
                let id = Uuid::new_v4();
                let mut round = Round {
                    id,
                    goal: goal.trim().into(),
                    tasks,
                    attempts: Allowance {
                        limit: attempts,
                        used: 0,
                    },
                    minutes,
                    opened: revision,
                    closed: None,
                    contract: None,
                };
                if governed {
                    round.contract = Some(Contract::new(&round, owner, frozen, expectation)?);
                }
                self.rounds.push(round);
                Ok(id)
            }
            RoundCommand::Close {
                id,
                actual_minutes,
                lesson,
                next,
            } => {
                let r = self
                    .rounds
                    .last()
                    .filter(|r| r.id == id && r.closed.is_none())
                    .ok_or_else(absent)?;
                field(&lesson, 500)?;
                field(&next, 300)?;
                if actual_minutes.is_some_and(|m| m > 10080) {
                    return Err(invalid("invalid elapsed time"));
                }
                let mut review = Review {
                    revision,
                    actual_minutes,
                    lesson: lesson.trim().into(),
                    next: next.trim().into(),
                    accepted: vec![],
                    carry: vec![],
                    cancelled: vec![],
                };
                for task in &r.tasks {
                    let t = get(task)?;
                    if t.status == TaskStatus::InProgress {
                        return Err(conflict("wait for or cancel the current attempt"));
                    }
                    if t.cancelled {
                        review.cancelled.push(*task)
                    } else if t.status == TaskStatus::Done {
                        review.accepted.push(*task)
                    } else {
                        review.carry.push(*task)
                    }
                }
                self.rounds.last_mut().ok_or_else(absent)?.closed = Some(review);
                Ok(id)
            }
        }
    }

    pub(super) fn validate_rounds(&self, owner: &str, ids: &mut BTreeSet<Uuid>) -> Result<()> {
        if self.rounds.is_empty() {
            return if self
                .events
                .iter()
                .any(|e| e.action.starts_with("personal.round."))
            {
                Err(invalid("missing operating round"))
            } else {
                Ok(())
            };
        }
        if self.rounds.len() > 500 {
            return Err(invalid("too many rounds"));
        }
        let p = self.business().ok_or_else(absent)?;
        let tasks: BTreeSet<_> = p.tasks.iter().map(|t| t.id).collect();
        let runs: BTreeMap<_, _> = p
            .tasks
            .iter()
            .flat_map(|t| t.runs.iter().map(|r| (r.id, t.id)))
            .collect();
        let mut last = 0;
        for r in &self.rounds {
            field(&r.goal, 160)?;
            validate_limits(&r.tasks, r.attempts.limit, r.minutes)?;
            if !ids.insert(r.id)
                || r.opened <= last
                || r.opened > self.revision
                || r.tasks.iter().any(|id| !tasks.contains(id))
            {
                return Err(invalid("invalid round membership"));
            }
            let open = &self.events[r.opened as usize - 1];
            let start_action = if r.contract.as_ref().is_some_and(|c| c.expectation.is_some()) {
                "personal.round.account"
            } else if r.contract.is_some() {
                "personal.round.govern"
            } else {
                "personal.round.open"
            };
            if open.action != start_action || open.target != r.id {
                return Err(invalid("missing round start"));
            }
            last = if let Some(c) = &r.closed {
                field(&c.lesson, 500)?;
                field(&c.next, 300)?;
                if c.revision <= r.opened
                    || c.revision > self.revision
                    || c.actual_minutes.is_some_and(|m| m > 10080)
                {
                    return Err(invalid("invalid round review"));
                }
                let end = &self.events[c.revision as usize - 1];
                let all: Vec<_> = c
                    .accepted
                    .iter()
                    .chain(&c.carry)
                    .chain(&c.cancelled)
                    .collect();
                if end.action != "personal.round.close"
                    || end.target != r.id
                    || all.len() != r.tasks.len()
                    || r.tasks.iter().any(|task| !all.contains(&task))
                {
                    return Err(invalid("invalid review partition"));
                }
                c.revision
            } else {
                self.revision
            };
            let mut used = 0;
            let mut accepted = BTreeSet::new();
            let mut cancelled = BTreeSet::new();
            for e in &self.events[r.opened as usize..last as usize] {
                if e.action == "personal.run.cancel" {
                    cancelled.insert(e.target);
                }
                if let Some(task) = runs.get(&e.target) {
                    if matches!(
                        e.action.as_str(),
                        "personal.review.accept" | "personal.round.verify"
                    ) {
                        accepted.insert(*task);
                    }
                    if matches!(
                        e.action.as_str(),
                        "personal.run.start" | "personal.run.delegate"
                    ) {
                        if !r.tasks.contains(task) {
                            return Err(invalid("outside round"));
                        }
                        used += 1;
                    }
                }
            }
            if let Some(contract) = &r.contract {
                self.validate_contract(owner, r, contract, last)?;
            }
            if r.attempts.used != used || used > r.attempts.limit {
                return Err(invalid("round usage mismatch"));
            }
            if let Some(c) = &r.closed {
                for id in &r.tasks {
                    if accepted.contains(id) != c.accepted.contains(id)
                        || cancelled.contains(id) != c.cancelled.contains(id)
                    {
                        return Err(invalid("round evidence mismatch"));
                    }
                }
            }
        }
        self.validate_governance_events()
    }
}
fn validate_limits(tasks: &[Uuid], attempts: u32, minutes: u32) -> Result<()> {
    if tasks.is_empty()
        || tasks.len() > 5
        || tasks.iter().collect::<BTreeSet<_>>().len() != tasks.len()
        || !(1..=30).contains(&attempts)
        || !(1..=10080).contains(&minutes)
    {
        return Err(invalid("invalid tasks or budget"));
    }
    Ok(())
}
