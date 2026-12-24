//! Owner-local goal declarations and historical direct confirmations. The
//! existing local snapshot cannot establish a rollback-resistant authority
//! watermark. The review never yields execution or current data permission.
use super::*;
use workgraph_schema::{
    goal_chain::{
        self as chain, ChainReport, CurrentGoal, GoalBoundary, GoalChainHost, GoalCriterion,
        GoalEffect, GoalKey, GoalLevel, GoalSpec, HostLookup, OwnerGoalDecision, OwnerGoalHead,
    },
    provenance::ScopedReference,
    EntityKind, EntityRef,
};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LocalGoalKey {
    pub id: Uuid,
    pub version: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GoalRecord {
    pub spec: GoalSpec,
    pub defined_by: String,
    pub proposed_revision: u64,
    pub confirmed_revision: Option<u64>,
    pub withdrawn_revision: Option<u64>,
    pub confirmed_ancestors: Vec<GoalKey>,
    pub binding: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum GoalCommand {
    Propose {
        revises: Option<LocalGoalKey>,
        level: GoalLevel,
        parent: Option<LocalGoalKey>,
        purpose: String,
        criteria: Vec<String>,
        effects: BTreeSet<GoalEffect>,
        max_starts: u64,
        planned_minutes: Option<u64>,
    },
    Approve {
        id: Uuid,
        version: u64,
    },
    Withdraw {
        id: Uuid,
        version: u64,
    },
}
impl GoalCommand {
    pub(super) fn action(&self) -> &'static str {
        match self {
            Self::Propose { .. } => "personal.goal.propose",
            Self::Approve { .. } => "personal.goal.approve",
            Self::Withdraw { .. } => "personal.goal.withdraw",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LoadedGoalState {
    Unmodeled,
    Pending,
    RecordedConfirmation,
    StaleParent,
    StaleVersion,
    Withdrawn,
}
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct GoalReview {
    pub read_only: bool,
    pub execution_authorization_issued: bool,
    pub trust_state: &'static str,
    pub observed_state: LoadedGoalState,
    pub report: ChainReport,
    pub record: Option<GoalRecord>,
}
#[derive(Debug)]
struct NoIndependentGoalHead;
impl GoalChainHost for NoIndependentGoalHead {
    fn head(&self) -> Option<OwnerGoalHead> {
        None
    }
    fn current_goal(&self, _head: &OwnerGoalHead, _id: &str) -> HostLookup<CurrentGoal> {
        HostLookup::Unavailable
    }
    fn latest_decision(
        &self,
        _head: &OwnerGoalHead,
        _key: &GoalKey,
    ) -> HostLookup<OwnerGoalDecision> {
        HostLookup::Unavailable
    }
    fn current_visible_data(
        &self,
        _head: &OwnerGoalHead,
        _entity: &EntityRef,
    ) -> HostLookup<ScopedReference> {
        HostLookup::Unavailable
    }
}
fn preceding(level: GoalLevel) -> Result<Option<GoalLevel>> {
    match level {
        GoalLevel::G0 => Ok(None),
        GoalLevel::G1 => Ok(Some(GoalLevel::G0)),
        GoalLevel::G2 => Ok(Some(GoalLevel::G1)),
        GoalLevel::G3 => Ok(Some(GoalLevel::G2)),
        _ => Err(invalid(
            "task and action goals are not configured in this pilot",
        )),
    }
}
fn local_key(owner: &str, id: LocalGoalKey) -> GoalKey {
    GoalKey {
        scope: owner.into(),
        id: id.id.to_string(),
        revision: id.version,
    }
}
fn plain(value: &str, max: usize) -> Result<()> {
    field(value, max)?;
    if value.trim() != value || value.chars().any(char::is_control) {
        return Err(invalid("goal fields need bounded plain text"));
    }
    Ok(())
}
fn contains(child: &GoalSpec, parent: &GoalSpec) -> bool {
    let (Some(c), Some(p)) = (&child.boundary, &parent.boundary) else {
        return false;
    };
    child.beneficiaries.is_subset(&parent.beneficiaries)
        && c.cost_owner == p.cost_owner
        && c.effects.is_subset(&p.effects)
        && c.max_starts <= p.max_starts
        && c.human_plan_minutes
            .zip(p.human_plan_minutes)
            .is_none_or(|(a, b)| a <= b)
        && c.data_refs.iter().all(|x| p.data_refs.contains(x))
}
impl GoalRecord {
    fn bound(spec: &GoalSpec, defined_by: &str, rev: u64) -> Result<String> {
        Ok(cordon_core::canonical_json_digest(
            &serde_json::json!({"schema":1,"spec":spec,"defined_by":defined_by,"proposed_revision":rev}),
        )?)
    }
}
impl Desk {
    fn project_origin_for_goal(&self, owner: &str) -> Result<ScopedReference> {
        let p = self.business().ok_or_else(absent)?;
        let e = self
            .events
            .iter()
            .find(|e| e.target == p.id && e.action == "personal.inbox.opc")
            .ok_or_else(absent)?;
        planner::origin(owner, EntityKind::Project, p.id, e.revision)
    }
    fn goal_record(&self, key: &GoalKey) -> Result<&GoalRecord> {
        self.goals
            .iter()
            .find(|g| g.spec.key == *key)
            .ok_or_else(absent)
    }
    fn latest_goal_at(&self, id: &str, rev: u64) -> Option<&GoalRecord> {
        self.goals
            .iter()
            .filter(|g| g.spec.key.id == id && g.proposed_revision <= rev)
            .max_by_key(|g| g.spec.key.revision)
    }
    fn confirmed_at(&self, key: &GoalKey, rev: u64) -> bool {
        self.latest_goal_at(&key.id, rev).is_some_and(|g| {
            g.spec.key == *key
                && g.confirmed_revision.is_some_and(|x| x <= rev)
                && g.withdrawn_revision.is_none_or(|x| x > rev)
        })
    }
    fn ancestor_keys(&self, spec: &GoalSpec, at: u64) -> Result<Vec<GoalKey>> {
        let mut current = spec;
        let mut path = Vec::new();
        while let Some(level) = preceding(current.level)? {
            let key = current
                .parent
                .as_ref()
                .ok_or_else(|| conflict("select the required parent level"))?;
            let parent = self.goal_record(key)?;
            if parent.spec.level != level
                || key.scope != current.key.scope
                || !self.confirmed_at(key, at)
                || !contains(current, &parent.spec)
                || key.id == current.key.id
            {
                return Err(conflict("parent goal version is stale, unconfirmed, withdrawn, or its boundaries would be expanded"));
            }
            path.push(key.clone());
            current = &parent.spec;
            if path.len() > 3 {
                return Err(invalid("goal hierarchy cycle"));
            }
        }
        if current.parent.is_some() {
            return Err(invalid("G0 cannot have a parent"));
        }
        path.reverse();
        Ok(path)
    }
    fn validate_goal_spec(&self, owner: &str, spec: &GoalSpec) -> Result<()> {
        if spec.key.scope != owner
            || !spec.key.valid()
            || Uuid::parse_str(&spec.key.id).is_err()
            || spec.beneficiaries != BTreeSet::from([owner.to_owned()])
            || spec.criteria.is_empty()
            || spec.criteria.len() > 10
        {
            return Err(invalid("invalid owner-local goal"));
        }
        plain(&spec.purpose, 500)?;
        for (i, c) in spec.criteria.iter().enumerate() {
            if c.id != format!("{}-criterion-{}", spec.key.id, i + 1) {
                return Err(invalid("invalid criterion ID"));
            }
            plain(&c.statement, 500)?;
        }
        let boundary = spec
            .boundary
            .as_ref()
            .ok_or_else(|| invalid("missing goal boundaries"))?;
        if boundary.cost_owner != owner
            || boundary.max_starts > 30
            || boundary.human_plan_minutes.is_some_and(|v| v > 10080)
            || boundary.data_refs != [self.project_origin_for_goal(owner)?]
        {
            return Err(invalid(
                "goal must stay within owner OPC and declared offline limits",
            ));
        }
        preceding(spec.level)?;
        Ok(())
    }
    pub(super) fn goal(&mut self, owner: &str, cmd: GoalCommand) -> Result<Uuid> {
        let revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| conflict("revision limit"))?;
        match cmd {
            GoalCommand::Propose {
                revises,
                level,
                parent,
                purpose,
                criteria,
                effects,
                max_starts,
                planned_minutes,
            } => {
                if self.goals.len() >= 256 {
                    return Err(conflict("goal history limit"));
                }
                let (id, version) = if let Some(prior) = revises {
                    let old = self.goal_record(&local_key(owner, prior))?;
                    if self
                        .latest_goal_at(&prior.id.to_string(), self.revision)
                        .is_none_or(|g| g.spec.key != old.spec.key)
                        || old.spec.level != level
                    {
                        return Err(conflict(
                            "revise the latest version without changing its level",
                        ));
                    }
                    (
                        prior.id,
                        prior
                            .version
                            .checked_add(1)
                            .ok_or_else(|| conflict("version limit"))?,
                    )
                } else {
                    (Uuid::new_v4(), 1)
                };
                let key = local_key(owner, LocalGoalKey { id, version });
                let spec = GoalSpec {
                    key,
                    level,
                    parent: parent.map(|v| local_key(owner, v)),
                    purpose: purpose.trim().into(),
                    beneficiaries: BTreeSet::from([owner.into()]),
                    criteria: criteria
                        .into_iter()
                        .enumerate()
                        .map(|(i, statement)| GoalCriterion {
                            id: format!("{}-criterion-{}", id, i + 1),
                            statement: statement.trim().into(),
                        })
                        .collect(),
                    boundary: Some(GoalBoundary {
                        effects,
                        data_refs: vec![self.project_origin_for_goal(owner)?],
                        max_starts,
                        human_plan_minutes: planned_minutes,
                        cost_owner: owner.into(),
                    }),
                };
                self.validate_goal_spec(owner, &spec)?;
                self.ancestor_keys(&spec, self.revision)?;
                let binding = GoalRecord::bound(&spec, owner, revision)?;
                self.goals.push(GoalRecord {
                    spec,
                    defined_by: owner.into(),
                    proposed_revision: revision,
                    confirmed_revision: None,
                    withdrawn_revision: None,
                    confirmed_ancestors: vec![],
                    binding,
                });
                Ok(id)
            }
            GoalCommand::Approve { id, version } => {
                let key = local_key(owner, LocalGoalKey { id, version });
                let record = self.goal_record(&key)?;
                if self
                    .latest_goal_at(&key.id, self.revision)
                    .is_none_or(|g| g.spec.key != key)
                    || record.confirmed_revision.is_some()
                    || record.withdrawn_revision.is_some()
                {
                    return Err(conflict("approve only a current pending declaration"));
                }
                let ancestors = self.ancestor_keys(&record.spec, self.revision)?;
                let record = self
                    .goals
                    .iter_mut()
                    .find(|g| g.spec.key == key)
                    .ok_or_else(absent)?;
                record.confirmed_revision = Some(revision);
                record.confirmed_ancestors = ancestors;
                Ok(id)
            }
            GoalCommand::Withdraw { id, version } => {
                let key = local_key(owner, LocalGoalKey { id, version });
                if self
                    .latest_goal_at(&key.id, self.revision)
                    .is_none_or(|g| g.spec.key != key || g.withdrawn_revision.is_some())
                {
                    return Err(conflict(
                        "withdraw only a current, unwithdrawn goal revision",
                    ));
                }
                let record = self
                    .goals
                    .iter_mut()
                    .find(|g| g.spec.key == key)
                    .ok_or_else(absent)?;
                record.withdrawn_revision = Some(revision);
                Ok(id)
            }
        }
    }
    pub fn goal_review(&self, owner: &str, selection: Option<LocalGoalKey>) -> Result<GoalReview> {
        let record = selection
            .map(|v| self.goal_record(&local_key(owner, v)))
            .transpose()?;
        let observed_state = if let Some(r) = record {
            if r.withdrawn_revision.is_some() {
                LoadedGoalState::Withdrawn
            } else if self
                .latest_goal_at(&r.spec.key.id, self.revision)
                .is_none_or(|g| g.spec.key != r.spec.key)
            {
                LoadedGoalState::StaleVersion
            } else if self.ancestor_keys(&r.spec, self.revision).is_err() {
                LoadedGoalState::StaleParent
            } else if r.confirmed_revision.is_some() {
                LoadedGoalState::RecordedConfirmation
            } else {
                LoadedGoalState::Pending
            }
        } else {
            LoadedGoalState::Unmodeled
        };
        let report = chain::inspect_chain(record.map(|x| &x.spec.key), &NoIndependentGoalHead);
        Ok(GoalReview {
            read_only: true,
            execution_authorization_issued: report.execution_authorization_issued(),
            trust_state: "independent_head_unavailable",
            observed_state,
            report,
            record: record.cloned(),
        })
    }
    pub(super) fn validate_goals(&self, owner: &str, ids: &mut BTreeSet<Uuid>) -> Result<()> {
        if self.goals.len() > 256 {
            return Err(invalid("too many goal versions"));
        }
        let mut events = BTreeSet::new();
        let mut versions: BTreeMap<String, (u64, u64, GoalLevel)> = BTreeMap::new();
        let check_event = |revision: u64, action: &str, id: Uuid| -> Result<()> {
            if revision == 0
                || !self
                    .events
                    .get(revision as usize - 1)
                    .is_some_and(|e| e.revision == revision && e.action == action && e.target == id)
            {
                return Err(invalid("missing goal event"));
            }
            Ok(())
        };
        for r in &self.goals {
            self.validate_goal_spec(owner, &r.spec)?;
            let id = Uuid::parse_str(&r.spec.key.id).map_err(|_| invalid("invalid goal ID"))?;
            match versions.get(&r.spec.key.id) {
                Some((version, proposed, level))
                    if version.checked_add(1) == Some(r.spec.key.revision)
                        && *proposed < r.proposed_revision
                        && *level == r.spec.level => {}
                None if r.spec.key.revision == 1 && ids.insert(id) => {}
                _ => return Err(invalid("invalid goal history")),
            }
            versions.insert(
                r.spec.key.id.clone(),
                (r.spec.key.revision, r.proposed_revision, r.spec.level),
            );
            if r.defined_by != owner
                || r.proposed_revision == 0
                || r.proposed_revision > self.revision
                || r.binding != GoalRecord::bound(&r.spec, owner, r.proposed_revision)?
                || !events.insert(r.proposed_revision)
            {
                return Err(invalid("invalid goal provenance"));
            }
            check_event(r.proposed_revision, "personal.goal.propose", id)?;
            self.ancestor_keys(&r.spec, r.proposed_revision - 1)?;
            if let Some(confirmed) = r.confirmed_revision {
                if confirmed <= r.proposed_revision
                    || !events.insert(confirmed)
                    || self
                        .latest_goal_at(&r.spec.key.id, confirmed - 1)
                        .is_none_or(|g| g.spec.key != r.spec.key)
                    || r.confirmed_ancestors != self.ancestor_keys(&r.spec, confirmed - 1)?
                {
                    return Err(invalid("invalid recorded goal confirmation"));
                }
                check_event(confirmed, "personal.goal.approve", id)?;
            } else if !r.confirmed_ancestors.is_empty() {
                return Err(invalid("unconfirmed ancestor binding"));
            }
            if let Some(withdrawn) = r.withdrawn_revision {
                if withdrawn <= r.confirmed_revision.unwrap_or(r.proposed_revision)
                    || !events.insert(withdrawn)
                    || self
                        .latest_goal_at(&r.spec.key.id, withdrawn - 1)
                        .is_none_or(|g| g.spec.key != r.spec.key)
                {
                    return Err(invalid("invalid recorded goal withdrawal"));
                }
                check_event(withdrawn, "personal.goal.withdraw", id)?;
            }
        }
        if self
            .events
            .iter()
            .any(|e| e.action.starts_with("personal.goal.") && !events.contains(&e.revision))
        {
            return Err(invalid("goal event without version record"));
        }
        Ok(())
    }
}
