//! 後台的路由，以及登入、登出、查閱和下載怎麼寫進稽核紀錄。
use super::{
    audit, bad, err, parse_query_bytes, url_encode, Config, Event, HttpRequest, HttpResponse, ServerEngine,
    SessionEntry, SyncDispatch, BAD_LOG,
};
use crate::{
    database,
    office::{accounts, backups, config, field as get, health, incidents, notices, reviews, routine, tickets},
    render, AppError, CaseId, Portal, Role, ISO8601,
};
use sha2::{Digest, Sha256};

type Form = [(String, String)];
/// 同一次登入重看同一床，十分鐘內只記一次。
pub(super) const VIEW_GAP: i64 = 10 * 60_000;
/// 改稿和勾選的紀錄。寫入的地方在 `commit_edit`。
pub(super) const EDITED: &str = "修改草稿或勾選核對";
/// 只有教學管理者能開的頁面。系統監看員看得到總覽、稽核紀錄和系統狀態。
const ADMIN_ONLY: Option<&str> = Some("這一頁只開放給教學管理者。");

impl SessionEntry {
    pub(super) fn over(&self, now_ms: i64, idle_ms: i64) -> bool {
        self.until_ms <= now_ms || idle_ms > 0 && now_ms - self.last_ms >= idle_ms
    }
}
/// 登入工作階段的短代號。看得出是同一次登入，反推不出登入憑證。
pub(super) fn short_id(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.as_bytes()))[..8].to_owned()
}

/// 給畫面看的登入狀況。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Online {
    pub id: String,
    pub role: Role,
    pub started_ms: i64,
    pub last_ms: i64,
    pub until_ms: i64,
    pub own: bool,
}

/// 後台下載的檔案。有人下載過什麼，稽核紀錄要查得到。
const DOWNLOADS: [(&str, &str); 9] = [
    ("/admin/backup.json", "完整備份"),
    ("/admin/metrics.json", "去識別評估數據"),
    ("/admin/audit.csv", "稽核紀錄"),
    ("/admin/triage.csv", "床位清單"),
    ("/admin/quality.json", "驗收摘要"),
    ("/admin/eval-cases.json", "十個合成案例"),
    ("/admin/safety/export.json", "風險與演練紀錄"),
    ("/admin/safety/batch.json", "模型試跑原件"),
    ("/admin/golden/export.json", "黃金測試原件"),
];
/// 後台原本就有的寫入動作。新的頁面自己在同一筆交易裡記。
const CHANGES: [(&str, &str, &str); 9] = [
    ("/admin/governance", "ai", "變更起草版本"),
    ("/admin/kpi/", "quality", "儲存評分"),
    ("/admin/api/evaluations/", "quality", "儲存評分"),
    ("/admin/safety", "quality", "登錄風險或演練"),
    ("/admin/golden/run", "quality", "執行黃金測試"),
    ("/admin/reset", "data", "清除床位進度"),
    ("/admin/api/reset", "data", "清除床位進度"),
    ("/admin/restore-reset", "data", "還原清除前進度"),
    ("/admin/import", "data", "匯入舊版進度"),
];

const UNKNOWN: &str = "不認得這個動作，沒有做任何變更。請重新整理頁面再試。";
/// 後台自己的表單：路徑、沒成功時紀錄上怎麼寫、認得的欄位。設定的欄位看 `config::SPECS`。
/// 同一頁有好幾種動作時，各自的欄位在 `OPS`。
const FORMS: [(&str, &str, &[&str]); 10] = [
    ("/accounts", "變更帳號或登入", &[]),
    ("/notices", "發布或撤下公告", &[]),
    ("/tickets", "處理問題回報", &["no", "steps", "state", "note"]),
    ("/incidents", "處理事故", &[]),
    ("/settings", "變更設定", &[]),
    ("/data", "建立或核對備份", &[]),
    ("/reviews", "登錄停版追查", &["engine", "hold", "run", "edition", "seen", "result", "note"]),
    ("/routine", "登錄定期檢查", &["job", "note"]),
    ("/drafts", "登錄稿件複查", &["id", "v", "seen", "result", "note"]),
    ("/report", "回報問題", &["kind", "bed", "opened", "body"]),
];

const OPS: [(&str, &str, &[&str]); 15] = [
    ("/incidents", "create", &["kind", "level", "bed", "date", "time", "body", "action", "opened", "ticket", "run", "v"]),
    ("/incidents", "update", &["no", "steps", "note"]),
    ("/incidents", "beds", &["no", "steps"]),
    ("/incidents", "close", &["no", "steps", "cause", "fix", "owner", "due"]),
    ("/incidents", "check", &["no", "steps", "note"]),
    ("/accounts", "disable", &["role", "why"]),
    ("/accounts", "enable", &["role", "why"]),
    ("/accounts", "unlock", &["role"]),
    ("/accounts", "sign-out", &["role"]),
    ("/accounts", "end-session", &["session"]),
    ("/accounts", "end-all", &[]),
    ("/notices", "publish", &["level", "title", "body", "date", "time"]),
    ("/notices", "close", &["no"]),
    ("/data", "verify", &["name"]),
    ("/data", "backup", &[]),
];

impl ServerEngine {
    /// 開站時讀設定，把舊版的歷程抄進稽核紀錄，補今天的自動備份。
    pub(super) fn open_office(&self) -> Result<(), AppError> {
        let db = database::open(&self.data_dir)?;
        let cfg = Config::load(&db)?;
        {
            let mut s = self.lock();
            s.config = cfg.clone();
            audit::backfill(&db, &s.cases)?;
        }
        drop(db);
        self.note(&Event { kind: "system", action: "工作站啟動", detail: &format!("版本 {}，{} 修訂", env!("CARGO_PKG_VERSION"), crate::REVISION), ..Default::default() });
        self.daily_backup();
        Ok(())
    }
    pub(super) fn note_stop(&self) {
        self.note(&Event { kind: "system", action: "工作站關閉", ..Default::default() });
    }
    /// 主程式每隔一段時間呼叫一次。今天已經備份過就什麼都不做。
    pub fn daily_backup(&self) {
        let cfg = self.lock().config.clone();
        if let Err(problem) = backups::daily(&self.data_dir, &cfg) {
            self.note(&Event { kind: "data", action: "自動備份", outcome: "failed", detail: &problem.message, ..Default::default() });
        }
    }
    /// 稽核寫不進去時不擋使用者，但要留下訊息，系統狀態頁會顯示紀錄對不上。
    fn note(&self, ev: &Event<'_>) {
        if let Err(problem) = audit::record(&self.data_dir, ev) {
            eprintln!("稽核紀錄沒有寫成功：{}", problem.message);
        }
    }
    /// 這個請求是誰送的。只看不改，不會延長登入時間。
    fn whom(&self, req: &HttpRequest<'_>, portal: Portal) -> Option<(Role, String)> {
        let token = Self::tok(req.cookie, portal)?;
        self.lock().sessions.get(token).map(|s| (s.user, s.id.clone()))
    }
    pub(super) fn note_close(&self, entry: &SessionEntry, label: &str) {
        let action = match label {
            l if l.starts_with("登入逾期") => "逾時自動登出",
            l if l.starts_with("切換帳號") => "換角色登出",
            l if l.starts_with("管理者") => "由管理者登出",
            _ => "登出",
        };
        self.note(&Event {
            kind: "signin",
            action,
            actor: Some(entry.user),
            session: &entry.id,
            target: entry.user.username(),
            ..Default::default()
        });
    }

    /// 核對帳號密碼，順便處理停用、鎖定和紀錄。失敗的說明不分辨是帳號還是密碼錯。
    pub(super) fn admit(&self, portal: Portal, role: &str, username: &str, password: &str) -> Result<Role, AppError> {
        let known = Role::parse(role).filter(|r| portal.allows_role(*r) && r.username() == username);
        let Some(role) = known else {
            // 打錯的帳號可能其實是密碼，不寫進紀錄。
            self.note(&Event { kind: "signin", action: accounts::REFUSED, target: "未知帳號", outcome: "failed", ..Default::default() });
            return Err(err(401, "BAD_LOGIN", BAD_LOG));
        };
        let refuse = |action: &str, outcome: &str, detail: &str| {
            self.note(&Event { kind: "signin", action, target: role.username(), outcome, detail, ..Default::default() })
        };
        let db = database::open(&self.data_dir)?;
        let cfg = Config::load(&db)?;
        if portal == Portal::Front && !cfg.on("front-open") {
            refuse("前台暫停時嘗試登入", "denied", "");
            return Err(err(503, "FRONT_CLOSED", "前台目前暫停使用。請先用資料夾裡的「停機備援交班單」交班，恢復時間請洽教學管理者。"));
        }
        let account = accounts::find(&db, role)?;
        if account.disabled {
            refuse("停用中的帳號嘗試登入", "denied", "");
            return Err(err(403, "ACCOUNT_DISABLED", "這個帳號目前停用，請洽教學管理者。"));
        }
        if let Some(until) = accounts::locked_until(&db, role, &cfg, ISO8601::now_ms())? {
            refuse("鎖定中的帳號嘗試登入", "denied", "");
            return Err(err(429, "ACCOUNT_LOCKED", locked_text(until)));
        }
        if !Self::ct_eq(password, portal.password()) {
            refuse(accounts::REFUSED, "failed", "密碼不正確");
            if let Some(until) = accounts::locked_until(&db, role, &cfg, ISO8601::now_ms())? {
                refuse("連續登入失敗，鎖定帳號", "denied", "");
                return Err(err(429, "ACCOUNT_LOCKED", locked_text(until)));
            }
            return Err(err(401, "BAD_LOGIN", BAD_LOG));
        }
        Ok(role)
    }
    pub(super) fn note_signin(&self, role: Role, session: &str) {
        self.note(&Event {
            kind: "signin",
            action: accounts::SIGNED_IN,
            actor: Some(role),
            session,
            target: role.username(),
            ..Default::default()
        });
    }

    /// 看過或改過哪一床。同一次登入同一床十分鐘內只記一次。
    fn note_once(&self, req: &HttpRequest<'_>, portal: Portal, id: CaseId, kind: &str, action: &str) {
        let Some((role, session)) = self.whom(req, portal) else { return };
        let now = ISO8601::now_ms();
        let last = self.lock().viewed.insert((format!("{session}/{action}"), id), now);
        if last.is_none_or(|at| now - at >= VIEW_GAP) {
            self.note(&Event { kind, action, actor: Some(role), session: &session, target: id.as_str(), ..Default::default() });
        }
    }

    /// 看過稽核紀錄這件事也要記，同一次登入十分鐘內只記一次。
    fn note_seen(&self, req: &HttpRequest<'_>, action: &str) {
        let Some((role, session)) = self.whom(req, Portal::Back) else { return };
        let now = ISO8601::now_ms();
        // 和查閱床位共用同一張表，借用不會單獨出現在後台的鍵。
        let last = self.lock().viewed.insert((format!("{session}/{action}"), CaseId::Demo01), now);
        if last.is_none_or(|at| now - at >= VIEW_GAP) {
            self.note(&Event { kind: "system", action, actor: Some(role), session: &session, ..Default::default() });
        }
    }

    /// 後台原有的寫入動作要記什麼。處理之前先掛好，寫入資料的交易會一起存。
    fn upcoming(&self, req: &HttpRequest<'_>) -> Option<audit::Waiting> {
        let path = req.url.split('?').next().unwrap_or("");
        if req.method != "POST" || !path.starts_with("/admin/") {
            return None;
        }
        let (prefix, kind, action) = CHANGES.iter().find(|(p, ..)| path == *p || p.ends_with('/') && path.starts_with(p) || *p == "/admin/safety" && path.starts_with("/admin/safety/"))?;
        let (actor, session) = match self.whom(req, Portal::Back) {
            Some((role, session)) => (Some(role), session),
            None => (None, String::new()),
        };
        let form = if Self::is_mime(req.content_type, "application/x-www-form-urlencoded") { parse_query_bytes(req.body) } else { Vec::new() };
        let (target, detail) = match *prefix {
            "/admin/governance" => (
                get(&form, "engine").to_owned(),
                match get(&form, "action") {
                    "pause" => "停用",
                    "retest" => "隔離回測",
                    "resume" => "簽認並恢復",
                    _ => "",
                },
            ),
            "/admin/reset" => (get(&form, "scope").to_owned(), if get(&form, "mode") == "handoff-and-timer" { "交班紀錄與計時" } else { "只清計時" }),
            "/admin/restore-reset" => (get(&form, "scope").to_owned(), ""),
            "/admin/api/reset" => {
                let body = super::Json::parse(req.body).ok();
                let text = |key: &str| body.as_ref().and_then(|b| b.jstr(key)).unwrap_or("").to_owned();
                (if text("scope") == "all" { "all".into() } else { text("id") }, if text("mode") == "handoff-and-timer" { "交班紀錄與計時" } else { "只清計時" })
            }
            _ => (path.rsplit('/').next().unwrap_or("").to_owned(), ""),
        };
        let known = |t: &str| t == "all" || matches!(t, "model" | "template" | "human" | "drill" | "value" | "checks") || CaseId::parse(t).is_some();
        let target = if known(&target) { target } else { String::new() };
        Some(audit::Waiting { kind, action, actor, session, target, detail: detail.into() })
    }
    pub(super) fn attach(&self, req: &HttpRequest<'_>) {
        audit::attach(self.upcoming(req));
    }

    /// 處理完之後補記：看過哪一床、下載了什麼，以及沒有成功或不經過資料庫的動作。
    pub(super) fn trace(&self, req: &HttpRequest<'_>, reply: &HttpResponse) {
        let path = req.url.split('?').next().unwrap_or("");
        let status = reply.status();
        let refused = reply.header("Location").is_some_and(|to| to.contains("err="));
        if let Some(ev) = audit::detach() {
            let outcome = match status {
                200..=399 if !refused => "ok",
                401 | 403 => "denied",
                _ => "failed",
            };
            self.note(&ev.event(outcome));
        } else if let Some(ev) = self.upcoming(req).filter(|_| (status >= 400 || refused) && !audit::landed(&self.data_dir)) {
            // 那一筆跟著交易走，交易卻沒有存成功。
            self.note(&ev.event("failed"));
        }
        let (portal, bed) = match path.strip_prefix("/admin") {
            Some(rest) => (Portal::Back, rest),
            None => (Portal::Front, path),
        };
        if req.method == "POST" {
            self.trace_post(req, portal, bed, status, refused);
        }
        if req.method != "GET" {
            return;
        }
        if let Some(id) = bed.strip_prefix("/case/").and_then(CaseId::parse).filter(|_| status == 200) {
            self.note_once(req, portal, id, "view", "查閱床位");
        }
        if status == 403 && portal == Portal::Back {
            if let Some((role, session)) = self.whom(req, portal) {
                let name = view::pages(Role::Admin).find(|(.., href)| *href == path).map_or(path, |(_, name, _)| name);
                self.note(&Event { kind: "account", action: "開啟沒有權限的頁面", actor: Some(role), session: &session, target: name, outcome: "denied", ..Default::default() });
            }
        }
        if portal == Portal::Back && !matches!(bed, "/downtime.html" | "/data/backup.json") {
            self.note_download(req, path, reply);
        }
    }
    /// 權限不足的動作都要留紀錄。
    fn trace_post(&self, req: &HttpRequest<'_>, portal: Portal, sp: &str, status: u16, sent_back: bool) {
        let (wrote, no_right) = audit::so_far();
        if wrote != 0 || !(matches!(status, 401 | 403) || sent_back && no_right) {
            return;
        }
        let who = self.whom(req, portal);
        if who.is_none() && portal == Portal::Front {
            return;
        }
        let bed = match sp.strip_prefix("/case/").and_then(|rest| rest.strip_suffix("/action")) {
            Some(id) => CaseId::parse(id),
            None if sp == "/api/action" => super::Json::parse(req.body).ok().and_then(|body| body.jstr("id").and_then(CaseId::parse)),
            None => None,
        };
        let (actor, session) = who.map_or((None, String::new()), |(role, session)| (Some(role), session));
        let name = FORMS.iter().find(|(path, ..)| *path == sp).map_or("", |(_, name, _)| name);
        let target = bed.map_or(name, CaseId::as_str);
        let kind = if actor.is_some() { "account" } else { "signin" };
        self.note(&Event { kind, action: "沒有權限的操作", actor, session: &session, target, outcome: "denied", ..Default::default() });
    }
    /// 誰把檔案帶走了。真的送出檔案才算成功，被帶去登入頁或拒絕的另外標示。
    fn note_download(&self, req: &HttpRequest<'_>, path: &str, reply: &HttpResponse) {
        let listed = DOWNLOADS.iter().find(|(p, _)| *p == path).map(|(_, name)| *name);
        let sent = reply.status() == 200 && reply.header("Content-Disposition").is_some_and(|v| v.starts_with("attachment"));
        let Some(name) = listed.or(sent.then(|| path.rsplit('/').next().unwrap_or(""))) else { return };
        let outcome = match reply.status() {
            200 => "ok",
            300..=399 | 401 | 403 => "denied",
            _ => "failed",
        };
        let (role, session) = match self.whom(req, Portal::Back) {
            Some((role, session)) => (Some(role), session),
            None => (None, String::new()),
        };
        let query = parse_query_bytes(req.url.split_once('?').map_or("", |(_, q)| q).as_bytes());
        let why = get(&query, "for");
        let why = if matches!(why, "換電腦" | "另存一份" | "教學" | "查明問題") { format!("用途　{why}") } else { String::new() };
        self.note(&Event { kind: "data", action: "下載檔案", actor: role, session: &session, target: name, outcome, detail: &why });
    }

    pub(super) fn online(&self, req: &HttpRequest<'_>) -> Vec<Online> {
        let own = self.whom(req, Portal::Back).map(|(_, id)| id).unwrap_or_default();
        let (now, s) = (ISO8601::now_ms(), self.lock());
        let idle = s.config.idle_ms();
        let mut rows: Vec<_> = s
            .sessions
            .values()
            .filter(|e| !e.over(now, idle))
            .map(|e| Online { id: e.id.clone(), role: e.user, started_ms: e.started_ms, last_ms: e.last_ms, until_ms: e.until_ms, own: e.id == own })
            .collect();
        rows.sort_by_key(|row| (row.role.idx(), -row.last_ms));
        rows
    }
    /// 結束符合條件的登入，回傳幾個，以及計時有沒有停好。自己這一次不算在內。
    /// 停用帳號和暫停前台都靠它，所以登入一定會結束。計時存不進去時，工作站清理登入時會再停一次。
    fn sign_out(&self, own: &str, hit: impl Fn(&SessionEntry) -> bool) -> (usize, bool) {
        let mut s = self.lock();
        let closed: Vec<String> = s.sessions.iter().filter(|(_, e)| e.id != own && hit(e)).map(|(t, _)| t.clone()).collect();
        let mut ver = None;
        for token in &closed {
            ver = self.close_sess(&mut s, token, "管理者結束登入，暫停計時").or(ver);
        }
        let stopped = s.timer_owner.as_ref().is_none_or(|t| s.sessions.contains_key(t));
        drop(s);
        if let Some(v) = ver {
            self.emit_ev(v);
        }
        self.emit_cl(&closed);
        (closed.len(), stopped)
    }
}

/// 目前有幾床或幾項在等這個角色。
fn waiting_for(cases: &[crate::CaseState; 13], role: Role) -> String {
    use crate::Phase;
    let beds = |phase: Phase| cases.iter().filter(|c| c.phase == phase).count();
    let (n, what) = match role {
        Role::Outgoing => (beds(Phase::Review), "床草稿"),
        Role::Incoming => (beds(Phase::Receive), "床等候承接"),
        Role::Executor => (cases.iter().map(|c| c.tasks.iter().filter(|t| crate::clinical::ongoing(c, t)).count()).sum(), "項待辦"),
        _ => (0, ""),
    };
    if n == 0 { String::new() } else { format!(" {n} {what}") }
}
fn locked_text(until: i64) -> String {
    let at = ISO8601::format_ms(until + 8 * 3_600_000);
    format!("連續打錯太多次，這個帳號先鎖住。請在 {} 以後再試，或請教學管理者解除。", &at[11..16])
}

use crate::office::{audit::Filter, usage};
use crate::render::office as view;

type Page = Result<SyncDispatch, AppError>;

struct IncidentSource {
    bed: String,
    edition: String,
    engine: String,
    body: String,
}
/// 網址和表單只帶編號，內容和版次一律向本站查。
fn incident_source(db: &rusqlite::Connection, all: &[database::Publication], fields: &Form) -> Result<Option<IncidentSource>, AppError> {
    let ticket = get(fields, "ticket");
    let run = get(fields, "run");
    if !ticket.is_empty() {
        let t = tickets::list(db)?.into_iter().find(|t| t.no.to_string() == ticket)
            .ok_or_else(|| bad("找不到這筆回報。請回問題回報重新選擇。"))?;
        return Ok(Some(IncidentSource { bed: t.bed, edition: t.edition, engine: t.engine, body: t.body }));
    }
    if !run.is_empty() {
        let p = all.iter().find(|p| p.run.id == run && p.version.to_string() == get(fields, "v"))
            .ok_or_else(|| bad("找不到這份稿件。請回稿件複查重新選擇。"))?;
        if !reviews::findings(db)?.get(&(run.to_owned(), p.version)).is_some_and(|r| r.result == reviews::WRONG) {
            return Err(bad("這一版目前沒有判定為有錯。請回稿件複查確認結果。"));
        }
        let id = CaseId::parse(&p.case_id).ok_or_else(|| bad("這份稿的床位不明。請回稿件複查確認床位。"))?;
        let engine = report_engine(id, &p.run, p.run.status != "generated", &p.confirmed);
        return Ok(Some(IncidentSource {
            bed: p.case_id.clone(), edition: p.version.to_string(), engine, body: format!("第 {} 版複查判定有錯", p.version),
        }));
    }
    Ok(None)
}

fn report_engine(id: CaseId, run: &crate::clinical::Round, manual: bool, text: &str) -> String {
    if !manual { run.engine.clone() } else if reviews::from_rules(id, run, text) { "filled".into() } else { "manual".into() }
}

impl ServerEngine {
    /// 外框要用的公告、錯稿提醒和選單數字。每次產生畫面前更新。
    /// 讀取失敗時畫面照常開，但要標明讀不到，管理者的設定也要保留。
    pub(super) fn prepare_frame(&self) {
        let (cases, cfg, unhealthy) = {
            let s = self.lock();
            (s.cases.clone(), s.config.clone(), s.unhealthy)
        };
        // 各項分開讀。查不到筆數時，仍要顯示可讀的公告和錯稿提醒。
        let db = database::open(&self.data_dir).ok();
        let db = db.as_ref();
        let wrong = db.and_then(|db| reviews::wrong_beds(db, &cases).ok());
        let beds = render::triage::attention(&cases, cfg.accept_ms(), ISO8601::now_ms(), wrong.as_deref());
        let tickets = db.and_then(|db| tickets::list(db).ok());
        view::prepare(view::Ambient {
            notices: db.and_then(|db| notices::list(db).ok()),
            wrong,
            tickets: tickets.map(|items| items.iter().filter(|t| t.open()).count()),
            incidents: db.and_then(|db| incidents::counts(db).ok()),
            todo: beds.len(),
            urgent: beds.iter().any(|t| t.level == "down"),
            paused: ["model", "template"].iter().filter(|m| self.suspended(m)).count(),
            unhealthy,
            hide_demo: !cfg.on("show-demo"),
            front_closed: !cfg.on("front-open"),
            config: cfg,
        });
    }

    /// 後台的新頁面，以及前台的回報頁。不是這裡的路徑就回 None，交給原本的路由。
    pub(super) fn office_view(&self, req: &HttpRequest<'_>, portal: Portal, sp: &str, qs: &Form, user: Option<Role>) -> Option<Page> {
        let front = portal == Portal::Front;
        let known = if front {
            sp == "/report"
        } else {
            matches!(
                sp,
                "/drafts" | "/routine" | "/downtime.html" | "/" | "/index.html" | "/dashboard" | "/audit" | "/audit.csv" | "/accounts" | "/notices" | "/tickets" | "/usage" | "/rules" | "/data" | "/data/backup.json"
                    | "/system" | "/settings" | "/catalog" | "/class" | "/find" | "/incidents"
            )
        };
        let entry = matches!(sp, "/" | "/index.html");
        if !known || user.is_none() && entry {
            return None;
        }
        let Some(user) = user else {
            return Some(Self::redir_done(303, format!("{}login", portal.path()), Vec::new()));
        };
        Some(self.office_page(req, sp, qs, user))
    }

    fn office_page(&self, req: &HttpRequest<'_>, sp: &str, qs: &Form, user: Role) -> Page {
        let open = matches!(sp, "/" | "/index.html" | "/dashboard" | "/audit" | "/audit.csv" | "/system" | "/report");
        if !open {
            self.auth_l(req, Portal::Back, ADMIN_ONLY)?;
        }
        let some = |key: &str| qs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        let (msg, problem) = (some("msg"), some("err"));
        // 送出的是哪一筆。訊息會放在那一筆旁邊。
        let at = some("at").and_then(|no| no.parse::<i64>().ok());
        // 沒存成功時，剛才填的內容會跟著說明一起回來。
        let kept: &Form = if problem.is_some() { qs } else { &[] };
        let (cases, revs, pristine, sver, cfg) = {
            let s = self.lock();
            (s.cases.clone(), s.revisions, s.pristine, s.state_version, s.config.clone())
        };
        let now = ISO8601::now_ms();
        let html = |text: String| Self::done(Self::hresp(200, text));
        let file = |bytes: Vec<u8>, kind: &'static str, name: &str| {
            Self::done(Self::dyn_r(200, Some(kind), "private, no-store", bytes, vec![("Content-Disposition", format!("attachment; filename*=UTF-8''{}", url_encode(name)).into())]))
        };
        match sp {
            "/audit" | "/audit.csv" => {
                let db = database::open(&self.data_dir)?;
                let mut ask = view::log::Request::read(qs);
                ask.filter.masked = user != Role::Admin;
                if sp == "/audit.csv" {
                    let (_, rows) = audit::search(&db, &ask.filter, -1, 0)?;
                    return file(view::log::csv(&rows), "text/csv; charset=utf-8", "稽核紀錄.csv");
                }
                let (total, rows) = audit::search(&db, &ask.filter, view::log::PAGE, (ask.page - 1) * view::log::PAGE)?;
                let first = audit::first_at(&db)?;
                let page = view::log::page(user, &ask, total, &rows, &audit::verify(&db)?, first.as_deref(), sver);
                self.note_seen(req, "查看稽核紀錄");
                html(page)
            }
            "/find" => {
                let text = some("q").unwrap_or("");
                let db = database::open(&self.data_dir)?;
                let text = crate::clinical::visible(text).trim().chars().take(48).collect::<String>();
                let filter = match view::log::bed_of(&text) {
                    Some(id) => Filter { target: id.as_str().into(), ..Default::default() },
                    None => Filter { text: text.clone(), ..Default::default() },
                };
                let (total, rows) = if text.is_empty() { (0, Vec::new()) } else { audit::search(&db, &filter, 10, 0)? };
                html(view::log::find(user, &text, &rows, total, sver))
            }
            "/accounts" => {
                let db = database::open(&self.data_dir)?;
                let mut lines = Vec::new();
                for account in accounts::list(&db)? {
                    lines.push(view::accounts::Line {
                        last: accounts::last_signin(&db, account.role)?,
                        failures: accounts::recent_failures(&db, account.role, 99)?.len(),
                        locked: accounts::locked_until(&db, account.role, &cfg, now)?,
                        waiting: waiting_for(&cases, account.role),
                        account,
                    });
                }
                html(view::accounts::page(user, some("tab").unwrap_or(""), &lines, &self.online(req), &cfg, sver, msg, problem))
            }
            "/notices" => html(view::messages::notices_page(user, &notices::list(&database::open(&self.data_dir)?)?, sver, msg, problem, kept)),
            "/tickets" => html(view::messages::tickets_page(user, &tickets::list(&database::open(&self.data_dir)?)?, some("closed") == Some("1"), sver, msg, problem, kept, at)),
            "/incidents" => {
                let db = database::open(&self.data_dir)?;
                let items = incidents::list(&db)?;
                let all = database::publications(&self.data_dir, None)?;
                let mut fields = kept.to_vec();
                if problem.is_none() {
                    if let Some(source) = incident_source(&db, &all, qs)? {
                        fields.extend([("kind".into(), "draft".into()), ("bed".into(), source.bed), ("body".into(), source.body)]);
                        for key in ["ticket", "run", "v"] {
                            fields.push((key.into(), get(qs, key).into()));
                        }
                    }
                }
                html(view::incidents::page(user, &items, &all, some("tab").unwrap_or(""), sver, msg, problem, &fields, at))
            }
            "/report" => {
                let bed = some("bed").and_then(CaseId::parse);
                html(view::messages::report_page(user, &tickets::list(&database::open(&self.data_dir)?)?, bed, sver, msg, problem, kept))
            }
            "/usage" => {
                let days = some("days").filter(|d| matches!(*d, "7" | "30" | "0")).unwrap_or("7");
                html(view::ai::usage_page(user, &usage::collect(&self.data_dir, days.parse().unwrap_or(7))?, days, sver))
            }
            "/routine" => html(view::system::routine_page(user, &routine::all(&database::open(&self.data_dir)?)?, sver, msg, problem, kept)),
            "/downtime.html" => {
                let (_, session) = self.whom(req, Portal::Back).unwrap_or((user, String::new()));
                self.note(&Event { kind: "data", action: "下載停機交班包", actor: Some(user), session: &session, target: "13 床", ..Default::default() });
                let wrong = reviews::wrong_beds(&database::open(&self.data_dir)?, &cases)?;
                file(view::downtime::package(&cases, &wrong, render::role_name(user)).into_bytes(), "text/html; charset=utf-8", "停機交班包.html")
            }
            "/drafts" => {
                let all = database::publications(&self.data_dir, None)?;
                match some("id") {
                    Some(id) => {
                        let version = some("v").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                        let one = all.iter().find(|p| p.run.id == id && p.version == version).ok_or_else(|| super::not_found("找不到這份稿件。可能已經換成別的資料夾。"))?;
                        let found = reviews::findings(&database::open(&self.data_dir)?)?;
                        html(view::drafts::one(user, one, found.get(&(id.to_owned(), version)), sver, msg, problem, kept))
                    }
                    None if some("view") == Some("runs") => html(view::drafts::runs(user, &database::rounds(&self.data_dir)?, &all, (some("engine").unwrap_or(""), some("result").unwrap_or("")), sver)),
                    None => {
                        let found = reviews::findings(&database::open(&self.data_dir)?)?;
                        html(view::drafts::list(user, &all, &found, some("engine").unwrap_or(""), some("sort").unwrap_or(""), some("review") == Some("none"), sver))
                    }
                }
            }
            "/rules" => {
                let checks = self.checked(&cfg)?;
                let job = routine::JOBS.iter().find(|j| j.key == "model").expect("定期檢查有重測模型這一項");
                let db = database::open(&self.data_dir)?;
                let state = routine::status(&db, job)?;
                let passed = |mode: &str| crate::governance::last_passed(&db, mode);
                html(view::ai::rules_page(user, &view::ai::Facts { trial: crate::safety::trial_line(&self.site_dir), checks: &checks, retested: state.at_ms, due: state.due_ms(job), passed: [passed("model")?, passed("template")?], now }, sver))
            }
            "/data/backup.json" => {
                let name = some("name").unwrap_or("");
                let bytes = backups::read(&self.data_dir, name)?;
                let (_, session) = self.whom(req, Portal::Back).unwrap_or((user, String::new()));
                self.note(&Event { kind: "data", action: "下載檔案", actor: Some(user), session: &session, target: name, ..Default::default() });
                file(bytes, "application/json; charset=utf-8", name)
            }
            "/data" => {
                let restore = render::recovery::panel(&self.data_dir, &cases, &revs, &self.boot_id, some("restorePreview"));
                let tools = render::data_tools(&cases, &revs, pristine, some("previewScope"), some("previewMode"), &self.boot_id, &restore);
                let location = render::recovery::location(&self.data_dir);
                let items = backups::list(&self.data_dir)?;
                let db = database::open(&self.data_dir)?;
                let package = match routine::JOBS.iter().find(|j| j.key == "downtime") { Some(job) => routine::status(&db, job)?.at_ms, None => None };
                html(view::data::page(user, &view::data::Backup { items: &items, cfg: &cfg, package, tools: &tools, location: &location, dir: render::recovery::short(&self.data_dir) }, sver, msg, problem))
            }
            "/system" => {
                let checks = self.checked(&cfg)?;
                let tables = health::tables(&self.data_dir)?;
                let site = database::installation_id(&self.site_dir, &self.data_dir);
                let busy = self.lock().generating.len();
                html(view::system::status_page(
                    user,
                    &view::system::About { checks: &checks, tables: &tables, started_ms: self.started_ms, port: self.port, busy, online: self.online(req).len(), site: &site },
                    sver,
                ))
            }
            "/settings" => html(view::system::settings_page(user, &cfg, sver, msg, problem, kept)),
            "/catalog" => html(view::system::catalog_page(user, &cases, sver)),
            "/class" => html(view::system::class_page(&cases, sver)),
            _ => {
                // 以前的清除預覽、還原預覽和頁內位置都在首頁，舊連結照樣打得開。
                if user == Role::Admin && (some("previewScope").is_some() || some("restorePreview").is_some()) {
                    let query = req.url.split_once('?').map_or("", |(_, q)| q);
                    let to = if some("restorePreview").is_some() { "reset-recovery" } else { "reset" };
                    return Self::redir_done(303, format!("/admin/data?{query}#{to}"), Vec::new());
                }
                let checks = self.checked(&cfg)?;
                let db = database::open(&self.data_dir)?;
                let mut todo = view::ambient(|a| render::triage::attention(&cases, cfg.accept_ms(), now, a.wrong.as_deref()));
                let all = database::publications(&self.data_dir, None)?;
                // 總覽另外讀明細，單項讀不到時要列出缺項，保留其他警示。
                let mut missing = Vec::new();
                for (mode, name) in [("model", "B 本機模型"), ("template", "C 固定範本")] {
                    let Ok(left) = reviews::waiting(&db, &all, mode) else {
                        missing.push(format!("{name}停版追查"));
                        continue;
                    };
                    if left > 0 {
                        todo.push(view::home::Todo {
                            level: "down",
                            rank: 1,
                            title: format!("{name}停用後，還有 {left} 份稿沒查"),
                            detail: "這些稿是用停用的版本起草，已經發布出去".into(),
                            href: format!("/admin/governance#engine-{mode}"),
                            act: "逐份查核",
                        });
                    }
                }
                let found = reviews::findings(&db).unwrap_or_else(|_| {
                    missing.push("稿件複查".into());
                    reviews::Findings::new()
                });
                for p in reviews::standing(&all, &found, &cases) {
                    todo.push(view::home::Todo {
                        level: "down",
                        rank: 1,
                        title: format!("{}　複查發現發布的稿有錯", CaseId::parse(&p.case_id).map_or("", |id| crate::workflow::Workflow::fixtures().fixture(id).bed.as_ref())),
                        detail: format!("第 {} 版還沒撤回，請通知接班者、待辦執行者和當班主管，並請交班者撤回", p.version),
                        href: format!("/admin/drafts?id={}&v={}", p.run.id, p.version),
                        act: "查看這份稿",
                    });
                }
                let reports = tickets::list(&db).unwrap_or_else(|_| {
                    missing.push("問題回報".into());
                    Vec::new()
                });
                todo.extend(view::home::beyond_beds(&checks, &reports, &view::home::locked(&db, &cfg, now)?));
                if user == Role::Admin {
                    match incidents::list(&db) {
                        Ok(items) => todo.extend(view::home::incidents(&items, now)),
                        Err(e) if e.code == "STORE" => missing.push("事故登錄".into()),
                        Err(e) => return Err(e),
                    }
                }
                if !missing.is_empty() {
                    todo.push(view::home::Todo {
                        level: "down",
                        rank: 0,
                        title: format!("{}暫時讀不到", missing.join("、")),
                        detail: "清單不完整，請重新整理，仍讀不到時請檢查系統狀態。".into(),
                        href: "/admin/system".into(),
                        act: "查看系統狀態",
                    });
                }
                let mut due: Vec<_> = routine::all(&db)?.into_iter().filter(|(job, st)| st.late(job, now)).collect();
                // 每天要更新的和幾個月做一次的分開列，免得每天的事被蓋過去。
                if let Some(at) = due.iter().position(|(job, _)| job.key == "downtime") {
                    let (_, st) = due.remove(at);
                    todo.push(view::home::Todo {
                        level: "warn",
                        rank: 9,
                        title: "停機交班包要更新".into(),
                        detail: st.at_ms.map_or("還沒有下載過。系統打不開時要靠它交班".into(), |at| format!("{}，內容已經跟不上目前進度", health::lasted("上次下載到現在", now - at))),
                        href: "/admin/data#downtime".into(),
                        act: "去下載",
                    });
                }
                let due: Vec<_> = due.into_iter().map(|(job, _)| job.name).collect();
                if !due.is_empty() {
                    todo.push(view::home::Todo {
                        level: "warn",
                        rank: 10,
                        title: format!("定期檢查有 {} 項該做了", due.len()),
                        detail: due.join("、"),
                        href: "/admin/routine".into(),
                        act: "查看",
                    });
                }
                todo.sort_by_key(|t| t.rank);
                let today = ISO8601::parse_any_ms(&format!("{}T00:00:00+08:00", crate::clinical::taipei_date(now))).unwrap_or(now);
                let misses = database::rounds(&self.data_dir)?
                    .iter()
                    .filter(|(_, run)| matches!(run.engine.as_str(), "model" | "template") && run.status != "generated" && ISO8601::parse_any_ms(&run.started).is_some_and(|at| at >= today))
                    .count();
                let today = audit::counts(&db, &ISO8601::format_ms(today))?;
                let recent = audit::notable(&db, 24)?;
                html(view::home::page(
                    user,
                    &view::home::Glance { cases: &cases, todo: &todo, checks: &checks, recent: &recent, today, misses, online: self.online(req).len() },
                    sver,
                    msg,
                    problem,
                ))
            }
        }
    }
    pub(super) fn error_html(&self, req: &HttpRequest<'_>, e: &AppError) -> String {
        if !req.url.starts_with("/admin") {
            return render::error_page(e);
        }
        self.prepare_frame();
        render::error_page_at(Portal::Back, self.whom(req, Portal::Back).map(|(role, _)| role), e)
    }
    /// 做一次服務檢查，順便記住有幾項要留意，給選單顯示。
    fn checked(&self, cfg: &Config) -> Result<Vec<health::Check>, AppError> {
        let checks = health::checks(&self.site_dir, &self.data_dir, cfg, self.started_ms)?;
        self.lock().unhealthy = checks.iter().filter(|c| matches!(c.state, health::State::Warn | health::State::Down)).count();
        Ok(checks)
    }

    pub(super) fn office_post(&self, req: &HttpRequest<'_>, portal: Portal, sp: &str, form: &Form) -> Option<Page> {
        let front = portal == Portal::Front;
        let (_, action, known) = FORMS.iter().find(|(path, ..)| *path == sp && front == (*path == "/report"))?;
        let user = match self.auth_l(req, portal, if front { None } else { ADMIN_ONLY }) {
            Ok(user) => user,
            Err(e) => return Some(Err(e)),
        };
        let session = self.whom(req, portal).map(|(_, id)| id).unwrap_or_default();
        let mut keys: Vec<&str> = form.iter().map(|(k, _)| k.as_str()).collect();
        keys.sort_unstable();
        let ops: Vec<_> = OPS.iter().filter(|(path, ..)| *path == sp).collect();
        let op = ops.iter().find(|(_, op, _)| *op == get(form, "op"));
        let listed = |key: &str| known.contains(&key) || key == "op" && !ops.is_empty() || op.is_some_and(|(.., keys)| keys.contains(&key))
            || sp == "/incidents" && get(form, "op") == "beds" && CaseId::parse(key).is_some()
            || sp == "/settings" && config::SPECS.iter().any(|s| s.key == key.strip_prefix(config::SHOWN).unwrap_or(key));
        let done = if !ops.is_empty() && op.is_none() {
            Err(bad(UNKNOWN))
        } else if keys.windows(2).any(|w| w[0] == w[1]) || !keys.iter().all(|k| listed(k)) {
            Err(bad("表單的欄位和目前的頁面對不上，沒有存。請重新整理頁面再送一次。"))
        } else {
            self.office_change(portal, sp, form, user, &session)
        };
        Some(done.or_else(|e| {
            // 試還原不論成敗都自己記了一筆，不再記一次。
            if !(sp == "/data" && get(form, "op") == "verify" && audit::landed(&self.data_dir)) {
                let kind = if front || sp == "/incidents" { "quality" } else { "system" };
                let action = if sp == "/incidents" { incidents::action(get(form, "op")) } else { *action };
                self.note(&Event { kind, action, actor: Some(user), session: &session, outcome: "failed", ..Default::default() });
            }
            // 沒存成功時留在原頁，已經填好的字不能不見。
            if matches!(e.status, 400 | 409 | 422) { self.again(req, sp, form, user, &e) } else { Err(e) }
        }))
    }
    /// 帶著錯誤說明和已填的內容，重新顯示原來那一頁。
    fn again(&self, req: &HttpRequest<'_>, sp: &str, form: &Form, user: Role, e: &AppError) -> Page {
        let sver = self.get_state_version();
        // 這一頁從最上面開始顯示，原因也放在最上面。
        let page = if sp == "/reviews" {
            Self::done(Self::hresp(200, render::admin::policy(&self.site_dir, &self.data_dir, user, sver, None, Some(&e.message), "")?))
        } else {
            let mut qs: Vec<_> = form.to_vec();
            qs.push(("err".into(), e.message.to_string()));
            if get(form, "op").starts_with("end-") {
                qs.push(("tab".into(), "online".into()));
            }
            self.office_page(req, sp, &qs, user)
        };
        page.map(|mut out| {
            if let SyncDispatch::Done(HttpResponse::Dynamic { status, .. }) = &mut out {
                *status = e.status;
            }
            out
        })
    }
    /// 問題回報和事故登錄都要記下同一床當時的版次和起草來源。
    fn report_context(&self, form: &Form) -> Result<(Option<CaseId>, String, String), AppError> {
        let bed = CaseId::parse(get(form, "bed"));
        if bed.is_none() && !get(form, "bed").is_empty() {
            return Err(bad("沒有這一床，請重新選擇床位。"));
        }
        let (mut edition, mut engine) = (String::new(), String::new());
        if let Some(id) = bed {
            let case = self.lock().cases[id.idx()].clone();
            if let Some(v) = case.versions.last() {
                // 頁面開著的時候改版了，寫的可能是上一版的問題，不能記到新的一版。
                let newer = match get(form, "opened").parse::<i64>() {
                    Ok(opened) => ISO8601::parse_any_ms(v.at.as_str()).is_some_and(|at| at > opened),
                    Err(_) => case.versions.len() > 1,
                };
                if newer && get(form, "kind") == "draft" {
                    return Err(AppError::new(409, "NEW_EDITION", format!("這一床在你打開頁面以後發布了第 {} 版，所以還沒有送出。請先看新的一版，問題還在的話再送一次。", v.number)));
                }
                edition = v.number.to_string();
            }
            let run = &case.details.round;
            let text = case.versions.last().map_or(&case.draft, |v| &v.text);
            engine = report_engine(id, run, case.manual, text);
        }
        Ok((bed, edition, engine))
    }
    fn office_change(&self, portal: Portal, sp: &str, form: &Form, user: Role, session: &str) -> Page {
        let base = format!("{}{}", portal.path().trim_end_matches('/'), sp);
        let tell = |to: &str, how: &str, text: &str| {
            let (path, anchor) = to.split_once('#').map_or((to, String::new()), |(p, a)| (p, format!("#{a}")));
            let join = if path.contains('?') { '&' } else { '?' };
            Self::redir_done(303, format!("{path}{join}{how}={}{anchor}", url_encode(text)), Vec::new())
        };
        let back = |to: &str, text: &str| tell(to, "msg", text);
        // 該做的都做了，只有計時沒停成功。要說清楚，不能當成什麼都沒做。
        let after = |to: &str, text: &str, stopped: bool| {
            if stopped { back(to, text) } else { tell(to, "err", &format!("{text}計時還沒有停成功，工作站一分鐘內會再停一次。")) }
        };
        let mut db = database::open(&self.data_dir)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        match sp {
            "/settings" => {
                let before = Config::load(&tx)?;
                let n = config::save(&tx, form, user, session)?;
                let what = config::changed(&before, &Config::load(&tx)?);
                if n == 0 {
                    return back(&base, "沒有變更。");
                }
                let closing = self.lock().config.on("front-open") && !Config::load(&tx)?.on("front-open");
                tx.commit()?;
                self.lock().config = Config::load(&db)?;
                let (ended, stopped) = if closing { self.sign_out(session, |s| s.portal == Portal::Front) } else { (0, true) };
                self.refresh_pages();
                let also = if closing { format!("前台已暫停，結束 {ended} 個登入。") } else { String::new() };
                after(&base, &format!("已儲存 {n} 項設定，現在就生效。{what}。{also}"), stopped)
            }
            "/notices" => {
                let text = match get(form, "op") {
                    "close" => {
                        notices::close(&tx, get(form, "no").parse().unwrap_or(0), user, session)?;
                        "已撤下公告，前台不再顯示。"
                    }
                    "publish" => {
                        notices::publish(&tx, get(form, "level"), get(form, "title"), get(form, "body"), get(form, "date"), get(form, "time"), user, session)?;
                        "已發布公告，前台重新整理後就看得到。"
                    }
                    _ => return Err(bad(UNKNOWN)),
                };
                tx.commit()?;
                self.refresh_pages();
                back(&base, text)
            }
            "/routine" => {
                let name = routine::complete(&tx, get(form, "job"), get(form, "note"), user, session)?;
                tx.commit()?;
                back(&base, &format!("已登錄{name}。"))
            }
            "/drafts" => {
                let (id, v) = (get(form, "id"), get(form, "v"));
                let all = database::publications(&self.data_dir, None)?;
                let one = all.iter().find(|p| p.run.id == id && p.version.to_string() == v).ok_or_else(|| super::not_found("找不到這份稿件。請從稿件複查重新選。"))?;
                reviews::sample(&tx, one, get(form, "seen"), (get(form, "result"), get(form, "note")), user, session)?;
                tx.commit()?;
                // 前台開著的頁面要馬上看到提醒，判斷改回來時也一樣。
                self.refresh_pages();
                let wrong = get(form, "result") == reviews::WRONG;
                back(&format!("{base}?id={}&v={v}", url_encode(id)), if wrong { "已登錄。請先口頭通知接班者、待辦執行者和當班主管，再請交班者撤回這一版。" } else { "已登錄複查結果。" })
            }
            "/reviews" => {
                let mode = get(form, "engine");
                let all = database::publications(&self.data_dir, None)?;
                reviews::record(&tx, &all, mode, &reviews::Entry { hold: get(form, "hold"), run: get(form, "run"), edition: get(form, "edition"), result: get(form, "result"), note: get(form, "note"), seen: get(form, "seen") }, user, session)?;
                let left = reviews::waiting(&tx, &all, mode)?;
                tx.commit()?;
                back(&format!("/admin/governance?at={mode}#engine-{mode}"), &if left == 0 { "已登錄，受影響的稿全部查完了。".into() } else { format!("已登錄，還有 {left} 份沒查。") })
            }
            "/tickets" => {
                let no: i64 = get(form, "no").parse().unwrap_or(0);
                let steps = get(form, "steps").parse().unwrap_or(usize::MAX);
                tickets::advance(&tx, no, steps, get(form, "state"), get(form, "note"), user, session)?;
                tx.commit()?;
                self.refresh_pages();
                let closed = get(form, "state") == "closed";
                back(&format!("{base}?at={no}{}#t{no}", if closed { "&closed=1" } else { "" }), &format!("回報 {no} {}。", if closed { "已結案" } else { "已更新進度" }))
            }
            "/incidents" => {
                let op = get(form, "op");
                let no = if op == "create" {
                    let context = if get(form, "ticket").is_empty() && get(form, "run").is_empty() {
                        self.report_context(form)?
                    } else {
                        // 從舊稿或回報來時，保留那一版。使用者改選別床才改帶新床的資料。
                        let all = database::publications(&self.data_dir, None)?;
                        match incident_source(&tx, &all, form)? {
                            Some(s) if s.bed == get(form, "bed") => (CaseId::parse(&s.bed), s.edition, s.engine),
                            _ => self.report_context(form)?,
                        }
                    };
                    incidents::create(&tx, form, context, user, session)?
                } else {
                    incidents::advance(&tx, form, user, session)?
                };
                let left = incidents::list(&tx)?.iter().find(|i| i.no == no).map_or(0, incidents::Incident::remaining);
                tx.commit()?;
                self.refresh_pages();
                let all = CaseId::ALL.len();
                let beds = if left == 0 { format!("{all} 床都已核對。請填寫原因與改善做法，再結案") } else { format!("已核對 {}／{all} 床，還有 {left} 床", all - left) };
                let (tab, done) = match op {
                    "create" => ("open", "已登錄"),
                    "beds" => ("open", beds.as_str()),
                    "close" => ("closed", "已結案，請依約定日期檢視改善情形"),
                    "check" => ("checked", "已完成改善檢視"),
                    _ => ("open", "已更新進度"),
                };
                back(&format!("{base}?tab={tab}&at={no}#i{no}"), &format!("事故 {no} {done}。"))
            }
            "/report" => {
                let (bed, edition, engine) = self.report_context(form)?;
                let no = tickets::create(&tx, &tickets::Report { kind: get(form, "kind"), bed, edition, engine: &engine, body: get(form, "body") }, user, session)?;
                tx.commit()?;
                self.refresh_pages();
                back(&base, &format!("已送出，編號 {no}。處理進度會列在下方。"))
            }
            "/accounts" => {
                let role = Role::parse(get(form, "role"));
                let who = || role.ok_or_else(|| bad(UNKNOWN));
                let (to, text) = match get(form, "op") {
                    op @ ("disable" | "enable") => {
                        accounts::set(&tx, who()?, op == "disable", get(form, "why"), user, session)?;
                        (base.clone(), format!("{}的帳號已{}。", render::role_name(who()?), if op == "disable" { "停用" } else { "恢復" }))
                    }
                    "unlock" => {
                        accounts::unlock(&tx, who()?, user, session)?;
                        (base.clone(), format!("已解除{}的鎖定。", render::role_name(who()?)))
                    }
                    "sign-out" => {
                        who()?;
                        (base.clone(), String::new())
                    }
                    "end-session" if get(form, "session").is_empty() => return Err(bad(UNKNOWN)),
                    "end-session" | "end-all" => (format!("{base}?tab=online"), String::new()),
                    _ => return Err(bad(UNKNOWN)),
                };
                tx.commit()?;
                let (ended, stopped) = match (get(form, "op"), role) {
                    ("disable" | "sign-out", Some(role)) => self.sign_out(session, |s| s.user == role),
                    ("end-session", _) => {
                        let id = get(form, "session").to_owned();
                        self.sign_out(session, |s| s.id == id)
                    }
                    ("end-all", _) => self.sign_out(session, |_| true),
                    _ => return back(&to, &text),
                };
                after(&to, &if ended > 0 { format!("{text}已結束 {ended} 個登入。") } else if text.is_empty() { "目前沒有符合的登入。".into() } else { text }, stopped)
            }
            _ => {
                drop(tx);
                // 不跳到段落。訊息就在段落上面，跳過去會被標題列蓋住。
                let to = base.clone();
                match get(form, "op") {
                    "verify" => {
                        backups::verify(&self.data_dir, get(form, "name"), user, session)?;
                        back(&to, "試還原成功，這份備份可以用。目前的進度沒有變。")
                    }
                    "backup" => {
                        backups::create(&self.data_dir, false, Some(user), session)?;
                        back(&to, "已建立備份。建議按「試還原」確認可以用。")
                    }
                    _ => Err(bad(UNKNOWN)),
                }
            }
        }
    }
    /// 後台改了公告、設定或回報，開著的頁面也要跟著更新。
    fn refresh_pages(&self) {
        let ver = {
            let mut s = self.lock();
            s.state_cache = [const { None }; 5];
            s.state_version = s.state_version.wrapping_add(1);
            s.state_version
        };
        self.emit_ev(ver);
    }
}
