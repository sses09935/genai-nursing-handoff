//! Exercise only built-in synthetic data in a temporary, private station.
mod common;
use common::*;
use handoff_core::{
    backup, database,
    engine::{url_encode, HttpResponse, ServerEngine},
    eval::EvaluationStore,
    reports,
    workflow::Workflow,
    CaseId, Phase, Portal, Role, TimerLogic, ISO8601,
};
use serde_json::{json, Value};

const FULL: &str = "handoff-and-timer";
const TIMER: &str = "timer-only";
const MARKER: &str = "清除前獨立合成稿件，不得出現在統計資料";

fn admin(e: &ServerEngine) -> String {
    login_cookie(e, Role::Admin, Portal::Back)
}
fn outgoing(e: &ServerEngine) -> String {
    login_cookie(e, Role::Outgoing, Portal::Front)
}
fn mark(e: &ServerEngine, ck: &str, id: CaseId) {
    assert_eq!(
        post_action(e, ck, id, "manual", r#"{"confirmed":true}"#).status(),
        200
    );
    assert_eq!(
        post_action(e, ck, id, "edit", &json!({"text":MARKER}).to_string()).status(),
        200
    );
}
fn redirect(resp: &HttpResponse, valid: bool) {
    assert_eq!(
        resp.status(),
        303,
        "{:?}",
        String::from_utf8_lossy(resp.body())
    );
    let loc = resp.header("Location").unwrap();
    assert!(loc.starts_with("/admin/data?"));
    assert!(loc.contains(if valid { "msg=" } else { "err=" }), "{loc}");
}
fn ids(scope: &str) -> Vec<CaseId> {
    if scope == "all" {
        CaseId::ALL.to_vec()
    } else {
        vec![CaseId::parse(scope).unwrap()]
    }
}
fn reset_form(e: &ServerEngine, scope: &str, mode: &str) -> String {
    let confirm = if scope == "all" {
        "清除全部13床"
    } else {
        scope
    };
    let mut f = format!(
        "scope={scope}&mode={mode}&boot={}&confirm={}",
        e.boot_id,
        url_encode(confirm)
    );
    for id in ids(scope) {
        f.push_str(&format!(
            "&rev.{}={}",
            id.as_str(),
            e.get_cases_snapshot().2[id.idx()]
        ));
    }
    f
}
fn reset(e: &ServerEngine, ck: &str, scope: &str, mode: &str) {
    redirect(
        &e.handle(&mk_form(
            "/admin/reset",
            ck,
            reset_form(e, scope, mode).as_bytes(),
        )),
        true,
    )
}
fn page(e: &ServerEngine, ck: &str, url: &str) -> String {
    let r = e.handle(&mk_get(url, ck, ""));
    assert_eq!(r.status(), 200);
    String::from_utf8(r.body().to_vec()).unwrap()
}
fn token(html: &str, scope: &str) -> String {
    let line = html
        .split("<li>")
        .find(|s| {
            s.contains("data-restore-preview")
                && s.contains(if scope == "all" {
                    "全部 13 床"
                } else {
                    scope
                })
        })
        .expect("restore entry");
    let id = line
        .split_once("restorePreview=")
        .unwrap()
        .1
        .split('#')
        .next()
        .unwrap();
    assert_eq!(id.len(), 32);
    id.to_string()
}
fn preview(e: &ServerEngine, ck: &str, scope: &str) -> String {
    let list = page(e, ck, "/admin/data");
    assert!(list.contains("還原清除前進度"));
    let id = token(&list, scope);
    let html = page(e, ck, &format!("/admin/data?restorePreview={id}"));
    let form = html
        .split_once("action=\"/admin/restore-reset\"")
        .unwrap()
        .1
        .split_once("</form>")
        .unwrap()
        .0;
    assert!(form.contains("data-restore-submit") && form.contains("data-restore-token"));
    assert!(form.contains(&format!("name=\"scope\" value=\"{scope}\"")));
    assert!(!form.contains(MARKER));
    let mut body = String::new();
    for value in form.split("<input type=\"hidden\" name=\"").skip(1) {
        let (name, tail) = value.split_once("\" value=\"").unwrap();
        let val = tail.split_once('"').unwrap().0;
        body.push_str(&format!("{}={}&", url_encode(name), url_encode(val)));
    }
    let confirm = form
        .split_once("data-restore-expected=\"")
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0;
    body.push_str(&format!("confirm={}", url_encode(confirm)));
    body
}
fn restore(e: &ServerEngine, ck: &str, form: &str) -> HttpResponse {
    e.handle(&mk_form("/admin/restore-reset", ck, form.as_bytes()))
}
fn settings(e: &ServerEngine, pattern: &str) -> i64 {
    database::open(&e.data_dir)
        .unwrap()
        .query_row(
            "SELECT count(*) FROM settings WHERE name GLOB ?1",
            [pattern],
            |r| r.get(0),
        )
        .unwrap()
}
fn stored(e: &ServerEngine) -> Vec<u8> {
    database::snapshot(&e.data_dir, "station").unwrap().unwrap()
}

#[test]
fn reset_one_restore_after_restart_keeps_other_bed_and_rejects_replay() {
    let d = TempDir::new("reset-one");
    let e = new_engine(&d, None, None);
    let (ck, out) = (admin(&e), outgoing(&e));
    let id = CaseId::Demo01;
    mark(&e, &out, id);
    let before = e.get_cases_snapshot();
    reset(&e, &ck, id.as_str(), FULL);
    assert_eq!(case_snapshot(&e, id).phase, Phase::Prepare);
    let clear_epoch = case_snapshot(&e, id).reset_epoch;
    let old_form = preview(&e, &ck, id.as_str());
    e.stop();
    drop(e);
    let e = new_engine(&d, None, None);
    let (ck, out) = (admin(&e), outgoing(&e));
    redirect(&restore(&e, &ck, &old_form), false);
    let live_form = preview(&e, &ck, id.as_str());
    mark(&e, &out, CaseId::Eval01);
    let other = case_snapshot(&e, CaseId::Eval01);
    redirect(&restore(&e, &ck, &live_form), true);
    let after = e.get_cases_snapshot();
    assert_eq!(after.1[0].draft, MARKER);
    assert_eq!(after.1[0].phase, before.1[0].phase);
    assert!(after.1[0].events.last().unwrap().label.contains("還原"));
    assert_ne!(after.1[0].reset_epoch, clear_epoch);
    assert_eq!(after.2[0], before.2[0] + 2);
    assert_eq!(after.1[CaseId::Eval01.idx()], other);
    let reloaded = new_engine(&d, None, None);
    assert_eq!(after, reloaded.get_cases_snapshot());
    assert_eq!(settings(&e, "reset-undo-v1/*"), 0);
    assert_eq!(settings(&e, "reset-log-v1/*"), 2);
    redirect(&restore(&e, &ck, &live_form), false);
    assert_eq!(after, e.get_cases_snapshot());
}
#[test]
fn all_beds_return_together_without_mutating_publications_or_scores() {
    let d = TempDir::new("reset-all");
    let e = new_engine(&d, None, None);
    let (ck, out) = (admin(&e), outgoing(&e));
    let incoming = login_cookie(&e, Role::Incoming, Portal::Front);
    let executor = login_cookie(&e, Role::Executor, Portal::Front);
    let id = CaseId::Eval01;
    drive_to_phase(&e, id, Phase::Tasks, &out, &incoming, &executor);
    mark(&e, &out, CaseId::Demo01);
    let pubs = || serde_json::to_vec(&database::publications(&e.data_dir, None).unwrap()).unwrap();
    let before = e.get_cases_snapshot();
    let sealed = pubs();
    assert_ne!(sealed, b"[]");
    reset(&e, &ck, "all", FULL);
    assert!(e
        .get_cases_snapshot()
        .1
        .iter()
        .all(|c| c.phase == Phase::Prepare));
    assert_eq!(pubs(), sealed);
    let form = preview(&e, &ck, "all");
    assert!(form.contains("rev.EVAL-10="));
    let response = e.handle(&mk_post(
        "/admin/api/evaluations/EVAL-01",
        &ck,
        br#"{"revision":0,"record":{"evaluator":"ev1"}}"#,
    ));
    assert_eq!(response.status(), 200);
    redirect(&restore(&e, &ck, &form), true);
    let after = e.get_cases_snapshot();
    for target in CaseId::ALL {
        let i = target.idx();
        assert_eq!(after.1[i].phase, before.1[i].phase);
        assert_eq!(after.1[i].versions, before.1[i].versions);
        assert_eq!(after.1[i].tasks, before.1[i].tasks);
        assert_eq!(after.1[i].draft, before.1[i].draft);
        assert_eq!(after.1[i].accepted_by, before.1[i].accepted_by);
        assert_eq!(after.2[i], before.2[i] + 2);
    }
    assert_eq!(pubs(), sealed);
    assert!(page(&e, &ck, "/admin/api/evaluations").contains("ev1"));
}
#[test]
fn timer_only_returns_paused_without_charging_inactive_time() {
    let d = TempDir::new("reset-clock");
    let e = new_engine(&d, None, None);
    let (ck, out) = (admin(&e), outgoing(&e));
    let id = CaseId::Demo01;
    mark(&e, &out, id);
    assert_eq!(post_action(&e, &out, id, "timer:start", "{}").status(), 200);
    let before = case_snapshot(&e, id);
    let mut r = serde_json::Map::new();
    r.insert(id.as_str().into(), json!(e.get_cases_snapshot().2[0]));
    let payload =
        json!({"mode":TIMER,"scope":"bed","id":id.as_str(),"confirm":id.as_str(),"revisions":r});
    assert_eq!(
        e.handle(&mk_post(
            "/admin/api/reset",
            &ck,
            payload.to_string().as_bytes()
        ))
        .status(),
        200
    );
    let cleared = case_snapshot(&e, id);
    assert!(cleared.handoff_timer.is_none());
    assert_eq!(cleared.draft, before.draft);
    let form = preview(&e, &ck, id.as_str());
    let record: String = database::open(&e.data_dir)
        .unwrap()
        .query_row(
            "SELECT value FROM settings WHERE name GLOB 'reset-undo-v1/*'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let at = serde_json::from_str::<Value>(record.split_once(':').unwrap().1).unwrap()
        ["cleared_ms"]
        .as_i64()
        .unwrap();
    let prior = TimerLogic::totals(before.handoff_timer.unwrap(), at);
    let now = ISO8601::now_ms();
    redirect(&restore(&e, &ck, &form), true);
    let restored = case_snapshot(&e, id);
    assert_eq!(restored.draft, before.draft);
    assert_ne!(restored.timer_reset_epoch, cleared.timer_reset_epoch);
    let t = restored.handoff_timer.unwrap();
    assert_eq!(t.segment_at, None);
    assert_eq!(t.active_ms, prior.0);
    let restored_at = ISO8601::parse_any_ms(restored.events.last().unwrap().at.as_str()).unwrap();
    assert!(restored_at >= now);
    assert_eq!(TimerLogic::totals(t, restored_at), prior);
    assert_eq!(
        post_action(&e, &out, id, "timer:resume", "{}").status(),
        200
    );
}

#[test]
fn any_update_to_a_cleared_group_prevents_partial_restore() {
    let d = TempDir::new("reset-stale");
    let e = new_engine(&d, None, None);
    let (ck, out) = (admin(&e), outgoing(&e));
    mark(&e, &out, CaseId::Demo01);
    reset(&e, &ck, "all", FULL);
    let form = preview(&e, &ck, "all");
    mark(&e, &out, CaseId::Eval01);
    let latest = e.get_cases_snapshot();
    redirect(&restore(&e, &ck, &form), false);
    assert_eq!(e.get_cases_snapshot(), latest);
    assert!(!page(&e, &ck, "/admin/data").contains("data-restore-preview"));
    assert_eq!(settings(&e, "reset-undo-v1/*"), 0);
    assert_eq!(settings(&e, "reset-log-v1/*"), 1)
}
#[test]
fn disjoint_resets_survive_and_overlapping_ones_expire() {
    let d = TempDir::new("reset-scopes");
    let e = new_engine(&d, None, None);
    let ck = admin(&e);
    reset(&e, &ck, "DEMO-01", FULL);
    let first = preview(&e, &ck, "DEMO-01");
    reset(&e, &ck, "EVAL-01", TIMER);
    let second = preview(&e, &ck, "EVAL-01");
    assert_eq!(settings(&e, "reset-undo-v1/*"), 2);
    redirect(&restore(&e, &ck, &first), true);
    redirect(&restore(&e, &ck, &second), true);
    reset(&e, &ck, "DEMO-01", FULL);
    let before = preview(&e, &ck, "DEMO-01");
    reset(&e, &ck, "all", TIMER);
    assert_eq!(settings(&e, "reset-undo-v1/*"), 1);
    redirect(&restore(&e, &ck, &before), false);
    let all = preview(&e, &ck, "all");
    reset(&e, &ck, "EVAL-02", FULL);
    redirect(&restore(&e, &ck, &all), false);
    assert_eq!(settings(&e, "reset-undo-v1/*"), 1);
    redirect(&restore(&e, &ck, &preview(&e, &ck, "EVAL-02")), true)
}
#[test]
fn restore_is_admin_only_and_bound_to_exact_preview() {
    let d = TempDir::new("reset-role");
    let e = new_engine(&d, None, None);
    let (ck, out) = (admin(&e), outgoing(&e));
    let readonly = login_cookie(&e, Role::System, Portal::Back);
    reset(&e, &ck, "DEMO-01", FULL);
    let valid = preview(&e, &ck, "DEMO-01");
    assert!(!page(&e, &readonly, "/admin/dashboard").contains("data-restore-panel"));
    assert_eq!(e.handle(&mk_get("/admin/data", &readonly, "")).status(), 403);
    let before = stored(&e);
    for (who, code) in [("", 401), (out.as_str(), 401), (&readonly, 403)] {
        assert_eq!(restore(&e, who, &valid).status(), code);
    }
    let mut bad_origin = mk_form("/admin/restore-reset", &ck, valid.as_bytes());
    bad_origin.origin = "";
    assert_eq!(e.handle(&bad_origin).status(), 403);
    let current = e.get_cases_snapshot().2[0];
    for invalid in [
        valid.replace("confirm=DEMO-01", "confirm=EVAL-01"),
        valid.replace("scope=DEMO-01", "scope=EVAL-01"),
        valid.replace(FULL, TIMER),
        valid.replace("restoreId=", "restoreId=0"),
        valid.replace(&format!("rev.DEMO-01={current}"), "rev.DEMO-01=9999"),
        format!("{valid}&confirm=DEMO-01"),
        format!("{valid}&rev.EVAL-01=0"),
    ] {
        assert_ne!(invalid, valid);
        redirect(&restore(&e, &ck, &invalid), false);
        assert_eq!(stored(&e), before);
    }
    let other = admin(&e);
    redirect(&restore(&e, &other, &valid), true);
    redirect(&restore(&e, &ck, &valid), false);
}
#[test]
fn reset_and_restore_rollback_together_if_audit_write_fails() {
    let d = TempDir::new("reset-atomic");
    let e = new_engine(&d, None, None);
    let (ck, out) = (admin(&e), outgoing(&e));
    mark(&e, &out, CaseId::Demo01);
    let db = database::open(&e.data_dir).unwrap();
    let fail = || {
        db.execute_batch("CREATE TRIGGER prevent_action BEFORE INSERT ON settings WHEN NEW.name GLOB 'reset-log-v1/*' BEGIN SELECT RAISE(ABORT,'intentional failure'); END;").unwrap()
    };
    let allow = || db.execute_batch("DROP TRIGGER prevent_action;").unwrap();
    let before = (e.get_cases_snapshot(), stored(&e), e.get_state_version());
    fail();
    redirect(
        &e.handle(&mk_form(
            "/admin/reset",
            &ck,
            reset_form(&e, "DEMO-01", FULL).as_bytes(),
        )),
        false,
    );
    assert_eq!(
        before,
        (e.get_cases_snapshot(), stored(&e), e.get_state_version())
    );
    assert_eq!(settings(&e, "reset-undo-v1/*"), 0);
    allow();
    reset(&e, &ck, "DEMO-01", FULL);
    let form = preview(&e, &ck, "DEMO-01");
    let cleared = (e.get_cases_snapshot(), stored(&e), e.get_state_version());
    fail();
    redirect(&restore(&e, &ck, &form), false);
    assert_eq!(
        cleared,
        (e.get_cases_snapshot(), stored(&e), e.get_state_version())
    );
    assert_eq!(settings(&e, "reset-undo-v1/*"), 1);
    allow();
    redirect(&restore(&e, &ck, &form), true);
    assert_eq!(case_snapshot(&e, CaseId::Demo01).draft, MARKER);
}
#[test]
fn stale_station_cannot_replace_another_process_work() {
    let dir = TempDir::new("reset-multi");
    let a = new_engine(&dir, None, None);
    let admin_a = admin(&a);
    reset(&a, &admin_a, "DEMO-01", FULL);
    let preview_a = preview(&a, &admin_a, "DEMO-01");
    let b = new_engine(&dir, None, None);
    let out_b = outgoing(&b);
    mark(&b, &out_b, CaseId::Eval01);
    let written = stored(&b);
    redirect(&restore(&a, &admin_a, &preview_a), false);
    assert_eq!(stored(&a), written);
    let old_user = outgoing(&a);
    assert_eq!(
        post_action(
            &a,
            &old_user,
            CaseId::Demo01,
            "manual",
            r#"{"confirmed":true}"#
        )
        .status(),
        409
    );
    assert_eq!(stored(&a), written);
    let admin_b = admin(&b);
    redirect(
        &restore(&b, &admin_b, &preview(&b, &admin_b, "DEMO-01")),
        true,
    );
    assert_eq!(case_snapshot(&b, CaseId::Eval01).draft, MARKER);
    assert_eq!(stored(&b), stored(&a));
}

#[test]
fn old_schema_and_full_backup_round_trip_and_minimal_export_excludes_undo() {
    let dir = TempDir::new("reset-backup");
    let e = new_engine(&dir, None, None);
    let (ck, out) = (admin(&e), outgoing(&e));
    mark(&e, &out, CaseId::Demo01);
    let old_path = dir.path().join("prior.json");
    let old_dir = dir.path().join("previous");
    let prior = backup::export(&e.data_dir).unwrap();
    std::fs::write(&old_path, &prior).unwrap();
    assert!(!String::from_utf8_lossy(&prior).contains("reset-undo-v1"));
    backup::restore(&old_path, &old_dir).unwrap();
    assert_eq!(
        database::snapshot(&old_dir, "station").unwrap().unwrap(),
        stored(&e)
    );
    let schema = |path: &std::path::Path| -> i64 {
        database::open(path)
            .unwrap()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(schema(&old_dir), 1);
    assert_eq!(
        serde_json::from_slice::<Value>(&stored(&e)).unwrap()["format"],
        2
    );
    reset(&e, &ck, "DEMO-01", FULL);
    assert!(!String::from_utf8_lossy(&stored(&e)).contains(MARKER));
    let full = backup::export(&e.data_dir).unwrap();
    let parsed: Value = serde_json::from_slice(&full).unwrap();
    assert_eq!(parsed["format"], "handoff-v4.1");
    // 交班流程 7 張表，加上後台的稽核、帳號、公告、問題回報、事故登錄與停版追查。
    assert_eq!(parsed["tables"].as_object().unwrap().len(), 13);
    assert!(String::from_utf8_lossy(&full).contains(MARKER));
    let mut store = EvaluationStore::new(dir.path(), Workflow::fixtures().cases[3..].to_vec());
    store.ensure_loaded().unwrap();
    let safe = String::from_utf8(reports::export(&e.data_dir, &store).unwrap()).unwrap();
    assert!(!safe.contains(MARKER) && !safe.contains("reset-undo-v1/"));
    let input = dir.path().join("backup.json");
    std::fs::write(&input, full).unwrap();
    let dest = dir.path().join("recovered");
    backup::restore(&input, &dest).unwrap();
    let restored: Value = serde_json::from_slice(&backup::export(&dest).unwrap()).unwrap();
    assert_eq!(restored["tables"], parsed["tables"]);
    assert_eq!(schema(&dest), 1);
    let copy = ServerEngine::new(workspace_dir(), dest, 18764, None, None, None);
    copy.init_store().unwrap();
    let new_admin = admin(&copy);
    let f = preview(&copy, &new_admin, "DEMO-01");
    redirect(&restore(&copy, &new_admin, &f), true);
    assert_eq!(case_snapshot(&copy, CaseId::Demo01).draft, MARKER);
    let mut damaged = parsed;
    for row in damaged["tables"]["settings"].as_array_mut().unwrap() {
        if row[0].as_str().unwrap().starts_with("reset-undo-v1/") {
            row[1] = json!(row[1].as_str().unwrap().replace(MARKER, "已更動的合成稿"));
        }
    }
    std::fs::write(&input, serde_json::to_vec(&damaged).unwrap()).unwrap();
    let rejected = dir.path().join("rejected");
    assert!(backup::restore(&input, &rejected).is_err());
    assert!(!rejected.exists());
}

#[test]
fn restore_never_cancels_new_generation_during_the_preview() {
    let dir = TempDir::new("reset-pending");
    let e = new_engine(&dir, None, None);
    let (ck, out) = (admin(&e), outgoing(&e));
    let id = CaseId::Demo01;
    mark(&e, &out, id);
    reset(&e, &ck, id.as_str(), FULL);
    let form = preview(&e, &ck, id.as_str());
    let before = stored(&e);
    let data=json!({"id":id.as_str(),"action":"generate","revision":e.get_cases_snapshot().2[0],"payload":{"confirmed":true}}).to_string();
    let req = mk_post("/api/action", &out, data.as_bytes());
    let handoff_core::engine::SyncDispatch::AsyncGen { tok, .. } = e.dispatch_sync(&req) else {
        panic!("未啟動本機合成案例的起草流程");
    };
    redirect(&restore(&e, &ck, &form), false);
    assert_eq!(stored(&e), before);
    assert!(!tok.is_aborted());
    e.stop();
    assert!(tok.is_aborted());
}

#[test]
fn restore_all_timing_preserves_sealed_timing_and_unrelated_owner() {
    let dir = TempDir::new("reset-sealed-timing");
    let e = new_engine(&dir, None, None);
    let (ck, out) = (admin(&e), outgoing(&e));
    let id = CaseId::Eval01;
    assert_eq!(post_action(&e, &out, id, "timer:start", "{}").status(), 200);
    drive_to_phase(&e, id, Phase::Receive, &out, "", "");
    let before = case_snapshot(&e, id);
    assert!(before.versions[0].timing.is_some());
    let other = CaseId::Demo01;
    assert_eq!(
        post_action(&e, &out, other, "timer:start", "{}").status(),
        200
    );
    reset(&e, &ck, "all", TIMER);
    let fresh = case_snapshot(&e, id);
    assert_eq!(fresh.phase, Phase::Receive);
    assert_eq!(fresh.versions[0].text, before.versions[0].text);
    assert!(fresh.versions[0].timing.is_none());
    redirect(&restore(&e, &ck, &preview(&e, &ck, "all")), true);
    assert_eq!(case_snapshot(&e, id).versions, before.versions);
    assert_eq!(
        case_snapshot(&e, other).handoff_timer.unwrap().segment_at,
        None
    );
    assert_eq!(
        post_action(&e, &out, other, "timer:resume", "{}").status(),
        200
    );
    reset(&e, &ck, id.as_str(), TIMER);
    let current = case_snapshot(&e, other).handoff_timer.unwrap();
    redirect(&restore(&e, &ck, &preview(&e, &ck, id.as_str())), true);
    assert_eq!(case_snapshot(&e, other).handoff_timer, Some(current));
    assert!(TimerLogic::running(&case_snapshot(&e, other)));
    assert_eq!(e.handle(&mk_post("/api/logout", &out, b"{}")).status(), 200);
    assert!(!TimerLogic::running(&case_snapshot(&e, other)));
}
