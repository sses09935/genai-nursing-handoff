//! 管理後台自己的資料：稽核紀錄、帳號、設定、公告、問題回報、備份。
mod common;
use common::{login_cookie, mk_get, mk_post, new_engine, TempDir};
use handoff_core::{
    database,
    office::{accounts, audit, backups, config::Config, notices, tickets},
    CaseId, Portal, Role, ISO8601,
};

fn rows(dir: &std::path::Path, text: &str) -> Vec<audit::Entry> {
    let db = database::open(dir).unwrap();
    audit::search(&db, &audit::Filter { text: text.into(), ..Default::default() }, 500, 0).unwrap().1
}
fn login(role: Role, password: &str) -> String {
    format!(r#"{{"role":"{}","username":"{}","password":"{password}"}}"#, role.as_str(), role.username())
}
fn api(role: Role) -> &'static str {
    if role.portal() == Portal::Back { "/admin/api/login" } else { "/api/login" }
}

#[test]
fn sign_in_and_out_are_recorded_without_what_was_typed() {
    let tmp = TempDir::new("audit-login");
    let eng = new_engine(&tmp, None, None);
    let ck = login_cookie(&eng, Role::Incoming, Portal::Front);
    // 帳號欄打成密碼，只記「未知帳號」。
    let wrong = r#"{"role":"incoming","username":"MySecret88","password":"x"}"#;
    assert_eq!(eng.handle(&mk_post("/api/login", "", wrong.as_bytes())).status(), 401);
    let bad = login(Role::Incoming, "TypedByMistake9");
    assert_eq!(eng.handle(&mk_post("/api/login", "", bad.as_bytes())).status(), 401);
    assert_eq!(eng.handle(&mk_post("/api/logout", &ck, b"{}")).status(), 200);
    let all = rows(tmp.path(), "");
    let seen = |action: &str| all.iter().filter(|r| r.action == action).collect::<Vec<_>>();
    assert_eq!(seen("登入成功").len(), 1);
    assert_eq!(seen("登出").len(), 1);
    assert_eq!(seen("登入失敗").len(), 2);
    // 同一次登入的登入和登出，代號相同。
    assert_eq!(seen("登入成功")[0].session, seen("登出")[0].session);
    assert_eq!(seen("登入成功")[0].session.len(), 8);
    let dump = format!("{all:?}");
    assert!(!dump.contains("MySecret88") && !dump.contains("TypedByMistake9") && !dump.contains(Portal::Front.password()));
}

#[test]
fn five_wrong_passwords_lock_only_that_account_until_time_or_an_admin_opens_it() {
    let tmp = TempDir::new("audit-lock");
    let eng = new_engine(&tmp, None, None);
    let bad = login(Role::Outgoing, "nope");
    let good = login(Role::Outgoing, Portal::Front.password());
    let codes: Vec<u16> = (0..5).map(|_| eng.handle(&mk_post("/api/login", "", bad.as_bytes())).status()).collect();
    assert_eq!(codes, [401, 401, 401, 401, 429]);
    // 鎖住以後，密碼對了也不能進，別的帳號照常。
    assert_eq!(eng.handle(&mk_post("/api/login", "", good.as_bytes())).status(), 429);
    login_cookie(&eng, Role::Incoming, Portal::Front);
    let db = database::open(tmp.path()).unwrap();
    let (cfg, now) = (Config::load(&db).unwrap(), ISO8601::now_ms());
    assert!(accounts::locked_until(&db, Role::Outgoing, &cfg, now).unwrap().is_some());
    assert!(accounts::locked_until(&db, Role::Outgoing, &cfg, now + 16 * 60_000).unwrap().is_none());
    accounts::unlock(&db, Role::Outgoing, Role::Admin, "").unwrap();
    assert!(accounts::locked_until(&db, Role::Outgoing, &cfg, now).unwrap().is_none());
    assert_eq!(eng.handle(&mk_post("/api/login", "", good.as_bytes())).status(), 200);
    // 中間成功登入過，之前打錯的次數就歸零。
    for _ in 0..4 {
        assert_eq!(eng.handle(&mk_post("/api/login", "", bad.as_bytes())).status(), 401);
    }
    assert_eq!(eng.handle(&mk_post("/api/login", "", good.as_bytes())).status(), 200);
}

#[test]
fn a_disabled_account_cannot_come_back_until_it_is_enabled() {
    let tmp = TempDir::new("audit-disable");
    let eng = new_engine(&tmp, None, None);
    let db = database::open(tmp.path()).unwrap();
    assert!(accounts::set(&db, Role::Admin, true, "測試用的原因", Role::Admin, "").is_err(), "管理者不能停用自己");
    assert!(accounts::set(&db, Role::Executor, true, "短", Role::Admin, "").is_err(), "要寫原因");
    accounts::set(&db, Role::Executor, true, "人員離職，交回帳號", Role::Admin, "").unwrap();
    assert!(accounts::set(&db, Role::Executor, true, "人員離職，交回帳號", Role::Admin, "").is_err());
    let good = login(Role::Executor, Portal::Front.password());
    let out = eng.handle(&mk_post(api(Role::Executor), "", good.as_bytes()));
    assert_eq!(out.status(), 403);
    assert!(String::from_utf8_lossy(out.body()).contains("停用"));
    accounts::set(&db, Role::Executor, false, "已重新指派", Role::Admin, "").unwrap();
    assert_eq!(eng.handle(&mk_post(api(Role::Executor), "", good.as_bytes())).status(), 200);
    assert_eq!(rows(tmp.path(), "停用中的帳號嘗試登入").len(), 1);
}

#[test]
fn bed_history_is_copied_and_survives_a_reset() {
    let tmp = TempDir::new("audit-mirror");
    let eng = new_engine(&tmp, None, None);
    let out = login_cookie(&eng, Role::Outgoing, Portal::Front);
    common::drive_to_phase(&eng, CaseId::Eval01, handoff_core::Phase::Receive, &out, "", "");
    let case = common::case_snapshot(&eng, CaseId::Eval01);
    let labels: Vec<_> = case.events.iter().map(|e| e.label.to_string()).filter(|l| l != "建立來源快照").collect();
    let kept = |dir: &std::path::Path| {
        let mut v: Vec<_> = rows(dir, "").into_iter().filter(|r| r.target == "EVAL-01" && matches!(r.kind.as_str(), "handoff" | "ai") && r.action != "修改草稿或勾選核對").map(|r| r.action).collect();
        v.reverse();
        v
    };
    assert_eq!(kept(tmp.path()), labels, "床位歷程和稽核紀錄逐筆相同");
    let admin = login_cookie(&eng, Role::Admin, Portal::Back);
    let rev = eng.get_cases_snapshot().2[CaseId::Eval01.idx()];
    let body = format!(r#"{{"mode":"handoff-and-timer","scope":"bed","id":"EVAL-01","revisions":{{"EVAL-01":{rev}}},"confirm":"EVAL-01"}}"#);
    assert_eq!(eng.handle(&mk_post("/admin/api/reset", &admin, body.as_bytes())).status(), 200);
    assert_eq!(common::case_snapshot(&eng, CaseId::Eval01).events.len(), 1);
    assert_eq!(kept(tmp.path()), labels, "清除床位後，稽核紀錄還在");
    assert_eq!(rows(tmp.path(), "清除床位進度").len(), 1);
    // 看過哪一床只在十分鐘內記一次。
    for _ in 0..3 {
        eng.handle(&mk_get("/case/EVAL-02", &out, ""));
    }
    assert_eq!(rows(tmp.path(), "查閱床位").len(), 1);
}

#[test]
fn a_changed_or_missing_record_is_found() {
    let tmp = TempDir::new("audit-chain");
    let eng = new_engine(&tmp, None, None);
    for role in [Role::Outgoing, Role::Incoming, Role::Executor] {
        login_cookie(&eng, role, Portal::Front);
    }
    let db = database::open(tmp.path()).unwrap();
    let whole = audit::verify(&db).unwrap();
    assert!(whole.total >= 4 && whole.broken.is_none());
    let tx = db.unchecked_transaction().unwrap();
    tx.execute("UPDATE audit SET target='nurse.night' WHERE seq=2", []).unwrap();
    assert_eq!(audit::verify(&tx).unwrap().broken, Some(2));
    tx.rollback().unwrap();
    let tx = db.unchecked_transaction().unwrap();
    tx.execute("DELETE FROM audit WHERE seq=2", []).unwrap();
    assert_eq!(audit::verify(&tx).unwrap().broken, Some(2));
    tx.rollback().unwrap();
    // 刪掉最後一筆，前面仍然相連，要靠另外存的那一份才看得出來。
    let tx = db.unchecked_transaction().unwrap();
    tx.execute("DELETE FROM audit WHERE seq=?", [whole.total]).unwrap();
    assert_eq!(audit::verify(&tx).unwrap().broken, Some(whole.total));
    tx.rollback().unwrap();
    assert!(audit::verify(&db).unwrap().broken.is_none());
}

#[test]
fn backups_can_be_tried_and_old_ones_without_the_new_tables_still_restore() {
    let tmp = TempDir::new("office-backup");
    let eng = new_engine(&tmp, None, None);
    login_cookie(&eng, Role::Outgoing, Portal::Front);
    let first = backups::list(tmp.path()).unwrap();
    assert_eq!(first.len(), 1, "開站時補一份今天的自動備份");
    assert!(first[0].auto);
    let name = backups::create(tmp.path(), false, Some(Role::Admin), "").unwrap();
    backups::verify(tmp.path(), &name, Role::Admin, "").unwrap();
    let item = backups::list(tmp.path()).unwrap().into_iter().find(|i| i.name == name).unwrap();
    assert_eq!(item.note.result, "ok");
    assert!(!item.auto && item.note.by == "ward.admin");
    // 試還原不留下暫存資料夾。
    assert_eq!(std::fs::read_dir(backups::folder(tmp.path())).unwrap().count(), 2);
    let file = backups::folder(tmp.path()).join(&name);
    let raw = std::fs::read_to_string(&file).unwrap();
    // 12 月 29 日以前的備份沒有後台的這幾張表。
    let mut doc: serde_json::Value = serde_json::from_str(&raw).unwrap();
    for table in ["audit", "accounts", "notices", "tickets", "reviews", "incidents"] {
        assert!(doc["tables"].as_object_mut().unwrap().remove(table).is_some(), "{table}");
    }
    let settings = doc["tables"]["settings"].as_array_mut().unwrap();
    settings.retain(|row| !row[0].as_str().unwrap().starts_with("office/"));
    let old = tmp.path().join("old.json");
    std::fs::write(&old, doc.to_string()).unwrap();
    let to = tmp.path().join("restored-old");
    handoff_core::backup::restore(&old, &to).unwrap();
    backups::mark_restored(&to, &old).unwrap();
    assert_eq!(rows(&to, "由備份還原")[0].target, "old.json");
    // 備份檔被改過，就不能下載，也不能說是可以還原。
    std::fs::write(&file, raw.replacen("EVAL-01", "EVAL-99", 1)).unwrap();
    assert!(backups::read(tmp.path(), &name).is_err());
    assert!(backups::verify(tmp.path(), &name, Role::Admin, "").is_err());
    assert_eq!(backups::list(tmp.path()).unwrap().into_iter().find(|i| i.name == name).unwrap().note.result, "failed");
    for escape in ["../handoff-v4.sqlite3", "交班備份_../x.json", ""] {
        assert!(backups::read(tmp.path(), escape).is_err());
    }
    let db = database::open(tmp.path()).unwrap();
    assert!(audit::verify(&db).unwrap().broken.is_none());
}

#[test]
fn settings_log_only_real_changes_and_take_effect() {
    use handoff_core::office::config;
    let tmp = TempDir::new("office-config");
    let eng = new_engine(&tmp, None, None);
    let db = database::open(tmp.path()).unwrap();
    let form = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
    assert_eq!(config::save(&db, &form(&[("idle", "60"), ("lock-fails", "3")]), Role::Admin, "").unwrap(), 1);
    assert!(config::save(&db, &form(&[("idle", "7")]), Role::Admin, "").is_err());
    assert!(config::save(&db, &form(&[("idle", "15"), ("idle", "30")]), Role::Admin, "").is_err());
    let log = rows(tmp.path(), "變更設定");
    assert_eq!(log.len(), 1);
    assert!(log[0].detail.contains("改前 5 次，改後 3 次"), "{}", log[0].detail);
    let bad = login(Role::Outgoing, "nope");
    let codes: Vec<u16> = (0..3).map(|_| eng.handle(&mk_post("/api/login", "", bad.as_bytes())).status()).collect();
    assert_eq!(codes, [401, 401, 429]);
}

#[test]
fn notices_expire_and_refuse_personal_details() {
    let tmp = TempDir::new("office-notice");
    let _eng = new_engine(&tmp, None, None);
    let db = database::open(tmp.path()).unwrap();
    let send = |title: &str, body: &str, date: &str| notices::publish(&db, "warn", title, body, date, "", Role::Admin, "");
    assert!(send("找人", "請聯絡 0912-345-678 處理", "").is_err());
    assert!(send("過期", "這則不應該發得出去", "2020-01-01").is_err());
    let one = send("今晚更新", "20:00 到 20:10 會暫停使用，請先存稿", "").unwrap();
    send("第二則", "第二則內容", "2099-01-01").unwrap();
    send("第三則", "第三則內容", "").unwrap();
    assert!(send("第四則", "第四則內容", "").is_err(), "最多三則");
    notices::close(&db, one, Role::Admin, "").unwrap();
    assert!(notices::close(&db, one, Role::Admin, "").is_err());
    let live = notices::list(&db).unwrap().into_iter().filter(|n| n.live(ISO8601::now_ms())).count();
    assert_eq!(live, 2);
}

#[test]
fn a_report_moves_forward_step_by_step_and_then_stays_closed() {
    let tmp = TempDir::new("office-ticket");
    let _eng = new_engine(&tmp, None, None);
    let db = database::open(tmp.path()).unwrap();
    let report = |kind, bed, body| tickets::Report { kind, bed, edition: "2".into(), engine: "model", body };
    assert!(tickets::create(&db, &report("draft", None, "血氧寫錯了一個數字"), Role::Incoming, "").is_err(), "稿件有錯要選床");
    assert!(tickets::create(&db, &report("draft", Some(CaseId::Eval01), "短"), Role::Incoming, "").is_err());
    assert!(tickets::create(&db, &report("nope", None, "血氧寫錯了一個數字"), Role::Incoming, "").is_err());
    let no = tickets::create(&db, &report("draft", Some(CaseId::Eval01), "血氧寫錯了一個數字"), Role::Incoming, "").unwrap();
    assert!(tickets::advance(&db, no, 1, "working", "已請交班者撤回", Role::Admin, "").is_err(), "舊畫面不能蓋掉新的");
    tickets::advance(&db, no, 0, "working", "已請交班者撤回", Role::Admin, "").unwrap();
    tickets::advance(&db, no, 1, "closed", "已重新發布並由接班者重讀", Role::Admin, "").unwrap();
    assert!(tickets::advance(&db, no, 2, "working", "再改一次看看", Role::Admin, "").is_err());
    let t = &tickets::list(&db).unwrap()[0];
    assert!(!t.open() && t.steps.len() == 2 && t.bed == "EVAL-01" && t.edition == "2");
}

#[test]
fn idle_sessions_end_but_active_ones_stay() {
    let tmp = TempDir::new("office-idle");
    let eng = new_engine(&tmp, None, None);
    let ck = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let now = ISO8601::now_ms();
    assert!(eng.cleanup_expired_sessions(now + 59 * 60_000).is_empty());
    assert_eq!(eng.handle(&mk_get("/overview", &ck, "")).status(), 200);
    assert_eq!(eng.cleanup_expired_sessions(now + 61 * 60_000).len(), 1);
    assert_eq!(rows(tmp.path(), "逾時自動登出").len(), 1);
    assert_eq!(eng.handle(&mk_get("/overview", &ck, "")).status(), 303);
}

fn page(eng: &handoff_core::engine::ServerEngine, url: &str, ck: &str) -> String {
    let r = eng.handle(&mk_get(url, ck, ""));
    assert_eq!(r.status(), 200, "{url}");
    String::from_utf8(r.body().to_vec()).unwrap()
}

/// 抽查結果要存得住。判定有錯的稿，沒撤回以前一直列在總覽。
#[test]
fn a_draft_review_is_kept_and_a_wrong_one_stays_on_the_to_do_list_until_recalled() {
    let tmp = TempDir::new("draft-review");
    let eng = new_engine(&tmp, None, None);
    let out = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let admin = login_cookie(&eng, Role::Admin, Portal::Back);
    common::drive_to_phase(&eng, CaseId::Eval01, handoff_core::Phase::Receive, &out, "", "");
    let p = database::publications(tmp.path(), None).unwrap().remove(0);
    let list = |only: bool| page(&eng, &format!("/admin/drafts?engine={}{}", p.run.engine, if only { "&review=none" } else { "" }), &admin);
    let row = format!("/admin/drafts?id={}", p.run.id);
    assert!(list(true).contains(&row) && list(false).contains("還沒複查"));

    // 表單會帶著打開頁面時看到的登錄時間，別的視窗先登錄過就不能直接蓋掉。
    let seen = || {
        let found = handoff_core::office::reviews::findings(&database::open(tmp.path()).unwrap()).unwrap();
        found.get(&(p.run.id.clone(), p.version)).map_or(String::new(), |r| handoff_core::engine::url_encode(&r.at))
    };
    let send = |result: &str, note: &str| {
        let body = format!("id={}&v={}&seen={}&result={result}&note={}", p.run.id, p.version, seen(), handoff_core::engine::url_encode(note));
        eng.handle(&common::mk_form("/admin/drafts", &admin, body.as_bytes()))
    };
    // 沒寫說明不能存，選好的判斷留在畫面上。
    let short = send("draft", "　");
    assert_eq!(short.status(), 422);
    assert!(String::from_utf8_lossy(short.body()).contains(r#"<option value="draft" selected>"#));
    assert_eq!(send("nonsense", "對照過來源").status(), 422);
    assert!(rows(tmp.path(), "登錄稿件複查").iter().all(|r| r.outcome == "failed"));

    assert_eq!(send("fine", "五欄都和來源相同").status(), 303);
    assert!(!list(true).contains(&row), "複查過的不再列為還沒複查");
    assert!(!page(&eng, "/admin/dashboard", &admin).contains("複查發現發布的稿有錯"));
    // 改判斷會蓋掉前一次，兩次都留在稽核紀錄，說明文字不抄過去。
    assert_eq!(send("wrong", "A 欄血氧抄錯").status(), 303);
    let done = |dir: &std::path::Path| rows(dir, "登錄稿件複查").into_iter().filter(|r| r.outcome == "ok").collect::<Vec<_>>();
    let log = done(tmp.path());
    assert_eq!(log.len(), 2);
    assert!(log.iter().all(|r| r.target == "EVAL-01" && !r.detail.contains("血氧")));
    assert!(page(&eng, "/admin/dashboard", &admin).contains("複查發現發布的稿有錯"));

    // 抽查和停版追查分開。之後停用這個版本，仍要重新逐份查。
    let db = database::open(tmp.path()).unwrap();
    let all = database::publications(tmp.path(), None).unwrap();
    if p.run.engine != "manual" {
        database::governance_event(&db, &p.run.engine, &p.run.model, &p.run.prompt, "paused", "測試", "ward.admin").unwrap();
        assert_eq!(handoff_core::office::reviews::waiting(&db, &all, &p.run.engine).unwrap(), 1);
    }
    let recall = common::post_action(&eng, &out, CaseId::Eval01, "recall", r#"{"text":"血氧抄錯，更正後重發"}"#);
    assert_eq!(recall.status(), 200, "{}", String::from_utf8_lossy(recall.body()));
    assert!(!page(&eng, "/admin/dashboard", &admin).contains("複查發現發布的稿有錯"), "撤回以後就不必再提醒");
    // 其他角色不能登錄。
    let body = format!("id={}&v={}&result=fine&note=測試說明", p.run.id, p.version);
    let watcher = login_cookie(&eng, Role::System, Portal::Back);
    assert_ne!(eng.handle(&common::mk_form("/admin/drafts", &watcher, body.as_bytes())).status(), 303);
    assert_eq!(done(tmp.path()).len(), 2);
}

/// 排序、合看兩類和「沒有成功」，查到的要和標題說的一樣。
#[test]
fn the_audit_log_sorts_by_column_and_each_view_shows_what_its_name_says() {
    let tmp = TempDir::new("audit-sort");
    new_engine(&tmp, None, None);
    let db = database::open(tmp.path()).unwrap();
    let put = |kind, action, actor, outcome| {
        audit::append(&db, &audit::Event { kind, action, actor, outcome, target: "t", ..Default::default() }).unwrap();
    };
    put("account", "停用帳號", Some(Role::Admin), "ok");
    put("config", "變更設定", Some(Role::Admin), "ok");
    put("signin", "登入失敗", None, "failed");
    put("signin", "登入被擋下", None, "denied");
    put("signin", "登入成功", Some(Role::Incoming), "ok");
    let find = |f: audit::Filter| audit::search(&db, &f, -1, 0).unwrap();
    let base = || audit::Filter { target: "t".into(), ..Default::default() };
    for (key, _, _) in audit::SORTS {
        let get = |up| find(audit::Filter { sort: key.into(), up, ..base() }).1;
        let pick = |r: &audit::Entry| match key { "who" => r.actor.clone(), "what" => r.action.clone(), "target" => r.target.clone(), "result" => r.outcome.clone(), _ => format!("{:09}", r.seq) };
        let (up, down): (Vec<_>, Vec<_>) = (get(true).iter().map(pick).collect(), get(false).iter().map(pick).collect());
        assert!(up.is_sorted(), "{key} {up:?}");
        assert!(down.iter().rev().is_sorted(), "{key} {down:?}");
        assert_eq!(up.len(), 5);
    }
    let both = find(audit::Filter { kind: "account,config".into(), ..base() });
    assert_eq!(both.0, 2, "帳號與設定要合在一起看");
    let failed = find(audit::Filter { kind: "signin".into(), outcome: audit::NOT_OK.into(), ..base() });
    assert_eq!((failed.0, failed.1.iter().any(|r| r.outcome == "ok")), (2, false));

    let eng = new_engine(&tmp, None, None);
    let admin = login_cookie(&eng, Role::Admin, Portal::Back);
    let changes = page(&eng, "/admin/audit?view=changes", &admin);
    assert!(changes.contains("停用帳號") && changes.contains("變更設定") && !changes.contains("登入失敗<"));
    let sorted = page(&eng, "/admin/audit?from=&sort=who&way=up", &admin);
    assert_eq!(sorted.matches("aria-sort=").count(), 1);
    assert!(sorted.contains(r#"aria-sort="ascending""#));
    // 匯出沿用同一組條件，不會少列。
    let csv = eng.handle(&mk_get("/admin/audit.csv?kind=account,config", &admin, ""));
    assert_eq!(String::from_utf8_lossy(csv.body()).lines().count(), 3);
}
