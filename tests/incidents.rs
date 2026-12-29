//! 透過工作站的表單測事故流程。每個測試都在自己的合成資料庫裡做。
mod common;

use common::{drive_to_phase, login_cookie, mk_form, mk_get, new_engine, TempDir};
use handoff_core::{
    backup, clinical, database,
    engine::{url_encode, HttpResponse, ServerEngine},
    office::{audit, backups, incidents},
    CaseId, Phase, Portal, Role, ISO8601,
};
use serde_json::Value;
use std::fs;

const PATH: &str = "/admin/incidents";
const HOME: &str = "/admin/dashboard";
const NEW: &str = "op=create&kind=draft&level=2&bed=EVAL-01&body=發布稿少了追蹤時間&action=已通知當班主管";
const STOP: &str = "op=create&kind=system&level=1&body=電腦無法開機交班&action=已改紙本交班";
const UPDATE: &str = "op=update&no=1&steps=0&note=已核實接班者收到更正";
const CHECK: &str = "op=check&no=1&steps=2&note=抽查十份都已填妥";

fn close(steps: usize) -> String {
    format!(
        "op=close&no=1&steps={steps}&cause=交班前未核對時間&fix=交班前逐欄比對&owner=值班主管&due={}",
        clinical::taipei_date(ISO8601::now_ms())
    )
}
struct Site {
    e: Box<ServerEngine>,
    admin: String,
    db: rusqlite::Connection,
    dir: TempDir,
}
fn text(r: &HttpResponse) -> &str {
    std::str::from_utf8(r.body()).unwrap()
}
impl Site {
    fn new() -> Self {
        let dir = TempDir::new("incidents");
        let e = Box::new(new_engine(&dir, None, None));
        let admin = login_cookie(&e, Role::Admin, Portal::Back);
        let db = database::open(dir.path()).unwrap();
        Self { e, admin, db, dir }
    }
    fn page(&self, url: &str) -> String {
        let r = self.e.handle(&mk_get(url, &self.admin, ""));
        assert_eq!(r.status(), 200, "{url}");
        text(&r).to_owned()
    }
    #[track_caller]
    fn send(&self, form: &str, expected: u16) -> String {
        let r = self.e.handle(&mk_form(PATH, &self.admin, form.as_bytes()));
        let html = text(&r);
        let msg = html.split_once("role=\"alert\"").map_or(html, |p| p.1);
        assert_eq!(r.status(), expected, "{form} {}", msg.chars().take(140).collect::<String>());
        if expected == 303 {
            let to = r.header("Location").unwrap();
            assert!(to.starts_with(PATH) && !to.contains("err="));
            to.to_owned()
        } else {
            html.to_owned()
        }
    }
    fn list(&self) -> Vec<incidents::Incident> {
        incidents::list(&self.db).unwrap()
    }
    fn events(&self) -> Vec<audit::Entry> {
        let (_, mut events) = audit::search(&self.db, &audit::Filter { target: "事故 1".into(), ..Default::default() }, -1, 0).unwrap();
        events.reverse();
        events
    }
}

#[test]
fn register_update_close_and_check_today_with_audit() {
    let s = Site::new();
    assert!(s.send(NEW, 303).ends_with("#i1"));
    let page = s.page(PATH);
    assert!(page.contains("到版本治理停用") && page.contains("/admin/case/EVAL-01"));
    assert!(page.contains("其中 2 級以上</span><b>1"));
    let i = &s.list()[0];
    assert_eq!(i.at, i.happened);
    assert_eq!(i.state, "open");
    s.send(UPDATE, 303);
    s.send(&close(1), 303);
    assert!(!s.page(PATH).contains("data-incident=\"1\""));
    let closed = s.page("/admin/incidents?tab=closed");
    for word in ["已核實接班者收到更正", "交班前未核對時間", "交班前逐欄比對", "值班主管", "改善檢視到期</span><b>1"]
    {
        assert!(closed.contains(word), "{word}");
    }
    assert!(!closed.contains("到版本治理停用"));
    assert!(s.page(HOME).contains("/admin/incidents?tab=closed#i1"));
    s.send(CHECK, 303);
    let i = &s.list()[0];
    assert_eq!(i.state, "checked");
    assert_eq!(i.steps.len(), 3);
    assert!(s.page("/admin/incidents?tab=checked").contains("抽查十份都已填妥"));
    assert!(!s.page(HOME).contains("改善檢視到期"));
    let events = s.events();
    assert_eq!(events.iter().map(|r| r.action.as_str()).collect::<Vec<_>>(), ["登錄事故", "更新事故", "結案事故", "檢視事故改善"]);
    for r in events {
        assert_eq!(r.kind, "quality");
        assert_eq!(r.detail, "稿件有錯，已經發布　2 級　中度");
        assert_eq!(r.actor, "ward.admin");
        assert_eq!(r.outcome, "ok");
    }
    assert!(audit::verify(&s.db).unwrap().broken.is_none());
    s.send(&CHECK.replace("steps=2", "steps=3"), 422);
    s.send(NEW, 303);
    assert_eq!(s.list().len(), 2);
}

#[test]
fn downtime_is_cumulative_and_requires_every_bed() {
    let s = Site::new();
    s.send(STOP, 303);
    let page = s.page(PATH);
    assert_eq!(page.matches("type=\"checkbox\"").count(), 13);
    assert!(!page.contains("name=\"cause\""));
    assert!(s.page(HOME).contains("停機補登還有 13 床沒核對"));
    s.send("op=beds&no=1&steps=0", 422);
    s.send("op=beds&no=1&steps=0&EVAL-99=yes", 400);
    s.send("op=beds&no=1&steps=0&EVAL-01=no", 422);
    s.send("op=beds&no=1&steps=0&EVAL-01=yes&EVAL-01=yes", 400);
    s.send("op=beds&no=1&steps=0&EVAL-01=yes&DEMO-01=yes", 303);
    let page = s.page(PATH);
    assert_eq!(page.matches("checked disabled").count(), 2);
    assert!(s.page(HOME).contains("停機補登還有 11 床沒核對"));
    s.send("op=beds&no=1&steps=1&EVAL-01=yes", 422);
    let missed = s.send("op=beds&no=1&steps=0&EVAL-02=yes", 409);
    assert!(missed.contains("name=\"EVAL-02\" value=\"yes\" checked"));
    let mut rest = "op=beds&no=1&steps=1".to_owned();
    for id in CaseId::ALL.into_iter().filter(|id| !matches!(id, CaseId::Demo01 | CaseId::Eval01 | CaseId::Eval10)) {
        rest.push_str(&format!("&{}=yes", id.as_str()));
    }
    s.send(&rest, 303);
    assert_eq!(s.list()[0].remaining(), 1);
    assert!(s.send(&close(2), 422).contains("還有 1 床"));
    s.send("op=beds&no=1&steps=2&EVAL-10=yes", 303);
    assert!(s.page(PATH).contains("name=\"cause\""));
    let i = &s.list()[0];
    assert_eq!(i.beds.len(), 13);
    assert_eq!(i.steps.len(), 3);
    assert!(i.steps[0].note.contains("11") && i.steps[0].note.contains("2／13"));
    assert!(i.steps[2].note.contains("13／13"));
    assert_eq!(s.events().iter().filter(|r| r.action == "核對停機補登" && r.outcome == "ok").count(), 3);
    s.send(&close(3), 303);
    assert_eq!(s.list()[0].state, "closed");
}

#[test]
fn required_fields_limits_names_phones_time_duplicates_and_state() {
    let s = Site::new();
    for form in [
        NEW.replace("draft", ""),
        NEW.replace("draft", "bad"),
        NEW.replace("level=2", "level="),
        NEW.replace("level=2", "level=4"),
        NEW.replace("EVAL-01", ""),
        NEW.replace("draft", "missed").replace("EVAL-01", ""),
        NEW.replace("發布稿少了追蹤時間", "字數不夠"),
        NEW.replace("發布稿少了追蹤時間", &"字".repeat(601)),
        NEW.replace("已通知當班主管", "已通知"),
        NEW.replace("已通知當班主管", &"字".repeat(401)),
        NEW.replace("已通知當班主管", "已經通知王先生"),
        NEW.replace("發布稿少了追蹤時間", "請打電話0912345678"),
        format!("{NEW}&date=2026-02-30&time=01:05"),
        format!("{NEW}&time=12:00"),
        format!("{NEW}&date=2000-01-02"),
        format!("{NEW}&date=2099-01-02&time=08:45"),
    ] {
        assert!(s.send(&form, 422).contains("role=\"alert\""));
    }
    s.send(&NEW.replace("EVAL-01", "EVAL-20"), 400);
    s.send(&format!("{NEW}&level=2"), 400);
    assert!(s.list().is_empty());
    s.send(NEW, 303);
    assert!(s.send(&NEW.replace("level=2", "level=1"), 409).contains("發布稿少了追蹤時間"));
    s.send(&NEW.replace("EVAL-01", "EVAL-02"), 303);
    s.send(&NEW.replace("draft", "missed"), 303);
    s.send("op=beds&no=1&steps=0&EVAL-02=yes", 422);
    s.send("op=check&no=1&steps=0&note=還沒結案", 422);
    for value in ["", "不足", "請打0912345678", &"字".repeat(401)] {
        s.send(&format!("op=update&no=1&steps=0&note={value}"), 422);
    }
    for (key, value) in [
        ("cause", ""),
        ("cause", "很短"),
        ("fix", "無"),
        ("fix", "請找陳小姐"),
        ("cause", &"字".repeat(401)),
        ("fix", &"字".repeat(401)),
        ("owner", "王大明"),
        ("owner", "林護理師"),
        ("owner", "0912345678"),
        ("owner", "23456789"),
        ("owner", "甲"),
        ("owner", &"字".repeat(41)),
        ("due", "2020-01-01"),
        ("due", "2099-02-30"),
        ("due", ""),
    ] {
        let prefix = format!("{key}=");
        let form = close(0)
            .split('&')
            .map(|f| if f.starts_with(&prefix) { format!("{prefix}{value}") } else { f.into() })
            .collect::<Vec<_>>()
            .join("&");
        s.send(&form, 422);
    }
    s.send(&close(0).replace("值班主管", "RN-01"), 303);
    for value in ["", "很短", "請找林醫師", &"字".repeat(401)] {
        s.send(&format!("op=check&no=1&steps=1&note={value}"), 422);
    }
    assert_eq!(s.list().last().unwrap().steps.len(), 1);
}

#[test]
fn stale_forms_keep_text_even_after_a_tab_change() {
    let s = Site::new();
    s.send(NEW, 303);
    s.send(UPDATE, 303);
    let old = s.send("op=update&no=1&steps=0&note=尚未存的<說明>", 409);
    assert!(old.contains("尚未存的&lt;說明&gt;</textarea>") && old.contains("name=\"steps\" value=\"1\""));
    assert!(s.send(&close(0), 409).contains("交班前逐欄比對</textarea>"));
    s.send(&close(1), 303);
    let lost = s.send("op=update&no=1&steps=1&note=視窗二的說明", 409);
    assert!(lost.contains("還沒存的內容") && lost.contains("視窗二的說明"));
    assert!(!lost.contains("視窗二的說明</textarea>"));
    s.send(CHECK, 303);
    assert!(s.send("op=check&no=1&steps=2&note=另一次檢視說明", 409).contains("另一次檢視說明"));
    assert_eq!(s.list()[0].steps.len(), 3);
}

#[test]
fn menu_dashboard_and_ninety_day_summary_are_admin_only() {
    let s = Site::new();
    let monitor = login_cookie(&s.e, Role::System, Portal::Back);
    assert_eq!(s.e.handle(&mk_get(PATH, &monitor, "")).status(), 403);
    assert_eq!(s.e.handle(&mk_form(PATH, &monitor, NEW.as_bytes())).status(), 403);
    assert!(s.list().is_empty());
    s.send(STOP, 303);
    let badge = |page: String| page.split_once("data-nav=\"incidents\"").unwrap().1.split("</a>").next().unwrap().to_owned();
    assert!(badge(s.page(HOME)).contains("data-level=\"warn\">1"));
    s.send(NEW, 303);
    s.send(&format!("{}&date=2001-01-01&time=08:45", NEW.replace("level=2", "level=3").replace("EVAL-01", "EVAL-02")), 303);
    let page = s.page(PATH);
    assert!(badge(page.clone()).contains("data-level=\"down\"><i aria-hidden=\"true\">!</i>3"));
    let summary = page.split_once("id=\"recent\"").unwrap().1.split("</section>").next().unwrap();
    assert!(summary.contains("2 級　中度") && !summary.contains("3 級　重度"));
    assert!(page.contains("2001-01-01 08:45"));
    for n in 4..=12 {
        s.send(&format!("{STOP}{n}").replace("無法開機", &format!("第{n}次停機")), 303);
    }
    let home = s.page(HOME);
    assert_eq!(home.matches("href=\"/admin/incidents#i").count(), 12);
    assert!(home.find("/admin/incidents#i2\"").unwrap() < home.find("/admin/incidents#i1\"").unwrap());
    for url in [HOME, "/admin/audit.csv"] {
        let r = s.e.handle(&mk_get(url, &monitor, ""));
        assert_eq!(r.status(), 200);
        assert!(!text(&r).contains("/admin/incidents") && !text(&r).contains("發布稿少了追蹤時間"));
    }
}

#[test]
fn level_zero_model_case_and_future_review() {
    let s = Site::new();
    let body = "字".repeat(600);
    let action = "處".repeat(400);
    s.send(&format!("op=create&kind=model&level=0&body={body}&action={action}"), 303);
    let page = s.page(PATH);
    assert!(page.contains("到版本治理停用") && page.contains("0 級　無潛在危害"));
    assert!(s.page(HOME).contains("/admin/incidents#i1"));
    let later = clinical::taipei_date(ISO8601::now_ms() + 86_400_000);
    s.send(&format!("op=close&no=1&steps=0&cause=規則判斷不全&fix=補上檢查項目&owner=教學管理者&due={later}"), 303);
    assert!(!s.page(HOME).contains("/admin/incidents?tab=closed#i1"));
    assert!(s.page("/admin/incidents?tab=closed").contains("改善檢視到期</span><b>0"));
    s.send("op=create&kind=privacy&level=3&body=畫面顯示多餘資料&action=已關閉畫面", 303);
    assert_eq!(s.list()[0].kind, "privacy");
}

#[test]
fn ticket_and_wrong_review_prefill_the_registered_bed_and_edition() {
    let s = Site::new();
    let out = login_cookie(&s.e, Role::Outgoing, Portal::Front);
    drive_to_phase(&s.e, CaseId::Eval01, Phase::Receive, &out, "", "");
    let p = database::publications(s.dir.path(), None).unwrap().remove(0);
    let run = url_encode(&p.run.id);
    let report = "kind=draft&bed=EVAL-01&body=回報內容需要核對";
    assert_eq!(s.e.handle(&mk_form("/report", &out, report.as_bytes())).status(), 303);
    let ticket = s.page("/admin/tickets");
    assert!(ticket.contains("/admin/incidents?ticket=1#new") && ticket.contains("登錄成事故"));
    let prefill = s.page("/admin/incidents?ticket=1");
    for word in ["value=\"draft\" selected", "value=\"EVAL-01\" selected", "回報內容需要核對</textarea>", "name=\"ticket\" value=\"1\""]
    {
        assert!(prefill.contains(word), "{word}");
    }
    let draft = format!("/admin/drafts?id={run}&v=1");
    assert!(!s.page(&draft).contains("登錄成事故"));
    let review = format!("id={run}&v=1&result=wrong&note=這一版少了處置時間");
    assert_eq!(s.e.handle(&mk_form("/admin/drafts", &s.admin, review.as_bytes())).status(), 303);
    assert!(s.page(&draft).contains(&format!("/admin/incidents?run={run}&amp;v=1#new")));
    let prefill = s.page(&format!("{PATH}?run={run}&v=1"));
    assert!(prefill.contains("第 1 版複查判定有錯</textarea>") && prefill.contains("value=\"EVAL-01\" selected"));
    // 回報與複查都指向第一版。另一視窗撤回後重發，不可改記到第二版。
    assert_eq!(common::post_action(&s.e, &out, CaseId::Eval01, "recall", r#"{"text":"需要再查時間"}"#).status(), 200);
    for key in handoff_core::ReviewKey::ALL {
        let check = serde_json::json!({"key": key.as_str(), "checked":true});
        assert_eq!(common::post_action(&s.e, &out, CaseId::Eval01, "check", &check.to_string()).status(), 200);
    }
    let approve = r#"{"staffId":"RN-D01","reviewNote":"保留 已重新核對來源及報告進度"}"#;
    assert_eq!(common::post_action(&s.e, &out, CaseId::Eval01, "approve", approve).status(), 200);
    assert_eq!(common::case_snapshot(&s.e, CaseId::Eval01).versions.len(), 2);
    s.send(&format!("{NEW}&opened=1"), 409);
    s.send(&format!("{NEW}&ticket=1"), 303);
    s.send(&format!("{}&run={run}&v=1", NEW.replace("發布稿少了追蹤時間", "第 1 版複查判定有錯")), 303);
    assert!(s.list().iter().all(|i| i.edition == "1" && i.engine == "manual"));
    assert!(s.page(PATH).contains(&format!("/admin/drafts?id={run}&amp;v=1")));
    let done = "no=1&steps=0&state=closed&note=已經處理完成";
    assert_eq!(s.e.handle(&mk_form("/admin/tickets", &s.admin, done.as_bytes())).status(), 303);
    assert!(!s.page("/admin/tickets?closed=1").contains("登錄成事故"));
}

#[test]
fn failed_audit_rolls_back_create_and_progress() {
    let s = Site::new();
    s.db.execute_batch(
        "CREATE TRIGGER stop_audit BEFORE INSERT ON audit WHEN NEW.kind='quality' AND NEW.outcome='ok'
        BEGIN SELECT RAISE(ABORT,'test'); END;",
    )
    .unwrap();
    s.send(NEW, 500);
    assert!(s.list().is_empty());
    s.db.execute_batch("DROP TRIGGER stop_audit").unwrap();
    s.send(NEW, 303);
    s.db.execute_batch(
        "CREATE TRIGGER stop_audit BEFORE INSERT ON audit WHEN NEW.action='更新事故' AND NEW.outcome='ok'
        BEGIN SELECT RAISE(ABORT,'test'); END;",
    )
    .unwrap();
    s.send(UPDATE, 500);
    assert!(s.list()[0].steps.is_empty());
    assert!(audit::verify(&s.db).unwrap().broken.is_none());
}

#[test]
fn backup_trial_restore_and_invalid_rows() {
    let s = Site::new();
    let dir = s.dir.path();
    let input = dir.join("copy.json");
    let mut old: Value = serde_json::from_slice(&backup::export(dir).unwrap()).unwrap();
    old["tables"].as_object_mut().unwrap().remove("incidents");
    fs::write(&input, old.to_string()).unwrap();
    let before = dir.join("before");
    backup::restore(&input, &before).unwrap();
    assert!(incidents::list(&database::open(&before).unwrap()).unwrap().is_empty());
    s.send(NEW, 303);
    s.send(UPDATE, 303);
    s.send(&close(1), 303);
    s.send(CHECK, 303);
    s.send(STOP, 303);
    s.send("op=beds&no=2&steps=0&DEMO-01=yes&EVAL-03=yes", 303);
    let original = s.list();
    let name = backups::create(dir, false, Some(Role::Admin), "").unwrap();
    let trial = format!("op=verify&name={}", url_encode(&name));
    assert_eq!(s.e.handle(&mk_form("/admin/data", &s.admin, trial.as_bytes())).status(), 303);
    assert!(backups::list(dir).unwrap().iter().any(|i| i.name == name && i.note.result == "ok"));
    assert_eq!(s.list(), original);
    let path = backups::folder(dir).join(&name);
    let restored = dir.join("restored");
    backup::restore(&path, &restored).unwrap();
    let db = database::open(&restored).unwrap();
    assert_eq!(incidents::list(&db).unwrap(), original);
    assert!(audit::verify(&db).unwrap().broken.is_none());
    let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let rejected = dir.join("rejected");
    for (column, bad) in
        [(13, "["), (13, "{}"), (13, "[{}]"), (13, "[]"), (3, "oops"), (4, "4"), (11, "done"), (12, "EVAL-99"), (12, "DEMO-01,DEMO-01")]
    {
        let mut broken = saved.clone();
        broken["tables"]["incidents"][1][column] = bad.into();
        fs::write(&input, broken.to_string()).unwrap();
        assert_eq!(backup::restore(&input, &rejected).unwrap_err().status, 422);
        assert!(!rejected.exists());
        if bad == "[" {
            let copy = "交班備份_歷程損壞.json";
            fs::copy(&input, backups::folder(dir).join(copy)).unwrap();
            assert!(backups::verify(dir, copy, Role::Admin, "").is_err());
        }
    }
    let mut missing = saved;
    missing["tables"].as_object_mut().unwrap().remove("incidents");
    fs::write(&input, missing.to_string()).unwrap();
    assert!(backup::restore(&input, &rejected).is_err());
    assert!(!rejected.exists());
    assert_eq!(s.list(), original);
}
