mod common;
use common::*;
use handoff_core::{
    assessment::Batch,
    database,
    eval::{EvalRecord, Evaluation, EvaluationStore},
    generation,
    json::Json,
    workflow::Workflow,
    CaseId, Phase, Portal, ReviewKey, Role,
};
use serde_json::json;

fn json_body(v: serde_json::Value) -> Json {
    Json::parse(&serde_json::to_vec(&v).unwrap()).unwrap()
}
fn store(dir: &TempDir) -> EvaluationStore {
    let mut store = EvaluationStore::new(dir.path(), Workflow::fixtures().cases[3..].to_vec());
    store.ensure_loaded().unwrap();
    store
}
#[test]
fn fallback_retains_original_arm_time_and_first_output() {
    let dir = TempDir::new("v4-fallback");
    let eng = handoff_core::engine::ServerEngine::new(
        workspace_dir(),
        dir.path(),
        18764,
        None,
        None,
        None,
    );
    eng.init_store().unwrap();
    let ck = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let id = CaseId::Eval01;
    let act = |name: &str, p: serde_json::Value| {
        assert_eq!(
            post_action(&eng, &ck, id, name, &p.to_string()).status(),
            200,
            "{name}"
        )
    };
    act("timer:start", json!({}));
    act("generate", json!({"confirmed":true}));
    let c = case_snapshot(&eng, id);
    act("manual", json!({}));
    act("edit", json!({"text":c.draft}));
    for k in ReviewKey::ALL {
        act("check", json!({"key":k.as_str(),"checked":true}));
    }
    act("approve", json!({"staffId":Role::Outgoing.staff_id()}));
    let pubs = database::publications(dir.path(), Some(id.as_str())).unwrap();
    let p = &pubs[0];
    assert_eq!(p.run.id, c.details.round.id);
    assert_eq!(p.run.initial, c.draft);
    assert_eq!(p.run.engine, "template");
    assert_eq!(p.run.status, "fallback");
    assert_eq!(p.started_ms, Some(c.handoff_timer.unwrap().started_at));
    eng.stop();
}

#[test]
fn changing_shift_needs_receipt_and_unknown_results_remain_open() {
    let dir = TempDir::new("v4-shift");
    let eng = new_engine(&dir, None, None);
    let o = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let i = login_cookie(&eng, Role::Incoming, Portal::Front);
    let x = login_cookie(&eng, Role::Executor, Portal::Front);
    let id = CaseId::Demo01;
    drive_to_phase(&eng, id, Phase::Tasks, &o, &i, &x);
    assert_eq!(post_action(&eng,&x,id,"track",r#"{"id":"DEMO-01-T1","key":"waiting","result":"等待報告","shift":"大夜班","due":"23:30"}"#).status(),422);
    for status in ["已查詢，報告未出。", "尚待通知", "請繼續追蹤，報告未回"]
    {
        assert_eq!(
            post_action(
                &eng,
                &x,
                id,
                "complete",
                &json!({"id":"DEMO-01-T1","result":status}).to_string()
            )
            .status(),
            422
        );
    }
    assert_eq!(case_snapshot(&eng, id).phase, Phase::Tasks);
    eng.stop();
}

#[test]
fn default_api_does_not_read_or_copy_a_different_batch() {
    let t = TempDir::new("v4-scope");
    let mut records = store(&t);
    let b = Batch::new("正式批", "model", "2").unwrap();
    records
        .write_batch(
            &b,
            "EVAL-01",
            &json_body(json!({"revision":0,"record":{"engine":"model","notes":"獨立第二輪"}})),
        )
        .unwrap();
    assert_eq!(records.entry("EVAL-01").unwrap().1.revision, 0);
    let r = json_body(json!({"revision":0,"record":{"engine":"template","notes":"獨立預設"}}));
    records.write("EVAL-01", &r).unwrap();
    let view = records.batch_view(&b).unwrap();
    assert_eq!(view.cached_records[0].record.notes, "獨立第二輪");
    assert_eq!(records.entry("EVAL-01").unwrap().1.record.notes, "獨立預設");
}

#[test]
fn implausible_or_reversed_time_is_not_a_pair() {
    let f = Workflow::fixtures().fixture(CaseId::Eval01);
    for (order, mins, expected) in [("AB", 500, false), ("BA", 1, false), ("AB", 1, true)] {
        let patch = json_body(json!({
            "order":order,"a":{"status":"complete","humanMinutes":mins,"startedAt":"2026-12-01T13:00","endedAt":"2026-12-01T13:01"},
            "b":{"status":"complete","humanMinutes":1,"startedAt":"2026-12-01T13:02","endedAt":"2026-12-01T13:03"},
            "engine":"model","modelVersion":"A","promptVersion":"1","initial":{"text":"稿件"}
        }));
        let r = Evaluation::apply_record(f, &EvalRecord::blank(f.required_count), &patch).unwrap();
        assert_eq!(r.credible_times(), expected);
        assert_eq!(handoff_core::reports::minutes(&r).is_some(), expected);
    }
}

#[test]
fn stale_prune_preview_does_not_discard_a_later_draft() {
    let dir = TempDir::new("v4-reset");
    let eng = new_engine(&dir, None, None);
    let admin = login_cookie(&eng, Role::Admin, Portal::Back);
    let out = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let id = CaseId::Demo01;
    // 清除搬到「資料與備份」以後，舊書籤仍要帶到同一份預覽。
    let old = "previewScope=DEMO-01&previewMode=handoff-and-timer";
    let moved = eng.handle(&mk_get(&format!("/admin/dashboard?{old}"), &admin, ""));
    assert_eq!(moved.status(), 303);
    assert!(moved.header("Location").unwrap().starts_with(&format!("/admin/data?{old}")));
    let preview = eng.handle(&mk_get(
        "/admin/data?previewScope=DEMO-01&previewMode=handoff-and-timer",
        &admin,
        "",
    ));
    let html = String::from_utf8_lossy(preview.body());
    assert!(html.contains("name=\"rev.DEMO-01\"") && html.contains(&eng.boot_id));
    let rev = eng.get_cases_snapshot().2[0];
    let form = |r: i64| {
        format!(
            "scope=DEMO-01&mode=handoff-and-timer&confirm=DEMO-01&boot={}&rev.DEMO-01={r}",
            eng.boot_id
        )
    };
    assert_eq!(
        post_action(&eng, &out, id, "manual", r#"{"confirmed":true}"#).status(),
        200
    );
    assert_eq!(
        post_action(&eng, &out, id, "edit", r#"{"text":"合成保留稿"}"#).status(),
        200
    );
    let response = eng.handle(&mk_form("/admin/reset", &admin, form(rev).as_bytes()));
    assert!(response.header("Location").unwrap().contains("err="));
    assert_eq!(case_snapshot(&eng, id).draft, "合成保留稿");
    let valid = eng.handle(&mk_form(
        "/admin/reset",
        &admin,
        form(eng.get_cases_snapshot().2[0]).as_bytes(),
    ));
    assert!(valid.header("Location").unwrap().contains("msg="));
    assert_eq!(case_snapshot(&eng, id).phase, Phase::Prepare);
    eng.stop();
}

#[test]
fn changing_first_draft_requires_new_grading() {
    let dir = TempDir::new("v4-grades");
    let mut records = store(&dir);
    let b = Batch::new("核對", "model", "2").unwrap();
    records.write_batch(&b,"EVAL-01",&json_body(json!({"revision":0,"record":{"evaluator":"合成","modelVersion":"M1","promptVersion":"P1",
        "initial":{"text":"第一稿","grade":0,"status":"graded","reason":"測試"},"facts":vec!["present";9]}}))).unwrap();
    records
        .write_batch(
            &b,
            "EVAL-01",
            &json_body(
                json!({"revision":1,"record":{"initial":{"text":"新稿件"},"modelVersion":"M2"}}),
            ),
        )
        .unwrap();
    let result = records.batch_view(&b).unwrap();
    assert_eq!(result.cached_summary.initial.graded, 0);
    assert_eq!(result.cached_summary.general.required, 0);
    assert!(result.cached_records[0].record.initial.grade.is_none());
}
#[test]
fn unrelated_signout_does_not_pause_owner_timer() {
    let dir = TempDir::new("v4-logout");
    let eng = new_engine(&dir, None, None);
    let id = CaseId::Demo01;
    let owner = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let other = login_cookie(&eng, Role::Outgoing, Portal::Front);
    assert_eq!(
        post_action(&eng, &owner, id, "timer:start", "{}").status(),
        200
    );
    eng.handle(&mk_form("/logout", &other, b""));
    assert!(case_snapshot(&eng, id)
        .handoff_timer
        .unwrap()
        .segment_at
        .is_some());
    eng.handle(&mk_form("/logout", &owner, b""));
    assert!(case_snapshot(&eng, id)
        .handoff_timer
        .unwrap()
        .segment_at
        .is_none());
    eng.stop();
}
#[test]
fn unbound_observation_pauses_current_model_until_resolved() {
    let dir = TempDir::new("v4-versions");
    let mut records = store(&dir);
    let batch = Batch::new("一", "model", "1").unwrap();
    records
        .write_batch(
            &batch,
            "EVAL-01",
            &json_body(
                json!({"revision":0,"record":{"engine":"model","stopFlags":["cross-patient"]}}),
            ),
        )
        .unwrap();
    assert!(
        records
            .batch_view(&batch)
            .unwrap()
            .cached_summary
            .stop_required
    );
    assert!(database::allowed(dir.path(), &generation::round("model")).is_err());
    assert!(database::allowed(dir.path(), &generation::round("manual")).is_ok());
}
#[test]
fn completed_trial_can_be_archived_without_loss() {
    let dir = TempDir::new("v4-round");
    let eng = new_engine(&dir, None, None);
    let o = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let i = login_cookie(&eng, Role::Incoming, Portal::Front);
    let x = login_cookie(&eng, Role::Executor, Portal::Front);
    let id = CaseId::Eval01;
    drive_to_phase(&eng, id, Phase::Done, &o, &i, &x);
    assert_eq!(
        post_action(&eng, &o, id, "nextRound", r#"{"confirmed":true}"#).status(),
        200
    );
    assert_eq!(case_snapshot(&eng, id).phase, Phase::Prepare);
    assert_eq!(
        database::publications(dir.path(), Some(id.as_str()))
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        post_action(&eng, &o, id, "nextRound", r#"{"confirmed":true}"#).status(),
        422
    );
    eng.stop();
}

#[test]
fn a_partial_portable_folder_never_opens_another_copy_or_starts_progress() {
    use handoff_core::install;
    let dir = TempDir::new("v4-incomplete");
    let site = workspace_dir();
    install::verify_site(&site).unwrap();
    assert!(install::verify_site(dir.path()).is_err());
    let cases = "GenAI護理交接班系統_十個合成評估案例.json";
    std::fs::copy(site.join(cases), dir.path().join(cases)).unwrap();
    assert!(install::verify_site(dir.path()).is_err());
    for f in [
        "enhance.js",
        "station.css",
        "handoff_web.js",
        "handoff_web_bg.wasm",
    ] {
        std::fs::copy(site.join(f), dir.path().join(f)).unwrap();
    }
    install::verify_site(dir.path()).unwrap();
    std::fs::write(dir.path().join(cases), b"{}").unwrap();
    assert!(install::verify_site(dir.path()).is_err());
    assert!(!dir.path().join("本機資料").exists());
}
