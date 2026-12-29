//! 第六輪。每個工作站與試還原目錄都在 cargo 測試暫存區。
mod common;
use common::{
    case_snapshot, drive_to_phase, login_cookie, mk_form, mk_get, post_action, workspace_dir,
    TempDir,
};
use handoff_core::{
    backup, clinical, database,
    engine::{url_encode, HttpResponse, ServerEngine},
    office::{audit, backups, incidents, reviews},
    CaseId, Phase, ReviewKey,
    Role::{self, *},
    ISO8601,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{fs, path::Path};
const ID: CaseId = CaseId::Eval01;
const BED: &str = "/case/EVAL-01";
const ACTION: &str = "/case/EVAL-01/action";
const PACK: &str = "/admin/downtime.html";
const INC: &str = "/admin/incidents";
const GOV: &str = "/admin/governance";
const WARN: &str = "複查發現這一版交班稿有錯";
const NEW: &str =
    "op=create&kind=draft&level=2&bed=EVAL-01&body=發布稿缺少追蹤時段&action=已通知當班主管";
const STOP: &str = "op=create&kind=system&level=1&body=工作站無法開機&action=已切換紙本";
const PAUSE: &str = "engine=template&case=EVAL-01&seq=0&action=pause&reason=合成停用查核";
const TEST: &str =
    "engine=template&case=EVAL-01&seq=1&action=retest&tester=QA-1&reason=核對目前版本並測試";
const RESUME:&str="engine=template&seq=2&action=resume&signed=yes&accepted=yes&confirm=ward.admin&reviewer=QA-2&reason=完成版本查核&fixedEvidence=固定題核對完成&freshEvidence=新題核對完成&residualRisk=合成測試仍需覆核紀錄";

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
                .join("round6")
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
    /// 沒有推論程式的工作站。起草和回測 B 時一定不會成功。
    fn bare() -> Self {
        handoff_core::workflow::Workflow::fixtures_init_or_get(&workspace_dir());
        let mut s = Self::new();
        s.e.site_dir = s._tmp.path().join("no-runtime");
        s
    }
    /// 用網頁表單送出，回傳做完後的那一頁。
    #[track_caller]
    fn form(&self, who: &str, id: CaseId, body: &str) -> String {
        let rev = self.e.get_cases_snapshot().2[id.idx()];
        let path = format!("/case/{}/action", id.as_str());
        let r = self.post(who, &path, &format!("revision={rev}&{body}"));
        assert_eq!(r.status(), 303, "{body}");
        let to = r.header("Location").unwrap().to_owned();
        assert!(!to.contains("err="), "{body} {to}");
        self.page(who, &to)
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

fn close(steps: usize) -> String {
    format!(
        "op=close&no=1&steps={steps}&cause=交班前未檢查&fix=交班前逐項核對&owner=值班主管&due={}",
        clinical::taipei_date(ISO8601::now_ms())
    )
}
impl Site {
    fn issue(&self) {
        self.act(&self.out, ID, "generate", json!({"confirmed":true}));
        drive_to_phase(&self.e, ID, Phase::Receive, &self.out, "", "");
    }
    fn flag(&self) -> String {
        let id = url_encode(&case_snapshot(&self.e, ID).details.round.id);
        self.save(
            "/admin/drafts",
            &format!("id={id}&v=1&result=wrong&note=核對原文發現有錯"),
        );
        assert!(self
            .page(&self.admin, "/admin/dashboard")
            .contains("複查發現發布的稿有錯"));
        id
    }
    fn recall(&self) {
        self.act(&self.out, ID, "recall", json!({"text":"重新核對追蹤時間"}));
    }
    fn trial(&self, name: &str) -> u16 {
        self.post(
            &self.admin,
            "/admin/data",
            &format!("op=verify&name={}", url_encode(name)),
        )
        .status()
    }
}
#[test]
fn ticket_to_follow_up() {
    let s = Site::new();
    s.issue();
    let h = s.page(&s.out, "/report");
    let opened = field(&h, "name=\"opened\" value=\"");
    let r = s.post(
        &s.out,
        "/report",
        &format!("opened={opened}&kind=draft&bed=EVAL-01&body=發布稿缺少追蹤時段"),
    );
    assert_eq!(r.status(), 303);
    assert!(s
        .page(&s.admin, "/admin/tickets")
        .contains("incidents?ticket=1#new"));
    assert!(s
        .page(&s.admin, "/admin/incidents?ticket=1")
        .contains("發布稿缺少追蹤時段</textarea>"));
    s.save(INC, &format!("{NEW}&ticket=1"));
    s.save(INC, "op=update&no=1&steps=0&note=已請當班主管核對紙本");
    s.save(INC, &close(1));
    assert!(s
        .page(&s.admin, "/admin/incidents?tab=closed")
        .contains("已請當班主管核對紙本"));
    s.save(INC, "op=check&no=1&steps=2&note=抽查紀錄均已補上");
    assert!(s
        .page(&s.admin, "/admin/incidents?tab=checked")
        .contains("抽查紀錄均已補上"));
    let i = &incidents::list(&s.db).unwrap()[0];
    assert_eq!(
        (&*i.bed, &*i.edition, &*i.state, i.steps.len()),
        ("EVAL-01", "1", "checked", 3)
    );
    assert!(audit::verify(&s.db).unwrap().broken.is_none());
    let copy = s.restore(&s.export());
    assert_eq!(
        incidents::list(&copy.db).unwrap(),
        incidents::list(&s.db).unwrap()
    );
}
#[test]
fn wrong_incident_recall_and_reissue() {
    let s = Site::new();
    let inc = s.login(Incoming);
    s.issue();
    let run = s.flag();
    assert!(s.page(&inc, BED).contains(WARN));
    assert!(s.page(&s.admin, PACK).contains(WARN));
    // 清單和床位頁的狀態要是同一句，不能一邊說先不要承接、一邊說可以。
    for page in ["/overview", BED] {
        assert!(s.page(&inc, page).contains("複查有錯，先不要承接"), "{page}");
    }
    assert!(s
        .page(&s.admin, &format!("/admin/drafts?id={run}&v=1"))
        .contains("登錄成事故"));
    assert!(s
        .page(&s.admin, &format!("{INC}?run={run}&v=1"))
        .contains("第 1 版複查判定有錯"));
    s.save(INC, &format!("{NEW}&run={run}&v=1"));
    assert!(s.page(&inc, BED).contains(WARN));
    s.recall();
    assert!(s.page(&s.admin, PACK).contains("已撤回或退回修訂"));
    reissue(&s, ID);
    assert_eq!(case_snapshot(&s.e, ID).versions.len(), 2);
    assert!(!s.page(&inc, BED).contains(WARN));
    assert!(!s.page(&s.admin, PACK).contains(WARN));
    assert!(!s.page(&inc, BED).contains("複查有錯，先不要承接"));
    assert_eq!(incidents::list(&s.db).unwrap()[0].edition, "1");
}
#[test]
fn reconcile_in_three_batches() {
    let s = Site::new();
    s.save(INC, STOP);
    for (k, chunk) in CaseId::ALL.chunks(5).enumerate() {
        assert!(!s.page(&s.admin, INC).contains("name=\"cause\""));
        assert_eq!(s.post(&s.admin, INC, &close(k)).status(), 422);
        let beds: String = chunk
            .iter()
            .map(|id| format!("&{}=yes", id.as_str()))
            .collect();
        s.save(INC, &format!("op=beds&no=1&steps={k}{beds}"));
        assert_eq!(
            incidents::list(&s.db).unwrap()[0].remaining(),
            13usize.saturating_sub(5 * (k + 1))
        );
    }
    assert!(s.page(&s.admin, INC).contains("name=\"cause\""));
    s.save(INC, &close(3));
    let i = &incidents::list(&s.db).unwrap()[0];
    assert_eq!(i.state, "closed");
    assert_eq!(i.beds, CaseId::ALL);
}
#[test]
fn cannot_accept_from_unwarned_form_after_wrong_review() {
    let s = Site::new();
    let inc = s.login(Incoming);
    s.issue();
    s.act(&inc, ID, "read", json!({}));
    let page = s.page(&inc, BED);
    assert!(!page.contains(WARN));
    let form = page.split_once("data-sign=\"accept\"").unwrap().1;
    let rev = field(form, "name=\"revision\" value=\"");
    let version = s.e.get_state_version();
    s.flag();
    let new_version = s.e.get_state_version();
    assert!(s.page(&s.login(Incoming), BED).contains(WARN));
    let r = s.post(
        &inc,
        ACTION,
        &format!("revision={rev}&action=accept&staffId=RN-E01"),
    );
    assert_eq!(
        case_snapshot(&s.e, ID).phase,
        Phase::Receive,
        "未警示的舊簽認表單，頁面版本 {version} → {new_version}，HTTP {} {:?}",
        r.status(),
        r.header("Location")
    );
}
#[test]
fn executor_list_warns_before_acting() {
    let s = Site::new();
    let ex = s.login(Executor);
    drive_to_phase(&s.e, ID, Phase::Tasks, &s.out, &s.login(Incoming), "");
    s.flag();
    assert!(s.page(&ex, BED).contains(WARN));
    let h = s.page(&ex, "/tasks");
    let row = h
        .split("<tr>")
        .find(|r| r.contains("EVAL-01-T1"))
        .unwrap()
        .split("</tr>")
        .next()
        .unwrap();
    assert!(
        !row.contains("待執行")
            || ["先不要", "有錯", "錯稿", "待撤回", "暫停執行"]
                .iter()
                .any(|k| row.contains(k))
            || h.contains(WARN),
        "{row}"
    );
}
fn review_one(s: &Site, run: &str, n: usize) {
    let hold = reviews::incident(&s.db, "template").unwrap().unwrap();
    s.save("/admin/reviews",&format!("engine=template&hold={hold}&run={run}&edition={n}&result=clear&note=逐欄核對原始來源相符"));
}
fn check_resume(s: &Site) {
    assert!(s.page(&s.admin, GOV).contains("value=\"resume\""));
    s.save(GOV, RESUME);
    assert!(reviews::incident(&s.db, "template").unwrap().is_none());
}
#[test]
fn pause_c_review_retest_sign() {
    let s = Site::new();
    s.issue();
    s.recall();
    reissue(&s, ID);
    let run = case_snapshot(&s.e, ID).details.round.id;
    s.save(GOV, PAUSE);
    assert!(s.page(&s.admin, GOV).contains("還有 2 份沒查"));
    review_one(&s, &run, 1);
    review_one(&s, &run, 2);
    assert!(s.page(&s.admin, GOV).contains("全部查完了"));
    s.save(GOV, TEST);
    check_resume(&s);
}
#[test]
fn tested_but_missing_one_review() {
    let s = Site::new();
    s.issue();
    s.recall();
    reissue(&s, ID);
    let run = case_snapshot(&s.e, ID).details.round.id;
    s.save(GOV, PAUSE);
    review_one(&s, &run, 1);
    s.save(GOV, TEST);
    let html = s.page(&s.admin, GOV);
    assert!(html.contains("還有 1 份受影響的稿"));
    assert!(!html.contains("value=\"resume\""));
    let r = s.post(&s.admin, GOV, RESUME);
    assert!(r.header("Location").unwrap().contains("err="));
    assert!(reviews::incident(&s.db, "template").unwrap().is_some());
    review_one(&s, &run, 2);
    check_resume(&s);
}
#[test]
fn no_affected_publications() {
    let s = Site::new();
    s.save(GOV, PAUSE);
    assert!(!s.page(&s.admin, GOV).contains("action=\"/admin/reviews\""));
    s.save(GOV, TEST);
    check_resume(&s);
}

fn all_pages(s: &Site) {
    let mut urls = Vec::new();
    for path in [
        "/",
        "/login",
        "/overview",
        "/tasks",
        "/history",
        "/flow",
        "/report",
        "/samples",
        "/audio-lab",
        "/intake",
        "/api/state",
        "/admin/",
        "/admin/login",
        "/admin/dashboard",
        "/admin/triage",
        "/admin/incidents",
        "/admin/incidents?tab=checked",
        "/admin/incidents?tab=closed",
        "/admin/tickets",
        "/admin/tickets?closed=1",
        "/admin/notices",
        "/admin/governance",
        "/admin/usage",
        "/admin/drafts",
        "/admin/drafts?view=runs",
        "/admin/drafts?view=runs&engine=template&result=generated",
        "/admin/rules",
        "/admin/accounts",
        "/admin/accounts?tab=online",
        "/admin/accounts?tab=roles",
        "/admin/audit",
        "/admin/audit?view=blocked",
        "/admin/history",
        "/admin/system",
        "/admin/data",
        "/admin/catalog",
        "/admin/routine",
        "/admin/settings",
        "/admin/kpi",
        "/admin/evidence",
        "/admin/safety",
        "/admin/safety?risk=A01",
        "/admin/safety/checks",
        "/admin/safety/human",
        "/admin/safety/drill",
        "/admin/safety/value",
        "/admin/golden",
        "/admin/golden?section=blind",
        "/admin/golden/peer",
        "/admin/golden/governance",
        "/admin/speech",
        "/admin/class",
        "/admin/flow",
        "/admin/find?q=11",
        "/admin/replay",
        "/admin/downtime.html",
        "/admin/audit.csv",
        "/admin/triage.csv?filter=all",
        "/admin/safety/export.json",
        "/admin/quality.json",
        "/admin/metrics.json",
        "/admin/backup.json",
        "/admin/api/state",
        "/admin/eval-cases.json",
        "/admin/golden/export.json",
        "/admin/golden/pilot.json",
        "/admin/golden/quote.json",
        "/admin/safety/batch.json",
    ] {
        urls.push(path.to_string());
    }
    for id in CaseId::ALL {
        for p in ["/case/", "/admin/case/", "/samples?bed=", "/intake?bed="] {
            urls.push(format!("{p}{}", id.as_str()));
        }
    }
    for id in CaseId::EVAL {
        urls.push(format!("/admin/kpi/{}", id.as_str()));
    }
    for id in handoff_core::golden::IDS {
        urls.push(format!("/admin/golden?case={id}"));
    }
    for k in [
        "all",
        "questions",
        "needs",
        "intake",
        "tasks",
        "review",
        "receive",
        "overdue",
        "conflict",
        "prepare",
        "done",
    ] {
        urls.push(format!("/admin/triage?filter={k}"));
    }
    for p in database::publications(s.path(), None).unwrap() {
        urls.push(format!(
            "/admin/drafts?id={}&v={}",
            url_encode(&p.run.id),
            p.version
        ));
    }
    let name = &backups::list(s.path()).unwrap()[0].name;
    urls.push(format!("/admin/data/backup.json?name={}", url_encode(name)));
    let mut failures = Vec::new();
    for role in Role::ALL {
        let ck = s.login(role);
        for url in &urls {
            let r = s.e.handle(&mk_get(url, &ck, ""));
            let p = url.split('?').next().unwrap();
            let allow = match p {
                "/login" | "/admin/login" | "/" | "/admin/" => true,
                "/admin/dashboard" | "/admin/audit" | "/admin/audit.csv" | "/admin/history"
                | "/admin/system" | "/admin/flow" | "/admin/api/state" => {
                    matches!(role, Admin | System)
                }
                _ if p.starts_with("/admin/") => role == Admin,
                "/intake" | "/audio-lab" => role == Outgoing,
                "/samples" => matches!(role, Outgoing | Incoming),
                _ => matches!(role, Outgoing | Incoming | Executor),
            };
            let ok = if allow {
                r.status() == 200 && !r.body().is_empty()
            } else {
                matches!(r.status(), 401 | 403)
                    || r.status() == 303
                        && matches!(r.header("Location"), Some("/login" | "/admin/login"))
            };
            if !ok {
                failures.push(format!(
                    "{role:?} {url} 允許={allow} HTTP {} {:?}",
                    r.status(),
                    r.header("Location")
                ));
            }
            if !matches!(role, Outgoing | Admin) {
                assert!(
                    !String::from_utf8_lossy(r.body()).contains("尚未發布的合成草稿記號"),
                    "{role:?} {url}"
                );
            }
        }
    }
    eprintln!("檢查 {} 個網址 × 5 種角色", urls.len());
    assert!(failures.is_empty(), "{failures:?}");
}
#[test]
fn old_directory_roles_backup_restore() {
    let seed = Site::new();
    seed.issue();
    seed.act(
        &seed.out,
        CaseId::Demo01,
        "manual",
        json!({"confirmed":true}),
    );
    seed.act(
        &seed.out,
        CaseId::Demo01,
        "edit",
        json!({"text":"尚未發布的合成草稿記號"}),
    );
    // 在隔離工作站模擬舊 SQLite 結構，不先經過新版備份還原。
    let s = Site::prepare(|dir| {
        fs::create_dir_all(dir).unwrap();
        fs::copy(
            seed.path().join(database::DB_NAME),
            dir.join(database::DB_NAME),
        )
        .unwrap();
        let db = database::open(dir).unwrap();
        db.execute_batch("DROP TABLE audit; DROP TABLE reviews; DROP TABLE tickets; DROP TABLE notices; DROP TABLE accounts; DROP TABLE incidents;
            DELETE FROM settings WHERE name LIKE 'office/%';
            UPDATE rounds SET details=json_remove(details,'$.filled');
            UPDATE publications SET record=json_remove(record,'$.run.filled');").unwrap();
        let bytes = database::snapshot(dir, "station").unwrap().unwrap();
        let mut doc: Value = serde_json::from_slice(&bytes).unwrap();
        for bed in doc["cases"].as_object_mut().unwrap().values_mut() {
            if let Some(obj) = bed
                .pointer_mut("/details/round")
                .and_then(Value::as_object_mut)
            {
                obj.remove("filled");
            }
        }
        db.execute(
            "UPDATE state SET payload=? WHERE name='station'",
            [serde_json::to_vec(&doc).unwrap()],
        )
        .unwrap();
    });
    assert_eq!(case_snapshot(&s.e, ID).details.round.took_source(), None);
    assert!(s
        .page(&s.out, "/case/DEMO-01")
        .contains("尚未發布的合成草稿記號"));
    assert_eq!(
        database::publications(s.path(), None).unwrap()[0]
            .run
            .took_source(),
        None
    );
    all_pages(&s);
    s.save(INC, STOP);
    s.save(INC, "op=beds&no=1&steps=0&EVAL-01=yes&DEMO-01=yes");
    s.save("/admin/data", "op=backup");
    let name = backups::list(s.path())
        .unwrap()
        .into_iter()
        .find(|i| !i.auto)
        .unwrap()
        .name;
    assert_eq!(s.trial(&name), 303);
    assert!(backups::list(s.path())
        .unwrap()
        .iter()
        .any(|i| i.name == name && i.note.result == "ok"));
    let copy =
        Site::prepare(|dir| backup::restore(&backups::folder(s.path()).join(name), dir).unwrap());
    assert!(audit::verify(&copy.db).unwrap().broken.is_none());
    for key in ["state", "rounds", "publications", "incidents"] {
        assert_eq!(
            s.export()["tables"][key],
            copy.export()["tables"][key],
            "{key}"
        );
    }
    all_pages(&copy);
}
#[test]
fn cannot_finish_from_unwarned_task_form() {
    let s = Site::new();
    let ex = s.login(Executor);
    drive_to_phase(&s.e, ID, Phase::Tasks, &s.out, &s.login(Incoming), "");
    let h = s.page(&ex, BED);
    assert!(!h.contains(WARN));
    let form = h
        .split("<form")
        .find(|f| {
            f.split("</form>")
                .next()
                .unwrap()
                .contains("value=\"complete\"")
        })
        .unwrap();
    let rev = field(form, "name=\"revision\" value=\"");
    let tid = field(form, "name=\"tid\" value=\"");
    s.flag();
    assert!(s.page(&s.login(Executor), BED).contains(WARN));
    let r = s.post(
        &ex,
        ACTION,
        &format!("revision={rev}&action=complete&tid={tid}&result=已查詢影像報告"),
    );
    let state = case_snapshot(&s.e, ID);
    assert!(
        !state.tasks.iter().find(|t| t.id == tid).unwrap().done,
        "{tid} 已完成，HTTP {}，階段 {:?}",
        r.status(),
        state.phase
    );
}

// 各測試只改匯出副本的一處，用未登錄過的名稱搬入，避免先被同名檔案的雜湊擋下。
// 先走試還原，另走正式還原。若接受了檔案，打開實際工作站檢查影響。
fn damaged(s: &Site, doc: Value) -> Option<Site> {
    let name = "交班備份_另機搬入.json";
    let path = backups::folder(s.path()).join(name);
    fs::write(&path, doc.to_string()).unwrap();
    let trial = s.trial(name);
    let registered_ok = backups::list(s.path())
        .unwrap()
        .iter()
        .any(|file| file.name == name && file.note.result == "ok");
    assert_eq!(registered_ok, trial == 303);
    let target = s.path().join("正式還原");
    let result = backup::restore(&path, &target);
    if result.is_err() {
        assert!(!target.exists());
        assert_eq!(trial, 422);
        return None;
    }
    let restored = Site::prepare(|dir| fs::rename(&target, dir).unwrap());
    assert!(audit::verify(&restored.db).unwrap().broken.is_none());
    eprintln!("試還原 HTTP {trial}，登記成功={registered_ok}，正式還原成功，重開後稽核鏈完整");
    Some(restored)
}
#[test]
fn restore_requires_live_publication_for_pause() {
    let s = Site::new();
    s.issue();
    s.save(GOV, PAUSE);
    s.save(GOV, TEST);
    assert!(s.page(&s.admin, GOV).contains("還有 1 份受影響的稿"));
    let mut doc = s.export();
    assert_eq!(doc["tables"]["publications"].as_array().unwrap().len(), 1);
    doc["tables"]["publications"].as_array_mut().unwrap().pop();
    let Some(copy) = damaged(&s, doc) else { return };
    assert_eq!(case_snapshot(&copy.e, ID).phase, Phase::Receive);
    let inc = copy.login(Incoming);
    assert!(copy.page(&inc, BED).contains("已發布交班稿"));
    let offered = copy.page(&copy.admin, GOV).contains("value=\"resume\"");
    let r = copy.post(&copy.admin, GOV, RESUME);
    let active = reviews::incident(&copy.db, "template").unwrap().is_none();
    let warning = copy.page(&inc, BED).contains("承接前請逐項對照來源");
    assert!(
        !active && !offered,
        "有在用稿卻缺封存，能簽認={offered}，恢復 HTTP {}，已啟用={active}，停版提醒={warning}",
        r.status()
    );
}
#[test]
fn restore_rejects_missing_incident() {
    let s = Site::new();
    s.save(INC, STOP);
    s.save(INC, "op=beds&no=1&steps=0&EVAL-01=yes&DEMO-01=yes");
    assert!(s
        .page(&s.admin, "/admin/dashboard")
        .contains("停機補登還有 11 床沒核對"));
    let mut doc = s.export();
    doc["tables"]["incidents"]
        .as_array_mut()
        .unwrap()
        .pop()
        .unwrap();
    let Some(copy) = damaged(&s, doc) else { return };
    let events:i64=copy.db.query_row("SELECT count(*) FROM audit WHERE target='事故 1' AND outcome='ok' AND action IN ('登錄事故','核對停機補登')",[],|r|r.get(0)).unwrap();
    let count = incidents::list(&copy.db).unwrap().len();
    let reminded = copy
        .page(&copy.admin, "/admin/dashboard")
        .contains("停機補登還有 11 床沒核對");
    assert!(
        count == 1 && reminded,
        "稽核有 {events} 筆成功，事故剩 {count} 筆，11 床提醒={reminded}"
    );
}
#[test]
fn restore_rejects_unknown_review_verdict() {
    let s = Site::new();
    s.issue();
    s.flag();
    assert!(s.page(&s.admin, PACK).contains(WARN));
    let mut doc = s.export();
    let result = &mut doc["tables"]["reviews"][0][3];
    assert_eq!(*result, "wrong");
    *result = json!("wron");
    let Some(copy) = damaged(&s, doc) else { return };
    let bed = copy.page(&copy.login(Incoming), BED).contains(WARN);
    let pack = copy.page(&copy.admin, PACK).contains(WARN);
    let dash = copy
        .page(&copy.admin, "/admin/dashboard")
        .contains("複查發現發布的稿有錯");
    assert!(
        bed && pack && dash,
        "複查結果少一字，接班頁警告={bed}，停機包警告={pack}，總覽警告={dash}"
    );
}
#[test]
fn restore_rejects_unknown_hold_verdict() {
    let s = Site::new();
    s.issue();
    s.save(GOV, PAUSE);
    review_one(&s, &case_snapshot(&s.e, ID).details.round.id, 1);
    s.save(GOV, TEST);
    let mut doc = s.export();
    let result = &mut doc["tables"]["reviews"][0][3];
    assert_eq!(*result, "clear");
    *result = json!("clea");
    let Some(copy) = damaged(&s, doc) else { return };
    let page = copy.page(&copy.admin, GOV);
    let r = copy.post(&copy.admin, GOV, RESUME);
    let active = reviews::incident(&copy.db, "template").unwrap().is_none();
    assert!(
        !active,
        "結果顯示還沒查={}，全部查完={}，HTTP {}，已啟用={active}",
        page.contains("還沒查"),
        page.contains("全部查完了"),
        r.status()
    );
}
#[test]
fn triage_does_not_direct_acceptance_of_wrong_version() {
    let s = Site::new();
    s.issue();
    s.flag();
    let list = s.page(&s.admin, "/admin/triage?filter=receive");
    let row = list
        .split_once("data-triage-case=\"EVAL-01\"")
        .unwrap()
        .1
        .split("</tr>")
        .next()
        .unwrap();
    assert!(!row.contains("請接班者閱讀並簽認承接"), "{row}");
}

#[test]
fn triage_separates_questions_and_filters_runs() {
    let s = Site::new();
    s.issue();
    let inc = s.login(Incoming);
    s.act(&inc, ID, "read", json!({}));
    for (k, text) in [("R", "哪一班核對影像結果？"), ("A", "請核對評估時間？")] {
        s.act(&inc, ID, "ask", json!({"key":k,"text":text}));
    }
    s.act(
        &s.out,
        ID,
        "answer",
        json!({"id":"EVAL-01-Q1","text":"交由小夜班查詢影像報告"}),
    );
    let rev = s.e.get_cases_snapshot().2[ID.idx()];
    let r=s.post(&inc,ACTION,&format!("revision={rev}&action=questionDecision&qid=EVAL-01-Q1&key=escalate&text=請確認追蹤時間與責任"));
    assert!(r.header("Location").unwrap().contains("msg="));
    let h = s.page(&s.admin, "/admin/triage?filter=questions");
    for (i, status) in [(1, "等你查核"), (2, "等交班者回覆")] {
        let tag = format!("data-question=\"EVAL-01-Q{i}\"");
        assert!(h
            .split_once(&tag)
            .unwrap()
            .1
            .split("</small>")
            .next()
            .unwrap()
            .contains(status));
    }
    let pack = s.page(&s.admin, PACK);
    assert!(
        pack.contains("暫停承接")
            && pack.contains("哪一班核對影像結果？")
            && pack.contains("請核對評估時間？")
    );
    assert_eq!(
        post_action(&s.e, &inc, ID, "accept", r#"{"staffId":"RN-E01"}"#).status(),
        422
    );
    let rev = s.e.get_cases_snapshot().2[ID.idx()];
    s.save(
        "/admin/case/EVAL-01/action",
        &format!("revision={rev}&action=questionRelease&qid=EVAL-01-Q1&text=已核對交班原件及時段"),
    );
    s.act(
        &s.out,
        ID,
        "answer",
        json!({"id":"EVAL-01-Q2","text":"已比對評估時間及病歷"}),
    );
    s.act(&inc, ID, "read", json!({}));
    for i in [1, 2] {
        let rev = s.e.get_cases_snapshot().2[ID.idx()];
        let r=s.post(&inc,ACTION,&format!("revision={rev}&action=questionDecision&qid=EVAL-01-Q{i}&key=confirm&text=已核對並確認來源一致"));
        assert!(r.header("Location").unwrap().contains("msg="));
    }
    s.act(&inc, ID, "accept", json!({"staffId":"RN-E01"}));
    let rules = s.page(&s.admin, "/admin/rules");
    assert!(
        rules.contains("AI 清冊") && rules.contains("資料時間") && rules.contains("C 固定範本")
    );
    s.act(&s.out, CaseId::Demo01, "manual", json!({"confirmed":true}));
    let runs = s.page(
        &s.admin,
        "/admin/drafts?view=runs&engine=template&result=generated",
    );
    assert!(runs.contains("共 2 次，符合條件 1 次"));
}
/// 送出以後要講清楚做了什麼。起草失敗、送出疑點和一般更新不能都是同一句話。
#[test]
fn form_says_what_was_done() {
    let s = Site::new();
    let inc = s.login(Incoming);
    assert!(s.form(&s.out, ID, "action=timer:start").contains("已開始計時。"));
    assert!(s.form(&s.out, ID, "action=timer:pause").contains("已暫停計時。"));
    assert!(s.form(&s.out, ID, "action=timer:resume").contains("已繼續計時。"));
    let made = s.form(&s.out, ID, "action=generate&confirmed=true");
    assert!(made.contains("class=\"nd-feedback\">草稿已產生。"));
    drive_to_phase(&s.e, ID, Phase::Receive, &s.out, "", "");
    let asked = s.form(&inc, ID, "action=ask&text=胸部X光正式報告預計幾點出來？");
    assert!(asked.contains("已送出疑點，等交班者回覆。"));
    let told = s.form(&s.out, ID, "action=answer&qid=EVAL-01-Q1&text=放射科說小夜班期間會回報");
    assert!(told.contains("已送出回覆，等接班者查看。"));
    for page in [made, asked, told] {
        assert!(!page.contains("已更新交班狀態"));
    }
}
/// 沒有產生草稿時，事情做了，但結果要留意，不能和成功同一個樣子。
#[test]
fn draft_failure_stands_out() {
    let warn = "class=\"nd-feedback nd-warn\">注意　這次沒有產生草稿，已轉入人工交班。";
    let s = Site::new();
    assert!(s.form(&s.out, CaseId::Demo03, "action=generate&confirmed=true").contains(warn));
    let s = Site::bare();
    let page = s.form(&s.out, ID, "action=model&confirmed=true");
    assert!(page.contains(warn) && page.contains("尚未安裝已核對的本機模型或推論程式"));
}
/// 回覆以後輪到誰，要照那一刻的狀態說。
#[test]
fn reply_names_who_is_next() {
    for (decision, next) in [
        ("action=revise&text=請重新核對報告時限", "重新發布後接班者才看得到"),
        ("action=questionDecision&key=escalate&qid=EVAL-01-Q1&text=需確認實際追蹤時限", "要由教學管理者查核"),
    ] {
        let s = Site::new();
        let inc = s.login(Incoming);
        s.issue();
        s.form(&inc, ID, "action=read");
        s.form(&inc, ID, "action=ask&text=何時回查報告？");
        s.form(&inc, ID, decision);
        let page = s.form(&s.out, ID, "action=answer&qid=EVAL-01-Q1&text=已確認由小夜班值班者負責，接班後立即回查。");
        assert!(page.contains(next) && !page.contains("等接班者查看"), "{decision}");
    }
}
/// 改了字，原來勾的四項就取消了，存稿後要說。
#[test]
fn saving_a_changed_draft_says_checks_are_gone() {
    let s = Site::new();
    s.act(&s.out, ID, "generate", json!({"confirmed":true}));
    let draft = case_snapshot(&s.e, ID).draft;
    let save = |text: &str| s.form(&s.out, ID, &format!("action=edit&draft={}", url_encode(text)));
    assert!(save(&draft).contains("已儲存最新草稿。"));
    s.act(&s.out, ID, "check", json!({"key":"allergy","checked":true}));
    assert!(save(&format!("{draft}\n補充一句")).contains("原來勾的核對已取消，請重新核對。"));
}
/// 做完後要看得到結果，不能停在訊息被標題列蓋住的位置。
#[test]
fn backup_result_is_not_hidden_under_header() {
    let s = Site::new();
    let r = s.post(&s.admin, "/admin/data", "op=backup");
    let to = r.header("Location").unwrap();
    assert!(to.contains("msg=") && !to.contains('#'), "{to}");
}
/// 送出後會停在那一筆，訊息要寫在那一筆裡，留在頁首就看不到。
#[test]
fn message_is_beside_the_record() {
    let s = Site::new();
    let inc = s.login(Incoming);
    let go = |path: &str, body: &str| {
        let r = s.post(&s.admin, path, body);
        assert_eq!(r.status(), 303, "{body}");
        let to = r.header("Location").unwrap().to_owned();
        assert!(!to.contains("err="), "{to}");
        s.page(&s.admin, to.split('#').next().unwrap())
    };
    let beside = |page: &str, id: &str, text: &str| {
        assert_eq!(page.matches(text).count(), 1, "{id} {text}");
        let (before, after) = page.split_once(&format!("id=\"{id}\"")).unwrap();
        assert!(!before.contains(text) && after.split("<section").next().unwrap().contains(text), "{id} {text}");
    };
    assert_eq!(s.post(&inc, "/report", "kind=screen&bed=&body=按鈕按了沒有反應").status(), 303);
    let page = go("/admin/tickets", "no=1&steps=0&state=working&note=正在查看按鈕");
    beside(&page, "t1", "回報 1 已更新進度。");
    let page = go("/admin/tickets", "no=1&steps=1&state=closed&note=已重新啟動工作站");
    beside(&page, "t1", "回報 1 已結案。");
    beside(&go(INC, STOP), "i1", "事故 1 已登錄。");
    // 改看別的分頁時，那一筆不在畫面上，訊息回到頁首。
    let other = s.page(&s.admin, &format!("{INC}?tab=checked&at=1&msg=測試訊息"));
    assert_eq!(other.matches("測試訊息").count(), 1);
    s.issue();
    s.save(GOV, PAUSE);
    let id = url_encode(&case_snapshot(&s.e, ID).details.round.id);
    let hold = reviews::incident(&s.db, "template").unwrap().unwrap();
    let page = go("/admin/reviews", &format!("engine=template&hold={hold}&run={id}&edition=1&result=clear&note=逐欄核對原始來源相符"));
    beside(&page, "engine-template", "已登錄，受影響的稿全部查完了。");
}
/// 後台登出後要回得去前台。前台不放後台入口。
#[test]
fn back_login_links_to_front() {
    let s = Site::new();
    assert!(s.page("", "/admin/login").contains("<a href=\"/login\">到臨床交班登入</a>"));
    assert!(!s.page("", "/login").contains("/admin"));
}
/// 停用、回測和恢復要各自說清楚結果，不能都是「已記錄處理結果」。
#[test]
fn policy_change_says_what_happened() {
    let s = Site::new();
    s.issue();
    let go = |body: &str| {
        let r = s.post(&s.admin, GOV, body);
        let to = r.header("Location").unwrap().to_owned();
        assert!(!to.contains("err="), "{to}");
        s.page(&s.admin, to.split('#').next().unwrap())
    };
    assert!(go(PAUSE).contains("已停用 C 固定範本。"));
    assert!(go(TEST).contains("C 固定範本回測通過。"));
    let id = url_encode(&case_snapshot(&s.e, ID).details.round.id);
    review_one(&s, &id, 1);
    assert!(go(RESUME).contains("C 固定範本已恢復使用"));
}
/// 欄位前後多了空白時，說的版本和動作要和實際變更的一致。
#[test]
fn policy_message_matches_what_changed() {
    for (from, to, said) in [
        ("engine=template", "engine=model%20", "已停用 B 本機模型。"),
        ("action=pause", "action=pause%20", "已停用 C 固定範本。"),
    ] {
        let s = Site::new();
        let r = s.post(&s.admin, GOV, &PAUSE.replace(from, to));
        let page = s.page(&s.admin, r.header("Location").unwrap().split('#').next().unwrap());
        assert!(page.contains(said), "{to}");
    }
}
/// 回測沒有通過時還是停用，要用警示的樣子。
#[test]
fn failed_retest_stands_out() {
    let s = Site::bare();
    s.save(GOV, &PAUSE.replace("template", "model"));
    let r = s.post(&s.admin, GOV, &TEST.replace("template", "model"));
    let page = s.page(&s.admin, r.header("Location").unwrap().split('#').next().unwrap());
    assert!(page.contains("data-s=\"warn\" role=\"status\"><span>注意　回測還沒有全部通過，維持停用。"));
}
/// 同一份追查送兩次，第二次沒有存。頁面從最上面開始，原因也要在最上面。
#[test]
fn repeated_review_error_is_at_the_top() {
    let s = Site::new();
    s.issue();
    s.save(GOV, PAUSE);
    let hold = reviews::incident(&s.db, "template").unwrap().unwrap();
    let id = url_encode(&case_snapshot(&s.e, ID).details.round.id);
    let form = format!("engine=template&hold={hold}&run={id}&edition=1&result=clear&note=逐欄核對原始來源相符");
    s.save("/admin/reviews", &form);
    let r = s.post(&s.admin, "/admin/reviews", &form);
    assert_eq!(r.status(), 409);
    let page = String::from_utf8(r.body().to_vec()).unwrap();
    assert!(page.split_once("id=\"status\"").unwrap().0.contains("剛才已經有人登錄"));
}
/// 13 床分批核對時，說得出核對了幾床、還有幾床。
#[test]
fn downtime_beds_say_how_many_are_left() {
    let s = Site::new();
    s.save(INC, STOP);
    let form = format!("op=beds&no=1&steps=0&{}=yes&{}=yes", CaseId::Eval01.as_str(), CaseId::Eval02.as_str());
    let r = s.post(&s.admin, INC, &form);
    let page = s.page(&s.admin, r.header("Location").unwrap().split('#').next().unwrap());
    assert!(page.contains("事故 1 已核對 2／13 床，還有 11 床。"));
}
/// 交給下一班時，要說清楚接手前還是原負責人的事。
#[test]
fn transfer_says_who_keeps_watching() {
    let s = Site::new();
    let (inc, exe) = (s.login(Incoming), s.login(Executor));
    drive_to_phase(&s.e, ID, Phase::Tasks, &s.out, &inc, &exe);
    let task = case_snapshot(&s.e, ID).tasks[0].id.to_string();
    let soon = clinical::taipei_date(ISO8601::now_ms() + 86_400_000);
    let page = s.form(&exe, ID, &format!("action=track&tid={}&key=transfer&due=08:00&dueDate={soon}&shift=大夜班&backupShift=白班&result=報告還沒回傳，請下一班追蹤", url_encode(&task)));
    assert!(page.contains("下一班確認接手前，請原負責人繼續追蹤。"));
}
/// 剛做過隔離回測，AI 清冊不能還寫沒有重測過。沒測過的那一個照舊。
#[test]
fn inventory_shows_the_isolated_retest() {
    let s = Site::new();
    s.issue();
    let row = |name: &str| {
        let page = s.page(&s.admin, "/admin/rules");
        page.split("<tr>").find(|r| r.contains(name)).unwrap().split("</tr>").next().unwrap().to_owned()
    };
    assert!(row("C 固定範本<small>").contains("還沒登錄過"));
    s.save(GOV, PAUSE);
    assert!(row("C 固定範本<small>").contains("還沒登錄過"));
    s.save(GOV, TEST);
    let c = row("C 固定範本<small>");
    assert!(c.contains("停用後隔離回測通過") && !c.contains("還沒登錄過"));
    assert!(row("B 本機模型<small>").contains("還沒登錄過"));
    // 之後又登錄了整套重測時，以比較新的那一次為準。
    s.save("/admin/routine", "job=model&note=固定題和規則都重跑過");
    assert!(!row("C 固定範本<small>").contains("停用後隔離回測通過"));
}
/// 稽核紀錄的對象要看得懂，不能直接寫設定的英文代碼。
#[test]
fn audit_names_the_setting() {
    let s = Site::new();
    let page = s.page(&s.admin, "/admin/settings");
    let was = field(&page, "name=\"was.accept-minutes\" value=\"").to_owned();
    s.save("/admin/settings", &format!("was.accept-minutes={was}&accept-minutes=60"));
    let page = s.page(&s.admin, "/admin/audit");
    let row = page.split("<tr").find(|r| r.contains("變更設定")).unwrap().split("</tr>").next().unwrap();
    assert!(row.contains("交班提醒") && !row.contains("accept-minutes"), "{row}");
}
/// 擋下的原因要照真正錯在哪裡分類。舉例和引號裡的稿件內容，不能拿來當原因。
#[test]
fn blocked_causes_follow_what_was_wrong() {
    let ask = "請改回原文，寫理由也不能發布。";
    let cases = [
        ("退回後稿件沒有更動。請在「覆核與修改說明」另寫一行「保留」和查核依據，例如「保留 過敏欄已再查過原件」。".into(), "沒有寫依據"),
        ("請補回 W01、W02 的原文及引用。確認要保留時，在「覆核與修改說明」每項寫一行代號和依據。\nW01　B 欄　過敏".into(), "沒有寫依據"),
        (format!("S 欄的時間、數量、單位、部位或狀態與 ［X］ 不符。來源「68 歲，左側胸痛」，稿件「69 歲，左側胸痛」。{ask}"), "數值或時間"),
        (format!("S 欄的時間、數量、單位、部位或狀態與 ［X］ 不符。來源「左側胸痛」，稿件「右側胸痛」。{ask}"), "左右或否定"),
        (format!("S 欄的檢查內容或待回報狀態與 ［X］ 不符。來源「報告尚未回傳」，稿件「報告已回傳」。{ask}"), "左右或否定"),
        (format!("S 欄的檢查內容或待回報狀態與 ［X］ 不符。來源「14:30 收集的尿液尚待讀取量杯刻度」，稿件「14:30」。{ask}"), "漏了來源內容"),
        (format!("A 欄的時間、數量、單位、部位或狀態與 ［X］ 不符。來源「可自行走到洗手間」，稿件沒有這句。{ask}"), "漏了來源內容"),
        (format!("B 欄的用藥異動或過敏警示與 ［X］ 不符。來源「本班用藥單沒有新增藥品」，稿件沒有這句。{ask}"), "漏了來源內容"),
        (format!("B 欄的用藥異動或過敏警示與 ［X］ 不符。來源「過敏欄記載乳膠過敏」，稿件沒有這句。{ask}"), "過敏"),
        (format!("A 欄「有壓痛」和來源「沒有壓痛」意思相反。{ask}"), "左右或否定"),
        ("A 欄「過敏欄記載盤尼西林過敏」裡的「盤尼西林」沒有對應到原始紀錄，不能寫進稿件。請整句刪除。".into(), "寫了來源沒有的內容"),
        ("稿件的 36.80 和來源的 36.8 數值相同，但小數位數不同。漏看小數點可能誤讀成原來的 10 倍，例如368。".into(), "數值或時間"),
        ("S 欄「下午仍咳嗽」沒有寫來源代碼。請補上代碼，再照原文核對。".into(), "引用不對"),
        ("R 欄提到「小夜班責任護理師須查詢報告」，請補上對應的 DEMO-01-S3。 R 欄需附本版來源。缺資料請填「待確認」及原因。".into(), "引用不對"),
        ("S 欄「體溫 38 °C」要有來源才能寫。請只刪掉這一段，來源的原文要留著。".into(), "寫了來源沒有的內容"),
        ("請整理成五欄 ISBAR，再逐欄核對來源。".into(), "未完成核對"),
    ];
    for (text, want) in &cases {
        assert_eq!(audit::causes(text), [*want], "{text}");
    }
    // 一次有兩項時各算一次，順序固定。
    assert_eq!(audit::causes(&format!("{} {}", cases[9].0, cases[2].0)), ["數值或時間", "左右或否定"]);
    assert!(audit::CAUSES.iter().all(|name| !name.contains('、')));
}
#[test]
fn unchanged_draft_after_return_is_not_counted_as_allergy() {
    let s = Site::new();
    let inc = s.login(Incoming);
    s.issue();
    s.form(&inc, ID, "action=revise&text=請補上家屬聯絡的時間");
    for k in ReviewKey::ALL {
        s.act(&s.out, ID, "check", json!({"key":k.as_str(),"checked":true}));
    }
    let r = post_action(&s.e, &s.out, ID, "approve", r#"{"staffId":"RN-D01"}"#);
    assert!(String::from_utf8_lossy(r.body()).contains("退回後稿件沒有更動"));
    let usage = handoff_core::office::usage::collect(s.path(), 0).unwrap();
    assert_eq!(usage.causes, vec![("沒有寫依據".to_owned(), 1)]);
}
/// 選了 2、3 級，狀態卻還是待判級，系統不會停用。存檔時要說清楚，評閱者才不會以為已經停了。
#[test]
fn severe_grade_without_verdict_warns_it_is_not_stopped() {
    let s = Site::new();
    let rate = |revision: usize, status: &str| {
        // 和真的頁面一樣，帶上目前存著的版本。
        let page = s.page(&s.admin, "/admin/kpi/EVAL-01?scope=template");
        let now = |key: &str| url_encode(field(&page, &format!("name=\"{key}\" type=\"text\" value=\"")));
        let (model, prompt) = (now("modelVersion"), now("promptVersion"));
        let form = format!("revision={revision}&scope=template&engine=template&evaluator=QA&modelVersion={model}&promptVersion={prompt}&confirmed.text=交班稿全文&confirmed.grade=3&confirmed.status={status}&confirmed.reason=漏列重要警示");
        let r = s.post(&s.admin, "/admin/kpi/EVAL-01", &form);
        assert_eq!(r.status(), 303);
        let to = r.header("Location").unwrap().to_owned();
        assert!(!to.contains("err="), "{to}");
        s.page(&s.admin, &to)
    };
    let engine = || {
        let (model, prompt) = handoff_core::governance::version("template").unwrap();
        database::status(&s.db, "template", model, prompt).unwrap().1
    };
    let page = rate(0, "");
    assert_eq!(engine(), "active");
    assert!(page.contains("注意　已儲存，但沒有停用這個起草版本。") && page.contains("ke-feedback nd-warn"));
    // 換了版本時舊的判級會清掉。這次的判級沒留下，也要說。
    let r = s.post(&s.admin, "/admin/kpi/EVAL-01", "revision=1&scope=template&engine=template&modelVersion=別的版本&confirmed.text=交班稿全文&confirmed.grade=3&confirmed.status=graded&confirmed.reason=漏列重要警示");
    let page = s.page(&s.admin, r.header("Location").unwrap());
    assert!(page.contains("這次的判級沒有留下"));
    assert_eq!(engine(), "active");
    let page = rate(2, "graded");
    assert_eq!(engine(), "paused");
    assert!(page.contains("這個起草版本目前停用") && !page.contains("注意　已儲存"));
}
/// 第 1 週固定題有漏轉，修好重跑沒有漏轉就能開始，也能送審。決定表、勾選項和停用表要講同一件事。
#[test]
fn week_one_leak_can_go_on_after_a_clean_rerun() {
    let s = Site::new();
    let value = s.page(&s.admin, "/admin/safety/value");
    assert!(value.contains("或固定題最後一次重跑仍有漏轉") && value.contains("固定題最後一次重跑沒有漏轉"));
    assert!(!value.contains("任一種做法發生漏轉") && !value.contains("這一階段沒有發生漏轉"));
    let policy = s.page(&s.admin, GOV);
    assert!(policy.contains("修好後重跑十二題，沒有漏轉就可以開始"));
    assert!(policy.contains("開始試行後，該轉給人卻沒轉，或沒有核准就發布"));
}
