//! 設定以存檔後的工作站行為為準。
use super::*;

#[test]
fn idle_session_uses_saved_limit_without_sleep() {
    let s = Site::new();
    s.cookie(Outgoing);
    let after = |min| s.e.cleanup_expired_sessions(ISO8601::now_ms() + min * MIN);
    assert!(after(16).is_empty());
    s.config("idle", "15");
    assert!(after(14).is_empty());
    assert_eq!(after(16).len(), 2);
    assert_eq!(loc(&s.get(Outgoing, "/overview")), "/login");
    assert_eq!(
        s.count("SELECT count(*) FROM audit WHERE action='逾時自動登出'"),
        2
    );
}

#[test]
fn settings_page_and_demo_fill_follow_the_saved_choices() {
    let s = Site::new();
    assert_eq!(
        SPECS.map(|spec| spec.key),
        [
            "idle",
            "lock-fails",
            "lock-minutes",
            "show-demo",
            "model-scope",
            "accept-minutes",
            "backup-daily",
            "backup-keep",
            "front-open"
        ]
    );
    let settings = s.page(Admin, "/admin/settings");
    for spec in SPECS {
        assert!(settings.contains(&format!("name=\"{}\"", spec.key)));
    }
    for value in ["on", "off", "on"] {
        s.config("show-demo", value);
        for role in Role::ALL {
            let r = s.e.handle(&mk_get(
                &format!("{}login?role={}", role.portal().path(), role.as_str()),
                "",
                "",
            ));
            status(&r, 200);
            for key in ["data-fill-demo", "data-demo-pass", role.portal().password()] {
                assert_eq!(text(&r).contains(key), value == "on", "{role:?} {key}");
            }
        }
    }
}

#[test]
fn hiding_demo_credentials_also_hides_prefilled_username() {
    let s = Site::new();
    s.config("show-demo", "off");
    let mut shown = vec![];
    for role in Role::ALL {
        let r = s.e.handle(&mk_get(
            &format!("{}login?role={}", role.portal().path(), role.as_str()),
            "",
            "",
        ));
        if text(&r).contains(role.username()) {
            shown.push(role);
        }
    }
    assert!(shown.is_empty(), "關閉教學帳密後仍填入帳號 {shown:?}");
}

#[test]
fn lock_threshold_duration_manual_unlock_and_expiry() {
    let s = Site::new();
    let bad = |r| login(&s, r, "wrong").status();
    let good = |r| login(&s, r, Portal::Front.password()).status();
    assert_eq!([bad(Outgoing), bad(Outgoing), bad(Outgoing)], [401, 401, 401]);
    assert_eq!(good(Outgoing), 200);
    s.config("lock-fails", "3");
    assert_eq!([bad(Outgoing), bad(Outgoing), bad(Outgoing)], [401, 401, 429]);
    assert_eq!(good(Outgoing), 429);
    assert_eq!(good(Executor), 200);
    let last = accounts::recent_failures(&s.db, Outgoing, 3).unwrap()[0];
    let locked = |now| accounts::locked_until(&s.db, Outgoing, &Config::load(&s.db).unwrap(), now).unwrap();
    assert_eq!(locked(last + 15 * MIN - 1), Some(last + 15 * MIN));
    assert_eq!(locked(last + 15 * MIN), None);
    s.config("lock-minutes", "30");
    assert_eq!(locked(last + 15 * MIN), Some(last + 30 * MIN));
    assert_eq!(locked(last + 30 * MIN), None);
    status(&s.form(System, "/admin/accounts", "role=outgoing&op=unlock"), 403);
    assert_eq!(good(Outgoing), 429);
    s.save(Admin, "/admin/accounts", "role=outgoing&op=unlock");
    assert_eq!(good(Outgoing), 200);
    assert!(accounts::recent_failures(&s.db, Outgoing, 3).unwrap().is_empty());
    // 用有完整稽核鏈的歷史登入失敗重播到期，不需調整電腦時鐘。
    for (role, minutes) in [(Incoming, 29), (Executor, 31)] {
        let at = ISO8601::format_ms(ISO8601::now_ms() - minutes * MIN);
        for _ in 0..3 {
            audit::append_at(
                &s.db,
                &audit::Event {
                    kind: "signin",
                    action: accounts::REFUSED,
                    target: role.username(),
                    outcome: "failed",
                    ..Default::default()
                },
                &at,
            )
            .unwrap();
        }
    }
    assert_eq!(good(Incoming), 429);
    assert_eq!(good(Executor), 200);
}

#[test]
fn disabling_account_ends_all_its_sessions_except_admin_is_protected() {
    let s = Site::new();
    let other = login_cookie(&s.e, Executor, Portal::Front);
    s.cookie(Executor);
    s.cookie(Incoming);
    s.save(Admin, "/admin/accounts", DISABLE);
    for ck in [&other[..], s.cookie(Executor)] {
        status(&s.e.handle(&mk_get("/api/state", ck, "")), 401);
    }
    status(&s.get(Incoming, "/overview"), 200);
    status(&login(&s, Executor, Portal::Front.password()), 403);
    s.save(
        Admin,
        "/admin/accounts",
        "op=enable&role=executor&why=重新進入教學",
    );
    status(&login(&s, Executor, Portal::Front.password()), 200);
    status(&s.get(Executor, "/api/state"), 401);
    let no = s.form(Admin, "/admin/accounts", "op=disable&role=admin&why=教學輪班結束");
    assert!(loc(&no).contains("err=") || (400..500).contains(&no.status()));
    assert!(!accounts::find(&s.db, Admin).unwrap().disabled);
    status(&s.get(Admin, "/admin/settings"), 200);
    status(&login(&s, Admin, Portal::Back.password()), 200);
}

#[test]
fn front_pause_invalidates_all_three_cookies_only() {
    let s = Site::new();
    for role in Role::ALL {
        s.cookie(role);
    }
    s.config("front-open", "off");
    for role in FRONT {
        status(&s.get(role, "/api/state"), 401);
        let r = login(&s, role, Portal::Front.password());
        status(&r, 503);
        assert!(text(&r).contains("FRONT_CLOSED"));
    }
    for role in [Admin, System] {
        status(&s.get(role, "/admin/system"), 200);
        status(&login(&s, role, Portal::Back.password()), 200);
    }
    s.config("front-open", "on");
    for role in FRONT {
        status(&s.get(role, "/api/state"), 401);
        status(&login(&s, role, Portal::Front.password()), 200);
    }
}

#[test]
fn paused_login_page_shows_the_downtime_instruction() {
    let s = Site::new();
    s.config("front-open", "off");
    let r = s.e.handle(&mk_get("/login", "", ""));
    status(&r, 200);
    let login = text(&r)
        .split("<main ")
        .nth(1)
        .unwrap()
        .split("</main>")
        .next()
        .unwrap();
    assert!(
        login.contains("停機備援交班單") && login.contains("暫停"),
        "前台暫停，登入頁缺少停機指引"
    );
}

#[test]
fn model_scope_is_enforced_before_starting_the_round() {
    let mut s = Site::new();
    // 測 B 能否起草，指定不含模型執行檔的暫存目錄，以本站的人工備援完成請求。
    s.e.site_dir = s.dir.path().to_owned();
    let attempt = |id, allowed| {
        let rev = s.rev(id);
        let r = s.act(Outgoing, id, "model", json!({"confirmed":true}));
        if allowed {
            status(&r, 200);
            assert_eq!(s.rev(id), rev + 1);
            assert_eq!(s.case(id).details.round.engine, "model");
            assert_eq!(s.case(id).phase, Phase::Review);
        } else {
            status(&r, 409);
            assert!(text(&r).contains("MODEL_CLOSED"));
            assert_eq!(s.rev(id), rev);
        }
    };
    s.config("model-scope", "off");
    attempt(Demo01, false);
    attempt(Eval01, false);
    s.config("model-scope", "eval");
    attempt(Demo01, false);
    attempt(Eval01, true);
    s.config("model-scope", "all");
    attempt(Demo01, true);
}

#[test]
fn closed_model_scope_marks_button_unavailable() {
    let s = Site::new();
    s.config("model-scope", "eval");
    let html = s.page(Outgoing, "/case/DEMO-01");
    let button = html
        .split_once("data-act=\"model\"")
        .unwrap()
        .1
        .split('>')
        .next()
        .unwrap();
    assert!(button.contains("data-unavailable"), "一般練習床仍能選 B");
}

#[test]
fn acceptance_reminder_moves_without_actually_waiting() {
    let s = Site::new();
    s.publish(BED);
    // 只將暫存站台的發布時點移到 20 分鐘前，重新開站讓記憶體讀回同一版。
    let mut doc: Value =
        serde_json::from_slice(&database::snapshot(s.dir.path(), "station").unwrap().unwrap()).unwrap();
    doc["cases"]["EVAL-01"]["versions"][0]["at"] = json!(ISO8601::format_ms(ISO8601::now_ms() - 20 * MIN));
    let tx = s.db.unchecked_transaction().unwrap();
    database::save(&tx, "station", &serde_json::to_vec(&doc).unwrap()).unwrap();
    tx.commit().unwrap();
    s.e.init_store().unwrap();
    let reminder =
        || section(&s.page(Admin, "/admin/dashboard"), "todo").contains("href=\"/admin/case/EVAL-01\"");
    assert!(!reminder());
    s.config("accept-minutes", "15");
    assert!(reminder());
    s.config("accept-minutes", "0");
    assert!(!reminder());
    s.config("accept-minutes", "15");
    s.accept(BED);
    assert!(!reminder());
}

#[test]
fn daily_backup_skips_today_prunes_only_oldest_automatic_files() {
    let s = Site::new();
    let first = s.copies().remove(0);
    assert!(first.auto);
    s.save(Admin, "/admin/data", "op=backup");
    let dir = backups::folder(s.dir.path());
    let manual = s.copies().into_iter().find(|i| !i.auto).unwrap();
    // 把今天那份移成歷史資料，再補足八天，測真正的檔案刪除與保留順序。
    let old = |n| dir.join(format!("交班備份_200101{n:02}_000000_自動.json"));
    fs::rename(dir.join(&first.name), old(1)).unwrap();
    for n in 1..=8 {
        if n > 1 {
            fs::copy(old(1), old(n)).unwrap();
        }
        // 工作站自己存的備份都有登記，沒有登記的檔案不會列入自動清理。
        let note = backups::Note { at: format!("2001-01-{n:02}T00:00:00.000Z"), seq: 0, ..first.note.clone() };
        let key = format!("office/backup/{}", old(n).file_name().unwrap().to_string_lossy());
        database::save_setting(&s.db, &key, &serde_json::to_string(&note).unwrap()).unwrap();
    }
    s.config("backup-keep", "7");
    s.config("backup-daily", "off");
    s.e.daily_backup();
    assert_eq!(s.copies().len(), 9);
    assert!(old(1).exists());
    s.config("backup-daily", "on");
    s.e.daily_backup();
    let after = s.copies();
    assert_eq!(after.iter().filter(|i| i.auto).count(), 7);
    for n in 1..=8 {
        assert_eq!(old(n).is_file(), n >= 3);
    }
    assert!(after.contains(&manual));
    assert!(after.iter().any(|f| f.auto && !f.note.sha.is_empty()));
    s.e.daily_backup();
    assert_eq!(s.copies(), after);
    assert_eq!(
        s.count("SELECT count(*) FROM audit WHERE action='刪除過期備份'"),
        2
    );
}

#[test]
fn notices_escape_both_fields_and_hide_expired_or_closed_items() {
    let s = Site::new();
    let title = "<script>標題測試</script>";
    let body = "<script>內文測試</script>";
    s.save(
        Admin,
        "/admin/notices",
        &format!(
            "op=publish&level=warn&title={}&body={}&date=2099-01-01&time=08:00",
            url_encode(title),
            url_encode(body)
        ),
    );
    s.save(Admin, "/admin/notices", NOTICE);
    let verify = |live: bool| {
        for role in FRONT {
            let html = s.page(role, "/overview");
            assert!(!html.contains(title) && !html.contains(body));
            for marker in [
                "&lt;script&gt;標題測試&lt;/script&gt;",
                "&lt;script&gt;內文測試&lt;/script&gt;",
                "請先保存草稿",
            ] {
                assert_eq!(html.contains(marker), live, "{role:?} {marker}");
            }
            assert_eq!(
                html.matches("class=\"o-banner\"").count(),
                if live { 2 } else { 0 }
            );
        }
    };
    verify(true);
    s.db.execute(
        "UPDATE notices SET until=? WHERE no=1",
        [ISO8601::format_ms(ISO8601::now_ms() - MIN)],
    )
    .unwrap();
    s.save(Admin, "/admin/notices", "op=close&no=2");
    verify(false);
    let list = notices::list(&s.db).unwrap();
    assert_eq!(list.len(), 2);
    assert!(!list[0].closed_at.is_empty() && list[1].closed_at.is_empty());
    let history = s.page(Admin, "/admin/notices");
    assert!(history.contains("&lt;script&gt;標題測試") && !history.contains(title));
}

#[test]
fn ticket_three_reporters_and_stale_second_window() {
    let s = Site::new();
    s.publish(BED);
    for (i, r) in FRONT.into_iter().enumerate() {
        let html = s.page(r, "/report?bed=EVAL-01");
        assert!(html.contains("value=\"EVAL-01\" selected"));
        s.save(r, "/report", &format!("{REPORT}第{i}筆"));
        let list = tickets::list(&s.db).unwrap();
        let t = &list[0];
        assert_eq!(t.actor, r.username());
        assert_eq!(
            (&t.bed[..], &t.edition[..], &t.engine[..], &t.state[..]),
            ("EVAL-01", "1", "template", "new")
        );
        assert_eq!(s.page(r, "/report").matches("請核對交班內容的版本").count(), 1);
        status(&s.get(r, "/report?bed=BAD-CODE"), 200);
        let bad = s.form(r, "/report", "kind=draft&bed=BAD-CODE&body=請協助找出正確床號");
        status(&bad, 400);
        assert!(text(&bad).contains("沒有這一床") && text(&bad).contains("請協助找出正確床號"), "打好的說明要留著");
        assert_eq!(tickets::list(&s.db).unwrap(), list);
    }
    let other = login_cookie(&s.e, Admin, Portal::Back);
    for token in [s.cookie(Admin), &other] {
        let html = s.e.handle(&mk_get("/admin/tickets", token, ""));
        let ticket = text(&html)
            .split_once("data-ticket=\"1\"")
            .unwrap()
            .1
            .split("</form>")
            .next()
            .unwrap();
        assert_eq!(attr(ticket, "name=\"steps\" value=\""), "0");
    }
    s.save(Admin, "/admin/tickets", WORK);
    let before = tickets::list(&s.db).unwrap();
    let late = s.e.handle(&mk_form(
        "/admin/tickets",
        &other,
        b"no=1&steps=0&state=closed&note=stale",
    ));
    let explanation = if late.status() == 303 {
        assert!(
            loc(&late).contains("err="),
            "第二個視窗送出舊步數，伺服器卻回報成功"
        );
        s.page(Admin, loc(&late).split('#').next().unwrap())
    } else {
        status(&late, 409);
        text(&late).to_owned()
    };
    assert!(explanation.contains("role=\"alert\"") && explanation.contains("更新過"));
    assert_eq!(tickets::list(&s.db).unwrap(), before);
    s.save(
        Admin,
        "/admin/tickets",
        "no=1&steps=1&state=closed&note=已聯絡值班主管",
    );
    let final_list = tickets::list(&s.db).unwrap();
    let last = final_list.last().unwrap();
    assert_eq!(
        last.steps.iter().map(|p| p.state.as_str()).collect::<Vec<_>>(),
        ["working", "closed"]
    );
    assert_eq!(last.state, "closed");
    assert!(!s.page(Admin, "/admin/tickets").contains("data-ticket=\"1\""));
    assert!(s
        .page(Admin, "/admin/tickets?closed=1")
        .contains("data-ticket=\"1\""));
    assert!(s.page(Outgoing, "/report").contains("已聯絡值班主管"));
    assert!(!s.page(Incoming, "/report").contains("已聯絡值班主管"));
}

#[test]
fn routine_uses_only_completed_jobs_and_tracks_due_dates() {
    let s = Site::new();
    let rows = || s.page(Admin, "/admin/routine");
    let before = rows();
    assert_eq!(section(&before, "jobs").matches("還沒做過").count(), 6);
    for path in [
        "/admin/audit",
        "/admin/accounts",
        "/admin/safety/drill",
        "/admin/safety/checks",
    ] {
        s.page(Admin, path);
    }
    let auto = "試還原備份";
    audit::append(
        &s.db,
        &audit::Event {
            kind: "data",
            action: auto,
            outcome: "failed",
            ..Default::default()
        },
    )
    .unwrap();
    assert!(routine::all(&s.db)
        .unwrap()
        .iter()
        .all(|(_, st)| st.at_ms.is_none()));
    let name = url_encode(&s.copies()[0].name);
    s.save(Admin, "/admin/data", &format!("op=verify&name={name}"));
    assert_eq!(s.copies()[0].note.result, "ok");
    s.page(Admin, "/admin/downtime.html");
    for (job, st) in routine::all(&s.db).unwrap() {
        let auto = matches!(job.key, "restore" | "downtime");
        assert_eq!(st.at_ms.is_some(), auto, "{}", job.key);
        let body = format!("job={}&note=完成本次例行查核", job.key);
        if auto {
            let r = s.form(Admin, "/admin/routine", &body);
            assert!(!ok(&r));
            assert_eq!(routine::status(&s.db, job).unwrap(), st);
        } else {
            s.save(Admin, "/admin/routine", &body);
            assert_eq!(routine::status(&s.db, job).unwrap().note, "完成本次例行查核");
        }
    }
    assert_eq!(section(&rows(), "jobs").matches("data-s=\"ok\"").count(), 6);
    // 使用和工作站相同的稽核寫入方式補入指定時點，鎖定到期前後的兩種畫面。
    let job = &routine::JOBS[0];
    for (age, level, label) in [(job.days - 2, "warn", "快到期"), (job.days + 1, "down", "過期了")] {
        let at = ISO8601::format_ms(ISO8601::now_ms() - age * DAY);
        audit::append_at(
            &s.db,
            &audit::Event {
                kind: "system",
                action: "完成定期檢查",
                target: job.name,
                actor: Some(Admin),
                ..Default::default()
            },
            &at,
        )
        .unwrap();
        let html = rows();
        let row = html
            .split_once(job.name)
            .unwrap()
            .1
            .split("</tr>")
            .next()
            .unwrap();
        assert!(
            row.contains(&format!("data-s=\"{level}\"")) && row.contains(label),
            "{label}"
        );
        assert_eq!(
            routine::status(&s.db, job).unwrap().late(job, ISO8601::now_ms()),
            age > job.days
        );
        assert_eq!(
            section(&s.page(Admin, "/admin/dashboard"), "todo").contains("/admin/routine"),
            age > job.days
        );
    }
    assert!(audit::verify(&s.db).unwrap().broken.is_none());
}

#[test]
fn search_scopes_beds_pages_log_and_literal_special_characters() {
    let s = Site::new();
    let search = |q: &str| s.page(Admin, &format!("/admin/find?q={}", url_encode(q)));
    for (q, path) in [
        ("帳號與登入", "/admin/accounts"),
        ("事故登錄", "/admin/incidents"),
        ("停機補登", "/admin/incidents"),
        ("11床", "/admin/case/EVAL-01"),
        ("01", "/admin/case/DEMO-01"),
        ("eval-02", "/admin/case/EVAL-02"),
        ("連續打錯", "/admin/settings#lock-fails"),
    ] {
        let html = search(q);
        assert!(
            section(&html, "places").contains(&format!("href=\"{path}\"")),
            "{q} {path}"
        );
    }
    let html = search("不存在的範例文字");
    for id in ["entries", "places"] {
        assert!(section(&html, id).contains("o-empty"));
    }
    s.save(Admin, "/admin/routine", "job=audit&note=稽核樣本%25%5F%27結束");
    for q in ["稽核樣本", "%", "_", "'"] {
        let html = search(q);
        let found = section(&html, "entries");
        // 自動備份的檔名也有底線，用逐字篩選做對照，不能把它當成萬用字元。
        let expected = s
            .audit()
            .iter()
            .filter(|e| {
                [&e.action, &e.detail, &e.actor, &e.target, &e.session]
                    .iter()
                    .any(|v| v.contains(q))
            })
            .count();
        assert!(found.contains("稽核樣本"));
        assert_eq!(found.matches("scope=\"row\"").count(), expected, "{q} 逐字查詢");
    }
    let html = search("<script>搜尋測試</script>");
    assert!(html.contains("&lt;script&gt;搜尋測試") && !html.contains("<script>搜尋測試"));
    let long = search(&"查".repeat(5000));
    assert!(long.contains(&"查".repeat(48)) && !long.contains(&"查".repeat(49)));
}
