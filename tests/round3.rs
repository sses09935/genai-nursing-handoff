//! 第三輪回歸。每例獨立暫存庫，直接呼叫 ServerEngine，無需啟動服務。
mod common;

use common::{
    case_snapshot, drive_to_phase, login_cookie, mk_form, mk_get, mk_post, post_action, workspace_dir, TempDir,
};
use handoff_core::{
    assessment::{save_rating, Batch},
    backup, database,
    engine::{url_encode, HttpResponse, ServerEngine},
    eval::{EvalEntry, EvalRecord, EvalRun},
    office::{
        audit, backups,
        config::{Config, SPECS},
        reviews,
    },
    workflow::{ActionPayload, Workflow},
    CaseId, Phase, ReviewKey,
    Role::{self, *},
    TimerLogic, ISO8601,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{fs, path::Path, time::Duration};

const ID: CaseId = CaseId::Eval01;
const DEMO: CaseId = CaseId::Demo01;
const VALUE: &str = "/admin/safety/value";
const PAUSE: &str = "engine=template&case=EVAL-01&seq=0&action=pause&reason=合成停用查核";

struct Site {
    e: Box<ServerEngine>,
    db: Connection,
    admin: String,
    out: String,
    _tmp: TempDir,
}

fn field<'a>(html: &'a str, key: &str) -> &'a str {
    html.split_once(key)
        .unwrap_or_else(|| panic!("缺少 {key}"))
        .1
        .split('"')
        .next()
        .unwrap()
}

impl Site {
    fn new() -> Self {
        Self::prepare(|_| {})
    }
    fn prepare(setup: impl FnOnce(&Path)) -> Self {
        let tmp = TempDir::new(Path::new(env!("CARGO_TARGET_TMPDIR")).join("round3").to_str().unwrap());
        let dir = tmp.path().join("station");
        setup(&dir);
        let e = Box::new(ServerEngine::new(workspace_dir(), &dir, 18764, None, None, None));
        e.init_store().unwrap();
        let db = database::open(&dir).unwrap();
        let admin = login_cookie(&e, Admin, Admin.portal());
        let out = login_cookie(&e, Outgoing, Outgoing.portal());
        Self {
            e,
            db,
            admin,
            out,
            _tmp: tmp,
        }
    }
    fn path(&self) -> &Path {
        &self.e.data_dir
    }
    fn login(&self, role: Role) -> String {
        login_cookie(&self.e, role, role.portal())
    }
    fn page(&self, who: &str, path: &str) -> String {
        let r = self.e.handle(&mk_get(path, who, ""));
        assert_eq!(r.status(), 200, "{path}");
        String::from_utf8(r.body().to_vec()).unwrap()
    }
    fn post(&self, who: &str, path: &str, body: &str) -> HttpResponse {
        self.e.handle(&mk_form(path, who, body.as_bytes()))
    }
    #[track_caller]
    fn save(&self, path: &str, body: &str) {
        let r = self.post(&self.admin, path, body);
        assert_eq!(r.status(), 303, "{path}");
        assert!(
            !r.header("Location").unwrap().contains("err="),
            "{:?}",
            r.header("Location")
        );
    }
    #[track_caller]
    fn act(&self, who: &str, id: CaseId, op: &str, payload: Value) {
        let r = post_action(&self.e, who, id, op, &payload.to_string());
        assert_eq!(r.status(), 200, "{op} {}", String::from_utf8_lossy(r.body()));
    }
    fn events(&self, action: &str) -> Vec<audit::Entry> {
        audit::search(&self.db, &Default::default(), -1, 0)
            .unwrap()
            .1
            .into_iter()
            .filter(|row| row.action == action)
            .collect()
    }
    fn export(&self) -> Value {
        serde_json::from_slice(&backup::export(self.path()).unwrap()).unwrap()
    }
    fn restore(&self, doc: &Value) -> Self {
        let file = self.path().join("上一版.json");
        fs::write(&file, doc.to_string()).unwrap();
        Self::prepare(|dir| backup::restore(&file, dir).unwrap())
    }
}

// 把備份中指定的內層 JSON 改回第二輪前的格式。這兩個新欄位在舊版都不存在。
fn nested(cell: &mut Value, change: impl FnOnce(&mut Value)) {
    let mut v: Value = serde_json::from_str(cell.as_str().unwrap()).unwrap();
    change(&mut v);
    *cell = Value::String(v.to_string());
}

const Q: &str = "影像報告是誰負責追蹤？";
const A: &str = "已再次核對，改由小夜班查詢並記錄。";
const QID: &str = "DEMO-01-Q1";
const TASKS: &str = "/tasks?filter=mine";

fn followup(s: &Site, republish: bool) {
    let inc = s.login(Incoming);
    let ask = |op: &str, data| s.act(&inc, DEMO, op, data);
    let send = |op: &str, data| s.act(&s.out, DEMO, op, data);
    send("generate", json!({"confirmed":true}));
    drive_to_phase(&s.e, DEMO, Phase::Receive, &s.out, &inc, "");
    ask("read", json!({}));
    ask("ask", json!({"key":"R","text":Q}));
    if republish {
        send("answer", json!({"id":QID,"text":"原訂由白班追蹤。"}));
        ask("revise", json!({"text":"再核對負責班別"}));
        for k in ReviewKey::ALL {
            send("check", json!({"key":k.as_str(),"checked":true}));
        }
        send(
            "approve",
            json!({"staffId":"RN-D01","reviewNote":"保留 已重新核對來源及報告進度"}),
        );
        ask("read", json!({}));
        ask(
            "questionDecision",
            json!({"id":QID,"key":"return","text":"請再次確認追蹤人員"}),
        );
    }
    send("answer", json!({"id":QID,"text":A}));
    ask("read", json!({}));
    ask(
        "questionDecision",
        json!({"id":QID,"key":"followup","text":"等候正式報告",
        "shift":"小夜班","due":"23:40","dueDate":"2099-03-01","backupShift":"值班護理主管"}),
    );
    ask("accept", json!({"staffId":"RN-E01"}));
}

fn check_recall(s: &Site) {
    let ex = s.login(Executor);
    let before = s.page(&ex, TASKS);
    assert!(before.contains(Q) && before.contains(A));
    s.act(&s.out, DEMO, "recall", json!({"text":"更正另一欄的內容"}));
    let h = s.page(&ex, TASKS);
    assert!(h.contains("DEMO-01-T2"));
    assert!(
        h.contains(Q) && h.contains(A),
        "撤回後原單尚在，問題={} 承接答覆={} 已退回答覆={}",
        h.contains(Q),
        h.contains(A),
        h.contains("原訂由白班追蹤。")
    );
}

#[test]
fn recall_keeps_answer_confirmed_after_republication() {
    let s = Site::new();
    followup(&s, true);
    let c = case_snapshot(&s.e, DEMO);
    assert_eq!(c.details.question_decisions[QID].agreed.as_ref().unwrap().1, A);
    check_recall(&s);
}

#[test]
fn recall_keeps_pre_upgrade_accepted_question() {
    let s = Site::new();
    followup(&s, false);
    let mut doc = s.export();
    nested(&mut doc["tables"]["state"][0][1], |state| {
        let d = &mut state["cases"]["DEMO-01"]["details"]["question_decisions"][QID];
        d.as_object_mut().unwrap().remove("agreed").unwrap();
    });
    check_recall(&s.restore(&doc));
}

fn fill(s: &mut Site) {
    // 無模型的目錄，從轉人工畫面的實際表單取回五欄。
    s.e.site_dir = s.e.data_dir.clone();
    s.act(&s.out, ID, "model", json!({"confirmed":true}));
    let h = s.page(&s.out, "/case/EVAL-01");
    let f = h
        .split_once("帶入本床原文到五欄")
        .unwrap()
        .0
        .rsplit("<form")
        .next()
        .unwrap();
    let text = field(f, "name=\"draft\" value=\"")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    let body = format!(
        "revision={}&action=edit&onlyEmpty=yes&draft={}",
        s.e.get_cases_snapshot().2[ID.idx()],
        url_encode(&text)
    );
    let r = s.post(&s.out, "/case/EVAL-01/action", &body);
    assert_eq!(r.status(), 303);
    assert_eq!(case_snapshot(&s.e, ID).draft, text);
}

#[test]
fn suspension_between_fill_and_signing_stops_unmodified_template() {
    let mut s = Site::new();
    fill(&mut s);
    for k in ReviewKey::ALL {
        s.act(&s.out, ID, "check", json!({"key":k.as_str(),"checked":true}));
    }
    s.save("/admin/governance", PAUSE);
    let r = post_action(&s.e, &s.out, ID, "approve", r#"{"staffId":"RN-D01"}"#);
    let n = database::publications(s.path(), None).unwrap().len();
    assert!(
        r.status() >= 400 && n == 0,
        "未改的五欄在 C 停用後仍發布，HTTP {}，封存 {n} 份",
        r.status()
    );
}

#[test]
fn audit_does_not_call_source_fill_self_written() {
    let mut s = Site::new();
    fill(&mut s);
    drive_to_phase(&s.e, ID, Phase::Receive, &s.out, "", "");
    let p = database::publications(s.path(), None).unwrap().remove(0);
    assert_eq!(p.run.filled, handoff_core::generation::RULES);
    assert_eq!(p.run.engine, "model");
    let entry = s.events("H2 覆核並發布 v1").remove(0);
    assert!(
        entry.detail.contains("帶入") || entry.detail.contains(&p.run.filled),
        "發布稽核={}，實際帶入={}",
        entry.detail,
        p.run.filled
    );
}

#[test]
fn previous_source_fill_is_not_silently_excluded_from_review() {
    let mut s = Site::new();
    fill(&mut s);
    drive_to_phase(&s.e, ID, Phase::Receive, &s.out, "", "");
    let mut doc = s.export();
    nested(&mut doc["tables"]["state"][0][1], |state| {
        state["cases"][ID.as_str()]["details"]["round"]
            .as_object_mut()
            .unwrap()
            .remove("filled")
            .unwrap();
    });
    nested(&mut doc["tables"]["publications"][0][4], |p| {
        p["run"].as_object_mut().unwrap().remove("filled").unwrap();
    });
    let old = s.restore(&doc);
    old.save("/admin/governance", PAUSE);
    let all = database::publications(old.path(), None).unwrap();
    assert_eq!(all[0].confirmed, case_snapshot(&s.e, ID).draft);
    assert_eq!(
        reviews::waiting(&old.db, &all, "template").unwrap(),
        1,
        "舊版整份帶入原文，C 待查清單漏列"
    );
}

const MARK: &str = "尚未發布的合成稿標記甲";
fn legacy(s: &Site) -> Value {
    let mut c = Workflow::apply(
        &case_snapshot(&s.e, DEMO),
        DEMO,
        "generate",
        &ActionPayload {
            confirmed: Some(true),
            ..Default::default()
        },
        false,
        ISO8601::now_ms(),
    )
    .unwrap();
    c.draft = MARK.into();
    let mut doc: Value = serde_json::from_slice(&ServerEngine::view(&c, Admin, None)).unwrap();
    doc.as_object_mut().unwrap().retain(|_, v| !v.is_null());
    doc
}

#[test]
fn imported_h1_detail_is_not_visible_in_incoming_history() {
    let s = Site::new();
    let mut c = legacy(&s);
    let h1 = c["events"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|ev| ev["label"] == "H1 核對來源")
        .unwrap();
    h1["detail"] = json!(MARK);
    let body = json!({"cases":{"DEMO-01":c}}).to_string();
    let r = s.e.handle(&mk_post("/admin/api/import", &s.admin, body.as_bytes()));
    assert_eq!(r.status(), 200);
    let inc = s.login(Incoming);
    assert!(
        !s.page(&inc, "/history").contains(MARK),
        "接班者從舊 H1 說明看到尚未發布的草稿"
    );
}

#[test]
fn upgraded_audit_masks_already_stored_legacy_detail() {
    let s = Site::new();
    // 舊版 mirror 寫入的兩列。用正式 append 維持舊資料原有的稽核鏈。
    for (action, detail) in [("產生示範草稿", MARK), (handoff_core::IMPORTED, "")] {
        audit::record(
            s.path(),
            &audit::Event {
                kind: if detail.is_empty() { "handoff" } else { "ai" },
                action,
                detail,
                target: "DEMO-01",
                ..Default::default()
            },
        )
        .unwrap();
    }
    let old = s.restore(&s.export());
    assert_eq!(audit::verify(&old.db).unwrap().broken, None);
    let mon = old.login(System);
    let leaks: Vec<_> = [
        "/admin/audit?from=",
        "/admin/audit.csv?from=",
        "/admin/audit?q=尚未發布",
    ]
    .into_iter()
    .filter(|path| old.page(&mon, path).contains(MARK))
    .collect();
    assert!(leaks.is_empty(), "監看員仍可見舊稿 {leaks:?}");
}

#[test]
fn startup_import_hides_unpublished_generation_detail() {
    // 首次啟動的交班進度.json 路徑沒有 API 匯入事件。
    let s = Site::new();
    let mut c = legacy(&s);
    c["events"].as_array_mut().unwrap().last_mut().unwrap()["detail"] = json!(MARK);
    let mut state: Value = serde_json::from_slice(&database::snapshot(s.path(), "station").unwrap().unwrap()).unwrap();
    state["cases"]["DEMO-01"] = c;
    state["revisions"]["DEMO-01"] = json!(1);
    state["pristine"] = json!(false);
    let old = Site::prepare(|dir| {
        fs::create_dir(dir).unwrap();
        fs::write(dir.join("交班進度.json"), state.to_string()).unwrap();
    });
    assert_eq!(case_snapshot(&old.e, DEMO).draft, MARK);
    let mon = old.login(System);
    let inc = old.login(Incoming);
    let leaks = [
        old.page(&mon, "/admin/audit?from=").contains(MARK),
        old.page(&mon, "/admin/audit.csv?from=").contains(MARK),
        old.page(&inc, "/history").contains(MARK),
    ];
    assert_eq!(leaks, [false; 3], "首次啟動匯入後，監看員稽核、CSV、接班者歷程");
}

#[test]
fn retry_without_a_matching_hidden_value_keeps_front_closed() {
    let s = Site::new();
    let b = s.login(Admin);
    let path = "/admin/settings";
    s.save(path, "front-open=off&was.front-open=on");
    let err = s.post(&b, path, "idle=15&was.idle=60&front-open=on");
    assert_eq!(err.status(), 422);
    assert!(!Config::load(&s.db).unwrap().on("front-open"));
    // 直接重送 422 頁面上每一項實際選取的值與隱藏欄位。
    let h = std::str::from_utf8(err.body()).unwrap();
    let mut pairs = vec![];
    for spec in &SPECS {
        let k = spec.key;
        let select = h
            .split_once(&format!("id=\"set-{k}\""))
            .unwrap()
            .1
            .split("</select>")
            .next()
            .unwrap();
        let opt = select.split("<option ").find(|o| o.contains(" selected")).unwrap();
        let now = field(h, &format!("name=\"was.{k}\" value=\""));
        pairs.push(format!("{k}={}&was.{k}={now}", field(opt, "value=\"")));
    }
    let r = s.post(&b, path, &pairs.join("&"));
    assert!(
        !Config::load(&s.db).unwrap().on("front-open"),
        "沒改過的前台開放設定被寫回，HTTP {}，{}",
        r.status(),
        pairs.last().unwrap()
    );
}

fn failed_pause(s: &Site) -> i64 {
    s.act(&s.out, ID, "timer:start", json!({}));
    s.db.execute_batch(
        "CREATE TRIGGER pause_fail BEFORE UPDATE ON state WHEN NEW.name='station'
        BEGIN SELECT RAISE(ABORT, 'pause not saved'); END;",
    )
    .unwrap();
    let r = s.post(&s.admin, "/admin/accounts", "op=sign-out&role=outgoing");
    let upper = ISO8601::now_ms();
    assert_eq!(r.status(), 303);
    assert!(r.header("Location").unwrap().contains("err="));
    s.db.execute_batch("DROP TRIGGER pause_fail").unwrap();
    assert_eq!(s.e.handle(&mk_get("/api/state", &s.out, "")).status(), 401);
    assert!(TimerLogic::running(&case_snapshot(&s.e, ID)));
    upper
}

#[test]
fn new_owner_does_not_count_wait_for_retry_as_work() {
    let s = Site::new();
    let upper = failed_pause(&s);
    std::thread::sleep(Duration::from_millis(60));
    let new_login = s.login(Outgoing);
    s.act(&new_login, CaseId::Eval02, "timer:start", json!({}));
    s.e.cleanup_expired_sessions(ISO8601::now_ms());
    let c = case_snapshot(&s.e, ID);
    let old = c.handoff_timer.unwrap();
    assert!(TimerLogic::running(&case_snapshot(&s.e, CaseId::Eval02)));
    assert!(
        !TimerLogic::running(&c) && c.details.timer_gap && old.active_ms <= upper - old.started_at,
        "離開前至多 {} ms，舊床計入 {} ms，中斷標記={}",
        upper - old.started_at,
        old.active_ms,
        c.details.timer_gap
    );
}

#[test]
fn retry_does_not_relabel_forced_logout_as_expiration() {
    let s = Site::new();
    failed_pause(&s);
    s.e.cleanup_expired_sessions(ISO8601::now_ms());
    let c = case_snapshot(&s.e, ID);
    assert!(!TimerLogic::running(&c) && c.details.timer_gap);
    let close = s.events("由管理者登出").remove(0);
    let pause = c.events.last().unwrap();
    let entry = s.events(&pause.label).remove(0);
    assert_eq!(entry.session, close.session);
    assert!(
        !entry.action.contains("登入逾期"),
        "同次登入先記「{}」，補停卻記「{}」",
        close.action,
        entry.action
    );
}

#[test]
fn a_detected_noncanonical_head_does_not_heal_on_append() {
    let s = Site::new();
    assert_eq!(audit::verify(&s.db).unwrap().broken, None);
    s.db.execute(
        "UPDATE settings SET value='0'||value WHERE name='office/audit-head'",
        [],
    )
    .unwrap();
    let before = audit::verify(&s.db).unwrap().broken;
    assert!(before.is_some());
    let _ = audit::record(
        s.path(),
        &audit::Event {
            kind: "system",
            action: "後續檢查",
            ..Default::default()
        },
    );
    assert_eq!(
        audit::verify(&s.db).unwrap().broken,
        before,
        "已經指出的索引異常在續寫後消失"
    );
}

fn rating(s: &Site, mode: &str, id: CaseId) {
    let mut r = EvalRecord::blank(Workflow::fixtures().fixture(id).required_count);
    let (model, prompt) = handoff_core::governance::version(mode).unwrap();
    r.engine = mode.into();
    r.test_date = "2026-12-01".into();
    r.evaluator = "QA".into();
    r.cutoff = "15:00".into();
    r.order = "AB".into();
    r.source_version = "v1".into();
    r.model_version = model.into();
    r.prompt_version = prompt.into();
    r.a = EvalRun {
        status: "complete".into(),
        human_minutes: Some(12.),
        text: Some("合成基準".into()),
        started_at: "2026-12-01T15:00".into(),
        ended_at: "2026-12-01T15:12".into(),
        ..Default::default()
    };
    r.b = EvalRun {
        status: "complete".into(),
        human_minutes: Some(8.),
        started_at: "2026-12-01T15:13".into(),
        ended_at: "2026-12-01T15:40".into(),
        ..Default::default()
    };
    for d in [&mut r.initial, &mut r.confirmed] {
        d.text = "合成稿".into();
        d.status = "graded".into();
        d.grade = Some(0);
        d.reason = "核對教學原件".into();
    }
    r.facts.fill("present".into());
    assert!(r.traceable());
    save_rating(
        &s.db,
        &Batch::new("", mode, "1").unwrap(),
        id.as_str(),
        &EvalEntry::new(1, r),
    )
    .unwrap();
}

fn observations(s: &Site, beds: &[CaseId]) {
    for &id in beds {
        rating(s, "template", id);
    }
    let h = s.page(&s.admin, VALUE);
    let series = field(&h, "name=\"series\" value=\"");
    let token = field(&h, "name=\"snapshot\" value=\"");
    for (i, id) in beds.iter().enumerate() {
        s.save(VALUE, &format!("revision={i}&op=reading&series={series}&snapshot={token}&case={}&order=AC&edits0=1&edits2=1&understood0=yes&understood2=yes&evidence=DOC",id.as_str()));
    }
    assert!(s
        .page(&s.admin, VALUE)
        .contains(&format!("已補充 {}／{}", beds.len(), beds.len())));
}

#[test]
fn unchanged_ac_readings_from_previous_release_stay_current() {
    use handoff_core::eval::EvaluationStore;
    use sha2::{Digest, Sha256};
    let s = Site::new();
    observations(&s, &CaseId::EVAL);
    // 第二輪前src/safety/value.rs 的來源值為兩份 read_json 串接後的摘要，即使當時沒有 B。
    let store = EvaluationStore::new(s.path(), Workflow::fixtures().cases[3..].to_vec());
    let mut b = store.batch_view(&Batch::new("", "model", "1").unwrap()).unwrap();
    let mut c = store.batch_view(&Batch::new("", "template", "1").unwrap()).unwrap();
    let mut doc = s.export();
    let old = doc["tables"]["settings"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row[0] == "workshop.v1/safety/value")
        .unwrap();
    nested(&mut old[1], |v| {
        let key = v["data"]["selected"].as_str().unwrap().to_owned();
        for id in CaseId::EVAL.map(CaseId::as_str) {
            let digest = Sha256::new()
                .chain_update(b.read_json(id).unwrap())
                .chain_update(c.read_json(id).unwrap())
                .finalize();
            v["data"]["trials"][&key]["checks"][id]["source"] = json!(format!("{digest:x}"));
        }
    });
    let next = s.restore(&doc);
    let h = next.page(&next.admin, VALUE);
    assert!(
        h.contains("已補充 10／10"),
        "同一批評分、觀察未動，還原後列為需重核 {} 床",
        h.matches("原評分異動，需重核").count()
    );
}

#[test]
fn adding_paired_b_does_not_prefill_unobserved_values() {
    let s = Site::new();
    observations(&s, &[ID]);
    rating(&s, "model", ID);
    let h = s.page(&s.admin, VALUE);
    let f = h
        .split_once("EVAL-01 · 已登錄")
        .unwrap()
        .1
        .split("</form>")
        .next()
        .unwrap();
    let minutes = field(f.split_once("name=\"edits1\"").unwrap().1, "value=\"");
    let result = f
        .split_once("name=\"understood1\"")
        .unwrap()
        .1
        .split("</select>")
        .next()
        .unwrap();
    assert!(
        minutes.is_empty() && !result.contains("value=\"no\" selected"),
        "舊紀錄只有 AC，補齊 B 評分後 B 預填分鐘={minutes}，複述欄={result}"
    );
}

fn verify(s: &Site, name: &str) -> HttpResponse {
    s.post(&s.admin, "/admin/data", &format!("op=verify&name={}", url_encode(name)))
}

#[test]
fn failed_recheck_does_not_authorize_download_of_replaced_bytes() {
    let s = Site::new();
    let name = "交班備份_他機副本.json";
    let file = backups::folder(s.path()).join(name);
    fs::write(&file, backup::export(s.path()).unwrap()).unwrap();
    assert_eq!(verify(&s, name).status(), 303);
    fs::write(&file, b"broken").unwrap();
    let get = || {
        s.e.handle(&mk_get(
            &format!("/admin/data/backup.json?name={}", url_encode(name)),
            &s.admin,
            "",
        ))
    };
    assert!(get().status() >= 400);
    assert_eq!(verify(&s, name).status(), 422);
    let r = get();
    assert!(
        r.status() >= 400,
        "換檔後本來拒絕下載，試還原失敗反而回 {} {:?}",
        r.status(),
        String::from_utf8_lossy(r.body())
    );
}

#[test]
fn rolled_back_verify_still_records_one_failure() {
    let s = Site::new();
    let name = backups::list(s.path()).unwrap().remove(0).name;
    // 在 INSERT 之後、COMMIT 之時才失敗，另開交易記失敗仍然可寫。
    s.db.execute_batch(
        "CREATE TABLE target(id INTEGER PRIMARY KEY);
        CREATE TABLE deferred_error(id INTEGER REFERENCES target(id) DEFERRABLE INITIALLY DEFERRED);
        CREATE TRIGGER commit_error AFTER INSERT ON audit WHEN NEW.action='試還原備份' AND NEW.outcome='ok'
        BEGIN INSERT INTO deferred_error VALUES (42); END;",
    )
    .unwrap();
    let n = audit::verify(&s.db).unwrap().total;
    let r = verify(&s, &name);
    assert_eq!(r.status(), 500);
    assert!(backups::list(s.path()).unwrap()[0].note.result.is_empty());
    let rows = audit::search(&s.db, &Default::default(), -1, 0).unwrap().1;
    let failed = rows.iter().filter(|a| a.seq > n && a.outcome == "failed").count();
    assert_eq!(failed, 1, "試還原提交失敗後應留下恰好一筆失敗稽核");
}

#[test]
fn unreadable_trial_data_is_not_promoted_as_restorable() {
    let s = Site::new();
    observations(&s, &[ID]);
    database::save_setting(&s.db, "workshop.v1/safety/value", "{").unwrap();
    let name = backups::create(s.path(), false, Some(Admin), "qa").unwrap();
    let trial = verify(&s, &name);
    let dest = s.path().join("正式還原");
    let result = backup::restore(&backups::folder(s.path()).join(&name), &dest);
    let statuses = if result.is_ok() {
        let e = ServerEngine::new(workspace_dir(), &dest, 18764, None, None, None);
        e.init_store().unwrap();
        let admin = login_cookie(&e, Admin, Admin.portal());
        Some([VALUE, "/admin/safety/export.json"].map(|p| e.handle(&mk_get(p, &admin, "")).status()))
    } else {
        None
    };
    assert!(
        trial.status() >= 400 && result.is_err() && !dest.exists(),
        "試還原 HTTP {}，正式還原 {result:?}，試行頁與匯出 HTTP {statuses:?}",
        trial.status()
    );
}

#[test]
fn empty_round_cannot_disappear_from_usage_after_restore() {
    let s = Site::new();
    s.act(&s.out, ID, "generate", json!({"confirmed":true}));
    let runs = |path: &Path| handoff_core::office::usage::collect(path, 0).unwrap().lines["template"].runs;
    assert_eq!(runs(s.path()), 1);
    let mut doc = s.export();
    doc["tables"]["rounds"][0][3] = json!("{}");
    let path = s.path().join("起草.json");
    let dest = s.path().join("起草還原");
    fs::write(&path, doc.to_string()).unwrap();
    let result = backup::restore(&path, &dest);
    let after = result.as_ref().ok().map(|_| runs(&dest));
    assert!(
        result.is_err() && !dest.exists(),
        "起草欄位全空仍還原 {result:?}，使用情形從 1 變 {after:?}"
    );
}

fn retention_limit(s: &Site) -> String {
    let dir = backups::folder(s.path());
    let first = backups::list(s.path()).unwrap().remove(0);
    let name = |i| format!("交班備份_200101{i:02}_000000_自動.json");
    for i in 1..=14 {
        fs::copy(dir.join(&first.name), dir.join(name(i))).unwrap();
        let note = backups::Note {
            seq: 0,
            at: format!("2001-01-{i:02}T00:00:00.000Z"),
            ..first.note.clone()
        };
        database::save_setting(
            &s.db,
            &format!("office/backup/{}", name(i)),
            &serde_json::to_string(&note).unwrap(),
        )
        .unwrap();
    }
    assert_eq!(backups::list(s.path()).unwrap().len(), 15);
    name(1)
}

#[test]
fn prune_requires_a_known_digest_for_auto_deletion() {
    let s = Site::new();
    let name = retention_limit(&s);
    let key = format!("office/backup/{name}");
    let mut note: Value = serde_json::from_str(&database::setting(&s.db, &key).unwrap().unwrap()).unwrap();
    note.as_object_mut().unwrap().remove("sha").unwrap();
    database::save_setting(&s.db, &key, &note.to_string()).unwrap();
    let replacement = backup::export(s.path()).unwrap();
    let path = backups::folder(s.path()).join(&name);
    fs::write(&path, &replacement).unwrap();
    backups::daily(s.path(), &Config::default()).unwrap();
    assert!(
        fs::read(&path).is_ok_and(|bytes| bytes == replacement),
        "缺摘要，無從確定是原檔，仍刪除替換檔"
    );
}

#[test]
fn prune_rechecks_after_waiting_for_write_lock() {
    let s = Site::new();
    let name = retention_limit(&s);
    let path = backups::folder(s.path()).join(&name);
    let replacement = backup::export(s.path()).unwrap();
    assert_ne!(fs::read(&path).unwrap().len(), replacement.len());
    // 保留寫鎖時仍能列清單和讀檔，讓清理在取得寫鎖前等待。
    s.db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let data = s.path().to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        tx.send(()).unwrap();
        backups::daily(&data, &Config::default())
    });
    rx.recv().unwrap();
    std::thread::sleep(Duration::from_millis(600));
    assert!(!handle.is_finished());
    fs::write(&path, &replacement).unwrap();
    assert!(backups::read(s.path(), &name).is_err());
    s.db.execute_batch("COMMIT").unwrap();
    handle.join().unwrap().unwrap();
    assert!(
        fs::read(&path).is_ok_and(|bytes| bytes == replacement),
        "檔案在等候寫鎖期間被替換，仍遭刪除"
    );
}

#[test]
fn future_latest_backup_is_not_reported_as_a_day_old() {
    let s = Site::new();
    let item = backups::list(s.path()).unwrap().remove(0);
    let note = backups::Note {
        at: ISO8601::format_ms(ISO8601::now_ms() + 3_600_000),
        ..item.note
    };
    database::save_setting(
        &s.db,
        &format!("office/backup/{}", item.name),
        &serde_json::to_string(&note).unwrap(),
    )
    .unwrap();
    let checks =
        handoff_core::office::health::checks(&workspace_dir(), s.path(), &Config::default(), ISO8601::now_ms())
            .unwrap();
    let row = checks.iter().find(|c| c.key == "backup").unwrap();
    assert!(
        !row.note.contains("超過一天"),
        "最新時間在未來 1 小時，卻同時顯示「{}」和「{}」",
        row.value,
        row.note
    );
}

#[test]
fn receiver_is_warned_when_a_filled_template_is_suspended() {
    let mut s = Site::new();
    fill(&mut s);
    drive_to_phase(&s.e, ID, Phase::Receive, &s.out, "", "");
    // 同一班另一床直接選 C，當作對照組。
    s.act(&s.out, DEMO, "generate", json!({"confirmed":true}));
    drive_to_phase(&s.e, DEMO, Phase::Receive, &s.out, "", "");
    s.save("/admin/governance", PAUSE);
    let all = database::publications(s.path(), None).unwrap();
    assert_eq!(reviews::waiting(&s.db, &all, "template").unwrap(), 2);
    let inc = s.login(Incoming);
    let warning = "承接前請逐項對照來源";
    assert!(s.page(&inc, "/case/DEMO-01").contains(warning));
    assert!(
        s.page(&inc, "/case/EVAL-01").contains(warning),
        "同列 C 停用待查，只有直接選 C 的床顯示承接提醒"
    );
}

#[test]
fn rating_list_does_not_reuse_old_cache_after_committed_refresh_error() {
    let s = Site::new();
    let list = "/admin/api/evaluations";
    let before: Value = serde_json::from_str(&s.page(&s.admin, list)).unwrap();
    assert_eq!(before["records"][ID.as_str()]["revision"], 0);
    // 舊 B 另一床壞掉，預設的 C 仍可儲存，之後重新載入第 1 批時才會失敗。
    s.db.execute(
        "INSERT INTO ratings VALUES('第1批','model','EVAL-02',1,1,?,?)",
        rusqlite::params![ISO8601::now(), b"{".as_slice()],
    )
    .unwrap();
    let saved = s.post(
        &s.admin,
        "/admin/kpi/EVAL-01",
        "revision=0&batch=第1批&attempt=1&scope=template&engine=template&evaluator=QA",
    );
    assert!(String::from_utf8_lossy(saved.body()).contains("已經存好了"));
    assert_eq!(s.events("儲存評分").len(), 1);
    let db_rev: i64 =
        s.db.query_row("SELECT revision FROM ratings WHERE case_id='EVAL-01'", [], |r| r.get(0))
            .unwrap();
    assert_eq!(db_rev, 1);
    // 模擬暫時的讀取故障解除，逐床重讀已成功。
    s.db.execute("DELETE FROM ratings WHERE case_id='EVAL-02'", []).unwrap();
    let one: Value = serde_json::from_str(&s.page(&s.admin, "/admin/api/evaluations/EVAL-01")).unwrap();
    assert_eq!(one["revision"], db_rev);
    let after: Value = serde_json::from_str(&s.page(&s.admin, list)).unwrap();
    assert_eq!(
        after["records"][ID.as_str()]["revision"],
        one["revision"],
        "同一床清單仍回報存檔前的版次"
    );
}

#[test]
fn restored_zero_edition_must_not_silence_a_wrong_finding() {
    let s = Site::new();
    s.act(&s.out, ID, "generate", json!({"confirmed":true}));
    drive_to_phase(&s.e, ID, Phase::Receive, &s.out, "", "");
    let run = case_snapshot(&s.e, ID).details.round.id;
    s.save(
        "/admin/drafts",
        &format!("id={run}&v=1&result=wrong&note=合成複查發現有誤"),
    );
    let standing = |dir: &Path| {
        let db = database::open(dir).unwrap();
        reviews::standing(
            &database::publications(dir, None).unwrap(),
            &reviews::findings(&db).unwrap(),
            &s.e.get_cases_snapshot().1,
        )
        .len()
    };
    assert_eq!(standing(s.path()), 1);
    let mut doc = s.export();
    doc["tables"]["reviews"][0][2] = json!("0");
    let file = s.path().join("損壞複查.json");
    let dest = s.path().join("還原複查");
    fs::write(&file, doc.to_string()).unwrap();
    let res = backup::restore(&file, &dest);
    let count = res.as_ref().ok().map(|_| standing(&dest));
    assert!(
        res.is_err() && !dest.exists(),
        "複查指向不存在的第 0 版，仍還原 {res:?}，錯稿提醒由 1 變 {count:?}"
    );
}

#[test]
fn extra_hidden_flag_cannot_label_manual_a_as_using_c() {
    let s = Site::new();
    s.act(&s.out, ID, "manual", json!({"confirmed":true}));
    assert!(!s.page(&s.out, "/case/EVAL-01").contains("data-source-fill"));
    // 人工 A 的一般文字。只有表單多出 onlyEmpty，沒有按帶入、沒有傳入本床原文。
    let r = s.post(
        &s.out,
        "/case/EVAL-01/action",
        &format!(
            "action=edit&revision={}&onlyEmpty=no&draft=我正在核對報告",
            s.e.get_cases_snapshot().2[ID.idx()]
        ),
    );
    if (400..500).contains(&r.status()) || r.header("Location").is_some_and(|p| p.contains("err=")) {
        return;
    }
    assert_eq!(r.status(), 303);
    let manual = case_snapshot(&s.e, ID);
    assert!(manual.draft.contains("我正在核對報告"));
    // 後續照 tests/common 的 A 流程以一般 edit 送完整合成示例。
    let fx = Workflow::fixtures().fixture(ID);
    let text = Workflow::compile_draft(fx, fx.sources).unwrap();
    s.act(&s.out, ID, "edit", json!({"text":text}));
    drive_to_phase(&s.e, ID, Phase::Receive, &s.out, "", "");
    s.save("/admin/governance", PAUSE);
    let pubs = database::publications(s.path(), None).unwrap();
    assert_eq!(pubs[0].run.engine, "manual");
    let waiting = reviews::waiting(&s.db, &pubs, "template").unwrap();
    assert!(
        manual.details.round.filled.is_empty() && waiting == 0,
        "A 首次只送手打短句就被註記為 {}，發布後 C 待查 {waiting} 份",
        manual.details.round.filled
    );
}

#[test]
fn new_round_at_same_clock_time_does_not_inherit_wrong_finding() {
    let s = Site::new();
    let publish = || {
        s.act(&s.out, ID, "generate", json!({"confirmed":true}));
        drive_to_phase(&s.e, ID, Phase::Receive, &s.out, "", "");
        case_snapshot(&s.e, ID).details.round.id
    };
    let first = publish();
    s.save(
        "/admin/drafts",
        &format!("id={first}&v=1&result=wrong&note=第一輪複查有誤"),
    );
    let reset = json!({"scope":"bed","id":"EVAL-01","mode":"handoff-and-timer","confirm":"EVAL-01",
        "revisions":{"EVAL-01":s.e.get_cases_snapshot().2[ID.idx()]}});
    assert_eq!(
        s.e.handle(&mk_post("/admin/api/reset", &s.admin, reset.to_string().as_bytes()))
            .status(),
        200
    );
    let second = publish();
    assert_ne!(first, second);
    let mut all = database::publications(s.path(), None).unwrap();
    let found = reviews::findings(&s.db).unwrap();
    let cases = s.e.get_cases_snapshot().1;
    // 只在傳給 standing 的合成紀錄中模擬校時後兩輪同毫秒。兩筆起草編號、版次、複查歸屬都保持原值。
    all.iter_mut().find(|p| p.run.id == first).unwrap().at = cases[ID.idx()].versions[0].at.to_string();
    let alerts = reviews::standing(&all, &found, &cases);
    assert!(
        alerts.is_empty(),
        "新輪次沒有錯稿判定，卻命中舊輪次 {} 筆",
        alerts.len()
    );
}
