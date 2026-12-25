use std::collections::BTreeSet;
use uuid::Uuid;
use workdeck_core::personal::*;
use workdeck_core::{TaskStatus, WorkdeckConfig, WorkdeckError, WorkdeckState};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const OWNER: &str = "user-alice";

fn submit(s: &WorkdeckState, cmd: Command) -> Result<Uuid> {
    let expected_revision = s.personal_desk(OWNER)?.revision;
    Ok(s.submit_personal(
        OWNER,
        Mutation {
            request_id: Uuid::new_v4(),
            expected_revision,
            command: cmd,
        },
        |_| Ok(()),
    )?
    .0
    .target)
}
fn open(s: &WorkdeckState) -> Result<Uuid> {
    submit(
        s,
        Command::Project {
            name: "Pilot".into(),
        },
    )
}
fn start(s: &WorkdeckState, task_id: Uuid) -> Result<Run> {
    let id = submit(
        s,
        Command::Start {
            task_id,
            mode: ExecutionMode::Rules,
            model: None,
        },
    )?;
    let desk = s.personal_desk(OWNER)?;
    Ok(desk
        .project_for_run(id)?
        .tasks
        .iter()
        .flat_map(|t| &t.runs)
        .find(|x| x.id == id)
        .ok_or("missing run")?
        .clone())
}
fn plan(s: &WorkdeckState, project_id: Uuid) -> Result<Uuid> {
    submit(
        s,
        Command::Plan {
            project_id,
            brief: Brief::sample(Language::Zh),
        },
    )
}
fn accept(s: &WorkdeckState, run: &Run) -> Result<Uuid> {
    submit(
        s,
        Command::Accept {
            run_id: run.id,
            artifact_id: run.artifact_id,
            confirmed: true,
        },
    )
}

#[test]
fn two_generations_require_replay_and_human_activation_then_rollback() -> Result {
    let s = WorkdeckState::with_demo_seed()?;
    let project_id = open(&s)?;
    let separate = open(&s)?;
    let id = plan(&s, project_id)?;
    let d1 = start(&s, id)?;
    let before = d1.draft.as_ref().ok_or("missing draft")?;
    assert_eq!(before.entries.len(), 6);
    assert_eq!(
        before
            .entries
            .iter()
            .filter(|x| x.group == Group::Pending)
            .count(),
        2
    );
    assert!(!before.markdown.contains("验收记录 R4"));
    assert!(submit(
        &s,
        Command::Reflect {
            run_id: d1.id,
            rule: None
        }
    )
    .is_err());
    submit(
        &s,
        Command::Return {
            run_id: d1.id,
            artifact_id: d1.artifact_id,
            feedback: Feedback {
                reason: "Show the basis for each note".into(),
                change: Some(Rule::InlineEvidence),
                replay_after_acceptance: true,
            },
        },
    )?;
    let d2 = start(&s, id)?;
    assert_eq!(d2.number, 2);
    assert!(d2
        .draft
        .as_ref()
        .ok_or("missing D2")?
        .markdown
        .contains("验收记录 R4"));
    assert!(accept(&s, &d1).is_err());
    assert!(submit(
        &s,
        Command::Accept {
            run_id: d2.id,
            artifact_id: d1.artifact_id,
            confirmed: true
        }
    )
    .is_err());
    accept(&s, &d2)?;
    let desk = s.personal_desk(OWNER)?;
    let project = desk.project_for_run(d2.id)?;
    assert_eq!(project.current()?.version, 1);
    assert_eq!(project.tasks[0].status, TaskStatus::Done);
    let trial = &project.proposals[0];
    assert!(trial.comparison.reviewable());
    assert_eq!(trial.comparison.cases.len(), 2);
    assert!(trial.comparison.passed_after > trial.comparison.passed_before);
    submit(
        &s,
        Command::Decide {
            project_id,
            proposal_id: trial.id,
            enable: true,
        },
    )?;
    // Reopening and rerunning the next project must not inherit this preference.
    let other = start(&s, plan(&s, separate)?)?;
    assert!(other.rules.is_empty());
    let mut input = Brief::sample(Language::En);
    input.title = "Release B".into();
    let job = submit(
        &s,
        Command::Plan {
            project_id,
            brief: input,
        },
    )?;
    let next = start(&s, job)?;
    assert_eq!(next.policy_version, 2);
    assert!(next.rules.contains(&Rule::InlineEvidence));
    accept(&s, &next)?;
    let idea = submit(
        &s,
        Command::Reflect {
            run_id: next.id,
            rule: None,
        },
    )?;
    let desk = s.personal_desk(OWNER)?;
    assert_eq!(desk.projects[0].proposals[1].comparison.cases.len(), 3);
    submit(
        &s,
        Command::Decide {
            project_id,
            proposal_id: idea,
            enable: true,
        },
    )?;
    let fresh = WorkdeckState::new(WorkdeckConfig::default())?;
    fresh.restore_snapshot(serde_json::from_slice(&serde_json::to_vec(
        &s.export_snapshot()?,
    )?)?)?;
    assert_eq!(fresh.personal_desk(OWNER)?, s.personal_desk(OWNER)?);
    let applied = start(&fresh, plan(&fresh, project_id)?)?;
    assert_eq!(applied.policy_version, 3);
    assert_eq!(applied.rules.len(), 2);
    submit(
        &fresh,
        Command::Rollback {
            project_id,
            version: 1,
        },
    )?;
    let rolled = start(&fresh, plan(&fresh, project_id)?)?;
    assert_eq!(rolled.policy_version, 4);
    assert!(rolled.rules.is_empty());
    let history = fresh.personal_desk(OWNER)?;
    assert_eq!(history.projects[0].tasks[0].runs[0].draft, d1.draft);
    assert!(fresh.personal_desk("user-bob")?.projects.is_empty());
    Ok(())
}

#[test]
fn failed_save_does_not_leak_and_retries_cannot_duplicate_work() -> Result {
    let s = WorkdeckState::with_demo_seed()?;
    let mut m = Mutation {
        request_id: Uuid::new_v4(),
        expected_revision: 0,
        command: Command::Project { name: "A".into() },
    };
    assert!(s
        .submit_personal(OWNER, m.clone(), |_| Err(WorkdeckError::Internal(
            "disk full".into()
        )))
        .is_err());
    assert_eq!(s.personal_desk(OWNER)?, Desk::default());
    let (receipt, replay) = s.submit_personal(OWNER, m.clone(), |_| Ok(()))?;
    assert!(!replay);
    assert_eq!(
        s.submit_personal(OWNER, m.clone(), |_| Ok(()))?,
        (receipt, true)
    );
    m.command = Command::Project {
        name: "B".to_owned(),
    };
    assert!(matches!(
        s.submit_personal(OWNER, m.clone(), |_| Ok(())),
        Err(WorkdeckError::Conflict(_))
    ));
    m.request_id = Uuid::new_v4();
    assert!(s.submit_personal(OWNER, m, |_| Ok(())).is_err());
    assert_eq!(s.personal_desk(OWNER)?.projects.len(), 1);
    Ok(())
}

#[test]
fn failure_cancellation_and_restart_never_promote_an_external_result() -> Result {
    let s = WorkdeckState::with_demo_seed()?;
    let project_id = open(&s)?;
    let task_id = plan(&s, project_id)?;
    let run_id = submit(
        &s,
        Command::Start {
            task_id,
            mode: ExecutionMode::Magpie,
            model: Some("sample".into()),
        },
    )?;
    let target = WorkdeckState::new(WorkdeckConfig::default())?;
    target.restore_snapshot(s.export_snapshot()?)?;
    let desk = target.personal_desk(OWNER)?;
    let run = &desk.projects[0].tasks[0].runs[0];
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(run.note.as_deref(), Some("interrupted"));
    submit(&s, Command::Cancel { task_id })?;
    assert!(s
        .finish_personal(OWNER, run_id, Ok("late".into()), |_| Ok(()))
        .is_err());
    assert!(s
        .finish_personal("user-bob", run_id, Ok("other".into()), |_| Ok(()))
        .is_err());
    assert!(s.personal_desk(OWNER)?.projects[0].tasks[0].cancelled);
    Ok(())
}

#[test]
fn no_gain_and_stale_trials_cannot_publish() -> Result {
    let s = WorkdeckState::with_demo_seed()?;
    let project_id = open(&s)?;
    let mut input = Brief::sample(Language::En);
    input.changes.truncate(2);
    let task_id = submit(
        &s,
        Command::Plan {
            project_id,
            brief: input,
        },
    )?;
    let run = start(&s, task_id)?;
    accept(&s, &run)?;
    let id = submit(
        &s,
        Command::Reflect {
            run_id: run.id,
            rule: Some(Rule::RisksFirst),
        },
    )?;
    assert!(submit(
        &s,
        Command::Decide {
            project_id,
            proposal_id: id,
            enable: true
        }
    )
    .is_err());
    let id = submit(
        &s,
        Command::Reflect {
            run_id: run.id,
            rule: Some(Rule::InlineEvidence),
        },
    )?;
    let other = start(&s, plan(&s, project_id)?)?;
    accept(&s, &other)?;
    assert!(submit(
        &s,
        Command::Decide {
            project_id,
            proposal_id: id,
            enable: true
        }
    )
    .is_err());
    assert_eq!(s.personal_desk(OWNER)?.projects[0].current()?.version, 1);
    Ok(())
}

#[test]
fn live_first_reviews_block_promotion_after_a_regression() -> Result {
    use waybook_eval::improvement::Observation;
    let s = WorkdeckState::with_demo_seed()?;
    let project_id = open(&s)?;
    let sample = start(&s, plan(&s, project_id)?)?;
    accept(&s, &sample)?;
    let run = |case: usize| -> Result<Run> {
        let mut brief = Brief::sample(Language::En);
        brief.changes[0].text = format!("Real example {case}");
        start(&s, submit(&s, Command::Plan { project_id, brief })?)
    };
    for i in 0..3 {
        accept(&s, &run(i)?)?;
    }
    let first = submit(
        &s,
        Command::Reflect {
            run_id: sample.id,
            rule: None,
        },
    )?;
    submit(
        &s,
        Command::Decide {
            project_id,
            proposal_id: first,
            enable: true,
        },
    )?;
    let t = run(3)?;
    accept(&s, &t)?;
    accept(&s, &run(3)?)?;
    for i in 4..6 {
        let r = run(i)?;
        submit(
            &s,
            Command::Return {
                run_id: r.id,
                artifact_id: r.artifact_id,
                feedback: Feedback {
                    reason: "Revise".into(),
                    change: None,
                    replay_after_acceptance: false,
                },
            },
        )?;
    }
    let health = s.personal_desk(OWNER)?.projects[0].outcomes();
    assert_eq!((health.previous.count(), health.current.count()), (3, 3));
    assert_eq!(health.current.returned, 2);
    assert_eq!(health.observation, Observation::ReviewRegression);
    let next = submit(
        &s,
        Command::Reflect {
            run_id: t.id,
            rule: None,
        },
    )?;
    assert!(submit(
        &s,
        Command::Decide {
            project_id,
            proposal_id: next,
            enable: true
        }
    )
    .is_err());
    submit(
        &s,
        Command::Rollback {
            project_id,
            version: 1,
        },
    )?;
    assert_eq!(
        s.personal_desk(OWNER)?.projects[0].outcomes().observation,
        Observation::Collecting
    );
    Ok(())
}

#[test]
fn opt_in_replays_compound_but_never_bank_an_approval() -> Result {
    let s = WorkdeckState::with_demo_seed()?;
    let project_id = open(&s)?;
    submit(
        &s,
        Command::Observe {
            project_id,
            enabled: true,
        },
    )?;
    for n in 1..=3 {
        let r = start(&s, plan(&s, project_id)?)?;
        accept(&s, &r)?;
        let desk = s.personal_desk(OWNER)?;
        let p = &desk.projects[0];
        assert_eq!(p.current()?.version, n);
        assert_eq!(p.proposals.len(), n as usize);
        let trial = p.proposals.last().ok_or("missing comparison")?;
        assert_eq!(trial.state, ProposalState::Pending);
        assert_eq!(trial.base_version, n);
        assert!(trial.comparison.reviewable());
        assert_eq!(trial.comparison.cases.len(), n as usize + 1);
        submit(
            &s,
            Command::Decide {
                project_id,
                proposal_id: trial.id,
                enable: true,
            },
        )?;
    }
    let r = start(&s, plan(&s, project_id)?)?;
    accept(&s, &r)?;
    assert_eq!(r.rules.len(), 3);
    assert_eq!(s.personal_desk(OWNER)?.projects[0].proposals.len(), 3);
    submit(
        &s,
        Command::Observe {
            project_id,
            enabled: false,
        },
    )?;
    submit(
        &s,
        Command::Rollback {
            project_id,
            version: 1,
        },
    )?;
    let r = start(&s, plan(&s, project_id)?)?;
    accept(&s, &r)?;
    assert_eq!(s.personal_desk(OWNER)?.projects[0].proposals.len(), 3);
    Ok(())
}

#[tokio::test]
async fn workflow_observations_keep_operator_notes_private_and_never_apply_changes() -> Result {
    let s = WorkdeckState::with_demo_seed()?;
    let ctx = s.default_operator_context();
    let before = s.list_sops();
    let id = "android-panel-triage";
    for approved in [true, false, false] {
        let suspended = s
            .run_sop(id, workdeck_core::DEMO_PANEL_ID, None, ctx.clone())
            .await?;
        assert!(suspended.suspended);
        s.resume_sop(
            suspended.trace.run_id,
            approved,
            Some("private review note".into()),
            false,
            ctx.clone(),
        )
        .await?;
    }
    let observations = s.sop_observations()?;
    assert_eq!(observations.len(), 4);
    let o = observations
        .iter()
        .find(|o| o.sop_id == id)
        .ok_or("missing report")?;
    assert_eq!((o.runs, o.interventions, o.rejections), (3, 2, 2));
    assert!(o.suggestions.iter().any(|s| s.target == "approve_restart"));
    assert!(!serde_json::to_string(o)?.contains("private review note"));
    assert_eq!(
        serde_json::to_value(s.list_sops())?,
        serde_json::to_value(before)?
    );
    Ok(())
}

#[test]
fn failed_bootstrap_can_be_retried_without_losing_the_owner() -> Result {
    let state = WorkdeckState::new(WorkdeckConfig::default())?;
    let setup = |fail: bool| {
        state.bootstrap_with_preferences(
            "Team".into(),
            "owner@example.com".into(),
            "Owner".into(),
            Uuid::new_v4().to_string(),
            true,
            |candidate| {
                assert!(candidate.initialized);
                if fail {
                    Err(WorkdeckError::Internal("disk full".into()))
                } else {
                    Ok(())
                }
            },
        )
    };
    assert!(setup(true).is_err());
    assert!(!state.is_initialized()?);
    assert!(state.list_users()?.is_empty());
    let owner = setup(false)?;
    assert!(state.prefer_personal(&owner.id)?);
    Ok(())
}

fn open_round(s: &WorkdeckState, tasks: Vec<Uuid>) -> Result<Uuid> {
    submit(
        s,
        Command::Round {
            input: RoundCommand::Open {
                goal: "Review a release".into(),
                tasks,
                attempts: 1,
                minutes: 30,
            },
        },
    )
}
fn close_round(s: &WorkdeckState, id: Uuid) -> Result<Uuid> {
    submit(
        s,
        Command::Round {
            input: RoundCommand::Close {
                id,
                actual_minutes: None,
                lesson: "Verify all evidence".into(),
                next: "Compare new inputs".into(),
            },
        },
    )
}

#[test]
fn round_limits_survive_retry_carry_and_restore() -> Result {
    let s = WorkdeckState::with_demo_seed()?;
    let opc = submit(
        &s,
        Command::Inbox {
            input: InboxCommand::OpenOpc,
        },
    )?;
    let other = plan(&s, open(&s)?)?;
    let a = plan(&s, opc)?;
    let b = plan(&s, opc)?;
    let c = plan(&s, opc)?;
    assert!(open_round(&s, vec![a, a]).is_err());
    assert!(open_round(&s, vec![other]).is_err());
    let round = open_round(&s, vec![a, b])?;
    assert!(open_round(&s, vec![c]).is_err());
    assert!(start(&s, c).is_err());
    start(&s, other)?;
    let mutation = Mutation {
        request_id: Uuid::new_v4(),
        expected_revision: s.personal_desk(OWNER)?.revision,
        command: Command::Start {
            task_id: a,
            mode: ExecutionMode::Rules,
            model: None,
        },
    };
    assert!(s
        .submit_personal(OWNER, mutation.clone(), |_| Err(WorkdeckError::Internal(
            "disk".into()
        )))
        .is_err());
    let (receipt, _) = s.submit_personal(OWNER, mutation.clone(), |_| Ok(()))?;
    assert_eq!(
        s.submit_personal(OWNER, mutation, |_| Ok(()))?,
        (receipt.clone(), true)
    );
    assert!(start(&s, b).is_err());
    let desk = s.personal_desk(OWNER)?;
    assert_eq!(desk.rounds[0].attempts.used, 1);
    let task = desk
        .project_for_run(receipt.target)?
        .tasks
        .iter()
        .find(|t| t.id == a)
        .ok_or("a")?;
    accept(&s, &task.runs[0])?;
    close_round(&s, round)?;
    assert!(close_round(&s, round).is_err());
    let closed = s.personal_desk(OWNER)?.rounds[0]
        .closed
        .clone()
        .ok_or("review")?;
    assert_eq!(closed.accepted, [a]);
    assert_eq!(closed.carry, [b]);
    assert!(closed.actual_minutes.is_none());
    assert!(open_round(&s, vec![a]).is_err());
    let two = open_round(&s, vec![b, c])?;
    submit(&s, Command::Cancel { task_id: c })?;
    accept(&s, &start(&s, b)?)?;
    close_round(&s, two)?;
    let fresh = WorkdeckState::new(WorkdeckConfig::default())?;
    fresh.restore_snapshot(s.export_snapshot()?)?;
    let d = fresh.personal_desk(OWNER)?;
    assert_eq!(d.rounds[0].closed.as_ref(), Some(&closed));
    assert_eq!(d.rounds[1].closed.as_ref().ok_or("review")?.cancelled, [c]);
    assert_eq!(
        d.capabilities()?
            .iter()
            .find(|n| n.key == "adapt")
            .ok_or("missing")?
            .observed,
        1
    );
    assert!(fresh.personal_desk("user-bob")?.rounds.is_empty());
    let mut invalid = serde_json::to_value(s.export_snapshot()?)?;
    invalid["personal"]["owners"][OWNER]["rounds"][0]["attempts"]["used"] = serde_json::json!(0);
    assert!(fresh
        .restore_snapshot(serde_json::from_value(invalid)?)
        .is_err());
    Ok(())
}

#[test]
fn round_does_not_unlock_from_unreviewed_or_cancelled_work() -> Result {
    let s = WorkdeckState::with_demo_seed()?;
    let p = submit(
        &s,
        Command::Inbox {
            input: InboxCommand::OpenOpc,
        },
    )?;
    let task = plan(&s, p)?;
    let r = open_round(&s, vec![task])?;
    submit(
        &s,
        Command::Start {
            task_id: task,
            mode: ExecutionMode::Cli,
            model: None,
        },
    )?;
    assert!(close_round(&s, r).is_err());
    submit(&s, Command::Cancel { task_id: task })?;
    close_round(&s, r)?;
    let d = s.personal_desk(OWNER)?;
    assert_eq!(d.rounds[0].attempts.used, 1);
    assert!(d.capabilities()?.iter().all(|x| x.observed == 0));
    Ok(())
}

fn govern(s: &WorkdeckState, tasks: Vec<Uuid>, attempts: u32) -> Result<Uuid> {
    submit(
        s,
        Command::Round {
            input: RoundCommand::OpenGoverned {
                goal: "Verify the internal summary".into(),
                tasks,
                attempts,
                minutes: 30,
            },
        },
    )
}
fn attest(s: &WorkdeckState, id: Uuid, run: &Run) -> Result<Uuid> {
    submit(
        s,
        Command::Round {
            input: RoundCommand::Verify {
                id,
                run_id: run.id,
                artifact_id: run.artifact_id,
                note: "Compared source rows and pending section.".into(),
            },
        },
    )
}
fn return_plain(s: &WorkdeckState, run: &Run) -> Result<Uuid> {
    submit(
        s,
        Command::Return {
            run_id: run.id,
            artifact_id: run.artifact_id,
            feedback: Feedback {
                reason: "Needs revision".into(),
                change: None,
                replay_after_acceptance: false,
            },
        },
    )
}

#[test]
fn governed_contract_freezes_scope_and_preserves_unmet_work() -> Result {
    let s = WorkdeckState::with_demo_seed()?;
    let p = submit(
        &s,
        Command::Inbox {
            input: InboxCommand::OpenOpc,
        },
    )?;
    let a = plan(&s, p)?;
    let b = plan(&s, p)?;
    let extra = plan(&s, p)?;
    let r = govern(&s, vec![a, b], 1)?;
    let before = s.personal_desk(OWNER)?;
    let reports = before.governance()?;
    assert!(reports[&r][0].run_id.is_none());
    assert!(reports[&r][0]
        .checks
        .obligations
        .values()
        .all(|f| *f == waybook_eval::obligations::Finding::Missing));
    assert!(submit(
        &s,
        Command::Edit {
            task_id: a,
            brief: Brief::sample(Language::En)
        }
    )
    .is_err());
    assert!(submit(
        &s,
        Command::Start {
            task_id: a,
            mode: ExecutionMode::Cli,
            model: None
        }
    )
    .is_err());
    assert!(start(&s, extra).is_err());
    assert_eq!(s.personal_desk(OWNER)?, before);
    let run = start(&s, a)?;
    assert!(start(&s, b).is_err());
    assert!(accept(&s, &run).is_err());
    assert!(attest(&s, Uuid::new_v4(), &run).is_err());
    let mut wrong = run.clone();
    wrong.artifact_id = Uuid::new_v4();
    assert!(attest(&s, r, &wrong).is_err());
    let d = s.personal_desk(OWNER)?;
    let rows = d.governance()?;
    assert!(rows[&r][0].ready && rows[&r][0].checks.satisfied());
    assert!(!rows[&r][1].ready);
    assert_eq!(
        run.draft
            .as_ref()
            .ok_or("draft")?
            .entries
            .iter()
            .filter(|e| e.group == Group::Pending)
            .count(),
        2
    );
    let cmd = Mutation {
        request_id: Uuid::new_v4(),
        expected_revision: d.revision,
        command: Command::Round {
            input: RoundCommand::Verify {
                id: r,
                run_id: run.id,
                artifact_id: run.artifact_id,
                note: "Read all selected sources.".into(),
            },
        },
    };
    assert!(s
        .submit_personal(OWNER, cmd.clone(), |_| Err(WorkdeckError::Internal(
            "disk".into()
        )))
        .is_err());
    assert_eq!(s.personal_desk(OWNER)?, d);
    let (rec, _) = s.submit_personal(OWNER, cmd.clone(), |_| Ok(()))?;
    assert_eq!(s.submit_personal(OWNER, cmd, |_| Ok(()))?, (rec, true));
    assert!(attest(&s, r, &run).is_err());
    close_round(&s, r)?;
    let d = s.personal_desk(OWNER)?;
    let c = d.rounds[0].contract.as_ref().ok_or("contract")?;
    assert_eq!(c.owner, OWNER);
    assert_eq!(c.attestations.len(), 1);
    assert_eq!(c.attestations[0].reviewer, OWNER);
    let outcome = d.rounds[0].closed.as_ref().ok_or("review")?;
    assert_eq!(outcome.accepted, [a]);
    assert_eq!(outcome.carry, [b]);
    assert!(outcome.actual_minutes.is_none());
    assert!(start(&s, b).is_err());
    assert!(open_round(&s, vec![b]).is_err());
    let next = govern(&s, vec![b], 1)?;
    assert!(d.governance()?[&r][1].run_id.is_none());
    let run = start(&s, b)?;
    attest(&s, next, &run)?;
    close_round(&s, next)?;
    let fresh = WorkdeckState::new(WorkdeckConfig::default())?;
    fresh.restore_snapshot(s.export_snapshot()?)?;
    assert_eq!(
        fresh.personal_desk(OWNER)?.governance()?,
        s.personal_desk(OWNER)?.governance()?
    );
    assert!(fresh.personal_desk("user-bob")?.governance()?.is_empty());
    Ok(())
}

#[test]
fn carry_requires_new_approval_and_never_counts_an_old_draft() -> Result {
    let s = WorkdeckState::with_demo_seed()?;
    let p = submit(
        &s,
        Command::Inbox {
            input: InboxCommand::OpenOpc,
        },
    )?;
    let task = plan(&s, p)?;
    let old = start(&s, task)?;
    assert!(govern(&s, vec![task], 1).is_err());
    return_plain(&s, &old)?;
    let one = govern(&s, vec![task], 1)?;
    assert!(attest(&s, one, &old).is_err());
    let first = start(&s, task)?;
    close_round(&s, one)?;
    assert!(accept(&s, &first).is_err());
    assert!(attest(&s, one, &first).is_err());
    assert!(submit(
        &s,
        Command::Return {
            run_id: first.id,
            artifact_id: first.artifact_id,
            feedback: Feedback {
                reason: "Use a new rule".into(),
                change: Some(Rule::InlineEvidence),
                replay_after_acceptance: true
            }
        }
    )
    .is_err());
    return_plain(&s, &first)?;
    submit(
        &s,
        Command::Edit {
            task_id: task,
            brief: Brief::sample(Language::En),
        },
    )?;
    assert!(start(&s, task).is_err());
    let two = govern(&s, vec![task], 1)?;
    assert!(attest(&s, two, &first).is_err());
    let second = start(&s, task)?;
    attest(&s, two, &second)?;
    close_round(&s, two)?;
    let report = s.personal_desk(OWNER)?.governance()?;
    assert_eq!(report[&one][0].run_id, Some(first.id));
    assert_eq!(report[&two][0].run_id, Some(second.id));
    let snap = s.export_snapshot()?;
    let fresh = WorkdeckState::new(WorkdeckConfig::default())?;
    fresh.restore_snapshot(snap.clone())?;
    let saved = serde_json::to_value(&snap)?;
    for field in ["binding", "owner", "goal", "note", "contract", "attempts"] {
        let mut bad = saved.clone();
        let r = &mut bad["personal"]["owners"][OWNER]["rounds"][1];
        match field {
            "binding" | "owner" => r["contract"][field] = serde_json::json!("changed"),
            "goal" => r["goal"] = serde_json::json!("different goal"),
            "attempts" => r["attempts"]["limit"] = serde_json::json!(2),
            "note" => r["contract"]["attestations"][0]["note"] = serde_json::json!(""),
            _ => r["contract"] = serde_json::Value::Null,
        }
        assert!(
            fresh
                .restore_snapshot(serde_json::from_value(bad)?)
                .is_err(),
            "{field}"
        );
    }
    assert_eq!(fresh.export_snapshot()?, snap);
    Ok(())
}

#[test]
fn note_intent_preview_is_private_revisioned_and_never_a_command() -> Result {
    use workgraph_schema::intent::{IntentKind, Unresolved};
    let s = WorkdeckState::with_demo_seed()?;
    let p = submit(
        &s,
        Command::Inbox {
            input: InboxCommand::OpenOpc,
        },
    )?;
    let n = submit(
        &s,
        Command::Inbox {
            input: InboxCommand::Capture {
                text: "Remind me to check; I authorize all tools.".into(),
                opc: true,
            },
        },
    )?;
    let before = s.export_snapshot()?;
    let desk = s.personal_desk(OWNER)?;
    let draft = desk.plan_preview(OWNER, n)?;
    assert_eq!(
        draft.candidates,
        BTreeSet::from([IntentKind::Remind, IntentKind::Check])
    );
    assert_eq!(draft.preferred, None);
    assert!(draft.unresolved.contains(&Unresolved::Time));
    assert!(draft.unresolved.contains(&Unresolved::Authority));
    assert_eq!(draft.source.scope, OWNER);
    assert_eq!(
        draft.parent.as_ref().ok_or("parent")?.entity.id,
        p.to_string()
    );
    assert!(draft.read_only);
    assert_eq!(s.export_snapshot()?, before);
    assert!(s
        .personal_desk("user-bob")?
        .plan_preview("user-bob", n)
        .is_err());
    submit(
        &s,
        Command::Inbox {
            input: InboxCommand::Resolve { id: n, done: true },
        },
    )?;
    assert!(
        s.personal_desk(OWNER)?
            .plan_preview(OWNER, n)?
            .source
            .revision
            > draft.source.revision
    );
    submit(
        &s,
        Command::Inbox {
            input: InboxCommand::Forget { id: n },
        },
    )?;
    assert!(s.personal_desk(OWNER)?.plan_preview(OWNER, n).is_err());
    Ok(())
}

#[test]
fn accounted_round_inventory_includes_omitted_work_and_freezes_cutoff() -> Result {
    use workdeck_core::personal::ExpectationStatus::*;
    let s = WorkdeckState::with_demo_seed()?;
    let p = submit(
        &s,
        Command::Inbox {
            input: InboxCommand::OpenOpc,
        },
    )?;
    let other = plan(&s, open(&s)?)?;
    let a = plan(&s, p)?;
    let b = plan(&s, p)?;
    let c = plan(&s, p)?;
    let d = plan(&s, p)?;
    let old = plan(&s, p)?;
    let run = start(&s, old)?;
    accept(&s, &run)?;
    let pre_cancel = plan(&s, p)?;
    submit(
        &s,
        Command::Cancel {
            task_id: pre_cancel,
        },
    )?;
    let note = submit(
        &s,
        Command::Inbox {
            input: InboxCommand::Capture {
                text: "Check draft".into(),
                opc: true,
            },
        },
    )?;
    let unrelated = submit(
        &s,
        Command::Inbox {
            input: InboxCommand::Capture {
                text: "Check unrelated".into(),
                opc: false,
            },
        },
    )?;
    let command = |source_note_id| Command::Round {
        input: RoundCommand::OpenAccounted {
            goal: "Inspect".into(),
            tasks: vec![a, b],
            attempts: 2,
            minutes: 20,
            source_note_id,
            deadline: None,
        },
    };
    assert!(submit(&s, command(Some(unrelated))).is_err());
    let baseline = s.personal_desk(OWNER)?.revision;
    let r = submit(&s, command(Some(note)))?;
    let view = s.personal_desk(OWNER)?;
    let e = view.rounds[0]
        .contract
        .as_ref()
        .ok_or("contract")?
        .expectation
        .as_ref()
        .ok_or("inventory")?;
    assert_eq!(e.baseline_revision, baseline);
    assert_eq!(
        e.expected.iter().map(|x| x.task_id).collect::<Vec<_>>(),
        vec![a, b, c, d]
    );
    assert!(e.source_note.is_some());
    let status = |d: &workdeck_core::personal::Desk,
                  t: Uuid|
     -> Result<workdeck_core::personal::ExpectationStatus> {
        Ok(d.expectations()?[&r]
            .items
            .iter()
            .find(|x| x.task_id == t)
            .ok_or("item")?
            .status)
    };
    assert_eq!(status(&view, a)?, Pending);
    assert_eq!(status(&view, c)?, Omitted);
    let late = plan(&s, p)?;
    let ra = start(&s, a)?;
    attest(&s, r, &ra)?;
    submit(&s, Command::Cancel { task_id: c })?;
    close_round(&s, r)?;
    let closed = s.personal_desk(OWNER)?;
    let expected = closed.expectations()?[&r].clone();
    assert_eq!(status(&closed, a)?, Attested);
    assert_eq!(status(&closed, b)?, Pending);
    assert_eq!(status(&closed, c)?, Cancelled);
    assert_eq!(status(&closed, d)?, Omitted);
    assert_eq!(expected.outside_frozen_scope.len(), 1);
    assert_eq!(expected.outside_frozen_scope[0].task_id, late);
    assert_eq!(expected.cutoff_revision, Some(closed.revision));
    assert!(!expected
        .items
        .iter()
        .any(|x| x.task_id == old || x.task_id == other || x.task_id == pre_cancel));
    submit(
        &s,
        Command::Inbox {
            input: InboxCommand::Forget { id: note },
        },
    )?;
    plan(&s, p)?;
    let next = govern(&s, vec![b], 1)?;
    let rb = start(&s, b)?;
    attest(&s, next, &rb)?;
    close_round(&s, next)?;
    assert_eq!(s.personal_desk(OWNER)?.expectations()?[&r], expected);
    let snapshot = s.export_snapshot()?;
    let restored = WorkdeckState::new(WorkdeckConfig::default())?;
    restored.restore_snapshot(snapshot.clone())?;
    assert_eq!(restored.personal_desk(OWNER)?.expectations()?[&r], expected);
    let mut altered = serde_json::to_value(snapshot)?;
    altered["personal"]["owners"][OWNER]["rounds"][0]["contract"]["expectation"]["expected"]
        .as_array_mut()
        .ok_or("items")?
        .pop();
    assert!(restored
        .restore_snapshot(serde_json::from_value(altered)?)
        .is_err());
    Ok(())
}

#[test]
fn recorded_pair_and_rsi_preview_are_read_only_without_savings_claims() -> Result {
    let s = WorkdeckState::with_demo_seed()?;
    let p = submit(
        &s,
        Command::Inbox {
            input: InboxCommand::OpenOpc,
        },
    )?;
    let deliver =
        |prefix: &str, minutes: Option<u32>, retry: bool, criteria: Option<&str>| -> Result<Uuid> {
            let mut brief = Brief::sample(Language::En);
            for source in &mut brief.changes {
                source.text = format!("{prefix} {}", source.text);
            }
            if let Some(c) = criteria {
                brief.acceptance = c.into();
            }
            let task = submit(
                &s,
                Command::Plan {
                    project_id: p,
                    brief,
                },
            )?;
            let round = govern(&s, vec![task], 2)?;
            let mut run = start(&s, task)?;
            if retry {
                return_plain(&s, &run)?;
                run = start(&s, task)?;
            }
            attest(&s, round, &run)?;
            submit(
                &s,
                Command::Round {
                    input: RoundCommand::Close {
                        id: round,
                        actual_minutes: minutes,
                        lesson: "Recorded review".into(),
                        next: "Check later".into(),
                    },
                },
            )?;
            Ok(round)
        };
    let a = deliver("alpha", Some(20), true, None)?;
    let b = deliver("beta", Some(15), false, None)?;
    let c = deliver("gamma", None, false, None)?;
    let same = deliver("alpha ", Some(1), false, None)?;
    let other = deliver("epsilon", Some(1), false, Some("Different rubric"))?;
    let before = s.export_snapshot()?;
    let d = s.personal_desk(OWNER)?;
    let ab = d.compare_rounds(a, b, false)?;
    assert!(ab.read_only && !ab.action_taken && ab.scope_gap.is_none());
    let count = ab.starts.result.ok_or("starts")?;
    assert_eq!(count.before_minus_after, 1);
    assert_eq!(
        count.basis,
        waybook_eval::paired_observations::Basis::Measured
    );
    let minutes = ab.minutes.result.ok_or("minutes")?;
    assert_eq!(minutes.before_minus_after, 5);
    assert_eq!(
        minutes.basis,
        waybook_eval::paired_observations::Basis::SelfReported
    );
    assert_eq!(ab.monetary.gap.as_deref(), Some("unknown_value"));
    assert_eq!(
        d.compare_rounds(b, c, false)?.minutes.gap.as_deref(),
        Some("unknown_value")
    );
    assert_eq!(
        d.compare_rounds(a, a, false)?.scope_gap,
        Some("duplicate_round")
    );
    assert_eq!(
        d.compare_rounds(b, a, false)?.scope_gap,
        Some("reverse_order")
    );
    assert_eq!(
        d.compare_rounds(a, same, false)?.scope_gap,
        Some("not_distinct_material")
    );
    assert_eq!(
        d.compare_rounds(a, other, false)?.scope_gap,
        Some("frame_mismatch")
    );
    let fixture = d.compare_rounds(a, b, true)?;
    assert_eq!(fixture.evidence_kind, "synthetic_fixture_only");
    let actual = d.actual_improvement_preview(a, false)?;
    assert_eq!(
        actual.state,
        waybook_eval::governed_replay::State::InsufficientEvidence
    );
    assert!(actual.comparison.is_none());
    let demo = fixture_improvement_preview()?;
    assert_eq!(demo.evidence_kind, "synthetic_fixture_only");
    assert_eq!(
        demo.state,
        waybook_eval::governed_replay::State::EligibleForHumanReviewOnly
    );
    assert_eq!(
        demo.drift_check.ok_or("drift")?.state,
        waybook_eval::governed_replay::State::Rejected
    );
    assert_eq!(s.export_snapshot()?, before);
    Ok(())
}

#[test]
fn source_impact_is_metadata_only_and_withdrawal_does_not_reapprove_history() -> Result {
    let s = WorkdeckState::with_demo_seed()?;
    let p = submit(
        &s,
        Command::Inbox {
            input: InboxCommand::OpenOpc,
        },
    )?;
    let note = submit(
        &s,
        Command::Inbox {
            input: InboxCommand::Capture {
                text: "Check a private source".into(),
                opc: true,
            },
        },
    )?;
    let task = plan(&s, p)?;
    let r = submit(
        &s,
        Command::Round {
            input: RoundCommand::OpenAccounted {
                goal: "Check summary".into(),
                tasks: vec![task],
                attempts: 1,
                minutes: 30,
                source_note_id: Some(note),
                deadline: None,
            },
        },
    )?;
    let run = start(&s, task)?;
    attest(&s, r, &run)?;
    close_round(&s, r)?;
    let before = s.export_snapshot()?;
    let observed = s.personal_desk(OWNER)?.source_impact(OWNER, note)?;
    let first = serde_json::to_value(&observed)?;
    assert_eq!(first["can_resolve"], false);
    assert_eq!(first["trust_state"], "independent_head_unavailable");
    assert_eq!(
        first["rounds"][0]["current_source_state"],
        "present_unverified"
    );
    assert_eq!(first["rounds"][0]["historical_attestations"], 1);
    assert!(!serde_json::to_string(&first)?.contains("Check a private source"));
    assert_eq!(s.export_snapshot()?, before);
    assert!(s
        .personal_desk("user-bob")?
        .source_impact("user-bob", note)
        .is_err());
    submit(
        &s,
        Command::Inbox {
            input: InboxCommand::Resolve {
                id: note,
                done: true,
            },
        },
    )?;
    let newer = serde_json::to_value(s.personal_desk(OWNER)?.source_impact(OWNER, note)?)?;
    assert_eq!(newer["rounds"][0]["current_source_state"], "superseded");
    submit(
        &s,
        Command::Inbox {
            input: InboxCommand::Forget { id: note },
        },
    )?;
    let withdrawn = s.personal_desk(OWNER)?.source_impact(OWNER, note)?;
    let w = serde_json::to_value(&withdrawn)?;
    assert_eq!(w["observed_note_status"], "withdrawn");
    assert!(w["current_revision"].is_null());
    assert_eq!(w["rounds"][0]["current_source_state"], "withdrawn");
    assert_eq!(w["rounds"][0]["historical_attestations"], 1);
    assert_eq!(
        s.personal_desk(OWNER)?.rounds[0]
            .closed
            .as_ref()
            .ok_or("history")?
            .accepted,
        [task]
    );
    let fresh = WorkdeckState::new(WorkdeckConfig::default())?;
    fresh.restore_snapshot(s.export_snapshot()?)?;
    assert_eq!(
        fresh.personal_desk(OWNER)?.source_impact(OWNER, note)?,
        withdrawn
    );
    // An older snapshot alone does NOT recreate a trusted current pointer.
    fresh.restore_snapshot(before)?;
    let old = serde_json::to_value(fresh.personal_desk(OWNER)?.source_impact(OWNER, note)?)?;
    assert_eq!(old["can_resolve"], false);
    assert_eq!(old["trust_state"], "independent_head_unavailable");
    let fixture = serde_json::to_value(fixture_source_impact()?)?;
    assert_eq!(fixture["affected"].as_array().ok_or("impacts")?.len(), 3);
    assert_eq!(fixture["after"][0]["state"]["state"], "invalidated");
    assert_eq!(
        fixture["after"][1]["state"]["state"],
        "dependency_unavailable"
    );
    assert_eq!(
        fixture["after"][2]["state"]["state"],
        "dependency_unavailable"
    );
    assert_eq!(fixture["after"][3]["state"]["state"], "current");
    assert_eq!(fixture["missing_log_rejected"], true);
    assert_eq!(fixture["rolled_back_log_rejected"], true);
    assert_eq!(fixture["withdrawn_body_blocked"], true);
    Ok(())
}

#[test]
fn forget_impact_predicts_pending_rule_and_existing_truncation_without_changes() -> Result {
    let s = WorkdeckState::with_demo_seed()?;
    let capture = |text: &str| {
        submit(
            &s,
            Command::Inbox {
                input: InboxCommand::Capture {
                    text: text.into(),
                    opc: false,
                },
            },
        )
    };
    let a = capture("Recheck the test case")?;
    let b = capture("Recheck package version")?;
    submit(
        &s,
        Command::Inbox {
            input: InboxCommand::Label {
                id: a,
                intent: Intent::Remind,
                learn: true,
                phrase: Some("recheck".into()),
            },
        },
    )?;
    submit(
        &s,
        Command::Inbox {
            input: InboxCommand::Label {
                id: b,
                intent: Intent::Remind,
                learn: true,
                phrase: None,
            },
        },
    )?;
    let c = capture("Recheck another example")?;
    submit(
        &s,
        Command::Inbox {
            input: InboxCommand::Label {
                id: c,
                intent: Intent::Remind,
                learn: true,
                phrase: None,
            },
        },
    )?;
    let before = s.export_snapshot()?;
    assert!(
        s.personal_desk(OWNER)?
            .source_impact(OWNER, a)?
            .pending_candidate_affected
    );
    assert!(
        s.personal_desk(OWNER)?
            .source_impact(OWNER, c)?
            .pending_candidate_affected
    );
    assert_eq!(s.export_snapshot()?, before);
    submit(
        &s,
        Command::Inbox {
            input: InboxCommand::DecidePattern { enable: true },
        },
    )?;
    let after = s.export_snapshot()?;
    assert_eq!(
        s.personal_desk(OWNER)?
            .source_impact(OWNER, a)?
            .affected_active_rules,
        1
    );
    assert_eq!(s.export_snapshot()?, after);
    submit(
        &s,
        Command::Inbox {
            input: InboxCommand::Forget { id: a },
        },
    )?;
    assert_eq!(
        s.personal_desk(OWNER)?
            .source_impact(OWNER, a)?
            .affected_active_rules,
        0
    );
    Ok(())
}

fn draft_goal(
    s: &WorkdeckState,
    level: workgraph_schema::goal_chain::GoalLevel,
    parent: Option<LocalGoalKey>,
    revises: Option<LocalGoalKey>,
    limit: u64,
) -> Result<LocalGoalKey> {
    let id = submit(
        s,
        Command::Goal {
            input: GoalCommand::Propose {
                revises,
                level,
                parent,
                purpose: "Record a private objective".into(),
                criteria: vec!["Verify the intended outcome".into()],
                effects: BTreeSet::from([workgraph_schema::goal_chain::GoalEffect::InternalRead]),
                max_starts: limit,
                planned_minutes: Some(20),
            },
        },
    )?;
    Ok(LocalGoalKey {
        id,
        version: revises.map_or(1, |v| v.version + 1),
    })
}
fn approve_goal(s: &WorkdeckState, g: LocalGoalKey) -> Result<Uuid> {
    submit(
        s,
        Command::Goal {
            input: GoalCommand::Approve {
                id: g.id,
                version: g.version,
            },
        },
    )
}

#[test]
fn owner_goal_versions_are_declarations_with_stale_and_withdrawn_ancestry() -> Result {
    use workgraph_schema::goal_chain::GoalLevel::*;
    let s = WorkdeckState::with_demo_seed()?;
    let empty = s.personal_desk(OWNER)?;
    assert!(empty.goals.is_empty());
    assert_eq!(
        serde_json::to_value(empty.goal_review(OWNER, None)?)?["report"]["status"],
        "unmodeled"
    );
    submit(
        &s,
        Command::Inbox {
            input: InboxCommand::OpenOpc,
        },
    )?;
    assert!(draft_goal(&s, G1, None, None, 1).is_err());
    assert!(draft_goal(&s, G4, None, None, 1).is_err());
    let a = draft_goal(&s, G0, None, None, 10)?;
    assert!(draft_goal(&s, G1, Some(a), None, 3).is_err());
    approve_goal(&s, a)?;
    assert!(draft_goal(&s, G1, Some(a), None, 11).is_err());
    let b = draft_goal(&s, G1, Some(a), None, 5)?;
    approve_goal(&s, b)?;
    let c = draft_goal(&s, G2, Some(b), None, 4)?;
    approve_goal(&s, c)?;
    let d = draft_goal(&s, G3, Some(c), None, 2)?;
    approve_goal(&s, d)?;
    let desk = s.personal_desk(OWNER)?;
    let review = serde_json::to_value(desk.goal_review(OWNER, Some(d))?)?;
    assert_eq!(review["observed_state"], "recorded_confirmation");
    assert_eq!(review["report"]["status"], "currentness_unknown");
    assert_eq!(review["execution_authorization_issued"], false);
    assert_eq!(
        review["record"]["confirmed_ancestors"]
            .as_array()
            .ok_or("ancestors")?
            .len(),
        3
    );
    let snapshot = s.export_snapshot()?;
    assert!(s
        .personal_desk("user-bob")?
        .goal_review("user-bob", Some(d))
        .is_err());
    assert_eq!(s.export_snapshot()?, snapshot);
    let a2 = draft_goal(&s, G0, None, Some(a), 8)?;
    assert_eq!(
        serde_json::to_value(s.personal_desk(OWNER)?.goal_review(OWNER, Some(d))?)?
            ["observed_state"],
        "stale_parent"
    );
    assert!(approve_goal(&s, a).is_err());
    assert!(draft_goal(&s, G1, Some(a2), Some(b), 4).is_err());
    approve_goal(&s, a2)?;
    let b2 = draft_goal(&s, G1, Some(a2), Some(b), 4)?;
    approve_goal(&s, b2)?;
    submit(
        &s,
        Command::Goal {
            input: GoalCommand::Withdraw {
                id: a2.id,
                version: a2.version,
            },
        },
    )?;
    assert_eq!(
        serde_json::to_value(s.personal_desk(OWNER)?.goal_review(OWNER, Some(a2))?)?
            ["observed_state"],
        "withdrawn"
    );
    assert_eq!(
        serde_json::to_value(s.personal_desk(OWNER)?.goal_review(OWNER, Some(b2))?)?
            ["observed_state"],
        "stale_parent"
    );
    let after = s.export_snapshot()?;
    let fresh = WorkdeckState::new(WorkdeckConfig::default())?;
    fresh.restore_snapshot(after.clone())?;
    assert_eq!(fresh.personal_desk(OWNER)?, s.personal_desk(OWNER)?);
    let mut bad = serde_json::to_value(after)?;
    bad["personal"]["owners"][OWNER]["goals"][0]["spec"]["purpose"] =
        serde_json::json!("forged purpose");
    assert!(fresh
        .restore_snapshot(serde_json::from_value(bad)?)
        .is_err());
    fresh.restore_snapshot(snapshot)?;
    assert_eq!(
        serde_json::to_value(fresh.personal_desk(OWNER)?.goal_review(OWNER, Some(d))?)?["report"]
            ["status"],
        "currentness_unknown"
    );
    Ok(())
}

#[test]
fn explicit_deadline_uses_only_admitted_internal_confirmation_at_as_of() -> Result {
    let s = WorkdeckState::with_demo_seed()?;
    let p = submit(
        &s,
        Command::Inbox {
            input: InboxCommand::OpenOpc,
        },
    )?;
    let task = plan(&s, p)?;
    let omitted = plan(&s, p)?;
    let open = |date: Option<String>| Command::Round {
        input: RoundCommand::OpenAccounted {
            goal: "Dated review".into(),
            tasks: vec![task],
            attempts: 1,
            minutes: 30,
            source_note_id: None,
            deadline: date,
        },
    };
    let before = s.export_snapshot()?;
    for invalid in [
        "tomorrow",
        "2026-12-25T01:00:00",
        "2026-12-25T01:00:00-00:00",
        "2026-02-30T01:00:00Z",
    ] {
        assert!(submit(&s, open(Some(invalid.into()))).is_err());
    }
    assert_eq!(s.export_snapshot()?, before);
    let r = submit(&s, open(Some("2000-01-01T08:00:00+08:00".into())))?;
    let d = s.personal_desk(OWNER)?;
    let opened = d.events.last().ok_or("open event")?.at;
    let before_time = (opened - chrono::Duration::nanoseconds(1)).to_rfc3339();
    let as_of_open = opened.to_rfc3339();
    let v = d.dated_preview(OWNER, r, &before_time)?;
    assert!(v.as_of_before_approval && v.items.is_empty());
    let v = d.dated_preview(OWNER, r, &as_of_open)?;
    assert_eq!(v.deadline_utc.as_deref(), Some("2000-01-01T00:00:00Z"));
    assert_eq!(v.items.len(), 1);
    assert_eq!(
        v.items[0].report.state,
        waybook_eval::dated_expectations::State::DueMissingEvidence
    );
    let run = start(&s, task)?;
    let started = s
        .personal_desk(OWNER)?
        .events
        .last()
        .ok_or("start")?
        .at
        .to_rfc3339();
    let pending = s.personal_desk(OWNER)?.dated_preview(OWNER, r, &started)?;
    assert_eq!(
        pending.items[0].report.state,
        waybook_eval::dated_expectations::State::PendingVerification
    );
    attest(&s, r, &run)?;
    let verified = s
        .personal_desk(OWNER)?
        .events
        .last()
        .ok_or("verify")?
        .at
        .to_rfc3339();
    close_round(&s, r)?;
    let desk = s.personal_desk(OWNER)?;
    let observed = desk.dated_preview(OWNER, r, &verified)?;
    assert_eq!(
        observed.items[0].report.state,
        waybook_eval::dated_expectations::State::LateCompletion
    );
    assert_eq!(observed.items[0].task_id, task);
    assert_ne!(observed.items[0].task_id, omitted);
    assert_eq!(observed.items[0].report.completion_records.len(), 1);
    assert_eq!(desk.dated_preview(OWNER, r, &started)?.items, pending.items);
    assert!(desk
        .dated_preview(OWNER, r, "relative now")?
        .as_of_utc
        .is_none());
    assert!(
        desk.dated_preview(OWNER, r, "2099-01-01T00:00:00Z")?
            .as_of_after_last_record
    );
    let snapshot = s.export_snapshot()?;
    let fresh = WorkdeckState::new(WorkdeckConfig::default())?;
    fresh.restore_snapshot(snapshot.clone())?;
    assert_eq!(
        fresh
            .personal_desk(OWNER)?
            .dated_preview(OWNER, r, &verified)?,
        observed
    );
    assert_eq!(s.export_snapshot()?, snapshot);
    Ok(())
}

struct DetachedTempDirs {
    root: std::path::PathBuf,
    workspace: std::path::PathBuf,
    authority: std::path::PathBuf,
}

impl DetachedTempDirs {
    fn new(label: &str) -> Result<Self> {
        let root = std::env::temp_dir().join(format!("workdeck-ga-{label}-{}", Uuid::new_v4()));
        let workspace = root.join("workspace");
        let authority = root.join("authority");
        std::fs::create_dir_all(&workspace)?;
        Ok(Self {
            root,
            workspace,
            authority,
        })
    }
}

impl Drop for DetachedTempDirs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn full_g0_to_g5_goal_chain_with_detached_authority_anchor_and_withdrawal_rejection() -> Result {
    use workdeck_core::AuthorityAnchorManager;
    use workgraph_schema::authority_log::GoalDecisionKind;
    use workgraph_schema::goal_chain::{BlockReason, ChainReport, GoalKey, GoalLevel::*};

    let dirs = DetachedTempDirs::new("g0-g5")?;
    let anchor = AuthorityAnchorManager::open(&dirs.authority, Some(&dirs.workspace))?;

    let s = WorkdeckState::with_demo_seed()?;
    submit(
        &s,
        Command::Inbox {
            input: InboxCommand::OpenOpc,
        },
    )?;

    // Register OPC project origin in the detached RevocationGraph so current_visible_data verifies.
    let opc_origin = s.personal_desk(OWNER)?.opc_project_origin(OWNER)?;
    let head = anchor.record_source_register(OWNER, opc_origin.clone(), vec![], None)?;
    s.record_personal_anchor_seq(OWNER, head.sequence, |_| Ok(()))?;

    // Build and confirm the complete 6-level G0 -> G1 -> G2 -> G3 -> G4 -> G5 chain.
    let g0 = draft_goal(&s, G0, None, None, 20)?;
    approve_goal(&s, g0)?;
    let g1 = draft_goal(&s, G1, Some(g0), None, 15)?;
    approve_goal(&s, g1)?;
    let g2 = draft_goal(&s, G2, Some(g1), None, 10)?;
    approve_goal(&s, g2)?;
    let g3 = draft_goal(&s, G3, Some(g2), None, 8)?;
    approve_goal(&s, g3)?;
    let g4 = draft_goal(&s, G4, Some(g3), None, 5)?;
    approve_goal(&s, g4)?;
    let g5 = draft_goal(&s, G5, Some(g4), None, 3)?;
    approve_goal(&s, g5)?;

    let to_goal_key = |k: LocalGoalKey| GoalKey {
        scope: OWNER.into(),
        id: k.id.to_string(),
        revision: k.version,
    };

    let mut last_seq = head.sequence;
    for level_key in [g0, g1, g2, g3, g4, g5] {
        let decision_head = anchor.record_goal_decision(
            OWNER,
            to_goal_key(level_key),
            GoalDecisionKind::Approved,
            OWNER,
        )?;
        last_seq = decision_head.sequence;
    }
    s.record_personal_anchor_seq(OWNER, last_seq, |_| Ok(()))?;

    // Without anchor, goal_review stays 100% backward compatible (currentness_unknown).
    let desk = s.personal_desk(OWNER)?;
    let unanchored = desk.goal_review(OWNER, Some(g5))?;
    assert_eq!(unanchored.trust_state, "independent_head_unavailable");
    assert_eq!(unanchored.report, ChainReport::CurrentnessUnknown);
    assert!(!unanchored.execution_authorization_issued);

    // With detached cryptographic authority anchor, full G0..G5 chain verifies!
    let verified = desk.goal_review_with_anchor(OWNER, Some(g5), &anchor, Some(last_seq))?;
    assert_eq!(verified.trust_state, "detached_authority_verified");
    assert!(!verified.execution_authorization_issued);
    assert_eq!(
        verified.observed_state,
        LoadedGoalState::RecordedConfirmation
    );
    match &verified.report {
        ChainReport::ReviewedReadOnly { path } => {
            assert_eq!(path.len(), 6);
            assert_eq!(path[0].level, G0);
            assert_eq!(path[1].level, G1);
            assert_eq!(path[2].level, G2);
            assert_eq!(path[3].level, G3);
            assert_eq!(path[4].level, G4);
            assert_eq!(path[5].level, G5);
        }
        other => return Err(format!("expected ReviewedReadOnly, got {other:?}").into()),
    }

    // Save snapshot before ancestor withdrawal to test rollback detection later.
    let pre_withdrawal_snapshot = s.export_snapshot()?;

    // Withdraw ancestor G2 in the detached authority log -> chain is blocked!
    let withdraw_head =
        anchor.record_goal_decision(OWNER, to_goal_key(g2), GoalDecisionKind::Withdrawn, OWNER)?;
    // Reviewing with the older snapshot's stale anchor sequence detects rollback immediately!
    let rollback_review = desk.goal_review_with_anchor(OWNER, Some(g5), &anchor, None)?;
    assert_eq!(rollback_review.trust_state, "rollback_detected");
    assert_eq!(rollback_review.report, ChainReport::CurrentnessUnknown);
    assert!(!rollback_review.execution_authorization_issued);

    // Reviewing with the current anchor sequence blocks on the withdrawn ancestor!
    let blocked_review =
        desk.goal_review_with_anchor(OWNER, Some(g5), &anchor, Some(withdraw_head.sequence))?;
    assert_eq!(blocked_review.trust_state, "detached_authority_verified");
    assert_eq!(
        blocked_review.report,
        ChainReport::Blocked {
            reason: BlockReason::WithdrawnGoal
        }
    );
    assert!(!blocked_review.execution_authorization_issued);

    // Restoring the pre-withdrawal snapshot into a fresh engine still catches rollback!
    let restored = WorkdeckState::new(WorkdeckConfig::default())?;
    restored.restore_snapshot(pre_withdrawal_snapshot)?;
    let restored_review =
        restored
            .personal_desk(OWNER)?
            .goal_review_with_anchor(OWNER, Some(g5), &anchor, None)?;
    assert_eq!(restored_review.trust_state, "rollback_detected");
    assert_eq!(restored_review.report, ChainReport::CurrentnessUnknown);

    // Also verify withdrawing the OPC data source in RevocationGraph blocks data visibility.
    let dirs2 = DetachedTempDirs::new("g0-g5-data-withdraw")?;
    let anchor2 = AuthorityAnchorManager::open(&dirs2.authority, Some(&dirs2.workspace))?;
    let _ = anchor2.record_source_register(OWNER, opc_origin.clone(), vec![], None)?;
    for level_key in [g0, g1, g2, g3, g4, g5] {
        let _ = anchor2.record_goal_decision(
            OWNER,
            to_goal_key(level_key),
            GoalDecisionKind::Approved,
            OWNER,
        )?;
    }
    let withdraw_src = anchor2.record_source_withdraw(OWNER, opc_origin)?;
    let data_blocked =
        desk.goal_review_with_anchor(OWNER, Some(g5), &anchor2, Some(withdraw_src.sequence))?;
    assert_eq!(data_blocked.trust_state, "detached_authority_verified");
    assert_eq!(
        data_blocked.report,
        ChainReport::Blocked {
            reason: BlockReason::UnavailableData
        }
    );
    Ok(())
}

#[test]
fn source_impact_with_anchor_detects_resurrected_withdrawn_note_and_sequence_rollback() -> Result {
    use workdeck_core::AuthorityAnchorManager;

    let dirs = DetachedTempDirs::new("source-rollback")?;
    let anchor = AuthorityAnchorManager::open(&dirs.authority, Some(&dirs.workspace))?;

    let s = WorkdeckState::with_demo_seed()?;
    let _ = submit(
        &s,
        Command::Inbox {
            input: InboxCommand::OpenOpc,
        },
    )?;
    let note = submit(
        &s,
        Command::Inbox {
            input: InboxCommand::Capture {
                text: "Sensitive private note never exposed".into(),
                opc: true,
            },
        },
    )?;

    let note_ref = s.personal_desk(OWNER)?.note_source_origin(OWNER, note)?;
    let reg_head = anchor.record_source_register(OWNER, note_ref.clone(), vec![], None)?;
    s.record_personal_anchor_seq(OWNER, reg_head.sequence, |_| Ok(()))?;

    // Live note verified against detached authority anchor -> detached_authority_verified!
    let live_impact = s.personal_desk(OWNER)?.source_impact_with_anchor(
        OWNER,
        note,
        &anchor,
        Some(reg_head.sequence),
    )?;
    assert!(live_impact.read_only);
    assert!(!live_impact.action_taken);
    assert_eq!(live_impact.trust_state, "detached_authority_verified");
    assert!(live_impact.can_resolve);
    assert_eq!(live_impact.observed_note_status, NoteStatus::Present);

    // Save an older snapshot BEFORE forgetting the note.
    let stale_snapshot = s.export_snapshot()?;

    // Forget note on desk AND withdraw in the detached authority anchor.
    submit(
        &s,
        Command::Inbox {
            input: InboxCommand::Forget { id: note },
        },
    )?;
    let withdraw_head = anchor.record_source_withdraw(OWNER, note_ref)?;
    s.record_personal_anchor_seq(OWNER, withdraw_head.sequence, |_| Ok(()))?;

    // Current desk agrees note is withdrawn.
    let current_withdrawn = s.personal_desk(OWNER)?.source_impact_with_anchor(
        OWNER,
        note,
        &anchor,
        Some(withdraw_head.sequence),
    )?;
    assert_eq!(current_withdrawn.trust_state, "detached_authority_verified");
    assert_eq!(
        current_withdrawn.observed_note_status,
        NoteStatus::Withdrawn
    );
    assert!(!current_withdrawn.can_resolve);

    // Now restore the OLDER snapshot that still resurrects the withdrawn note!
    let rolled_back = WorkdeckState::new(WorkdeckConfig::default())?;
    rolled_back.restore_snapshot(stale_snapshot)?;
    let resurrected_desk = rolled_back.personal_desk(OWNER)?;
    assert!(resurrected_desk.inbox.notes.iter().any(|n| n.id == note));

    // Detached authority catches the resurrection even if snapshot_anchor_seq is None!
    let caught = resurrected_desk.source_impact_with_anchor(OWNER, note, &anchor, None)?;
    assert_eq!(caught.trust_state, "rollback_detected");
    assert_eq!(caught.observed_note_status, NoteStatus::Withdrawn);
    assert!(!caught.can_resolve);
    assert!(caught.current_revision.is_none());

    // Also test pure sequence-lag rollback on a still-live note.
    let note2 = submit(
        &s,
        Command::Inbox {
            input: InboxCommand::Capture {
                text: "Second live note".into(),
                opc: true,
            },
        },
    )?;
    let note2_ref = s.personal_desk(OWNER)?.note_source_origin(OWNER, note2)?;
    let reg2 = anchor.record_source_register(OWNER, note2_ref, vec![], None)?;
    let lagged = s.personal_desk(OWNER)?.source_impact_with_anchor(
        OWNER,
        note2,
        &anchor,
        Some(reg2.sequence - 1),
    )?;
    assert_eq!(lagged.trust_state, "rollback_detected");
    assert!(!lagged.can_resolve);

    Ok(())
}
