//! 管理後台獨立複核。使用本副本的 target-cx/review，所有帳號與資料均為合成教學案例。
//! cargo test --locked --offline --test office_bugs -- --test-threads=1 --nocapture
//! 另加 --ignored 重跑耗時的隨機與大量資料檢查。模型與音檔路徑依報告指定。
mod common;
use common::{
    case_snapshot, drive_to_phase, login_cookie, mk_form, mk_get, mk_post, post_action,
    workspace_dir, Rng, TempDir,
};
use handoff_core::{
    backup, database,
    engine::{url_encode, HttpResponse, ServerEngine},
    office::{audit, backups, config::Config, tickets},
    workflow::Workflow,
    CaseId, Phase, Portal, Role, ISO8601,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    time::Instant,
};

const BED: CaseId = CaseId::Eval01;
fn sandbox() -> TempDir { TempDir::new("office-bugs") }
fn station(dir: &Path) -> ServerEngine {
    let eng = ServerEngine::new(workspace_dir(), dir, 18764, None, None, None);
    eng.init_store().unwrap();
    eng
}
fn login(e: &ServerEngine, role: Role) -> String {
    login_cookie(e, role, role.portal())
}
fn get(e: &ServerEngine, ck: &str, url: &str) -> String {
    let r = e.handle(&mk_get(url, ck, ""));
    assert_eq!(r.status(), 200, "{url}");
    String::from_utf8(r.body().to_vec()).unwrap()
}
fn post(e: &ServerEngine, ck: &str, url: &str, form: &str) -> HttpResponse {
    e.handle(&mk_form(url, ck, form.as_bytes()))
}
fn success(r: &HttpResponse) -> bool {
    (200..400).contains(&r.status())
        && !r.header("Location").is_some_and(|loc| loc.contains("err="))
}
fn reset_form(e: &ServerEngine, bed: CaseId, mode: &str) -> String {
    let id = bed.as_str();
    format!(
        "boot={}&scope={id}&mode={mode}&confirm={id}&rev.{id}={}",
        e.boot_id,
        e.get_cases_snapshot().2[bed.idx()]
    )
}
fn restore_form(e: &ServerEngine, ck: &str) -> Option<String> {
    let list = get(e, ck, "/admin/data");
    let id = list.split_once("restorePreview=")?.1.split('#').next()?;
    let page = get(e, ck, &format!("/admin/data?restorePreview={id}"));
    let html = page
        .split_once("action=\"/admin/restore-reset\"")?
        .1
        .split("</form>")
        .next()?;
    let mut f = String::new();
    for input in html.split("<input type=\"hidden\" name=\"").skip(1) {
        let (k, v) = input.split_once("\" value=\"")?;
        f.push_str(&format!(
            "{}={}&",
            url_encode(k),
            url_encode(v.split('"').next()?)
        ));
    }
    f.push_str(&format!(
        "confirm={}",
        url_encode(
            html.split_once("data-restore-expected=\"")?
                .1
                .split('"')
                .next()?
        )
    ));
    Some(f)
}
fn approved(e: &ServerEngine, out: &str) {
    assert_eq!(
        post_action(e, out, BED, "generate", r#"{"confirmed":true}"#).status(),
        200
    );
    drive_to_phase(e, BED, Phase::Receive, out, "", "");
}
fn pause(e: &ServerEngine, ck: &str) {
    assert!(success(&post(
        e,
        ck,
        "/admin/governance",
        "engine=template&case=EVAL-01&seq=0&action=pause&reason=測試暫停此版"
    )));
}
/// 頁面上以某個字開頭的隱藏欄位。
fn hidden(html: &str, prefix: &str) -> Vec<(String, String)> {
    html.split("<input type=\"hidden\" name=\"")
        .skip(1)
        .filter_map(|part| part.split_once("\" value=\""))
        .filter(|(name, _)| name.starts_with(prefix))
        .map(|(name, rest)| (name.to_owned(), rest.split('"').next().unwrap_or("").to_owned()))
        .collect()
}
fn setting_revision(db: &rusqlite::Connection, path: &str) -> i64 {
    database::setting(db, &format!("workshop.v1{path}"))
        .unwrap()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v["revision"].as_i64())
        .unwrap_or(0)
}

#[test]
#[ignore = "同一份進度連續送 3000 次，逐次核對 13 床、稽核與備份還原"]
fn random_forms() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let db = database::open(dir).unwrap();
    let mut users = Role::ALL.map(|r| login(&e, r));
    let admin = login(&e, Role::Admin);
    approved(&e, &users[0]);
    pause(&e, &admin);
    let run = case_snapshot(&e, BED).details.round.id;
    assert!(success(&post(
        &e,
        &users[1],
        "/report",
        "kind=draft&bed=EVAL-01&body=這是第一筆合成回報"
    )));
    let auto = backups::list(dir).unwrap()[0].name.clone();
    let mut rand = Rng::new(390995);
    let mut codes = BTreeMap::new();
    let mut paths = BTreeMap::new();
    let mut roles = [0usize; 6];
    let mut errors = Vec::new();
    let mut ops=vec![
        ("accounts","op=disable&role=executor&why=合成帳號暫停"),
        ("accounts","op=enable&role=executor&why=合成帳號恢復"),
        ("accounts","op=unlock&role=executor"),
        ("accounts","op=sign-out&role=incoming"),
        ("accounts","op=end-session&session=none"),
        ("accounts","op=end-all"),
        ("accounts","op=disable&role=admin&why=錯誤範例"),
        ("settings","idle=0&lock-fails=3&backup-keep=7&show-demo=off&front-open=off"),
        ("settings","idle=30&lock-fails=5&backup-daily=on&accept-minutes=15&model-scope=eval&show-demo=on&front-open=on"),
        ("settings","idle=60&idle=30"),
        ("notices","op=publish&level=info&title=例行查核&body=檢查教學工作站"),
        ("notices","op=close&no=1"),
        ("tickets","no=1&state=working&note=已核對原始來源"),
        ("tickets","no=1&state=closed&note=確認已經處理"),
        ("routine","job=audit&note=檢查結果正常"),
        ("routine","job=restore&note=不應人工代填"),
        ("reviews","engine=template&edition=1&result=clear&note=已核對測試稿"),
        ("data","op=backup"),
        ("data","op=verify"),
        ("reset","timer-only"),
        ("reset","handoff-and-timer"),
        ("restore-reset",""),
        ("case/EVAL-01/action","action=updateSource"),
        ("case/EVAL-02/action","action=questionRelease&qid=EVAL-02-Q1&text=依原件核對"),
        ("kpi/EVAL-03","scope=model&engine=model&evaluator=QA"),
        ("governance","engine=template&action=retest&case=EVAL-01&tester=QA-1&reason=核對目前版本並測試"),
        ("governance","engine=template&action=pause&case=EVAL-01&reason=測試此版停用"),
        ("governance","engine=template&action=resume&signed=yes&accepted=yes&confirm=ward.admin&reviewer=QA-2&reason=完成版本查核&fixedEvidence=固定題核對完成&freshEvidence=新題核對完成&residualRisk=合成測試仍需覆核紀錄"),
        ("import","legacyJson=%7B%7D"),
        ("safety","risk=L01&owner=QA&decision=降低&residual=仍須追蹤"),
        ("safety/drill","op=start&mode=offline&risk=P02&sla=20&stage_EVAL-01=accepted&actor=QA"),
        ("safety/human","op=start&mode=practice&experience=mid&stage=before&attest=&code="),
        ("safety/value","op=select"),
        ("safety/value","op=review&stage=0&decision=hold&scope=template&sample=1&owner=QA&report=DOC"),
        ("safety/value","op=reading&case=EVAL-01&order=AC&edits0=1&edits2=1&understood0=yes&understood2=yes&evidence=T01"),
        ("safety/value","op=cost&basis=A&setup=400&monthly=80&hour=300&cost_ref=T01&volume0=20&volume1=30&volume2=40&saved0=1&saved1=2&saved2=3&variable0=0&variable1=0&variable2=0"),
        ("speech","consent=yes"),
        ("golden/run","case=G01&consent=yes&mode=sample"),
        ("logout",""),
        ("login",""),
    ];
    for op in [
        "pause", "take", "notify", "save", "balance", "cause", "test", "approve", "stop",
    ] {
        ops.push(("safety/drill", op));
    }
    for op in [
        "answer",
        "resume",
        "cancel",
        "source",
        "clear_practice",
        "hide",
        "delete",
    ] {
        ops.push(("safety/human", op));
    }
    let mut seen = vec![0usize; ops.len()];
    let mut good = 0;
    let mut bad = 0;
    let mut last_seq = 0;
    let start = Instant::now();
    let checkpoint = dir.join("check.json");
    let restore = dir.join("trial");
    for i in 1..=3000 {
        let n = rand.usize_range(0, ops.len() - 1);
        seen[n] += 1;
        let (path, spec) = ops[n];
        let url = format!("/admin/{path}");
        let who = *rand.pick(&[0usize, 1, 2, 3, 3, 3, 3, 4, 4, 5]);
        roles[who] += 1;
        if who == 3
            && e.handle(&mk_get("/admin/api/engines", &users[3], ""))
                .status()
                != 200
        {
            users[3] = login(&e, Role::Admin);
        }
        if who == 4
            && e.handle(&mk_get("/admin/api/engines", &users[4], ""))
                .status()
                != 200
        {
            users[4] = login(&e, Role::System);
        }
        let ck = users.get(who).map_or("", String::as_str);
        let mut form = spec.to_string();
        match path {
            "login" => {
                let role = if rand.bool() {
                    Role::Admin
                } else {
                    Role::System
                };
                form = format!(
                    "role={}&username={}&password={}",
                    role.as_str(),
                    role.username(),
                    url_encode(Portal::Back.password())
                );
            }
            "data" if spec == "op=verify" => form.push_str(&format!("&name={}", url_encode(&auto))),
            "reset" => form = reset_form(&e, CaseId::Eval04, spec),
            "restore-reset" if who == 3 => form = restore_form(&e, ck).unwrap_or_default(),
            "reviews" => form.push_str(&format!("&run={run}")),
            "tickets" => form.push_str(&format!(
                "&steps={}",
                tickets::list(&db).unwrap()[0].steps.len()
            )),
            "notices" if spec.contains("close") => {
                form = format!(
                    "op=close&no={}",
                    db.query_row(
                        "SELECT coalesce(max(no),0) FROM notices WHERE closed_at=''",
                        [],
                        |r| r.get::<_, i64>(0)
                    )
                    .unwrap()
                )
            }
            "case/EVAL-01/action" => form.push_str(&format!(
                "&revision={}",
                e.get_cases_snapshot().2[BED.idx()]
            )),
            "case/EVAL-02/action" => form.push_str("&revision=0"),
            "kpi/EVAL-03" => form.push_str(&format!(
                "&revision={}",
                db.query_row(
                    "SELECT coalesce(max(revision),0) FROM ratings WHERE case_id='EVAL-03'",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap()
            )),
            "governance" => form.push_str(&format!(
                "&seq={}",
                db.query_row(
                    "SELECT coalesce(max(seq),0) FROM governance WHERE engine='template'",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap()
            )),
            p if p.starts_with("safety") => {
                if !form.contains('=') {
                    form=format!("op={spec}&incident=DR-0001&step=1&actor=QA&choice=hold&confirm_cancel=yes&confirm_practice=yes");
                }
                form.push_str(&format!(
                    "&revision={}",
                    setting_revision(&db, &format!("/{p}"))
                ));
                if p == "safety/value" && who == 3 {
                    let html = get(&e, ck, &url);
                    for key in ["series", "snapshot"] {
                        if let Some((_, part)) =
                            html.split_once(&format!("name=\"{key}\" value=\""))
                        {
                            form.push_str(&format!("&{key}={}", part.split('"').next().unwrap()));
                        }
                    }
                }
            }
            _ => {}
        }
        if rand.usize_range(0, 3) == 0 {
            form = rand
                .pick(&[
                    "",
                    "op=unknown",
                    "revision=-1&op=delete",
                    "note=%01%0A&why=%E2%80%8B",
                    "op=verify&name=missing.json",
                    "idle=15&idle=30",
                    "op=close&no=abc",
                    "op=publish&level=info&title=測試&body=太短",
                ])
                .to_string();
            bad += 1;
        }
        let r = post(&e, ck, &url, &form);
        if success(&r) {
            good += 1;
        }
        *codes.entry(r.status()).or_insert(0usize) += 1;
        let entry = paths.entry(path).or_insert([0usize; 2]);
        entry[0] += 1;
        entry[1] += usize::from(success(&r));
        if r.status() >= 500 {
            errors.push((i, path, r.status()));
        }
        let chain = audit::verify(&db).unwrap();
        assert!(
            chain.broken.is_none() && chain.total >= last_seq,
            "#{i} {path} {chain:?}"
        );
        last_seq = chain.total;
        let state = database::snapshot(dir, "station").unwrap().unwrap();
        let snap =
            handoff_core::StoreDoc::from_json(&handoff_core::json::Json::parse(&state).unwrap())
                .unwrap();
        let (_, live, revs) = e.get_cases_snapshot();
        for id in CaseId::ALL {
            let j = id.idx();
            let bed = snap.cases[j].as_ref().unwrap();
            assert!(Workflow::valid_stored_case(id, bed), "#{i} {id:?}");
            assert_eq!(snap.revisions[j], Some(revs[j]));
            assert_eq!(bed.phase, live[j].phase);
            assert_eq!(bed.draft, live[j].draft);
        }
        fs::write(&checkpoint, backup::export(dir).unwrap()).unwrap();
        backup::restore(&checkpoint, &restore)
            .unwrap_or_else(|err| panic!("#{i} {url}: {}", err.message));
        assert_eq!(
            database::snapshot(&restore, "station").unwrap().unwrap(),
            state
        );
        fs::remove_dir_all(&restore).unwrap();
        if i % 100 == 0 {
            backups::verify(dir, &auto, Role::Admin, "").unwrap();
            println!(
                "#{i} audit={last_seq} errors={errors:?} elapsed={:.1}s",
                start.elapsed().as_secs_f64()
            );
        }
    }
    println!("statuses={codes:?} roles={roles:?} paths(total/success)={paths:?} replaced={bad} successes={good} min_per_variant={}",seen.iter().min().unwrap());
    assert!(seen.iter().all(|&k| k > 0) && errors.is_empty());
    assert_eq!(audit::verify(&db).unwrap().broken, None);
}
// END RANDOM

fn seed_large(e: &ServerEngine) {
    let mut db = database::open(&e.data_dir).unwrap();
    let tx = db.transaction().unwrap();
    for n in 1..=300 {
        tickets::create(
            &tx,
            &tickets::Report {
                kind: "screen",
                bed: None,
                edition: String::new(),
                engine: "",
                body: &format!("模擬按鈕無法使用 {n}"),
            },
            Role::Incoming,
            "LOAD",
        )
        .unwrap();
    }
    let count: i64 = tx
        .query_row("SELECT count(*) FROM audit", [], |r| r.get(0))
        .unwrap();
    for _ in count..20_000 {
        audit::append(
            &tx,
            &audit::Event {
                kind: "signin",
                action: "登入失敗",
                outcome: "failed",
                target: "未知帳號",
                ..Default::default()
            },
        )
        .unwrap();
    }
    tx.commit().unwrap();
    let folder = backups::folder(&e.data_dir);
    for n in 1..500 {
        fs::write(
            folder.join(format!(
                "交班備份_20250101_{:02}{:02}00_手動.json",
                n / 60,
                n % 60
            )),
            [],
        )
        .unwrap();
    }
    assert_eq!(backups::list(&e.data_dir).unwrap().len(), 500);
    assert_eq!(tickets::list(&db).unwrap().len(), 300);
    assert_eq!(
        audit::verify(&db).unwrap(),
        audit::Chain {
            total: 20_000,
            broken: None
        }
    );
}
fn paths() -> Vec<String> {
    let mut out = [
        "login",
        "dashboard",
        "triage",
        "triage?filter=all",
        "tickets",
        "tickets?closed=1",
        "notices",
        "governance",
        "usage",
        "usage?days=30",
        "usage?days=0",
        "drafts",
        "drafts?view=runs",
        "rules",
        "accounts",
        "accounts?tab=online",
        "accounts?tab=roles",
        "audit",
        "audit?view=changes",
        "audit?view=signin",
        "audit?view=blocked",
        "audit?view=versions",
        "audit?view=exports",
        "audit?q=查無紀錄",
        "history",
        "system",
        "data",
        "catalog",
        "routine",
        "settings",
        "kpi",
        "evidence",
        "safety",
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
        "replay",
        "downtime.html",
        "data?previewScope=all&previewMode=timer-only",
        "audit.csv",
        "backup.json",
        "metrics.json",
        "triage.csv",
        "quality.json",
        "eval-cases.json",
        "safety/export.json",
        "safety/batch.json",
        "golden/export.json",
        "golden/pilot.json",
        "golden/quote.json",
        "api/state",
        "api/engines",
        "api/evaluations",
        "api/session",
        "api/events",
    ]
    .into_iter()
    .map(|s| format!("/admin/{s}"))
    .collect::<Vec<_>>();
    out.extend(CaseId::ALL.map(|id| format!("/admin/case/{}", id.as_str())));
    out.extend(CaseId::EVAL.map(|id| format!("/admin/kpi/{}", id.as_str())));
    out.extend(handoff_core::golden::IDS.map(|id| format!("/admin/golden?case={id}")));
    out.extend(
        [
            "L01", "L02", "A01", "A02", "A03", "H01", "H02", "H03", "H04", "H05", "H06", "P01",
            "P02",
        ]
        .map(|risk| format!("/admin/safety?risk={risk}")),
    );
    out.extend(CaseId::EVAL.map(|id| format!("/admin/replay?case={}", id.as_str())));
    out
}
fn bench<T>(mut f: impl FnMut() -> T) -> ([u128; 3], T) {
    let mut t = [0u128; 3];
    let mut out = None;
    for ms in &mut t {
        let now = Instant::now();
        let r = f();
        *ms = now.elapsed().as_micros();
        out = Some(r);
    }
    (t, out.unwrap())
}

#[test]
#[ignore = "大量資料回應時間、輸出 HTML 與 CSV 筆數"]
fn perf_and_pages() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let admin = login(&e, Role::Admin);
    let monitor = login(&e, Role::System);
    let out = login(&e, Role::Outgoing);
    let db = database::open(dir).unwrap();
    let pages = dir.join("pages");
    fs::create_dir(&pages).unwrap();
    let save =
        |name: &str, data: &[u8]| fs::write(pages.join(format!("{name}.html")), data).unwrap();
    save("pristine", get(&e, &admin, "/admin/data").as_bytes());
    approved(&e, &out);
    assert!(success(&post(
        &e,
        &admin,
        "/admin/notices",
        "op=publish&level=info&title=演練&body=今天檢查系統"
    )));
    pause(&e, &admin);
    let run = case_snapshot(&e, BED).details.round.id;
    let mut urls = paths();
    urls.push(format!("/admin/drafts?id={run}&v=1"));
    let reset = reset_form(&e, CaseId::Eval02, "timer-only");
    assert!(success(&post(&e, &admin, "/admin/reset", &reset)));
    let doc = get(&e, &admin, "/admin/data");
    let token = doc
        .split_once("restorePreview=")
        .unwrap()
        .1
        .split('#')
        .next()
        .unwrap();
    urls.push(format!("/admin/data?restorePreview={token}"));
    seed_large(&e);
    let measured = |url: &str, ck: &str, tag: &str| {
        let (mut us, r) = bench(|| e.handle(&mk_get(url, ck, "")));
        us.sort();
        println!(
            "PAGE {tag} {} {} {} {} {} {url}",
            r.status(),
            us[0],
            us[1],
            us[2],
            r.body().len()
        );
        if r.header("Content-Type")
            .is_some_and(|s| s.starts_with("text/html"))
        {
            save(&format!("{tag}{}", url.replace('/', "_")), r.body());
        }
    };
    for url in &urls {
        measured(url, &admin, "admin");
    }
    for p in [
        "dashboard",
        "audit",
        "audit.csv",
        "system",
        "history",
        "flow",
    ] {
        measured(&format!("/admin/{p}"), &monitor, "system");
    }
    measured("/report", &out, "front");
    save(
        "speech-ok",
        post(&e, &admin, "/admin/speech", "consent=yes").body(),
    );
    save(
        "notice-error",
        post(
            &e,
            &admin,
            "/admin/notices",
            "level=info&title=少&body=保留這一段",
        )
        .body(),
    );
    save(
        "denied",
        e.handle(&mk_get("/admin/settings", &monitor, "")).body(),
    );
    println!("verify_us={:?}", bench(|| audit::verify(&db).unwrap()).0);
    println!("list_us={:?}", bench(|| backups::list(dir).unwrap()).0);
    println!("tickets_us={:?}", bench(|| tickets::list(&db).unwrap()).0);
    println!("json_us={:?}", bench(|| backup::export(dir).unwrap()).0);
    println!(
        "search_us={:?}",
        bench(|| audit::search(&db, &audit::Filter::default(), 20_000, 0).unwrap()).0
    );
    let raw = fs::read(workspace_dir().join("evidence/week15/ward.json")).unwrap();
    let doc: Value = serde_json::from_slice(&raw).unwrap();
    let initial = Workflow::initial_state();
    let samples = doc["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["fallback_reason"].is_null())
        .map(|v| {
            let id = CaseId::parse(v["case"].as_str().unwrap()).unwrap();
            let mut c = initial[id.idx()].clone();
            c.draft = v["output"].as_str().unwrap().into();
            (id, c)
        })
        .collect::<Vec<_>>();
    println!(
        "replay_issues_us={:?}",
        bench(|| samples
            .iter()
            .map(|(id, c)| handoff_core::clinical::issues(*id, c).len())
            .sum::<usize>())
        .0
    );
    println!(
        "replay_review_us={:?}",
        bench(|| samples
            .iter()
            .map(|(id, c)| handoff_core::clinical::needs_review(*id, c).len())
            .sum::<usize>())
        .0
    );
    println!(
        "checks_us={:?}",
        bench(|| handoff_core::office::health::checks(
            &workspace_dir(),
            dir,
            &Config::default(),
            ISO8601::now_ms()
        )
        .unwrap())
        .0
    );
    let n = audit::verify(&db).unwrap().total as usize;
    let csv = get(&e, &admin, "/admin/audit.csv?from=");
    let records = csv.lines().count() - 1;
    println!("CSV expected={n} actual={records}");
    if std::env::var_os("OFFICE_REVIEW_CAPTURE").is_some() {
        println!(
            "capture={}",
            tmp.path().file_name().unwrap().to_str().unwrap()
        );
        std::mem::forget(tmp);
    }
    assert_eq!(n, records, "匯出這次查到的 CSV");
}
// END PERF

fn count(db: &rusqlite::Connection, action: &str) -> i64 {
    db.query_row("SELECT count(*) FROM audit WHERE action=?", [action], |r| {
        r.get(0)
    })
    .unwrap()
}
fn snapshot(dir: &Path) -> Vec<u8> {
    database::snapshot(dir, "station").unwrap().unwrap()
}
fn block_audit(db: &rusqlite::Connection, action: &str) {
    assert!(action.chars().all(|c| c.is_alphanumeric()));
    db.execute_batch(&format!("CREATE TRIGGER fail_log BEFORE INSERT ON audit WHEN NEW.action='{action}' BEGIN SELECT RAISE(ABORT,'review: simulated write failure'); END;")).unwrap();
}
#[test]
fn reset_must_not_commit_without_its_audit() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let db = database::open(tmp.path()).unwrap();
    let admin = login(&e, Role::Admin);
    let out = login(&e, Role::Outgoing);
    approved(&e, &out);
    let before = snapshot(tmp.path());
    block_audit(&db, "清除床位進度");
    let r = post(
        &e,
        &admin,
        "/admin/reset",
        &reset_form(&e, BED, "handoff-and-timer"),
    );
    let actual = (
        r.status(),
        success(&r),
        case_snapshot(&e, BED).phase,
        count(&db, "清除床位進度"),
        audit::verify(&db).unwrap().broken,
        snapshot(tmp.path()) == before,
    );
    println!("reset (status,success,phase,count,broken,unchanged)={actual:?}");
    assert!(!success(&r) && actual.5, "{actual:?}");
}
#[test]
fn clear_timers_does_not_republish() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let db = database::open(tmp.path()).unwrap();
    let admin = login(&e, Role::Admin);
    let out = login(&e, Role::Outgoing);
    approved(&e, &out);
    let first = audit::counts(&db, "").unwrap();
    let mut totals = vec![first[0]];
    for _ in 0..2 {
        assert!(success(&post(
            &e,
            &admin,
            "/admin/reset",
            &reset_form(&e, BED, "timer-only")
        )));
        totals.push(audit::counts(&db, "").unwrap()[0]);
    }
    assert_eq!(database::publications(tmp.path(), None).unwrap().len(), 1);
    assert_eq!(totals, [1, 1, 1]);
}
#[test]
fn withdrawal_is_not_duplicated_by_clear() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let db = database::open(tmp.path()).unwrap();
    let admin = login(&e, Role::Admin);
    let out = login(&e, Role::Outgoing);
    approved(&e, &out);
    assert_eq!(
        post_action(&e, &out, BED, "recall", r#"{"text":"重新查核說明"}"#).status(),
        200
    );
    assert!(success(&post(
        &e,
        &admin,
        "/admin/reset",
        &reset_form(&e, BED, "timer-only")
    )));
    assert_eq!(audit::counts(&db, "").unwrap(), [1, 0, 1]);
}
#[test]
fn failed_backup_must_not_suppress_the_retry() {
    let tmp = sandbox();
    let dir = tmp.path();
    database::setup(dir).unwrap();
    let db = database::open(dir).unwrap();
    block_audit(&db, "自動備份");
    // 只有新資料庫，開站才產生第一份備份。
    let e = station(dir);
    db.execute_batch("DROP TRIGGER fail_log").unwrap();
    e.daily_backup();
    let items = backups::list(dir).unwrap();
    assert_eq!(items.len(), 1);
    let note = &items[0].note;
    let exported = backups::read(dir, &items[0].name).is_ok();
    let logged = count(&db, "自動備份");
    assert_eq!(
        (note.sha.len(), note.at.is_empty(), logged, exported),
        (64, false, 1, true)
    );
}
#[test]
fn retention_does_not_remove_unmanaged_copies() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let folder = backups::folder(dir);
    let original = &backups::list(dir).unwrap()[0].name;
    let copy = folder.join("交班備份_20000101_自行保留_自動轉存.json");
    fs::rename(folder.join(original), &copy).unwrap();
    for i in 1..=13 {
        fs::copy(
            &copy,
            folder.join(format!("交班備份_200101{i:02}_080000_自動.json")),
        )
        .unwrap();
    }
    e.daily_backup();
    assert!(copy.exists(), "自行保留的檔案遭移除");
}
#[test]
fn daily_does_not_delete_new_backup_after_clock_rollback() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let folder = backups::folder(dir);
    let old = &backups::list(dir).unwrap()[0];
    let db = database::open(dir).unwrap();
    let bytes = fs::read(folder.join(&old.name)).unwrap();
    fs::remove_file(folder.join(&old.name)).unwrap();
    for i in 1..=14 {
        let name = format!("交班備份_209901{i:02}_080000_自動.json");
        fs::write(folder.join(&name), &bytes).unwrap();
        let mut note = old.note.clone();
        note.at = format!("2099-01-{i:02}T00:00:00.000Z");
        database::save_setting(
            &db,
            &format!("office/backup/{name}"),
            &serde_json::to_string(&note).unwrap(),
        )
        .unwrap();
    }
    approved(&e, &login(&e, Role::Outgoing));
    let name = backups::daily(dir, &Config::default()).unwrap().unwrap();
    let today = folder.join(name);
    let current = backups::list(dir).unwrap();
    println!(
        "returned_exists={} count={} stale={} removed={}",
        today.exists(),
        current.len(),
        backups::stale(&current, ISO8601::now_ms()),
        count(&db, "刪除過期備份")
    );
    assert!(today.is_file(), "剛成功建立的備份必須仍在");
}
#[test]
fn changed_retention_applies_without_waiting_for_next_date() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let admin = login(&e, Role::Admin);
    let folder = backups::folder(dir);
    let old = &backups::list(dir).unwrap()[0];
    let db = database::open(dir).unwrap();
    for i in 1..=8 {
        let name = format!("交班備份_200101{i:02}_080000_自動.json");
        fs::copy(folder.join(&old.name), folder.join(&name)).unwrap();
        let mut note = old.note.clone();
        note.at = format!("2001-01-{i:02}T00:00:00.000Z");
        database::save_setting(
            &db,
            &format!("office/backup/{name}"),
            &serde_json::to_string(&note).unwrap(),
        )
        .unwrap();
    }
    assert!(success(&post(
        &e,
        &admin,
        "/admin/settings",
        "backup-keep=7"
    )));
    e.daily_backup();
    assert_eq!(backups::list(dir).unwrap().len(), 7);
}
#[test]
fn restore_pre_office_backup_backfills_history() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    approved(&e, &login(&e, Role::Outgoing));
    let db = database::open(dir).unwrap();
    assert_eq!(audit::counts(&db, "").unwrap()[0], 1);
    let mut old: Value = serde_json::from_slice(&backup::export(dir).unwrap()).unwrap();
    let tables = old["tables"].as_object_mut().unwrap();
    for t in ["audit", "accounts", "notices", "tickets", "reviews", "incidents"] {
        tables.remove(t);
    }
    tables["settings"]
        .as_array_mut()
        .unwrap()
        .retain(|r| !r[0].as_str().unwrap().starts_with("office/"));
    let input = dir.join("old.json");
    let dest = dir.join("old");
    fs::write(&input, old.to_string()).unwrap();
    backup::restore(&input, &dest).unwrap();
    backups::mark_restored(&dest, &input).unwrap();
    let reopened = station(&dest);
    let db = database::open(&dest).unwrap();
    assert_eq!(case_snapshot(&reopened, BED).versions.len(), 1);
    assert_eq!(audit::counts(&db, "").unwrap()[0], 1);
}
#[test]
fn failed_backfill_can_retry_all_rows() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    approved(&e, &login(&e, Role::Outgoing));
    drop(e);
    let db = database::open(dir).unwrap();
    db.execute_batch("DELETE FROM audit; DELETE FROM settings WHERE name='office/audit-head';
    CREATE TRIGGER fail_second BEFORE INSERT ON audit WHEN NEW.seq=2 BEGIN SELECT RAISE(ABORT,'review failure'); END;").unwrap();
    let e = ServerEngine::new(workspace_dir(), dir, 18764, None, None, None);
    assert!(e.init_store().is_err());
    drop(e);
    db.execute_batch("DROP TRIGGER fail_second").unwrap();
    let left = audit::verify(&db).unwrap().total;
    let reopened = station(dir);
    let logs = audit::counts(&db, "").unwrap();
    println!(
        "after failure left={left}, reopened counts={logs:?}, broken={:?}",
        audit::verify(&db).unwrap().broken
    );
    assert_eq!(
        logs[0] as usize,
        case_snapshot(&reopened, BED).versions.len()
    );
}
#[test]
fn verify_rejects_missing_office_table_in_new_backup() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let a = login(&e, Role::Admin);
    assert!(success(&post(
        &e,
        &a,
        "/admin/accounts",
        "op=disable&role=executor&why=測試先停用"
    )));
    let mut data: Value = serde_json::from_slice(&backup::export(dir).unwrap()).unwrap();
    data["tables"].as_object_mut().unwrap().remove("accounts");
    let file = dir.join("truncated.json");
    fs::write(&file, data.to_string()).unwrap();
    let dest = dir.join("trial");
    let restored = backup::restore(&file, &dest);
    if restored.is_ok() {
        let e = station(&dest);
        println!(
            "restored missing accounts, executor login={}",
            login(&e, Role::Executor).len() > 0
        );
    }
    assert!(restored.is_err(), "含新版稽核及停用事件，卻缺少帳號表");
}
#[test]
fn verify_detects_unreadable_rounds() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    approved(&e, &login(&e, Role::Outgoing));
    let db = database::open(dir).unwrap();
    db.execute("UPDATE rounds SET details='{'", []).unwrap();
    let file = backups::create(dir, false, Some(Role::Admin), "").unwrap();
    let result = backups::verify(dir, &file, Role::Admin, "");
    let l = handoff_core::office::usage::collect(dir, 0).unwrap().lines["template"].clone();
    println!(
        "trial_ok={} runs={} published={}",
        result.is_ok(),
        l.runs,
        l.published
    );
    assert!(result.is_err());
}
#[test]
fn stale_settings_should_not_reopen_front() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let (a, b) = (login(&e, Role::Admin), login(&e, Role::Admin));
    // 兩個人同時打開，各自拿到當時的值。
    let shown = hidden(&get(&e, &b, "/admin/settings"), "was.");
    assert_eq!(shown.len(), handoff_core::office::config::SPECS.len());
    let page = |idle: u32, front: &str| {
        let mut body = format!("idle={idle}&lock-fails=5&lock-minutes=15&show-demo=on&model-scope=all&accept-minutes=30&backup-daily=on&backup-keep=14&front-open={front}");
        for (k, v) in &shown {
            body.push_str(&format!("&{k}={v}"));
        }
        body
    };
    let db = database::open(dir).unwrap();
    assert!(success(&post(&e, &a, "/admin/settings", &page(60, "off"))));
    // 乙只改閒置時間。甲剛暫停的前台不能因此重新打開。
    assert!(success(&post(&e, &b, "/admin/settings", &page(15, "on"))));
    let now = Config::load(&db).unwrap();
    assert!(!now.on("front-open") && now.get("idle") == "15");
    assert_eq!(count(&db, "變更設定"), 2);
    // 兩個人改同一項時，後送的要先看過別人改成什麼。
    let clash = post(&e, &b, "/admin/settings", &page(30, "on"));
    assert_eq!(clash.status(), 422);
    assert!(String::from_utf8_lossy(clash.body()).contains("剛剛有人改成"));
    assert_eq!(Config::load(&db).unwrap().get("idle"), "15");
}
#[test]
fn zero_total_saving_does_not_pass() {
    let pairs = (0..10).map(|i| (12.0, if i < 9 { 11.95 } else { 12.45 }));
    let f = handoff_core::reports::Faster::of(pairs);
    assert!(!f.holds(), "{f:?}");
}
// END STORAGE

#[test]
fn old_review_must_not_cover_second_incident() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let db = database::open(tmp.path()).unwrap();
    let a = login(&e, Role::Admin);
    let b = login(&e, Role::Admin);
    approved(&e, &login(&e, Role::Outgoing));
    pause(&e, &a);
    let old = get(&e, &b, "/admin/governance");
    let id = case_snapshot(&e, BED).details.round.id;
    assert!(old.contains(&format!("name=\"run\" value=\"{id}\"")));
    let hold = hidden(&old, "hold").remove(0).1;
    let form = format!("engine=template&hold={hold}&run={id}&edition=1&result=clear&note=第一次停用已核對");
    assert!(success(&post(&e, &a, "/admin/reviews", &form)));
    for spec in [
        "seq=1&action=retest&case=EVAL-01&tester=QA-1&reason=核對目前版本並測試",
        "seq=2&action=resume&signed=yes&accepted=yes&confirm=ward.admin&reviewer=QA-2&reason=完成版本查核&fixedEvidence=固定題核對完成&freshEvidence=新題核對完成&residualRisk=合成測試仍需覆核紀錄",
        "seq=3&action=pause&case=EVAL-01&reason=第二次不同事件"]{
        let r=post(&e,&a,"/admin/governance",&format!("engine=template&{spec}"));
        assert!(success(&r),"{:?}",r.header("Location"));
    }
    let pubs = database::publications(tmp.path(), None).unwrap();
    let left = || handoff_core::office::reviews::waiting(&db, &pubs, "template").unwrap();
    assert_eq!(left(), 1);
    let r = post(&e, &b, "/admin/reviews", &form);
    assert_eq!((success(&r), left()), (false, 1));
}
#[test]
fn disabled_login_status_and_open_status_agree() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    assert!(success(&post(
        &e,
        &a,
        "/admin/accounts",
        "op=disable&role=executor&why=暫停此帳號"
    )));
    let system = get(&e, &a, "/admin/system");
    let role = Role::Executor;
    let body = json!({"role":role.as_str(),"username":role.username(),"password":Portal::Front.password()});
    assert_eq!(
        e.handle(&mk_post("/api/login", "", body.to_string().as_bytes()))
            .status(),
        403
    );
    assert!(!system.contains("三個前台角色可以登入"));
}
#[test]
fn maintenance_must_be_visible_before_attempting_login() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    assert!(success(&post(&e, &a, "/admin/settings", "front-open=off")));
    let html = get(&e, "", "/login");
    let accounts = get(&e, &a, "/admin/accounts");
    let states = accounts.matches(">可以登入</span>").count();
    println!(
        "login banner={} accounts_can_login={states}",
        html.contains("前台目前暫停使用")
    );
    assert!(html.contains("前台目前暫停使用") && states <= 2);
}
#[test]
fn monitor_does_not_receive_handoff_in_audit() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    let s = login(&e, Role::System);
    let marker = "合成個案血鉀已回報請續追";
    let body = format!("job=drill&note={}", url_encode(marker));
    assert!(success(&post(&e, &a, "/admin/routine", &body)));
    let filter = url_encode("血鉀");
    let hits = [
        "/admin/audit".to_owned(),
        "/admin/audit.csv".to_owned(),
        format!("/admin/audit?q={filter}"),
    ]
    .map(|url| get(&e, &s, &url).contains(marker));
    assert_eq!(hits, [false; 3], "監看員可讀取檢查結果內的自由文字");
}
#[test]
fn monitor_must_not_get_link_to_denied_page() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let s = login(&e, Role::System);
    let db = database::open(tmp.path()).unwrap();
    for _ in 0..9 {
        tickets::create(
            &db,
            &tickets::Report {
                kind: "screen",
                bed: None,
                edition: String::new(),
                engine: "",
                body: "畫面一時無法顯示",
            },
            Role::Incoming,
            "",
        )
        .unwrap();
    }
    let page = get(&e, &s, "/admin/dashboard");
    assert_eq!(e.handle(&mk_get("/admin/triage", &s, "")).status(), 403);
    assert!(!page.contains("href=\"/admin/triage\""));
}
#[test]
fn check_valid_roles_and_boundaries() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let users = Role::ALL.map(|r| login(&e, r));
    let [out, inc, _, a, s] = &users;
    approved(&e, out);
    let secret = "合成紀錄待核對回答";
    let q = json!({"text":secret}).to_string();
    assert_eq!(post_action(&e, inc, BED, "ask", &q).status(), 200);
    assert_eq!(
        post_action(&e, out, BED, "recall", r#"{"text":"合成撤回特殊說明"}"#).status(),
        200
    );
    assert_eq!(
        post_action(&e, out, BED, "edit", r#"{"text":"合成尚未公開的內容"}"#).status(),
        200
    );
    let mut checked = 0;
    let mut leaks = Vec::new();
    for path in paths() {
        for (i, ck) in users.iter().map(String::as_str).chain([""]).enumerate() {
            let r = e.handle(&mk_get(&path, ck, ""));
            checked += 1;
            if i == 3 {
                continue;
            }
            let text = String::from_utf8_lossy(r.body());
            if [secret, "合成撤回特殊說明", "合成尚未公開的內容"]
                .iter()
                .any(|mark| text.contains(mark))
            {
                leaks.push((i, path.clone()));
            }
            if r.status() == 200 && !matches!(path.as_str(), "/admin/login" | "/admin/api/session")
            {
                assert!(
                    i == 4
                        && matches!(
                            path.as_str(),
                            "/admin/dashboard"
                                | "/admin/system"
                                | "/admin/history"
                                | "/admin/flow"
                                | "/admin/audit.csv"
                                | "/admin/api/events"
                                | "/admin/api/engines"
                                | "/admin/api/state"
                        )
                        || i == 4 && path.starts_with("/admin/audit"),
                    "unexpected {i} {path}"
                );
            }
        }
    }
    println!("role_checks={checked} leaks={leaks:?}");
    assert!(leaks.is_empty());
    assert!(success(&post(
        &e,
        a,
        "/admin/accounts",
        "op=disable&role=system&why=暫時停止監看"
    )));
    assert_eq!(e.handle(&mk_get("/admin/audit", s, "")).status(), 303);
    assert!(success(&post(
        &e,
        a,
        "/admin/accounts",
        "op=enable&role=system&why=恢復帳號使用"
    )));
    let _ = login(&e, Role::System);
    assert!(success(&post(
        &e,
        a,
        "/admin/settings",
        "front-open=off&idle=0"
    )));
    for ck in &users[..3] {
        assert_eq!(e.handle(&mk_get("/api/state", ck, "")).status(), 401);
    }
    assert!(success(&post(&e, a, "/admin/settings", "front-open=on")));
    let now = ISO8601::now_ms();
    let nurse = login(&e, Role::Incoming);
    assert!(e
        .cleanup_expired_sessions(now + 8 * 3_600_000 - 60_000)
        .is_empty());
    assert_eq!(e.handle(&mk_get("/overview", &nurse, "")).status(), 200);
    e.cleanup_expired_sessions(ISO8601::now_ms() + 8 * 3_600_000);
    assert_eq!(e.handle(&mk_get("/overview", &nurse, "")).status(), 303);
}
#[test]
fn stale_ticket_input_survives_conflict() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    let b = login(&e, Role::Admin);
    let n = login(&e, Role::Outgoing);
    assert!(success(&post(
        &e,
        &n,
        "/report",
        "kind=screen&body=按鈕無法正常使用"
    )));
    let _ = get(&e, &b, "/admin/tickets");
    assert!(success(&post(
        &e,
        &a,
        "/admin/tickets",
        "no=1&steps=0&state=working&note=已開始核對按鈕"
    )));
    let r = post(
        &e,
        &b,
        "/admin/tickets",
        "no=1&steps=0&state=working&note=第二視窗尚未寫入的說明",
    );
    let returned = if let Some(loc) = r.header("Location") {
        get(&e, &b, loc.split('#').next().unwrap())
    } else {
        String::from_utf8_lossy(r.body()).into_owned()
    };
    assert!(returned.contains("剛剛有人更新過"));
    assert!(
        returned.contains("第二視窗尚未寫入的說明"),
        "status={} 舊頁提示有出現，原輸入沒有保留",
        r.status()
    );
}
#[test]
fn audit_changes_includes_settings() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    assert!(success(&post(&e, &a, "/admin/settings", "idle=15")));
    let changes = get(&e, &a, "/admin/audit?view=changes");
    assert!(get(&e, &a, "/admin/audit?kind=config").contains("變更設定"));
    assert!(changes.contains("變更設定"), "「帳號與設定」漏掉設定");
}
#[test]
fn all_dates_export_does_not_reset_to_seven_days() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    let db = database::open(tmp.path()).unwrap();
    audit::append_at(
        &db,
        &audit::Event {
            kind: "system",
            action: "兩週前的測試",
            ..Default::default()
        },
        &ISO8601::format_ms(ISO8601::now_ms() - 14 * 86_400_000),
    )
    .unwrap();
    let page = get(&e, &a, "/admin/audit?from=");
    assert!(page.contains("兩週前的測試"));
    let link = page
        .split_once("href=\"/admin/audit.csv")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let csv = get(&e, &a, &format!("/admin/audit.csv{link}"));
    assert!(
        csv.contains("兩週前的測試"),
        "匯出連結 /admin/audit.csv{link} 遺漏舊資料"
    );
}
#[test]
fn download_audit_only_records_success_for_files() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    let db = database::open(tmp.path()).unwrap();
    let before = count(&db, "下載檔案");
    let r = e.handle(&mk_get("/admin/audit.csv", "", ""));
    assert_eq!(r.status(), 303);
    let (_, items) = audit::search(
        &db,
        &audit::Filter {
            kind: "data".into(),
            ..Default::default()
        },
        1,
        0,
    )
    .unwrap();
    let after = count(&db, "下載檔案");
    let archive = e.handle(&mk_get("/admin/golden/quote.json", &a, ""));
    assert_eq!(archive.status(), 200);
    let final_n = count(&db, "下載檔案");
    assert_eq!(
        (before, items[0].outcome.as_str(), final_n - after),
        (0, "denied", 1)
    );
}
// END ROLES

fn seed_kpi(db: &rusqlite::Connection, mode: &str, id: CaseId, minutes: f64) {
    use handoff_core::{
        assessment::{save_rating, Batch},
        eval::{EvalEntry, EvalRecord, EvalRun},
    };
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
        started_at: "2026-12-01T15:00".into(),
        ended_at: "2026-12-01T15:12".into(),
        text: Some("合成基準".into()),
        ..Default::default()
    };
    r.b = EvalRun {
        status: "complete".into(),
        human_minutes: Some(minutes),
        started_at: "2026-12-01T15:13".into(),
        ended_at: "2026-12-01T15:30".into(),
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
        db,
        &Batch::new("", mode, "1").unwrap(),
        id.as_str(),
        &EvalEntry::new(1, r),
    )
    .unwrap();
}
fn value_form(html: &str, op: &str, rev: usize) -> String {
    let hidden = |k: &str| {
        html.split_once(&format!("name=\"{k}\" value=\""))
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap()
    };
    format!(
        "revision={rev}&op={op}&series={}&snapshot={}",
        hidden("series"),
        hidden("snapshot")
    )
}
#[test]
fn day30_rejects_equal_means() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    let db = database::open(tmp.path()).unwrap();
    for (index, id) in CaseId::EVAL.into_iter().enumerate() {
        seed_kpi(&db, "template", id, if index == 9 { 12.45 } else { 11.95 });
    }
    let html = get(&e, &a, "/admin/safety/value");
    let here = html
        .split_once("data-now=\"yes\"")
        .unwrap()
        .1
        .split("</tr>")
        .next()
        .unwrap();
    let form=format!("{}&stage=0&decision=next&scope=template&sample=10&checked=yes&clean=yes&owner=QA&report=REF",value_form(&html,"review",0));
    let r = post(&e, &a, "/admin/safety/value", &form);
    println!("day30 {here} HTTP={}", r.status());
    assert!(!success(&r) && here.contains("沒有比人工省時"));
}
#[test]
fn day60_minimum_is_ten_new_cases() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    let db = database::open(tmp.path()).unwrap();
    for id in CaseId::EVAL {
        seed_kpi(&db, "template", id, 8.);
    }
    let url = "/admin/safety/value";
    let page = get(&e, &a, url);
    let form = |stage: usize, rev: usize, n: usize| {
        format!("{}&stage={stage}&decision=next&scope=template&sample={n}&checked=yes&clean=yes&owner=QA&report=REF",value_form(&page,"review",rev))
    };
    assert!(success(&post(&e, &a, url, &form(0, 0, 10))));
    for (i, id) in CaseId::EVAL.into_iter().enumerate() {
        let reading = format!(
            "{}&case={}&order=AC&edits0=1&edits2=1&understood0=yes&understood2=yes&evidence=DOC",
            value_form(&page, "reading", i + 1),
            id.as_str()
        );
        assert!(success(&post(&e, &a, url, &reading)));
    }
    let reply = post(&e, &a, url, &form(1, 11, 1));
    let updated = get(&e, &a, url);
    println!(
        "day60 sample=1 HTTP={} saved={}",
        reply.status(),
        updated.contains(">1 件</td>")
    );
    assert!(!success(&reply));
}
#[test]
fn time_window_excludes_future_publication() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let db = database::open(tmp.path()).unwrap();
    let a = login(&e, Role::Admin);
    let tomorrow = ISO8601::format_ms(ISO8601::now_ms() + 86_400_000);
    audit::append_at(
        &db,
        &audit::Event {
            action: "H2 覆核並發布 v1",
            kind: "handoff",
            target: "EVAL-01",
            ..Default::default()
        },
        &tomorrow,
    )
    .unwrap();
    let dashboard = get(&e, &a, "/admin/dashboard");
    assert!(dashboard.contains("比最近一筆紀錄還早"));
    assert!(dashboard.contains("今天發布 0 版"), "明天的發布也算成今天");
}
#[test]
fn unstarted_comparison_is_still_missing_ten() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    let html = get(&e, &a, "/admin/evidence");
    let text = html
        .split_once("可比較 ")
        .unwrap()
        .1
        .split("</p>")
        .next()
        .unwrap();
    assert!(text.contains("另有 10 床"), "{text}");
}
#[test]
fn count_new_line_separately_from_removed_source() {
    use handoff_core::{isbar, render::office::drafts::compare};
    let a = isbar::serialize(&["A", "血氧已測量［EVAL-01-P2・v1］", "B", "C", "D"]);
    let b = isbar::serialize(&["A", "另有現場觀察［EVAL-01-P3・v1］", "B", "C", "D"]);
    let c = compare(&a, &b);
    assert_eq!(
        (c.drafted, c.touched, c.added),
        (5, 1, 1),
        "{:?}",
        c.rows[1]
    );
}
#[test]
fn failed_generation_never_created_a_draft_to_abandon() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let out = login(&e, Role::Outgoing);
    let id = CaseId::Demo03;
    assert_eq!(
        post_action(&e, &out, id, "generate", r#"{"confirmed":true}"#).status(),
        200
    );
    let cs = case_snapshot(&e, id);
    assert!(cs.draft.is_empty() && cs.details.round.status == "timeout");
    let draft = Workflow::compile_draft(Workflow::fixtures().fixture(id), &cs.sources).unwrap();
    assert_eq!(
        post_action(&e, &out, id, "edit", &json!({"text":draft}).to_string()).status(),
        200
    );
    drive_to_phase(&e, id, Phase::Receive, &out, "", "");
    let l = handoff_core::office::usage::collect(dir, 0).unwrap().lines["template"].clone();
    assert_eq!((l.runs, l.failed, l.published, l.abandoned), (1, 1, 1, 0));
}
#[test]
fn blocked_reason_excludes_unrelated_manual_text() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let out = login(&e, Role::Outgoing);
    drive_to_phase(&e, BED, Phase::Review, &out, "", "");
    let cs = case_snapshot(&e, BED);
    let result = post_action(&e, &out, BED, "approve", r#"{"staffId":"RN-D01"}"#);
    assert_eq!(result.status(), 422);
    assert!(cs.manual);
    let log = case_snapshot(&e, BED)
        .events
        .last()
        .unwrap()
        .detail
        .to_string();
    let actual = handoff_core::office::usage::collect(dir, 0).unwrap().causes;
    println!("refusal={:?}, causes={actual:?}", log.lines().next());
    assert_eq!(actual, vec![("未完成核對".to_owned(), 1)]);
}
// END NUMBERS

#[test]
fn simultaneous_manual_backups_do_not_share_one_file() {
    use std::sync::Barrier;
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    let b = login(&e, Role::Admin);
    let db = database::open(tmp.path()).unwrap();
    for _ in 0..12 {
        let gate = Barrier::new(2);
        let run = |ck: &str| {
            gate.wait();
            success(&post(&e, ck, "/admin/data", "op=backup"))
        };
        std::thread::scope(|s| {
            let other = s.spawn(|| run(&a));
            let one = run(&b);
            let two = other.join().unwrap();
            if one && two {
                println!("both responses said success");
            }
        });
        let files = backups::list(tmp.path())
            .unwrap()
            .into_iter()
            .filter(|i| !i.auto)
            .count() as i64;
        let logged = count(&db, "建立備份");
        assert_eq!(logged, files, "兩個視窗同時按立即備份");
        if files > 0 {
            std::thread::sleep(std::time::Duration::from_millis(1020));
        }
    }
}
#[test]
fn failed_retention_does_not_leave_lost_file() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let db = database::open(dir).unwrap();
    let f = backups::folder(dir);
    let original = &backups::list(dir).unwrap()[0];
    let bytes = fs::read(f.join(&original.name)).unwrap();
    fs::remove_file(f.join(&original.name)).unwrap();
    for i in 1..=14 {
        let name = format!("交班備份_202601{i:02}_080000_自動.json");
        let mut note = original.note.clone();
        note.at = format!("2026-01-{i:02}T00:00:00.000Z");
        fs::write(f.join(&name), &bytes).unwrap();
        database::save_setting(
            &db,
            &format!("office/backup/{name}"),
            &serde_json::to_string(&note).unwrap(),
        )
        .unwrap();
    }
    block_audit(&db, "刪除過期備份");
    assert!(backups::daily(dir, &Config::default()).is_err());
    db.execute_batch("DROP TRIGGER fail_log").unwrap();
    e.daily_backup();
    let old = "交班備份_20260101_080000_自動.json";
    let exists = f.join(old).exists();
    let tracked = database::setting(&db, &format!("office/backup/{old}"))
        .unwrap()
        .is_some();
    let logged = count(&db, "刪除過期備份");
    println!("retention file={exists} note={tracked} deleted_log={logged}");
    assert!(exists || (!tracked && logged == 1));
}
#[test]
fn session_close_does_not_leave_timer_running_on_failed_write() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let db = database::open(dir).unwrap();
    let out = login(&e, Role::Outgoing);
    let a = login(&e, Role::Admin);
    assert_eq!(
        post_action(&e, &out, BED, "timer:start", "{}").status(),
        200
    );
    db.execute_batch("CREATE TRIGGER fail_pause BEFORE UPDATE ON state WHEN NEW.name='station' BEGIN SELECT RAISE(ABORT,'test: failure to persist timer'); END;").unwrap();
    let r = post(&e, &a, "/admin/accounts", "op=sign-out&role=outgoing");
    db.execute_batch("DROP TRIGGER fail_pause").unwrap();
    let status = e.handle(&mk_get("/api/state", &out, "")).status();
    let running = handoff_core::TimerLogic::running(&case_snapshot(&e, BED));
    println!(
        "signout HTTP={} success={} old_session={} timer_running={running}",
        r.status(),
        success(&r),
        status
    );
    assert!(!success(&r) || !running);
}
#[test]
fn truncated_tail_is_still_flagged_on_restart() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let db = database::open(dir).unwrap();
    approved(&e, &login(&e, Role::Outgoing));
    drop(e);
    db.execute(
        "DELETE FROM audit WHERE seq=(SELECT max(seq) FROM audit)",
        [],
    )
    .unwrap();
    let before = audit::verify(&db).unwrap();
    assert!(before.broken.is_some());
    let _e = station(dir);
    let after = audit::verify(&db).unwrap();
    assert!(
        after.broken.is_some(),
        "啟動前 {before:?}，啟動後 {after:?}，發布數 {:?}",
        audit::counts(&db, "").unwrap()
    );
}
#[test]
fn failed_verify_must_not_remain_healthy() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let admin = login(&e, Role::Admin);
    let item = &backups::list(dir).unwrap()[0];
    fs::write(backups::folder(dir).join(&item.name), []).unwrap();
    assert!(backups::verify(dir, &item.name, Role::Admin, "").is_err());
    assert!(get(&e, &admin, "/admin/data").contains("不能還原"));
    let checks = handoff_core::office::health::checks(
        &workspace_dir(),
        dir,
        &Config::default(),
        ISO8601::now_ms(),
    )
    .unwrap();
    let c = checks.iter().find(|c| c.key == "backup").unwrap();
    assert_ne!(c.state, handoff_core::office::health::State::Ok, "{c:?}");
}
#[test]
fn disabling_model_marks_the_actual_button() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    let out = login(&e, Role::Outgoing);
    assert!(success(&post(&e, &a, "/admin/settings", "model-scope=off")));
    let html = get(&e, &out, "/case/EVAL-01");
    let button = html
        .split_once("data-act=\"model\"")
        .unwrap()
        .1
        .split("</button>")
        .next()
        .unwrap();
    let r = post_action(&e, &out, BED, "model", r#"{"confirmed":true}"#);
    assert_eq!(r.status(), 409);
    assert!(
        button.contains("data-unavailable"),
        "{button} vs {}",
        String::from_utf8_lossy(r.body())
    );
}
#[test]
fn no_javascript_help_is_reachable() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    let html = get(&e, &a, "/admin/settings");
    assert!(html.contains("data-help") && html.contains("<dialog"));
    assert!(
        html.contains("commandfor=")
            || html.contains("popovertarget=")
            || html.contains("href=\"#guide")
            || html.contains("<noscript>"),
        "只有 type=button 的 data-help，無原生入口"
    );
}
#[test]
fn class_shortcut_resolves() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    let html = get(&e, &a, "/admin/class");
    assert!(!html.contains("href=\"#desk-tools\"") || html.contains("id=\"desk-tools\""));
}
#[test]
fn peer_activity_label_has_one_target() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    assert_eq!(
        get(&e, &a, "/admin/golden/peer")
            .matches("id=\"peer-activity\"")
            .count(),
        1
    );
}
#[test]
fn kpi_detail_has_title() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    let n = CaseId::EVAL
        .iter()
        .filter(|id| get(&e, &a, &format!("/admin/kpi/{}", id.as_str())).contains("<h1"))
        .count();
    assert_eq!(n, 10);
}
#[test]
fn custom_data_folder_is_used_for_restore_help() {
    let tmp = sandbox();
    let dir = tmp.path().join("獨立演練目錄");
    let e = station(&dir);
    let a = login(&e, Role::Admin);
    let html = get(&e, &a, "/admin/data");
    assert!(html.contains("獨立演練目錄"));
    assert!(
        !html.contains("--restore-json 本機資料/備份/檔名.json"),
        "說明仍以預設目錄還原"
    );
}
#[test]
fn the_data_page_describes_the_triage_export_as_it_is() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    // 匯出刻意不放床號。說明要照實寫，不能讓人以為有。
    let csv = get(&e, &a, "/admin/triage.csv?filter=all");
    assert!(!csv.lines().next().unwrap().contains("床號"));
    assert!(get(&e, &a, "/admin/data").contains("不含床號和病況"));
}
#[test]
fn old_roles_have_consistent_titles() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let s = login(&e, Role::System);
    let html = get(&e, &s, "/admin/dashboard");
    assert!(!(html.contains("系統分析員") && html.contains("系統監看員")));
}
#[test]
fn no_false_bed_view_when_forbidden() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let s = login(&e, Role::System);
    let db = database::open(dir).unwrap();
    assert_eq!(
        e.handle(&mk_get("/admin/case/EVAL-01", &s, "")).status(),
        403
    );
    let item = audit::search(
        &db,
        &audit::Filter {
            kind: "view".into(),
            outcome: "ok".into(),
            ..Default::default()
        },
        10,
        0,
    )
    .unwrap();
    assert_eq!(item.0, 0, "回應 403，卻記為查閱成功");
}
// END MORE

#[test]
fn positive_paths_for_import_question_and_drill() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let db = database::open(dir).unwrap();
    let a = login(&e, Role::Admin);
    let inc = login(&e, Role::Incoming);
    let out = login(&e, Role::Outgoing);
    let mut doc: Value = serde_json::from_slice(&snapshot(dir)).unwrap();
    let demo = &mut doc["cases"]["DEMO-01"];
    demo.as_object_mut().unwrap().retain(|k, _| {
        matches!(
            k.as_str(),
            "phase"
                | "resolved"
                | "updated"
                | "manual"
                | "read"
                | "sources"
                | "cutoff"
                | "draft"
                | "checks"
                | "versions"
                | "questions"
                | "events"
                | "tasks"
                | "profileSupplement"
                | "handoffTimer"
        )
    });
    let legacy = json!({"cases":{"DEMO-01":demo}});
    let r = post(
        &e,
        &a,
        "/admin/import",
        &format!("legacyJson={}", url_encode(&legacy.to_string())),
    );
    assert!(success(&r), "{:?}", r.header("Location"));
    drive_to_phase(&e, BED, Phase::Receive, &out, &inc, "");
    for (ck, action, data) in [
        (&inc, "read", json!({})),
        (
            &inc,
            "ask",
            json!({"key":"R","text":"報告是否已回傳，由誰追蹤？"}),
        ),
        (
            &out,
            "answer",
            json!({"id":"EVAL-01-Q1","text":"已查閱待回報清單，仍需核對原始版本。"}),
        ),
        (&inc, "read", json!({})),
        (
            &inc,
            "questionDecision",
            json!({"key":"escalate","text":"核對交班稿與當版檢查來源","id":"EVAL-01-Q1"}),
        ),
    ] {
        assert_eq!(
            post_action(&e, ck, BED, action, &data.to_string()).status(),
            200,
            "{action}"
        );
    }
    let form = format!(
        "revision={}&action=questionRelease&qid=EVAL-01-Q1&text=已核對該床來源，確認追蹤責任",
        e.get_cases_snapshot().2[BED.idx()]
    );
    assert!(success(&post(&e, &a, "/admin/case/EVAL-01/action", &form)));
    let path = "/admin/safety/drill";
    for (i,f) in [
        "op=start&risk=A01&mode=offline&sla=15&stage_DEMO-01=accepted",
        "op=pause&suspended=yes&pause_ref=P1",
        "op=take&backup=RN02&paper=yes",
        "op=notify&bed=DEMO-01&sent=3&recipient=RN02&manager=S01&corrected=yes",
        "op=save&preserved=yes&original=LOG01&source=V421",
        "op=balance&copies_DEMO-01=1&open_DEMO-01=2&owner_DEMO-01=RN03",
        "op=cause&cause=outage&fix=restore&repair=FIX01&owner=IT01",
        "op=test&build=V430&failed=A01&fixed=G04&fresh=T01&result=pass",
        "op=approve&decision_kind=allow&decision=D1&remains=attention&limit=limited&accept=yes&days=10"
    ].iter().enumerate(){
        let actor=if i==8{"S01"}else{"RN01"};
        let extra=if i==0{""}else{"&incident=DR-0001"};
        let answer=post(&e,&a,path,&format!("revision={i}&actor={actor}&minute={i}{extra}&{f}"));
        let text=String::from_utf8_lossy(answer.body());
        assert!(success(&answer),"drill step {i}: {}",text.split("role=\"alert\">").last().unwrap().chars().take(140).collect::<String>());
    }
    assert_eq!(setting_revision(&db, "/safety/drill"), 9);
    assert_eq!(audit::verify(&db).unwrap().broken, None);
    let name = backups::create(dir, false, Some(Role::Admin), "").unwrap();
    backups::verify(dir, &name, Role::Admin, "").unwrap();
}
#[test]
fn taipei_boundary_percentages_and_waiting() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let db = database::open(dir).unwrap();
    let a = login(&e, Role::Admin);
    let cutoff = ISO8601::parse_any_ms("2026-12-31T16:00:00Z").unwrap();
    for at in [
        cutoff - 1,
        cutoff,
        cutoff + 86_400_000 - 1,
        cutoff + 86_400_000,
    ] {
        audit::append_at(
            &db,
            &audit::Event {
                kind: "config",
                action: "跨年測試",
                ..Default::default()
            },
            &ISO8601::format_ms(at),
        )
        .unwrap();
    }
    let csv = get(
        &e,
        &a,
        "/admin/audit.csv?q=跨年測試&from=2027-01-01&to=2027-01-01",
    );
    assert_eq!(csv.matches("跨年測試").count(), 2);
    assert!(csv.contains("2027-01-01 00:00:00") && csv.contains("2027-01-01 23:59:59"));
    let mut count = 0;
    for id in CaseId::EVAL {
        let mut run = handoff_core::generation::round("template");
        count += 1;
        run.status = if count <= 2 { "timeout" } else { "generated" }.into();
        run.generation_ms = 4000;
        db.execute(
            "INSERT INTO rounds VALUES(?1,?2,?3,?4)",
            rusqlite::params![
                run.id,
                id.as_str(),
                run.started,
                serde_json::to_string(&run).unwrap()
            ],
        )
        .unwrap();
        if count >= 9 {
            let h = get(&e, &a, "/admin/usage?days=0");
            let table = h
                .split_once("<caption class=\"sr-only\">三種起草方式")
                .unwrap()
                .1
                .split("</table>")
                .next()
                .unwrap();
            if count == 9 {
                assert!(table.contains("2／9") && !table.contains(" %"));
            } else {
                assert!(table.contains("2／10<small>20 %") && table.contains("4.0 秒"));
            }
        }
    }
    assert_eq!(handoff_core::office::health::span(3_659_999), "1 小時 0 分");
    let out = login(&e, Role::Outgoing);
    approved(&e, &out);
    let before = get(&e, &a, "/admin/dashboard");
    assert!(
        before.contains("等最久的一床等了不到 1 分鐘")
            && !before.contains("發布 31 分鐘還沒有人承接")
    );
    drop(e);
    let mut doc: Value = serde_json::from_slice(&snapshot(dir)).unwrap();
    doc["cases"][BED.as_str()]["versions"][0]["at"] =
        json!(ISO8601::format_ms(ISO8601::now_ms() - 31 * 60_000));
    db.execute(
        "UPDATE state SET payload=?1 WHERE name='station'",
        [serde_json::to_vec(&doc).unwrap()],
    )
    .unwrap();
    let e = station(dir);
    let a = login(&e, Role::Admin);
    let after = get(&e, &a, "/admin/dashboard");
    assert!(
        after.contains("等最久的一床等了 31 分鐘") && after.contains("發布 31 分鐘還沒有人承接")
    );
    assert!(success(&post(
        &e,
        &a,
        "/admin/settings",
        "accept-minutes=0"
    )));
    let updated = get(&e, &a, "/admin/dashboard");
    assert!(
        updated.contains("等最久的一床等了 31 分鐘")
            && !updated.contains("發布 31 分鐘還沒有人承接")
    );
}
#[test]
fn result_of_hidden_demo_and_role_change_is_checked_on_both_portals() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    let old = login(&e, Role::Outgoing);
    assert!(success(&post(
        &e,
        &a,
        "/admin/settings",
        "front-open=off&show-demo=off"
    )));
    let mut results = Vec::new();
    for (p, r) in [(Portal::Front, Role::Outgoing), (Portal::Back, Role::Admin)] {
        let login = get(&e, "", &format!("{}login", p.path()));
        let session = get(&e, "", &format!("{}api/session", p.path()));
        results.push((
            login.contains("data-fill-demo"),
            login.contains(r.username()),
            session.contains("demoPassword"),
        ));
    }
    assert_eq!(e.handle(&mk_get("/api/state", &old, "")).status(), 401);
    let role = Role::Outgoing;
    let data = json!({"role":role.as_str(),"username":role.username(),"password":Portal::Front.password()});
    assert_eq!(
        e.handle(&mk_post("/api/login", "", data.to_string().as_bytes()))
            .status(),
        503
    );
    assert_eq!(results, [(false, false, false); 2]);
}
#[test]
fn storage_trigger_rolls_back_config_and_announcement() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    let db = database::open(tmp.path()).unwrap();
    for (action, url, body) in [
        ("變更設定", "/admin/settings", "front-open=off&idle=15"),
        (
            "發布公告",
            "/admin/notices",
            "op=publish&level=info&title=合成測試&body=準備測試教學系統",
        ),
        (
            "停用帳號",
            "/admin/accounts",
            "op=disable&role=executor&why=驗收測試用",
        ),
    ] {
        let done = || -> i64 { db.query_row("SELECT count(*) FROM audit WHERE outcome='ok'", [], |r| r.get(0)).unwrap() };
        let before = done();
        block_audit(&db, action);
        let r = post(&e, &a, url, body);
        assert_eq!(r.status(), 500);
        db.execute_batch("DROP TRIGGER fail_log").unwrap();
        // 沒做成的可以留一筆失敗，但不能多出成功的紀錄。
        assert_eq!(done(), before);
        assert_eq!(audit::verify(&db).unwrap().broken, None);
        assert_eq!(Config::load(&db).unwrap(), Config::default());
        assert!(handoff_core::office::notices::list(&db).unwrap().is_empty());
        assert!(
            !handoff_core::office::accounts::find(&db, Role::Executor)
                .unwrap()
                .disabled
        );
    }
}
#[test]
fn guide_uses_menu_names() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let a = login(&e, Role::Admin);
    let page = get(&e, &a, "/admin/dashboard");
    let nav = page
        .split_once("<nav class=\"o-nav\"")
        .unwrap()
        .1
        .split("</nav>")
        .next()
        .unwrap();
    assert!(nav.contains("版本治理") && nav.contains("驗收結果"));
    assert!(!page.contains("到「起草版本」停用") && !page.contains("都在「課堂驗收」"));
}
// END ASSURANCE

#[test]
fn rights_should_not_grant_sources_to_executor() {
    let tmp = sandbox();
    let e = station(tmp.path());
    let admin = login(&e, Role::Admin);
    let ex = login(&e, Role::Executor);
    drive_to_phase(
        &e,
        BED,
        Phase::Tasks,
        &login(&e, Role::Outgoing),
        &login(&e, Role::Incoming),
        &ex,
    );
    let case = get(&e, &ex, "/case/EVAL-01");
    let state: Value = serde_json::from_str(&get(&e, &ex, "/api/state")).unwrap();
    let current = &state["cases"]["EVAL-01"];
    assert_eq!(current["sources"], json!([]));
    assert_eq!(current["versions"], json!([]));
    assert!(!case.contains("id=\"handoff-sources\"") && !case.contains("data-published-sources="));
    let html = get(&e, &admin, "/admin/accounts?tab=roles");
    let row = html
        .split_once("查看交班稿與來源")
        .unwrap()
        .1
        .split("</tr>")
        .next()
        .unwrap();
    let col = row
        .split_once("data-l=\"待辦執行者\"")
        .unwrap()
        .1
        .split("</td>")
        .next()
        .unwrap();
    assert!(!col.contains("可以"), "權限表的待辦執行者欄 {col}");
}
#[test]
fn overdue_color_has_non_color_equivalent_in_menu() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let admin = login(&e, Role::Admin);
    let out = login(&e, Role::Outgoing);
    let menu = |html: &str| {
        html.split_once("data-nav=\"triage\"")
            .unwrap()
            .1
            .split("</a>")
            .next()
            .unwrap()
            .to_owned()
    };
    let first = menu(&get(&e, &admin, "/admin/dashboard"));
    assert_eq!(
        post_action(&e, &out, CaseId::Demo02, "resolve", "{}").status(),
        200
    );
    approved(&e, &out);
    drop(e);
    let mut doc: Value = serde_json::from_slice(&snapshot(dir)).unwrap();
    doc["cases"][BED.as_str()]["versions"][0]["at"] =
        json!(ISO8601::format_ms(ISO8601::now_ms() - 31 * 60_000));
    database::open(dir)
        .unwrap()
        .execute(
            "UPDATE state SET payload=?1 WHERE name='station'",
            [serde_json::to_vec(&doc).unwrap()],
        )
        .unwrap();
    let e = station(dir);
    let a = login(&e, Role::Admin);
    let later = menu(&get(&e, &a, "/admin/dashboard"));
    assert!(first.contains("data-level=\"warn\"") && later.contains("data-level=\"down\""));
    assert_ne!(
        first.replace("data-level=\"warn\"", "data-level=\"down\""),
        later,
        "件數相同時，警示級別只靠顏色分辨"
    );
}
#[test]
fn marking_a_severe_rating_logs_the_automatic_hold() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let a = login(&e, Role::Admin);
    let db = database::open(dir).unwrap();
    let form = "revision=0&scope=template&engine=template&stopFlags=cross-patient&evaluator=QA";
    let r = post(&e, &a, "/admin/kpi/EVAL-01", form);
    assert!(success(&r), "{:?}", r.header("Location"));
    let (model, prompt) = handoff_core::governance::version("template").unwrap();
    assert_eq!(
        database::status(&db, "template", model, prompt).unwrap().1,
        "paused"
    );
    let (_, rows) = audit::search(
        &db,
        &audit::Filter {
            kind: "ai".into(),
            ..Default::default()
        },
        20,
        0,
    )
    .unwrap();
    assert!(
        !rows.is_empty(),
        "版本已停用，稽核的起草與版本類別卻沒有停用紀錄，評分筆數={}",
        count(&db, "儲存評分")
    );
}
#[test]
fn all_13_and_timer_restore_use_current_data_page() {
    let tmp = sandbox();
    let dir = tmp.path();
    let e = station(dir);
    let a = login(&e, Role::Admin);
    let out = login(&e, Role::Outgoing);
    approved(&e, &out);
    let revisions = e.get_cases_snapshot().2;
    let mut f = format!(
        "scope=all&boot={}&mode=handoff-and-timer&confirm={}",
        e.boot_id,
        url_encode("清除全部13床")
    );
    for id in CaseId::ALL {
        f.push_str(&format!("&rev.{}={}", id.as_str(), revisions[id.idx()]));
    }
    let reset = post(&e, &a, "/admin/reset", &f);
    assert!(success(&reset));
    assert!(reset
        .header("Location")
        .unwrap()
        .starts_with("/admin/data?"));
    assert_eq!(case_snapshot(&e, BED).phase, Phase::Prepare);
    let restore = restore_form(&e, &a).unwrap();
    let r = post(&e, &a, "/admin/restore-reset", &restore);
    assert!(success(&r));
    assert_eq!(case_snapshot(&e, BED).phase, Phase::Receive);
    assert!(!success(&post(&e, &a, "/admin/restore-reset", &restore)));
    let db = database::open(dir).unwrap();
    let logs = audit::search(
        &db,
        &audit::Filter {
            kind: "data".into(),
            ..Default::default()
        },
        10,
        0,
    )
    .unwrap()
    .1;
    println!(
        "restore log={:?}",
        logs.iter()
            .map(|r| (&r.action, &r.outcome))
            .collect::<Vec<_>>()
    );
    assert_eq!(audit::verify(&db).unwrap().broken, None);
}
// END UI
