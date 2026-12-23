//! Hardware + Algorithm OPC All-in-One Operations engine powered by `tallier-core`
//! and `tallier-bom`, gated through `cordon-core` `L0–L2` actions.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use chrono::Utc;
use cordon_core::{ActionDescriptor, ActionHandler, ActionRegistry, ExecutionContext, RiskTier};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tallier_bom::{
    parse_bom_csv, plan_material_shortages, BomLine, BomSpec, ShortageReport, Sku, SkuCatalog,
    WorkOrder,
};
use tallier_core::{
    Account, AccountKind, DeviceSerialRecord, JournalDraft, JournalEntry, Ledger, Posting,
    ProjectPnl, SerialRegistry, SerialStatus, UnitCode,
};

use crate::error::WorkdeckError;

/// Default demo hardware + algorithm project identifier.
pub const DEMO_OPC_PROJECT_ID: &str = "proj-vision-opc";

/// Default demo finished hardware product SKU.
pub const DEMO_OPC_PRODUCT_SKU: &str = "VISION-BOX-V1";

/// Overview snapshot returned by `GET /api/ops/overview`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpsOverview {
    /// Whether the immutable SHA-256 ledger hash chain verifies intact.
    pub ledger_chain_valid: bool,
    /// Total committed double-entry journal entries.
    pub ledger_entry_count: usize,
    /// Live raw warehouse bin quantities keyed by SKU code.
    pub stock_on_hand: BTreeMap<String, i64>,
    /// Active lightweight manufacturing work orders.
    pub work_orders: Vec<WorkOrder>,
    /// Registered serialized hardware devices with firmware/model lineage.
    pub serials: Vec<DeviceSerialRecord>,
    /// Real-time P&L for the default demo project when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_project_pnl: Option<ProjectPnl>,
}

/// Request payload for receiving component inventory into the double-entry ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiveStockInput {
    /// Component SKU code (e.g., `"MCU-F405"`).
    pub sku: String,
    /// Positive integer quantity received into `bin:raw:<sku>`.
    pub qty: i64,
    /// Optional total purchase cost in `currency` minor units to book against `expense:bom`.
    #[serde(default)]
    pub total_cost_minor: i64,
    /// Currency code (`"USD"` / `"CNY"`).
    #[serde(default = "default_currency")]
    pub currency: String,
    /// Optional project identifier for P&L attribution.
    #[serde(default)]
    pub project_id: Option<String>,
    /// Human-readable memo recorded in the hash-chained journal.
    pub memo: String,
}

fn default_currency() -> String {
    "USD".to_string()
}

/// Pure-Rust OPC operations engine managing fixed-point accounting, stock bins,
/// multi-level hardware BOMs, light work orders, and device serial lineage.
#[derive(Debug, Default)]
pub struct OpcOpsEngine {
    ledger: Ledger,
    catalog: SkuCatalog,
    serials: SerialRegistry,
    work_orders: BTreeMap<String, WorkOrder>,
    tracked_skus: Vec<String>,
}

impl OpcOpsEngine {
    /// Creates an empty [`OpcOpsEngine`] with standard financial chart accounts registered.
    pub fn new(demo_mode: bool) -> Result<Self, WorkdeckError> {
        let mut engine = Self::default();
        engine.ensure_currency_accounts("USD")?;
        if demo_mode {
            engine.seed_demo()?;
        }
        Ok(engine)
    }

    fn ensure_currency_accounts(&mut self, currency: &str) -> Result<UnitCode, WorkdeckError> {
        let unit = UnitCode::new(currency)?;
        let suffix = if currency == "USD" {
            String::new()
        } else {
            format!(":{}", currency.to_ascii_lowercase())
        };
        for (base_id, name, kind) in [
            ("asset:bank", "Operating Bank", AccountKind::Asset),
            (
                "revenue:hw",
                "Hardware & License Revenue",
                AccountKind::Revenue,
            ),
            ("expense:bom", "BOM Materials", AccountKind::Expense),
            (
                "expense:smt",
                "Outsourced SMT & Assembly",
                AccountKind::Expense,
            ),
            ("expense:gpu", "GPU Compute & API", AccountKind::Expense),
        ] {
            let id = format!("{base_id}{suffix}");
            if self.ledger.account(&id).is_none() {
                self.ledger
                    .register_account(Account::new(id, name, kind, unit.clone(), true)?)?;
            }
        }
        Ok(unit)
    }

    fn ensure_sku_bins(&mut self, sku: &str) -> Result<(), WorkdeckError> {
        let unit = UnitCode::for_sku(sku)?;
        for (prefix, allow_neg) in [
            ("bin:supplier", true),
            ("bin:raw", false),
            ("bin:wip", false),
            ("bin:consumed", true),
            ("bin:finished", false),
            ("bin:mfg-out", true),
        ] {
            let id = format!("{prefix}:{sku}");
            if self.ledger.account(&id).is_none() {
                self.ledger.register_account(Account::new(
                    id,
                    format!("{prefix} {sku}"),
                    AccountKind::InventoryBin,
                    unit.clone(),
                    allow_neg,
                )?)?;
            }
        }
        if !self.tracked_skus.iter().any(|s| s == sku) {
            self.tracked_skus.push(sku.to_string());
        }
        Ok(())
    }

    /// Seeds a clean RFC 5737 / RFC 2606 hardware + algorithm OPC starter dataset.
    pub fn seed_demo(&mut self) -> Result<(), WorkdeckError> {
        let usd = self.ensure_currency_accounts("USD")?;
        for (code, name, unit_cost_minor) in [
            ("MCU-F405", "ARM Cortex-M4 MCU", 450),
            ("CAP-100N", "0402 100nF Ceramic Cap", 2),
            ("CAM-IMX", "MIPI Camera Module", 1_800),
            ("CASE-ALU", "CNC Aluminum Enclosure", 1_500),
        ] {
            self.catalog.insert_sku(Sku {
                code: code.into(),
                name: name.into(),
                footprint: None,
                unit_cost_minor,
                currency: usd.clone(),
                safety_stock: 5,
                alternates: Vec::new(),
            })?;
            self.ensure_sku_bins(code)?;
        }
        self.ensure_sku_bins(DEMO_OPC_PRODUCT_SKU)?;

        let pcba_csv = "\
Reference,SKU,Qty,scrap_bps
U1,MCU-F405,1,0
\"C1,C2,C3,C4,C5\",CAP-100N,5,400
";
        let pcba_bom = parse_bom_csv("bom-pcba-1", "PCBA-EDGE", "1.0", pcba_csv)?;
        self.catalog.insert_bom(pcba_bom)?;
        self.catalog.insert_bom(BomSpec {
            bom_id: "bom-vision-box-1".into(),
            product_sku: DEMO_OPC_PRODUCT_SKU.into(),
            revision: "1.0".into(),
            lines: vec![
                BomLine {
                    component_sku: "PCBA-EDGE".into(),
                    qty_per_unit: 1,
                    scrap_bps: 0,
                    designators: vec!["A1".into()],
                },
                BomLine {
                    component_sku: "CAM-IMX".into(),
                    qty_per_unit: 1,
                    scrap_bps: 0,
                    designators: vec!["J1".into()],
                },
                BomLine {
                    component_sku: "CASE-ALU".into(),
                    qty_per_unit: 1,
                    scrap_bps: 0,
                    designators: vec!["M1".into()],
                },
            ],
        })?;

        let now = Utc::now();
        for (sku, qty) in [
            ("MCU-F405", 8),
            ("CAP-100N", 100),
            ("CAM-IMX", 4),
            ("CASE-ALU", 4),
        ] {
            self.ledger.post_entry(
                JournalDraft {
                    reference_uri: Some("workgraph://task/po-seed-01".into()),
                    memo: format!("Seed initial demo stock for {sku}"),
                    project_id: Some(DEMO_OPC_PROJECT_ID.into()),
                    postings: vec![
                        Posting {
                            account_id: format!("bin:raw:{sku}"),
                            delta: qty,
                        },
                        Posting {
                            account_id: format!("bin:supplier:{sku}"),
                            delta: -qty,
                        },
                    ],
                },
                now,
            )?;
        }

        self.ledger.post_entry(
            JournalDraft {
                reference_uri: Some("workgraph://task/inv-demo-01".into()),
                memo: "Pilot batch hardware + algorithm license invoice paid".into(),
                project_id: Some(DEMO_OPC_PROJECT_ID.into()),
                postings: vec![
                    Posting {
                        account_id: "asset:bank".into(),
                        delta: 95_000,
                    },
                    Posting {
                        account_id: "revenue:hw".into(),
                        delta: -95_000,
                    },
                ],
            },
            now,
        )?;
        self.ledger.post_entry(
            JournalDraft {
                reference_uri: Some("workgraph://task/exp-demo-01".into()),
                memo: "Pilot BOM + outsourced SMT + GPU training bill".into(),
                project_id: Some(DEMO_OPC_PROJECT_ID.into()),
                postings: vec![
                    Posting {
                        account_id: "expense:bom".into(),
                        delta: 18_500,
                    },
                    Posting {
                        account_id: "expense:smt".into(),
                        delta: 12_000,
                    },
                    Posting {
                        account_id: "expense:gpu".into(),
                        delta: 14_500,
                    },
                    Posting {
                        account_id: "asset:bank".into(),
                        delta: -45_000,
                    },
                ],
            },
            now,
        )?;

        self.serials
            .register("SN-VB-0001", DEMO_OPC_PRODUCT_SKU, "rev-a", "bom-1.0", now)?;
        self.serials.bind_software_lineage(
            "SN-VB-0001",
            Some("fw-1.0.2".into()),
            Some("edge-det-v2".into()),
            Some("workgraph://endpoint/vision-box-0001".into()),
        )?;
        self.serials.transition(
            "SN-VB-0001",
            SerialStatus::InStock {
                location: "shelf-a1".into(),
            },
            "pilot unit passed burn-in",
            now,
        )?;

        Ok(())
    }

    /// Returns a live [`OpsOverview`] summarizing stock, serials, ledger chain integrity, and demo P&L.
    pub fn overview(&self, currency: &str) -> Result<OpsOverview, WorkdeckError> {
        let mut stock_on_hand = BTreeMap::new();
        for sku in &self.tracked_skus {
            let bal = self
                .ledger
                .balance_of(&format!("bin:raw:{sku}"))
                .unwrap_or(0);
            stock_on_hand.insert(sku.clone(), bal);
        }
        let unit = UnitCode::new(currency)?;
        let default_project_pnl = self.ledger.project_pnl(DEMO_OPC_PROJECT_ID, &unit).ok();
        let serials = self
            .serials
            .list_by_sku(DEMO_OPC_PRODUCT_SKU)
            .into_iter()
            .cloned()
            .collect();
        Ok(OpsOverview {
            ledger_chain_valid: self.ledger.verify_chain(),
            ledger_entry_count: self.ledger.entries().len(),
            stock_on_hand,
            work_orders: self.work_orders.values().cloned().collect(),
            serials,
            default_project_pnl,
        })
    }

    /// Imports a KiCad / EDA CSV BOM into the SKU catalog and ensures bin accounts exist.
    pub fn import_bom_csv(
        &mut self,
        bom_id: &str,
        product_sku: &str,
        revision: &str,
        csv_text: &str,
    ) -> Result<BomSpec, WorkdeckError> {
        let spec = parse_bom_csv(bom_id, product_sku, revision, csv_text)?;
        let usd = self.ensure_currency_accounts("USD")?;
        for line in &spec.lines {
            if self.catalog.sku(&line.component_sku).is_none() {
                self.catalog.insert_sku(Sku {
                    code: line.component_sku.clone(),
                    name: line.component_sku.clone(),
                    footprint: None,
                    unit_cost_minor: 0,
                    currency: usd.clone(),
                    safety_stock: 0,
                    alternates: Vec::new(),
                })?;
            }
            self.ensure_sku_bins(&line.component_sku)?;
        }
        self.ensure_sku_bins(product_sku)?;
        self.catalog.insert_bom(spec.clone())?;
        Ok(spec)
    }

    /// Computes an MRP-lite [`ShortageReport`] against live warehouse stock bins.
    pub fn plan_shortages(
        &self,
        product_sku: &str,
        target_units: i64,
        currency: &str,
    ) -> Result<ShortageReport, WorkdeckError> {
        let unit = UnitCode::new(currency)?;
        Ok(plan_material_shortages(
            &self.catalog,
            &self.ledger,
            product_sku,
            target_units,
            &unit,
            |sku| format!("bin:raw:{sku}"),
        )?)
    }

    /// Receives component inventory via a balanced double-entry stock movement (and optional BOM expense).
    pub fn receive_stock(
        &mut self,
        input: ReceiveStockInput,
    ) -> Result<JournalEntry, WorkdeckError> {
        if input.qty <= 0 {
            return Err(WorkdeckError::InvalidInput(
                "received stock quantity must be positive".into(),
            ));
        }
        if input.total_cost_minor < 0 {
            return Err(WorkdeckError::InvalidInput(
                "total_cost_minor must be non-negative".into(),
            ));
        }
        self.ensure_sku_bins(&input.sku)?;
        let now = Utc::now();
        let mut postings = vec![
            Posting {
                account_id: format!("bin:raw:{}", input.sku),
                delta: input.qty,
            },
            Posting {
                account_id: format!("bin:supplier:{}", input.sku),
                delta: -input.qty,
            },
        ];

        if input.total_cost_minor > 0 {
            self.ensure_currency_accounts(&input.currency)?;
            let suffix = if input.currency == "USD" {
                String::new()
            } else {
                format!(":{}", input.currency.to_ascii_lowercase())
            };
            postings.push(Posting {
                account_id: format!("expense:bom{suffix}"),
                delta: input.total_cost_minor,
            });
            postings.push(Posting {
                account_id: format!("asset:bank{suffix}"),
                delta: -input.total_cost_minor,
            });
        }

        let entry = self.ledger.post_entry(
            JournalDraft {
                reference_uri: None,
                memo: input.memo,
                project_id: input.project_id,
                postings,
            },
            now,
        )?;
        Ok(entry)
    }

    /// Posts an arbitrary balanced double-entry financial or stock [`JournalDraft`].
    pub fn post_journal_entry(
        &mut self,
        draft: JournalDraft,
    ) -> Result<JournalEntry, WorkdeckError> {
        Ok(self.ledger.post_entry(draft, Utc::now())?)
    }

    /// Computes exact fixed-point [`ProjectPnl`] for `project_id` in `currency`.
    pub fn project_pnl(
        &self,
        project_id: &str,
        currency: &str,
    ) -> Result<ProjectPnl, WorkdeckError> {
        let unit = UnitCode::new(currency)?;
        Ok(self.ledger.project_pnl(project_id, &unit)?)
    }
}

/// Registers Cordon `L0–L2` OPC operations actions onto `registry` so both UI users
/// and AI Copilot / MCP clients share identical zero-trust authorization and auditing.
pub fn register_ops_actions(
    registry: &mut ActionRegistry,
    ops: Arc<RwLock<OpcOpsEngine>>,
) -> Result<(), WorkdeckError> {
    let handlers: Vec<Arc<dyn ActionHandler>> = vec![
        Arc::new(OpsPlanShortagesAction {
            ops: Arc::clone(&ops),
        }),
        Arc::new(OpsProjectPnlAction {
            ops: Arc::clone(&ops),
        }),
        Arc::new(OpsImportBomCsvAction {
            ops: Arc::clone(&ops),
        }),
        Arc::new(OpsReceiveStockAction {
            ops: Arc::clone(&ops),
        }),
        Arc::new(OpsLedgerPostAction { ops }),
    ];
    for handler in handlers {
        registry.register(handler)?;
    }
    Ok(())
}

struct OpsPlanShortagesAction {
    ops: Arc<RwLock<OpcOpsEngine>>,
}

#[async_trait]
impl ActionHandler for OpsPlanShortagesAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "ops.bom.plan_shortages".into(),
            description: "Calculate multi-level BOM component shortages against live stock".into(),
            risk_tier: RiskTier::L0ReadOnly,
            required_scopes: vec!["office:read".into()],
            input_schema: json!({
                "type": "object",
                "required": ["product_sku", "target_units"],
                "properties": {
                    "product_sku": { "type": "string" },
                    "target_units": { "type": "integer", "minimum": 1 },
                    "currency": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, _ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let product_sku = params
            .get("product_sku")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing product_sku".to_string())?;
        let target_units = params
            .get("target_units")
            .and_then(Value::as_i64)
            .ok_or_else(|| "missing target_units".to_string())?;
        let currency = params
            .get("currency")
            .and_then(Value::as_str)
            .unwrap_or("USD");
        let guard = self
            .ops
            .read()
            .map_err(|_| "ops lock poisoned".to_string())?;
        let report = guard
            .plan_shortages(product_sku, target_units, currency)
            .map_err(|e| e.to_string())?;
        serde_json::to_value(report).map_err(|e| e.to_string())
    }
}

struct OpsProjectPnlAction {
    ops: Arc<RwLock<OpcOpsEngine>>,
}

#[async_trait]
impl ActionHandler for OpsProjectPnlAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "ops.ledger.project_pnl".into(),
            description: "Compute fixed-point revenue, expenses, and gross profit for a project"
                .into(),
            risk_tier: RiskTier::L0ReadOnly,
            required_scopes: vec!["office:read".into()],
            input_schema: json!({
                "type": "object",
                "required": ["project_id"],
                "properties": {
                    "project_id": { "type": "string" },
                    "currency": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, _ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let project_id = params
            .get("project_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing project_id".to_string())?;
        let currency = params
            .get("currency")
            .and_then(Value::as_str)
            .unwrap_or("USD");
        let guard = self
            .ops
            .read()
            .map_err(|_| "ops lock poisoned".to_string())?;
        let pnl = guard
            .project_pnl(project_id, currency)
            .map_err(|e| e.to_string())?;
        serde_json::to_value(pnl).map_err(|e| e.to_string())
    }
}

struct OpsImportBomCsvAction {
    ops: Arc<RwLock<OpcOpsEngine>>,
}

#[async_trait]
impl ActionHandler for OpsImportBomCsvAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "ops.bom.import_csv".into(),
            description: "Import a KiCad/EDA CSV Bill of Materials into the OPC SKU catalog".into(),
            risk_tier: RiskTier::L1ReversibleDraft,
            required_scopes: vec!["office:write".into()],
            input_schema: json!({
                "type": "object",
                "required": ["bom_id", "product_sku", "revision", "csv_text"],
                "properties": {
                    "bom_id": { "type": "string" },
                    "product_sku": { "type": "string" },
                    "revision": { "type": "string" },
                    "csv_text": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, _ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let bom_id = params
            .get("bom_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing bom_id".to_string())?;
        let product_sku = params
            .get("product_sku")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing product_sku".to_string())?;
        let revision = params
            .get("revision")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing revision".to_string())?;
        let csv_text = params
            .get("csv_text")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing csv_text".to_string())?;
        let mut guard = self
            .ops
            .write()
            .map_err(|_| "ops lock poisoned".to_string())?;
        let spec = guard
            .import_bom_csv(bom_id, product_sku, revision, csv_text)
            .map_err(|e| e.to_string())?;
        serde_json::to_value(spec).map_err(|e| e.to_string())
    }
}

struct OpsReceiveStockAction {
    ops: Arc<RwLock<OpcOpsEngine>>,
}

#[async_trait]
impl ActionHandler for OpsReceiveStockAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "ops.stock.receive".into(),
            description: "Commit a double-entry component stock receipt and optional BOM expense"
                .into(),
            risk_tier: RiskTier::L2HumanConsent,
            required_scopes: vec!["office:write".into()],
            input_schema: json!({
                "type": "object",
                "required": ["sku", "qty", "memo"],
                "properties": {
                    "sku": { "type": "string" },
                    "qty": { "type": "integer", "minimum": 1 },
                    "total_cost_minor": { "type": "integer", "minimum": 0 },
                    "currency": { "type": "string" },
                    "project_id": { "type": "string" },
                    "memo": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, _ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let input: ReceiveStockInput =
            serde_json::from_value(params).map_err(|e| format!("invalid stock receipt: {e}"))?;
        let mut guard = self
            .ops
            .write()
            .map_err(|_| "ops lock poisoned".to_string())?;
        let entry = guard.receive_stock(input).map_err(|e| e.to_string())?;
        serde_json::to_value(entry).map_err(|e| e.to_string())
    }
}

struct OpsLedgerPostAction {
    ops: Arc<RwLock<OpcOpsEngine>>,
}

#[async_trait]
impl ActionHandler for OpsLedgerPostAction {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "ops.ledger.post".into(),
            description: "Post a balanced double-entry journal entry to the immutable ledger"
                .into(),
            risk_tier: RiskTier::L2HumanConsent,
            required_scopes: vec!["office:write".into()],
            input_schema: json!({
                "type": "object",
                "required": ["memo", "postings"],
                "properties": {
                    "reference_uri": { "type": "string" },
                    "memo": { "type": "string" },
                    "project_id": { "type": "string" },
                    "postings": { "type": "array" }
                }
            }),
        }
    }

    async fn execute(&self, _ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let draft: JournalDraft =
            serde_json::from_value(params).map_err(|e| format!("invalid journal draft: {e}"))?;
        let mut guard = self
            .ops
            .write()
            .map_err(|_| "ops lock poisoned".to_string())?;
        let entry = guard.post_journal_entry(draft).map_err(|e| e.to_string())?;
        serde_json::to_value(entry).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn demo_ops_engine_computes_shortages_receives_stock_and_verifies_pnl() {
        let mut engine = OpcOpsEngine::new(true).unwrap();
        let overview = engine.overview("USD").unwrap();
        assert!(overview.ledger_chain_valid);
        let pnl = overview.default_project_pnl.as_ref().unwrap();
        assert_eq!(pnl.gross_profit_minor, 50_000);

        let plan = engine
            .plan_shortages(DEMO_OPC_PRODUCT_SKU, 10, "USD")
            .unwrap();
        assert!(!plan.is_fully_covered());

        engine
            .receive_stock(ReceiveStockInput {
                sku: "MCU-F405".into(),
                qty: 10,
                total_cost_minor: 4_500,
                currency: "USD".into(),
                project_id: Some(DEMO_OPC_PROJECT_ID.into()),
                memo: "Restock 10 MCUs".into(),
            })
            .unwrap();

        let pnl = engine.project_pnl(DEMO_OPC_PROJECT_ID, "USD").unwrap();
        assert_eq!(pnl.gross_profit_minor, 45_500);
        assert!(engine.overview("USD").unwrap().ledger_chain_valid);
    }
}
