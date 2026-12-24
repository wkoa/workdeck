//! Read-only evidence views. No policy activation, billing, external model,
//! authorization or acceptance action lives here.
use super::*;
use pair::{Basis, ComparablePair, DeliveryObservation, Frame, Population, Reading, Unit};
use waybook_eval::{governed_replay as replay, paired_observations as pair};

#[derive(Debug, Clone, Serialize)]
pub struct RoundObservation {
    pub round_id: Uuid,
    pub goal: String,
    pub attempts_used: u32,
    pub actual_minutes: Option<u32>,
    pub monetary_minor: Option<u64>,
    pub closed_revision: u64,
    /// Only the selected one-brief delivery; not all external obligations.
    pub fully_attested: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct MetricComparison {
    pub result: Option<ComparablePair>,
    pub gap: Option<String>,
}
impl MetricComparison {
    fn gap(gap: &str) -> Self {
        Self {
            result: None,
            gap: Some(gap.into()),
        }
    }
    fn compare(a: &DeliveryObservation, b: &DeliveryObservation) -> Self {
        match pair::compare_pair(a, b) {
            Ok(result) => Self {
                result: Some(result),
                gap: None,
            },
            Err(reason) => Self {
                result: None,
                gap: serde_json::to_value(reason)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned)),
            },
        }
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct RoundComparison {
    pub read_only: bool,
    pub action_taken: bool,
    pub evidence_kind: &'static str,
    pub before: RoundObservation,
    pub after: RoundObservation,
    pub scope_gap: Option<&'static str>,
    pub starts: MetricComparison,
    pub minutes: MetricComparison,
    pub monetary: MetricComparison,
}
struct Single<'a> {
    contract: &'a Contract,
    frozen: &'a FrozenTask,
    attestation: &'a Attestation,
    run: &'a Run,
}
impl Desk {
    fn closed_governed(&self, id: Uuid) -> Result<(&Round, &Review, &Contract)> {
        let r = self.rounds.iter().find(|r| r.id == id).ok_or_else(absent)?;
        Ok((
            r,
            r.closed
                .as_ref()
                .ok_or_else(|| conflict("round not closed"))?,
            r.contract
                .as_ref()
                .ok_or_else(|| conflict("missing governed contract"))?,
        ))
    }
    fn single<'a>(
        &'a self,
        r: &'a Round,
        c: &'a Review,
        contract: &'a Contract,
    ) -> Option<Single<'a>> {
        if r.tasks.len() != 1
            || c.accepted != r.tasks
            || !c.carry.is_empty()
            || !c.cancelled.is_empty()
            || contract.frozen.len() != 1
            || contract.attestations.len() != 1
            || r.attempts.used == 0
        {
            return None;
        }
        let f = contract.frozen.first()?;
        let a = contract.attestations.first()?;
        let run = self
            .business()?
            .tasks
            .iter()
            .find(|t| t.id == f.task_id)?
            .runs
            .iter()
            .find(|run| run.id == a.run_id)?;
        let draft = run.draft.as_ref()?;
        let checks = release::checks(&f.brief, draft);
        if checks.get("coverage") != Some(&true) || checks.get("routing") != Some(&true) {
            return None;
        }
        if a.task_id != f.task_id
            || a.artifact_id != run.artifact_id
            || a.reviewer != contract.owner
            || run.status != RunStatus::Accepted
            || run.input != f.brief
            || run.mode != ExecutionMode::Rules
        {
            return None;
        }
        Some(Single {
            contract,
            frozen: f,
            attestation: a,
            run,
        })
    }
    fn frame(
        &self,
        r: &Round,
        c: &Review,
        s: &Single<'_>,
        population: Population,
        unit: Unit,
    ) -> Result<Frame> {
        let brief = &s.frozen.brief;
        let mut source_shape = brief
            .changes
            .iter()
            .map(|x| serde_json::json!([x.group, x.verification, x.route()]).to_string())
            .collect::<Vec<_>>();
        source_shape.sort();
        // Match declared goal, acceptance rubric, constraints, language, source
        // counts and routing shape. Never claim equal task difficulty.
        let protocol = cordon_core::canonical_json_digest(&serde_json::json!({
            "schema":"release-brief-v1","round_goal":r.goal.trim(),"project":self.business().ok_or_else(absent)?.id,
            "accounted":s.contract.expectation.is_some(),"has_note_origin":s.contract.expectation.as_ref().is_some_and(|e|e.source_note.is_some()),
            "goal":brief.goal,"criteria":brief.acceptance,"constraints":brief.constraints,
            "language":brief.language,"source_shape":source_shape,"attempt_limit":r.attempts.limit,"planned_minutes":r.minutes
        }))?;
        let a = self
            .events
            .get(r.opened as usize - 1)
            .ok_or_else(absent)?
            .at
            .format("%Y-%m");
        let b = self
            .events
            .get(c.revision as usize - 1)
            .ok_or_else(absent)?
            .at
            .format("%Y-%m");
        Ok(Frame {
            workspace: s.contract.owner.clone(),
            work_family: "offline_release_brief".into(),
            input_revision: protocol,
            boundary: "one_selected_governed_delivery_and_round_retries".into(),
            period: format!("{a}/{b}"),
            unit,
            population,
            quality_rubric_revision: "frozen_release_structure_v1".into(),
            required_checks: BTreeSet::from([
                "coverage".into(),
                "routing".into(),
                "owner_attested".into(),
            ]),
        })
    }
    fn observation(
        &self,
        r: &Round,
        c: &Review,
        s: &Single<'_>,
        population: Population,
        unit: Unit,
    ) -> Result<DeliveryObservation> {
        let frame = self.frame(r, c, s, population, unit.clone())?;
        let draft = s.run.draft.as_ref().ok_or_else(absent)?;
        let checks = release::checks(&s.frozen.brief, draft);
        let reading = match unit {
            Unit::Starts => Reading::Known {
                amount: u64::from(r.attempts.used),
                basis: Basis::Measured,
                method: "registered_start_events".into(),
                receipt: format!("{}:r{}:starts", r.id, c.revision),
            },
            Unit::Minutes => c
                .actual_minutes
                .map(|amount| Reading::Known {
                    amount: u64::from(amount),
                    basis: Basis::SelfReported,
                    method: "owner_round_minutes".into(),
                    receipt: format!("{}:r{}:minutes", r.id, c.revision),
                })
                .unwrap_or(Reading::Unknown),
            _ => Reading::Unknown,
        };
        Ok(DeliveryObservation {
            frame,
            delivery_id: s.attestation.artifact_id.to_string(),
            observation_id: format!("{}:r{}", r.id, c.revision),
            quality_receipt: format!("{}:r{}", s.attestation.artifact_id, s.attestation.revision),
            quality: BTreeMap::from([
                ("coverage".into(), checks.get("coverage") == Some(&true)),
                ("routing".into(), checks.get("routing") == Some(&true)),
                ("owner_attested".into(), true),
            ]),
            reading,
        })
    }
    pub fn compare_rounds(
        &self,
        before_id: Uuid,
        after_id: Uuid,
        demo: bool,
    ) -> Result<RoundComparison> {
        let (a, ac, ag) = self.closed_governed(before_id)?;
        let (b, bc, bg) = self.closed_governed(after_id)?;
        let left = self.single(a, ac, ag);
        let right = self.single(b, bc, bg);
        let row = |r: &Round, c: &Review, fully_attested: bool| RoundObservation {
            round_id: r.id,
            goal: r.goal.clone(),
            attempts_used: r.attempts.used,
            actual_minutes: c.actual_minutes,
            monetary_minor: None,
            closed_revision: c.revision,
            fully_attested,
        };
        let fixture = demo
            || ag.frozen.iter().chain(&bg.frozen).any(|x| {
                [Language::En, Language::Zh]
                    .iter()
                    .any(|lang| Brief::sample(*lang).changes == x.brief.changes)
            });
        let population = if fixture {
            Population::Fixture
        } else {
            Population::Operational
        };
        let mut output = RoundComparison {
            read_only: true,
            action_taken: false,
            evidence_kind: if fixture {
                "synthetic_fixture_only"
            } else {
                "workspace_records"
            },
            before: row(a, ac, left.is_some()),
            after: row(b, bc, right.is_some()),
            scope_gap: None,
            starts: MetricComparison::gap("not_single_attested_delivery"),
            minutes: MetricComparison::gap("not_single_attested_delivery"),
            monetary: MetricComparison::gap("unknown_value"),
        };
        let reason = if before_id == after_id {
            Some("duplicate_round")
        } else if ac.revision >= bc.revision {
            Some("reverse_order")
        } else if let (Some(x), Some(y)) = (&left, &right) {
            let normalize = |v: &str| {
                v.chars()
                    .filter(|c| c.is_alphanumeric())
                    .flat_map(char::to_lowercase)
                    .collect::<String>()
            };
            let family = x
                .frozen
                .brief
                .changes
                .iter()
                .map(|v| normalize(&v.text))
                .collect::<BTreeSet<_>>();
            if x.frozen.task_id == y.frozen.task_id
                || y.frozen
                    .brief
                    .changes
                    .iter()
                    .any(|v| family.contains(&normalize(&v.text)))
            {
                Some("not_distinct_material")
            } else if self.frame(a, ac, x, population, Unit::Starts)?
                != self.frame(b, bc, y, population, Unit::Starts)?
            {
                Some("frame_mismatch")
            } else {
                output.starts = MetricComparison::compare(
                    &self.observation(a, ac, x, population, Unit::Starts)?,
                    &self.observation(b, bc, y, population, Unit::Starts)?,
                );
                output.minutes = MetricComparison::compare(
                    &self.observation(a, ac, x, population, Unit::Minutes)?,
                    &self.observation(b, bc, y, population, Unit::Minutes)?,
                );
                None
            }
        } else {
            Some("not_single_attested_delivery")
        };
        if let Some(gap) = reason {
            output.scope_gap = Some(gap);
            output.starts = MetricComparison::gap(gap);
            output.minutes = MetricComparison::gap(gap);
        }
        Ok(output)
    }
    pub fn actual_improvement_preview(&self, id: Uuid, demo: bool) -> Result<ImprovementPreview> {
        let (r, _, c) = self.closed_governed(id)?;
        let fixture = demo
            || c.frozen.iter().any(|x| {
                [Language::En, Language::Zh]
                    .iter()
                    .any(|lang| Brief::sample(*lang).changes == x.brief.changes)
            });
        // A signed round is not an approved replay dataset. Workdeck has no
        // independent frozen roster/allowed edit grant for governed RSI yet.
        Ok(ImprovementPreview {
            read_only: true,
            action_taken: false,
            evidence_kind: if fixture {
                "synthetic_fixture_only"
            } else {
                "workspace_records"
            },
            round_id: Some(id),
            goal_revision: Some(r.opened),
            state: replay::State::InsufficientEvidence,
            blockers: vec![
                "independent_dataset_not_approved",
                "allowed_edit_not_approved",
                "separate_review_required",
            ],
            comparison: None,
            drift_check: None,
            fixture_context: None,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ImprovementPreview {
    pub read_only: bool,
    pub action_taken: bool,
    pub evidence_kind: &'static str,
    pub round_id: Option<Uuid>,
    pub goal_revision: Option<u64>,
    pub state: replay::State,
    pub blockers: Vec<&'static str>,
    pub comparison: Option<waybook_eval::improvement::Comparison>,
    pub drift_check: Option<replay::Preview>,
    pub fixture_context: Option<FixtureContext>,
}
#[derive(Debug, Clone, Serialize)]
pub struct FixtureContext {
    pub goal_revision: u64,
    pub rubric: String,
    pub evaluation_revision: u64,
    pub dataset_revision: u64,
    pub edit_kind: &'static str,
}

pub fn fixture_improvement_preview() -> Result<ImprovementPreview> {
    #[derive(Deserialize)]
    struct Fixture {
        contract: replay::FrozenContract,
        edit: replay::BoundedEdit,
        available: BTreeSet<replay::Ref>,
        observations: Vec<replay::RunObservation>,
    }
    let f: Fixture = serde_json::from_str(include_str!("fixtures/governed-replay.json"))
        .map_err(|_| invalid("invalid synthetic replay fixture"))?;
    let result = replay::preview(
        &f.contract,
        &f.contract,
        &f.edit,
        &f.available,
        &f.observations,
    );
    let mut changed = f.contract.clone();
    changed.cost_owner = "different-owner".into();
    let drift_check = replay::preview(
        &f.contract,
        &changed,
        &f.edit,
        &f.available,
        &f.observations,
    );
    Ok(ImprovementPreview {
        read_only: true,
        action_taken: false,
        evidence_kind: "synthetic_fixture_only",
        round_id: None,
        goal_revision: None,
        state: result.state,
        blockers: vec!["synthetic_fixture_only", "separate_review_required"],
        comparison: result.comparison,
        drift_check: Some(drift_check),
        fixture_context: Some(FixtureContext {
            goal_revision: f.contract.goal.revision,
            rubric: f.contract.key.rubric,
            evaluation_revision: f.contract.key.revision,
            dataset_revision: f.contract.dataset.revision,
            edit_kind: match f.edit {
                replay::BoundedEdit::Presentation(_) => "presentation",
                replay::BoundedEdit::Classification(_) => "classification",
                replay::BoundedEdit::ClarificationOrder(_) => "clarification_order",
            },
        }),
    })
}
