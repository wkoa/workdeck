//! Deterministic bilingual (English + Chinese) Workdeck Copilot executing every
//! workspace and conference panel capability strictly through the Cordon `L0–L3`
//! [`TauriCordonBridge`] and [`SopManager`].

use std::sync::{Arc, RwLock};

use cordon_core::{CordonError, ExecutionContext, RiskTier};
use cordon_tauri_bridge::{BridgeError, InvokeOutcome, PendingConsent, TauriCordonBridge};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use workgraph_schema::InteractiveCard;

use crate::actions::build_approval_card;
use crate::error::WorkdeckError;
use crate::sops::SopManager;
use crate::workspace::{WorkspaceStore, DEFAULT_OPS_CHANNEL, DEMO_PANEL_ID};

const COPILOT_AGENT_LABEL: &str = "workdeck-copilot";

/// Encodes a canonical Cordon action identifier (e.g., `"office.task.create"`) into an
/// OpenAI-compliant function tool name (`"office__task__create"`, matching `^[a-zA-Z0-9_-]+$`).
pub fn encode_openai_tool_name(action_name: &str) -> String {
    action_name.trim().replace('.', "__")
}

/// Decodes an OpenAI function tool name (e.g., `"office__task__create"`) back into its
/// canonical Cordon action identifier (`"office.task.create"`). Canonical dotted names pass
/// through unchanged.
pub fn decode_openai_tool_name(tool_name: &str) -> String {
    tool_name.trim().replace("__", ".")
}

/// Structured reply returned by [`WorkdeckCopilot::handle_prompt`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CopilotReply {
    /// Human-readable assistant response text.
    pub reply: String,
    /// Cordon action or SOP identifier invoked, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_invoked: Option<String>,
    /// Execution status: `"completed"`, `"consent_required"`, `"sop_started"`, `"denied"`, or `"info"`.
    pub status: String,
    /// Structured JSON payload produced by the invoked action or SOP.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    /// Pending L2 HITL consent prompt when an `L2HumanConsent` action paused for approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_consent: Option<Box<PendingConsent>>,
    /// Validated Workgraph interactive card (approval prompt or SOP progress).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<Box<InteractiveCard>>,
    /// Cordon audit sequence number when an action executed immediately.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_seq: Option<u64>,
    /// Cordon audit entry SHA-256 hash when an action executed immediately.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_hash: Option<String>,
}

/// Clean-room deterministic Copilot routing English, Chinese, and slash commands strictly
/// through [`TauriCordonBridge::invoke`] so every operation obeys Cordon `L0–L3` risk tiers,
/// Ed25519 human consent gates, and the tamper-evident SHA-256 audit log.
#[derive(Debug, Clone)]
pub struct WorkdeckCopilot {
    bridge: Arc<TauriCordonBridge>,
    workspace: Arc<RwLock<WorkspaceStore>>,
    sops: Arc<SopManager>,
}

impl WorkdeckCopilot {
    /// Creates a new [`WorkdeckCopilot`] wired to the shared Cordon bridge, workspace store,
    /// and Waybook SOP manager.
    pub fn new(
        bridge: Arc<TauriCordonBridge>,
        workspace: Arc<RwLock<WorkspaceStore>>,
        sops: Arc<SopManager>,
    ) -> Self {
        Self {
            bridge,
            workspace,
            sops,
        }
    }

    /// Builds OpenAI function-calling tool definitions (`tools` array entries) for every
    /// `L0`/`L1`/`L2` Cordon action visible to `ctx`.
    ///
    /// Security invariants:
    /// - Strictly excludes all [`RiskTier::L3Forbidden`] actions (e.g., `panel.factory.reset`).
    /// - Only exposes actions whose `required_scopes` are a subset of `ctx.effective_scopes()`.
    /// - Encodes tool names via [`encode_openai_tool_name`] so every function name matches
    ///   OpenAI's `^[a-zA-Z0-9_-]+$` constraint.
    pub fn cordon_openai_tools_for(&self, ctx: &ExecutionContext) -> Vec<Value> {
        let effective_scopes = ctx.effective_scopes();
        let mut descriptors = self.bridge.list_actions();
        descriptors.sort_by(|a, b| a.name.cmp(&b.name));

        descriptors
            .into_iter()
            .filter(|desc| {
                desc.risk_tier != RiskTier::L3Forbidden
                    && desc
                        .required_scopes
                        .iter()
                        .all(|scope| effective_scopes.contains(scope))
            })
            .map(|desc| {
                let tier_tag = match desc.risk_tier {
                    RiskTier::L0ReadOnly => "L0ReadOnly",
                    RiskTier::L1ReversibleDraft => "L1ReversibleDraft",
                    RiskTier::L2HumanConsent => "L2HumanConsent - requires human approval",
                    RiskTier::L3Forbidden => "L3Forbidden",
                };
                let parameters = if desc.input_schema.is_object() {
                    desc.input_schema
                } else {
                    json!({ "type": "object", "properties": {} })
                };
                json!({
                    "type": "function",
                    "function": {
                        "name": encode_openai_tool_name(&desc.name),
                        "description": format!("[{tier_tag}] {}", desc.description),
                        "parameters": parameters,
                    }
                })
            })
            .collect()
    }

    /// Executes an LLM tool call strictly through [`TauriCordonBridge::invoke`].
    ///
    /// Accepts either OpenAI-encoded tool names (`"panel__app__restart"`) or canonical
    /// Cordon action names (`"panel.app.restart"`).
    ///
    /// - `L0`/`L1`: returns `status = "completed"` with `audit_seq` and `audit_hash`.
    /// - `L2HumanConsent`: pauses execution, posts a validated Workgraph `ApprovalRequest`
    ///   card to `#ops-conference-rooms`, and returns `status = "consent_required"` with
    ///   `pending_consent` and `card`.
    /// - `L3Forbidden`, missing scopes, or unknown actions: returns `status = "denied"`
    ///   while preserving Cordon's SHA-256 audit trail.
    pub async fn execute_llm_tool_call(
        &self,
        ctx: &ExecutionContext,
        action_name: &str,
        params: Value,
    ) -> Result<CopilotReply, WorkdeckError> {
        let canonical = decode_openai_tool_name(action_name);
        if canonical.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "LLM tool action_name must not be empty".into(),
            ));
        }
        let normalized_params = if params.is_null() { json!({}) } else { params };

        match self
            .bridge
            .invoke(ctx, canonical.clone(), normalized_params)
            .await
        {
            Ok(InvokeOutcome::Completed {
                output,
                audit_seq,
                audit_hash,
            }) => Ok(CopilotReply {
                reply: format!(
                    "Executed Cordon action `{canonical}` (audited at seq #{audit_seq})."
                ),
                action_invoked: Some(canonical),
                status: "completed".into(),
                data: Some(output),
                pending_consent: None,
                card: None,
                audit_seq: Some(audit_seq),
                audit_hash: Some(audit_hash),
            }),
            Ok(InvokeOutcome::ConsentRequired { prompt }) => self.handle_consent_required(prompt),
            Err(BridgeError::Cordon(err)) => match err {
                CordonError::InsufficientScopes { .. }
                | CordonError::ForbiddenAction(_)
                | CordonError::ExecutionFailed(_) => {
                    self.handle_bridge_error(&canonical, BridgeError::Cordon(err))
                }
                other => Ok(CopilotReply {
                    reply: format!("Action `{canonical}` denied by Cordon policy: {other}"),
                    action_invoked: Some(canonical),
                    status: "denied".into(),
                    data: None,
                    pending_consent: None,
                    card: None,
                    audit_seq: None,
                    audit_hash: None,
                }),
            },
            Err(other) => Err(other.into()),
        }
    }

    /// Parses `prompt` (slash command or English/Chinese natural language) and executes the
    /// resolved capability through [`TauriCordonBridge::invoke`] or [`SopManager::start_sop`].
    pub async fn handle_prompt(
        &self,
        ctx: &ExecutionContext,
        prompt: &str,
    ) -> Result<CopilotReply, WorkdeckError> {
        let trimmed = prompt.trim();
        if trimmed.is_empty() {
            return Ok(help_reply());
        }

        if trimmed.starts_with('/') {
            return self.handle_slash_command(ctx, trimmed).await;
        }

        self.handle_natural_command(ctx, trimmed).await
    }

    async fn handle_slash_command(
        &self,
        ctx: &ExecutionContext,
        trimmed: &str,
    ) -> Result<CopilotReply, WorkdeckError> {
        let (cmd_raw, rest) = split_first_token(trimmed);
        let cmd = cmd_raw.to_ascii_lowercase();
        let arg = rest.trim();

        match cmd.as_str() {
            "/help" => Ok(help_reply()),
            "/summary" => {
                self.invoke_and_format(
                    ctx,
                    "office.workspace.summary",
                    json!({}),
                    format_summary_reply,
                )
                .await
            }
            "/task" => {
                if arg.is_empty() {
                    return Ok(info_reply(
                        "Usage: /task <title> [--priority low|medium|high|urgent] [--assignee <user_id>] [--due YYYY-MM-DD]",
                    ));
                }
                let params = parse_task_args(arg);
                self.invoke_and_format(ctx, "office.task.create", params, |out| {
                    let title = out["title"].as_str().unwrap_or("task");
                    let id = out["id"].as_str().unwrap_or("");
                    let priority = out["priority"].as_str().unwrap_or("medium");
                    format!("Created Kanban task `{title}` (id: `{id}`, priority: `{priority}`).")
                })
                .await
            }
            "/doc" => {
                if arg.is_empty() {
                    return Ok(info_reply("Usage: /doc <title> [| <markdown body>]"));
                }
                let (title, body) = match arg.split_once('|') {
                    Some((t, b)) => (t.trim(), b.trim()),
                    None => (arg, ""),
                };
                let mut params = json!({ "title": title });
                if !body.is_empty() {
                    if let Some(obj) = params.as_object_mut() {
                        obj.insert("body".into(), Value::String(body.to_string()));
                    }
                }
                self.invoke_and_format(ctx, "office.doc.create", params, |out| {
                    let title = out["title"].as_str().unwrap_or("document");
                    let id = out["doc_ref"]["id"].as_str().unwrap_or("");
                    format!("Created collaborative document `{title}` (workgraph://document/{id}).")
                })
                .await
            }
            "/meeting" => {
                if arg.is_empty() {
                    return Ok(info_reply(
                        "Usage: /meeting <title> [--room <panel_id>] [--minutes <duration>]",
                    ));
                }
                let params = parse_meeting_args(arg);
                self.invoke_and_format(ctx, "office.meeting.schedule", params, |out| {
                    let title = out["title"].as_str().unwrap_or("meeting");
                    let code = out["meeting_room_code"].as_str().unwrap_or("");
                    let room = out["room_panel_id"]
                        .as_str()
                        .map(|r| format!(", room panel: `{r}`"))
                        .unwrap_or_default();
                    format!("Scheduled meeting `{title}` (room code: `{code}`{room}).")
                })
                .await
            }
            "/post" => {
                let (channel, body) = split_first_token(arg);
                if channel.is_empty() || body.trim().is_empty() {
                    return Ok(info_reply("Usage: /post <#channel> <message>"));
                }
                self.invoke_and_format(
                    ctx,
                    "office.channel.post",
                    json!({ "channel": channel, "body": body.trim() }),
                    |out| {
                        let ch = out["channel"].as_str().unwrap_or(channel);
                        let id = out["id"].as_str().unwrap_or("");
                        format!("Posted message `{id}` to `{ch}`.")
                    },
                )
                .await
            }
            "/diagnose" => {
                let panel_id = if arg.is_empty() {
                    DEMO_PANEL_ID.to_string()
                } else {
                    split_first_token(arg).0.to_string()
                };
                self.run_panel_diagnostics(ctx, &panel_id).await
            }
            "/restart" => {
                let panel_id = if arg.is_empty() {
                    DEMO_PANEL_ID.to_string()
                } else {
                    split_first_token(arg).0.to_string()
                };
                self.invoke_and_format(
                    ctx,
                    "panel.app.restart",
                    json!({ "panel_id": panel_id }),
                    |out| {
                        let id = out["panel_id"].as_str().unwrap_or(DEMO_PANEL_ID);
                        format!("Restarted panel agent application on `{id}`.")
                    },
                )
                .await
            }
            "/reboot" => {
                let panel_id = if arg.is_empty() {
                    DEMO_PANEL_ID.to_string()
                } else {
                    split_first_token(arg).0.to_string()
                };
                self.invoke_and_format(
                    ctx,
                    "panel.device.reboot",
                    json!({ "panel_id": panel_id }),
                    |out| {
                        let id = out["panel_id"].as_str().unwrap_or(DEMO_PANEL_ID);
                        format!("Initiated Device Owner reboot on `{id}`.")
                    },
                )
                .await
            }
            "/reset" => {
                let panel_id = if arg.is_empty() {
                    DEMO_PANEL_ID.to_string()
                } else {
                    split_first_token(arg).0.to_string()
                };
                self.invoke_and_format(
                    ctx,
                    "panel.factory.reset",
                    json!({ "panel_id": panel_id }),
                    |_| "Factory reset is permanently forbidden at L3.".to_string(),
                )
                .await
            }
            "/sop" => {
                let (sop_raw, panel_raw) = split_first_token(arg);
                if sop_raw.is_empty() {
                    return Ok(info_reply(
                        "Usage: /sop <android-panel-triage|android-panel-ota> [panel_id]",
                    ));
                }
                let panel_id = if panel_raw.trim().is_empty() {
                    DEMO_PANEL_ID
                } else {
                    split_first_token(panel_raw.trim()).0
                };
                self.start_sop_via_copilot(ctx, sop_raw, panel_id).await
            }
            _ => Ok(info_reply(&format!(
                "Unknown slash command `{cmd}`. Send `/help` to list supported Workdeck Copilot commands."
            ))),
        }
    }

    async fn handle_natural_command(
        &self,
        ctx: &ExecutionContext,
        trimmed: &str,
    ) -> Result<CopilotReply, WorkdeckError> {
        let lower = trimmed.to_ascii_lowercase();

        // Help intent (EN + ZH)
        if lower == "help"
            || lower.contains("what can you do")
            || trimmed.contains("帮助")
            || trimmed.contains("你能做什么")
        {
            return Ok(help_reply());
        }

        // L3 factory reset probe (EN + ZH) -> routed through Cordon so L3 denial is audited!
        if lower.contains("factory reset") || trimmed.contains("恢复出厂") {
            let panel_id = extract_panel_id(trimmed);
            return self
                .invoke_and_format(
                    ctx,
                    "panel.factory.reset",
                    json!({ "panel_id": panel_id }),
                    |_| "Factory reset is permanently forbidden at L3.".to_string(),
                )
                .await;
        }

        // L2 panel restart intent (EN + ZH)
        if (lower.contains("restart") && (lower.contains("panel") || lower.contains("room")))
            || (trimmed.contains("重启")
                && (trimmed.contains("平板")
                    || trimmed.contains("面板")
                    || trimmed.contains("会议屏")
                    || trimmed.contains("应用")
                    || lower.contains("panel")
                    || trimmed.contains("301")))
        {
            let panel_id = extract_panel_id(trimmed);
            return self
                .invoke_and_format(
                    ctx,
                    "panel.app.restart",
                    json!({ "panel_id": panel_id }),
                    |out| {
                        let id = out["panel_id"].as_str().unwrap_or(DEMO_PANEL_ID);
                        format!("Restarted panel agent application on `{id}`.")
                    },
                )
                .await;
        }

        // Waybook SOP intent (EN + ZH)
        if lower.contains("run sop")
            || lower.contains("start sop")
            || lower.contains("triage panel")
            || lower.contains("ota rollout")
            || trimmed.contains("执行sop")
            || trimmed.contains("运行sop")
            || trimmed.contains("故障排查")
            || trimmed.contains("ota升级")
            || trimmed.contains("执行升级")
        {
            let sop_id = if lower.contains("ota") || trimmed.contains("升级") {
                "android-panel-ota"
            } else {
                "android-panel-triage"
            };
            let panel_id = extract_panel_id(trimmed);
            return self.start_sop_via_copilot(ctx, sop_id, &panel_id).await;
        }

        // Panel diagnostics intent (EN + ZH)
        if lower.contains("diagnose")
            || lower.contains("inspect panel")
            || lower.contains("check panel")
            || lower.contains("panel health")
            || trimmed.contains("诊断")
            || trimmed.contains("巡检")
            || trimmed.contains("检查面板")
            || trimmed.contains("面板状态")
        {
            let panel_id = extract_panel_id(trimmed);
            return self.run_panel_diagnostics(ctx, &panel_id).await;
        }

        // Task creation intent (EN + ZH)
        if let Some(title) = strip_any_prefix(
            trimmed,
            &[
                "create task",
                "add task",
                "new task",
                "task:",
                "todo:",
                "创建任务",
                "新建任务",
                "添加任务",
                "待办",
            ],
        ) {
            let clean = title.trim_start_matches([':', '：', '-', ' ']).trim();
            if clean.is_empty() {
                return Ok(info_reply(
                    "Please specify a task title, e.g. `/task Prepare Q2 security audit` or `创建任务：准备Q2安全审计`.",
                ));
            }
            let params = parse_task_args(clean);
            return self
                .invoke_and_format(ctx, "office.task.create", params, |out| {
                    let t = out["title"].as_str().unwrap_or(clean);
                    let id = out["id"].as_str().unwrap_or("");
                    format!("Created Kanban task `{t}` (id: `{id}`).")
                })
                .await;
        }

        // Document creation intent (EN + ZH)
        if let Some(rest) = strip_any_prefix(
            trimmed,
            &[
                "create document",
                "create doc",
                "new doc",
                "write doc",
                "draft doc",
                "创建文档",
                "新建文档",
                "写文档",
            ],
        ) {
            let clean = rest.trim_start_matches([':', '：', '-', ' ']).trim();
            if clean.is_empty() {
                return Ok(info_reply(
                    "Please specify a document title, e.g. `/doc Architecture Notes` or `创建文档：周会纪要`.",
                ));
            }
            return self
                .invoke_and_format(ctx, "office.doc.create", json!({ "title": clean }), |out| {
                    let t = out["title"].as_str().unwrap_or(clean);
                    let id = out["doc_ref"]["id"].as_str().unwrap_or("");
                    format!("Created collaborative document `{t}` (workgraph://document/{id}).")
                })
                .await;
        }

        // Meeting scheduling intent (EN + ZH)
        if let Some(rest) = strip_any_prefix(
            trimmed,
            &[
                "schedule meeting",
                "book meeting",
                "create meeting",
                "book room",
                "预约会议",
                "安排会议",
                "创建会议",
                "预定会议室",
                "预订会议室",
            ],
        ) {
            let clean = rest.trim_start_matches([':', '：', '-', ' ']).trim();
            let title = if clean.is_empty() {
                "Team Sync Meeting"
            } else {
                clean
            };
            let mut params = parse_meeting_args(title);
            if params.get("room_panel_id").is_none()
                && (lower.contains("301") || lower.contains("panel-"))
            {
                let panel_id = extract_panel_id(trimmed);
                if let Some(obj) = params.as_object_mut() {
                    obj.insert("room_panel_id".into(), Value::String(panel_id));
                }
            }
            return self
                .invoke_and_format(ctx, "office.meeting.schedule", params, |out| {
                    let t = out["title"].as_str().unwrap_or(title);
                    let code = out["meeting_room_code"].as_str().unwrap_or("");
                    format!("Scheduled meeting `{t}` (room code: `{code}`).")
                })
                .await;
        }

        // Workspace summary intent (EN + ZH)
        if lower.contains("summary")
            || lower.contains("status")
            || lower.contains("overview")
            || trimmed.contains("概览")
            || trimmed.contains("汇总")
            || trimmed.contains("总结")
        {
            return self
                .invoke_and_format(
                    ctx,
                    "office.workspace.summary",
                    json!({}),
                    format_summary_reply,
                )
                .await;
        }

        Ok(info_reply(
            "I didn't recognize a specific action in that prompt. Try `/summary`, `/task <title>`, `/doc <title>`, `/meeting <title>`, `/diagnose panel-room-301`, `/restart panel-room-301`, `/sop android-panel-triage panel-room-301`, or natural Chinese/English commands like `创建任务：更新文档` or `预约会议：周例会`.",
        ))
    }

    async fn run_panel_diagnostics(
        &self,
        ctx: &ExecutionContext,
        panel_id: &str,
    ) -> Result<CopilotReply, WorkdeckError> {
        let health = match self
            .bridge
            .invoke(
                ctx,
                "panel.health.inspect".into(),
                json!({ "panel_id": panel_id }),
            )
            .await
        {
            Ok(InvokeOutcome::Completed {
                output,
                audit_seq,
                audit_hash,
            }) => (output, audit_seq, audit_hash),
            Ok(InvokeOutcome::ConsentRequired { prompt }) => {
                return self.handle_consent_required(prompt);
            }
            Err(err) => return self.handle_bridge_error("panel.health.inspect", err),
        };

        let casting = match self
            .bridge
            .invoke(
                ctx,
                "panel.casting.diagnose".into(),
                json!({ "panel_id": panel_id }),
            )
            .await
        {
            Ok(InvokeOutcome::Completed {
                output,
                audit_seq,
                audit_hash,
            }) => (output, audit_seq, audit_hash),
            Ok(InvokeOutcome::ConsentRequired { prompt }) => {
                return self.handle_consent_required(prompt);
            }
            Err(err) => return self.handle_bridge_error("panel.casting.diagnose", err),
        };

        let online = health.0["online"].as_bool().unwrap_or(false);
        let version = health.0["app_version"].as_str().unwrap_or("unknown");
        let cast_ready = casting.0["cast_receiver_supported"]
            .as_bool()
            .unwrap_or(false);
        Ok(CopilotReply {
            reply: format!(
                "Diagnostics for `{panel_id}`: online={online}, app_version={version}, cast_receiver_supported={cast_ready} (audited at seq #{}, #{}).",
                health.1, casting.1
            ),
            action_invoked: Some("panel.health.inspect+panel.casting.diagnose".into()),
            status: "completed".into(),
            data: Some(json!({
                "panel_id": panel_id,
                "health": health.0,
                "casting": casting.0,
            })),
            pending_consent: None,
            card: None,
            audit_seq: Some(casting.1),
            audit_hash: Some(casting.2),
        })
    }

    async fn start_sop_via_copilot(
        &self,
        ctx: &ExecutionContext,
        sop_id: &str,
        panel_id: &str,
    ) -> Result<CopilotReply, WorkdeckError> {
        let outcome = self
            .sops
            .start_sop(sop_id, panel_id, None, ctx.clone())
            .await?;

        {
            let mut ws = self
                .workspace
                .write()
                .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
            let _ = ws.post_message(
                DEFAULT_OPS_CHANNEL.into(),
                COPILOT_AGENT_LABEL.into(),
                format!(
                    "Copilot started SOP `{sop_id}` on panel `{panel_id}` (run `{}`).",
                    outcome.trace.run_id
                ),
                Some(outcome.card.clone()),
            )?;
        }

        let status = if outcome.suspended {
            "sop_started"
        } else {
            "completed"
        };
        let reply = if outcome.suspended {
            format!(
                "Started SOP `{sop_id}` on `{panel_id}` (run `{}`). Paused at human gate for operator approval.",
                outcome.trace.run_id
            )
        } else {
            format!(
                "Completed SOP `{sop_id}` on `{panel_id}` (run `{}`).",
                outcome.trace.run_id
            )
        };
        Ok(CopilotReply {
            reply,
            action_invoked: Some(format!("sop:{sop_id}")),
            status: status.into(),
            data: Some(
                serde_json::to_value(&outcome)
                    .map_err(|e| WorkdeckError::Internal(e.to_string()))?,
            ),
            pending_consent: None,
            card: Some(Box::new(outcome.card)),
            audit_seq: None,
            audit_hash: None,
        })
    }

    async fn invoke_and_format<F>(
        &self,
        ctx: &ExecutionContext,
        action: &str,
        params: Value,
        formatter: F,
    ) -> Result<CopilotReply, WorkdeckError>
    where
        F: FnOnce(&Value) -> String,
    {
        match self.bridge.invoke(ctx, action.to_string(), params).await {
            Ok(InvokeOutcome::Completed {
                output,
                audit_seq,
                audit_hash,
            }) => {
                let reply = formatter(&output);
                Ok(CopilotReply {
                    reply,
                    action_invoked: Some(action.to_string()),
                    status: "completed".into(),
                    data: Some(output),
                    pending_consent: None,
                    card: None,
                    audit_seq: Some(audit_seq),
                    audit_hash: Some(audit_hash),
                })
            }
            Ok(InvokeOutcome::ConsentRequired { prompt }) => self.handle_consent_required(prompt),
            Err(err) => self.handle_bridge_error(action, err),
        }
    }

    fn handle_consent_required(
        &self,
        prompt: PendingConsent,
    ) -> Result<CopilotReply, WorkdeckError> {
        let card = build_approval_card(&prompt)?;
        {
            let mut ws = self
                .workspace
                .write()
                .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
            let _ = ws.post_message(
                DEFAULT_OPS_CHANNEL.into(),
                COPILOT_AGENT_LABEL.into(),
                format!(
                    "Copilot paused L2 action `{}` awaiting Ed25519 human consent (request `{}`).",
                    prompt.action, prompt.request_id
                ),
                Some(card.clone()),
            )?;
        }

        let action = prompt.action.clone();
        let request_id = prompt.request_id;
        Ok(CopilotReply {
            reply: format!(
                "Action `{action}` is classified as L2HumanConsent and requires explicit human approval (request `{request_id}`). An interactive approval card has been posted to `#ops-conference-rooms`."
            ),
            action_invoked: Some(action),
            status: "consent_required".into(),
            data: None,
            pending_consent: Some(Box::new(prompt)),
            card: Some(Box::new(card)),
            audit_seq: None,
            audit_hash: None,
        })
    }

    fn handle_bridge_error(
        &self,
        action: &str,
        err: BridgeError,
    ) -> Result<CopilotReply, WorkdeckError> {
        match &err {
            BridgeError::Cordon(CordonError::InsufficientScopes { required, .. }) => {
                Ok(CopilotReply {
                    reply: format!(
                        "Permission denied for `{action}`: caller lacks required Cordon scopes {required:?}."
                    ),
                    action_invoked: Some(action.to_string()),
                    status: "denied".into(),
                    data: None,
                    pending_consent: None,
                    card: None,
                    audit_seq: None,
                    audit_hash: None,
                })
            }
            BridgeError::Cordon(CordonError::ForbiddenAction(_)) => Ok(CopilotReply {
                reply: format!(
                    "Policy hard-denied `{action}`: L3Forbidden actions are permanently blocked and recorded in the SHA-256 audit log."
                ),
                action_invoked: Some(action.to_string()),
                status: "denied".into(),
                data: None,
                pending_consent: None,
                card: None,
                audit_seq: None,
                audit_hash: None,
            }),
            BridgeError::Cordon(CordonError::ExecutionFailed(msg)) => Ok(CopilotReply {
                reply: format!("Action `{action}` could not be completed: {msg}"),
                action_invoked: Some(action.to_string()),
                status: "denied".into(),
                data: None,
                pending_consent: None,
                card: None,
                audit_seq: None,
                audit_hash: None,
            }),
            _ => Err(err.into()),
        }
    }
}

fn help_reply() -> CopilotReply {
    info_reply(
        "Workdeck Copilot (Cordon L0-L3 governed) commands:\n\
         - `/summary` | `工作区概览`: Inspect workspace counts and panel fleet status (L0)\n\
         - `/task <title> [--priority high]` | `创建任务：<标题>`: Create a Kanban task (L1)\n\
         - `/doc <title> [| body]` | `创建文档：<标题>`: Create a Workgraph document (L1)\n\
         - `/meeting <title> [--room panel-room-301]` | `预约会议：<主题>`: Schedule a meeting (L1)\n\
         - `/post <#channel> <message>`: Post to a messenger channel (L1)\n\
         - `/diagnose [panel_id]` | `诊断面板`: Inspect panel health & casting pipeline (L0)\n\
         - `/restart [panel_id]` | `重启面板`: Request L2 Ed25519 human-consented app restart (L2)\n\
         - `/sop <android-panel-triage|android-panel-ota> [panel_id]`: Start a Waybook SOP",
    )
}

fn info_reply(text: &str) -> CopilotReply {
    CopilotReply {
        reply: text.to_string(),
        action_invoked: None,
        status: "info".into(),
        data: None,
        pending_consent: None,
        card: None,
        audit_seq: None,
        audit_hash: None,
    }
}

fn format_summary_reply(out: &Value) -> String {
    let org = out["organization_name"]
        .as_str()
        .unwrap_or("Workdeck Workspace");
    let users = out["user_count"].as_u64().unwrap_or(0);
    let channels = out["channel_count"].as_u64().unwrap_or(0);
    let docs = out["document_count"].as_u64().unwrap_or(0);
    let tasks = out["task_count"].as_u64().unwrap_or(0);
    let approvals = out["pending_approval_count"].as_u64().unwrap_or(0);
    let meetings = out["calendar_event_count"].as_u64().unwrap_or(0);
    let online_panels = out["online_panel_count"].as_u64().unwrap_or(0);
    let total_panels = out["panel_count"].as_u64().unwrap_or(0);
    format!(
        "{org}: {users} users, {channels} channels, {docs} docs, {tasks} tasks, {approvals} pending OA approvals, {meetings} meetings, {online_panels}/{total_panels} conference panels online."
    )
}

fn split_first_token(input: &str) -> (&str, &str) {
    let trimmed = input.trim();
    match trimmed.find(char::is_whitespace) {
        Some(idx) => (&trimmed[..idx], trimmed[idx..].trim_start()),
        None => (trimmed, ""),
    }
}

fn strip_any_prefix<'a>(input: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    let lower = input.to_lowercase();
    for prefix in prefixes {
        if let Some(rest_lower) = lower.strip_prefix(&prefix.to_lowercase()) {
            let consumed_chars = input
                .chars()
                .count()
                .saturating_sub(rest_lower.chars().count());
            let byte_offset = input
                .char_indices()
                .nth(consumed_chars)
                .map(|(i, _)| i)
                .unwrap_or(input.len());
            return Some(&input[byte_offset..]);
        }
    }
    None
}

fn extract_panel_id(input: &str) -> String {
    for raw_tok in input.split_whitespace() {
        let clean =
            raw_tok.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_');
        if clean.starts_with("panel-") && clean.len() > "panel-".len() {
            return clean.to_string();
        }
    }
    DEMO_PANEL_ID.to_string()
}

fn parse_task_args(raw: &str) -> Value {
    let mut title_parts = Vec::new();
    let mut priority: Option<String> = None;
    let mut assignee_id: Option<String> = None;
    let mut due_date: Option<String> = None;

    let tokens: Vec<&str> = raw.split_whitespace().collect();
    let mut i = 0usize;
    while i < tokens.len() {
        match tokens[i] {
            "--priority" if i + 1 < tokens.len() => {
                priority = Some(tokens[i + 1].to_ascii_lowercase());
                i += 2;
            }
            "--assignee" if i + 1 < tokens.len() => {
                assignee_id = Some(tokens[i + 1].to_string());
                i += 2;
            }
            "--due" if i + 1 < tokens.len() => {
                due_date = Some(tokens[i + 1].to_string());
                i += 2;
            }
            tok => {
                title_parts.push(tok);
                i += 1;
            }
        }
    }

    let mut obj = serde_json::Map::new();
    obj.insert("title".into(), Value::String(title_parts.join(" ")));
    if let Some(p) = priority {
        obj.insert("priority".into(), Value::String(p));
    }
    if let Some(a) = assignee_id {
        obj.insert("assignee_id".into(), Value::String(a));
    }
    if let Some(d) = due_date {
        obj.insert("due_date".into(), Value::String(d));
    }
    Value::Object(obj)
}

fn parse_meeting_args(raw: &str) -> Value {
    let mut title_parts = Vec::new();
    let mut room_panel_id: Option<String> = None;
    let mut duration_minutes: Option<i64> = None;

    let tokens: Vec<&str> = raw.split_whitespace().collect();
    let mut i = 0usize;
    while i < tokens.len() {
        match tokens[i] {
            "--room" if i + 1 < tokens.len() => {
                room_panel_id = Some(tokens[i + 1].to_string());
                i += 2;
            }
            "--minutes" if i + 1 < tokens.len() => {
                duration_minutes = tokens[i + 1].parse::<i64>().ok();
                i += 2;
            }
            tok => {
                title_parts.push(tok);
                i += 1;
            }
        }
    }

    let mut obj = serde_json::Map::new();
    obj.insert("title".into(), Value::String(title_parts.join(" ")));
    if let Some(r) = room_panel_id {
        obj.insert("room_panel_id".into(), Value::String(r));
    }
    if let Some(m) = duration_minutes {
        obj.insert("duration_minutes".into(), Value::from(m));
    }
    Value::Object(obj)
}
