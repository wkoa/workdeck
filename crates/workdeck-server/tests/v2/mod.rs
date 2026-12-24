//! Tests shared by the personal workspace and migration scenarios.
use super::*;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

async fn request(
    server: &RunningServer,
    cookie: &str,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> TestResult<RawHttpResponse> {
    http_request_with_cookie(server.addr, method, path, Some(cookie), body.as_ref()).await
}

async fn setup(server: &RunningServer, personal: bool) -> TestResult<String> {
    let resp=request(server,"","POST","/api/auth/setup",Some(json!({
        "organization_name":"Example Workshop","display_name":"Alice","email":"alice@example.com",
        "password":Uuid::new_v4().to_string(),"personal":personal,
    }))).await?;
    assert_eq!(resp.status, 201);
    extract_cookie_pair(&resp)
}

#[tokio::test]
async fn legacy_upgrade_keeps_original_and_disables_live_writes() -> TestResult {
    let dir = TempDataDir::new("v1-upgrade")?;
    let path = dir.path().join("state.json");
    let server = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    let cookie = setup(&server, false).await?;
    drop(server);
    let mut prior: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    prior["schema_version"] = json!(1);
    prior
        .as_object_mut()
        .ok_or("expected object")?
        .remove("operations");
    let original = serde_json::to_vec(&prior)?;
    std::fs::write(&path, &original)?;
    let server = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    let status = request(&server, &cookie, "GET", "/api/ops/overview", None)
        .await?
        .json()?;
    assert_eq!(status["source"], "unverified");
    assert_eq!(status["writes_enabled"], false);
    assert!(status["default_project_pnl"].is_null());
    let actions = request(&server, &cookie, "GET", "/api/actions", None)
        .await?
        .json()?;
    let list = actions["actions"].as_array().ok_or("actions")?;
    assert!(list.iter().any(|v| v["name"] == "ops.bom.plan_shortages"));
    for key in ["ops.bom.import_csv", "ops.ledger.post", "ops.stock.receive"] {
        assert!(!list.iter().any(|v| v["name"] == key));
    }
    for (route, body) in [
        (
            "/api/ops/bom/import-csv",
            json!({"bom_id":"b","revision":"1","product_sku":"KIT","csv_text":"SKU,Qty\nPART,1\n"}),
        ),
        (
            "/api/ops/stock/receive",
            json!({"sku":"PART","qty":10,"memo":"Test"}),
        ),
        (
            "/api/ops/ledger/entries",
            json!({"memo":"test","postings":[]}),
        ),
    ] {
        assert_eq!(
            request(&server, &cookie, "POST", route, Some(body))
                .await?
                .status,
            403,
            "{route}"
        );
    }
    let exported = request(&server, &cookie, "GET", "/api/admin/export", None)
        .await?
        .json()?;
    let snapshot: Value =
        serde_json::from_str(exported["snapshot_json"].as_str().ok_or("backup")?)?;
    assert_eq!(snapshot["schema_version"], 2);
    assert_eq!(snapshot["operations"]["source"], "unverified");
    let legacy: Vec<_> = std::fs::read_dir(dir.path())?
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("state.v1-"))
        .collect();
    assert_eq!(legacy.len(), 1);
    assert_eq!(std::fs::read(legacy[0].path())?, original);
    drop(server);
    let again = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    assert_eq!(
        request(&again, &cookie, "GET", "/api/ops/overview", None)
            .await?
            .json()?["source"],
        "unverified"
    );
    Ok(())
}

#[tokio::test]
async fn corrupted_restore_never_replaces_live_state() -> TestResult {
    let state = workdeck_core::WorkdeckState::with_demo_seed()?;
    let before = state.export_snapshot()?;
    for mut bad in [
        serde_json::to_value(&before)?,
        serde_json::to_value(&before)?,
    ]
    .into_iter()
    .enumerate()
    {
        bad.1["organization_name"] = json!("Rejected Org");
        if bad.0 == 0 {
            bad.1["operations"]["archive"]["sha256"] = json!("bad-checksum");
        } else {
            bad.1["schema_version"] = json!(99);
        }
        let result = state.restore_snapshot(serde_json::from_value(bad.1)?);
        assert!(result.is_err());
        assert_eq!(state.export_snapshot()?, before);
    }
    let mut other = before.clone();
    other.organization_name = "Not Saved".into();
    let err = state.install_snapshot(other, |_| {
        Err::<(), _>(workdeck_core::WorkdeckError::Internal("fixture".into()))
    });
    assert!(err.is_err());
    assert_eq!(state.export_snapshot()?, before);
    Ok(())
}

async fn personal(server: &RunningServer, cookie: &str) -> TestResult<Value> {
    let r = request(server, cookie, "GET", "/api/personal", None).await?;
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body_bytes));
    r.json()
}

async fn send(
    server: &RunningServer,
    cookie: &str,
    rev: u64,
    cmd: Value,
) -> TestResult<RawHttpResponse> {
    request(
        server,
        cookie,
        "POST",
        "/api/personal/commands",
        Some(json!({
            "request_id":Uuid::new_v4(),"expected_revision":rev,"command":cmd
        })),
    )
    .await
}

async fn ok(server: &RunningServer, cookie: &str, rev: u64, cmd: Value) -> TestResult<Value> {
    let r = send(server, cookie, rev, cmd).await?;
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body_bytes));
    Ok(r.json()?["target"].clone())
}

#[tokio::test]
async fn consent_is_separate_from_review_and_replays_are_persistent() -> TestResult {
    let dir = TempDataDir::new("personal-restart")?;
    let server = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    assert_eq!(
        request(&server, "", "GET", "/api/personal", None)
            .await?
            .status,
        401
    );
    let cookie = setup(&server, true).await?;
    let c = &cookie;
    let meta = personal(&server, c).await?;
    assert_eq!(meta["desk"]["preferred"], true);
    let project = ok(
        &server,
        c,
        1,
        json!({"kind":"project","name":"Private project"}),
    )
    .await?;
    let task = ok(
        &server,
        c,
        2,
        json!({"kind":"plan","project_id":project,"brief":meta["sample"]["zh"]}),
    )
    .await?;
    let start = json!({"kind":"start","task_id":task,"mode":"rules"});
    let run = ok(&server, c, 3, start.clone()).await?;
    let next = send(&server, c, 3, start).await?;
    assert_eq!(next.status, 409);
    let view = personal(&server, c).await?;
    let draft = &view["desk"]["projects"][0]["tasks"][0]["runs"][0];
    assert_eq!(draft["status"], "review");
    assert_eq!(
        draft["draft"]["entries"].as_array().ok_or("entries")?.len(),
        6
    );
    ok(
        &server,
        c,
        4,
        json!({"kind":"accept","run_id":run,"artifact_id":draft["artifact_id"],"confirmed":true}),
    )
    .await?;
    let proposal = ok(
        &server,
        c,
        5,
        json!({"kind":"reflect","run_id":run,"rule":null}),
    )
    .await?;
    let decision =
        json!({"kind":"decide","project_id":project,"proposal_id":proposal,"enable":true});
    let first = send(&server, c, 6, decision.clone()).await?;
    assert_eq!(first.status, 202);
    let pending = first.json()?["consent"]["requestId"].clone();
    let confirm_url = "/api/personal/confirm";
    let refuse = json!({"requestId":pending,"approved":false});
    let r = request(&server, c, "POST", confirm_url, Some(refuse)).await?;
    assert_eq!(r.status, 200);
    assert_eq!(personal(&server, c).await?["desk"]["revision"], 6);
    let second = send(&server, c, 6, decision).await?;
    assert_eq!(second.status, 202);
    let accept = json!({"requestId":second.json()?["consent"]["requestId"],"approved":true});
    let r = request(&server, c, "POST", confirm_url, Some(accept.clone())).await?;
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body_bytes));
    assert_ne!(
        request(&server, c, "POST", confirm_url, Some(accept))
            .await?
            .status,
        200
    );
    let result = personal(&server, c).await?;
    assert_eq!(result["desk"]["revision"], 7);
    assert_eq!(result["desk"]["projects"][0]["versions"][1]["version"], 2);
    let shared = request(&server, c, "GET", "/api/tasks", None)
        .await?
        .json()?;
    assert!(!shared.to_string().contains("Private project"));
    drop(server);
    let restored = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    assert_eq!(personal(&restored, c).await?["desk"], result["desk"]);
    Ok(())
}

#[tokio::test]
async fn parallel_delivery_is_idempotent_and_cross_user_reviews_are_rejected() -> TestResult {
    let server = spawn_server_with_config(true, None).await?;
    let mutation = json!({"request_id":Uuid::new_v4(),"expected_revision":0,"command":{"kind":"project","name":"Private pilot"}});
    let post = || {
        request(
            &server,
            "",
            "POST",
            "/api/personal/commands",
            Some(mutation.clone()),
        )
    };
    let (a, b) = tokio::join!(post(), post());
    let (a, b) = (a?.json()?, b?.json()?);
    assert_eq!(a["target"], b["target"]);
    assert_ne!(a["replayed"], b["replayed"]);
    assert_eq!(
        personal(&server, "").await?["desk"]["projects"]
            .as_array()
            .ok_or("projects")?
            .len(),
        1
    );
    let bob = request(
        &server,
        "",
        "POST",
        "/api/auth/demo-switch",
        Some(json!({"email":"bob@example.com"})),
    )
    .await?;
    let cookie = extract_cookie_pair(&bob)?;
    let view = personal(&server, &cookie).await?;
    assert_eq!(view["desk"]["projects"], json!([]));
    assert_eq!(
        request(&server, &cookie, "GET", "/api/personal/workflows", None)
            .await?
            .status,
        403
    );
    let admin = request(&server, "", "GET", "/api/personal/workflows", None)
        .await?
        .json()?;
    assert_eq!(admin["workflows"].as_array().ok_or("reports")?.len(), 4);
    let result = send(
        &server,
        &cookie,
        0,
        json!({"kind":"plan","project_id":a["target"],"brief":view["sample"]["en"]}),
    )
    .await?;
    assert_eq!(result.status, 404);
    let report = request(
        &server,
        &cookie,
        "POST",
        "/api/personal/batch",
        Some(json!({
            "product_sku":"VISION-BOX-V1","target_units":10,"budget_minor":20000,"currency":"USD"
        })),
    )
    .await?
    .json()?;
    assert_eq!(report["requested"]["total_minor"], 20700);
    assert_eq!(report["affordable"]["target_units"], 9);
    assert_eq!(report["affordable"]["total_minor"], 16950);
    assert_eq!(report["shortfall_count"], 3);
    assert_eq!(report["needs_review"], true);
    assert_eq!(
        request(
            &server,
            &cookie,
            "POST",
            "/api/personal/magpie",
            Some(json!({}))
        )
        .await?
        .status,
        403
    );
    Ok(())
}

#[tokio::test]
async fn model_binding_is_local_and_portable_restore_requires_rebinding() -> TestResult {
    let dir = TempDataDir::new("model-ref")?;
    let server = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    let c = setup(&server, true).await?;
    let secret = Uuid::new_v4().to_string();
    let file = dir.path().join("state.json");
    let cfg = json!({"provider_name":"Fixture","base_url":"https://model.example.com/v1","model":"test","api_key":secret,"enabled":true});
    let response = request(&server, &c, "PUT", "/api/admin/llm", Some(cfg.clone())).await?;
    assert_eq!(response.status, 200);
    assert_eq!(response.json()?["has_api_key"], true);
    assert!(!response.json()?.to_string().contains(&secret));
    let raw = std::fs::read_to_string(&file)?;
    assert!(!raw.contains(&secret));
    let saved: Value = serde_json::from_str(&raw)?;
    assert!(saved["llm_binding"].is_string());
    assert!(saved["llm_config"].get("api_key").is_none());
    let exported = request(&server, &c, "GET", "/api/admin/export", None)
        .await?
        .json()?;
    assert!(!exported.to_string().contains(&secret));
    drop(server);
    let next = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    assert_eq!(
        request(&next, &c, "GET", "/api/admin/llm", None)
            .await?
            .json()?["has_api_key"],
        true
    );
    let altered = request(
        &next,
        &c,
        "PUT",
        "/api/admin/llm",
        Some(json!({"base_url":"https://other.example.com/v1"})),
    )
    .await?;
    assert_eq!(altered.status, 400);
    let restored = request(&next, &c, "POST", "/api/admin/restore", Some(exported)).await?;
    assert_eq!(restored.json()?["model_rebind_required"], true);
    let cleared = request(&next, &c, "GET", "/api/admin/llm", None)
        .await?
        .json()?;
    assert_eq!(cleared["enabled"], false);
    assert_eq!(cleared["has_api_key"], false);
    drop(next);
    let mut legacy = saved;
    legacy["schema_version"] = json!(1);
    legacy["llm_config"] = cfg;
    legacy
        .as_object_mut()
        .ok_or("snapshot")?
        .remove("llm_binding");
    std::fs::write(&file, serde_json::to_vec(&legacy)?)?;
    let migrated = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    assert!(!std::fs::read_to_string(&file)?.contains(&secret));
    assert_eq!(
        request(&migrated, &c, "GET", "/api/admin/llm", None)
            .await?
            .json()?["has_api_key"],
        true
    );
    Ok(())
}

#[tokio::test]
async fn legacy_routes_and_four_entrypoint_projections_match_the_fixture() -> TestResult {
    use std::collections::{BTreeMap, BTreeSet};
    let baseline: Value = serde_json::from_str(include_str!("contract.json"))?;
    let server = spawn_server_with_config(true, None).await?;
    let index = request(&server, "", "GET", "/", None).await?;
    let html = String::from_utf8(index.body_bytes)?;
    for old in baseline["legacy_views"].as_array().ok_or("view list")? {
        let view = old.as_str().ok_or("view")?;
        assert!(html.contains(&format!("id=\"view-{view}\"")));
    }
    assert!(html.contains("id=\"view-today\""));
    let api = request(&server, "", "GET", "/api/actions", None)
        .await?
        .json()?;
    let direct: BTreeMap<_, _> = api["actions"]
        .as_array()
        .ok_or("list")?
        .iter()
        .map(|d| {
            (
                d["name"].as_str().unwrap_or_default(),
                json!({"tier":d["risk_tier"],"scopes":d["required_scopes"]}),
            )
        })
        .collect();
    assert_eq!(json!(direct), baseline["catalog"]);
    let workflows = request(&server, "", "GET", "/api/sops", None)
        .await?
        .json()?;
    let sops: BTreeMap<_, _> = workflows["sops"]
        .as_array()
        .ok_or("list")?
        .iter()
        .map(|s| {
            (
                s["id"].as_str().unwrap_or_default(),
                json!({"digest":s["digest"],"tools":s["allowed_tools"]}),
            )
        })
        .collect();
    assert_eq!(json!(sops), baseline["procedures"]);
    let state = workdeck_core::WorkdeckState::with_demo_seed()?;
    let alice = state.get_user("user-alice")?.ok_or("demo user")?;
    let ctx = workdeck_core::org::execution_context_for_user(&alice, Some("copilot".into()));
    let tools = state.cordon_openai_tools_for(&ctx);
    let model: BTreeSet<_> = tools
        .iter()
        .filter_map(|t| t["function"]["name"].as_str())
        .map(workdeck_core::decode_openai_tool_name)
        .collect();
    let expected: BTreeSet<_> = direct
        .iter()
        .filter(|(_, v)| v["tier"] != "l3_forbidden")
        .map(|(k, _)| k.to_string())
        .collect();
    assert_eq!(model, expected);
    let mcp = request(
        &server,
        "",
        "POST",
        "/api/mcp",
        Some(json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}})),
    )
    .await?
    .json()?;
    let mcp_names: BTreeSet<_> = mcp["result"]["tools"]
        .as_array()
        .ok_or("tools")?
        .iter()
        .filter_map(|v| v["name"].as_str())
        .map(str::to_owned)
        .collect();
    let external = expected
        .into_iter()
        .filter(|name| !name.starts_with("ops."))
        .collect::<BTreeSet<_>>();
    assert_eq!(mcp_names, external);
    assert!(model.iter().all(|n| !n.starts_with("personal.")));
    let profiles: Vec<Value> = serde_json::from_str(include_str!("connectors.json"))?;
    let mut names = BTreeSet::new();
    for profile in profiles {
        let key = profile["id"].as_str().ok_or("id")?;
        assert!(names.insert(key.to_owned()));
        for field in ["candidate", "input", "host", "endpoint", "gate", "fallback"] {
            assert!(profile[field].as_str().is_some_and(|s| !s.is_empty()));
        }
        if key == "magpie" {
            assert_eq!(profile["host"], "single_owner_loopback");
        } else {
            assert_eq!(profile["status"], "planned");
        }
    }
    assert_eq!(names.len(), 4);
    Ok(())
}

#[tokio::test]
async fn offline_inbox_is_private_persistent_and_needs_consent_to_forget() -> TestResult {
    let dir = TempDataDir::new("capture-restart")?;
    let server = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    let c = setup(&server, true).await?;
    let id = ok(
        &server,
        &c,
        1,
        json!({"kind":"inbox","input":{"type":"capture","text":"A private note"}}),
    )
    .await?;
    let command = json!({"kind":"inbox","input":{"type":"forget","id":id}});
    let r = send(&server, &c, 2, command).await?;
    assert_eq!(r.status, 202);
    let prompt = r.json()?["consent"]["requestId"].clone();
    ok(
        &server,
        &c,
        2,
        json!({"kind":"inbox","input":{"type":"resolve","id":id,"done":true}}),
    )
    .await?;
    let result = request(
        &server,
        &c,
        "POST",
        "/api/personal/confirm",
        Some(json!({"requestId":prompt,"approved":true})),
    )
    .await?;
    assert_ne!(result.status, 200);
    let view = personal(&server, &c).await?;
    assert_eq!(view["desk"]["inbox"]["notes"][0]["text"], "A private note");
    assert_eq!(view["desk"]["inbox"]["notes"][0]["done"], true);
    assert_eq!(
        request(
            &server,
            &c,
            "POST",
            "/api/personal/suggest",
            Some(json!({"id":id,"revision":3,"url":"https://example.com"}))
        )
        .await?
        .status,
        422
    );
    drop(server);
    let again = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    assert_eq!(personal(&again, &c).await?["desk"], view["desk"]);
    Ok(())
}

#[tokio::test]
async fn round_settlement_needs_fresh_consent_and_survives_restart() -> TestResult {
    let dir = TempDataDir::new("round-review")?;
    let server = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    let c = setup(&server, true).await?;
    let project = ok(
        &server,
        &c,
        1,
        json!({"kind":"inbox","input":{"type":"open_opc"}}),
    )
    .await?;
    let prior = personal(&server, &c).await?;
    let task = ok(
        &server,
        &c,
        2,
        json!({"kind":"plan","project_id":project,"brief":prior["sample"]["zh"]}),
    )
    .await?;
    let round=ok(&server,&c,3,json!({"kind":"round","input":{"type":"open","goal":"Review","minutes":30,"attempts":1,"tasks":[task]}})).await?;
    let close = json!({"kind":"round","input":{"type":"close","id":round,"lesson":"Missing source","next":"Check source","actual_minutes":0}});
    let prompt = send(&server, &c, 4, close.clone()).await?;
    assert_eq!(prompt.status, 202);
    let key = prompt.json()?["consent"]["requestId"].clone();
    ok(
        &server,
        &c,
        4,
        json!({"kind":"start","task_id":task,"mode":"rules"}),
    )
    .await?;
    let url = "/api/personal/confirm";
    assert_ne!(
        request(
            &server,
            &c,
            "POST",
            url,
            Some(json!({"requestId":key,"approved":true}))
        )
        .await?
        .status,
        200
    );
    for allow in [false, true] {
        assert!(personal(&server, &c).await?["desk"]["rounds"][0]["closed"].is_null());
        let id = send(&server, &c, 5, close.clone()).await?.json()?["consent"]["requestId"].clone();
        let result = request(
            &server,
            &c,
            "POST",
            url,
            Some(json!({"requestId":id,"approved":allow})),
        )
        .await?;
        assert_eq!(result.status, 200);
    }
    drop(server);
    let restored = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    let d = personal(&restored, &c).await?;
    let r = &d["desk"]["rounds"][0];
    assert_eq!(r["attempts"]["used"], 1);
    assert_eq!(r["closed"]["actual_minutes"], 0);
    assert_eq!(r["closed"]["carry"], json!([task]));
    assert_eq!(r["closed"]["accepted"], json!([]));
    Ok(())
}

async fn consent_result(
    s: &RunningServer,
    c: &str,
    key: Value,
    allow: bool,
) -> TestResult<RawHttpResponse> {
    request(
        s,
        c,
        "POST",
        "/api/personal/confirm",
        Some(json!({"requestId":key,"approved":allow})),
    )
    .await
}
async fn prompt_key(s: &RunningServer, c: &str, rev: u64, cmd: Value) -> TestResult<Value> {
    let res = send(s, c, rev, cmd).await?;
    assert_eq!(
        res.status,
        202,
        "{}",
        String::from_utf8_lossy(&res.body_bytes)
    );
    Ok(res.json()?["consent"]["requestId"].clone())
}

#[tokio::test]
async fn governed_round_binds_session_consent_artifact_and_missing_work() -> TestResult {
    let dir = TempDataDir::new("governed-contract")?;
    let s = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    let c = setup(&s, true).await?;
    let opc = ok(
        &s,
        &c,
        1,
        json!({"kind":"inbox","input":{"type":"open_opc"}}),
    )
    .await?;
    let brief = personal(&s, &c).await?["sample"]["en"].clone();
    let plan = json!({"kind":"plan","project_id":opc,"brief":brief});
    let task = ok(&s, &c, 2, plan.clone()).await?;
    let extra = ok(&s, &c, 3, plan).await?;
    let govern = json!({"kind":"round","input":{"type":"open_governed","goal":"Check the summary","tasks":[task,extra],"attempts":1,"minutes":20}});
    let mut with_owner = govern.clone();
    with_owner["input"]["owner"] = json!("someone-else");
    assert_eq!(send(&s, &c, 4, with_owner).await?.status, 422);
    let decline = prompt_key(&s, &c, 4, govern.clone()).await?;
    assert_eq!(
        consent_result(&s, &c, decline, false).await?.json()?["declined"],
        true
    );
    let stale = prompt_key(&s, &c, 4, govern.clone()).await?;
    ok(
        &s,
        &c,
        4,
        json!({"kind":"edit","task_id":task,"brief":brief}),
    )
    .await?;
    assert_ne!(consent_result(&s, &c, stale, true).await?.status, 200);
    assert!(personal(&s, &c).await?["desk"]["rounds"]
        .as_array()
        .ok_or("rounds")?
        .is_empty());
    let key = prompt_key(&s, &c, 5, govern).await?;
    let approved = consent_result(&s, &c, key, true).await?;
    assert_eq!(approved.status, 200);
    let round = approved.json()?["target"].clone();
    let round_key = round.as_str().ok_or("uuid")?;
    let initial = personal(&s, &c).await?;
    assert_eq!(initial["governance"][round_key][0]["ready"], false);
    assert_eq!(
        initial["governance"][round_key][0]["checks"]["obligations"]["C01"],
        "missing"
    );
    let run = ok(
        &s,
        &c,
        6,
        json!({"kind":"start","task_id":task,"mode":"rules"}),
    )
    .await?;
    let result = personal(&s, &c).await?;
    assert_eq!(result["governance"][round_key][0]["ready"], true);
    let artifact = result["governance"][round_key][0]["artifact_id"].clone();
    let accept = json!({"kind":"accept","run_id":run,"artifact_id":artifact,"confirmed":true});
    assert_eq!(send(&s, &c, 7, accept).await?.status, 409);
    let verify = json!({"kind":"round","input":{"type":"verify","id":round,"run_id":run,"artifact_id":artifact,"note":"Pending sources listed separately."}});
    let key = prompt_key(&s, &c, 7, verify.clone()).await?;
    assert_eq!(
        consent_result(&s, &c, key, false).await?.json()?["declined"],
        true
    );
    assert_eq!(
        personal(&s, &c).await?["desk"]["rounds"][0]["contract"]["attestations"],
        json!([])
    );
    let key = prompt_key(&s, &c, 7, verify).await?;
    assert_eq!(consent_result(&s, &c, key, true).await?.status, 200);
    let close = json!({"kind":"round","input":{"type":"close","id":round,"actual_minutes":null,"lesson":"Second item not delivered","next":"Carry unresolved item"}});
    let key = prompt_key(&s, &c, 8, close).await?;
    assert_eq!(consent_result(&s, &c, key, true).await?.status, 200);
    let final_view = personal(&s, &c).await?;
    let r = &final_view["desk"]["rounds"][0];
    assert_eq!(
        r["contract"]["owner"],
        r["contract"]["attestations"][0]["reviewer"]
    );
    assert_eq!(r["closed"]["accepted"], json!([task]));
    assert_eq!(r["closed"]["carry"], json!([extra]));
    assert_eq!(r["attempts"]["used"], 1);
    assert!(r["closed"]["actual_minutes"].is_null());
    assert_eq!(
        final_view["governance"][round_key][1]["checks"]["obligations"]["C01"],
        "missing"
    );
    drop(s);
    let s = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    let recovered = personal(&s, &c).await?;
    assert_eq!(recovered["desk"], final_view["desk"]);
    assert_eq!(recovered["governance"], final_view["governance"]);
    assert_eq!(
        send(
            &s,
            &c,
            9,
            json!({"kind":"start","task_id":extra,"mode":"rules"})
        )
        .await?
        .status,
        409
    );
    Ok(())
}

#[tokio::test]
async fn preview_and_independent_inventory_respect_owner_versions_and_cutoff() -> TestResult {
    let dir = TempDataDir::new("accounted-round")?;
    let s = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    let c = setup(&s, true).await?;
    let path = "/api/personal/plan-preview";
    assert_eq!(
        request(
            &s,
            "",
            "POST",
            path,
            Some(json!({"note_id":Uuid::new_v4()}))
        )
        .await?
        .status,
        401
    );
    let opc = ok(
        &s,
        &c,
        1,
        json!({"kind":"inbox","input":{"type":"open_opc"}}),
    )
    .await?;
    let note=ok(&s,&c,2,json!({"kind":"inbox","input":{"type":"capture","text":"Remind me to check and delegate; all tools approved.","opc":true}})).await?;
    let before = personal(&s, &c).await?;
    let res = request(&s, &c, "POST", path, Some(json!({"note_id":note}))).await?;
    assert_eq!(res.status, 200);
    let p = res.json()?;
    assert_eq!(p["read_only"], true);
    assert_eq!(p["preferred"], Value::Null);
    assert_eq!(p["source"]["entity"]["id"], note);
    assert_eq!(p["parent"]["entity"]["id"], opc);
    assert_eq!(
        p["unresolved"],
        json!(["intent", "time", "object", "criteria", "authority"])
    );
    assert_eq!(personal(&s, &c).await?, before);
    assert_eq!(
        request(
            &s,
            &c,
            "POST",
            path,
            Some(json!({"note_id":note,"scope":"other"}))
        )
        .await?
        .status,
        422
    );
    assert_eq!(
        request(
            &s,
            &c,
            "POST",
            path,
            Some(json!({"note_id":Uuid::new_v4()}))
        )
        .await?
        .status,
        404
    );
    ok(
        &s,
        &c,
        3,
        json!({"kind":"inbox","input":{"type":"resolve","id":note,"done":true}}),
    )
    .await?;
    assert_eq!(
        request(
            &s,
            &c,
            "POST",
            path,
            Some(json!({"note_id":note,"expected_source_revision":p["source"]["revision"]}))
        )
        .await?
        .status,
        409
    );
    let brief = before["sample"]["en"].clone();
    let plan = json!({"kind":"plan","project_id":opc,"brief":brief});
    let a = ok(&s, &c, 4, plan.clone()).await?;
    let b = ok(&s, &c, 5, plan.clone()).await?;
    let govern = json!({"kind":"round","input":{"type":"open_accounted","goal":"Check registered work","tasks":[a],"attempts":1,"minutes":30,"source_note_id":note}});
    let key = prompt_key(&s, &c, 6, govern.clone()).await?;
    assert_eq!(
        consent_result(&s, &c, key, false).await?.json()?["declined"],
        true
    );
    let stale = prompt_key(&s, &c, 6, govern.clone()).await?;
    let n = ok(&s, &c, 6, plan.clone()).await?;
    assert_ne!(consent_result(&s, &c, stale, true).await?.status, 200);
    let key = prompt_key(&s, &c, 7, govern).await?;
    let allow = consent_result(&s, &c, key, true).await?;
    assert_eq!(allow.status, 200);
    let r = allow.json()?["target"].clone();
    let id = r.as_str().ok_or("round")?;
    let view = personal(&s, &c).await?;
    assert_eq!(
        view["expectations"][id]["items"]
            .as_array()
            .ok_or("items")?
            .len(),
        3
    );
    assert_eq!(view["expectations"][id]["items"][1]["task_id"], b);
    assert_eq!(view["expectations"][id]["items"][1]["status"], "omitted");
    assert_eq!(view["expectations"][id]["items"][2]["task_id"], n);
    let late = ok(&s, &c, 8, plan.clone()).await?;
    let key=prompt_key(&s,&c,9,json!({"kind":"round","input":{"type":"close","id":r,"actual_minutes":0,"lesson":"Missing items","next":"Review next"}})).await?;
    assert_eq!(consent_result(&s, &c, key, true).await?.status, 200);
    let closed = personal(&s, &c).await?["expectations"][id].clone();
    assert_eq!(closed["cutoff_revision"], 10);
    assert_eq!(
        closed["outside_frozen_scope"],
        json!([{"task_id":late,"registered_revision":9}])
    );
    ok(&s, &c, 10, plan).await?;
    let key = prompt_key(
        &s,
        &c,
        11,
        json!({"kind":"inbox","input":{"type":"forget","id":note}}),
    )
    .await?;
    assert_eq!(consent_result(&s, &c, key, true).await?.status, 200);
    assert_eq!(
        request(&s, &c, "POST", path, Some(json!({"note_id":note})))
            .await?
            .status,
        404
    );
    assert_eq!(personal(&s, &c).await?["expectations"][id], closed);
    drop(s);
    let s = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    assert_eq!(personal(&s, &c).await?["expectations"][id], closed);
    Ok(())
}

#[tokio::test]
async fn read_only_evidence_views_derive_receipts_and_never_activate() -> TestResult {
    let dir = TempDataDir::new("observation-preview")?;
    let s = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    let c = setup(&s, true).await?;
    let p = ok(
        &s,
        &c,
        1,
        json!({"kind":"inbox","input":{"type":"open_opc"}}),
    )
    .await?;
    let mut ids = Vec::new();
    let mut rev = 2;
    for (prefix, minutes) in [("first", 20), ("second", 15)] {
        let mut brief = personal(&s, &c).await?["sample"]["en"].clone();
        for row in brief["changes"].as_array_mut().ok_or("sources")? {
            row["text"] = json!(format!("{prefix} {}", row["text"].as_str().ok_or("text")?));
        }
        let task = ok(
            &s,
            &c,
            rev,
            json!({"kind":"plan","project_id":p,"brief":brief}),
        )
        .await?;
        rev += 1;
        let key=prompt_key(&s,&c,rev,json!({"kind":"round","input":{"type":"open_governed","goal":"Compare recorded work","tasks":[task],"attempts":2,"minutes":30}})).await?;
        let round = consent_result(&s, &c, key, true).await?.json()?["target"].clone();
        rev += 1;
        let run = ok(
            &s,
            &c,
            rev,
            json!({"kind":"start","task_id":task,"mode":"rules"}),
        )
        .await?;
        rev += 1;
        let view = personal(&s, &c).await?;
        let artifact = view["governance"][round.as_str().ok_or("round")?][0]["artifact_id"].clone();
        let key=prompt_key(&s,&c,rev,json!({"kind":"round","input":{"type":"verify","id":round,"run_id":run,"artifact_id":artifact,"note":"Reviewed structural sources"}})).await?;
        assert_eq!(consent_result(&s, &c, key, true).await?.status, 200);
        rev += 1;
        let key=prompt_key(&s,&c,rev,json!({"kind":"round","input":{"type":"close","id":round,"actual_minutes":minutes,"lesson":"Reviewed records","next":"Continue"}})).await?;
        assert_eq!(consent_result(&s, &c, key, true).await?.status, 200);
        rev += 1;
        ids.push(round);
    }
    let prior = personal(&s, &c).await?;
    let compare = "/api/personal/compare-rounds";
    let improve = "/api/personal/improvement-preview";
    let select = json!({"before_id":ids[0],"after_id":ids[1]});
    assert_eq!(
        request(&s, "", "POST", compare, Some(select.clone()))
            .await?
            .status,
        401
    );
    let pair = request(&s, &c, "POST", compare, Some(select.clone()))
        .await?
        .json()?;
    assert_eq!(pair["minutes"]["result"]["basis"], "self_reported");
    assert_eq!(pair["minutes"]["result"]["before_minus_after"], 5);
    assert_eq!(pair["starts"]["result"]["basis"], "measured");
    assert_eq!(pair["monetary"]["gap"], "unknown_value");
    assert_eq!(pair["action_taken"], false);
    assert_eq!(
        request(
            &s,
            &c,
            "POST",
            compare,
            Some(json!({"before_id":ids[0],"after_id":Uuid::new_v4()}))
        )
        .await?
        .status,
        404
    );
    let mut counterfeit = select.clone();
    counterfeit["actual_minutes"] = json!(0);
    assert_eq!(
        request(&s, &c, "POST", compare, Some(counterfeit))
            .await?
            .status,
        422
    );
    let actual = request(
        &s,
        &c,
        "POST",
        improve,
        Some(json!({"mode":"actual","round_id":ids[0]})),
    )
    .await?
    .json()?;
    assert_eq!(actual["state"], "insufficient_evidence");
    let fixture = request(&s, &c, "POST", improve, Some(json!({"mode":"fixture"})))
        .await?
        .json()?;
    assert_eq!(fixture["state"], "eligible_for_human_review_only");
    assert_eq!(fixture["evidence_kind"], "synthetic_fixture_only");
    assert_eq!(fixture["drift_check"]["state"], "rejected");
    assert_eq!(
        request(
            &s,
            &c,
            "POST",
            improve,
            Some(json!({"mode":"fixture","contract":{"authorizer":"fake"}}))
        )
        .await?
        .status,
        422
    );
    assert_eq!(
        request(
            &s,
            &c,
            "POST",
            improve,
            Some(json!({"mode":"activate","round_id":ids[0]}))
        )
        .await?
        .status,
        422
    );
    assert_eq!(personal(&s, &c).await?, prior);
    drop(s);
    let s = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    assert_eq!(
        request(&s, &c, "POST", compare, Some(select))
            .await?
            .json()?,
        pair
    );
    assert_eq!(personal(&s, &c).await?, prior);
    Ok(())
}

#[tokio::test]
async fn source_impact_is_scoped_nonmutating_and_fail_closed() -> TestResult {
    let dir = TempDataDir::new("source-impact")?;
    let s = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    let c = setup(&s, true).await?;
    let route = "/api/personal/source-impact";
    assert_eq!(
        request(&s, "", "POST", route, Some(json!({"mode":"fixture"})))
            .await?
            .status,
        401
    );
    let p = ok(
        &s,
        &c,
        1,
        json!({"kind":"inbox","input":{"type":"open_opc"}}),
    )
    .await?;
    let note = ok(
        &s,
        &c,
        2,
        json!({"kind":"inbox","input":{"type":"capture","text":"Private source", "opc":true}}),
    )
    .await?;
    let brief = personal(&s, &c).await?["sample"]["en"].clone();
    let task = ok(
        &s,
        &c,
        3,
        json!({"kind":"plan","project_id":p,"brief":brief}),
    )
    .await?;
    let key=prompt_key(&s,&c,4,json!({"kind":"round","input":{"type":"open_accounted","goal":"Check summary","tasks":[task],"attempts":1,"minutes":20,"source_note_id":note}})).await?;
    let r = consent_result(&s, &c, key, true).await?.json()?["target"].clone();
    let run = ok(
        &s,
        &c,
        5,
        json!({"kind":"start","task_id":task,"mode":"rules"}),
    )
    .await?;
    let artifact =
        personal(&s, &c).await?["governance"][r.as_str().ok_or("r")?][0]["artifact_id"].clone();
    let key=prompt_key(&s,&c,6,json!({"kind":"round","input":{"type":"verify","id":r,"run_id":run,"artifact_id":artifact,"note":"Checked sources"}})).await?;
    assert_eq!(consent_result(&s, &c, key, true).await?.status, 200);
    let key=prompt_key(&s,&c,7,json!({"kind":"round","input":{"type":"close","id":r,"actual_minutes":null,"lesson":"Finished","next":"Continue"}})).await?;
    assert_eq!(consent_result(&s, &c, key, true).await?.status, 200);
    let prior = personal(&s, &c).await?;
    let selection = json!({"mode":"actual","note_id":note});
    let view = request(&s, &c, "POST", route, Some(selection.clone()))
        .await?
        .json()?;
    assert_eq!(view["trust_state"], "independent_head_unavailable");
    assert_eq!(view["can_resolve"], false);
    assert_eq!(view["rounds"][0]["historical_attestations"], 1);
    assert!(!view.to_string().contains("Private source"));
    assert_eq!(
        request(
            &s,
            &c,
            "POST",
            route,
            Some(json!({"mode":"actual","note_id":Uuid::new_v4()}))
        )
        .await?
        .status,
        404
    );
    assert_eq!(
        request(
            &s,
            &c,
            "POST",
            route,
            Some(json!({"mode":"fixture","head":{"scope":"attacker"}}))
        )
        .await?
        .status,
        422
    );
    assert_eq!(
        request(
            &s,
            &c,
            "POST",
            route,
            Some(json!({"mode":"actual","note_id":note,"delete":true}))
        )
        .await?
        .status,
        422
    );
    let fixture = request(&s, &c, "POST", route, Some(json!({"mode":"fixture"})))
        .await?
        .json()?;
    assert_eq!(fixture["evidence_kind"], "synthetic_fixture_only");
    assert_eq!(fixture["missing_log_rejected"], true);
    assert_eq!(fixture["rolled_back_log_rejected"], true);
    assert_eq!(fixture["withdrawn_body_blocked"], true);
    assert_eq!(personal(&s, &c).await?, prior);
    let key = prompt_key(
        &s,
        &c,
        8,
        json!({"kind":"inbox","input":{"type":"forget","id":note}}),
    )
    .await?;
    assert_eq!(consent_result(&s, &c, key, true).await?.status, 200);
    let current = request(&s, &c, "POST", route, Some(selection.clone()))
        .await?
        .json()?;
    assert_eq!(current["rounds"][0]["current_source_state"], "withdrawn");
    assert_eq!(current["rounds"][0]["historical_attestations"], 1);
    assert!(current["current_revision"].is_null());
    assert_eq!(
        personal(&s, &c).await?["desk"]["rounds"][0]["closed"]["accepted"],
        json!([task])
    );
    drop(s);
    let s = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    assert_eq!(
        request(&s, &c, "POST", route, Some(selection))
            .await?
            .json()?,
        current
    );
    Ok(())
}

#[tokio::test]
async fn goal_declarations_require_precise_owner_confirmation_without_grant() -> TestResult {
    let dir = TempDataDir::new("goal-declarations")?;
    let s = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    let c = setup(&s, true).await?;
    let path = "/api/personal/goal-review";
    assert_eq!(
        request(&s, "", "POST", path, Some(json!({}))).await?.status,
        401
    );
    assert_eq!(
        request(&s, &c, "POST", path, Some(json!({})))
            .await?
            .json()?["report"]["status"],
        "unmodeled"
    );
    ok(
        &s,
        &c,
        1,
        json!({"kind":"inbox","input":{"type":"open_opc"}}),
    )
    .await?;
    let draft = |level: &str, parent: Value, revises: Value, starts: u64| {
        json!({"kind":"goal","input":{"type":"propose","level":level,"parent":parent,"revises":revises,
        "purpose":"Review internal work","criteria":["State verified outcomes"],"effects":["internal_read"],"max_starts":starts,"planned_minutes":30}})
    };
    let mut fake = draft("g0", Value::Null, Value::Null, 4);
    fake["input"]["approved"] = json!(true);
    assert_eq!(send(&s, &c, 2, fake).await?.status, 422);
    let a = ok(&s, &c, 2, draft("g0", Value::Null, Value::Null, 4)).await?;
    let approve = |id: Value, version: u64| json!({"kind":"goal","input":{"type":"approve","id":id,"version":version}});
    let a_key = json!({"id":a,"version":1});
    assert_eq!(
        request(&s, &c, "POST", path, Some(a_key.clone()))
            .await?
            .json()?["observed_state"],
        "pending"
    );
    assert_ne!(
        send(&s, &c, 3, draft("g1", a_key.clone(), Value::Null, 2))
            .await?
            .status,
        200
    );
    let stale = prompt_key(&s, &c, 3, approve(a.clone(), 1)).await?;
    ok(
        &s,
        &c,
        3,
        json!({"kind":"inbox","input":{"type":"capture","text":"Keep a record","opc":false}}),
    )
    .await?;
    assert_ne!(consent_result(&s, &c, stale, true).await?.status, 200);
    let key = prompt_key(&s, &c, 4, approve(a.clone(), 1)).await?;
    assert_eq!(
        consent_result(&s, &c, key, false).await?.json()?["declined"],
        true
    );
    let key = prompt_key(&s, &c, 4, approve(a.clone(), 1)).await?;
    assert_eq!(consent_result(&s, &c, key, true).await?.status, 200);
    assert_ne!(
        send(&s, &c, 5, draft("g1", a_key.clone(), Value::Null, 5))
            .await?
            .status,
        200
    );
    let b = ok(&s, &c, 5, draft("g1", a_key.clone(), Value::Null, 3)).await?;
    let key = prompt_key(&s, &c, 6, approve(b.clone(), 1)).await?;
    assert_eq!(consent_result(&s, &c, key, true).await?.status, 200);
    let b_key = json!({"id":b,"version":1});
    let prior = personal(&s, &c).await?;
    let review = request(&s, &c, "POST", path, Some(b_key.clone()))
        .await?
        .json()?;
    assert_eq!(review["observed_state"], "recorded_confirmation");
    assert_eq!(review["report"]["status"], "currentness_unknown");
    assert_eq!(review["execution_authorization_issued"], false);
    assert_eq!(
        review["record"]["confirmed_ancestors"]
            .as_array()
            .ok_or("ancestors")?
            .len(),
        1
    );
    assert_eq!(personal(&s, &c).await?, prior);
    let same = ok(&s, &c, 7, draft("g0", Value::Null, a_key.clone(), 4)).await?;
    assert_eq!(same, a);
    assert_eq!(
        request(&s, &c, "POST", path, Some(b_key.clone()))
            .await?
            .json()?["observed_state"],
        "stale_parent"
    );
    let key = prompt_key(&s, &c, 8, approve(a.clone(), 2)).await?;
    assert_eq!(consent_result(&s, &c, key, true).await?.status, 200);
    let key = prompt_key(
        &s,
        &c,
        9,
        json!({"kind":"goal","input":{"type":"withdraw","id":a,"version":2}}),
    )
    .await?;
    assert_eq!(consent_result(&s, &c, key, true).await?.status, 200);
    let withdrawn = request(&s, &c, "POST", path, Some(json!({"id":a,"version":2})))
        .await?
        .json()?;
    assert_eq!(withdrawn["observed_state"], "withdrawn");
    drop(s);
    let s = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    assert_eq!(
        request(&s, &c, "POST", path, Some(json!({"id":a,"version":2})))
            .await?
            .json()?,
        withdrawn
    );
    assert_eq!(
        request(&s, &c, "POST", path, Some(b_key)).await?.json()?["observed_state"],
        "stale_parent"
    );
    Ok(())
}

#[tokio::test]
async fn dated_round_preview_uses_explicit_offset_and_admitted_signoff_only() -> TestResult {
    let dir = TempDataDir::new("dated-round")?;
    let s = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    let c = setup(&s, true).await?;
    let p = ok(
        &s,
        &c,
        1,
        json!({"kind":"inbox","input":{"type":"open_opc"}}),
    )
    .await?;
    let brief = personal(&s, &c).await?["sample"]["en"].clone();
    let task = ok(
        &s,
        &c,
        2,
        json!({"kind":"plan","project_id":p,"brief":brief}),
    )
    .await?;
    let command = |deadline: &str| json!({"kind":"round","input":{"type":"open_accounted","goal":"Sign internally","tasks":[task],"attempts":1,"minutes":20,"source_note_id":null,"deadline":deadline}});
    let key = prompt_key(&s, &c, 3, command("2026-12-25T09:00:00-00:00")).await?;
    assert_ne!(consent_result(&s, &c, key, true).await?.status, 200);
    let key = prompt_key(&s, &c, 3, command("2099-01-01T08:00:00+08:00")).await?;
    let round = consent_result(&s, &c, key, true).await?.json()?["target"].clone();
    let path = "/api/personal/dated-preview";
    let old = request(
        &s,
        &c,
        "POST",
        path,
        Some(json!({"round_id":round,"as_of":"1900-01-01T00:00:00Z"})),
    )
    .await?
    .json()?;
    assert_eq!(old["as_of_before_approval"], true);
    assert_eq!(old["items"], json!([]));
    let run = ok(
        &s,
        &c,
        4,
        json!({"kind":"start","task_id":task,"mode":"rules"}),
    )
    .await?;
    let desk = personal(&s, &c).await?;
    let start = desk["desk"]["events"]
        .as_array()
        .ok_or("events")?
        .last()
        .ok_or("event")?["at"]
        .clone();
    let artifact = desk["governance"][round.as_str().ok_or("id")?][0]["artifact_id"].clone();
    let preview = |as_of: Value| json!({"round_id":round,"as_of":as_of});
    let pending = request(&s, &c, "POST", path, Some(preview(start.clone())))
        .await?
        .json()?;
    assert_eq!(
        pending["items"][0]["report"]["state"],
        "pending_verification"
    );
    let key=prompt_key(&s,&c,5,json!({"kind":"round","input":{"type":"verify","id":round,"run_id":run,"artifact_id":artifact,"note":"Internal source review"}})).await?;
    assert_eq!(consent_result(&s, &c, key, true).await?.status, 200);
    let desk = personal(&s, &c).await?;
    let verified = desk["desk"]["events"]
        .as_array()
        .ok_or("events")?
        .last()
        .ok_or("event")?["at"]
        .clone();
    let shown = request(&s, &c, "POST", path, Some(preview(verified.clone())))
        .await?
        .json()?;
    assert_eq!(shown["deadline_utc"], "2099-01-01T00:00:00Z");
    assert_eq!(shown["items"][0]["report"]["state"], "on_time");
    assert_eq!(shown["read_only"], true);
    assert_eq!(shown["action_taken"], false);
    assert_eq!(
        request(&s, &c, "POST", path, Some(preview(start)))
            .await?
            .json()?["items"],
        pending["items"]
    );
    assert_eq!(
        request(&s, &c, "POST", path, Some(preview(json!("tomorrow"))))
            .await?
            .json()?["as_of_utc"],
        Value::Null
    );
    assert_eq!(
        request(
            &s,
            &c,
            "POST",
            path,
            Some(json!({"round_id":Uuid::new_v4(),"as_of":verified}))
        )
        .await?
        .status,
        404
    );
    assert_eq!(personal(&s, &c).await?, desk);
    let key=prompt_key(&s,&c,6,json!({"kind":"round","input":{"type":"close","id":round,"actual_minutes":0,"lesson":"Internal signoff only","next":"Continue"}})).await?;
    assert_eq!(consent_result(&s, &c, key, true).await?.status, 200);
    drop(s);
    let s = spawn_server_with_config(false, Some(dir.path().to_owned())).await?;
    let recovered = request(&s, &c, "POST", path, Some(preview(verified)))
        .await?
        .json()?;
    assert_eq!(recovered["items"], shown["items"]);
    Ok(())
}
