//! Offline-first, principal-local intake. Predictions never dispatch actions.
use super::*;
use waybook_eval::{
    improvement::Partition,
    labels::{compare_labels, EvaluationKey, LabelCase},
};

const LIMIT: usize = 500;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Intent {
    Note,
    Remind,
    Check,
    Draft,
}

fn classify(text: &str) -> Intent {
    for (intent, words) in [
        (Intent::Remind, &["提醒", "别忘", "remind"][..]),
        (
            Intent::Check,
            &["核对", "检查", "验证", "check", "verify"][..],
        ),
        (Intent::Draft, &["草稿", "起草", "写一份", "draft"][..]),
    ] {
        if words.iter().any(|w| text.contains(w)) {
            return intent;
        }
    }
    Intent::Note
}

fn family(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Capture {
    pub id: Uuid,
    pub text: String,
    pub at: DateTime<Utc>,
    pub predicted: Intent,
    pub policy: u64,
    pub label: Option<Intent>,
    pub learn: bool,
    pub done: bool,
    pub project_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Pattern {
    pub seed: Uuid,
    pub project_id: Option<Uuid>,
    pub phrase: String,
    pub intent: Intent,
    pub since: u64,
    pub evidence: Vec<Uuid>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Inbox {
    pub notes: Vec<Capture>,
    pub rules: Vec<Pattern>,
    pub pending: Option<Pattern>,
    pub version: u64,
    pub opc: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Replay {
    pub samples: usize,
    pub before: usize,
    pub after: usize,
    pub holdouts: usize,
    pub regressions: usize,
    pub ready: bool,
}

impl Inbox {
    fn predict(&self, text: &str, project_id: Option<Uuid>) -> Intent {
        let text = text.to_lowercase();
        self.rules
            .iter()
            .rev()
            .find(|r| r.project_id == project_id && text.contains(&r.phrase))
            .map(|r| r.intent)
            .unwrap_or_else(|| classify(&text))
    }
    fn note(&self, id: Uuid) -> Result<&Capture> {
        self.notes.iter().find(|x| x.id == id).ok_or_else(absent)
    }

    /// Only explicitly opted-in corrections can enter a replay. Holdouts
    /// must have been captured after the candidate phrase was registered.
    pub fn replay(&self, events: &[Event]) -> Option<Replay> {
        let rule = self.pending.as_ref()?;
        let key = EvaluationKey {
            domain: "inbox".into(),
            rubric: "intent/v1".into(),
            engine: "literal/v1".into(),
            revision: self.version,
        };
        let fresh: BTreeSet<_> = events
            .get(rule.since as usize..)?
            .iter()
            .filter(|e| e.action == "personal.inbox.capture")
            .map(|e| e.target)
            .collect();
        let rows: Vec<_> = self
            .notes
            .iter()
            .filter(|n| n.learn && n.project_id == rule.project_id)
            .filter_map(|n| {
                let expected = n.label?;
                let partition = if n.id == rule.seed {
                    Partition::Correction
                } else if fresh.contains(&n.id) {
                    Partition::Holdout
                } else {
                    Partition::History
                };
                let before = self.predict(&n.text, n.project_id);
                let after = if n.text.to_lowercase().contains(&rule.phrase) {
                    rule.intent
                } else {
                    before
                };
                Some((family(&n.text), partition, expected, before, after))
            })
            .collect();
        let cases: Vec<_> = rows
            .iter()
            .map(|(f, p, e, b, a)| LabelCase {
                family: f,
                partition: *p,
                expected: *e,
                before: *b,
                after: *a,
                allowed: true,
            })
            .collect();
        let diff = compare_labels(&key, &key, &cases);
        let mut result = Replay {
            samples: rows.len(),
            before: 0,
            after: 0,
            holdouts: 0,
            regressions: 0,
            ready: diff.is_some_and(|c| c.reviewable()),
        };
        for (_, p, e, b, a) in rows {
            result.before += usize::from(e == b);
            result.after += usize::from(e == a);
            result.holdouts += usize::from(p == Partition::Holdout && a == e && b != e);
            result.regressions += usize::from(b == e && a != e);
        }
        Some(result)
    }
    fn invalidate(&mut self, id: Uuid) {
        if self.pending.as_ref().is_some_and(|r| r.seed == id) {
            self.pending = None
        }
        if let Some(i) = self.rules.iter().position(|r| r.evidence.contains(&id)) {
            self.rules.truncate(i);
            self.pending = None;
            self.version += 1;
        }
    }

    pub(super) fn validate(&self, desk: &Desk, ids: &mut BTreeSet<Uuid>) -> Result<()> {
        if self.notes.len() > LIMIT
            || self.rules.len() > 32
            || self.version > desk.revision
            || self
                .opc
                .is_some_and(|id| !desk.projects.iter().any(|p| p.id == id))
        {
            return Err(invalid("invalid inbox scope"));
        }
        for n in &self.notes {
            field(&n.text, 2000)?;
            if !ids.insert(n.id)
                || n.policy > self.version
                || n.learn && n.label.is_none()
                || n.project_id.is_some() && n.project_id != self.opc
            {
                return Err(invalid("invalid capture"));
            }
        }
        for r in self.rules.iter().chain(self.pending.iter()) {
            field(&r.phrase, 48)?;
            let seed = self.note(r.seed)?;
            if r.since > desk.revision
                || seed.project_id != r.project_id
                || !seed.learn
                || seed.label != Some(r.intent)
                || !seed.text.to_lowercase().contains(&r.phrase)
                || family(&r.phrase).chars().count() < 2
                || r.evidence.iter().any(|&id| {
                    !self.note(id).is_ok_and(|n| {
                        n.learn
                            && n.project_id == r.project_id
                            && n.text.to_lowercase().contains(&r.phrase)
                    })
                })
            {
                return Err(invalid("invalid inbox rule"));
            }
        }
        for r in &self.rules {
            if !r.evidence.contains(&r.seed) || r.evidence.len() < 2 {
                return Err(invalid("missing rule evidence"));
            }
        }
        Ok(())
    }
}

impl Desk {
    pub(super) fn intake(&mut self, owner: &str, cmd: InboxCommand) -> Result<Uuid> {
        let inbox = &mut self.inbox;
        match cmd {
            InboxCommand::Capture { text, opc } => {
                field(&text, 2000)?;
                if inbox.notes.len() >= LIMIT {
                    return Err(conflict("inbox full"));
                }
                let project_id = if opc {
                    Some(inbox.opc.ok_or_else(absent)?)
                } else {
                    None
                };
                let id = Uuid::new_v4();
                inbox.notes.push(Capture {
                    id,
                    text: text.trim().to_owned(),
                    at: Utc::now(),
                    predicted: inbox.predict(&text, project_id),
                    policy: inbox.version,
                    label: None,
                    learn: false,
                    done: false,
                    project_id,
                });
                Ok(id)
            }
            InboxCommand::Resolve { id, done } => {
                inbox
                    .notes
                    .iter_mut()
                    .find(|n| n.id == id)
                    .ok_or_else(absent)?
                    .done = done;
                Ok(id)
            }
            InboxCommand::Forget { id } => {
                inbox.note(id)?;
                inbox.invalidate(id);
                inbox.notes.retain(|n| n.id != id);
                Ok(id)
            }
            InboxCommand::Label {
                id,
                intent,
                learn,
                phrase,
            } => {
                let n = inbox.note(id)?;
                if let Some(s) = &phrase {
                    field(s, 48)?;
                    if !learn
                        || family(s).chars().count() < 2
                        || !n.text.to_lowercase().contains(&s.trim().to_lowercase())
                        || inbox.predict(&n.text, n.project_id) == intent
                    {
                        return Err(invalid("expected a correction and a phrase from this note"));
                    }
                    if inbox.pending.is_some() {
                        return Err(conflict("review the previous correction first"));
                    }
                }
                if n.learn && (!learn || n.label != Some(intent)) {
                    inbox.invalidate(id)
                }
                let n = inbox
                    .notes
                    .iter_mut()
                    .find(|n| n.id == id)
                    .ok_or_else(absent)?;
                n.label = Some(intent);
                n.learn = learn;
                if let Some(s) = phrase {
                    inbox.pending = Some(Pattern {
                        seed: id,
                        project_id: n.project_id,
                        phrase: s.trim().to_lowercase(),
                        intent,
                        since: self.revision + 1,
                        evidence: vec![],
                    });
                }
                Ok(id)
            }
            InboxCommand::DecidePattern { enable } => {
                if enable
                    && (inbox.rules.len() >= 32
                        || !inbox.replay(&self.events).is_some_and(|c| c.ready))
                {
                    return Err(conflict("replay not eligible"));
                }
                let mut pattern = inbox.pending.take().ok_or_else(absent)?;
                let id = pattern.seed;
                if enable {
                    pattern.evidence = inbox
                        .notes
                        .iter()
                        .filter(|n| {
                            n.learn
                                && n.project_id == pattern.project_id
                                && n.text.to_lowercase().contains(&pattern.phrase)
                        })
                        .map(|n| n.id)
                        .collect();
                    inbox.rules.push(pattern);
                    inbox.version += 1;
                }
                Ok(id)
            }
            InboxCommand::UndoPattern => {
                let rule = inbox.rules.pop().ok_or_else(absent)?;
                inbox.pending = None;
                inbox.version += 1;
                Ok(rule.seed)
            }
            InboxCommand::OpenOpc => {
                if inbox.opc.is_some() {
                    return Err(conflict("self-operation workspace exists"));
                }
                if self.projects.len() >= 64 {
                    return Err(conflict("project limit reached"));
                }
                let id = Uuid::new_v4();
                self.projects.push(Project {
                    id,
                    name: "OPC-001 · Workdeck".into(),
                    tasks: vec![],
                    versions: vec![Version::initial(owner)],
                    proposals: vec![],
                    auto_replay: false,
                });
                inbox.opc = Some(id);
                Ok(id)
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum InboxCommand {
    Capture {
        text: String,
        #[serde(default)]
        opc: bool,
    },
    Resolve {
        id: Uuid,
        done: bool,
    },
    Forget {
        id: Uuid,
    },
    Label {
        id: Uuid,
        intent: Intent,
        learn: bool,
        phrase: Option<String>,
    },
    DecidePattern {
        enable: bool,
    },
    UndoPattern,
    OpenOpc,
}

impl InboxCommand {
    pub(super) fn action(&self) -> &'static str {
        match self {
            Self::Capture { .. } => "personal.inbox.capture",
            Self::Resolve { .. } => "personal.inbox.resolve",
            Self::Forget { .. } => "personal.inbox.forget",
            Self::Label { .. } => "personal.inbox.label",
            Self::DecidePattern { enable: true } => "personal.inbox.enable",
            Self::DecidePattern { enable: false } => "personal.inbox.dismiss",
            Self::UndoPattern => "personal.inbox.rollback",
            Self::OpenOpc => "personal.inbox.opc",
        }
    }
}
