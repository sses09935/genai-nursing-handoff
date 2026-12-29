//! Reproduce the cross-version tracking case with the built-in teaching ward.
mod common;
use common::{
    case_snapshot, drive_to_phase, login_cookie, mk_form, mk_post, new_engine, post_action, TempDir,
};
use handoff_core::{
    backup,
    clinical::{self, deadline_ms, latest, task_owner, Progress},
    engine::{url_encode, ServerEngine},
    render::{self, triage},
    CaseId, Phase, Portal, Role, ISO8601,
};
use serde_json::json;

const ID: CaseId = CaseId::Demo01;
const TASK: &str = "DEMO-01-T1";

#[test]
fn deadlines_use_taiwan_civil_time_with_date_and_keep_legacy_snapshot_bytes() {
    let raw = r#"{"state":"waiting","due":"00:20","owner":"小夜班責任護理師","note":"待查","at":"2026-12-31T15:57:00.000Z","shift":"小夜班"}"#;
    let mut p: Progress = serde_json::from_str(raw).unwrap();
    assert_eq!(serde_json::to_string(&p).unwrap(), raw);
    assert!(!p.overdue(i64::MAX));
    assert!(p.schedule().contains("日期待確認"));
    for invalid in [
        "2026-02-29",
        "2028-02-30",
        "0000-01-01",
        "12/31",
        "2027-13-01",
    ] {
        assert_eq!(deadline_ms(invalid, "05:15"), None);
    }
    assert!(deadline_ms("2028-02-29", "05:15").is_some());
    assert_eq!(deadline_ms("2028-02-29", "24:00"), None);
    let midnight = ISO8601::parse_any_ms("2026-12-31T16:00:00Z").unwrap();
    assert_eq!(clinical::taipei_date(midnight - 1), "2026-12-31");
    assert_eq!(clinical::taipei_date(midnight), "2027-01-01");
    p.due_date = "2027-01-01".into();
    let due = midnight + 20 * 60_000;
    assert_eq!(deadline_ms(&p.due_date, &p.due), Some(due));
    assert!(!p.overdue(due));
    assert!(p.overdue(due + 1));
    p.state = "done".into();
    assert!(!p.overdue(due + 1));
}

fn csv(e: &ServerEngine, filter: &str) -> String {
    let qs = [
        ("filter".to_string(), filter.to_string()),
        ("q".to_string(), ID.as_str().to_string()),
    ];
    String::from_utf8(triage::export(&e.get_cases_snapshot().1, 1, &qs).unwrap()).unwrap()
}

#[test]
fn legacy_clock_not_misdated_and_progress_form_anchors_deadline() {
    let dir = TempDir::new("w16-existing");
    let e = new_engine(&dir, None, None);
    let out = login_cookie(&e, Role::Outgoing, Portal::Front);
    let inc = login_cookie(&e, Role::Incoming, Portal::Front);
    let ex = login_cookie(&e, Role::Executor, Portal::Front);
    drive_to_phase(&e, ID, Phase::Tasks, &out, &inc, &ex);
    let old =
        json!({"id":TASK,"key":"waiting","shift":"小夜班","due":"00:15","result":"合成追蹤備註"});
    assert_eq!(
        post_action(&e, &ex, ID, "track", &old.to_string()).status(),
        200
    );
    assert_tracked(&e, Phase::Tasks, "小夜班責任護理師", false);
    let page = render::case_page(
        Portal::Front,
        Role::Executor,
        ID,
        &case_snapshot(&e, ID),
        1,
        1,
        None,
        None,
    );
    assert!(page.contains("日期待確認"));
    assert!(page.contains(r#"name="dueDate" type="date" value="""#));
    let rev = e.get_cases_snapshot().2[ID.idx()];
    let body = format!("revision={rev}&action=track&tid={TASK}&key=followup&result={}&shift={}&backupShift={}&dueDate=2020-12-31&due=23%3A45",
        url_encode("補登追蹤期限"),url_encode("小夜班"),url_encode("值班護理主管"));
    let response = e.handle(&mk_form("/case/DEMO-01/action", &ex, body.as_bytes()));
    assert_eq!(response.status(), 303);
    assert!(response.header("Location").unwrap().contains("msg="));
    let cs = case_snapshot(&e, ID);
    let steps = &cs.details.tracks[TASK];
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0].due_date, "");
    assert_eq!(steps[1].due_date, "2020-12-31");
    assert_eq!(steps[1].due, "23:45");
    assert_eq!(steps[1].backup_shift, "值班護理主管");
    assert_tracked(&e, Phase::Tasks, "小夜班責任護理師", true);
    let cases = e.get_cases_snapshot().1;
    assert!(triage::summary(&cases).contains("追蹤逾時 1 床"));
    assert!(
        render::tasks_page(Role::Incoming, &cases, 1, Some("overdue")).contains("2020-12-31 23:45")
    );
    e.stop();
}

fn assert_tracked(e: &ServerEngine, phase: Phase, owner: &str, overdue: bool) {
    let states = e.get_cases_snapshot().1;
    let cs = &states[ID.idx()];
    assert_eq!(cs.phase, phase);
    assert_eq!(
        cs.tasks.iter().filter(|t| clinical::ongoing(cs, t)).count(),
        1
    );
    assert_eq!(task_owner(cs, &cs.tasks[0]), owner);
    let export = csv(e, "tasks");
    assert_eq!(export.lines().count(), 2);
    let fields = export
        .lines()
        .nth(1)
        .unwrap()
        .split(',')
        .collect::<Vec<_>>();
    assert_eq!(fields.len(), 11);
    assert_eq!(fields[7], "1");
    assert!(!export.contains("合成追蹤備註"));
    assert_eq!(csv(e, "overdue").lines().count(), 1 + usize::from(overdue));
    let html = render::tasks_page(Role::Executor, &states, 1, Some("mine"));
    assert!(html.contains(TASK));
    if matches!(phase, Phase::Review | Phase::Receive) {
        assert!(html.contains("跨版追蹤中"));
    }
    let admin = triage::page(&states, 1, &[("filter".into(), "tasks".into())]).unwrap();
    assert!(admin.contains(TASK));
    assert!(admin.contains(owner));
    assert!(!admin.contains("合成追蹤備註"));
    assert_eq!(admin.contains(r#"data-triage-state="overdue""#), overdue);
}

#[test]
fn pending_transfer_survives_reopen_publish_restore_reaccept_and_second_transfer() {
    let dir = TempDir::new("w16-task");
    let e = new_engine(&dir, None, None);
    let out = login_cookie(&e, Role::Outgoing, Portal::Front);
    let inc = login_cookie(&e, Role::Incoming, Portal::Front);
    let ex = login_cookie(&e, Role::Executor, Portal::Front);
    let admin = login_cookie(&e, Role::Admin, Portal::Back);
    drive_to_phase(&e, ID, Phase::Receive, &out, &inc, &ex);
    assert_eq!(csv(&e, "tasks").lines().count(), 1);

    let accept = json!({"staffId":Role::Incoming.staff_id().unwrap()}).to_string();
    let receive = json!({"id":TASK,"key":"received","result":"已核對期限及責任"}).to_string();
    let handoff = |shift: &str, backup: &str, date: &str| {
        json!({"id":TASK, "key":"transfer", "shift":shift, "backupShift":backup,
               "dueDate":date,"due":"00:20","result":"合成追蹤備註"})
        .to_string()
    };
    assert_eq!(post_action(&e, &inc, ID, "read", "{}").status(), 200);
    assert_eq!(post_action(&e, &inc, ID, "accept", &accept).status(), 200);
    assert_tracked(&e, Phase::Tasks, "小夜班責任護理師", false);
    let page = render::case_page(
        Portal::Front,
        Role::Executor,
        ID,
        &case_snapshot(&e, ID),
        7,
        8,
        None,
        None,
    );
    for tag in [
        r#"name="dueDate""#,
        r#"name="backupShift""#,
        r#"name="due""#,
    ] {
        assert!(page.contains(tag));
    }

    for (shift, backup, date) in [
        ("大夜班", "大夜班", "2027-01-01"),
        ("大夜班", "小夜班", "2027-01-01"),
        ("大夜班", "白班", "2027-02-29"),
        ("大夜班", "未知", "2027-01-01"),
        ("大夜班", "", "2027-01-01"),
    ] {
        assert_eq!(
            post_action(&e, &ex, ID, "track", &handoff(shift, backup, date)).status(),
            422
        );
    }
    assert_eq!(
        post_action(
            &e,
            &ex,
            ID,
            "track",
            &handoff("大夜班", "白班", "2020-01-01")
        )
        .status(),
        200
    );
    assert_tracked(&e, Phase::Tasks, "小夜班責任護理師", true);
    let cmd = json!({"id":ID.as_str(),"action":"updateSource","revision":e.get_cases_snapshot().2[ID.idx()],"payload":{}});
    let r = e.handle(&mk_post(
        "/admin/api/action",
        &admin,
        cmd.to_string().as_bytes(),
    ));
    assert_eq!(r.status(), 200);
    assert_tracked(&e, Phase::Review, "小夜班責任護理師", true);

    // Reconcile the same outstanding task after restoring into a new workspace.
    let copy = TempDir::new("w16-restore");
    let file = copy.path().join("w16.json");
    std::fs::write(&file, backup::export(dir.path()).unwrap()).unwrap();
    let target = TempDir(copy.path().join("restored"));
    backup::restore(&file, target.path()).unwrap();
    let snapshot = case_snapshot(&e, ID);
    e.stop();
    let e = new_engine(&target, None, None);
    assert_eq!(case_snapshot(&e, ID), snapshot);
    let out = login_cookie(&e, Role::Outgoing, Portal::Front);
    let inc = login_cookie(&e, Role::Incoming, Portal::Front);
    let ex = login_cookie(&e, Role::Executor, Portal::Front);
    assert_tracked(&e, Phase::Review, "小夜班責任護理師", true);
    drive_to_phase(&e, ID, Phase::Receive, &out, &inc, &ex);
    assert_tracked(&e, Phase::Receive, "小夜班責任護理師", true);
    assert_eq!(post_action(&e, &inc, ID, "read", "{}").status(), 200);
    assert_eq!(post_action(&e, &inc, ID, "accept", &accept).status(), 200);
    assert_tracked(&e, Phase::Tasks, "小夜班責任護理師", true);

    assert_eq!(
        post_action(&e, &inc, ID, "receiveTask", &receive).status(),
        200
    );
    assert_tracked(&e, Phase::Tasks, "大夜班責任護理師", true);
    let legacy =
        json!({"id":TASK,"key":"waiting","shift":"大夜班","due":"00:30","result":"已核對待查"})
            .to_string();
    assert_eq!(post_action(&e, &ex, ID, "track", &legacy).status(), 422);
    assert_eq!(
        post_action(
            &e,
            &ex,
            ID,
            "track",
            &handoff("白班", "值班護理主管", "2099-02-01")
        )
        .status(),
        200
    );
    assert_tracked(&e, Phase::Tasks, "大夜班責任護理師", false);
    assert_eq!(
        post_action(&e, &inc, ID, "receiveTask", &receive).status(),
        200
    );
    assert_tracked(&e, Phase::Tasks, "白班責任護理師", false);
    let cs = case_snapshot(&e, ID);
    let track = latest(&cs, &cs.tasks[0]).unwrap();
    assert_eq!(track.due_date, "2099-02-01");
    assert_eq!(track.backup_shift, "值班護理主管");
    assert_eq!(cs.details.tracks[TASK].len(), 4);
    let complete =
        json!({"id":TASK,"result":"人工追蹤已完成，已核對回傳紀錄及補登內容"}).to_string();
    assert_eq!(
        post_action(&e, &ex, ID, "complete", &complete).status(),
        200
    );
    assert_eq!(
        post_action(&e, &ex, ID, "complete", &complete).status(),
        422
    );
    assert_eq!(csv(&e, "tasks").lines().count(), 1);
    assert_eq!(csv(&e, "overdue").lines().count(), 1);
    assert_eq!(csv(&e, "done").lines().count(), 2);
    e.stop();
}

/// 斷線重連時先收到目前版次，畫面才知道要重新載入。
#[test]
fn a_page_that_reconnects_learns_the_current_version() {
    let dir = TempDir::new("stream-version");
    let e = new_engine(&dir, None, None);
    let out = login_cookie(&e, Role::Outgoing, Portal::Front);
    let open = || String::from_utf8(e.handle(&common::mk_get("/api/events", &out, "")).body().to_vec()).unwrap();
    let before = e.get_state_version();
    assert!(open().ends_with(&format!("data: {before}\n\n")));
    assert_eq!(post_action(&e, &out, ID, "generate", r#"{"confirmed":true}"#).status(), 200);
    assert!(e.get_state_version() > before);
    assert!(open().ends_with(&format!("data: {}\n\n", e.get_state_version())));
}

/// 另一床正在用模型時，後按的這一床維持原狀，不會被轉成人工，等一下可以再按一次。
#[test]
fn a_bed_that_finds_the_model_busy_can_be_tried_again() {
    use std::sync::{atomic::{AtomicBool, Ordering}, Arc};
    let dir = TempDir::new("model-busy");
    let busy = Arc::new(AtomicBool::new(true));
    let (gate, plain) = (Arc::clone(&busy), common::instant_draft_gen());
    let gen: handoff_core::engine::DraftGenerator = Arc::new(move |fx, cs, tok| {
        let mut out = plain(fx, cs, tok);
        if gate.load(Ordering::Acquire) {
            out.draft = String::new();
            out.engine = "rust-model-fallback".into();
            out.reason = Some("另一床正在起草，請稍後重試".into());
        }
        out
    });
    let e = new_engine(&dir, Some(gen), None);
    let out = login_cookie(&e, Role::Outgoing, Portal::Front);
    let press = || post_action(&e, &out, ID, "generate", r#"{"confirmed":true}"#);
    let rev = e.get_cases_snapshot().2[ID.idx()];
    let told = press();
    assert_eq!(told.status(), 409);
    assert!(String::from_utf8_lossy(told.body()).contains("這一床沒有改變"));
    let now = e.get_cases_snapshot();
    assert_eq!((now.1[ID.idx()].phase, now.1[ID.idx()].manual, now.2[ID.idx()]), (Phase::Prepare, false, rev));
    busy.store(false, Ordering::Release);
    assert_eq!(press().status(), 200);
    assert_eq!(e.get_cases_snapshot().1[ID.idx()].phase, Phase::Review);
}
