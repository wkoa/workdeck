use uuid::Uuid;
use workdeck_core::{personal::*, WorkdeckConfig, WorkdeckError, WorkdeckState};
type Test = Result<(), Box<dyn std::error::Error>>;
const USER: &str = "owner";

fn send(s: &WorkdeckState, input: InboxCommand) -> Result<Uuid, WorkdeckError> {
    let mutn = Mutation {
        request_id: Uuid::new_v4(),
        expected_revision: s.personal_desk(USER)?.revision,
        command: Command::Inbox { input },
    };
    Ok(s.submit_personal(USER, mutn, |_| Ok(()))?.0.target)
}
fn capture(s: &WorkdeckState, text: &str) -> Result<Uuid, WorkdeckError> {
    send(
        s,
        InboxCommand::Capture {
            text: text.into(),
            opc: false,
        },
    )
}
fn label(id: Uuid, phrase: Option<&str>) -> InboxCommand {
    InboxCommand::Label {
        id,
        learn: true,
        intent: Intent::Remind,
        phrase: phrase.map(str::to_owned),
    }
}

#[test]
fn new_only_holdout_dedup_history_and_withdrawal() -> Test {
    let s = WorkdeckState::new(WorkdeckConfig::default())?;
    let previous = capture(&s, "下班前归还设备")?;
    send(&s, label(previous, None))?;
    let seed = capture(&s, "下班前带伞")?;
    send(&s, label(seed, Some("下班前")))?;
    let promote = || send(&s, InboxCommand::DecidePattern { enable: true });
    assert!(promote().is_err());
    let duplicate = capture(&s, "下班前 带伞。")?;
    send(&s, label(duplicate, None))?;
    assert!(promote().is_err());
    send(&s, InboxCommand::Forget { id: duplicate })?;
    let fresh = capture(&s, "下班前收电脑")?;
    send(&s, label(fresh, None))?;
    let desk = s.personal_desk(USER)?;
    assert!(desk
        .inbox
        .replay(&desk.events)
        .is_some_and(|r| r.ready && r.holdouts == 1));
    promote()?;
    capture(&s, "下班前拿钥匙")?;
    assert_eq!(
        s.personal_desk(USER)?
            .inbox
            .notes
            .last()
            .map(|n| n.predicted),
        Some(Intent::Remind)
    );
    let new = WorkdeckState::new(WorkdeckConfig::default())?;
    new.restore_snapshot(serde_json::from_slice(&serde_json::to_vec(
        &s.export_snapshot()?,
    )?)?)?;
    assert_eq!(s.personal_desk(USER)?, new.personal_desk(USER)?);
    assert!(new.personal_desk("other")?.inbox.notes.is_empty());
    send(&new, InboxCommand::Forget { id: fresh })?;
    assert!(new.personal_desk(USER)?.inbox.rules.is_empty());
    capture(&new, "下班前收书")?;
    assert_eq!(
        new.personal_desk(USER)?
            .inbox
            .notes
            .last()
            .map(|n| n.predicted),
        Some(Intent::Note)
    );
    Ok(())
}

#[test]
fn one_regression_blocks_learning_and_cancel_never_creates_work() -> Test {
    let s = WorkdeckState::new(WorkdeckConfig::default())?;
    let prior = capture(&s, "下班前检查文稿")?;
    send(
        &s,
        InboxCommand::Label {
            id: prior,
            learn: true,
            intent: Intent::Check,
            phrase: None,
        },
    )?;
    let seed = capture(&s, "下班前带伞")?;
    send(&s, label(seed, Some("下班前")))?;
    let fresh = capture(&s, "下班前收电脑")?;
    send(&s, label(fresh, None))?;
    let desk = s.personal_desk(USER)?;
    assert!(desk
        .inbox
        .replay(&desk.events)
        .is_some_and(|r| !r.ready && r.regressions == 1));
    assert!(send(&s, InboxCommand::DecidePattern { enable: true }).is_err());
    send(&s, InboxCommand::DecidePattern { enable: false })?;
    assert!(s.personal_desk(USER)?.projects.is_empty());
    Ok(())
}

#[test]
fn persistent_save_failure_retry_and_old_snapshots() -> Test {
    let s = WorkdeckState::new(WorkdeckConfig::default())?;
    let m = Mutation {
        request_id: Uuid::new_v4(),
        expected_revision: 0,
        command: Command::Inbox {
            input: InboxCommand::Capture {
                text: "https://example.com".into(),
                opc: false,
            },
        },
    };
    assert!(s
        .submit_personal(USER, m.clone(), |_| Err(WorkdeckError::Internal(
            "no disk".into()
        )))
        .is_err());
    assert!(s.personal_desk(USER)?.inbox.notes.is_empty());
    let (a, retry) = s.submit_personal(USER, m.clone(), |_| Ok(()))?;
    assert!(!retry);
    assert_eq!(s.submit_personal(USER, m, |_| Ok(()))?, (a, true));
    let mut value = serde_json::to_value(s.personal_desk(USER)?)?;
    value.as_object_mut().ok_or("desk")?.remove("inbox");
    assert!(serde_json::from_value::<Desk>(value)?
        .inbox
        .notes
        .is_empty());
    assert!(capture(&s, "  ").is_err());
    Ok(())
}
