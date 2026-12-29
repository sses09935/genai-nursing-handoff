//! 第二輪獨立審查。直接走 ServerEngine::handle，不開網路服務。
//! 所有資料都在 Cargo 的測試暫存區，每例一個獨立資料庫。
mod common;

use common::{
    case_snapshot, drive_to_phase, login_cookie, mk_form, mk_get, mk_post, post_action, workspace_dir, TempDir,
};
use handoff_core::{
    backup, database,
    engine::{url_encode, HttpResponse, ServerEngine},
    office::{accounts, audit, backups, config::Config, reviews, routine, tickets},
    reports::Faster,
    CaseId, Phase, ReviewKey,
    Role::{self, *},
    TimerLogic, ISO8601,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{fs, path::Path};

const BED: CaseId = CaseId::Eval01;
const SETTINGS: &str = "/admin/settings";
const PAUSE: &str = "engine=template&case=EVAL-01&seq=0&action=pause&reason=合成停用查核";

struct Site {
    e: Box<ServerEngine>,
    db: Connection,
    admin: String,
    out: String,
    dir: TempDir,
}

fn open(dir: &Path) -> Box<ServerEngine> {
    let e = Box::new(ServerEngine::new(workspace_dir(), dir, 18764, None, None, None));
    e.init_store().unwrap();
    e
}

fn login(e: &ServerEngine, role: Role) -> String {
    login_cookie(e, role, role.portal())
}

fn form(e: &ServerEngine, ck: &str, path: &str, body: &str) -> HttpResponse {
    e.handle(&mk_form(path, ck, body.as_bytes()))
}

fn success(r: &HttpResponse) -> bool {
    (200..400).contains(&r.status()) && !r.header("Location").is_some_and(|s| s.contains("err="))
}

#[track_caller]
fn field<'a>(html: &'a str, prefix: &str) -> &'a str {
    html.split_once(prefix).unwrap_or_else(|| panic!("找不到 {prefix}")).1.split('"').next().unwrap()
}

impl Site {
    fn new() -> Self {
        let dir = TempDir::new(Path::new(env!("CARGO_TARGET_TMPDIR")).join("round2").to_str().unwrap());
        let e = open(dir.path());
        let db = database::open(dir.path()).unwrap();
        let admin = login(&e, Admin);
        let out = login(&e, Outgoing);
        Self { e, db, admin, out, dir }
    }
    fn path(&self) -> &Path {
        self.dir.path()
    }
    fn page(&self, path: &str) -> String {
        let r = self.e.handle(&mk_get(path, &self.admin, ""));
        assert_eq!(r.status(), 200, "{path}");
        String::from_utf8(r.body().to_vec()).unwrap()
    }
    #[track_caller]
    fn save(&self, path: &str, body: &str) {
        let r = form(&self.e, &self.admin, path, body);
        assert!(success(&r), "{path} {} {:?}", r.status(), r.header("Location"));
    }
    fn rev(&self) -> i64 {
        self.e.get_cases_snapshot().2[BED.idx()]
    }
    #[track_caller]
    fn act(&self, op: &str, payload: Value) {
        let r = post_action(&self.e, &self.out, BED, op, &payload.to_string());
        assert_eq!(r.status(), 200, "{op} {}", String::from_utf8_lossy(r.body()));
    }
    fn publish(&self) {
        self.act("generate", json!({"confirmed":true}));
        drive_to_phase(&self.e, BED, Phase::Receive, &self.out, "", "");
    }
    fn reissue(&self) -> String {
        self.publish();
        self.act("recall", json!({"text":"重新核對原件"}));
        for key in ReviewKey::ALL {
            self.act("check", json!({"key":key.as_str(),"checked":true}));
        }
        self.act("approve", json!({"staffId":"RN-D01","reviewNote":"保留 已重新查證正式報告進度"}));
        let c = case_snapshot(&self.e, BED);
        assert_eq!(c.versions.len(), 2);
        c.details.round.id
    }
    fn reset(&self, mode: &str) {
        self.save(
            "/admin/reset",
            &format!("boot={}&scope=EVAL-01&confirm=EVAL-01&mode={mode}&rev.EVAL-01={}", self.e.boot_id, self.rev()),
        );
    }
    fn undo(&self) {
        let list = self.page("/admin/data");
        let token = field(&list, "restorePreview=").split('#').next().unwrap();
        let html = self.page(&format!("/admin/data?restorePreview={token}"));
        let f = html.split_once("action=\"/admin/restore-reset\"").unwrap().1.split("</form>").next().unwrap();
        let mut pairs = vec![];
        for input in f.split("<input type=\"hidden\" name=\"").skip(1) {
            pairs.push(format!("{}={}", input.split('"').next().unwrap(), url_encode(field(input, "value=\""))));
        }
        pairs.push(format!("confirm={}", url_encode(field(f, "data-restore-expected=\""))));
        self.save("/admin/restore-reset", &pairs.join("&"));
    }
    fn events(&self, action: &str) -> Vec<audit::Entry> {
        audit::search(&self.db, &Default::default(), -1, 0)
            .unwrap()
            .1
            .into_iter()
            .filter(|a| a.action == action)
            .collect()
    }
    fn reject_pause(&self) {
        self.db
            .execute_batch(
                "CREATE TRIGGER pause_failure BEFORE UPDATE ON state WHEN NEW.name='station'
            BEGIN SELECT RAISE(ABORT, 'test pause failure'); END;",
            )
            .unwrap();
    }
    fn reject_audit(&self, action: &str) {
        assert!(action.chars().all(char::is_alphanumeric));
        self.db
            .execute_batch(&format!(
                "CREATE TRIGGER log_failure BEFORE INSERT ON audit
            WHEN NEW.action='{action}' BEGIN SELECT RAISE(ABORT, 'test audit failure'); END;"
            ))
            .unwrap();
    }
}

#[test]
fn undo_preserves_live_republication_and_wrong_finding() {
    let s = Site::new();
    let run = s.reissue();
    s.save("/admin/drafts", &format!("id={run}&v=2&result=wrong&note=合成複查發現錯誤"));
    let snapshot = || {
        let pubs = database::publications(s.path(), Some(BED.as_str())).unwrap();
        let findings = reviews::findings(&s.db).unwrap();
        let n = reviews::standing(&pubs, &findings, &s.e.get_cases_snapshot().1).len();
        let mut flags: Vec<_> = pubs.iter().map(|p| (p.version, p.recalled)).collect();
        flags.sort();
        (flags, n, s.page("/admin/dashboard").contains("複查發現發布的稿有錯"))
    };
    let before = snapshot();
    assert_eq!(before, (vec![(1, true), (2, false)], 1, true));
    s.reset("handoff-and-timer");
    assert_eq!(snapshot().1, 0);
    s.undo();
    assert_eq!(case_snapshot(&s.e, BED).phase, Phase::Receive);
    assert_eq!(snapshot(), before, "還原不能另行撤回使用中的第 2 版");
}

#[test]
fn one_restore_one_audit_entry() {
    let s = Site::new();
    s.act("timer:start", json!({}));
    for mode in ["timer-only", "handoff-and-timer"] {
        s.reset(mode);
        s.undo();
    }
    assert_eq!(s.events("清除床位進度").len(), 2);
    let events = s.events("還原清除前進度");
    assert_eq!(events.len(), 2, "{:?}", events.iter().map(|r| (&r.kind, &r.target, &r.session)).collect::<Vec<_>>());
}

#[test]
fn api_clear_identifies_bed_and_mode() {
    let s = Site::new();
    s.publish();
    let mut mismatches = vec![];
    for (mode, note) in [("timer-only", "只清計時"), ("handoff-and-timer", "交班紀錄與計時")] {
        let body =
            json!({"scope":"bed","id":"EVAL-01","mode":mode,"confirm":"EVAL-01","revisions":{"EVAL-01":s.rev()}});
        let r = s.e.handle(&mk_post("/admin/api/reset", &s.admin, body.to_string().as_bytes()));
        assert_eq!(r.status(), 200);
        let event = s.events("清除床位進度").remove(0);
        if event.target != BED.as_str() || event.detail != note {
            mismatches.push((mode, event.target, event.detail));
        }
    }
    assert!(mismatches.is_empty(), "清除模式、實際目標與說明 {mismatches:?}");
}

#[test]
fn forced_timer_pause_has_matching_session_owner() {
    let s = Site::new();
    s.act("timer:start", json!({}));
    s.save("/admin/accounts", "op=sign-out&role=outgoing");
    let pause = s.events("管理者結束登入，暫停計時").remove(0);
    let sessions = s.events("登入成功");
    let owner = sessions.iter().find(|a| a.session == pause.session).unwrap();
    assert_eq!(owner.actor, pause.actor, "暫停的登入代號 {} 對不到該筆操作者", pause.session);
}

#[test]
fn expiry_retries_failed_timer_pause() {
    let s = Site::new();
    s.act("timer:start", json!({}));
    s.reject_pause();
    let expired = ISO8601::now_ms() + 61 * 60_000;
    s.e.cleanup_expired_sessions(expired);
    s.db.execute_batch("DROP TRIGGER pause_failure").unwrap();
    s.e.cleanup_expired_sessions(expired + 1000);
    assert_eq!(s.e.handle(&mk_get("/api/state", &s.out, "")).status(), 401);
    assert!(!TimerLogic::running(&case_snapshot(&s.e, BED)), "登入已結束，下一輪清理仍無人暫停計時");
    // 補停時計時停在離開的那一刻，並標示曾經中斷。
    let case = case_snapshot(&s.e, BED);
    assert!(case.details.timer_gap && case.events.last().unwrap().detail.contains("停在離開的時候"));
}

#[test]
fn account_disable_cannot_leave_disabled_session_writable() {
    let s = Site::new();
    s.act("timer:start", json!({}));
    s.reject_pause();
    let r = form(&s.e, &s.admin, "/admin/accounts", "op=disable&role=outgoing&why=教學輪值結束");
    s.db.execute_batch("DROP TRIGGER pause_failure").unwrap();
    let disabled = accounts::find(&s.db, Outgoing).unwrap().disabled;
    let action = post_action(&s.e, &s.out, BED, "timer:pause", "{}");
    assert!(!(disabled && success(&action)), "停用回應 {}，帳號已停用，原登入仍可寫入 {}", r.status(), action.status());
}

#[test]
fn front_closure_cannot_leave_old_sessions_active() {
    let s = Site::new();
    let other = login(&s.e, Incoming);
    s.act("timer:start", json!({}));
    s.reject_pause();
    let r = form(&s.e, &s.admin, SETTINGS, "front-open=off&was.front-open=on");
    s.db.execute_batch("DROP TRIGGER pause_failure").unwrap();
    let open = Config::load(&s.db).unwrap().on("front-open");
    let read = s.e.handle(&mk_get("/api/state", &other, ""));
    assert!(open || read.status() != 200, "暫停回應 {}，前台已關閉，接班者原登入仍可查詢", r.status());
}

#[test]
fn edit_rolls_back_when_first_audit_cannot_be_saved() {
    let s = Site::new();
    s.act("generate", json!({"confirmed":true}));
    let before = database::snapshot(s.path(), "station").unwrap();
    let rev = s.rev();
    s.reject_audit("修改草稿或勾選核對");
    let r = post_action(&s.e, &s.out, BED, "edit", r#"{"text":"合成修改文字"}"#);
    let persisted = database::snapshot(s.path(), "station").unwrap();
    assert!(s.events("修改草稿或勾選核對").is_empty());
    assert!(
        before == persisted && rev == s.rev() && !success(&r),
        "HTTP {}，修訂號 {rev} → {}，資料庫改變 {}，稽核 0 筆",
        r.status(),
        s.rev(),
        before != persisted
    );
}

#[test]
fn settings_retry_does_not_undo_someone_elses_maintenance() {
    let s = Site::new();
    let b = login(&s.e, Admin);
    let original = s.page(SETTINGS);
    let old = |k: &str| field(&original, &format!("name=\"was.{k}\" value=\""));
    let stale = format!("idle=15&was.idle={}&front-open=on&was.front-open={}", old("idle"), old("front-open"));
    s.save(SETTINGS, "idle=30&was.idle=60&front-open=off&was.front-open=on");
    let err = form(&s.e, &b, SETTINGS, &stale);
    assert_eq!(err.status(), 422);
    assert!(!Config::load(&s.db).unwrap().on("front-open"));
    // 乙直接重送錯誤頁上實際選取的設定與對應隱藏欄位，沒有操作「前台開放使用」。
    let html = std::str::from_utf8(err.body()).unwrap();
    let mut pairs = vec![];
    for spec in &handoff_core::office::config::SPECS {
        let key = spec.key;
        let select = html.split_once(&format!("id=\"set-{key}\"")).unwrap().1.split("</select>").next().unwrap();
        let selected = select.split("<option ").find(|s| s.contains(" selected")).unwrap();
        let current = field(html, &format!("name=\"was.{key}\" value=\""));
        pairs.push(format!("{key}={}&was.{key}={current}", field(selected, "value=\"")));
    }
    let retry = form(&s.e, &b, SETTINGS, &pairs.join("&"));
    assert!(!Config::load(&s.db).unwrap().on("front-open"), "重送 HTTP {}，非操作欄位重新開放前台", retry.status());
}

#[test]
fn incomplete_was_map_cannot_apply_stale_untouched_field() {
    let s = Site::new();
    let b = login(&s.e, Admin);
    s.save(SETTINGS, "front-open=off&was.front-open=on");
    // 保留部分 was.，遺漏本來應該送出的 was.front-open。與完全沒送 was. 的舊單欄表單分開測。
    let r = form(&s.e, &b, SETTINGS, "idle=15&was.idle=60&front-open=on");
    assert!(!Config::load(&s.db).unwrap().on("front-open"), "缺一個 was. 仍重開前台，HTTP {}", r.status());
}

#[test]
fn next_round_not_lost_after_clock_rollback() {
    let s = Site::new();
    let (incoming, executor) = (login(&s.e, Incoming), login(&s.e, Executor));
    drive_to_phase(&s.e, BED, Phase::Done, &s.out, &incoming, &executor);
    // 留一筆校時前的合法歷程。不要變更電腦時間。
    audit::append_at(
        &s.db,
        &audit::Event {
            kind: "handoff",
            target: BED.as_str(),
            action: "修改草稿或勾選核對",
            actor: Some(Outgoing),
            ..Default::default()
        },
        &ISO8601::format_ms(ISO8601::now_ms() + 3_600_000),
    )
    .unwrap();
    assert_eq!(audit::verify(&s.db).unwrap().broken, None);
    s.act("nextRound", json!({"confirmed":true}));
    let label = "從相同來源開始下一輪評估";
    assert_eq!(case_snapshot(&s.e, BED).events.last().unwrap().label, label);
    assert_eq!(s.events(label).len(), 1);
}

#[test]
fn missing_tail_and_head_stay_detectable_after_next_write() {
    let s = Site::new();
    assert!(audit::verify(&s.db).unwrap().broken.is_none());
    s.db.execute_batch(
        "DELETE FROM audit WHERE seq=(SELECT max(seq) FROM audit);
        DELETE FROM settings WHERE name='office/audit-head';",
    )
    .unwrap();
    let broken = audit::verify(&s.db).unwrap().broken;
    assert!(broken.is_some());
    let _ = audit::record(s.path(), &audit::Event { kind: "system", action: "後續檢查", ..Default::default() });
    assert_eq!(audit::verify(&s.db).unwrap().broken, broken, "續寫後反而通過驗證");
}

#[test]
fn legacy_timeout_is_not_backfilled_as_success() {
    let s = Site::new();
    let r = post_action(&s.e, &s.out, CaseId::Demo03, "generate", r#"{"confirmed":true}"#);
    assert_eq!(r.status(), 200);
    let live = s.events("模擬生成逾時").remove(0);
    assert_eq!(live.outcome, "failed");
    let mut doc: Value = serde_json::from_slice(&backup::export(s.path()).unwrap()).unwrap();
    for key in ["accounts", "notices", "tickets", "audit", "reviews", "incidents"] {
        doc["tables"].as_object_mut().unwrap().remove(key);
    }
    doc["tables"]["settings"].as_array_mut().unwrap().retain(|row| !row[0].as_str().unwrap().starts_with("office/"));
    let file = s.path().join("pre-office.json");
    fs::write(&file, doc.to_string()).unwrap();
    let restored = s.path().join("reopened");
    backup::restore(&file, &restored).unwrap();
    let db = database::open(&restored).unwrap();
    let (count, mut rows) =
        audit::search(&db, &audit::Filter { text: live.action, ..Default::default() }, -1, 0).unwrap();
    assert_eq!(count, 1);
    let old = rows.remove(0);
    assert_eq!((old.kind, old.outcome), (live.kind, live.outcome));
}

#[test]
fn verify_does_not_remove_preexisting_trial_directory() {
    let s = Site::new();
    let dir = backups::folder(s.path());
    let item = backups::list(s.path()).unwrap().remove(0);
    // 序號是程序內共用的。預留本測試檔可能用到的編號，模擬舊程序遺留的同名資料夾。
    let dirs: Vec<_> = (1..=16)
        .map(|n| {
            let d = dir.join(format!(".試還原-{}-{n}", std::process::id()));
            fs::create_dir(&d).unwrap();
            let keep = d.join("原有檔案");
            fs::write(&keep, "不可刪除").unwrap();
            keep
        })
        .collect();
    let result = backups::verify(s.path(), &item.name, Admin, "T");
    let missing = dirs.iter().filter(|p| !p.exists()).count();
    assert_eq!(missing, 0, "試還原結果 {result:?}，刪掉 {missing} 個既有檔案");
}

#[test]
fn successful_trial_of_imported_copy_is_bound_to_its_bytes() {
    let s = Site::new();
    let name = "交班備份_舊機副本.json";
    let path = backups::folder(s.path()).join(name);
    fs::write(&path, backup::export(s.path()).unwrap()).unwrap();
    backups::verify(s.path(), name, Admin, "T").unwrap();
    assert!(backups::read(s.path(), name).is_ok());
    fs::write(&path, b"broken").unwrap();
    let r = s.e.handle(&mk_get(&format!("/admin/data/backup.json?name={}", url_encode(name)), &s.admin, ""));
    assert!(!success(&r), "試還原後換成壞檔，下載 HTTP {}，內容 {:?}", r.status(), String::from_utf8_lossy(r.body()));
}

#[test]
fn unreadable_ticket_steps_fail_trial_restore() {
    let s = Site::new();
    assert!(success(&form(&s.e, &s.out, "/report", "kind=idea&body=合成回報欄位檢查")));
    s.save("/admin/tickets", "no=1&state=closed&steps=0&note=已完成核對");
    assert_eq!(handoff_core::office::tickets::list(&s.db).unwrap()[0].steps.len(), 1);
    // 模擬匯出之前資料表內的巢狀 JSON 就已損壞。檔案本身有正常的建立紀錄。
    s.db.execute("UPDATE tickets SET steps='[' WHERE no=1", []).unwrap();
    let name = backups::create(s.path(), false, Some(Admin), "T").unwrap();
    let result = backups::verify(s.path(), &name, Admin, "T");
    let item = backups::list(s.path()).unwrap().into_iter().find(|i| i.name == name).unwrap();
    assert!(result.is_err() && item.note.result != "ok", "處理歷程無法解析，試還原仍為 {:?}", item.note.result);
}

#[test]
fn cli_rejects_unreadable_round_before_promotion() {
    let s = Site::new();
    s.publish();
    let mut doc: Value = serde_json::from_slice(&backup::export(s.path()).unwrap()).unwrap();
    doc["tables"]["rounds"][0][3] = json!("{");
    let input = s.path().join("受損起草紀錄.json");
    let dest = s.path().join("新資料夾");
    fs::write(&input, doc.to_string()).unwrap();
    let result = backup::restore(&input, &dest);
    let unreadable = dest.exists() && backup::readable(&dest).is_err();
    assert!(result.is_err() && !dest.exists(), "正式還原結果 {result:?}，新資料夾存在但讀取檢查失敗 {unreadable}");
}

#[test]
fn future_backup_does_not_hide_a_stale_latest_copy() {
    let s = Site::new();
    let folder = backups::folder(s.path());
    let first = backups::list(s.path()).unwrap().remove(0);
    let now = ISO8601::now_ms();
    // 舊的一份是在錯誤時鐘下建立。校正後另做一份，到今天已是兩天前。
    for (seq, days, name) in [(1, 7, &first.name[..]), (2, -2, "交班備份_20250101_080000_手動.json")] {
        if seq == 2 {
            fs::copy(folder.join(&first.name), folder.join(name)).unwrap();
        }
        let note = backups::Note { seq, at: ISO8601::format_ms(now + days * 86_400_000), ..first.note.clone() };
        database::save_setting(&s.db, &format!("office/backup/{name}"), &serde_json::to_string(&note).unwrap())
            .unwrap();
    }
    let items = backups::list(s.path()).unwrap();
    assert_eq!(items[0].note.seq, 2);
    assert!(backups::stale(&items, now), "最近備份已兩天，卻採用未來七天的舊紀錄");
}

#[test]
fn template_hold_includes_source_fill_after_model_fallback() {
    let mut s = Site::new();
    // 使用沒有推論執行檔的目錄，依正式流程轉人工後按原文帶入。
    s.e.site_dir = s.dir.path().to_path_buf();
    s.act("model", json!({"confirmed":true}));
    let c = case_snapshot(&s.e, BED);
    assert!(c.manual && c.draft.is_empty());
    let h = s.e.handle(&mk_get("/case/EVAL-01", &s.out, ""));
    let html = std::str::from_utf8(h.body()).unwrap();
    let fill = html.split_once("帶入本床原文到五欄").unwrap().0.rsplit("<form").next().unwrap();
    assert!(fill.contains("onlyEmpty"));
    let text = field(fill, "name=\"draft\" value=\"")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    let body = format!("revision={}&action=edit&onlyEmpty=yes&draft={}", s.rev(), url_encode(&text));
    assert!(success(&form(&s.e, &s.out, "/case/EVAL-01/action", &body)));
    drive_to_phase(&s.e, BED, Phase::Receive, &s.out, "", "");
    let pubs = database::publications(s.path(), None).unwrap();
    assert_eq!(pubs.len(), 1);
    assert_eq!(pubs[0].confirmed, text);
    s.save("/admin/governance", PAUSE);
    assert_eq!(reviews::waiting(&s.db, &pubs, "template").unwrap(), 1, "實際使用 C 整理五欄，卻未列入 C 的追查");
}

// 以下是可重跑的量測，與預期失敗的回歸測試分開執行。
// cargo test --locked --offline --release --test round2 -- --ignored --exact response_times --nocapture
#[test]
#[ignore = "最佳化編譯下獨立量測，避免其他測試競爭磁碟"]
fn response_times() {
    use std::time::Instant;
    assert!(!cfg!(debug_assertions));
    let mut s = Site::new();
    // 先登錄查看稽核，讓量測期間的去重不會使總數從 20000 增至 20001。
    s.page("/admin/audit");
    let folder = backups::folder(s.path());
    let original = backups::list(s.path()).unwrap().remove(0);
    let tx = s.db.transaction().unwrap();
    for n in 1..500 {
        let name = format!("交班備份_20260101_{:02}{:02}00_手動.json", n / 60, n % 60);
        fs::copy(folder.join(&original.name), folder.join(&name)).unwrap();
        let seq = audit::append(
            &tx,
            &audit::Event {
                kind: "data", action: "建立備份", actor: Some(Admin), target: &name, ..Default::default()
            },
        )
        .unwrap();
        let note = backups::Note { seq, by: Admin.username().into(), ..original.note.clone() };
        database::save_setting(&tx, &format!("office/backup/{name}"), &serde_json::to_string(&note).unwrap()).unwrap();
    }
    for n in 0..300 {
        tickets::create(
            &tx,
            &tickets::Report {
                kind: "screen",
                bed: Some(BED),
                edition: String::new(),
                engine: "",
                body: &format!("畫面按鈕操作合成回報 {n}"),
            },
            Outgoing,
            "LOAD",
        )
        .unwrap();
    }
    let count: i64 = tx.query_row("SELECT count(*) FROM audit", [], |r| r.get(0)).unwrap();
    for _ in count..20_000 {
        audit::append(
            &tx,
            &audit::Event {
                kind: "handoff",
                action: "已讀確認稿",
                actor: Some(Incoming),
                target: BED.as_str(),
                ..Default::default()
            },
        )
        .unwrap();
    }
    tx.commit().unwrap();
    let check = || {
        assert_eq!(audit::verify(&s.db).unwrap(), audit::Chain { total: 20_000, broken: None });
        assert_eq!(tickets::list(&s.db).unwrap().len(), 300);
        assert_eq!(backups::list(s.path()).unwrap().len(), 500);
    };
    check();
    let paths = ["/admin/dashboard", "/admin/audit", "/admin/system"];
    let mut times = [vec![], vec![], vec![]];
    for round in 0..31 {
        for j in 0..3 {
            let i = (j + round) % 3;
            let request = mk_get(paths[i], &s.admin, "");
            let start = Instant::now();
            let r = s.e.handle(&request);
            let us = start.elapsed().as_micros();
            assert_eq!(r.status(), 200);
            assert!(std::str::from_utf8(r.body()).unwrap().contains("id=\"main\""));
            if round != 0 {
                times[i].push(us);
            }
        }
    }
    check();
    for (path, mut t) in paths.into_iter().zip(times) {
        println!("{path} us={t:?}");
        t.sort_unstable();
        println!("{path} median_us={} p95_us={} min_us={} max_us={}", (t[14] + t[15]) as f64 / 2.0, t[28], t[0], t[29]);
    }
}

#[test]
fn imported_drafting_notes_stay_out_of_monitor_audit() {
    use handoff_core::workflow::{ActionPayload, Workflow};
    let s = Site::new();
    let id = CaseId::Demo01;
    // 以舊版匯入接受的示範稿與歷程欄位測試，內容一律是合成標記。
    let mut c = Workflow::apply(
        &case_snapshot(&s.e, id),
        id,
        "generate",
        &ActionPayload { confirmed: Some(true), ..Default::default() },
        false,
        ISO8601::now_ms(),
    )
    .unwrap();
    let marker = "舊稿待覆核獨特甲文";
    c.draft = marker.into();
    let last = c.events.last_mut().unwrap();
    assert_eq!(last.label, "產生示範草稿");
    last.detail = marker.into();
    let mut case: Value = serde_json::from_slice(&ServerEngine::view(&c, Admin, None)).unwrap();
    case.as_object_mut().unwrap().retain(|_, v| !v.is_null());
    let body = json!({"cases":{"DEMO-01":case}}).to_string();
    let r = s.e.handle(&mk_post("/admin/api/import", &s.admin, body.as_bytes()));
    assert_eq!(r.status(), 200, "{}", String::from_utf8_lossy(r.body()));
    assert_eq!(case_snapshot(&s.e, id).draft, marker);
    let monitor = login(&s.e, System);
    let receiver = login(&s.e, Incoming);
    let mut hits = vec![];
    for (ck, url) in [
        (&monitor, "/admin/audit?from="),
        (&monitor, "/admin/audit.csv?from="),
        (&monitor, "/admin/audit?q=舊稿待覆核"),
        (&monitor, "/admin/history"),
        (&receiver, "/history"),
    ] {
        let r = s.e.handle(&mk_get(url, ck, ""));
        assert_eq!(r.status(), 200);
        if String::from_utf8_lossy(r.body()).contains(marker) {
            hits.push(url);
        }
    }
    assert!(hits.is_empty(), "舊版草稿的說明出現在 {hits:?}");
}

#[test]
fn failed_verify_has_one_outcome_for_one_request() {
    let s = Site::new();
    let item = backups::list(s.path()).unwrap().remove(0);
    fs::write(backups::folder(s.path()).join(&item.name), b"incomplete").unwrap();
    let before = audit::verify(&s.db).unwrap().total;
    let r = form(&s.e, &s.admin, "/admin/data", &format!("op=verify&name={}", url_encode(&item.name)));
    assert_eq!(r.status(), 422);
    let rows = audit::search(&s.db, &Default::default(), -1, 0).unwrap().1;
    let failures: Vec<_> = rows.iter().filter(|a| a.seq > before && a.outcome == "failed").map(|a| &a.action).collect();
    assert_eq!(failures.len(), 1, "一次試還原失敗記了 {failures:?}");
}

#[test]
fn daily_retention_skips_a_replaced_backup_file() {
    let s = Site::new();
    let folder = backups::folder(s.path());
    let original = backups::list(s.path()).unwrap().remove(0);
    let old = "交班備份_20010101_000000_自動.json";
    // 建立十四份有登錄的歷史檔，加上今天共十五份，原始備份都有建立時的摘要。
    for n in 1..=14 {
        let name = format!("交班備份_200101{n:02}_000000_自動.json");
        fs::copy(folder.join(&original.name), folder.join(&name)).unwrap();
        let note = backups::Note { at: format!("2001-01-{n:02}T00:00:00.000Z"), seq: 0, ..original.note.clone() };
        database::save_setting(&s.db, &format!("office/backup/{name}"), &serde_json::to_string(&note).unwrap())
            .unwrap();
    }
    // 在最舊的檔名放入不同的個人留存副本。這份已經不是當時的自動備份。
    let replacement = backup::export(s.path()).unwrap();
    fs::write(folder.join(old), &replacement).unwrap();
    assert!(backups::read(s.path(), old).is_err());
    backups::daily(s.path(), &Config::default()).unwrap();
    assert!(fs::read(folder.join(old)).is_ok_and(|v| v == replacement), "已知內容不符，仍按舊檔名刪除");
}

fn seed_rating(db: &Connection, mode: &str, id: CaseId, minutes: f64, grade: i64, missing: bool, old: bool) {
    use handoff_core::{
        assessment::{save_rating, Batch},
        eval::{EvalEntry, EvalRecord, EvalRun},
        workflow::Workflow,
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
    r.prompt_version = if old { "OLD" } else { prompt }.into();
    r.a = EvalRun {
        status: "complete".into(),
        human_minutes: Some(12.0),
        text: Some("合成基準".into()),
        started_at: "2026-12-01T15:00".into(),
        ended_at: "2026-12-01T15:12".into(),
        ..Default::default()
    };
    r.b = EvalRun {
        status: "complete".into(),
        human_minutes: Some(minutes),
        started_at: "2026-12-01T15:13".into(),
        ended_at: "2026-12-01T15:40".into(),
        ..Default::default()
    };
    for d in [&mut r.initial, &mut r.confirmed] {
        d.text = "合成稿".into();
        d.status = "graded".into();
        d.grade = Some(grade);
        d.reason = "核對教學原件".into();
    }
    r.facts.fill("present".into());
    if missing {
        r.facts[0] = "missing".into();
    }
    assert!(r.traceable());
    save_rating(db, &Batch::new("", mode, "1").unwrap(), id.as_str(), &EvalEntry::new(1, r)).unwrap();
}

const VALUE: &str = "/admin/safety/value";
fn value_form(html: &str, op: &str, rev: usize) -> String {
    format!(
        "revision={rev}&op={op}&series={}&snapshot={}",
        field(html, "name=\"series\" value=\""),
        field(html, "name=\"snapshot\" value=\"")
    )
}

#[test]
fn ac_readings_survive_unrelated_model_rating() {
    let s = Site::new();
    for id in CaseId::EVAL {
        seed_rating(&s.db, "template", id, 8., 0, false, false);
    }
    let page = s.page(VALUE);
    let submit = |html: &str, stage: usize, rev: usize| {
        format!(
            "{}&stage={stage}&decision=next&scope=template&sample=10&checked=yes&clean=yes&owner=QA&report=REF",
            value_form(html, "review", rev)
        )
    };
    s.save(VALUE, &submit(&page, 0, 0));
    for (i, id) in CaseId::EVAL.into_iter().enumerate() {
        s.save(
            VALUE,
            &format!(
                "{}&case={}&order=AC&edits0=1&edits2=1&understood0=yes&understood2=yes&evidence=DOC",
                value_form(&page, "reading", i + 1),
                id.as_str()
            ),
        );
    }
    let before = s.page(VALUE);
    assert!(before.contains("已補充 10／10"));
    // 只改 B。這一件沒有完整時間或配對，A、C 和複述原件完全未動。重新取得新頁再送。
    s.save("/admin/kpi/EVAL-01", "revision=0&batch=第1批&attempt=1&scope=model&engine=model&evaluator=QA");
    let after = s.page(VALUE);
    let r = form(&s.e, &s.admin, VALUE, &submit(&after, 1, 11));
    assert!(
        success(&r) && after.contains("已補充 10／10"),
        "補錄 B 後只剩 9／10 為 {}，只送 C 進階 HTTP {}，回應有複述缺漏提示 {}",
        after.contains("已補充 9／10"),
        r.status(),
        String::from_utf8_lossy(r.body()).contains("尚有未核對或未正確複述的案例")
    );
}

#[test]
fn accepted_followup_keeps_original_qa_during_recall() {
    let dir =
        common::TempDir::new(std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("r2-followup").to_str().unwrap());
    let e = common::new_engine(&dir, Some(std::sync::Arc::new(handoff_core::generation::template)), None);
    let out = common::login_cookie(&e, Outgoing, Outgoing.portal());
    let inc = common::login_cookie(&e, Incoming, Incoming.portal());
    let ex = common::login_cookie(&e, Executor, Executor.portal());
    let id = CaseId::Demo01;
    let action = |ck: &str, op: &str, body: Value| {
        let r = common::post_action(&e, ck, id, op, &body.to_string());
        assert_eq!(r.status(), 200, "{op} {}", String::from_utf8_lossy(r.body()));
    };
    action(&out, "generate", json!({"confirmed":true}));
    common::drive_to_phase(&e, id, Phase::Receive, &out, &inc, &ex);
    let q = "報告是否已回傳，由誰追蹤？";
    let a = "尚未回傳，需持續查詢。";
    action(&inc, "read", json!({}));
    action(&inc, "ask", json!({"key":"R","text":q}));
    action(&out, "answer", json!({"id":"DEMO-01-Q1","text":a}));
    action(&inc, "read", json!({}));
    action(
        &inc,
        "questionDecision",
        json!({"id":"DEMO-01-Q1","key":"followup","text":"待正式報告決定","shift":"小夜班","due":"23:40","dueDate":"2099-03-01","backupShift":"值班護理主管"}),
    );
    action(&inc, "accept", json!({"staffId":"RN-E01"}));
    let visible = || {
        let page = e.handle(&common::mk_get("/tasks?filter=mine", &ex, ""));
        assert_eq!(page.status(), 200);
        let html = std::str::from_utf8(page.body()).unwrap();
        assert!(html.contains("DEMO-01-T2"));
        (html.contains(q), html.contains(a))
    };
    assert_eq!(visible(), (true, true));
    action(&out, "recall", json!({"text":"更正另一欄的內容"}));
    // 沒有補寫任何新回覆，仍需追蹤原來的問答。
    assert_eq!(visible(), (true, true), "原追蹤單還在，承接時已確認的問答卻消失");
}

#[test]
fn four_checks_are_atomic_when_second_write_fails() {
    let s = Site::new();
    s.act("generate", json!({"confirmed":true}));
    let before = s.rev();
    // 只讓這個表單的第二次 station 寫入失敗，前一次可以成功。
    s.db.execute_batch(
        "CREATE TABLE probe(n INTEGER);
        INSERT INTO probe VALUES(0);
        CREATE TRIGGER second_check BEFORE UPDATE ON state WHEN NEW.name='station'
        BEGIN UPDATE probe SET n=n+1;
        SELECT CASE WHEN (SELECT n FROM probe)=2 THEN RAISE(ABORT,'second check') END; END;",
    )
    .unwrap();
    let r = form(
        &s.e,
        &s.out,
        "/case/EVAL-01/action",
        &format!("action=checks&revision={before}&check=medication&check=allergy&check=pending&check=followup"),
    );
    let after = case_snapshot(&s.e, BED).checks;
    let logged = s.events("修改草稿或勾選核對").len();
    // 若改為一次提交，四項都成功且有紀錄也是正確結果。
    let intact = if success(&r) { after.len() == 4 && logged == 1 } else { after.is_empty() && s.rev() == before };
    assert!(intact, "成功 {}，勾選 {after:?}，修訂號 {before} → {}，稽核 {logged} 筆", success(&r), s.rev());
}

#[test]
fn rating_refresh_error_cannot_log_two_outcomes() {
    let s = Site::new();
    // 另一批的舊紀錄讀不動。新批次可寫，儲存後重新讀取預設批次時才會遇到錯誤。
    s.db.execute(
        "INSERT INTO ratings VALUES('第1批','model','EVAL-02',1,1,?,?)",
        rusqlite::params![ISO8601::now(), b"{".as_slice()],
    )
    .unwrap();
    let r = form(
        &s.e,
        &s.admin,
        "/admin/kpi/EVAL-01",
        "revision=0&batch=Trial&attempt=2&scope=template&engine=template&evaluator=QA",
    );
    let written: i64 = s.db.query_row("SELECT count(*) FROM ratings WHERE batch='Trial'", [], |r| r.get(0)).unwrap();
    let events = s.events("儲存評分");
    let outcomes = events.iter().map(|a| a.outcome.as_str()).collect::<Vec<_>>();
    assert!(
        outcomes.len() == 1 && (outcomes[0] == "ok") == (written == 1),
        "HTTP {}，評分已寫入 {written} 筆，同一次送出回報 {outcomes:?}",
        r.status()
    );
    assert!(String::from_utf8_lossy(r.body()).contains("已經存好了"), "要讓人知道評分已經存下");
}

#[test]
fn returned_draft_does_not_offer_impossible_recall() {
    let s = Site::new();
    s.publish();
    let run = case_snapshot(&s.e, BED).details.round.id;
    s.save("/admin/drafts", &format!("id={run}&v=1&result=wrong&note=發現正式稿有誤"));
    let incoming = login(&s.e, Incoming);
    let r = post_action(&s.e, &incoming, BED, "revise", r#"{"text":"請修改交辦內容"}"#);
    assert_eq!(r.status(), 200);
    assert_eq!(case_snapshot(&s.e, BED).phase, Phase::Review);
    let dashboard = s.page("/admin/dashboard");
    let recall = post_action(&s.e, &s.out, BED, "recall", r#"{"text":"稿件複查異常"}"#);
    assert!(
        success(&recall) || !dashboard.contains("第 1 版還沒撤回，請通知接班者並請交班者撤回"),
        "總覽仍要求撤回，床位已退回，撤回回應 {}",
        recall.status()
    );
}

#[test]
fn operation_specific_fields_are_not_interchangeable() {
    let s = Site::new();
    let id = backups::list(s.path()).unwrap().remove(0).name;
    // name 僅屬於試還原，close 的 no 不屬於發布，session 不屬於解鎖。
    let mut accepted = vec![];
    for (path, body) in [
        ("/admin/data", format!("op=backup&name={}", url_encode(&id))),
        ("/admin/notices", "op=publish&level=info&title=合成公告&body=示範測試提醒&no=1".into()),
        ("/admin/accounts", "op=unlock&role=incoming&session=unused".into()),
    ] {
        let r = form(&s.e, &s.admin, path, &body);
        if !(400..500).contains(&r.status()) {
            accepted.push((path, r.status()));
        }
    }
    assert!(accepted.is_empty(), "誤收同路徑其他表單的欄位 {accepted:?}");
}

#[test]
fn closing_a_ticket_cannot_discard_another_editors_note() {
    let s = Site::new();
    let b = login(&s.e, Admin);
    assert!(success(&form(&s.e, &s.out, "/report", "kind=screen&body=合成按鈕畫面測試")));
    let old = s.e.handle(&mk_get("/admin/tickets", &b, ""));
    assert!(String::from_utf8_lossy(old.body()).contains("name=\"steps\" value=\"0\""));
    s.save("/admin/tickets", "no=1&steps=0&state=closed&note=已修正並核對");
    let note = "第二人尚未儲存的處理說明";
    let r = form(&s.e, &b, "/admin/tickets", &format!("no=1&steps=0&state=working&note={note}"));
    assert!(!success(&r));
    let tickets = handoff_core::office::tickets::list(&s.db).unwrap();
    assert_eq!(tickets[0].state, "closed");
    assert_eq!(tickets[0].steps.len(), 1);
    assert!(String::from_utf8_lossy(r.body()).contains(note), "結案衝突 HTTP {}，待複製的文字不見", r.status());
}

#[test]
fn daily_rechecks_after_waiting_for_another_writer() {
    use std::time::{Duration, Instant};
    let s = Site::new();
    let path = s.path().to_path_buf();
    let folder = backups::folder(&path);
    let auto = backups::list(&path).unwrap().remove(0);
    let dest = folder.join(&auto.name);
    let staged = path.join("first-writer.json");
    // 模擬第一個寫入者握有 SQLite 寫鎖，已選定檔名，尚未將檔案移入最終位置。
    s.db.execute_batch("BEGIN IMMEDIATE").unwrap();
    fs::rename(&dest, &staged).unwrap();
    fs::remove_dir(&folder).unwrap();
    let task = std::thread::spawn(move || backups::daily(&path, &Config::default()));
    // create_dir_all 在列完清單以後、取得寫鎖以前。以資料夾出現為同步點。
    let start = Instant::now();
    while !folder.is_dir() {
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(2));
    }
    fs::rename(staged, &dest).unwrap();
    // 寫鎖跨秒，兩人取到不同檔名，跨臺灣午夜時不同日期各一份也允許。
    std::thread::sleep(Duration::from_millis(1050));
    s.db.execute_batch("COMMIT").unwrap();
    let result = task.join().unwrap();
    let day = auto.name.split('_').nth(1).unwrap();
    let copies = backups::list(s.path())
        .unwrap()
        .into_iter()
        .filter(|f| f.auto && f.name.split('_').nth(1) == Some(day))
        .count();
    assert_eq!(copies, 1, "等候寫鎖後同一天重複建立，第二個結果 {result:?}");
}

/// 交叉檢查五列的優先順序、實際送件與工時門檻。
#[test]
#[ignore = "獨立驗證 320 組決定與 59049 組分鐘數"]
fn day30_grid() {
    let mut hits = [0usize; 5];
    for bits in 0..64 {
        let harm = bits & 1 != 0;
        let skip = bits & 2 != 0;
        let paused = bits & 4 != 0;
        let old = bits & 8 != 0;
        let omission = bits & 16 != 0;
        let bad_b = bits & 32 != 0;
        for (fast, last) in [(10, 11), (9, 12), (9, 21), (9, 22), (8, 12)] {
            let s = Site::new();
            let tx = s.db.unchecked_transaction().unwrap();
            for (idx, id) in CaseId::EVAL.into_iter().enumerate() {
                if skip && idx == 4 {
                    continue;
                }
                let minutes = if idx < fast { 11. } else { last as f64 };
                seed_rating(
                    &tx,
                    "template",
                    id,
                    minutes,
                    if harm && idx == 2 { 2 } else { 0 },
                    omission && idx == 0,
                    old && idx == 1,
                );
            }
            if bad_b {
                seed_rating(&tx, "model", BED, 18., 3, true, true);
            }
            if paused {
                let (model, prompt) = handoff_core::governance::version("template").unwrap();
                database::governance_event(&tx, "template", model, prompt, "paused", "試行", "QA").unwrap();
            }
            tx.commit().unwrap();
            let expect = if harm {
                0
            } else if skip || paused || old {
                1
            } else if omission {
                2
            } else if fast < 9 || fast * 11 + (10 - fast) * last >= 120 {
                3
            } else {
                4
            };
            let text = s.page(VALUE);
            assert_eq!(text.matches("data-now=\"yes\"").count(), 1);
            let row = text.split_once("data-now=\"yes\"").unwrap().1.split("</tr>").next().unwrap();
            let labels = [
                "固定範本裁定後有",
                "有一床以上沒有完整配對",
                "固定範本在任何一組有漏項",
                "沒有比人工省時",
                "以上都沒有",
            ];
            assert!(row.contains(labels[expect]), "bits={bits}, fast={fast}, last={last}, expect={expect}, got {row}");
            let submit = format!(
                "{}&stage=0&decision=next&scope=template&sample=10&checked=yes&clean=yes&owner=QA&report=REF",
                value_form(&text, "review", 0)
            );
            let r = form(&s.e, &s.admin, VALUE, &submit);
            assert_eq!(success(&r), expect == 4, "bits={bits}, fast={fast}, last={last}");
            hits[expect] += 1;
        }
    }
    let mut count = 0;
    for code in 0..3usize.pow(10) {
        let vals = (0..10).map(|i| [11, 12, 13][code / 3usize.pow(i) % 3]).collect::<Vec<i32>>();
        let expect = vals.iter().filter(|&&v| v < 12).count() >= 9 && vals.iter().sum::<i32>() < 120;
        assert_eq!(Faster::of(vals.iter().map(|&v| (12.0, v as f64))).holds(), expect);
        count += 1;
    }
    println!("Day30 GET+POST hits {hits:?}, timing vectors {count}");
}

/// 沿用 office_bugs 的後台路徑，另加入前台、API、各欄位搜尋及錯誤頁。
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
        ["L01", "L02", "A01", "A02", "A03", "H01", "H02", "H03", "H04", "H05", "H06", "P01", "P02"]
            .map(|risk| format!("/admin/safety?risk={risk}")),
    );
    out.extend(CaseId::EVAL.map(|id| format!("/admin/replay?case={}", id.as_str())));
    out
}

/// 每種手寫欄位使用獨立標記，驗證寫入，再核對不同入口與角色。
#[test]
#[ignore = "獨立掃描前後台頁面、匯出與錯誤回應"]
fn role_markers() {
    let s = Site::new();
    let data = [
        "回報前甲私記墨",
        "回報前乙私記梅",
        "回報前丙私記杏",
        "處理前甲私記竹",
        "處理前乙私記青",
        "處理前丙私記荷",
        "帳號停用私記雲",
        "帳號恢復私記木",
        "檢查結果私記海",
        "版本停用私記池",
        "抽查說明私記谷",
        "停版追查私記芋",
        "公告草稿私記夕",
        "公告標題私記江",
        "撤回註記私記桂",
        "疑點內容私記寧",
        "撤回後回覆私記蘭",
        "尚未發布草稿私記蓮",
        "風險原因私記潭",
        "評分說明私記榕",
        "退回原因私記金",
        "放棄草稿私記泉",
        "追蹤紀錄私記月",
        "結案結果私記晴",
        "覆核說明私記彤",
    ];
    s.save("/admin/accounts", &format!("op=disable&role=executor&why={}", data[6]));
    s.save("/admin/accounts", &format!("op=enable&role=executor&why={}", data[7]));
    let roles = [Outgoing, Incoming, Executor, System];
    let cookies = [s.out.clone(), login(&s.e, Incoming), login(&s.e, Executor), login(&s.e, System)];
    for i in 0..3 {
        let r = form(&s.e, &cookies[i], "/report", &format!("kind=idea&body={}", data[i]));
        assert!(success(&r));
        s.save("/admin/tickets", &format!("no={}&steps=0&state=working&note={}", i + 1, data[i + 3]));
    }
    assert_eq!(tickets::list(&s.db).unwrap().len(), 3);
    s.save("/admin/routine", &format!("job=audit&note={}", data[8]));
    assert!(routine::all(&s.db).unwrap().iter().any(|(_, st)| st.note == data[8]));
    let draft = form(
        &s.e,
        &s.admin,
        "/admin/notices",
        &format!("op=publish&level=warn&title={}&body={}&date=2000-01-01", data[13], data[12]),
    );
    assert_eq!(draft.status(), 422);
    for i in [12, 13] {
        assert!(String::from_utf8_lossy(draft.body()).contains(data[i]));
    }
    s.save("/admin/safety", &format!("revision=0&risk=A01&decision=降低&owner=RN01&residual={}", data[18]));
    s.save(
        "/admin/kpi/EVAL-01",
        &format!("revision=0&batch=QA&attempt=1&scope=template&engine=template&notes={}", data[19]),
    );
    let apply = |actor: usize, id: CaseId, op: &str, p: Value| {
        let r = post_action(&s.e, &cookies[actor], id, op, &p.to_string());
        assert_eq!(r.status(), 200, "{op} {}", String::from_utf8_lossy(r.body()));
    };
    s.publish();
    let run = case_snapshot(&s.e, BED).details.round.id;
    apply(1, BED, "read", json!({}));
    apply(1, BED, "ask", json!({"key":"R","text":data[15]}));
    apply(0, BED, "recall", json!({"text":data[14]}));
    apply(0, BED, "answer", json!({"id":"EVAL-01-Q1","text":data[16]}));
    apply(0, BED, "edit", json!({"text":data[17]}));
    let blocked = post_action(&s.e, &s.out, BED, "approve", r#"{"staffId":"RN-D01"}"#);
    assert_eq!(blocked.status(), 422);
    drive_to_phase(&s.e, CaseId::Eval02, Phase::Receive, &s.out, "", "");
    apply(1, CaseId::Eval02, "revise", json!({"text":data[20]}));
    apply(0, CaseId::Eval03, "generate", json!({"confirmed":true}));
    let abandon = form(
        &s.e,
        &s.out,
        "/case/EVAL-03/action",
        &format!("action=manual&revision=1&confirmed=true&text={}", data[21]),
    );
    assert!(success(&abandon));
    let id = CaseId::Eval04;
    apply(0, id, "generate", json!({"confirmed":true}));
    for key in ReviewKey::ALL {
        apply(0, id, "check", json!({"key":key.as_str(),"checked":true}));
    }
    apply(0, id, "approve", json!({"staffId":"RN-D01","reviewNote":data[24]}));
    apply(1, id, "read", json!({}));
    apply(1, id, "accept", json!({"staffId":"RN-E01"}));
    apply(
        2,
        id,
        "track",
        json!({"id":"EVAL-04-T1","key":"waiting","shift":"小夜班","due":"22:00","dueDate":"2099-03-01","backupShift":"大夜班","result":data[22]}),
    );
    apply(2, id, "complete", json!({"id":"EVAL-04-T1","result":data[23]}));
    s.save("/admin/drafts", &format!("id={run}&v=1&result=fine&note={}", data[10]));
    s.save("/admin/governance", &PAUSE.replace("合成停用查核", data[9]));
    let hold = reviews::incident(&s.db, "template").unwrap().unwrap();
    s.save(
        "/admin/reviews",
        &format!("engine=template&hold={hold}&run={run}&edition=1&result=clear&note={}", data[11]),
    );
    let full = String::from_utf8(backup::export(s.path()).unwrap()).unwrap();
    for (index, mark) in data.iter().enumerate() {
        assert_eq!(full.contains(mark), !matches!(index, 12 | 13), "{index} {mark}");
    }
    let copy = backups::create(s.path(), false, Some(Admin), "QA").unwrap();
    let mut urls = paths();
    for path in [
        "/",
        "/login",
        "/index.html",
        "/admin",
        "/admin/",
        "/admin/index.html",
        "/overview",
        "/overview?q=合成",
        "/tasks",
        "/tasks?filter=mine",
        "/tasks?filter=done",
        "/tasks?filter=all",
        "/tasks?filter=overdue",
        "/history",
        "/flow",
        "/samples",
        "/intake",
        "/report",
        "/audio-lab",
        "/handoff-swimlane.xml",
        "/api/state",
        "/api/health",
        "/api/session",
        "/api/events",
        "/admin/api/health",
        "/admin/handoff-swimlane.xml",
        "/admin/no-such-page",
        "/no-such-page",
        "/admin/triage?q=私記",
        "/admin/triage.csv?filter=all",
        "/admin/triage?oops=1",
        "/admin/find?q=私記",
        "/admin/audit?from=",
        "/admin/audit.csv?from=",
        "/admin/audit?q=私記",
        "/admin/audit.csv?q=私記",
        "/admin/backup.json?for=教學",
        "/admin/drafts?id=missing&v=1",
        "/admin/drafts?review=none",
        "/admin/routine?err=測試",
        "/admin/data/backup.json?name=missing",
        "/intake?bed=bad",
        "/overview?q=私記",
        "/admin/api/evaluations/BAD",
        "/admin/office.css",
        "/station.css",
        "/enhance.js",
        "/handoff_web.js",
        "/handoff_web_bg.wasm",
        "/UIVERSE-LICENSE.txt",
    ] {
        urls.push(path.into());
    }
    urls.push(format!("/admin/drafts?id={run}&v=1"));
    urls.push(format!("/admin/data/backup.json?name={}", url_encode(&copy)));
    for id in CaseId::ALL {
        for path in ["/case/", "/report?bed=", "/intake?bed=", "/samples?bed="] {
            urls.push(format!("{path}{}", id.as_str()));
        }
    }
    for id in CaseId::EVAL {
        urls.push(format!("/admin/api/evaluations/{}", id.as_str()));
    }
    for mark in data {
        let query = &mark[..mark.len() - 3];
        for path in ["/admin/audit.csv", "/admin/audit", "/admin/find", "/overview"] {
            urls.push(format!("{path}?q={}", url_encode(query)));
        }
    }
    urls.sort();
    urls.dedup();
    let mut problems = vec![];
    for (i, role) in roles.into_iter().enumerate() {
        let ck = &cookies[i];
        let mut seen = vec![vec![]; data.len()];
        let mut codes = std::collections::BTreeMap::new();
        let mut check = |url: &str, r: HttpResponse| {
            *codes.entry(r.status()).or_insert(0usize) += 1;
            let text = String::from_utf8_lossy(r.body());
            for (j, mark) in data.iter().enumerate() {
                if text.contains(mark) || r.header("Location").unwrap_or("").contains(&url_encode(mark)) {
                    seen[j].push(url.to_string());
                    let ok = match j {
                        0..=5 => i == j % 3 && url.starts_with("/report"),
                        14 | 15 | 20 | 24 => matches!(role, Outgoing | Incoming),
                        16 | 17 | 21 => role == Outgoing,
                        22 | 23 => role != System,
                        _ => false,
                    };
                    if !ok {
                        problems.push((role, url.to_string(), *mark));
                    }
                }
            }
        };
        for url in &urls {
            check(url, s.e.handle(&mk_get(url, ck, "")));
        }
        for path in [
            "/admin/accounts",
            "/admin/settings",
            "/admin/notices",
            "/admin/tickets",
            "/admin/drafts",
            "/admin/data",
            "/admin/reviews",
            "/admin/routine",
            "/admin/governance",
            "/admin/kpi/EVAL-01",
            "/admin/reset",
            "/admin/restore-reset",
            "/admin/import",
            "/admin/safety",
            "/admin/safety/value",
            "/admin/safety/human",
            "/admin/safety/drill",
            "/admin/golden/run",
            "/admin/speech",
            "/intake",
            "/audio-lab",
            "/case/EVAL-01/action",
            "/admin/case/EVAL-01/action",
            "/report",
        ] {
            check(path, form(&s.e, ck, path, "bad=1"));
        }
        for path in [
            "/api/action",
            "/admin/api/action",
            "/api/check-draft",
            "/api/reading",
            "/admin/api/import",
            "/admin/api/reset",
            "/admin/api/evaluations/EVAL-01",
        ] {
            check(path, s.e.handle(&mk_post(path, ck, br#"{"id":"EVAL-01"}"#)));
        }
        println!(
            "role {role:?} GET {} POST 31 codes {codes:?} marker_indices {:?}",
            urls.len(),
            seen.iter().enumerate().filter(|(_, hit)| !hit.is_empty()).map(|(n, _)| n).collect::<Vec<_>>()
        );
    }
    assert!(problems.is_empty(), "{problems:?}");
}
