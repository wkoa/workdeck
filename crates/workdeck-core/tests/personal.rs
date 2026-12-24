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
