//! Compatibility fixtures for migrating a workspace and its separate operations engine.
use workdeck_core::{ReceiveStockInput, WorkdeckConfig, WorkdeckState, DEMO_OPC_PRODUCT_SKU};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[test]
fn ten_parts_survive_a_serialized_restore_into_a_fresh_workspace() -> Result<()> {
    let source = WorkdeckState::new(WorkdeckConfig::default())?;
    source.ops_import_bom_csv(
        "fixture-v1",
        "KIT-TEST",
        "1.0",
        "Reference,SKU,Qty,scrap_bps\nU1,MCU-F405,1,0\n",
    )?;
    let receipt = source.ops_receive_stock(ReceiveStockInput {
        sku: "MCU-F405".into(),
        qty: 10,
        total_cost_minor: 4500,
        currency: "USD".into(),
        project_id: Some("fixture".into()),
        memo: "Receive test parts".into(),
    })?;
    let before = source.ops_overview("USD")?;
    assert_eq!(before.stock_on_hand.get("MCU-F405"), Some(&10));
    assert_eq!(before.ledger_entry_count, 1);
    let data = serde_json::to_vec(&source.export_snapshot()?)?;
    let target = WorkdeckState::new(WorkdeckConfig::default())?;
    target.restore_snapshot(serde_json::from_slice(&data)?)?;
    let after = target.ops_overview("USD")?;
    assert_eq!(after.stock_on_hand, before.stock_on_hand);
    assert_eq!(after.ledger_entry_count, before.ledger_entry_count);
    assert!(after.ledger_chain_valid);
    assert_eq!(
        target.ops_project_pnl("fixture", "USD")?.expense_minor,
        4500
    );
    assert_eq!(
        target.ops_plan_shortages("KIT-TEST", 12, "USD")?.lines[0].shortfall_qty,
        2
    );
    assert!(String::from_utf8(data)?.contains(&receipt.id.to_string()));
    assert_eq!(source.export_snapshot()?, target.export_snapshot()?);
    Ok(())
}

#[test]
fn pilot_costs_and_builtin_workflows_are_stable() -> Result<()> {
    let state = WorkdeckState::with_demo_seed()?;
    let costs = [
        0, 0, 0, 0, 3300, 6600, 9900, 13200, 16950, 20700, 24450, 28200, 31950, 35700, 39450,
        43200, 46950, 50700, 54450, 58208,
    ];
    for (units, expected) in (1..=20).zip(costs) {
        let report = state.ops_plan_shortages(DEMO_OPC_PRODUCT_SKU, units, "USD")?;
        assert_eq!(
            report.total_estimated_purchase_minor, expected,
            "batch {units}"
        );
    }
    let mut ids: Vec<_> = state.list_sops().into_iter().map(|s| s.id).collect();
    ids.sort();
    assert_eq!(
        ids,
        [
            "android-panel-ota",
            "android-panel-triage",
            "infra-domain-mail-setup",
            "infra-mail-dkim-rotation"
        ]
    );
    Ok(())
}

#[test]
fn unpriced_import_has_no_budget_verdict_and_failed_import_does_not_damage_backup() -> Result<()> {
    use workdeck_core::ops::BatchInput;
    let state = WorkdeckState::new(WorkdeckConfig::default())?;
    state.ops_import_bom_csv("b", "PRODUCT", "1", "Reference,SKU,Qty\nU1,COMP,2\n")?;
    let input = BatchInput {
        product_sku: "PRODUCT".into(),
        target_units: 5,
        currency: "USD".into(),
        budget_minor: 5000,
    };
    let before = state.export_snapshot()?;
    let quote = state.ops_assess_batch(&input)?;
    assert_eq!(quote.requested.total_minor, None);
    assert_eq!(quote.requested.lines[0].shortfall_qty, 10);
    assert!(quote.needs_review && quote.affordable.is_none());
    assert!(state
        .ops_import_bom_csv("c", "COMP", "1", "Reference,SKU,Qty\nU1,PRODUCT,1\n")
        .is_err());
    assert_eq!(state.export_snapshot()?, before);
    assert!(state
        .ops_assess_batch(&BatchInput {
            target_units: 21,
            ..input
        })
        .is_err());
    Ok(())
}
