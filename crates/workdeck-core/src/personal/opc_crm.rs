//! One-Person Company (OPC) lightweight client CRM pipeline and tamper-evident
//! SHA-256 hash-chained cashflow ledger stored per owner desk.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{absent, conflict, invalid, Desk, LocalGoalKey, Result};

/// Maximum number of [`OpcDeal`] records stored per owner desk.
pub const MAX_OPC_DEALS: usize = 500;

/// Maximum number of SHA-256 hash-chained [`OpcCashflowEntry`] records per owner desk.
pub const MAX_OPC_CASHFLOW: usize = 5_000;

/// Genesis `prev_hash` for sequence `1` of an owner's OPC cashflow hash chain.
pub const OPC_CASHFLOW_GENESIS_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

fn plain_text(value: &str, max: usize, label: &str) -> Result<()> {
    let trimmed = value.trim();
    if trimmed.is_empty() || value.chars().any(char::is_control) || trimmed.chars().count() > max {
        return Err(invalid(&format!("{label} must be bounded non-empty text")));
    }
    Ok(())
}

fn bounded_multiline(value: &str, max: usize, label: &str) -> Result<()> {
    if value.contains('\0') || value.chars().count() > max {
        return Err(invalid(&format!("{label} exceeds limit or contains NUL")));
    }
    Ok(())
}

/// Validates an ISO-4217-style 3-letter uppercase ASCII currency code (e.g., `"CNY"`, `"USD"`, `"EUR"`).
pub fn validate_currency_code(currency: &str) -> Result<()> {
    if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(invalid(
            "currency must be 3 uppercase ASCII letters (e.g. CNY, USD, EUR)",
        ));
    }
    Ok(())
}

fn deserialize_double_option<'de, T, D>(
    deserializer: D,
) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Pipeline stage of a solo-company client deal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DealStage {
    #[default]
    Lead,
    Proposal,
    Active,
    Delivered,
    Paid,
    Lost,
}

impl DealStage {
    /// Returns `true` for active pipeline stages (`Lead`, `Proposal`, `Active`, `Delivered`).
    pub const fn is_open(self) -> bool {
        matches!(
            self,
            Self::Lead | Self::Proposal | Self::Active | Self::Delivered
        )
    }

    /// Returns `true` for contracted/delivered deals counted toward accounts receivable.
    pub const fn is_receivable(self) -> bool {
        matches!(self, Self::Active | Self::Delivered)
    }
}

/// One-Person Company client deal tracked on an owner's personal desk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpcDeal {
    pub id: Uuid,
    pub client_name: String,
    pub project_title: String,
    pub stage: DealStage,
    pub quoted_minor: i64,
    pub paid_minor: i64,
    pub currency: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_followup_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_goal_key: Option<LocalGoalKey>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl OpcDeal {
    /// Unpaid receivable balance (`max(0, quoted_minor - paid_minor)`) for `Active`/`Delivered` deals.
    pub fn receivable_minor(&self) -> i64 {
        if self.stage.is_receivable() {
            self.quoted_minor.saturating_sub(self.paid_minor).max(0)
        } else {
            0
        }
    }
}

/// Input payload for creating a new [`OpcDeal`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateOpcDealInput {
    pub client_name: String,
    pub project_title: String,
    #[serde(default)]
    pub stage: DealStage,
    pub quoted_minor: i64,
    #[serde(default)]
    pub paid_minor: i64,
    pub currency: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_followup_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_goal_key: Option<LocalGoalKey>,
}

/// Partial update payload for modifying an existing [`OpcDeal`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateOpcDealInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<DealStage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quoted_minor: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paid_minor: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub next_followup_at: Option<Option<DateTime<Utc>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub linked_goal_key: Option<Option<LocalGoalKey>>,
}

/// Cashflow direction for an [`OpcCashflowEntry`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CashflowKind {
    Revenue,
    Expense,
}

/// Accounting classification for an [`OpcCashflowEntry`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CashflowCategory {
    ClientPayment,
    HardwareBom,
    CloudCompute,
    Software,
    Travel,
    Tax,
    Other,
}

/// Input payload for appending a new SHA-256 hash-chained [`OpcCashflowEntry`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordOpcCashflowInput {
    pub kind: CashflowKind,
    pub category: CashflowCategory,
    pub amount_minor: i64,
    pub currency: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deal_id: Option<Uuid>,
    #[serde(default)]
    pub memo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_at: Option<DateTime<Utc>>,
}

/// Immutable, SHA-256 hash-chained OPC cashflow ledger entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpcCashflowEntry {
    pub id: Uuid,
    pub sequence: u64,
    pub kind: CashflowKind,
    pub category: CashflowCategory,
    pub amount_minor: i64,
    pub currency: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deal_id: Option<Uuid>,
    pub memo: String,
    pub recorded_at: DateTime<Utc>,
    pub prev_hash: String,
    pub entry_hash: String,
}

#[derive(Serialize)]
struct CashflowHashPayload<'a> {
    schema: u32,
    id: Uuid,
    sequence: u64,
    kind: CashflowKind,
    category: CashflowCategory,
    amount_minor: i64,
    currency: &'a str,
    deal_id: Option<Uuid>,
    memo: &'a str,
    recorded_at_secs: i64,
    recorded_at_nanos: u32,
    prev_hash: &'a str,
}

impl OpcCashflowEntry {
    /// Deterministically computes the lowercase SHA-256 hex hash over every field of this entry.
    pub fn compute_hash(&self) -> Result<String> {
        let payload = CashflowHashPayload {
            schema: 1,
            id: self.id,
            sequence: self.sequence,
            kind: self.kind,
            category: self.category,
            amount_minor: self.amount_minor,
            currency: &self.currency,
            deal_id: self.deal_id,
            memo: &self.memo,
            recorded_at_secs: self.recorded_at.timestamp(),
            recorded_at_nanos: self.recorded_at.timestamp_subsec_nanos(),
            prev_hash: &self.prev_hash,
        };
        let encoded = serde_json::to_vec(&payload)
            .map_err(|_| invalid("failed to serialize cashflow hash payload"))?;
        Ok(hex::encode(Sha256::digest(&encoded)))
    }
}

/// Verifies that every entry in `entries` forms a contiguous (`1..=N`), untampered
/// SHA-256 hash chain anchored at [`OPC_CASHFLOW_GENESIS_HASH`].
pub fn verify_cashflow_chain(entries: &[OpcCashflowEntry]) -> bool {
    let mut expected_prev = OPC_CASHFLOW_GENESIS_HASH;
    for (idx, entry) in entries.iter().enumerate() {
        let Some(expected_seq) = (idx as u64).checked_add(1) else {
            return false;
        };
        if entry.sequence != expected_seq
            || entry.prev_hash != expected_prev
            || entry.amount_minor <= 0
            || validate_currency_code(&entry.currency).is_err()
        {
            return false;
        }
        match entry.compute_hash() {
            Ok(computed) if computed == entry.entry_hash => {
                expected_prev = entry.entry_hash.as_str();
            }
            _ => return false,
        }
    }
    true
}

/// Per-currency cashflow and accounts-receivable totals for an OPC owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurrencyFinancialTotals {
    pub currency: String,
    pub revenue_minor: i64,
    pub expense_minor: i64,
    pub net_minor: i64,
    pub receivable_minor: i64,
}

/// Aggregated One-Person Company financial, CRM pipeline, and oMLX assistant summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpcFinancialSummary {
    pub totals_by_currency: Vec<CurrencyFinancialTotals>,
    pub open_deals: usize,
    pub overdue_followups: usize,
    pub cashflow_entries: usize,
    pub cashflow_chain_valid: bool,
    pub omlx_runs_total: usize,
    pub omlx_tokens_total: u64,
}

impl Desk {
    /// Creates and stores a new [`OpcDeal`] on this desk (capped at [`MAX_OPC_DEALS`] = 500).
    pub fn add_opc_deal(&mut self, owner: &str, input: CreateOpcDealInput) -> Result<OpcDeal> {
        plain_text(&input.client_name, 160, "client_name")?;
        plain_text(&input.project_title, 200, "project_title")?;
        validate_currency_code(&input.currency)?;
        if input.quoted_minor < 0 {
            return Err(invalid("quoted_minor must be non-negative"));
        }
        if input.paid_minor < 0 {
            return Err(invalid("paid_minor must be non-negative"));
        }
        bounded_multiline(&input.notes, 8_000, "deal notes")?;
        if let Some(goal_key) = input.linked_goal_key {
            let _ = self.verify_optional_goal_binding(owner, Some(goal_key))?;
        }
        if self.deals.len() >= MAX_OPC_DEALS {
            return Err(conflict("OPC deal limit reached"));
        }

        let now = Utc::now();
        let deal = OpcDeal {
            id: Uuid::new_v4(),
            client_name: input.client_name.trim().to_owned(),
            project_title: input.project_title.trim().to_owned(),
            stage: input.stage,
            quoted_minor: input.quoted_minor,
            paid_minor: input.paid_minor,
            currency: input.currency,
            next_followup_at: input.next_followup_at,
            notes: input.notes.trim().to_owned(),
            linked_goal_key: input.linked_goal_key,
            created_at: now,
            updated_at: now,
        };
        self.deals.push(deal.clone());
        Ok(deal)
    }

    /// Updates an existing [`OpcDeal`] in place with full validation.
    pub fn update_opc_deal(
        &mut self,
        owner: &str,
        id: Uuid,
        update: UpdateOpcDealInput,
    ) -> Result<OpcDeal> {
        if let Some(ref client) = update.client_name {
            plain_text(client, 160, "client_name")?;
        }
        if let Some(ref title) = update.project_title {
            plain_text(title, 200, "project_title")?;
        }
        if let Some(ref currency) = update.currency {
            validate_currency_code(currency)?;
        }
        if let Some(quoted) = update.quoted_minor {
            if quoted < 0 {
                return Err(invalid("quoted_minor must be non-negative"));
            }
        }
        if let Some(paid) = update.paid_minor {
            if paid < 0 {
                return Err(invalid("paid_minor must be non-negative"));
            }
        }
        if let Some(ref notes) = update.notes {
            bounded_multiline(notes, 8_000, "deal notes")?;
        }
        if let Some(Some(goal_key)) = update.linked_goal_key {
            let _ = self.verify_optional_goal_binding(owner, Some(goal_key))?;
        }

        let deal = self
            .deals
            .iter_mut()
            .find(|d| d.id == id)
            .ok_or_else(absent)?;

        if let Some(client) = update.client_name {
            deal.client_name = client.trim().to_owned();
        }
        if let Some(title) = update.project_title {
            deal.project_title = title.trim().to_owned();
        }
        if let Some(stage) = update.stage {
            deal.stage = stage;
        }
        if let Some(quoted) = update.quoted_minor {
            deal.quoted_minor = quoted;
        }
        if let Some(paid) = update.paid_minor {
            deal.paid_minor = paid;
        }
        if let Some(currency) = update.currency {
            deal.currency = currency;
        }
        if let Some(next_followup) = update.next_followup_at {
            deal.next_followup_at = next_followup;
        }
        if let Some(notes) = update.notes {
            deal.notes = notes.trim().to_owned();
        }
        if let Some(goal_key) = update.linked_goal_key {
            deal.linked_goal_key = goal_key;
        }
        deal.updated_at = Utc::now();
        Ok(deal.clone())
    }

    /// Appends a SHA-256 hash-chained [`OpcCashflowEntry`] to this desk (capped at
    /// [`MAX_OPC_CASHFLOW`] = 5000).
    ///
    /// When `input.kind == CashflowKind::Revenue` and `input.deal_id` matches an
    /// [`OpcDeal`] denominated in the same currency, automatically increments
    /// `deal.paid_minor` and promotes `deal.stage` to [`DealStage::Paid`] once
    /// `paid_minor >= quoted_minor && quoted_minor > 0`.
    pub fn record_opc_cashflow(
        &mut self,
        input: RecordOpcCashflowInput,
    ) -> Result<OpcCashflowEntry> {
        if input.amount_minor <= 0 {
            return Err(invalid("cashflow amount_minor must be strictly positive"));
        }
        validate_currency_code(&input.currency)?;
        bounded_multiline(&input.memo, 1_000, "cashflow memo")?;

        if self.cashflow.len() >= MAX_OPC_CASHFLOW {
            return Err(conflict("OPC cashflow ledger limit reached"));
        }

        // Validate referenced deal (if any) and pre-check arithmetic overflow before mutating.
        let deal_index = if let Some(did) = input.deal_id {
            let idx = self
                .deals
                .iter()
                .position(|d| d.id == did)
                .ok_or_else(absent)?;
            if input.kind == CashflowKind::Revenue && self.deals[idx].currency == input.currency {
                let _ = self.deals[idx]
                    .paid_minor
                    .checked_add(input.amount_minor)
                    .ok_or_else(|| conflict("deal paid_minor overflow"))?;
            }
            Some(idx)
        } else {
            None
        };

        let sequence = self
            .cashflow
            .last()
            .map_or(Some(1), |last| last.sequence.checked_add(1))
            .ok_or_else(|| conflict("cashflow sequence overflow"))?;
        let prev_hash = self.cashflow.last().map_or_else(
            || OPC_CASHFLOW_GENESIS_HASH.to_owned(),
            |last| last.entry_hash.clone(),
        );

        let recorded_at = input.recorded_at.unwrap_or_else(Utc::now);
        let mut entry = OpcCashflowEntry {
            id: Uuid::new_v4(),
            sequence,
            kind: input.kind,
            category: input.category,
            amount_minor: input.amount_minor,
            currency: input.currency,
            deal_id: input.deal_id,
            memo: input.memo.trim().to_owned(),
            recorded_at,
            prev_hash,
            entry_hash: String::new(),
        };
        entry.entry_hash = entry.compute_hash()?;

        if let Some(idx) = deal_index {
            let deal = &mut self.deals[idx];
            if entry.kind == CashflowKind::Revenue && deal.currency == entry.currency {
                deal.paid_minor = deal
                    .paid_minor
                    .checked_add(entry.amount_minor)
                    .ok_or_else(|| conflict("deal paid_minor overflow"))?;
                if deal.paid_minor >= deal.quoted_minor && deal.quoted_minor > 0 {
                    deal.stage = DealStage::Paid;
                }
                deal.updated_at = recorded_at;
            }
        }

        self.cashflow.push(entry.clone());
        Ok(entry)
    }

    /// Computes a deterministic multi-currency [`OpcFinancialSummary`] at `now`.
    pub fn opc_summary(&self, now: DateTime<Utc>) -> OpcFinancialSummary {
        let mut by_currency: BTreeMap<String, CurrencyFinancialTotals> = BTreeMap::new();

        for entry in &self.cashflow {
            let totals = by_currency
                .entry(entry.currency.clone())
                .or_insert_with(|| CurrencyFinancialTotals {
                    currency: entry.currency.clone(),
                    revenue_minor: 0,
                    expense_minor: 0,
                    net_minor: 0,
                    receivable_minor: 0,
                });
            match entry.kind {
                CashflowKind::Revenue => {
                    totals.revenue_minor = totals.revenue_minor.saturating_add(entry.amount_minor);
                }
                CashflowKind::Expense => {
                    totals.expense_minor = totals.expense_minor.saturating_add(entry.amount_minor);
                }
            }
            totals.net_minor = totals.revenue_minor.saturating_sub(totals.expense_minor);
        }

        let mut open_deals = 0usize;
        let mut overdue_followups = 0usize;
        for deal in &self.deals {
            if deal.stage.is_open() {
                open_deals += 1;
                if deal.next_followup_at.is_some_and(|t| t <= now) {
                    overdue_followups += 1;
                }
            }
            if deal.stage.is_receivable() {
                let receivable = deal.receivable_minor();
                let totals = by_currency.entry(deal.currency.clone()).or_insert_with(|| {
                    CurrencyFinancialTotals {
                        currency: deal.currency.clone(),
                        revenue_minor: 0,
                        expense_minor: 0,
                        net_minor: 0,
                        receivable_minor: 0,
                    }
                });
                totals.receivable_minor = totals.receivable_minor.saturating_add(receivable);
            }
        }

        let omlx_tokens_total = self.assistant_runs.iter().fold(0u64, |acc, run| {
            acc.saturating_add(run.prompt_tokens)
                .saturating_add(run.completion_tokens)
        });

        OpcFinancialSummary {
            totals_by_currency: by_currency.into_values().collect(),
            open_deals,
            overdue_followups,
            cashflow_entries: self.cashflow.len(),
            cashflow_chain_valid: verify_cashflow_chain(&self.cashflow),
            omlx_runs_total: self.assistant_runs.len(),
            omlx_tokens_total,
        }
    }

    pub(super) fn validate_opc_crm(&self) -> Result<()> {
        if self.deals.len() > MAX_OPC_DEALS {
            return Err(invalid("too many stored OPC deals"));
        }
        let mut deal_ids = BTreeSet::new();
        for deal in &self.deals {
            if deal.id.is_nil() || !deal_ids.insert(deal.id) {
                return Err(invalid("invalid or duplicate OPC deal ID"));
            }
            plain_text(&deal.client_name, 160, "client_name")?;
            plain_text(&deal.project_title, 200, "project_title")?;
            validate_currency_code(&deal.currency)?;
            if deal.quoted_minor < 0 || deal.paid_minor < 0 {
                return Err(invalid("OPC deal amounts must be non-negative"));
            }
            bounded_multiline(&deal.notes, 8_000, "deal notes")?;
        }

        if self.cashflow.len() > MAX_OPC_CASHFLOW {
            return Err(invalid("too many stored OPC cashflow entries"));
        }
        let mut cf_ids = BTreeSet::new();
        for entry in &self.cashflow {
            if entry.id.is_nil() || !cf_ids.insert(entry.id) {
                return Err(invalid("invalid or duplicate OPC cashflow entry ID"));
            }
            bounded_multiline(&entry.memo, 1_000, "cashflow memo")?;
        }
        if !verify_cashflow_chain(&self.cashflow) {
            return Err(invalid(
                "OPC cashflow SHA-256 hash chain verification failed",
            ));
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opc_deal_payments_receivables_and_hash_chain_tamper_detection(
    ) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let mut desk = Desk::default();
        let now = DateTime::parse_from_rfc3339("2026-12-25T10:00:00Z")?.with_timezone(&Utc);

        // Validation rejects invalid currency and negative amounts.
        assert!(desk
            .add_opc_deal(
                "user-alice",
                CreateOpcDealInput {
                    client_name: "Acme".into(),
                    project_title: "Bad Currency".into(),
                    stage: DealStage::Lead,
                    quoted_minor: 10_000,
                    paid_minor: 0,
                    currency: "usd".into(),
                    next_followup_at: None,
                    notes: String::new(),
                    linked_goal_key: None,
                },
            )
            .is_err());

        // Create an Active deal with overdue followup.
        let deal = desk.add_opc_deal(
            "user-alice",
            CreateOpcDealInput {
                client_name: "Example Robotics".into(),
                project_title: "Edge Firmware Audit".into(),
                stage: DealStage::Active,
                quoted_minor: 500_000,
                paid_minor: 0,
                currency: "CNY".into(),
                next_followup_at: Some(now - chrono::Duration::hours(2)),
                notes: "Milestone billing 40/60".into(),
                linked_goal_key: None,
            },
        )?;

        // Partial payment updates paid_minor, leaves stage Active, reduces receivable.
        let first_cf = desk.record_opc_cashflow(RecordOpcCashflowInput {
            kind: CashflowKind::Revenue,
            category: CashflowCategory::ClientPayment,
            amount_minor: 200_000,
            currency: "CNY".into(),
            deal_id: Some(deal.id),
            memo: "40% deposit".into(),
            recorded_at: Some(now),
        })?;
        assert_eq!(first_cf.sequence, 1);
        assert_eq!(first_cf.prev_hash, OPC_CASHFLOW_GENESIS_HASH);
        assert_eq!(desk.deals[0].paid_minor, 200_000);
        assert_eq!(desk.deals[0].stage, DealStage::Active);

        let mid_summary = desk.opc_summary(now);
        assert!(mid_summary.cashflow_chain_valid);
        assert_eq!(mid_summary.open_deals, 1);
        assert_eq!(mid_summary.overdue_followups, 1);
        assert_eq!(mid_summary.totals_by_currency.len(), 1);
        assert_eq!(mid_summary.totals_by_currency[0].revenue_minor, 200_000);
        assert_eq!(mid_summary.totals_by_currency[0].receivable_minor, 300_000);

        // Record an expense in the same currency.
        let exp_cf = desk.record_opc_cashflow(RecordOpcCashflowInput {
            kind: CashflowKind::Expense,
            category: CashflowCategory::HardwareBom,
            amount_minor: 50_000,
            currency: "CNY".into(),
            deal_id: Some(deal.id),
            memo: "Test fixture BOM".into(),
            recorded_at: Some(now + chrono::Duration::minutes(5)),
        })?;
        assert_eq!(exp_cf.sequence, 2);
        assert_eq!(exp_cf.prev_hash, first_cf.entry_hash);

        // Final payment auto-promotes deal to Paid and zeros receivable.
        let final_cf = desk.record_opc_cashflow(RecordOpcCashflowInput {
            kind: CashflowKind::Revenue,
            category: CashflowCategory::ClientPayment,
            amount_minor: 300_000,
            currency: "CNY".into(),
            deal_id: Some(deal.id),
            memo: "60% final payment".into(),
            recorded_at: Some(now + chrono::Duration::minutes(10)),
        })?;
        assert_eq!(final_cf.sequence, 3);
        assert_eq!(final_cf.prev_hash, exp_cf.entry_hash);
        assert_eq!(desk.deals[0].paid_minor, 500_000);
        assert_eq!(desk.deals[0].stage, DealStage::Paid);

        let summary = desk.opc_summary(now);
        assert!(summary.cashflow_chain_valid);
        assert_eq!(summary.open_deals, 0);
        assert_eq!(summary.overdue_followups, 0);
        assert_eq!(summary.cashflow_entries, 3);
        assert_eq!(summary.totals_by_currency[0].revenue_minor, 500_000);
        assert_eq!(summary.totals_by_currency[0].expense_minor, 50_000);
        assert_eq!(summary.totals_by_currency[0].net_minor, 450_000);
        assert_eq!(summary.totals_by_currency[0].receivable_minor, 0);

        // Tampering with any field breaks verify_cashflow_chain.
        let mut tampered = desk.cashflow.clone();
        tampered[1].amount_minor = 49_999;
        assert!(!verify_cashflow_chain(&tampered));

        let mut tampered_prev = desk.cashflow.clone();
        tampered_prev[2].prev_hash = OPC_CASHFLOW_GENESIS_HASH.to_owned();
        assert!(!verify_cashflow_chain(&tampered_prev));

        Ok(())
    }
}
