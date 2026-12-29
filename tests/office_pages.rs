//! 直接送工作站使用的 HTTP 請求。每個情境有獨立的合成資料庫，站內共用登入。
#[path = "office_pages/access.rs"]
mod access;
mod common;
#[path = "office_pages/invalid.rs"]
mod invalid;
#[path = "office_pages/inventory.rs"]
mod inventory;
#[path = "office_pages/log.rs"]
mod log;
#[path = "office_pages/operations.rs"]
mod operations;
#[path = "office_pages/policy.rs"]
mod policy;

use common::{case_snapshot, login_cookie, mk_form, mk_get, mk_post, new_engine, TempDir};
use handoff_core::{
    database,
    engine::{url_encode, HttpResponse, ServerEngine},
    office::{
        accounts, audit, backups,
        config::{Config, SPECS},
        notices, reviews, routine, tickets,
    },
    render::office::{accounts::RIGHTS, ai::RULES},
    workflow::Workflow,
    CaseId::{self, *},
    CaseState, Phase, Portal, ReviewKey,
    Role::{self, *},
    ISO8601,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{cell::OnceCell, fs, path::Path, sync::Arc};
const FRONT: [Role; 3] = [Outgoing, Incoming, Executor];
const BED: CaseId = Eval01;
const MIN: i64 = 60_000;
const DAY: i64 = 1440 * MIN;
const DRAFT: &str = "家屬已領取衛教單張";
const SOURCE: &str = "放射科正式報告尚未回傳";
const QUESTION: &str = "請查詢回診衛教的交接安排";
const ANSWER: &str = "小夜班會到床邊補充說明";
const REPORT: &str = "kind=draft&bed=EVAL-01&body=請核對交班內容的版本";
const WORK: &str = "no=1&steps=0&state=working&note=安排值班主管覆核";
const NOTICE: &str = "op=publish&level=warn&title=系統提醒&body=請先保存草稿";
const DISABLE: &str = "op=disable&role=executor&why=教學輪班結束";
const KPI: &str = "revision=0&batch=Trial&attempt=2&scope=template&engine=template&evaluator=QA01";
const RISK: &str = "revision=0&risk=A01&decision=降低&owner=RN01&residual=可能漏列";
const HUMAN: &str = "revision=0&op=start&mode=practice&stage=before&experience=undisclosed&code=";
const DRILL: &str = "revision=0&op=start&risk=A01&actor=RN01&mode=offline&stage_EVAL-01=published&sla=20";
const PAUSE: &str = "engine=template&action=pause&case=EVAL-01&reason=須逐床核對來源";
const RETEST: &str = "engine=template&action=retest&case=EVAL-01&reason=逐床回查完成&tester=QA-1";
const RESUME: &str = "engine=template&action=resume&reason=已完成獨立重測&reviewer=QA-2&fixedEvidence=固定案例逐欄相符&freshEvidence=新增案例比對通過&residualRisk=僅限合成教學並由值班主管每日抽查&signed=yes&accepted=yes&confirm=ward.admin";

fn temp() -> TempDir {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("office-pages");
    TempDir::new(base.to_str().unwrap())
}

struct Site {
    e: Box<ServerEngine>,
    db: Connection,
    cookies: [OnceCell<String>; 5],
    dir: TempDir,
}

fn text(r: &HttpResponse) -> &str {
    std::str::from_utf8(r.body()).unwrap()
}
fn loc(r: &HttpResponse) -> &str {
    r.header("Location").unwrap_or("")
}
fn ok(r: &HttpResponse) -> bool {
    r.status() == 200 || (r.status() == 303 && (loc(r).contains("msg=") || loc(r).contains("saved=")))
}
fn summary(r: &HttpResponse) -> String {
    let body = text(r);
    let problem = body.split_once("role=\"alert\"").map_or(body, |p| p.1);
    format!(
        "HTTP {} {} {}",
        r.status(),
        loc(r),
        problem.chars().take(240).collect::<String>()
    )
}
#[track_caller]
fn status(r: &HttpResponse, n: u16) {
    assert_eq!(r.status(), n, "{}", summary(r));
}
#[track_caller]
fn attr<'a>(html: &'a str, prefix: &str) -> &'a str {
    html.split_once(prefix)
        .unwrap_or_else(|| panic!("缺少 {prefix}"))
        .1
        .split('"')
        .next()
        .unwrap()
}
#[track_caller]
fn section<'a>(html: &'a str, id: &str) -> &'a str {
    html.split_once(&format!("id=\"{id}\""))
        .unwrap_or_else(|| panic!("缺少 #{id}"))
        .1
        .split("</section>")
        .next()
        .unwrap()
}

impl Site {
    fn new() -> Self {
        Self::open(temp())
    }
    fn open(dir: TempDir) -> Self {
        // 沿用共用的開站方法，指定正式 C 範本，避免測到測試用的 n8n 代替品。
        let e = Box::new(new_engine(
            &dir,
            Some(Arc::new(handoff_core::generation::template)),
            None,
        ));
        let db = database::open(dir.path()).unwrap();
        Self {
            e,
            db,
            cookies: Default::default(),
            dir,
        }
    }
    fn cookie(&self, r: Role) -> &str {
        self.cookies[r.idx()].get_or_init(|| login_cookie(&self.e, r, r.portal()))
    }
    fn get(&self, role: Role, path: &str) -> HttpResponse {
        self.e.handle(&mk_get(path, self.cookie(role), ""))
    }
    #[track_caller]
    fn page(&self, role: Role, path: &str) -> String {
        let r = self.get(role, path);
        assert_eq!(r.status(), 200, "{role:?} {path} {}", summary(&r));
        text(&r).to_owned()
    }
    fn form(&self, role: Role, path: &str, body: &str) -> HttpResponse {
        self.e.handle(&mk_form(path, self.cookie(role), body.as_bytes()))
    }
    #[track_caller]
    fn save(&self, role: Role, path: &str, body: &str) -> String {
        let r = self.form(role, path, body);
        assert!(ok(&r) && r.status() == 303, "{path} {}", summary(&r));
        loc(&r).to_owned()
    }
    fn post(&self, role: Role, path: &str, v: Value) -> HttpResponse {
        self.e
            .handle(&mk_post(path, self.cookie(role), v.to_string().as_bytes()))
    }
    fn rev(&self, id: CaseId) -> i64 {
        self.e.get_cases_snapshot().2[id.idx()]
    }
    fn case(&self, id: CaseId) -> CaseState {
        case_snapshot(&self.e, id)
    }
    fn act(&self, r: Role, id: CaseId, action: &str, payload: Value) -> HttpResponse {
        let path = format!("{}api/action", r.portal().path());
        self.post(
            r,
            &path,
            json!({"id":id.as_str(),"action":action,"revision":self.rev(id),"payload":payload}),
        )
    }
    #[track_caller]
    fn apply(&self, r: Role, id: CaseId, action: &str, payload: Value) {
        let res = self.act(r, id, action, payload);
        assert_eq!(res.status(), 200, "{r:?} {id:?} {action} {}", summary(&res));
    }
    fn prepare(&self, id: CaseId) {
        self.apply(Outgoing, id, "generate", json!({"confirmed":true}));
        let c = self.case(id);
        assert_eq!(c.phase, Phase::Review);
        assert_eq!(c.details.round.engine, "template");
        assert!(!c.manual && !c.draft.is_empty());
    }
    fn check(&self, id: CaseId) {
        for k in ReviewKey::ALL {
            self.apply(Outgoing, id, "check", json!({"key":k.as_str(),"checked":true}));
        }
    }
    fn approve(&self, id: CaseId, why: &str) -> HttpResponse {
        self.act(
            Outgoing,
            id,
            "approve",
            json!({"staffId":"RN-D01","reviewNote":why}),
        )
    }
    fn publish(&self, id: CaseId) {
        self.prepare(id);
        self.check(id);
        status(&self.approve(id, ""), 200);
        assert_eq!(self.case(id).phase, Phase::Receive);
    }
    fn accept(&self, id: CaseId) {
        self.apply(Incoming, id, "read", json!({}));
        self.apply(Incoming, id, "accept", json!({"staffId":"RN-E01"}));
        assert_eq!(self.case(id).phase, Phase::Tasks);
    }
    // 四種原文各有不同的標記。先確認真的寫入，避免用空白資料測出假陰性。
    fn answered(&self) {
        self.prepare(BED);
        let draft = format!("{}\n{DRAFT}。", self.case(BED).draft);
        self.apply(Outgoing, BED, "edit", json!({"text":draft}));
        self.check(BED);
        status(&self.approve(BED, "N01 本班親自交給家屬"), 200);
        self.apply(Incoming, BED, "read", json!({}));
        self.apply(Incoming, BED, "ask", json!({"key":"R","text":QUESTION}));
        self.apply(Outgoing, BED, "answer", json!({"id":"EVAL-01-Q1","text":ANSWER}));
        let c = self.case(BED);
        assert!(c.versions[0].text.contains(DRAFT) && c.sources.iter().any(|s| s.text.contains(SOURCE)));
        assert_eq!(c.questions[0].text, QUESTION);
        assert_eq!(c.questions[0].answer, ANSWER);
        assert!(c.versions[0].questions.is_empty());
    }
    fn audit(&self) -> Vec<audit::Entry> {
        audit::search(&self.db, &audit::Filter::default(), 1000, 0)
            .unwrap()
            .1
    }
    fn count(&self, sql: &str) -> i64 {
        self.db.query_row(sql, [], |r| r.get(0)).unwrap()
    }
    fn copies(&self) -> Vec<backups::Item> {
        backups::list(self.dir.path()).unwrap()
    }
    fn config(&self, k: &str, v: &str) {
        self.save(Admin, "/admin/settings", &format!("{k}={v}"));
        assert_eq!(Config::load(&self.db).unwrap().get(k), v);
    }
    fn policy(&self) -> (i64, String) {
        let (model, prompt) = handoff_core::governance::version("template").unwrap();
        database::status(&self.db, "template", model, prompt).unwrap()
    }
    fn govern(&self, body: &str, expected: &str) {
        let seq = self.policy().0;
        self.save(Admin, "/admin/governance", &format!("{body}&seq={seq}"));
        assert_eq!(self.policy(), (seq + 1, expected.to_string()));
    }
    fn review(&self, index: usize) -> String {
        let docs = database::publications(self.dir.path(), None).unwrap();
        let p = &docs[index];
        let hold = reviews::incident(&self.db, "template").unwrap().unwrap_or(0);
        format!(
            "engine=template&hold={hold}&run={}&edition={}&result=clear&note=逐欄對照交班原件",
            url_encode(&p.run.id),
            p.version
        )
    }
    fn reset(&self) -> String {
        format!(
            "scope=EVAL-01&mode=handoff-and-timer&boot={}&confirm=EVAL-01&rev.EVAL-01={}",
            self.e.boot_id,
            self.rev(BED)
        )
    }
    fn restore(&self) -> String {
        let list = self.page(Admin, "/admin/data");
        let key = attr(&list, "restorePreview=").split('#').next().unwrap();
        let h = self.page(Admin, &format!("/admin/data?restorePreview={key}"));
        let f = h
            .split_once("action=\"/admin/restore-reset\"")
            .unwrap()
            .1
            .split("</form>")
            .next()
            .unwrap();
        let mut body = String::new();
        for input in f.split("<input type=\"hidden\" name=\"").skip(1) {
            body += &format!(
                "{}={}&",
                input.split('"').next().unwrap(),
                url_encode(attr(input, "value=\""))
            );
        }
        body + &format!("confirm={}", url_encode(attr(f, "data-restore-expected=\"")))
    }
    // 比較每一張業務資料表的完整列。拒絕事件本身仍應允許寫進稽核紀錄。
    /// 任何一張表裡有沒有看不見的控制字元。換行和定位字元不算。
    fn hidden_characters(&self) -> bool {
        let raw = handoff_core::backup::export(self.dir.path()).unwrap();
        let doc: Value = serde_json::from_slice(&raw).unwrap();
        fn dirty(v: &Value) -> bool {
            match v {
                Value::String(s) => s.contains("\\u0001") || s.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')),
                Value::Array(a) => a.iter().any(dirty),
                Value::Object(o) => o.values().any(dirty),
                _ => false,
            }
        }
        dirty(&doc["tables"])
    }
    fn state(&self) -> Vec<u8> {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        let sql = "SELECT name FROM sqlite_master WHERE type='table'
                   AND name NOT LIKE 'sqlite_%' AND name!='audit' ORDER BY name";
        let tables: Vec<String> = self
            .db
            .prepare(sql)
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        for table in tables {
            let filter = if table == "settings" {
                " WHERE name!='office/audit-head'"
            } else {
                ""
            };
            let mut stmt = self
                .db
                .prepare(&format!("SELECT * FROM \"{table}\"{filter} ORDER BY rowid"))
                .unwrap();
            let n = stmt.column_count();
            let mut rows = stmt.query([]).unwrap();
            hash.update(table);
            while let Some(row) = rows.next().unwrap() {
                for i in 0..n {
                    let val = row.get_ref(i).unwrap();
                    match val {
                        rusqlite::types::ValueRef::Blob(b) | rusqlite::types::ValueRef::Text(b) => {
                            hash.update(b.len().to_le_bytes());
                            hash.update(b);
                        }
                        _ => hash.update(format!("{val:?}")),
                    }
                }
            }
        }
        hash.update(format!("{:?}", self.copies()));
        hash.finalize().to_vec()
    }
}
fn login(s: &Site, role: Role, password: &str) -> HttpResponse {
    let data = json!({"role":role.as_str(),"username":role.username(),"password":password});
    s.e.handle(&mk_post(
        &format!("{}api/login", role.portal().path()),
        "",
        data.to_string().as_bytes(),
    ))
}

fn no_clinical(body: &str, route: &str) {
    for secret in [DRAFT, SOURCE, QUESTION, ANSWER] {
        assert!(!body.contains(secret), "{route} 出現原文 {secret}");
    }
}
