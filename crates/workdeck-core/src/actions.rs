//! Unified Cordon `L0–L3` action bus and HITL approval card helpers for Workdeck
//! office and Android conference panel operations.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use cordon_core::{ActionDescriptor, ActionHandler, ActionRegistry, ExecutionContext, RiskTier};
use cordon_tauri_bridge::PendingConsent;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;
use weir_manifest::SignedReleaseManifest;
use workgraph_schema::{
    ActionStyle, CardAction, CardPayload, EntityKind, EntityRef, InteractiveCard,
};

use crate::agent_wire::{ActionStatus, CastReceiverMode};
use crate::calendar::CreateCalendarEventInput;
use crate::error::WorkdeckError;
use crate::infra::ALLOWED_MANAGED_SERVICES;
use crate::messenger::PostMessageInput;
use crate::ota::{parse_panel_semver, DemoOtaAuthority, DEMO_ANDROID_CHANNEL};
use crate::panel::{generate_six_digit_cast_code, PanelRecord, SimulatedAndroidPanel};
use crate::tasks::{CreateTaskInput, TaskPriority, TaskStatus};
use crate::workspace::WorkspaceStore;

/// Outcome returned by a live connected Android panel agent when executing an action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveActionOutcome {
    /// Execution status reported by the Android panel agent.
    pub status: ActionStatus,
    /// Machine-readable status code.
    pub code: String,
    /// Human-readable status summary.
    pub message: String,
    /// Diagnostic key/value map returned by the panel agent.
    pub details: BTreeMap<String, String>,
}

/// Optional transport hook allowing `workdeck-server` to forward allowlisted Cordon actions
/// over `/ws/agent/{panel_id}` to real connected Android conference panels.
#[async_trait]
pub trait LivePanelDispatcher: Send + Sync + fmt::Debug {
    /// Dispatches `command` to the live Android panel `panel_id`, returning `Ok(None)` if
    /// no live WebSocket agent is currently connected for `panel_id`.
    async fn dispatch_action(
        &self,
        panel_id: &str,
        command: &str,
        actor: &str,
        args: BTreeMap<String, String>,
    ) -> Result<Option<LiveActionOutcome>, String>;
}

/// Default no-op dispatcher used when running `workdeck-core` standalone or in simulated mode.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopLiveDispatcher;

#[async_trait]
impl LivePanelDispatcher for NoopLiveDispatcher {
    async fn dispatch_action(
        &self,
        _panel_id: &str,
        _command: &str,
        _actor: &str,
        _args: BTreeMap<String, String>,
    ) -> Result<Option<LiveActionOutcome>, String> {
        Ok(None)
    }
}

/// Shared fleet & OTA runtime accessed by Cordon [`ActionHandler`] implementations.
#[derive(Debug)]
pub struct PanelRuntime {
    /// Live and simulated panel fleet metadata keyed by `panel_id`.
    pub panels: RwLock<BTreeMap<String, PanelRecord>>,
    /// Optional in-process `--demo` simulated Android conference panel.
    pub simulated_panel: RwLock<Option<SimulatedAndroidPanel>>,
    /// Ephemeral Ed25519 OTA signing/verification authority.
    pub ota: Arc<DemoOtaAuthority>,
    /// Live WebSocket transport dispatcher for connected physical Android panels.
    pub live_dispatcher: Arc<dyn LivePanelDispatcher>,
}

impl PanelRuntime {
    /// Creates a new [`PanelRuntime`] with optional demo panel seeding.
    pub fn new(
        demo_mode: bool,
        ota: Arc<DemoOtaAuthority>,
        live_dispatcher: Arc<dyn LivePanelDispatcher>,
    ) -> Result<Self, WorkdeckError> {
        let mut panels = BTreeMap::new();
        let sim = if demo_mode {
            let panel = SimulatedAndroidPanel::new_demo()?;
            let rec = panel.record();
            panels.insert(rec.panel_id.clone(), rec);
            Some(panel)
        } else {
            None
        };
        Ok(Self {
            panels: RwLock::new(panels),
            simulated_panel: RwLock::new(sim),
            ota,
            live_dispatcher,
        })
    }

    /// Lists all known panels (merging live panel records with the up-to-date simulated record).
    pub fn list_panels(&self) -> Result<Vec<PanelRecord>, WorkdeckError> {
        let mut map = self
            .panels
            .read()
            .map_err(|_| WorkdeckError::Internal("panels lock poisoned".into()))?
            .clone();
        if let Some(ref sim) = *self
            .simulated_panel
            .read()
            .map_err(|_| WorkdeckError::Internal("simulated panel lock poisoned".into()))?
        {
            let rec = sim.record();
            map.insert(rec.panel_id.clone(), rec);
        }
        Ok(map.into_values().collect())
    }

    /// Retrieves a single [`PanelRecord`] by `panel_id`.
    pub fn get_panel(&self, panel_id: &str) -> Result<Option<PanelRecord>, WorkdeckError> {
        if let Some(ref sim) = *self
            .simulated_panel
            .read()
            .map_err(|_| WorkdeckError::Internal("simulated panel lock poisoned".into()))?
        {
            let rec = sim.record();
            if rec.panel_id == panel_id {
                return Ok(Some(rec));
            }
        }
        let guard = self
            .panels
            .read()
            .map_err(|_| WorkdeckError::Internal("panels lock poisoned".into()))?;
        Ok(guard.get(panel_id).cloned())
    }

    /// Registers or updates a live panel record in the fleet registry.
    pub fn upsert_panel(&self, record: PanelRecord) -> Result<(), WorkdeckError> {
        let mut guard = self
            .panels
            .write()
            .map_err(|_| WorkdeckError::Internal("panels lock poisoned".into()))?;
        guard.insert(record.panel_id.clone(), record);
        Ok(())
    }

    /// Returns `true` iff `panel_id` is served by the in-process simulated Android panel.
    pub fn is_simulated_panel(&self, panel_id: &str) -> bool {
        self.simulated_panel
            .read()
            .ok()
            .and_then(|g| g.as_ref().map(|p| p.record().panel_id == panel_id))
            .unwrap_or(false)
    }

    fn sync_simulated_record(&self, rec: PanelRecord) {
        if let Ok(mut guard) = self.panels.write() {
            guard.insert(rec.panel_id.clone(), rec);
        }
    }
}

/// Registers all 10 clean-room Workdeck conference panel actions (`L0` through `L3`)
/// into `registry`.
pub fn register_default_actions(
    registry: &mut ActionRegistry,
    runtime: Arc<PanelRuntime>,
) -> Result<(), WorkdeckError> {
    let handlers: Vec<Arc<dyn ActionHandler>> = vec![
        Arc::new(PanelHealthInspectAction {
            runtime: Arc::clone(&runtime),
        }),
        Arc::new(PanelCastingDiagnoseAction {
            runtime: Arc::clone(&runtime),
        }),
        Arc::new(PanelCacheClearAction {
            runtime: Arc::clone(&runtime),
        }),
        Arc::new(PanelAppRestartAction {
            runtime: Arc::clone(&runtime),
        }),
        Arc::new(PanelOtaVerifyAction {
            runtime: Arc::clone(&runtime),
        }),
        Arc::new(PanelOtaInstallAction {
            runtime: Arc::clone(&runtime),
        }),
        Arc::new(PanelDeviceRebootAction {
            runtime: Arc::clone(&runtime),
        }),
        Arc::new(PanelCastStartAction {
            runtime: Arc::clone(&runtime),
        }),
        Arc::new(PanelCastStopAction {
            runtime: Arc::clone(&runtime),
        }),
        Arc::new(PanelFactoryResetAction),
    ];

    for handler in handlers {
        registry.register(handler)?;
    }
    Ok(())
}

/// Registers the 5 clean-room Workdeck office collaboration actions (`office.*`) into `registry`:
/// - `office.workspace.summary` (`L0ReadOnly`, scope `office:read`)
/// - `office.task.create` (`L1ReversibleDraft`, scope `office:write`)
/// - `office.doc.create` (`L1ReversibleDraft`, scope `office:write`)
/// - `office.meeting.schedule` (`L1ReversibleDraft`, scope `office:write`)
/// - `office.channel.post` (`L1ReversibleDraft`, scope `office:write`)
pub fn register_office_actions(
    registry: &mut ActionRegistry,
    workspace: Arc<RwLock<WorkspaceStore>>,
    runtime: Arc<PanelRuntime>,
) -> Result<(), WorkdeckError> {
    let handlers: Vec<Arc<dyn ActionHandler>> = vec![
        Arc::new(OfficeWorkspaceSummaryAction {
            workspace: Arc::clone(&workspace),
            runtime,
        }),
        Arc::new(OfficeTaskCreateAction {
            workspace: Arc::clone(&workspace),
        }),
        Arc::new(OfficeDocCreateAction {
            workspace: Arc::clone(&workspace),
        }),
        Arc::new(OfficeMeetingScheduleAction {
            workspace: Arc::clone(&workspace),
        }),
        Arc::new(OfficeChannelPostAction { workspace }),
    ];

    for handler in handlers {
        registry.register(handler)?;
    }
    Ok(())
}

/// Registers the 7 clean-room Workdeck infrastructure maintenance actions (`infra.*`, `L0–L3`):
/// - `infra.server.diagnose` (`L0ReadOnly`, scope `infra:read`)
/// - `infra.domain.audit_dns` (`L0ReadOnly`, scope `infra:read`)
/// - `infra.mail.queue_inspect` (`L0ReadOnly`, scope `infra:read`)
/// - `infra.domain.apply_dns` (`L2HumanConsent`, scope `infra:write`)
/// - `infra.mail.rotate_dkim` (`L2HumanConsent`, scope `infra:write`)
/// - `infra.server.restart_service` (`L2HumanConsent`, scope `infra:write`)
/// - `infra.domain.delete_zone` (`L3Forbidden`, scope `infra:admin`)
pub fn register_infra_actions(
    registry: &mut ActionRegistry,
    workspace: Arc<RwLock<WorkspaceStore>>,
) -> Result<(), WorkdeckError> {
    let handlers: Vec<Arc<dyn ActionHandler>> = vec![
        Arc::new(InfraServerDiagnoseAction {
            workspace: Arc::clone(&workspace),
        }),
        Arc::new(InfraDomainAuditDnsAction {
            workspace: Arc::clone(&workspace),
        }),
        Arc::new(InfraMailQueueInspectAction {
            workspace: Arc::clone(&workspace),
        }),
        Arc::new(InfraDomainApplyDnsAction {
            workspace: Arc::clone(&workspace),
        }),
        Arc::new(InfraMailRotateDkimAction {
            workspace: Arc::clone(&workspace),
        }),
        Arc::new(InfraServerRestartServiceAction { workspace }),
        Arc::new(InfraDomainDeleteZoneAction),
    ];

    for handler in handlers {
        registry.register(handler)?;
    }
    Ok(())
}

/// Builds a validated `workgraph_schema::InteractiveCard` (`CardPayload::ApprovalRequest`)
/// from a Cordon [`PendingConsent`] prompt so human operators can review and sign once
/// inside the workspace feed.
pub fn build_approval_card(prompt: &PendingConsent) -> Result<InteractiveCard, WorkdeckError> {
    let approval_ref = EntityRef::new(EntityKind::Approval, prompt.request_id.to_string())?;
    let card_id = format!("approval-{}", prompt.request_id);
    let card = InteractiveCard {
        card_id,
        title: format!("Approval Required: {}", prompt.action),
        summary: format!(
            "{} (principal: {}, digest: {}...)",
            prompt.summary,
            prompt.principal_id,
            &prompt.params_digest[..prompt.params_digest.len().min(12)]
        ),
        created_at: prompt.created_at,
        payload: CardPayload::ApprovalRequest {
            approval_ref,
            action: prompt.action.clone(),
            risk_tier: "l2_human_consent".into(),
            params_digest: prompt.params_digest.clone(),
            principal_id: prompt.principal_id.clone(),
            expires_at: prompt.expires_at,
        },
        actions: vec![
            CardAction {
                id: "approve".into(),
                label: "Approve & Sign Once".into(),
                style: ActionStyle::Primary,
                action_name: "workdeck.consent.approve".into(),
                requires_confirmation: true,
            },
            CardAction {
                id: "reject".into(),
                label: "Reject".into(),
                style: ActionStyle::Danger,
                action_name: "workdeck.consent.reject".into(),
                requires_confirmation: false,
            },
        ],
    };
    card.validate()?;
    Ok(card)
}

fn panel_id_from_params(params: &Value) -> Result<String, String> {
    params
        .get("panel_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "missing required string parameter 'panel_id'".to_string())
}

fn common_panel_schema() -> Value {
    json!({
        "type": "object",
        "required": ["panel_id"],
        "properties": {
            "panel_id": { "type": "string" }
        }
    })
}

fn format_live_outcome(panel_id: &str, out: LiveActionOutcome) -> Result<Value, String> {
    match out.status {
        ActionStatus::Succeeded => Ok(json!({
            "panel_id": panel_id,
            "live_agent": true,
            "status": "succeeded",
            "code": out.code,
            "message": out.message,
            "details": out.details,
        })),
        _ => Err(format!(
            "panel '{panel_id}' rejected/failed action ({:?} / {}): {}",
            out.status, out.code, out.message
        )),
    }
}

struct PanelHealthInspectAction {
    runtime: Arc<PanelRuntime>,
}

#[async_trait]
impl ActionHandler for PanelHealthInspectAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "panel.health.inspect".into(),
            description:
                "Inspect Android conference panel health, thermal, and capability telemetry".into(),
            risk_tier: RiskTier::L0ReadOnly,
            required_scopes: vec!["panel:read".into()],
            input_schema: common_panel_schema(),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let panel_id = panel_id_from_params(&params)?;
        if let Some(live) = self
            .runtime
            .live_dispatcher
            .dispatch_action(
                &panel_id,
                "panel.health.inspect",
                &ctx.actor_label(),
                BTreeMap::new(),
            )
            .await?
        {
            return format_live_outcome(&panel_id, live);
        }

        if self.runtime.is_simulated_panel(&panel_id) {
            let guard = self
                .runtime
                .simulated_panel
                .read()
                .map_err(|_| "simulated panel lock poisoned".to_string())?;
            if let Some(ref sim) = *guard {
                return Ok(sim.inspect_health());
            }
        }

        let panel = self
            .runtime
            .get_panel(&panel_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("panel '{panel_id}' not found"))?;
        Ok(json!({
            "panel_id": panel.panel_id,
            "endpoint_uri": panel.endpoint_ref.to_uri(),
            "room_name": panel.room_name,
            "online": panel.online,
            "simulated": panel.simulated,
            "app_version": panel.app_version,
            "version_code": panel.version_code,
            "capabilities": panel.capabilities,
            "telemetry": panel.telemetry,
        }))
    }
}

struct PanelCastingDiagnoseAction {
    runtime: Arc<PanelRuntime>,
}

#[async_trait]
impl ActionHandler for PanelCastingDiagnoseAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "panel.casting.diagnose".into(),
            description: "Diagnose wireless casting receiver state, codecs, and split-tunnel path"
                .into(),
            risk_tier: RiskTier::L0ReadOnly,
            required_scopes: vec!["panel:read".into()],
            input_schema: common_panel_schema(),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let panel_id = panel_id_from_params(&params)?;
        if let Some(live) = self
            .runtime
            .live_dispatcher
            .dispatch_action(
                &panel_id,
                "panel.casting.diagnose",
                &ctx.actor_label(),
                BTreeMap::new(),
            )
            .await?
        {
            return format_live_outcome(&panel_id, live);
        }

        if self.runtime.is_simulated_panel(&panel_id) {
            let guard = self
                .runtime
                .simulated_panel
                .read()
                .map_err(|_| "simulated panel lock poisoned".to_string())?;
            if let Some(ref sim) = *guard {
                return Ok(sim.diagnose_casting());
            }
        }

        let panel = self
            .runtime
            .get_panel(&panel_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("panel '{panel_id}' not found"))?;
        Ok(json!({
            "panel_id": panel.panel_id,
            "cast_receiver_supported": panel.capabilities.cast_receiver,
            "media_projection_ready": panel.capabilities.media_projection,
            "cast_mode": panel.cast_mode,
            "cast_code": panel.cast_code,
        }))
    }
}

struct PanelCacheClearAction {
    runtime: Arc<PanelRuntime>,
}

#[async_trait]
impl ActionHandler for PanelCacheClearAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "panel.cache.clear".into(),
            description: "Clear reversible conference panel agent caches without dropping pairing"
                .into(),
            risk_tier: RiskTier::L1ReversibleDraft,
            required_scopes: vec!["panel:write".into()],
            input_schema: common_panel_schema(),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let panel_id = panel_id_from_params(&params)?;
        if let Some(live) = self
            .runtime
            .live_dispatcher
            .dispatch_action(
                &panel_id,
                "panel.cache.clear",
                &ctx.actor_label(),
                BTreeMap::new(),
            )
            .await?
        {
            return format_live_outcome(&panel_id, live);
        }

        if self.runtime.is_simulated_panel(&panel_id) {
            let (out, rec) = {
                let mut guard = self
                    .runtime
                    .simulated_panel
                    .write()
                    .map_err(|_| "simulated panel lock poisoned".to_string())?;
                let sim = guard
                    .as_mut()
                    .ok_or_else(|| format!("panel '{panel_id}' not available"))?;
                (sim.clear_cache(), sim.record())
            };
            self.runtime.sync_simulated_record(rec);
            return Ok(out);
        }

        Err(format!("panel '{panel_id}' is offline or not connected"))
    }
}

struct PanelAppRestartAction {
    runtime: Arc<PanelRuntime>,
}

#[async_trait]
impl ActionHandler for PanelAppRestartAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "panel.app.restart".into(),
            description: "Restart the Workdeck Android conference panel agent application".into(),
            risk_tier: RiskTier::L2HumanConsent,
            required_scopes: vec!["panel:admin".into()],
            input_schema: common_panel_schema(),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let panel_id = panel_id_from_params(&params)?;
        if let Some(live) = self
            .runtime
            .live_dispatcher
            .dispatch_action(
                &panel_id,
                "panel.app.restart",
                &ctx.actor_label(),
                BTreeMap::new(),
            )
            .await?
        {
            return format_live_outcome(&panel_id, live);
        }

        if self.runtime.is_simulated_panel(&panel_id) {
            let (out, rec) = {
                let mut guard = self
                    .runtime
                    .simulated_panel
                    .write()
                    .map_err(|_| "simulated panel lock poisoned".to_string())?;
                let sim = guard
                    .as_mut()
                    .ok_or_else(|| format!("panel '{panel_id}' not available"))?;
                (sim.restart_app(), sim.record())
            };
            self.runtime.sync_simulated_record(rec);
            return Ok(out);
        }

        Err(format!("panel '{panel_id}' is offline or not connected"))
    }
}

struct PanelOtaVerifyAction {
    runtime: Arc<PanelRuntime>,
}

#[async_trait]
impl ActionHandler for PanelOtaVerifyAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "panel.ota.verify".into(),
            description: "Verify signed Weir Ed25519 Android APK OTA manifest, channel, monotonic versionCode, and cert pin".into(),
            risk_tier: RiskTier::L0ReadOnly,
            required_scopes: vec!["panel:read".into()],
            input_schema: json!({
                "type": "object",
                "required": ["panel_id"],
                "properties": {
                    "panel_id": { "type": "string" },
                    "channel": { "type": "string" },
                    "manifest": { "type": "object" }
                }
            }),
        }
    }

    async fn execute(&self, _ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let panel_id = panel_id_from_params(&params)?;
        let panel = self
            .runtime
            .get_panel(&panel_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("panel '{panel_id}' not found"))?;
        let signed = extract_or_demo_manifest(&self.runtime.ota, &params)?;
        let channel = params
            .get("channel")
            .and_then(Value::as_str)
            .unwrap_or(DEMO_ANDROID_CHANNEL);
        let current_ver = parse_panel_semver(&panel.app_version);
        let report = self.runtime.ota.evaluate_manifest(
            &signed,
            current_ver,
            panel.version_code,
            panel.android_api_level,
            channel,
            None,
            None,
        );
        if !report.valid {
            return Err(format!(
                "Weir OTA verification failed ({}): {}",
                report.code,
                report.error.unwrap_or_default()
            ));
        }
        serde_json::to_value(&report).map_err(|e| e.to_string())
    }
}

struct PanelOtaInstallAction {
    runtime: Arc<PanelRuntime>,
}

#[async_trait]
impl ActionHandler for PanelOtaInstallAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "panel.ota.install".into(),
            description:
                "Verify Weir Ed25519 manifest and dispatch silent Device Owner APK OTA installation"
                    .into(),
            risk_tier: RiskTier::L2HumanConsent,
            required_scopes: vec!["panel:admin".into()],
            input_schema: json!({
                "type": "object",
                "required": ["panel_id"],
                "properties": {
                    "panel_id": { "type": "string" },
                    "channel": { "type": "string" },
                    "artifact_url": { "type": "string" },
                    "manifest": { "type": "object" }
                }
            }),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let panel_id = panel_id_from_params(&params)?;
        let panel = self
            .runtime
            .get_panel(&panel_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("panel '{panel_id}' not found"))?;
        if !panel.capabilities.device_owner {
            return Err(format!(
                "panel '{panel_id}' does not have Device Owner MDM active; refusing silent OTA install"
            ));
        }

        let signed = extract_or_demo_manifest(&self.runtime.ota, &params)?;
        let channel = params
            .get("channel")
            .and_then(Value::as_str)
            .unwrap_or(DEMO_ANDROID_CHANNEL);
        let current_ver = parse_panel_semver(&panel.app_version);
        let report = self.runtime.ota.evaluate_manifest(
            &signed,
            current_ver,
            panel.version_code,
            panel.android_api_level,
            channel,
            None,
            None,
        );
        if !report.valid {
            return Err(format!(
                "Weir OTA verification failed before install ({}): {}",
                report.code,
                report.error.unwrap_or_default()
            ));
        }

        let version = report
            .version
            .clone()
            .unwrap_or_else(|| signed.manifest.version.clone());
        let version_code = report.version_code.unwrap_or(panel.version_code);

        let mut args = BTreeMap::new();
        args.insert("channel".into(), channel.to_string());
        args.insert(
            "manifest_json".into(),
            serde_json::to_string(&signed).map_err(|e| e.to_string())?,
        );
        if let Some(url) = params.get("artifact_url").and_then(Value::as_str) {
            args.insert("artifact_url".into(), url.to_string());
        } else {
            args.insert(
                "artifact_url".into(),
                format!(
                    "https://updates.example.com/{}",
                    report
                        .filename
                        .as_deref()
                        .unwrap_or("workdeck-panelagent.apk")
                ),
            );
        }

        if let Some(live) = self
            .runtime
            .live_dispatcher
            .dispatch_action(&panel_id, "panel.ota.install", &ctx.actor_label(), args)
            .await?
        {
            return format_live_outcome(&panel_id, live);
        }

        if self.runtime.is_simulated_panel(&panel_id) {
            let (out, rec) = {
                let mut guard = self
                    .runtime
                    .simulated_panel
                    .write()
                    .map_err(|_| "simulated panel lock poisoned".to_string())?;
                let sim = guard
                    .as_mut()
                    .ok_or_else(|| format!("panel '{panel_id}' not available"))?;
                let res = sim
                    .apply_ota_upgrade(&version, version_code)
                    .map_err(|e| e.to_string())?;
                (res, sim.record())
            };
            self.runtime.sync_simulated_record(rec);
            return Ok(json!({
                "verification": report,
                "install": out,
            }));
        }

        Err(format!("panel '{panel_id}' is offline or not connected"))
    }
}

struct PanelDeviceRebootAction {
    runtime: Arc<PanelRuntime>,
}

#[async_trait]
impl ActionHandler for PanelDeviceRebootAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "panel.device.reboot".into(),
            description: "Safely reboot an Android Device Owner conference panel".into(),
            risk_tier: RiskTier::L2HumanConsent,
            required_scopes: vec!["panel:admin".into()],
            input_schema: json!({
                "type": "object",
                "required": ["panel_id"],
                "properties": {
                    "panel_id": { "type": "string" },
                    "reason": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let panel_id = panel_id_from_params(&params)?;
        let panel = self
            .runtime
            .get_panel(&panel_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("panel '{panel_id}' not found"))?;
        if !panel.capabilities.device_owner {
            return Err(format!(
                "panel '{panel_id}' does not have Device Owner MDM active; refusing reboot"
            ));
        }

        let reason = params
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("workdeck_operator_reboot")
            .to_string();

        let mut args = BTreeMap::new();
        args.insert("reason".into(), reason.clone());
        if let Some(live) = self
            .runtime
            .live_dispatcher
            .dispatch_action(&panel_id, "panel.device.reboot", &ctx.actor_label(), args)
            .await?
        {
            return format_live_outcome(&panel_id, live);
        }

        if self.runtime.is_simulated_panel(&panel_id) {
            let (out, rec) = {
                let mut guard = self
                    .runtime
                    .simulated_panel
                    .write()
                    .map_err(|_| "simulated panel lock poisoned".to_string())?;
                let sim = guard
                    .as_mut()
                    .ok_or_else(|| format!("panel '{panel_id}' not available"))?;
                let res = sim.reboot_device(&reason).map_err(|e| e.to_string())?;
                (res, sim.record())
            };
            self.runtime.sync_simulated_record(rec);
            return Ok(out);
        }

        Err(format!("panel '{panel_id}' is offline or not connected"))
    }
}

struct PanelCastStartAction {
    runtime: Arc<PanelRuntime>,
}

#[async_trait]
impl ActionHandler for PanelCastStartAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "panel.cast.start".into(),
            description: "Activate wireless cast receiver mode with a fresh 6-digit pairing code"
                .into(),
            risk_tier: RiskTier::L1ReversibleDraft,
            required_scopes: vec!["panel:write".into()],
            input_schema: json!({
                "type": "object",
                "required": ["panel_id"],
                "properties": {
                    "panel_id": { "type": "string" },
                    "presenter_name": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let panel_id = panel_id_from_params(&params)?;
        let presenter = params
            .get("presenter_name")
            .and_then(Value::as_str)
            .map(str::to_string);

        let mut args = BTreeMap::new();
        if let Some(ref p) = presenter {
            args.insert("presenter_name".into(), p.clone());
        }
        if let Some(live) = self
            .runtime
            .live_dispatcher
            .dispatch_action(&panel_id, "panel.cast.start", &ctx.actor_label(), args)
            .await?
        {
            let code = live
                .details
                .get("cast_code")
                .cloned()
                .unwrap_or_else(generate_six_digit_cast_code);
            if let Ok(Some(mut rec)) = self.runtime.get_panel(&panel_id) {
                rec.cast_mode = CastReceiverMode::ReceiverReady;
                rec.cast_code = Some(code);
                let _ = self.runtime.upsert_panel(rec);
            }
            return format_live_outcome(&panel_id, live);
        }

        if self.runtime.is_simulated_panel(&panel_id) {
            let (out, rec) = {
                let mut guard = self
                    .runtime
                    .simulated_panel
                    .write()
                    .map_err(|_| "simulated panel lock poisoned".to_string())?;
                let sim = guard
                    .as_mut()
                    .ok_or_else(|| format!("panel '{panel_id}' not available"))?;
                (sim.start_cast_receiver(presenter), sim.record())
            };
            self.runtime.sync_simulated_record(rec);
            return Ok(out);
        }

        Err(format!("panel '{panel_id}' is offline or not connected"))
    }
}

struct PanelCastStopAction {
    runtime: Arc<PanelRuntime>,
}

#[async_trait]
impl ActionHandler for PanelCastStopAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "panel.cast.stop".into(),
            description: "Stop wireless cast receiver mode on the target conference panel".into(),
            risk_tier: RiskTier::L1ReversibleDraft,
            required_scopes: vec!["panel:write".into()],
            input_schema: common_panel_schema(),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let panel_id = panel_id_from_params(&params)?;
        if let Some(live) = self
            .runtime
            .live_dispatcher
            .dispatch_action(
                &panel_id,
                "panel.cast.stop",
                &ctx.actor_label(),
                BTreeMap::new(),
            )
            .await?
        {
            if let Ok(Some(mut rec)) = self.runtime.get_panel(&panel_id) {
                rec.cast_mode = CastReceiverMode::Stopped;
                rec.cast_code = None;
                let _ = self.runtime.upsert_panel(rec);
            }
            return format_live_outcome(&panel_id, live);
        }

        if self.runtime.is_simulated_panel(&panel_id) {
            let (out, rec) = {
                let mut guard = self
                    .runtime
                    .simulated_panel
                    .write()
                    .map_err(|_| "simulated panel lock poisoned".to_string())?;
                let sim = guard
                    .as_mut()
                    .ok_or_else(|| format!("panel '{panel_id}' not available"))?;
                (sim.stop_cast_receiver(), sim.record())
            };
            self.runtime.sync_simulated_record(rec);
            return Ok(out);
        }

        Err(format!("panel '{panel_id}' is offline or not connected"))
    }
}

struct PanelFactoryResetAction;

#[async_trait]
impl ActionHandler for PanelFactoryResetAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "panel.factory.reset".into(),
            description: "Permanently forbidden destructive factory wipe (L3 hard-denied)".into(),
            risk_tier: RiskTier::L3Forbidden,
            required_scopes: vec!["panel:admin".into()],
            input_schema: common_panel_schema(),
        }
    }

    async fn execute(&self, _ctx: &ExecutionContext, _params: Value) -> Result<Value, String> {
        Err("panel.factory.reset is permanently forbidden at L3".into())
    }
}

fn extract_or_demo_manifest(
    ota: &DemoOtaAuthority,
    params: &Value,
) -> Result<SignedReleaseManifest, String> {
    if let Some(raw) = params.get("manifest") {
        serde_json::from_value(raw.clone())
            .map_err(|err| format!("invalid signed release manifest JSON: {err}"))
    } else {
        ota.demo_manifest().map_err(|e| e.to_string())
    }
}

struct OfficeWorkspaceSummaryAction {
    workspace: Arc<RwLock<WorkspaceStore>>,
    runtime: Arc<PanelRuntime>,
}

#[async_trait]
impl ActionHandler for OfficeWorkspaceSummaryAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "office.workspace.summary".into(),
            description:
                "Inspect read-only office workspace counts (users, channels, docs, tasks, approvals, meetings, panels)".into(),
            risk_tier: RiskTier::L0ReadOnly,
            required_scopes: vec!["office:read".into()],
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
        }
    }

    async fn execute(&self, _ctx: &ExecutionContext, _params: Value) -> Result<Value, String> {
        let panels = self.runtime.list_panels().map_err(|e| e.to_string())?;
        let online_panels = panels.iter().filter(|p| p.online).count();
        let ws = self
            .workspace
            .read()
            .map_err(|_| "workspace lock poisoned".to_string())?;
        Ok(json!({
            "organization_name": ws.organization_name(),
            "initialized": ws.is_initialized(),
            "department_count": ws.department_count(),
            "user_count": ws.user_count(),
            "channel_count": ws.channel_count(),
            "message_count": ws.message_count(),
            "document_count": ws.document_count(),
            "card_count": ws.card_count(),
            "task_count": ws.task_count(),
            "pending_approval_count": ws.pending_approval_count(),
            "calendar_event_count": ws.calendar_event_count(),
            "panel_count": panels.len(),
            "online_panel_count": online_panels,
        }))
    }
}

struct OfficeTaskCreateAction {
    workspace: Arc<RwLock<WorkspaceStore>>,
}

#[async_trait]
impl ActionHandler for OfficeTaskCreateAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "office.task.create".into(),
            description: "Create a reversible Kanban task in the Workdeck task board".into(),
            risk_tier: RiskTier::L1ReversibleDraft,
            required_scopes: vec!["office:write".into()],
            input_schema: json!({
                "type": "object",
                "required": ["title"],
                "properties": {
                    "title": { "type": "string" },
                    "description": { "type": "string" },
                    "status": { "type": "string" },
                    "priority": { "type": "string" },
                    "assignee_id": { "type": "string" },
                    "due_date": { "type": "string" },
                    "labels": { "type": "array", "items": { "type": "string" } },
                    "linked_entities": { "type": "array", "items": { "type": "string" } }
                }
            }),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let title = required_non_empty_string(&params, "title")?;
        let description = params
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let status = match params.get("status").and_then(Value::as_str) {
            Some("in_progress") => TaskStatus::InProgress,
            Some("in_review") => TaskStatus::InReview,
            Some("done") => TaskStatus::Done,
            _ => TaskStatus::Backlog,
        };
        let priority = match params.get("priority").and_then(Value::as_str) {
            Some("low") => TaskPriority::Low,
            Some("high") => TaskPriority::High,
            Some("urgent") => TaskPriority::Urgent,
            _ => TaskPriority::Medium,
        };
        let assignee_id = params
            .get("assignee_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let due_date = params
            .get("due_date")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let labels: Vec<String> = params
            .get("labels")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let mut linked_entities = Vec::new();
        if let Some(arr) = params.get("linked_entities").and_then(Value::as_array) {
            for item in arr {
                if let Some(uri) = item.as_str() {
                    let parsed = EntityRef::parse_uri(uri)
                        .map_err(|e| format!("invalid linked entity URI '{uri}': {e}"))?;
                    linked_entities.push(parsed);
                }
            }
        }

        let task = {
            let mut ws = self
                .workspace
                .write()
                .map_err(|_| "workspace lock poisoned".to_string())?;
            let creator_id = ws
                .get_user(&ctx.principal.id)
                .map(|u| u.id)
                .unwrap_or_else(|| ctx.principal.id.clone());
            ws.create_task(CreateTaskInput {
                title,
                description,
                status,
                priority,
                assignee_id,
                creator_id,
                due_date,
                labels,
                linked_entities,
            })
            .map_err(|e| e.to_string())?
        };
        serde_json::to_value(&task).map_err(|e| e.to_string())
    }
}

struct OfficeDocCreateAction {
    workspace: Arc<RwLock<WorkspaceStore>>,
}

#[async_trait]
impl ActionHandler for OfficeDocCreateAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "office.doc.create".into(),
            description: "Create a collaborative dual-representation Workgraph document".into(),
            risk_tier: RiskTier::L1ReversibleDraft,
            required_scopes: vec!["office:write".into()],
            input_schema: json!({
                "type": "object",
                "required": ["title"],
                "properties": {
                    "id": { "type": "string" },
                    "title": { "type": "string" },
                    "body": { "type": "string" },
                    "markdown": { "type": "string" },
                    "summary": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let raw_title = required_non_empty_string(&params, "title")?;
        let clean_title = raw_title.replace(['\n', '\r'], " ");
        let doc_id = match params
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(explicit) => {
                let _ = EntityRef::new(EntityKind::Document, explicit)
                    .map_err(|e| format!("invalid document id '{explicit}': {e}"))?;
                explicit.to_string()
            }
            None => slugify_doc_id(&clean_title),
        };

        let markdown = if let Some(md) = params
            .get("markdown")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if md.starts_with("# ") {
                md.to_string()
            } else {
                format!("# {clean_title}\n\n{md}")
            }
        } else if let Some(body) = params
            .get("body")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            format!("# {clean_title}\n\n{body}")
        } else {
            format!("# {clean_title}\n\nDraft document created via Workdeck Cordon bus.")
        };

        let summary = params
            .get("summary")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Created via office.doc.create");

        let doc = {
            let mut ws = self
                .workspace
                .write()
                .map_err(|_| "workspace lock poisoned".to_string())?;
            ws.import_markdown_with_author(&doc_id, &markdown, &ctx.principal.id, summary)
                .map_err(|e| e.to_string())?
        };
        serde_json::to_value(&doc).map_err(|e| e.to_string())
    }
}

struct OfficeMeetingScheduleAction {
    workspace: Arc<RwLock<WorkspaceStore>>,
}

#[async_trait]
impl ActionHandler for OfficeMeetingScheduleAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "office.meeting.schedule".into(),
            description:
                "Schedule a calendar meeting with optional conflict-checked conference room booking"
                    .into(),
            risk_tier: RiskTier::L1ReversibleDraft,
            required_scopes: vec!["office:write".into()],
            input_schema: json!({
                "type": "object",
                "required": ["title"],
                "properties": {
                    "title": { "type": "string" },
                    "description": { "type": "string" },
                    "start_at": { "type": "string" },
                    "end_at": { "type": "string" },
                    "duration_minutes": { "type": "integer" },
                    "attendees": { "type": "array", "items": { "type": "string" } },
                    "room_panel_id": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let title = required_non_empty_string(&params, "title")?;
        let description = params
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let duration_mins = params
            .get("duration_minutes")
            .and_then(Value::as_i64)
            .filter(|&m| (5..=480).contains(&m))
            .unwrap_or(30);

        let start_at = match params.get("start_at").and_then(Value::as_str) {
            Some(raw) => DateTime::parse_from_rfc3339(raw)
                .map(|dt| dt.with_timezone(&Utc))
                .map_err(|e| format!("invalid start_at RFC3339 timestamp: {e}"))?,
            None => Utc::now() + Duration::minutes(15),
        };
        let end_at = match params.get("end_at").and_then(Value::as_str) {
            Some(raw) => DateTime::parse_from_rfc3339(raw)
                .map(|dt| dt.with_timezone(&Utc))
                .map_err(|e| format!("invalid end_at RFC3339 timestamp: {e}"))?,
            None => start_at + Duration::minutes(duration_mins),
        };
        let attendee_ids: Vec<String> = params
            .get("attendees")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let room_panel_id = params
            .get("room_panel_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let event = {
            let mut ws = self
                .workspace
                .write()
                .map_err(|_| "workspace lock poisoned".to_string())?;
            let organizer_id = ws
                .get_user(&ctx.principal.id)
                .map(|u| u.id)
                .unwrap_or_else(|| ctx.principal.id.clone());
            ws.create_calendar_event(CreateCalendarEventInput {
                title,
                description,
                organizer_id,
                attendee_ids,
                start_at,
                end_at,
                room_panel_id,
                meeting_room_code: None,
            })
            .map_err(|e| e.to_string())?
        };
        serde_json::to_value(&event).map_err(|e| e.to_string())
    }
}

struct OfficeChannelPostAction {
    workspace: Arc<RwLock<WorkspaceStore>>,
}

#[async_trait]
impl ActionHandler for OfficeChannelPostAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "office.channel.post".into(),
            description: "Post a message or threaded reply to a workspace messenger channel".into(),
            risk_tier: RiskTier::L1ReversibleDraft,
            required_scopes: vec!["office:write".into()],
            input_schema: json!({
                "type": "object",
                "required": ["channel", "body"],
                "properties": {
                    "channel": { "type": "string" },
                    "body": { "type": "string" },
                    "thread_root_id": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let channel = required_non_empty_string(&params, "channel")?;
        let body = required_non_empty_string(&params, "body")?;
        let thread_root_id = params
            .get("thread_root_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let msg = {
            let mut ws = self
                .workspace
                .write()
                .map_err(|_| "workspace lock poisoned".to_string())?;
            let author_id = ws.get_user(&ctx.principal.id).map(|u| u.id);
            ws.post_message_full(PostMessageInput {
                channel,
                author: ctx.principal.id.clone(),
                author_id,
                body,
                thread_root_id,
                attachments: Vec::new(),
                card: None,
            })
            .map_err(|e| e.to_string())?
        };
        serde_json::to_value(&msg).map_err(|e| e.to_string())
    }
}

fn required_non_empty_string(params: &Value, field: &str) -> Result<String, String> {
    params
        .get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("missing required non-empty string parameter '{field}'"))
}

fn slugify_doc_id(title: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= 32 {
            break;
        }
    }
    let clean = slug.trim_matches('-');
    let suffix = &Uuid::new_v4().simple().to_string()[..8];
    if clean.is_empty() {
        format!("doc-{suffix}")
    } else {
        format!("doc-{clean}-{suffix}")
    }
}

fn resolve_target_domain(ws: &WorkspaceStore, params: &Value) -> Result<String, String> {
    if let Some(explicit) = params
        .get("domain")
        .or_else(|| params.get("domain_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(explicit.to_string());
    }
    ws.default_managed_domain_name()
        .ok_or_else(|| "no managed domain configured; supply 'domain' parameter".to_string())
}

struct InfraServerDiagnoseAction {
    workspace: Arc<RwLock<WorkspaceStore>>,
}

#[async_trait]
impl ActionHandler for InfraServerDiagnoseAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "infra.server.diagnose".into(),
            description:
                "Inspect managed server fleet health, latency, and enterprise mail server status"
                    .into(),
            risk_tier: RiskTier::L0ReadOnly,
            required_scopes: vec!["infra:read".into()],
            input_schema: json!({
                "type": "object",
                "properties": {
                    "server_id": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, _ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let filter_id = params
            .get("server_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let ws = self
            .workspace
            .read()
            .map_err(|_| "workspace lock poisoned".to_string())?;
        let all_servers = ws.list_managed_servers();
        let servers: Vec<_> = match filter_id {
            Some(target) => {
                let matched: Vec<_> = all_servers
                    .into_iter()
                    .filter(|s| {
                        s.id == target
                            || s.name.eq_ignore_ascii_case(target)
                            || s.host.eq_ignore_ascii_case(target)
                    })
                    .collect();
                if matched.is_empty() {
                    return Err(format!("managed server '{target}' not found"));
                }
                matched
            }
            None => all_servers,
        };
        let healthy_count = servers
            .iter()
            .filter(|s| s.status == crate::infra::ServerHealthStatus::Healthy)
            .count();
        let mail = ws.public_mail_server_config();

        Ok(json!({
            "server_count": servers.len(),
            "healthy_count": healthy_count,
            "servers": servers,
            "mail_server": mail,
        }))
    }
}

struct InfraDomainAuditDnsAction {
    workspace: Arc<RwLock<WorkspaceStore>>,
}

#[async_trait]
impl ActionHandler for InfraDomainAuditDnsAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "infra.domain.audit_dns".into(),
            description:
                "Audit a managed domain's Web, MX, SPF, DKIM, and DMARC DNS records and score readiness"
                    .into(),
            risk_tier: RiskTier::L0ReadOnly,
            required_scopes: vec!["infra:read".into()],
            input_schema: json!({
                "type": "object",
                "properties": {
                    "domain": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, _ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| "workspace lock poisoned".to_string())?;
        let target = resolve_target_domain(&ws, &params)?;
        let audit = ws
            .audit_managed_domain(&target)
            .map_err(|e| e.to_string())?;
        serde_json::to_value(&audit).map_err(|e| e.to_string())
    }
}

struct InfraMailQueueInspectAction {
    workspace: Arc<RwLock<WorkspaceStore>>,
}

#[async_trait]
impl ActionHandler for InfraMailQueueInspectAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "infra.mail.queue_inspect".into(),
            description:
                "Inspect enterprise mail server configuration, sent/failed counters, and recent delivery errors"
                    .into(),
            risk_tier: RiskTier::L0ReadOnly,
            required_scopes: vec!["infra:read".into()],
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
        }
    }

    async fn execute(&self, _ctx: &ExecutionContext, _params: Value) -> Result<Value, String> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| "workspace lock poisoned".to_string())?;
        let mail_config = ws.public_mail_server_config();
        let (total_messages, queued_external, system_outbox) = ws.mail_queue_stats();

        Ok(json!({
            "mail_server": mail_config,
            "mailbox_total_messages": total_messages,
            "queued_external_count": queued_external,
            "system_outbox_count": system_outbox,
        }))
    }
}

struct InfraDomainApplyDnsAction {
    workspace: Arc<RwLock<WorkspaceStore>>,
}

#[async_trait]
impl ActionHandler for InfraDomainApplyDnsAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "infra.domain.apply_dns".into(),
            description:
                "Reconcile missing Web, MX, SPF, DKIM, and DMARC DNS records on a managed domain (L2 human consent)"
                    .into(),
            risk_tier: RiskTier::L2HumanConsent,
            required_scopes: vec!["infra:write".into()],
            input_schema: json!({
                "type": "object",
                "properties": {
                    "domain": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| "workspace lock poisoned".to_string())?;
        let target = resolve_target_domain(&ws, &params)?;
        let (audit, applied) = ws
            .apply_managed_domain_dns(&target)
            .map_err(|e| e.to_string())?;
        Ok(json!({
            "domain": audit.domain,
            "applied_count": applied.len(),
            "applied_records": applied,
            "audit": audit,
            "authorized_by": ctx.actor_label(),
        }))
    }
}

struct InfraMailRotateDkimAction {
    workspace: Arc<RwLock<WorkspaceStore>>,
}

#[async_trait]
impl ActionHandler for InfraMailRotateDkimAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "infra.mail.rotate_dkim".into(),
            description:
                "Rotate DKIM selector and keypair and stage the updated DKIM TXT DNS record (L2 human consent)"
                    .into(),
            risk_tier: RiskTier::L2HumanConsent,
            required_scopes: vec!["infra:write".into()],
            input_schema: json!({
                "type": "object",
                "properties": {
                    "domain": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| "workspace lock poisoned".to_string())?;
        let target = resolve_target_domain(&ws, &params)?;
        let (new_selector, dkim_record, audit) = ws
            .rotate_managed_domain_dkim(&target)
            .map_err(|e| e.to_string())?;
        Ok(json!({
            "domain": audit.domain,
            "new_selector": new_selector,
            "dkim_record": dkim_record,
            "audit": audit,
            "authorized_by": ctx.actor_label(),
        }))
    }
}

struct InfraServerRestartServiceAction {
    workspace: Arc<RwLock<WorkspaceStore>>,
}

#[async_trait]
impl ActionHandler for InfraServerRestartServiceAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "infra.server.restart_service".into(),
            description:
                "Record a controlled restart for an allowlisted infrastructure service (caddy, mox, coturn, workdeck)"
                    .into(),
            risk_tier: RiskTier::L2HumanConsent,
            required_scopes: vec!["infra:write".into()],
            input_schema: json!({
                "type": "object",
                "required": ["service"],
                "properties": {
                    "server_id": { "type": "string" },
                    "service": { "type": "string", "enum": ALLOWED_MANAGED_SERVICES },
                    "reason": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let service = required_non_empty_string(&params, "service")?;
        let server_id = params
            .get("server_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let reason = params
            .get("reason")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("operator_requested_restart");

        let server = {
            let mut ws = self
                .workspace
                .write()
                .map_err(|_| "workspace lock poisoned".to_string())?;
            ws.record_service_restart(server_id, &service, &ctx.actor_label(), reason)
                .map_err(|e| e.to_string())?
        };
        Ok(json!({
            "status": "restart_recorded",
            "service": service.to_ascii_lowercase(),
            "reason": reason,
            "actor": ctx.actor_label(),
            "recorded_at": Utc::now(),
            "server": server,
        }))
    }
}

struct InfraDomainDeleteZoneAction;

#[async_trait]
impl ActionHandler for InfraDomainDeleteZoneAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "infra.domain.delete_zone".into(),
            description: "Permanently forbidden destructive DNS zone deletion (L3 hard-denied)"
                .into(),
            risk_tier: RiskTier::L3Forbidden,
            required_scopes: vec!["infra:admin".into()],
            input_schema: json!({
                "type": "object",
                "required": ["domain"],
                "properties": {
                    "domain": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, _ctx: &ExecutionContext, _params: Value) -> Result<Value, String> {
        Err("infra.domain.delete_zone is permanently forbidden at L3".into())
    }
}
