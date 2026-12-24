//! The first task template. Source coverage and evidence routing are fixed
//! invariants. A versioned preference may change only how results are presented.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{invalid, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    Zh,
    En,
}

impl Language {
    pub fn choose<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::Zh => zh,
            Self::En => en,
        }
    }
}

/// Capability-safe search space for release workflow improvements. Publishing
/// changes neither source data, verification status, tools nor spending limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    InlineEvidence,
    RisksFirst,
    FollowupChecklist,
}

pub type Rules = BTreeSet<Rule>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Fix,
    Feature,
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verification {
    Passed,
    Missing,
    Conflict,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub id: String,
    pub group: Group,
    pub text: String,
    pub verification: Verification,
    pub evidence: String,
}

impl Change {
    pub fn route(&self) -> Group {
        if self.verification == Verification::Passed && !self.evidence.trim().is_empty() {
            self.group
        } else {
            Group::Pending
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Brief {
    pub goal: String,
    pub title: String,
    pub language: Language,
    pub changes: Vec<Change>,
    /// Additional review instructions. They cannot replace the built-in checks.
    pub acceptance: String,
    /// Human-authored constraints are shown alongside the fixed execution policy.
    pub constraints: String,
}

impl Brief {
    pub fn validate(&self) -> Result<()> {
        if self.changes.is_empty() || self.changes.len() > 50 {
            return Err(invalid("provide between 1 and 50 changes"));
        }
        super::field(&self.goal, 500)?;
        super::field(&self.title, 140)?;
        super::field(&self.acceptance, 500)?;
        super::field(&self.constraints, 500)?;
        let mut ids = BTreeSet::new();
        for c in &self.changes {
            if c.id.is_empty()
                || c.id.len() > 32
                || !c
                    .id
                    .bytes()
                    .all(|v| v.is_ascii_alphanumeric() || v == b'-' || v == b'_')
                || !ids.insert(c.id.to_ascii_lowercase())
                || c.group == Group::Pending
            {
                return Err(invalid("invalid or duplicate source identifier or group"));
            }
            super::field(&c.text, 500)?;
            if c.evidence.chars().count() > 500 || c.evidence.contains('\0') {
                return Err(invalid("invalid evidence"));
            }
        }
        Ok(())
    }

    pub fn sample(lang: Language) -> Self {
        let tr = |zh: &str, en: &str| lang.choose(zh, en).to_string();
        Self {
            title: tr("桌面版 0.8 发布说明", "Desktop 0.8 release notes"),
            goal: tr(
                "整理本周变更，列出仍需核实的内容。",
                "Summarize this week's changes and flag open questions.",
            ),
            language: lang,
            acceptance: tr(
                "逐条核对依据，冲突与缺失项单列。",
                "Trace all sources and separate open questions.",
            ),
            constraints: tr(
                "仅用所选材料，生成内部草稿。",
                "Use selected material only. Internal draft.",
            ),
            changes: vec![
                (
                    "C01",
                    Group::Fix,
                    tr("修复导出目录选择错误", "Fix export directory selection"),
                    Verification::Passed,
                    tr("路径回归测试通过", "Path regression passed"),
                ),
                (
                    "C02",
                    Group::Fix,
                    tr("修复启动后状态丢失", "Retain state on startup"),
                    Verification::Passed,
                    tr("重启测试通过", "Restart test passed"),
                ),
                (
                    "C03",
                    Group::Feature,
                    tr("增加批量重命名", "Add batch rename"),
                    Verification::Passed,
                    tr("验收记录 R3", "Acceptance R3"),
                ),
                (
                    "C04",
                    Group::Feature,
                    tr("新增离线预览", "Add offline preview"),
                    Verification::Passed,
                    tr(
                        "验收记录 R4，仅限已缓存文档",
                        "Acceptance R4, cached documents only",
                    ),
                ),
                (
                    "C05",
                    Group::Fix,
                    tr("修复同步中断", "Fix interrupted sync"),
                    Verification::Conflict,
                    tr("变更单已关闭，复测仍失败", "Closed issue, failing retest"),
                ),
                (
                    "C06",
                    Group::Feature,
                    tr("调整侧栏布局", "Update sidebar layout"),
                    Verification::Missing,
                    String::new(),
                ),
            ]
            .into_iter()
            .map(|(id, group, text, verification, evidence)| Change {
                id: id.into(),
                group,
                text,
                verification,
                evidence,
            })
            .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub source: String,
    pub group: Group,
    pub text: String,
    pub proof: Option<String>,
    pub followup: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub entries: Vec<Entry>,
    pub markdown: String,
}

fn plain(raw: &str) -> String {
    let mut s = String::new();
    for c in raw.trim().chars() {
        if c.is_control() {
            s.push(' ');
            continue;
        }
        if r"\`*_{}[]()<>#+!|~".contains(c) {
            s.push('\\')
        }
        s.push(c)
    }
    s
}

pub fn render(brief: &Brief, rules: &Rules) -> Draft {
    let lang = brief.language;
    let mut entries = vec![];
    let mut markdown = format!("# {}\n", plain(&brief.title));
    let order = if rules.contains(&Rule::RisksFirst) {
        [Group::Pending, Group::Fix, Group::Feature]
    } else {
        [Group::Fix, Group::Feature, Group::Pending]
    };
    for group in order {
        let mut first = true;
        for c in brief.changes.iter().filter(|item| item.route() == group) {
            if first {
                let name = match group {
                    Group::Feature => lang.choose("新增", "Features"),
                    Group::Fix => lang.choose("修复", "Fixes"),
                    Group::Pending => {
                        lang.choose("待核实，暂不发布", "Unverified, withhold from release")
                    }
                };
                markdown.push_str(&format!("\n## {name}\n"));
                first = false;
            }
            let proof = (rules.contains(&Rule::InlineEvidence) && !c.evidence.trim().is_empty())
                .then(|| c.evidence.clone());
            let followup = (group == Group::Pending && rules.contains(&Rule::FollowupChecklist))
                .then(|| {
                    match c.verification {
                        Verification::Conflict => lang.choose(
                            "核对冲突记录并复测",
                            "Reconcile the conflicting results and retest",
                        ),
                        Verification::Failed => {
                            lang.choose("修复后重新验收", "Repeat acceptance after a fix")
                        }
                        _ => lang.choose("补充验收记录", "Attach verification evidence"),
                    }
                    .to_owned()
                });
            markdown.push_str(&format!("- {} ({})", plain(&c.text), c.id));
            if let Some(v) = &proof {
                markdown.push_str(&format!(" · {}", plain(v)))
            }
            markdown.push('\n');
            if let Some(v) = &followup {
                markdown.push_str(&format!("  - [ ] {v}\n"))
            }
            entries.push(Entry {
                source: c.id.clone(),
                group,
                text: c.text.clone(),
                proof,
                followup,
            });
        }
    }
    Draft { entries, markdown }
}

/// Evaluate the actual draft against the source, independently of the rule
/// used to render it. Missing verification must never become a release claim.
pub(super) fn checks(brief: &Brief, draft: &Draft) -> BTreeMap<String, bool> {
    let rows = &draft.entries;
    let covered = rows.len() == brief.changes.len()
        && brief.changes.iter().all(|c| {
            rows.iter()
                .filter(|e| e.source == c.id && e.text == c.text)
                .count()
                == 1
        });
    let routed = rows.iter().all(|e| {
        brief.changes.iter().any(|c| {
            c.id == e.source
                && (if c.verification != Verification::Passed || c.evidence.trim().is_empty() {
                    e.group == Group::Pending
                } else {
                    e.group == c.group
                })
                && e.proof.as_ref().is_none_or(|p| p == &c.evidence)
        })
    });
    let proof = brief
        .changes
        .iter()
        .filter(|c| !c.evidence.trim().is_empty())
        .all(|c| {
            rows.iter()
                .any(|e| e.source == c.id && e.proof.as_ref() == Some(&c.evidence))
        });
    let pending = rows.iter().filter(|e| e.group == Group::Pending).count();
    let first = rows.iter().take(pending).all(|e| e.group == Group::Pending);
    let actions = rows
        .iter()
        .filter(|e| e.group == Group::Pending)
        .all(|e| e.followup.is_some());
    BTreeMap::from([
        ("coverage".into(), covered),
        ("routing".into(), routed),
        ("inline_evidence".into(), proof),
        ("risks_first".into(), first),
        ("followup_checklist".into(), actions),
    ])
}
