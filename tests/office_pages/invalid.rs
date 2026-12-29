//! 每次只送一種格式錯誤，檢查回應、說明與寫入結果。
use super::*;

#[test]
fn notice_missing_title_rejected_inline() {
    let s = Site::new();
    let before = s.state();
    let r = s.form(Admin, "/admin/notices", "op=publish&level=warn&body=請先保存草稿");
    status(&r, 422);
    assert!(text(&r).contains("role=\"alert\"") && text(&r).contains("標題"));
    assert_eq!(s.state(), before);
}

#[derive(Clone, Copy, Debug)]
enum Fault {
    Missing,
    Extra,
    Duplicate,
    Long,
    Control,
    Choice,
    Version,
}
use Fault::*;
const FAULTS: [Fault; 7] = [Missing, Extra, Duplicate, Long, Control, Choice, Version];

// 每次從當下可送出的表單改一處。沒有 seq 的表單送偽造版號，
// 有步數、修訂號或版次的表單則直接改壞該欄。
struct Form {
    path: &'static str,
    body: String,
    required: &'static str,
    text: &'static str,
    choice: &'static str,
    version: &'static str,
}
impl Form {
    fn corrupt(&self, fault: Fault) -> String {
        let pairs = self
            .body
            .split('&')
            .filter(|s| !s.is_empty())
            .map(|p| p.split_once('=').unwrap())
            .collect::<Vec<_>>();
        let mut out = vec![];
        let mut changed = false;
        for &(key, value) in &pairs {
            let mut v = value.to_string();
            match fault {
                Missing if key == self.required => {
                    changed = true;
                    continue;
                }
                Long if key == self.text => v = "X".repeat(10000),
                Control if key == self.text => v = format!("{value}%01"),
                Choice if key == self.choice => v = "bad-choice".into(),
                Version if key == self.version => v = "9999999".into(),
                _ => {}
            }
            changed |= v != value;
            out.push(format!("{key}={v}"));
        }
        match fault {
            Extra => out.push("unknown=bad".into()),
            Duplicate => out.push(format!("{}=other", self.required)),
            Version if !changed => out.push("seq=9999999".into()),
            Choice if !changed => out.push("op=bad-choice".into()),
            _ => assert!(changed, "測資沒有改到 {} {fault:?}", self.path),
        }
        out.join("&")
    }
}

fn form(s: &Site, name: &str) -> Form {
    let new = |path, body: &str, required, text, choice, version| Form {
        path,
        body: body.into(),
        required,
        text,
        choice,
        version,
    };
    match name {
        "settings" => new("/admin/settings", "idle=15", "idle", "idle", "idle", ""),
        "publish" => new("/admin/notices", NOTICE, "title", "body", "level", ""),
        "close" => {
            s.save(Admin, "/admin/notices", NOTICE);
            new("/admin/notices", "op=close&no=1", "no", "no", "op", "no")
        }
        "disable" => new("/admin/accounts", DISABLE, "why", "why", "role", ""),
        "enable" => {
            s.save(Admin, "/admin/accounts", DISABLE);
            new(
                "/admin/accounts",
                "op=enable&role=executor&why=教學輪班開始",
                "why",
                "why",
                "op",
                "",
            )
        }
        "unlock" => {
            for _ in 0..5 {
                login(s, Executor, "wrong");
            }
            status(&login(s, Executor, Portal::Front.password()), 429);
            new(
                "/admin/accounts",
                "op=unlock&role=executor",
                "role",
                "role",
                "op",
                "",
            )
        }
        "sign-out" | "end-session" | "end-all" => {
            s.cookie(Executor);
            let session = s
                .audit()
                .into_iter()
                .find(|a| a.actor == Executor.username())
                .unwrap()
                .session;
            match name {
                "end-session" => new(
                    "/admin/accounts",
                    &format!("op=end-session&session={session}"),
                    "session",
                    "session",
                    "op",
                    "",
                ),
                "sign-out" => new(
                    "/admin/accounts",
                    "op=sign-out&role=executor",
                    "role",
                    "role",
                    "op",
                    "",
                ),
                _ => new("/admin/accounts", "op=end-all", "op", "op", "op", ""),
            }
        }
        "routine" => new(
            "/admin/routine",
            "job=audit&note=已查閱登入紀錄",
            "job",
            "note",
            "job",
            "",
        ),
        "tickets" | "closed" => {
            s.save(Outgoing, "/report", REPORT);
            new(
                "/admin/tickets",
                &WORK.replace("working", if name == "closed" { "closed" } else { "working" }),
                "no",
                "note",
                "state",
                "steps",
            )
        }
        "reviews" => {
            s.publish(BED);
            s.govern(PAUSE, "paused");
            new("/admin/reviews", &s.review(0), "run", "note", "result", "edition")
        }
        "backup" => new("/admin/data", "op=backup", "op", "op", "op", ""),
        "verify" => new(
            "/admin/data",
            &format!("op=verify&name={}", url_encode(&s.copies()[0].name)),
            "name",
            "name",
            "op",
            "",
        ),
        "pause" | "retest" | "resume" | "maintain" => {
            if name != "pause" {
                s.govern(PAUSE, "paused");
            }
            if matches!(name, "resume" | "maintain") {
                s.govern(RETEST, "tested");
            }
            let fields = match name {
                "pause" => PAUSE,
                "retest" => RETEST,
                "maintain" => "engine=template&action=pause&reason=重測後仍須逐份覆核",
                _ => RESUME,
            };
            new(
                "/admin/governance",
                &format!("{fields}&seq={}", s.policy().0),
                "reason",
                "reason",
                "action",
                "seq",
            )
        }
        "kpi" => new(
            "/admin/kpi/EVAL-01",
            KPI,
            "revision",
            "evaluator",
            "scope",
            "revision",
        ),
        "register" => new("/admin/safety", RISK, "risk", "residual", "decision", "revision"),
        "drill" => new("/admin/safety/drill", DRILL, "actor", "actor", "mode", "revision"),
        "human" => new(
            "/admin/safety/human",
            HUMAN,
            "mode",
            "experience",
            "stage",
            "revision",
        ),
        "value" => new(
            "/admin/safety/value",
            &log::value_form(s),
            "series",
            "series",
            "op",
            "revision",
        ),
        "reset" => new(
            "/admin/reset",
            &s.reset(),
            "confirm",
            "confirm",
            "mode",
            "rev.EVAL-01",
        ),
        "restore" => {
            s.save(Admin, "/admin/reset", &s.reset());
            new(
                "/admin/restore-reset",
                &s.restore(),
                "confirm",
                "confirm",
                "mode",
                "rev.EVAL-01",
            )
        }
        "import" => new(
            "/admin/import",
            &format!("legacyJson={}", url_encode(&log::legacy(s).to_string())),
            "legacyJson",
            "legacyJson",
            "",
            "",
        ),
        "source" => {
            s.publish(BED);
            new(
                "/admin/case/EVAL-01/action",
                &format!("action=updateSource&revision={}", s.rev(BED)),
                "action",
                "action",
                "action",
                "revision",
            )
        }
        "release" => {
            s.answered();
            s.apply(Incoming, BED, "read", json!({}));
            s.apply(
                Incoming,
                BED,
                "questionDecision",
                json!({"id":"EVAL-01-Q1","text":"請值班主管釐清追蹤安排","key":"escalate"}),
            );
            new(
                "/admin/case/EVAL-01/action",
                &format!(
                    "action=questionRelease&qid=EVAL-01-Q1&text=已向責任護理師確認&revision={}",
                    s.rev(BED)
                ),
                "qid",
                "text",
                "action",
                "revision",
            )
        }
        "speech" => new(
            "/admin/speech",
            "consent=yes",
            "consent",
            "consent",
            "consent",
            "",
        ),
        "golden" => new(
            "/admin/golden/run",
            "case=G01&mode=sample&consent=yes",
            "consent",
            "case",
            "mode",
            "",
        ),
        "login" => new(
            "/admin/login",
            &format!(
                "role=admin&username={}&password={}",
                Admin.username(),
                Portal::Back.password()
            ),
            "username",
            "username",
            "role",
            "",
        ),
        // 登出沒有必填文字。缺欄位案例改送缺少登入憑證，其餘測切換身分欄位。
        "logout" => new(
            "/admin/logout",
            "nextRole=system",
            "nextRole",
            "nextRole",
            "nextRole",
            "",
        ),
        _ => panic!("未登錄表單 {name}"),
    }
}

fn explained(r: &HttpResponse) -> bool {
    let html = text(r);
    let main = html
        .split_once("<main ")
        .map_or(html, |(_, v)| v.split("</main>").next().unwrap());
    let message = if let Some((_, rest)) = main.split_once("role=\"alert\"") {
        rest.split("</div>").next().unwrap()
    } else if let Some((_, rest)) = main.split_once("nd-error") {
        rest.split("</div>").next().unwrap()
    } else if let Some((_, rest)) = main.split_once("<p>") {
        rest.split("</p>").next().unwrap()
    } else {
        return false;
    };
    message
        .chars()
        .filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c))
        .count()
        >= 4
        && !["panicked", "SQLITE_", "stack trace"]
            .iter()
            .any(|v| message.contains(v))
}

/// 後台自己的表單。欄位多出來或重複，代表畫面和程式對不上，一律不收，而且要留在原頁說明。
/// 其他是沿用的舊表單，多出來的欄位直接忽略，有錯時轉回原頁並附上說明。
const STRICT: [&str; 15] = [
    "settings", "publish", "close", "disable", "enable", "unlock", "sign-out", "end-session", "end-all", "routine", "tickets", "closed", "backup", "verify", "reviews",
];
fn probe(s: &Site, name: &str, f: &Form, fault: Fault, failures: &mut Vec<String>) {
    let admin = s.cookie(Admin);
    let before = s.state();
    let at = s.count("SELECT max(seq) FROM audit");
    let body = f.corrupt(fault);
    let token = if name == "login" || name == "logout" && matches!(fault, Missing) {
        ""
    } else {
        admin
    };
    let r = s.e.handle(&mk_form(f.path, token, body.as_bytes()));
    let strict = STRICT.contains(&name);
    // 看不見的字元在共用入口清掉，清完還有內容就照存，不能把它寫進資料庫。
    if matches!(fault, Control) && ok(&r) && !s.hidden_characters() {
        return;
    }
    // 表單本來就沒有選項或版號時，這兩種錯誤等於多送一個欄位。
    let added = |key: &str| !f.body.split('&').any(|p| p.split('=').next() == Some(key));
    let extra = matches!(fault, Extra | Duplicate) || matches!(fault, Choice) && added(f.choice) || matches!(fault, Version) && added(f.version);
    if !strict && extra && ok(&r) {
        return;
    }
    // 登出一定要做得到，多送或少送欄位都照樣登出。要結束的登入已經不在時，說明沒有符合的就好。
    // 登入只看帳號和密碼對不對，多送的欄位不影響。
    if name == "logout" || name == "login" && extra && r.header("Set-Cookie").is_some() || name == "end-session" && matches!(fault, Long) && before == s.state() {
        return;
    }
    // 設定一次可以只送幾項，都沒送就是沒有變更。
    if name == "settings" && matches!(fault, Missing) && before == s.state() {
        return;
    }
    // 把業務資料變動、工作階段變動和只追加成功紀錄分開，拒絕本身應留下稽核。
    let issue = if before != s.state() {
        "寫入資料"
    } else if name == "login" && r.header("Set-Cookie").is_some()
        || s.get(Admin, "/admin/api/state").status() != 200
        || matches!(name, "sign-out" | "end-session" | "end-all")
            && s.get(Executor, "/api/state").status() != 200
    {
        "登入狀態變動"
    } else if s.audit().iter().any(|a| a.seq > at && a.outcome == "ok") {
        "新增成功紀錄"
    } else if !strict && r.status() == 303 && loc(&r).contains("err=") {
        return;
    } else if r.status() == 303 && loc(&r).contains("err=") {
        "錯誤轉址"
    } else if !(400..500).contains(&r.status()) || !explained(&r) {
        "回應不符"
    } else {
        return;
    };
    failures.push(format!("{name}/{fault:?}={} {issue}", r.status()));
}

// 一次只破壞一個欄位，避免意外寫入後，下一筆只因狀態已改而遭拒。
fn exercise(names: &[&str]) {
    let mut failures = vec![];
    for &name in names {
        for fault in FAULTS {
            let s = Site::new();
            let f = form(&s, name);
            probe(&s, name, &f, fault, &mut failures);
        }
    }
    assert!(
        failures.is_empty(),
        "應回 4xx 且保留原資料，{} 項不符\n{}",
        failures.len(),
        failures.join("\n")
    );
}

const TEACHING: &[&str] = &["speech", "golden"];
const ACCOUNT: &[&str] = &[
    "disable",
    "enable",
    "unlock",
    "sign-out",
    "end-session",
    "end-all",
    "login",
    "logout",
];
const SETTINGS: &[&str] = &["settings", "publish", "close"];
const FOLLOWUP: &[&str] = &["routine", "tickets", "closed"];
const RECOVERY: &[&str] = &["backup", "verify", "reset", "restore", "import"];
const POLICY: &[&str] = &[
    "pause", "retest", "resume", "maintain", "reviews", "source", "release",
];
const QUALITY: &[&str] = &["kpi", "register", "human", "drill", "value"];

// 用合法版本逐一驗證測資，避免錯誤表單因未登入或前置步驟不全而碰巧被擋。
#[test]
fn valid_admin_form_controls_reach_the_intended_handler() {
    let mut seen = std::collections::BTreeSet::new();
    for group in [TEACHING, ACCOUNT, SETTINGS, FOLLOWUP, RECOVERY, POLICY, QUALITY] {
        for &name in group {
            assert!(seen.insert(name));
            let mut s = Site::new();
            if name == "golden" {
                s.e.site_dir = s.dir.path().to_owned();
            }
            let f = form(&s, name);
            let token = if name == "login" { "" } else { s.cookie(Admin) };
            let before = s.state();
            let seq = s.count("SELECT max(seq) FROM audit");
            let r = s.e.handle(&mk_form(f.path, token, f.body.as_bytes()));
            match name {
                "login" | "logout" => {
                    assert!(r.header("Set-Cookie").is_some());
                    assert_eq!(
                        loc(&r),
                        if name == "login" {
                            "/admin/dashboard"
                        } else {
                            "/admin/login?role=system"
                        }
                    );
                }
                "speech" | "golden" => status(&r, 200),
                _ => {
                    assert!(ok(&r), "{name} {}", summary(&r));
                    assert!(
                        s.state() != before || s.audit().iter().any(|a| a.seq > seq && a.outcome == "ok"),
                        "{name} 未寫入"
                    );
                }
            }
        }
    }
    assert_eq!(seen.len(), 33);
}

#[test]
fn bad_fixed_teaching_forms() {
    exercise(TEACHING);
}
#[test]
fn bad_account_and_session_forms() {
    exercise(ACCOUNT);
}
#[test]
fn bad_settings_and_announcement_forms() {
    exercise(SETTINGS);
}
#[test]
fn bad_routine_and_ticket_forms() {
    exercise(FOLLOWUP);
}
#[test]
fn bad_backup_and_recovery_forms() {
    exercise(RECOVERY);
}
#[test]
fn bad_policy_and_case_forms() {
    exercise(POLICY);
}
#[test]
fn bad_quality_forms() {
    exercise(QUALITY);
}

// 這幾項有明確的欄位限制，獨立執行，避免其他表單的錯誤遮住既有保護。
#[test]
fn strict_field_and_revision_errors_leave_the_station_unchanged() {
    for (name, inputs) in [
        ("publish", &[Missing, Long, Choice][..]),
        ("close", &[Missing, Long, Control, Choice, Version]),
        ("kpi", &[Missing, Long, Choice, Version]),
        ("register", &[Missing, Long, Choice, Version]),
        ("drill", &[Missing, Duplicate, Long, Control, Choice, Version]),
        ("human", &[Missing, Duplicate, Long, Control, Choice, Version]),
        ("value", &[Missing, Duplicate, Long, Control, Choice, Version]),
    ] {
        let s = Site::new();
        let f = form(&s, name);
        let before = s.state();
        for &fault in inputs {
            let r = s.form(Admin, f.path, &f.corrupt(fault));
            assert!(
                (400..500).contains(&r.status()) && explained(&r),
                "{name} {fault:?} {}",
                summary(&r)
            );
            assert_eq!(s.state(), before, "{name} {fault:?}");
        }
    }
}

#[test]
fn unknown_backup_action_never_creates_a_file() {
    let s = Site::new();
    let prior = s.copies();
    let r = s.form(Admin, "/admin/data", "op=typo");
    assert_eq!(s.copies().len(), prior.len(), "備份動作拼錯，仍新增檔案");
    assert!((400..500).contains(&r.status()) && explained(&r));
}

#[test]
fn unknown_backup_name_leaves_no_phantom_metadata() {
    let s = Site::new();
    let r = s.form(Admin, "/admin/data", "op=verify&name=missing.json");
    assert!(
        database::setting(&s.db, "office/backup/missing.json")
            .unwrap()
            .is_none(),
        "不存在的備份卻被寫進 settings"
    );
    assert!((400..500).contains(&r.status()) && explained(&r));
}

#[test]
fn unknown_notice_operation_cannot_publish() {
    let s = Site::new();
    let r = s.form(Admin, "/admin/notices", &NOTICE.replace("op=publish", "op=typo"));
    assert_eq!(s.count("SELECT count(*) FROM notices"), 0, "無效公告動作仍會發布");
    assert!((400..500).contains(&r.status()) && explained(&r));
}

// 事故演練、盲測和試行會依目前進度換表單。同一階段的七種錯誤分開測，
// 再送正確表單進下一階段。意外寫入時，只復原暫存庫的那一份練習，保留稽核。
struct Workshop {
    path: &'static str,
    tried: std::collections::BTreeSet<String>,
    failures: Vec<String>,
    extras_only: bool,
}
impl Workshop {
    fn new(path: &'static str, extras_only: bool) -> Self {
        Self {
            path,
            extras_only,
            tried: Default::default(),
            failures: vec![],
        }
    }
    fn step(&mut self, s: &Site, op: &str, fields: &str) {
        let key = format!("workshop.v1{}", &self.path[6..]);
        let saved = database::setting(&s.db, &key).unwrap().unwrap();
        let revision = serde_json::from_str::<Value>(&saved).unwrap()["revision"]
            .as_i64()
            .unwrap();
        let page = s.page(Admin, self.path);
        assert!(
            page.contains(&format!("name=\"op\" value=\"{op}\"")),
            "頁面沒有 {op}"
        );
        let f = Form {
            path: self.path,
            body: format!("revision={revision}&op={op}&{fields}"),
            required: "op",
            text: "op",
            choice: "op",
            version: "revision",
        };
        if self.tried.insert(op.to_owned()) {
            for fault in FAULTS
                .into_iter()
                .filter(|fault| matches!(fault, Extra) == self.extras_only)
            {
                probe(s, op, &f, fault, &mut self.failures);
                if database::setting(&s.db, &key).unwrap().as_deref() != Some(&saved) {
                    database::save_setting(&s.db, &key, &saved).unwrap();
                }
            }
        }
        let seq = s.count("SELECT max(seq) FROM audit");
        s.save(Admin, self.path, &f.body);
        let now = database::setting(&s.db, &key).unwrap().unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&now).unwrap()["revision"],
            revision + 1
        );
        let row = s.audit().remove(0);
        assert!(
            row.seq > seq && row.action == "登錄風險或演練" && row.outcome == "ok",
            "{op} 沒有成功稽核"
        );
    }
    fn finish(self, n: usize) {
        assert_eq!(self.tried.len(), n);
        assert!(
            self.failures.is_empty(),
            "應回 4xx 且保留原資料，{} 項不符\n{}",
            self.failures.len(),
            self.failures.join("\n")
        );
    }
}

fn drill(extras_only: bool) {
    let mut w = Workshop::new("/admin/safety/drill", extras_only);
    for stop in [false, true] {
        let s = Site::new();
        s.save(Admin, w.path, DRILL);
        if stop {
            w.step(&s, "stop", "incident=DR-0001&actor=RN01&minute=5&stop_id=DR-0001");
            continue;
        }
        for (op, minute, data) in [
            ("pause", 1, "suspended=yes&pause_ref=P1"),
            ("take", 3, "backup=RN02&paper=yes"),
            (
                "notify",
                5,
                "bed=EVAL-01&sent=4&recipient=RN02&manager=S01&corrected=yes",
            ),
            ("save", 6, "preserved=yes&original=LOG01&source=V421"),
            ("balance", 7, "copies_EVAL-01=1&open_EVAL-01=2&owner_EVAL-01=RN03"),
            ("cause", 8, "cause=outage&fix=restore&repair=FIX01&owner=IT01"),
            ("test", 9, "build=V430&failed=A01&fixed=G04&fresh=T01&result=pass"),
            (
                "approve",
                10,
                "decision_kind=allow&decision=D1&remains=attention&limit=limited&accept=yes&days=10",
            ),
        ] {
            let actor = if op == "approve" { "S01" } else { "RN01" };
            w.step(
                &s,
                op,
                &format!("incident=DR-0001&actor={actor}&minute={minute}&{data}"),
            );
        }
    }
    w.finish(9);
}

fn human(extras_only: bool) {
    let mut w = Workshop::new("/admin/safety/human", extras_only);
    let s = Site::new();
    s.save(Admin, w.path, HUMAN);
    w.step(&s, "cancel", "confirm_cancel=yes");
    s.save(Admin, w.path, &HUMAN.replace("revision=0", "revision=2"));
    for step in 1..=6 {
        let fields = format!("step={step}");
        let mut page = s.page(Admin, w.path);
        if page.contains("name=\"op\" value=\"resume\"") {
            w.step(&s, "resume", &fields);
            page = s.page(Admin, w.path);
        }
        let choice = if page.contains("name=\"op\" value=\"source\"") {
            w.step(&s, "source", &fields);
            "hold"
        } else {
            "pending"
        };
        w.step(&s, "answer", &format!("{fields}&choice={choice}"));
    }
    w.step(&s, "hide", "");
    // 用已交卷的合成練習準備一個可移除的虛擬代號，不做任何本人登記聲明。
    let key = "workshop.v1/safety/human";
    let mut state: Value = serde_json::from_str(&database::setting(&s.db, key).unwrap().unwrap()).unwrap();
    let mut copy = state["data"]["rounds"][0].clone();
    copy["code"] = json!("P027");
    state["data"]["rounds"].as_array_mut().unwrap().push(copy);
    database::save_setting(&s.db, key, &state.to_string()).unwrap();
    w.step(&s, "delete", "code=P027&confirm_code=P027&confirm_delete=yes");
    w.step(&s, "clear_practice", "confirm_practice=yes");
    w.finish(7);
}

fn value(extras_only: bool) {
    let mut w = Workshop::new("/admin/safety/value", extras_only);
    let s = Site::new();
    let kpi=format!("{KPI}&order=AB&a.status=complete&a.humanMinutes=12&a.startedAt=2026-12-01T15:00&a.endedAt=2026-12-01T15:12&b.status=complete&b.humanMinutes=8&b.startedAt=2026-12-01T15:13&b.endedAt=2026-12-01T15:30&initial.text=合成範本");
    s.save(Admin, "/admin/kpi/EVAL-01", &kpi);
    s.save(Admin, w.path, &log::value_form(&s));
    for (op,fields) in [
        ("reading","case=EVAL-01&order=AC&edits0=1&edits2=1&understood0=yes&understood2=yes&evidence=DOC2"),
        ("cost","basis=A&cost_ref=H01&setup=3600&monthly=0&hour=300&volume0=20&saved0=-1&variable0=0&volume1=30&saved1=2&variable1=0&volume2=120&saved2=2&variable2=1"),
        ("review","stage=0&scope=template&decision=hold&sample=10&owner=QA&report=DOC1"),
    ] {
        let html=s.page(Admin,w.path);
        let token=attr(&html,"name=\"snapshot\" value=\"");
        let series=attr(&html,"name=\"series\" value=\"");
        w.step(&s,op,&format!("series={series}&snapshot={token}&{fields}"));
    }
    w.finish(3);
}

#[test]
fn workshop_followup_forms_and_audit() {
    drill(false);
    human(false);
    value(false);
}
#[test]
fn bad_drill_followup_forms() {
    drill(true);
}
#[test]
fn bad_human_followup_forms() {
    human(true);
}
#[test]
fn bad_value_followup_forms() {
    value(true);
}
