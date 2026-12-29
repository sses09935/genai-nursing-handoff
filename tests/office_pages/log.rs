//! 稽核紀錄、匯出及離線交班包。
use super::*;

#[test]
fn audit_finds_the_first_changed_missing_or_swapped_record() {
    let s = Site::new();
    s.answered();
    let intact = audit::verify(&s.db).unwrap();
    assert!(intact.total > 6 && intact.broken.is_none());
    for (sql,n) in [
        ("UPDATE audit SET target='合成更動' WHERE seq=4",4),
        ("DELETE FROM audit WHERE seq=5",5),
        ("UPDATE audit SET seq=-3 WHERE seq=3; UPDATE audit SET seq=3 WHERE seq=6; UPDATE audit SET seq=6 WHERE seq=-3",3),
        ("DELETE FROM audit WHERE seq=(SELECT max(seq) FROM audit)",intact.total),
    ] {
        let tx=s.db.unchecked_transaction().unwrap();
        tx.execute_batch(sql).unwrap();
        assert_eq!(audit::verify(&tx).unwrap().broken,Some(n),"{sql}");
        tx.rollback().unwrap();
        assert_eq!(audit::verify(&s.db).unwrap(),intact);
    }
}

// 直接比對完整 CSV 列，不能用 split(',') 或 lines() 誤拆引號中的逗號與換行。
#[test]
fn audit_csv_matches_visible_rows_quotes_and_neutralizes_excel_formulas() {
    let s = Site::new();
    s.answered();
    let special = "稽核範例,第一段\"測試\"\n第二段";
    for op in ["=", "+", "-", "@"] {
        s.save(
            Admin,
            "/admin/routine",
            &format!("job=audit&note={}", url_encode(&format!("{op}{special}"))),
        );
    }
    // 說明是管理者自己打的字。監看員看得到做過檢查，看不到寫了什麼，用搜尋也猜不出來。
    let seen = s.page(System, "/admin/audit?q=完成定期檢查");
    assert_eq!(section(&seen, "records").matches("scope=\"row\"").count(), 4);
    assert!(!seen.contains("稽核範例"));
    assert_eq!(s.page(System, "/admin/audit?q=稽核範例").matches("scope=\"row\"").count(), 0);
    assert!(!s.page(System, "/admin/audit.csv?from=").contains("稽核範例"));
    for role in [Admin] {
        let html = s.page(role, "/admin/audit?q=稽核範例");
        let table = section(&html, "records");
        let path = attr(&html, "href=\"/admin/audit.csv?").replace("&amp;", "&");
        let r = s.get(role, &format!("/admin/audit.csv?{path}"));
        status(&r, 200);
        assert!(r.header("Content-Type").unwrap().starts_with("text/csv"));
        assert!(r.body().starts_with(&[0xef, 0xbb, 0xbf]), "Excel 需要 UTF-8 BOM");
        let rows: Vec<_> = s
            .audit()
            .into_iter()
            .filter(|r| r.action == "完成定期檢查")
            .collect();
        assert_eq!(rows.len(), 4);
        assert_eq!(table.matches("scope=\"row\"").count(), 4);
        let mut expect =
            String::from("\u{feff}編號,時間（臺灣）,類別,動作,帳號,角色,對象,結果,說明,登入代號,雜湊\r\n");
        for ((entry, op), shown) in rows
            .iter()
            .zip(["@", "-", "+", "="])
            .zip(table.split("<tr>").skip(2))
        {
            let time = ISO8601::format_ms(ISO8601::parse_any_ms(&entry.at).unwrap() + 480 * MIN)[..19]
                .replace('T', " ");
            assert_eq!(entry.detail, format!("{op}{special}"));
            assert!(
                text(&r).contains(&format!("\"'{op}稽核範例,")),
                "公式開頭 {op} 缺少保護"
            );
            for value in [
                &time[..16],
                "系統",
                "完成定期檢查",
                "ward.admin",
                "教學管理者",
                "檢視稽核紀錄",
                "成功",
                &entry.session,
                &handoff_core::isbar::escape_html(&entry.detail),
            ] {
                assert!(shown.contains(value), "畫面缺少 {value}");
            }
            expect+=&format!("\"{}\",\"{time}\",\"系統\",\"完成定期檢查\",\"ward.admin\",\"教學管理者\",\"檢視稽核紀錄\",\"成功\",\"'{op}稽核範例,第一段\"\"測試\"\"\n第二段\",\"{}\",\"{}\"\r\n",entry.seq,entry.session,entry.hash);
        }
        assert_eq!(text(&r), expect);
        let all = s.page(role, "/admin/audit.csv?from=");
        assert!(all.contains("EVAL-01") && all.contains("回覆交班疑點"));
        no_clinical(&all, "/admin/audit.csv");
    }
}

#[test]
fn triage_csv_tracks_filtered_beds_counts_and_actions() {
    let s = Site::new();
    s.answered();
    s.publish(Eval02);
    s.accept(Eval02);
    for (filter, id, phase, question, task, receive) in [
        ("questions", "EVAL-01", "待承接", 1, 0, 1),
        ("tasks", "EVAL-02", "已承接", 0, 1, 0),
    ] {
        let html = s.page(Admin, &format!("/admin/triage?filter={filter}"));
        let list = section(&html, "beds");
        assert_eq!(list.matches("data-triage-case=").count(), 1);
        assert!(list.contains(&format!("data-triage-case=\"{id}\"")));
        let csv = s.page(Admin, &format!("/admin/triage.csv?filter={filter}"));
        assert!(csv.starts_with("\u{feff}狀態版號,案例代碼,流程階段,進行中,來源衝突,待校對,未解疑問數,承接後未結案數,待覆核,待承接,下一步\r\n"));
        assert_eq!(csv.lines().count(), 2);
        let row = csv.lines().nth(1).unwrap();
        let prefix = format!(
            "{},{id},{phase},1,0,0,{question},{task},0,{receive},",
            s.e.get_state_version()
        );
        let action = row
            .strip_prefix(&prefix)
            .unwrap_or_else(|| panic!("{row} 預期 {prefix}"));
        assert!(!action.is_empty() && list.contains(action));
        no_clinical(&csv, "/admin/triage.csv");
    }
}

#[test]
fn downtime_file_stands_alone_and_contains_only_published_material() {
    let s = Site::new();
    s.answered();
    s.publish(Eval02);
    s.accept(Eval02);
    s.publish(Eval03);
    s.apply(Outgoing, Eval03, "recall", json!({"text":"補核當班資料"}));
    s.prepare(Eval04);
    s.apply(
        Outgoing,
        Eval04,
        "edit",
        json!({"text":"未發布的測試草稿<script>測試</script>"}),
    );
    let r = s.get(Admin, "/admin/downtime.html");
    status(&r, 200);
    assert!(r.header("Content-Type").unwrap().starts_with("text/html"));
    assert!(r.header("Content-Disposition").unwrap().contains("attachment"));
    // 單獨存到空目錄，從檔案讀回。只允許靜態排版標籤，逐一排除資源引用與事件。
    let isolated = temp();
    let file = isolated.path().join("交班包.html");
    fs::write(&file, r.body()).unwrap();
    let html = fs::read_to_string(&file).unwrap();
    assert_eq!(html.matches("<section>").count(), 13);
    let lower = html.to_lowercase();
    for attr in [
        "src=",
        "href=",
        "url(",
        "@import",
        "javascript:",
        "http:",
        "https:",
        " onload",
        " onclick",
        " onerror",
        "http-equiv",
    ] {
        assert!(!lower.contains(attr), "停機包含 {attr}");
    }
    for tag in lower.split('<').skip(1) {
        let tag = tag.split('>').next().unwrap().trim_start_matches('/');
        let name = tag.split_whitespace().next().unwrap();
        assert!(
            matches!(
                name,
                "!doctype"
                    | "html"
                    | "head"
                    | "meta"
                    | "style"
                    | "title"
                    | "body"
                    | "time"
                    | "div"
                    | "section"
                    | "p"
                    | "h1"
                    | "h2"
                    | "h3"
                    | "b"
                    | "dl"
                    | "dt"
                    | "dd"
                    | "ol"
                    | "ul"
                    | "li"
                    | "br"
                    | "table"
                    | "tr"
                    | "th"
                    | "td"
            ),
            "出現 {name}"
        );
        assert!(
            !tag.split_whitespace().skip(1).any(|a| a.starts_with("on")),
            "{tag}"
        );
    }
    assert!(!html.contains("未發布的測試草稿"));
    assert!(html.contains(DRAFT));
    // 還沒解決的疑點要帶在那一床，停機時才知道要先當面查明什麼。
    let doubts: Vec<_> = html.split("<section>").filter(|s| s.contains(QUESTION) && s.contains(ANSWER)).collect();
    assert_eq!(doubts.len(), 1);
    assert!(doubts[0].contains("EVAL-01</h2>") && doubts[0].contains("還沒解決的疑點"));
    for id in CaseId::ALL {
        let c = s.case(id);
        let bed = html
            .split_once(&format!("　{}</h2>", id.as_str()))
            .unwrap()
            .1
            .split("</section>")
            .next()
            .unwrap();
        if let Some(v) = c.versions.last() {
            let parts = handoff_core::isbar::parse(&v.text).unwrap();
            assert_eq!(bed.matches("<dd>").count(), 5);
            for part in parts {
                let plain = handoff_core::clinical::plain(&part, &v.sources);
                assert!(
                    bed.contains(&format!("<dd>{}</dd>", handoff_core::isbar::escape_html(&plain))),
                    "{} 交班稿不符",
                    id.as_str()
                );
            }
            assert_eq!(bed.contains("class=\"warn\""), id == Eval03);
        } else {
            assert!(!bed.contains("<dd>"));
        }
        for t in c.tasks.iter() {
            assert_eq!(
                bed.contains(&format!("<li><b>{}</b>", t.title)),
                id == Eval02,
                "{id:?} 未結待辦不符"
            );
        }
    }
    let task = s.case(Eval02).tasks[0].clone();
    s.apply(
        Executor,
        Eval02,
        "complete",
        json!({"id":task.id,"result":"已由負責人查詢及登錄正式結果"}),
    );
    let latest = s.page(Admin, "/admin/downtime.html");
    assert!(!latest.contains(&format!("<li><b>{}</b>", task.title)));
}

#[test]
fn audit_survives_bed_clear_undo_and_restoring_a_full_backup() {
    let s = Site::new();
    s.answered();
    let original = s.audit();
    s.save(Admin, "/admin/reset", &s.reset());
    assert_eq!(s.case(BED).phase, Phase::Prepare);
    assert!(s.audit().ends_with(&original));
    let cleared = s.audit();
    s.save(Admin, "/admin/restore-reset", &s.restore());
    assert_eq!(s.case(BED).phase, Phase::Receive);
    assert!(s.audit().ends_with(&cleared));
    let kept = s.audit();
    let r = s.get(Admin, "/admin/backup.json?for=教學");
    status(&r, 200);
    let source = s.dir.path().join("完整備份.json");
    fs::write(&source, r.body()).unwrap();
    let target = s.dir.path().join("還原副本");
    handoff_core::backup::restore(&source, &target).unwrap();
    backups::mark_restored(&target, &source).unwrap();
    let db = database::open(&target).unwrap();
    let restored = audit::search(&db, &Default::default(), 1000, 0).unwrap().1;
    assert_eq!(restored[0].action, "由備份還原");
    assert_eq!(restored[1..], kept);
    assert_eq!(audit::verify(&db).unwrap().broken, None);
}

// 逐條對回 engine::dispatch_inner、ssr_post、office_routes::office_post 和 safety::change。
// 前後台各有表單與 JSON 登入、登出及床位操作。/api/check-draft、/audio-lab、
// /admin/speech 只產生回應。黃金測試雖不改床位，CHANGES 仍承諾記錄，併入核對。
fn last(s: &Site) -> i64 {
    s.count("SELECT coalesce(max(seq),0) FROM audit")
}
#[track_caller]
fn event(s: &Site, seq: i64, action: &str, success: bool) {
    let rows: Vec<_> = s.audit().into_iter().take_while(|r| r.seq > seq).collect();
    assert!(
        rows.iter()
            .any(|r| r.action.contains(action) && (r.outcome == "ok") == success),
        "{action} 成功={success}，第 {seq} 筆以後 {rows:?}"
    );
}

#[test]
fn audit_both_portals_form_and_json_login_failure_success_logout() {
    let s = Site::new();
    for r in [Outgoing, Admin] {
        for api in [true, false] {
            let portal = r.portal();
            let root = format!("{}{}", portal.path(), if api { "api/" } else { "" });
            for pass in ["wrong", portal.password()] {
                let expected = pass == portal.password();
                let at = last(&s);
                let reply = if api {
                    login(&s, r, pass)
                } else {
                    let data = format!("role={}&username={}&password={pass}", r.as_str(), r.username());
                    s.e.handle(&mk_form(&format!("{root}login"), "", data.as_bytes()))
                };
                if !expected {
                    assert!(reply.status() == 401 || (reply.status() == 303 && loc(&reply).contains("err=")));
                    event(&s, at, "登入失敗", false);
                    continue;
                }
                status(&reply, if api { 200 } else { 303 });
                let token = reply.header("Set-Cookie").unwrap().split(';').next().unwrap();
                event(&s, at, "登入成功", true);
                let at = last(&s);
                let path = format!("{root}logout");
                let out = if api {
                    s.e.handle(&mk_post(&path, token, b"{}"))
                } else {
                    s.e.handle(&mk_form(&path, token, b""))
                };
                status(&out, if api { 200 } else { 303 });
                event(&s, at, "登出", true);
                let log = s.audit();
                assert_eq!(log[0].session, log[1].session);
                assert_eq!(log[0].actor, r.username());
            }
        }
    }
}

#[test]
fn audit_office_changes_include_actor_and_actual_operation() {
    let s = Site::new();
    s.cookie(Admin);
    s.cookie(Outgoing);
    s.publish(BED);
    let save = |role, path: &str, body: &str, action: &str| {
        let seq = last(&s);
        s.save(role, path, body);
        event(&s, seq, action, true);
        assert_eq!(s.audit()[0].actor, role.username(), "{path}");
    };
    save(Outgoing, "/report", REPORT, "回報問題");
    save(Admin, "/admin/tickets", WORK, "處理問題回報");
    save(
        Admin,
        "/admin/tickets",
        "no=1&steps=1&state=closed&note=已回覆交班者",
        "結案問題回報",
    );
    save(Admin, "/admin/accounts", DISABLE, "停用帳號");
    save(
        Admin,
        "/admin/accounts",
        "op=enable&role=executor&why=重新進入教學",
        "恢復帳號",
    );
    save(Admin, "/admin/settings", "idle=15", "變更設定");
    save(Admin, "/admin/notices", NOTICE, "發布公告");
    save(Admin, "/admin/notices", "op=close&no=1", "撤下公告");
    save(
        Admin,
        "/admin/routine",
        "job=audit&note=值班主管已詳閱",
        "完成定期檢查",
    );
    save(Admin, "/admin/data", "op=backup", "建立備份");
    let name = s.copies().into_iter().find(|i| !i.auto).unwrap().name;
    save(
        Admin,
        "/admin/data",
        &format!("op=verify&name={}", url_encode(&name)),
        "試還原備份",
    );
    save(
        Admin,
        "/admin/governance",
        &format!("{PAUSE}&seq=0"),
        "變更起草版本",
    );
    save(Admin, "/admin/reviews", &s.review(0), "登錄停版追查");
    save(Admin, "/admin/reset", &s.reset(), "清除床位進度");
    save(Admin, "/admin/restore-reset", &s.restore(), "還原清除前進度");
    let at = last(&s);
    let res=s.post(Admin,"/admin/api/reset",json!({"mode":"handoff-and-timer","scope":"bed","id":"EVAL-01","revisions":{"EVAL-01":s.rev(BED)},"confirm":"EVAL-01"}));
    status(&res, 200);
    event(&s, at, "清除床位進度", true);
    assert_eq!(s.case(BED).phase, Phase::Prepare);
    assert!(audit::verify(&s.db).unwrap().broken.is_none());
}

#[test]
fn audit_forced_logouts_cover_single_role_single_session_and_all() {
    let s = Site::new();
    s.cookie(Admin);
    for (i, op) in ["sign-out", "end-session", "end-all"].iter().enumerate() {
        let role = FRONT[i];
        s.cookie(role);
        let login = s.audit().remove(0);
        let body = match *op {
            "sign-out" => format!("op={op}&role={}", role.as_str()),
            "end-session" => format!("op={op}&session={}", login.session),
            _ => format!("op={op}"),
        };
        let seq = last(&s);
        s.save(Admin, "/admin/accounts", &body);
        event(&s, seq, "由管理者登出", true);
        assert_eq!(s.audit()[0].session, login.session);
        status(&s.get(role, "/api/state"), 401);
        status(&s.get(Admin, "/admin/api/state"), 200);
    }
}

pub(super) fn value_form(s: &Site) -> String {
    let html = s.page(Admin, "/admin/safety/value");
    let options = html.split_once("<select name=\"series\"").unwrap().1;
    let value = options
        .split("<option value=\"")
        .nth(2)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    format!("revision=0&op=select&series={value}")
}

#[test]
fn audit_each_quality_form_and_evaluation_api() {
    let mut s = Site::new();
    s.cookie(Admin);
    let value = value_form(&s);
    for (path, body, action) in [
        ("/admin/kpi/EVAL-01", KPI, "儲存評分"),
        ("/admin/safety", RISK, "登錄風險或演練"),
        ("/admin/safety/human", HUMAN, "登錄風險或演練"),
        ("/admin/safety/drill", DRILL, "登錄風險或演練"),
        ("/admin/safety/value", &value, "登錄風險或演練"),
    ] {
        let at = last(&s);
        let before = s.state();
        s.save(Admin, path, body);
        assert_ne!(s.state(), before, "{path}");
        event(&s, at, action, true);
    }
    let at = last(&s);
    let res = s.post(
        Admin,
        "/admin/api/evaluations/EVAL-02",
        json!({"revision":0,"record":{"evaluator":"ev1"}}),
    );
    status(&res, 200);
    event(&s, at, "儲存評分", true);
    // 只驗證試跑路由和稽核，停用測試站的模型執行檔路徑。
    s.e.site_dir = s.dir.path().to_owned();
    let at = last(&s);
    let res = s.form(Admin, "/admin/golden/run", "case=G01&mode=sample&consent=yes");
    status(&res, 200);
    event(&s, at, "執行黃金測試", true);
}

pub(super) fn legacy(s: &Site) -> Value {
    let mut case: Value = serde_json::from_slice(&ServerEngine::view(&s.case(Demo01), Admin, None)).unwrap();
    case.as_object_mut().unwrap().retain(|_, v| !v.is_null());
    json!({"cases":{"DEMO-01":case}})
}

#[test]
fn audit_imports_by_form_and_json() {
    for api in [true, false] {
        let s = Site::new();
        s.cookie(Admin);
        let doc = legacy(&s);
        let seq = last(&s);
        if api {
            status(&s.post(Admin, "/admin/api/import", doc), 200);
        } else {
            s.save(
                Admin,
                "/admin/import",
                &format!("legacyJson={}", url_encode(&doc.to_string())),
            );
        }
        assert_eq!(s.rev(Demo01), 1);
        event(&s, seq, "匯入舊版進度", true);
    }
}

#[test]
fn audit_intake_and_both_case_action_interfaces() {
    let s = Site::new();
    let html = s.page(Outgoing, "/intake?bed=EVAL-03");
    let guard = attr(&html, "name=\"boot\" value=\"");
    let at = last(&s);
    let res = s.form(
        Outgoing,
        "/intake",
        &format!("bed=EVAL-03&revision=0&boot={guard}&action=start&mode=clean&consent=yes"),
    );
    status(&res, 303);
    assert!(s.case(Eval03).details.intake.is_some());
    event(&s, at, "確認模擬同意", true);
    s.cookie(Admin);
    for (id, api) in [(BED, true), (Eval02, false)] {
        let path = format!("/case/{}/action", id.as_str());
        let at = last(&s);
        if api {
            s.apply(Outgoing, id, "generate", json!({"confirmed":true}));
        } else {
            s.save(Outgoing, &path, "action=generate&revision=0&confirmed=true");
        }
        event(&s, at, "範本稿", true);
        let at = last(&s);
        status(&s.approve(id, ""), 422);
        event(&s, at, handoff_core::BLOCKED, false);
        s.check(id);
        let at = last(&s);
        status(&s.approve(id, ""), 200);
        event(&s, at, "H2 覆核並發布", true);
        let at = last(&s);
        if api {
            s.apply(Admin, id, "updateSource", json!({}));
        } else {
            s.save(
                Admin,
                &format!("/admin{path}"),
                &format!("action=updateSource&revision={}", s.rev(id)),
            );
        }
        event(&s, at, "新增來源", true);
    }
}

#[test]
fn edits_and_checks_are_recorded_once_per_bed_and_session() {
    let s = Site::new();
    s.prepare(BED);
    let count = || s.count("SELECT count(*) FROM audit WHERE action='修改草稿或勾選核對'");
    let edit = |bed| s.apply(Outgoing, bed, "edit", json!({"text":format!("{}\n{DRAFT}",s.case(bed).draft)}));
    edit(BED);
    assert_eq!(count(), 1);
    // 改稿和勾選很頻繁，同一次登入同一床十分鐘內只記一次。
    edit(BED);
    s.apply(Outgoing, BED, "check", json!({"key":ReviewKey::Medication.as_str(),"checked":true}));
    s.save(Outgoing, "/case/EVAL-01/action", &format!("action=checks&revision={}&check={}", s.rev(BED), ReviewKey::Allergy.as_str()));
    assert_eq!(s.case(BED).checks, vec![ReviewKey::Allergy]);
    assert_eq!(count(), 1);
    // 換一床就另外記。草稿內容不抄進稽核紀錄。
    s.prepare(Eval02);
    edit(Eval02);
    assert_eq!(count(), 2);
    assert!(s.audit().iter().all(|a| !a.detail.contains(DRAFT)));
}

// 先完成登入，再抓序號。否則測試自己的登入事件會把漏記的拒絕掩蓋掉。
fn rejected(s: &Site, paths: &[(&str, &str)]) {
    let mut failures = Vec::new();
    for &(path, body) in paths {
        let cookie = if path.starts_with("/admin/") {
            s.cookie(System)
        } else {
            s.cookie(Incoming)
        };
        let cookie = if path.ends_with("logout") && path.contains("/api/") || path == "/report" {
            ""
        } else {
            cookie
        };
        let mut req = if path.contains("/api/") {
            mk_post(path, cookie, body.as_bytes())
        } else {
            mk_form(path, cookie, body.as_bytes())
        };
        // 一般登出表單允許逾時後再送，改查同源檢查拒絕時是否留痕。
        if path.ends_with("/logout") && !path.contains("/api/") {
            req.origin = "";
        }
        let before = s.state();
        let at = last(s);
        let r = s.e.handle(&req);
        assert!(
            matches!(r.status(), 401 | 403) || (r.status() == 303 && loc(&r).contains("err=")),
            "{path} {}",
            summary(&r)
        );
        assert_eq!(s.state(), before, "被拒絕仍寫入 {path}");
        if !s
            .audit()
            .iter()
            .any(|a| a.seq > at && matches!(a.outcome.as_str(), "denied" | "failed"))
        {
            failures.push(path);
        }
    }
    assert!(failures.is_empty(), "拒絕後無稽核紀錄 {failures:?}");
}

#[test]
fn audit_denied_legacy_admin_routes() {
    let s = Site::new();
    rejected(
        &s,
        &[
            ("/admin/governance", PAUSE),
            ("/admin/kpi/EVAL-01", KPI),
            ("/admin/api/evaluations/EVAL-01", "{}"),
            ("/admin/safety", RISK),
            ("/admin/safety/human", HUMAN),
            ("/admin/safety/drill", DRILL),
            ("/admin/safety/value", "revision=0&op=select"),
            ("/admin/golden/run", "case=G01&mode=sample&consent=yes"),
            ("/admin/reset", "scope=EVAL-01"),
            ("/admin/api/reset", "{}"),
            ("/admin/restore-reset", "scope=EVAL-01"),
            ("/admin/import", "legacyJson=%7B%7D"),
        ],
    );
}

#[test]
fn audit_denied_new_office_routes() {
    let s = Site::new();
    rejected(
        &s,
        &[
            ("/admin/accounts", DISABLE),
            ("/admin/settings", "idle=15"),
            ("/admin/notices", NOTICE),
            ("/admin/routine", "job=audit&note=值班主管已詳閱"),
            ("/admin/data", "op=backup"),
            ("/admin/tickets", WORK),
            ("/admin/incidents", "op=create&kind=other&level=1&body=交班時漏了通知&action=已經補通知"),
            ("/admin/reviews", "engine=template&result=clear"),
        ],
    );
}

#[test]
fn audit_denied_actions_import_reading_and_logout() {
    let s = Site::new();
    rejected(
        &s,
        &[
            (
                "/api/action",
                r#"{"id":"EVAL-01","revision":0,"action":"manual","payload":{"confirmed":true}}"#,
            ),
            (
                "/admin/api/action",
                r#"{"id":"EVAL-01","revision":0,"action":"updateSource"}"#,
            ),
            (
                "/api/reading",
                r#"{"id":"EVAL-01","kind":"open","event":"read-id-1"}"#,
            ),
            ("/intake", "action=start&bed=EVAL-01"),
            ("/admin/api/import", "{}"),
            ("/logout", ""),
            ("/admin/logout", ""),
            ("/admin/api/logout", "{}"),
        ],
    );
}

#[test]
fn audit_denied_case_form_recognizes_error_redirects() {
    let s = Site::new();
    let mut missing = vec![];
    for (role, path, action) in [
        (Incoming, "/case/EVAL-01/action", "manual"),
        (System, "/admin/case/EVAL-01/action", "updateSource"),
    ] {
        s.cookie(role);
        let at = last(&s);
        let r = s.form(role, path, &format!("action={action}&revision=0&confirmed=true"));
        assert!(
            r.status() == 403 || (r.status() == 303 && loc(&r).contains("err=")),
            "{}",
            summary(&r)
        );
        assert_eq!(s.rev(BED), 0);
        if !s.audit().iter().any(|a| a.seq > at && a.outcome != "ok") {
            missing.push(path);
        }
    }
    assert!(missing.is_empty(), "權限不足退回表單卻無稽核 {missing:?}");
}

#[test]
fn audit_rejected_writes_from_authorized_sessions() {
    let s = Site::new();
    s.cookie(Outgoing);
    s.cookie(Admin);
    let mut missing = Vec::new();
    for (path, reason) in [
        ("/report", "kind=draft&body=未指定是哪一床"),
        ("/admin/accounts", "op=disable&role=admin&why=管理帳號不能停用"),
        ("/admin/settings", "idle=17"),
        ("/admin/notices", "op=publish&level=info&body=沒有提供標題"),
        ("/admin/tickets", "no=91&steps=0&state=working&note=已安排覆核"),
        (
            "/admin/reviews",
            "engine=template&run=missing&edition=9&result=clear&note=核對臨床來源",
        ),
        ("/admin/routine", "job=downtime&note=手動登錄測試"),
        ("/admin/data", "op=verify&name=missing.json"),
    ] {
        let at = last(&s);
        let r = s.form(if path == "/report" { Outgoing } else { Admin }, path, reason);
        assert!(
            (400..500).contains(&r.status()) || (r.status() == 303 && loc(&r).contains("err=")),
            "{path} {}",
            summary(&r)
        );
        if !s.audit().iter().any(|a| a.seq > at && a.outcome != "ok") {
            missing.push(path);
        }
    }
    assert!(missing.is_empty(), "表單內容被拒絕卻沒記稽核 {missing:?}");
}
