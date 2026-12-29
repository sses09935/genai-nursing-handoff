//! 第五輪獨立審查。沿用第四輪建立隔離工作站、表單及模擬故障的方法。
mod common;
use common::{
    case_snapshot, drive_to_phase, login_cookie, mk_form, mk_get, post_action, workspace_dir,
    TempDir,
};
use handoff_core::{
    backup, database,
    engine::{url_encode, HttpResponse, ServerEngine},
    generation,
    office::{backups, config::Config, reviews},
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
        let tmp = TempDir::new(
            Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join("round5")
                .to_str()
                .unwrap(),
        );
        let dir = tmp.path().join("station");
        setup(&dir);
        let e = Box::new(ServerEngine::new(
            workspace_dir(),
            &dir,
            18764,
            None,
            None,
            None,
        ));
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
        assert_eq!(
            r.status(),
            200,
            "{op} {}",
            String::from_utf8_lossy(r.body())
        );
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

fn nested(cell: &mut Value, change: impl FnOnce(&mut Value)) {
    let mut v: Value = serde_json::from_str(cell.as_str().unwrap()).unwrap();
    change(&mut v);
    *cell = Value::String(v.to_string());
}

const Q: &str = "影像報告是誰負責追蹤？";
const A: &str = "已再次核對，改由小夜班查詢並記錄。";
const QID: &str = "DEMO-01-Q1";
const TASKS: &str = "/tasks";

fn fill(s: &mut Site) {
    // 無模型的目錄，從轉人工畫面的實際表單取回五欄。
    s.e.site_dir = s.e.data_dir.clone();
    s.act(&s.out, ID, "model", json!({"confirmed":true}));
    fill_empty(s);
}
fn fill_empty(s: &Site) {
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
fn verify(s: &Site, name: &str) -> HttpResponse {
    s.post(
        &s.admin,
        "/admin/data",
        &format!("op=verify&name={}", url_encode(name)),
    )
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

fn prep(s: &Site) {
    for k in ReviewKey::ALL {
        s.act(
            &s.out,
            ID,
            "check",
            json!({"key":k.as_str(),"checked":true}),
        );
    }
}
fn publish(s: &Site, who: &str) -> HttpResponse {
    post_action(&s.e, who, ID, "approve", r#"{"staffId":"RN-D01"}"#)
}

fn question(s: &Site, answer: &str) -> String {
    let inc = s.login(Incoming);
    s.act(&s.out, DEMO, "generate", json!({"confirmed":true}));
    drive_to_phase(&s.e, DEMO, Phase::Receive, &s.out, &inc, "");
    s.act(&inc, DEMO, "read", json!({}));
    s.act(&inc, DEMO, "ask", json!({"key":"R","text":Q}));
    if !answer.is_empty() {
        s.act(&s.out, DEMO, "answer", json!({"id":QID,"text":answer}));
    }
    inc
}
fn decision(s: &Site, who: &str, key: &str) -> String {
    let ver = s.e.get_cases_snapshot().2[DEMO.idx()];
    let r=s.post(who,"/case/DEMO-01/action",&format!("revision={ver}&action=questionDecision&qid={QID}&key={key}&text=請核對追蹤時間與責任&shift=小夜班&backupShift=值班護理主管&due=23:45&dueDate=2099-03-01"));
    assert_eq!(r.status(), 303);
    let loc = r.header("Location").unwrap();
    assert!(loc.contains("msg="), "{loc}");
    s.page(who, loc)
}
fn release(s: &Site) {
    s.save(
        "/admin/case/DEMO-01/action",
        &format!(
            "revision={}&action=questionRelease&qid={QID}&text=已核對完整病程紀錄",
            s.e.get_cases_snapshot().2[DEMO.idx()]
        ),
    );
}

use handoff_core::{
    office::{audit, tickets},
    workflow::Workflow,
};
const GOV: &str = "/admin/governance";
const HOME: &str = "/admin/dashboard";
const BED: &str = "/case/DEMO-01";
const RELEASE: &str = "完成覆核，請接班者再確認";
const T2: &str = "DEMO-01-T2";
const CHANGED: &str = "已核對最新影像，查詢後須另記時間。";

fn reissue(s: &Site, id: CaseId) {
    for k in ReviewKey::ALL {
        s.act(
            &s.out,
            id,
            "check",
            json!({"key":k.as_str(),"checked":true}),
        );
    }
    s.act(
        &s.out,
        id,
        "approve",
        json!({"staffId":"RN-D01","reviewNote":"保留 已重新核對來源及報告進度"}),
    );
}
fn followup(s: &Site) -> (String, String) {
    let inc = question(s, A);
    let ex = s.login(Executor);
    s.act(&inc, DEMO, "read", json!({}));
    decision(s, &inc, "followup");
    s.act(&inc, DEMO, "accept", json!({"staffId":"RN-E01"}));
    assert!(s.page(&ex, TASKS).contains(A));
    (inc, ex)
}
#[test]
fn agreement_switches_on_signature_and_survives_second_recall() {
    let s = Site::new();
    let (inc, ex) = followup(&s);
    s.act(&s.out, DEMO, "recall", json!({"text":"再次核對時間"}));
    reissue(&s, DEMO);
    decision(&s, &inc, "return");
    s.act(&s.out, DEMO, "answer", json!({"id":QID,"text":CHANGED}));
    s.act(&inc, DEMO, "read", json!({}));
    decision(&s, &inc, "confirm");
    let before = s.page(&ex, TASKS);
    assert!(before.contains(A) && !before.contains(CHANGED));
    s.act(&inc, DEMO, "accept", json!({"staffId":"RN-E01"}));
    assert!(s.page(&ex, TASKS).contains(CHANGED));
    s.act(&s.out, DEMO, "recall", json!({"text":"核對補充內容"}));
    let old = s.restore(&s.export());
    let page = old.page(&old.login(Executor), TASKS);
    assert!(page.contains(T2) && page.contains(CHANGED) && !page.contains(A));
    reissue(&old, DEMO);
    let who = old.login(Incoming);
    old.act(&who, DEMO, "read", json!({}));
    decision(&old, &who, "confirm");
    old.act(&who, DEMO, "accept", json!({"staffId":"RN-E01"}));
    let exec = old.login(Executor);
    for id in [T2, "DEMO-01-T1"] {
        old.act(
            &exec,
            DEMO,
            "complete",
            json!({"id":id,"result":"已查閱結果並記錄時間"}),
        );
    }
    assert_eq!(case_snapshot(&old.e, DEMO).phase, Phase::Done);
}
#[test]
fn escalation_message_waits_for_first_answer() {
    let s = Site::new();
    let inc = question(&s, "");
    let h = decision(&s, &inc, "escalate");
    assert!(!s.page(&s.admin, "/admin/case/DEMO-01").contains(RELEASE));
    assert!(s.page(&s.out, BED).contains("儲存回覆"));
    assert!(h.contains("1 題等交班者回覆"));
    assert!(
        !h.contains("已暫停承接，等教學管理者查核") && !h.contains("請教學管理者到後台開啟本床"),
        "交班者未答，成功訊息等主管={}，題內要求主管查核={}",
        h.contains("已暫停承接，等教學管理者查核"),
        h.contains("請教學管理者到後台開啟本床")
    );
}
#[test]
fn escalation_with_ack_needs_incoming() {
    let s = Site::new();
    let inc = question(&s, "收到");
    let h = decision(&s, &inc, "escalate");
    let home = s.page(&s.admin, HOME);
    assert!(!s.page(&s.admin, "/admin/case/DEMO-01").contains(RELEASE));
    assert!(!s.page(&s.out, BED).contains("儲存回覆") && h.contains("要求補充回覆"));
    decision(&s, &inc, "return");
    s.act(&s.out, DEMO, "answer", json!({"id":QID,"text":A}));
    release(&s);
    s.act(&inc, DEMO, "read", json!({}));
    decision(&s, &inc, "confirm");
    s.act(&inc, DEMO, "accept", json!({"staffId":"RN-E01"}));
    let bed_waits = h.contains("1 題等教學管理者覆核");
    let home_waits = home.contains("有重大疑點，先等交班者回覆");
    assert!(
        !bed_waits && !home_waits,
        "只有接班者可要求補充，床內等主管={bed_waits}，總覽等交班者={home_waits}"
    );
}
#[test]
fn returned_bed_requires_republication_before_confirmation() {
    let s = Site::new();
    let inc = question(&s, A);
    s.act(&inc, DEMO, "revise", json!({"text":"請核對追蹤時間"}));
    let h = s.page(&s.admin, "/admin/triage?filter=all");
    assert!(!s.page(&inc, BED).contains("已查明，確認此題"));
    assert_eq!(post_action(&s.e, &inc, DEMO, "read", "{}").status(), 422);
    assert!(
        !h.contains("請接班者讀過回覆，再確認或要求補充"),
        "退回 H2，接班者不能讀或確認，後台仍請他處理"
    );
}
#[test]
fn downtime_warns_of_blocked_handoff() {
    let s = Site::new();
    let inc = question(&s, A);
    decision(&s, &inc, "escalate");
    assert!(s.page(&s.admin, HOME).contains("重大疑點等你查核"));
    let pack = s.page(&s.admin, "/admin/downtime.html");
    let bed = pack
        .split_once("DEMO-01</h2>")
        .unwrap()
        .1
        .split("</section>")
        .next()
        .unwrap();
    assert!(
        bed.contains("重大疑點") || bed.contains("暫停承接") || bed.contains("禁止承接"),
        "線上已暫停，紙本僅提示 {}",
        bed.split("</b>").next().unwrap()
    );
}
#[test]
fn downtime_keeps_agreed_followup_context() {
    let s = Site::new();
    let (_, ex) = followup(&s);
    assert!(s.page(&ex, TASKS).contains(A));
    let pack = s.page(&s.admin, "/admin/downtime.html");
    assert!(pack.contains("請核對追蹤時間與責任"));
    assert!(
        pack.contains(Q) && pack.contains(A),
        "停機未結待辦列出核對要求，但未列原問及已承接的答覆"
    );
}

fn standing(s: &Site) -> usize {
    reviews::standing(
        &database::publications(s.path(), None).unwrap(),
        &reviews::findings(&s.db).unwrap(),
        &s.e.get_cases_snapshot().1,
    )
    .len()
}
fn flag(s: &Site) -> String {
    drive_to_phase(&s.e, ID, Phase::Receive, &s.out, "", "");
    let run = case_snapshot(&s.e, ID).details.round.id;
    s.save(
        "/admin/drafts",
        &format!("id={run}&v=1&result=wrong&note=核對來源發現有誤"),
    );
    assert_eq!(standing(s), 1);
    run
}
#[test]
fn wrong_publication_warns_before_use() {
    let s = Site::new();
    flag(&s);
    let inc = s.login(Incoming);
    let bed = s.page(&inc, "/case/EVAL-01");
    let pack = s.page(&s.admin, "/admin/downtime.html");
    assert!(s.page(&s.admin, HOME).contains("複查發現發布的稿有錯"));
    let warning = |text: &str| {
        ["稿有錯", "錯稿", "複查異常", "待撤回", "複查發現"]
            .iter()
            .any(|k| text.contains(k))
    };
    s.act(&inc, ID, "read", json!({}));
    let status = post_action(&s.e, &inc, ID, "accept", r#"{"staffId":"RN-E01"}"#).status();
    assert!(
        (status >= 400 || warning(&bed)) && warning(&pack),
        "判錯待撤回，接班頁警告={}，停機交班包警告={}，承接 HTTP {status}",
        warning(&bed),
        warning(&pack)
    );
}
#[test]
fn stale_sample_preserves_wrong_alert() {
    let s = Site::new();
    let second = s.login(Admin);
    drive_to_phase(&s.e, ID, Phase::Receive, &s.out, "", "");
    let run = case_snapshot(&s.e, ID).details.round.id;
    let url = format!("/admin/drafts?id={run}&v=1");
    for who in [&s.admin, &second] {
        assert!(s.page(who, &url).contains("name=\"result\""));
    }
    s.save(
        "/admin/drafts",
        &format!("id={run}&v=1&result=wrong&note=核對來源發現有誤"),
    );
    assert_eq!(standing(&s), 1);
    let r = s.post(
        &second,
        "/admin/drafts",
        &format!("id={run}&v=1&result=fine&note=核對過沒有問題"),
    );
    assert_eq!(standing(&s), 1, "舊頁回 {}，錯稿提醒消失", r.status());
}
#[test]
fn stale_incident_review_preserves_correction() {
    let s = Site::new();
    s.act(&s.out, ID, "generate", json!({"confirmed":true}));
    drive_to_phase(&s.e, ID, Phase::Receive, &s.out, "", "");
    s.save(GOV, PAUSE);
    let second = s.login(Admin);
    let run = case_snapshot(&s.e, ID).details.round.id;
    let hold = reviews::incident(&s.db, "template").unwrap().unwrap();
    for who in [&s.admin, &second] {
        assert!(s.page(who, GOV).contains("action=\"/admin/reviews\""));
    }
    let body = format!("engine=template&hold={hold}&run={run}&edition=1");
    s.save(
        "/admin/reviews",
        &format!("{body}&result=fixed&note=已通知當班主管更正"),
    );
    let r = s.post(
        &second,
        "/admin/reviews",
        &format!("{body}&result=clear&note=核對沒有受影響"),
    );
    let all = database::publications(s.path(), None).unwrap();
    let item = reviews::affected(&s.db, &all, "template")
        .unwrap()
        .remove(0);
    assert_eq!(
        item.review.unwrap().result,
        "fixed",
        "同一次停用，舊頁回 {}，已更正改成未受影響",
        r.status()
    );
}
#[test]
fn report_preserves_seen_edition() {
    let s = Site::new();
    drive_to_phase(&s.e, ID, Phase::Receive, &s.out, "", "");
    let inc = s.login(Incoming);
    assert!(s
        .page(&inc, "/report?bed=EVAL-01")
        .contains("EVAL-01\" selected"));
    s.act(&s.out, ID, "recall", json!({"text":"再次核對時間"}));
    reissue(&s, ID);
    let r = s.post(
        &inc,
        "/report",
        "kind=draft&bed=EVAL-01&body=第一版追蹤事項需要再確認",
    );
    let list = tickets::list(&s.db).unwrap();
    assert!(
        list.iter().all(|t| t.edition == "1"),
        "舊頁回 {}，登錄第 {} 版",
        r.status(),
        list[0].edition
    );
}
#[test]
fn duplicate_notice_can_be_withdrawn_once() {
    let s = Site::new();
    let body = "op=publish&level=stop&title=暫停操作&body=請先改用紙本交班";
    s.save("/admin/notices", body);
    let _ = s.post(&s.admin, "/admin/notices", body);
    s.save("/admin/notices", "op=close&no=1");
    let live = handoff_core::office::notices::list(&s.db)
        .unwrap()
        .into_iter()
        .filter(|n| n.live(ISO8601::now_ms()))
        .count();
    assert_eq!(
        live,
        0,
        "同表單重送，撤下一次後前台仍見停用公告={}",
        s.page(&s.out, "/overview").contains("請先改用紙本交班")
    );
}

const RISK: &str = "revision=0&risk=A01&owner=RN01&decision=降低&residual=仍需專人核對";
fn workshop(s: &Site) {
    s.save("/admin/safety", RISK);
    assert_eq!(s.post(&s.admin, "/admin/safety", RISK).status(), 409);
    s.save(
        "/admin/safety/drill",
        "revision=0&op=start&mode=offline&risk=A01&sla=20&stage_EVAL-01=accepted&actor=QA01",
    );
    for (i,op) in [
        "op=pause&suspended=yes&pause_ref=P1",
        "op=take&backup=RN02&paper=yes",
        "op=notify&bed=EVAL-01&sent=3&recipient=RN02&manager=S01&corrected=yes",
        "op=save&preserved=yes&original=LOG01&source=V421",
        "op=balance&copies_EVAL-01=1&open_EVAL-01=2&owner_EVAL-01=RN03",
        "op=cause&cause=outage&fix=restore&repair=FIX01&owner=IT01",
        "op=test&build=V430&failed=A01&fixed=G04&fresh=T01&result=pass",
        "op=approve&decision_kind=allow&decision=D1&remains=attention&limit=limited&accept=yes&days=10",
    ].iter().enumerate(){
        let actor=if i==7 {"S01"}else{"RN01"};
        s.save("/admin/safety/drill",&format!("revision={}&incident=DR-0001&minute={}&actor={actor}&{op}",i+1,i+2));
    }
    s.save(
        "/admin/safety/human",
        "revision=0&op=start&mode=practice&stage=before&experience=undisclosed&code=",
    );
    let mut rev = 1;
    for step in 1..=6 {
        let path = "/admin/safety/human";
        for op in ["resume", "source"] {
            if s.page(&s.admin, path)
                .contains(&format!("name=\"op\" value=\"{op}\""))
            {
                s.save(path, &format!("revision={rev}&op={op}&step={step}"));
                rev += 1;
            }
        }
        let manual = s
            .page(&s.admin, path)
            .contains("<option value=\"pending\">");
        let choice = if manual { "pending" } else { "hold" };
        s.save(
            path,
            &format!("revision={rev}&op=answer&step={step}&choice={choice}"),
        );
        rev += 1;
    }
    let h = s.page(&s.admin, VALUE);
    let pair = format!(
        "series={}&snapshot={}",
        field(&h, "name=\"series\" value=\""),
        field(&h, "name=\"snapshot\" value=\"")
    );
    s.save(VALUE,&format!("revision=0&{pair}&op=cost&basis=A&setup=400&monthly=80&hour=300&cost_ref=T01&volume0=20&volume1=30&volume2=40&saved0=1&saved1=2&saved2=3&variable0=0&variable1=0&variable2=0"));
    s.save(VALUE,&format!("revision=1&{pair}&op=review&stage=0&decision=hold&scope=template&sample=1&owner=QA&report=DOC"));
}
fn admin_pages(s: &Site) {
    for key in [
        "needs", "intake", "tasks", "review", "receive", "overdue", "conflict", "prepare", "done",
    ] {
        s.page(&s.admin, &format!("/admin/triage?filter={key}"));
    }
    for p in [
        "dashboard",
        "triage",
        "triage?filter=all",
        "triage?filter=questions",
        "tickets",
        "tickets?closed=1",
        "notices",
        "governance",
        "usage",
        "drafts",
        "drafts?view=runs",
        "rules",
        "accounts",
        "accounts?tab=online",
        "accounts?tab=roles",
        "audit",
        "audit?view=blocked",
        "history",
        "system",
        "data",
        "catalog",
        "routine",
        "settings",
        "kpi",
        "evidence",
        "safety?risk=A01",
        "safety/checks",
        "safety/human",
        "safety/drill",
        "safety/value",
        "golden",
        "golden?section=blind",
        "golden/peer",
        "golden/governance",
        "speech",
        "class",
        "flow",
        "find?q=11",
        "downtime.html",
        "audit.csv",
        "triage.csv?filter=all",
        "safety/export.json",
        "quality.json",
        "metrics.json",
    ] {
        let h = s.page(&s.admin, &format!("/admin/{p}"));
        assert!(
            !h.is_empty() && !h.contains("試行紀錄格式不符") && !h.contains("演練資料不完整"),
            "{p}"
        );
    }
    for id in CaseId::ALL {
        s.page(&s.admin, &format!("/admin/case/{}", id.as_str()));
    }
    for id in CaseId::EVAL {
        s.page(&s.admin, &format!("/admin/kpi/{}", id.as_str()));
    }
    for id in handoff_core::golden::IDS {
        s.page(&s.admin, &format!("/admin/golden?case={id}"));
    }
}
#[test]
fn populated_workstation_round_trip() {
    let s = Site::new();
    let intake = s.page(&s.out, "/intake?bed=EVAL-03");
    let form = intake
        .split_once("data-intake-form=\"start\"")
        .unwrap()
        .1
        .split("</form>")
        .next()
        .unwrap();
    let mut body = "mode=noisy&consent=yes".to_owned();
    for raw in form.split("<input type=\"hidden\" name=\"").skip(1) {
        let (key, v) = raw.split_once("\" value=\"").unwrap();
        body.push_str(&format!(
            "&{key}={}",
            url_encode(v.split('"').next().unwrap())
        ));
    }
    assert_eq!(s.post(&s.out, "/intake", &body).status(), 303);
    assert!(s
        .page(&s.admin, "/admin/triage?filter=intake")
        .contains("data-triage-case=\"EVAL-03\""));
    followup(&s);
    flag(&s);
    s.save(
        "/admin/kpi/EVAL-01",
        "revision=0&batch=第1批&attempt=1&scope=model&engine=model&evaluator=QA",
    );
    s.save(
        "/admin/notices",
        "op=publish&level=info&title=例行查核&body=檢查教學工作站",
    );
    s.save("/admin/settings", "was.accept-minutes=30&accept-minutes=60");
    assert!(
        s.post(
            &s.login(Admin),
            "/admin/settings",
            "was.accept-minutes=30&accept-minutes=15"
        )
        .status()
            >= 400
    );
    s.save(
        "/admin/accounts",
        "op=disable&role=executor&why=合成帳號暫停",
    );
    s.save(
        "/admin/accounts",
        "op=enable&role=executor&why=合成帳號恢復",
    );
    assert_eq!(
        s.post(
            &s.out,
            "/report",
            "kind=draft&bed=EVAL-01&body=需要重新核對時間"
        )
        .status(),
        303
    );
    let step = "no=1&steps=0&state=working&note=已核對原始來源";
    s.save("/admin/tickets", step);
    assert!(s.post(&s.admin, "/admin/tickets", step).status() >= 400);
    s.save(
        "/admin/tickets",
        "no=1&steps=1&state=closed&note=已經完成處理",
    );
    workshop(&s);
    s.save("/admin/routine", "job=audit&note=已核對稽核紀錄");
    admin_pages(&s);
    let name = backups::create(s.path(), false, Some(Admin), "").unwrap();
    assert_eq!(verify(&s, &name).status(), 303);
    let file = backups::folder(s.path()).join(&name);
    let restored = Site::prepare(|dir| backup::restore(&file, dir).unwrap());
    assert_eq!(standing(&restored), 1);
    assert!(audit::verify(&restored.db).unwrap().broken.is_none());
    for key in ["", "/drill", "/human", "/value"] {
        let key = format!("workshop.v1/safety{key}");
        let prior = database::setting(&s.db, &key).unwrap().unwrap();
        assert_eq!(
            database::setting(&restored.db, &key).unwrap().unwrap(),
            prior
        );
    }
    admin_pages(&restored);
    assert!(restored
        .page(&restored.admin, "/admin/safety/drill")
        .contains("核准單 D1"));
    assert!(restored
        .page(&restored.admin, "/admin/triage?filter=intake")
        .contains("data-triage-case=\"EVAL-03\""));
}
fn restore_pair(s: &Site, doc: &Value) -> (u16, bool) {
    let name = "交班備份_測試副本.json";
    let file = backups::folder(s.path()).join(name);
    fs::write(&file, doc.to_string()).unwrap();
    let trial = verify(s, name).status();
    let ok = backup::restore(&file, &s.path().join("restore")).is_ok();
    (trial, ok)
}
#[test]
fn restore_requires_matching_posted_time() {
    let s = Site::new();
    flag(&s);
    let mut doc = s.export();
    nested(&mut doc["tables"]["publications"][0][4], |p| {
        p["at"] = json!("2026-01-10T00:12:15.000Z")
    });
    let (trial, ok) = restore_pair(&s, &doc);
    let n = if ok {
        let dir = s.path().join("restore");
        reviews::standing(
            &database::publications(&dir, None).unwrap(),
            &reviews::findings(&database::open(&dir).unwrap()).unwrap(),
            &s.e.get_cases_snapshot().1,
        )
        .len()
    } else {
        1
    };
    assert!(
        trial >= 400 && !ok,
        "試還原 {trial}，還原成功={ok}，使用中錯稿數 1 → {n}"
    );
}
#[test]
fn restore_rejects_unreadable_risk_history() {
    let s = Site::new();
    s.save("/admin/safety", RISK);
    assert!(s
        .page(&s.admin, "/admin/safety?risk=A01")
        .contains("仍需專人核對"));
    let mut doc = s.export();
    let row = doc["tables"]["settings"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|r| r[0] == "workshop.v1/safety")
        .unwrap();
    nested(&mut row[1], |v| {
        v["data"]["A01"] = v["data"]["A01"][0].take()
    });
    let (trial, ok) = restore_pair(&s, &doc);
    if ok {
        let dir = s.path().join("restore");
        let e = ServerEngine::new(workspace_dir(), &dir, 18764, None, None, None);
        e.init_store().unwrap();
        let who = login_cookie(&e, Admin, Admin.portal());
        let get = e.handle(&mk_get("/admin/safety?risk=A01", &who, ""));
        let post = e.handle(&mk_form(
            "/admin/safety",
            &who,
            RISK.replace("revision=0", "revision=1").as_bytes(),
        ));
        assert!(
            String::from_utf8_lossy(get.body()).contains("仍需專人核對") && post.status() == 303,
            "試還原 {trial}，還原成功，A01 舊判斷可見={}，續填 HTTP {}",
            String::from_utf8_lossy(get.body()).contains("仍需專人核對"),
            post.status()
        );
    }
    assert!(trial >= 400 && !ok);
}
#[test]
fn same_name_replacement_invalidates_badge() {
    let s = Site::new();
    let dir = backups::folder(s.path());
    let name = "交班備份_搬入.json";
    let file = dir.join(name);
    fs::write(&file, backup::export(s.path()).unwrap()).unwrap();
    assert_eq!(verify(&s, name).status(), 303);
    fs::rename(&file, dir.join("原件.json")).unwrap();
    let mut copy = fs::read(dir.join("原件.json")).unwrap();
    copy[0] = b'?';
    fs::write(&file, copy).unwrap();
    assert!(backups::read(s.path(), name).is_err());
    let h = s.page(&s.admin, "/admin/data");
    let row = h.split("</tr>").find(|r| r.contains(name)).unwrap();
    assert!(
        !row.contains("可以還原"),
        "同名檔已換，下載拒絕，重新開頁卻仍標可以還原"
    );
}
#[test]
fn failed_daily_copy_must_not_suppress_replacement() {
    let s = Site::new();
    let name = backups::list(s.path()).unwrap().remove(0).name;
    let file = backups::folder(s.path()).join(&name);
    fs::write(&file, b"broken").unwrap();
    assert_eq!(verify(&s, &name).status(), 422);
    std::thread::sleep(Duration::from_millis(1050));
    let made = backups::daily(s.path(), &Config::default()).unwrap();
    let copies = backups::list(s.path()).unwrap();
    let usable = copies
        .iter()
        .filter(|i| i.auto && backups::read(s.path(), &i.name).is_ok())
        .count();
    assert!(
        usable > 0 && file.exists(),
        "當日備份已驗失敗，daily 新建={made:?}，可讀自動備份={usable}"
    );
}
#[test]
fn renamed_and_readonly_backup() {
    let s = Site::new();
    let first = retention_limit(&s);
    let folder = backups::folder(s.path());
    let name = "交班備份_已改名.json";
    let file = folder.join(name);
    fs::rename(folder.join(&first), &file).unwrap();
    assert!(verify(&s, &first).status() >= 400);
    let mut perm = fs::metadata(&file).unwrap().permissions();
    perm.set_readonly(true);
    fs::set_permissions(&file, perm).unwrap();
    assert_eq!(verify(&s, name).status(), 303);
    backups::daily(s.path(), &Config::default()).unwrap();
    assert!(file.exists() && backups::read(s.path(), name).is_ok());
}
#[test]
fn prune_removes_only_registered_old_copy() {
    let s = Site::new();
    let first = retention_limit(&s);
    let folder = backups::folder(s.path());
    let path = folder.join(&first);
    let saved = folder.join("交班備份_保留.json");
    fs::rename(&path, &saved).unwrap();
    fs::write(&path, b"other").unwrap();
    backups::daily(s.path(), &Config::default()).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"other");
    fs::copy(&saved, &path).unwrap();
    backups::daily(s.path(), &Config::default()).unwrap();
    assert!(!path.exists() && saved.exists());
    assert_eq!(
        backups::list(s.path())
            .unwrap()
            .iter()
            .filter(|i| i.auto)
            .count(),
        14
    );
}
#[test]
fn stale_bed_form_cannot_change_new_edition() {
    let s = Site::new();
    drive_to_phase(&s.e, ID, Phase::Receive, &s.out, "", "");
    let inc = s.login(Incoming);
    let body = format!(
        "revision={}&action=read",
        s.e.get_cases_snapshot().2[ID.idx()]
    );
    let path = "/case/EVAL-01/action";
    assert_eq!(s.post(&inc, path, &body).status(), 303);
    assert!(case_snapshot(&s.e, ID).read);
    s.act(&s.out, ID, "recall", json!({"text":"再次核對時間"}));
    reissue(&s, ID);
    let r = s.post(&inc, path, &body);
    assert!(r.header("Location").unwrap().contains("err="));
    assert!(!case_snapshot(&s.e, ID).read);
}
#[test]
fn golden_sample_without_local_weights() {
    let mut s = Site::new();
    s.e.site_dir = s.e.data_dir.clone();
    let r = s.post(
        &s.admin,
        "/admin/golden/run",
        "case=G01&mode=sample&consent=yes",
    );
    assert_eq!(r.status(), 200);
    assert!(String::from_utf8_lossy(r.body()).contains("G01"));
}

fn block_retry(s: &Site) -> (String, i64) {
    let upper = failed_pause(s);
    let start = case_snapshot(&s.e, ID).handoff_timer.unwrap().started_at;
    let who = s.login(Outgoing);
    assert!(TimerLogic::running(&case_snapshot(&s.e, ID)));
    // 只有補停交易失敗。模擬重試也遇到錯，但下一筆寫入已可成功。
    s.db.execute_batch("CREATE TRIGGER pause_retry BEFORE UPDATE ON state WHEN NEW.name='station' AND instr(CAST(NEW.payload AS TEXT),'計時停在離開的時候')>0 BEGIN SELECT RAISE(ABORT,'retry failed'); END;").unwrap();
    std::thread::sleep(Duration::from_millis(80));
    (who, upper - start)
}
#[test]
fn retry_failure_still_blocks_bad_timing() {
    let s = Site::new();
    s.act(&s.out, ID, "generate", json!({"confirmed":true}));
    prep(&s);
    let (who, limit) = block_retry(&s);
    let code = publish(&s, &who).status();
    let papers = database::publications(s.path(), None).unwrap();
    assert!(
        papers.is_empty() || papers[0].gap && papers[0].human_ms.unwrap() <= limit,
        "補停失敗仍發布 HTTP {code}，工時上限 {limit} ms，封存 {:?}，gap={}",
        papers[0].human_ms,
        papers[0].gap
    );
}
#[test]
fn retry_failure_cannot_extend_time_at_stop_or_switch() {
    let mut bad = Vec::new();
    for end in ["關站", "換床"] {
        let s = Site::new();
        let (who, limit) = block_retry(&s);
        if end == "關站" {
            s.e.stop();
        } else {
            let _ = post_action(&s.e, &who, DEMO, "timer:start", "{}");
        }
        let c = case_snapshot(&s.e, ID);
        if !TimerLogic::running(&c)
            && (!c.details.timer_gap || c.handoff_timer.unwrap().active_ms > limit)
        {
            bad.push((
                end,
                limit,
                c.handoff_timer.unwrap().active_ms,
                c.details.timer_gap,
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "補停失敗後仍照現在時間結算，入口、上限、實計、gap={bad:?}"
    );
}
#[test]
fn timer_retry_cannot_commit_reset_audit() {
    let mut bad = Vec::new();
    for api in [false, true] {
        let s = Site::new();
        s.act(&s.out, ID, "manual", json!({"confirmed":true}));
        failed_pause(&s);
        let rev = s.e.get_cases_snapshot().2[ID.idx()];
        let r = if api {
            let body = json!({"scope":"bed","id":"EVAL-01","mode":"handoff-and-timer","confirm":"EVAL-01","revisions":{"EVAL-01":rev}});
            s.e.handle(&common::mk_post(
                "/admin/api/reset",
                &s.admin,
                body.to_string().as_bytes(),
            ))
        } else {
            s.post(&s.admin,"/admin/reset",&format!("scope=EVAL-01&mode=handoff-and-timer&boot={}&confirm=EVAL-01&rev.EVAL-01={rev}",s.e.boot_id))
        };
        assert!(r.status() >= 400 || r.header("Location").unwrap().contains("err="));
        let c = case_snapshot(&s.e, ID);
        assert_eq!(c.phase, Phase::Review);
        assert!(c.details.timer_gap);
        let result:String=s.db.query_row("SELECT coalesce(group_concat(outcome),'') FROM audit WHERE action='清除床位進度' AND target='EVAL-01'",[],|r|r.get(0)).unwrap();
        if result.contains("ok") {
            bad.push((api, r.status(), result));
        }
    }
    assert!(
        bad.is_empty(),
        "清除沒有執行，卻有成功紀錄 (API,HTTP,結果)={bad:?}"
    );
}
#[test]
fn no_residual_leaves_another_session_running() {
    let s = Site::new();
    s.act(&s.out, ID, "timer:start", json!({}));
    let before = case_snapshot(&s.e, ID);
    let second = s.login(Outgoing);
    s.act(&second, DEMO, "manual", json!({"confirmed":true}));
    let reset = json!({"scope":"bed","id":"DEMO-01","mode":"timer-only","confirm":"DEMO-01","revisions":{"DEMO-01":s.e.get_cases_snapshot().2[DEMO.idx()]}});
    assert_eq!(
        s.e.handle(&common::mk_post(
            "/admin/api/reset",
            &s.admin,
            reset.to_string().as_bytes()
        ))
        .status(),
        200
    );
    assert_eq!(before.handoff_timer, case_snapshot(&s.e, ID).handoff_timer);
}

#[test]
fn startup_h1_with_ordinary_prefix() {
    let s = Site::new();
    drive_to_phase(&s.e, DEMO, Phase::Review, &s.out, "", "");
    let mut state: Value =
        serde_json::from_slice(&database::snapshot(s.path(), "station").unwrap().unwrap()).unwrap();
    let c = &mut state["cases"]["DEMO-01"];
    let mark = "合成未發布文字甲";
    c["draft"] = json!(mark);
    let ev = c["events"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|ev| ev["label"] == "H1 核對來源")
        .unwrap();
    ev["detail"] = json!(format!("{}　{mark}", ev["detail"].as_str().unwrap()));
    let old = Site::prepare(|dir| {
        fs::create_dir(dir).unwrap();
        fs::write(dir.join("交班進度.json"), state.to_string()).unwrap();
    });
    assert_eq!(case_snapshot(&old.e, DEMO).draft, mark);
    let inc = old.login(Incoming);
    assert!(
        !old.page(&inc, "/history").contains(mark),
        "首次讀取舊進度，接班歷程仍有 H1 說明內的未發布文字"
    );
}

fn write_by_hand_after_failure(s: &mut Site) {
    s.e.site_dir = s.e.data_dir.clone();
    s.act(&s.out, ID, "model", json!({"confirmed":true}));
    assert!(case_snapshot(&s.e, ID).manual);
    // 此輪只用普通 edit，逐欄依原文補齊。未呼叫 onlyEmpty。
    let fx = Workflow::fixtures().fixture(ID);
    let text = Workflow::compile_draft(fx, fx.sources).unwrap();
    let mut fields = handoff_core::isbar::parse(&text).unwrap();
    let full = fields.clone();
    fields.iter_mut().for_each(|f| f.clear());
    for i in 0..5 {
        fields[i] = full[i].clone();
        s.act(
            &s.out,
            ID,
            "edit",
            json!({"text":handoff_core::isbar::serialize_owned(&fields)}),
        );
    }
    assert!(case_snapshot(&s.e, ID).details.round.filled.is_empty());
}
#[test]
fn paused_before_failure_does_not_block_own_text() {
    let mut s = Site::new();
    s.save(GOV, PAUSE);
    write_by_hand_after_failure(&mut s);
    prep(&s);
    let r = publish(&s, &s.out);
    assert_eq!(
        r.status(),
        200,
        "起草前就停了 C，僅逐欄編輯，{}",
        String::from_utf8_lossy(r.body())
    );
}
#[test]
fn manual_after_failure_does_not_claim_rules_were_used() {
    let mut s = Site::new();
    write_by_hand_after_failure(&mut s);
    drive_to_phase(&s.e, ID, Phase::Receive, &s.out, "", "");
    let all = database::publications(s.path(), None).unwrap();
    assert!(all[0].run.filled.is_empty());
    let gov = s.page(&s.admin, GOV);
    let opt = gov
        .split_once("<option value=\"EVAL-01\">")
        .unwrap()
        .1
        .split("</option>")
        .next()
        .unwrap();
    assert!(
        !opt.contains("帶入原文，用的是 C 的規則"),
        "未按帶入，edited={}，filled 為空，治理卻顯示 {opt}",
        all[0].run.edits
    );
}
#[test]
fn filled_publication_has_consistent_origin() {
    let mut s = Site::new();
    fill(&mut s);
    drive_to_phase(&s.e, ID, Phase::Receive, &s.out, "", "");
    let run = case_snapshot(&s.e, ID).details.round;
    assert_eq!(run.filled, generation::RULES);
    assert!(s.page(&s.admin, GOV).contains("帶入原文，用的是 C 的規則"));
    let triage = s.page(&s.admin, "/admin/triage?filter=all");
    let row = triage
        .split_once("data-triage-case=\"EVAL-01\"")
        .unwrap()
        .1
        .split("</tr>")
        .next()
        .unwrap();
    let detail = s.page(&s.admin, &format!("/admin/drafts?id={}&v=1", run.id));
    let inc = s.login(Incoming);
    assert_eq!(
        s.post(
            &inc,
            "/report",
            "kind=draft&bed=EVAL-01&body=請核對追蹤事項的原文"
        )
        .status(),
        303
    );
    let t = tickets::list(&s.db).unwrap().remove(0);
    let ticket = s.page(&s.admin, "/admin/tickets");
    let a = row.contains("A 自行撰寫");
    let b = detail.contains("起草沒成功，自行撰寫");
    assert!(
        !a && !b && !ticket.contains("第 1 版，自行撰寫"),
        "床位列 A={a}，複查列自行撰寫={b}，回報記 {}，回報頁列自行撰寫={}，治理標 C",
        t.engine,
        ticket.contains("第 1 版，自行撰寫")
    );
}
#[test]
fn legacy_refill_after_supplement_stays_in_scope() {
    let mut s = Site::new();
    fill(&mut s);
    drive_to_phase(&s.e, ID, Phase::Receive, &s.out, "", "");
    s.save(
        "/admin/case/EVAL-01/action",
        &format!(
            "revision={}&action=updateSource",
            s.e.get_cases_snapshot().2[ID.idx()]
        ),
    );
    s.act(&s.out, ID, "edit", json!({"text":""}));
    fill_empty(&s);
    assert!(case_snapshot(&s.e, ID).draft.contains("原追蹤項目維持"));
    reissue(&s, ID);
    let mut doc = s.export();
    nested(&mut doc["tables"]["state"][0][1], |v| {
        v["cases"]["EVAL-01"]["details"]["round"]
            .as_object_mut()
            .unwrap()
            .remove("filled")
            .unwrap();
    });
    for p in doc["tables"]["publications"].as_array_mut().unwrap() {
        nested(&mut p[4], |p| {
            p["run"].as_object_mut().unwrap().remove("filled").unwrap();
        });
    }
    let old = s.restore(&doc);
    old.save(GOV, PAUSE);
    let papers = database::publications(old.path(), None).unwrap();
    assert_eq!(papers.len(), 2);
    let affected = reviews::affected(&old.db, &papers, "template").unwrap();
    let versions: Vec<_> = affected.iter().map(|i| i.draft.version).collect();
    let warn = old
        .page(&old.login(Incoming), "/case/EVAL-01")
        .contains("承接前請逐項對照來源");
    assert!(
        versions.contains(&2) && warn,
        "兩版都按過帶入，追查版次={versions:?}，現版接班警示={warn}"
    );
}
