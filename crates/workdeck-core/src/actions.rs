//! Unified Cordon `L0–L3` action bus and HITL approval card helpers for Workdeck
//! office and Android conference panel operations.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use cordon_core::{ActionDescriptor, ActionHandler, ActionRegistry, ExecutionContext, RiskTier};
use cordon_tauri_bridge::PendingConsent;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use weir_manifest::SignedReleaseManifest;
use workgraph_schema::{
    ActionStyle, CardAction, CardPayload, EntityKind, EntityRef, InteractiveCard,
};

use crate::agent_wire::{ActionStatus, CastReceiverMode};
use crate::error::WorkdeckError;
use crate::ota::{parse_panel_semver, DemoOtaAuthority, DEMO_ANDROID_CHANNEL};
use crate::panel::{generate_six_digit_cast_code, PanelRecord, SimulatedAndroidPanel};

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
