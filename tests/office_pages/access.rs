//! 核對選單、角色權限和舊連結。
use super::*;

#[test]
fn rights_are_rendered_in_the_declared_order() {
    let s = Site::new();
    let html = s.page(Admin, "/admin/accounts?tab=roles");
    let matrix = section(&html, "roles");
    assert_eq!(RIGHTS.len(), 18);
    assert_eq!(Role::ALL, [Outgoing, Incoming, Executor, Admin, System]);
    // 即使某格因程式錯誤暫時略過，改動表上的授權人數仍要通知維護者。
    assert_eq!(
        RIGHTS.map(|(_, _, cells)| cells.iter().filter(|v| **v == "可以").count()),
        [1, 1, 1, 1, 1, 3, 1, 3, 1, 2, 2, 1, 1, 1, 1, 1, 5, 1]
    );
    assert_eq!(matrix.matches("scope=\"row\"").count(), 18);
    for ((group, action, cells), row) in RIGHTS.iter().zip(matrix.split("<tr>").skip(2)) {
        assert!(row.contains(action) && row.contains(group));
        assert_eq!(row.matches("<td ").count(), 5);
        for (v, cell) in cells.iter().zip(row.split("<td ").skip(1)) {
            assert!(cell.contains(if v.is_empty() { ">不行<" } else { ">可以<" }));
        }
    }
}

// 固定欄序與說明。先送不應通過的角色，再送獲准角色，確保當下的版本和階段都有效。
fn allowed(i: usize, r: Role) -> bool {
    const LABELS: [&str; 18] = [
        "核對來源、起草、改稿、發布、撤回",
        "閱讀、提問、承接、退回",
        "回覆疑點",
        "更新與結案待辦",
        "確認跨班接手",
        "查看交班稿與來源",
        "載入補充來源、覆核重大疑點",
        "回報問題",
        "處理回報",
        "看總覽與系統狀態",
        "看稽核紀錄並匯出",
        "停用、回測、恢復起草版本",
        "管理帳號與登入",
        "變更設定、發布公告",
        "備份、匯出、清除、還原",
        "評分、風險登錄與演練",
        "看流程與職責",
        "登錄事故、核對補登、結案與檢視改善",
    ];
    assert_eq!(RIGHTS[i].1, LABELS[i]);
    match RIGHTS[i].2[r.idx()] {
        "可以" => true,
        "" => false,
        v => panic!("權限表不明標記 {v}"),
    }
}
fn matrix(s: &Site, i: usize, action: &str, request: impl Fn(Role) -> HttpResponse) {
    let mut order = Role::ALL;
    order.sort_by_key(|&r| allowed(i, r));
    for role in order {
        let permit = allowed(i, role);
        s.cookie(role);
        let before = s.state();
        let r = request(role);
        let changed = before != s.state();
        let accepted = ok(&r);
        assert!(
            if permit {
                accepted && changed
            } else {
                matches!(r.status(), 401 | 403) && !changed
            },
            "RIGHTS 第 {} 列 {role:?} {action} 應允許={permit} 實際寫入={changed} {}",
            i + 1,
            summary(&r)
        );
    }
}

#[test]
fn rights_one_bed_from_source_check_to_closed_task() {
    let s = Site::new();
    let act =
        |row, action: &str, payload: Value| matrix(&s, row, action, |r| s.act(r, BED, action, payload.clone()));
    act(0, "generate", json!({"confirmed":true}));
    let original = s.case(BED).draft;
    assert!(original.contains(SOURCE));
    let revised = original.replace("病人希望查詢結果後", "病人盼查詢結果後");
    act(0, "edit", json!({"text":revised}));
    assert_eq!(s.case(BED).draft, revised);
    let publish = |note: &str| {
        for k in ReviewKey::ALL {
            act(0, "check", json!({"key":k.as_str(),"checked":true}));
        }
        act(0, "approve", json!({"staffId":"RN-D01","reviewNote":note}));
        assert_eq!(s.case(BED).phase, Phase::Receive);
    };
    publish("F02 交班者向本人詢問語言偏好");
    act(0, "recall", json!({"text":"重新查對病人意願"}));
    assert_eq!(s.case(BED).phase, Phase::Review);
    // JSON 改稿會先走快速路徑，另用一般表單走 exec_action，兩處都必須檢查角色。
    let body = format!(
        "action=edit&revision={}&draft={}",
        s.rev(BED),
        url_encode(&original)
    );
    for role in [Incoming, Executor, Admin, System, Outgoing] {
        let path = format!("{}case/EVAL-01/action", role.portal().path());
        let before = s.state();
        let r = s.form(role, &path, &body);
        let changed = before != s.state();
        if allowed(0, role) {
            assert!(ok(&r) && changed);
            assert_eq!(s.case(BED).draft, original);
        } else {
            assert!(
                !changed && (r.status() == 403 || r.status() == 303 && loc(&r).contains("err=")),
                "表單改稿越權 {role:?}，HTTP {}，實際寫入={changed}",
                r.status()
            );
        }
    }
    publish("");
    act(1, "read", json!({}));
    act(1, "revise", json!({"text":"請再查對交辦時間"}));
    assert_eq!(s.case(BED).phase, Phase::Review);
    publish("保留 已和小夜班確認待辦交接時間");
    assert_eq!(s.case(BED).versions.len(), 3);
    act(1, "read", json!({}));
    act(1, "ask", json!({"text":QUESTION,"key":"R"}));
    let q = "EVAL-01-Q1";
    assert_eq!(s.case(BED).questions[0].text, QUESTION);
    act(2, "answer", json!({"id":q,"text":ANSWER}));
    assert_eq!(s.case(BED).questions[0].answer, ANSWER);
    act(1, "read", json!({}));
    act(
        1,
        "questionDecision",
        json!({"id":q,"key":"escalate","text":"交接安排尚需主管查明"}),
    );
    act(
        6,
        "questionRelease",
        json!({"id":q,"text":"已向責任護理師核實交班安排"}),
    );
    act(1, "read", json!({}));
    act(
        1,
        "questionDecision",
        json!({"id":q,"key":"confirm","text":"已向值班主管詢問追蹤責任"}),
    );
    act(1, "accept", json!({"staffId":"RN-E01"}));
    assert_eq!(s.case(BED).phase, Phase::Tasks);
    let t = "EVAL-01-T1";
    act(
        3,
        "track",
        json!({"id":t,"key":"transfer","result":"等待報告回傳","shift":"大夜班","backupShift":"白班","dueDate":"2099-02-01","due":"01:00"}),
    );
    act(
        4,
        "receiveTask",
        json!({"id":t,"key":"received","result":"已接手查詢正式報告"}),
    );
    let c = s.case(BED);
    assert_eq!(
        handoff_core::clinical::task_owner(&c, &c.tasks[0]),
        "大夜班責任護理師"
    );
    act(
        3,
        "complete",
        json!({"id":t,"result":"已向放射科核對正式報告並完成登錄"}),
    );
    assert!(s.case(BED).tasks[0].done);
    assert_eq!(s.case(BED).phase, Phase::Done);
    act(6, "updateSource", json!({}));
    assert!(s.case(BED).updated);
    assert_eq!(s.case(BED).phase, Phase::Review);
}

fn clinical_read(s: &Site, role: Role) {
    let url = format!("{}case/EVAL-01", role.portal().path());
    let r = s.get(role, &url);
    if allowed(5, role) {
        status(&r, 200);
        let html = text(&r);
        assert!(
            html.contains("data-published-sources=\"1\"")
                && html.contains("id=\"handoff-sources\"")
                && html.contains(SOURCE),
            "RIGHTS 第 6 列 {role:?} HTTP 200，但未同時顯示已發布交班稿和來源"
        );
    } else {
        status(&r, 403);
        no_clinical(text(&r), &url);
    }
}

#[test]
fn rights_clinical_views_after_acceptance() {
    let s = Site::new();
    s.publish(BED);
    s.accept(BED);
    for r in [Outgoing, Incoming, Admin, System] {
        clinical_read(&s, r);
    }
    // 執行者打得開這一床，但只看得到自己的待辦。
    assert!(!allowed(5, Executor));
    let html = s.page(Executor, "/case/EVAL-01");
    assert!(html.contains("EVAL-01-T1"));
    assert!(!html.contains("id=\"handoff-sources\"") && !html.contains("data-published-sources=") && !html.contains(SOURCE));
}

#[test]
fn rights_reports_and_administration_write_real_records() {
    let s = Site::new();
    let submit = |row, path: &str, body: &str| matrix(&s, row, path, |r| s.form(r, path, body));
    submit(7, "/report", REPORT);
    assert_eq!(tickets::list(&s.db).unwrap().len(), 3);
    submit(8, "/admin/tickets", WORK);
    submit(17, "/admin/incidents", "op=create&kind=other&level=1&body=交班時漏了通知&action=已經補通知");
    assert_eq!(s.count("SELECT count(*) FROM incidents"), 1);
    assert_eq!(tickets::list(&s.db).unwrap()[2].state, "working");
    for (form, state) in [(PAUSE, "paused"), (RETEST, "tested"), (RESUME, "active")] {
        submit(11, "/admin/governance", &format!("{form}&seq={}", s.policy().0));
        assert_eq!(s.policy().1, state);
    }
    submit(13, "/admin/settings", "idle=30");
    assert_eq!(Config::load(&s.db).unwrap().idle_ms(), 30 * MIN);
    submit(13, "/admin/notices", NOTICE);
    assert_eq!(notices::list(&s.db).unwrap()[0].title, "系統提醒");
    submit(15, "/admin/kpi/EVAL-01", KPI);
    assert_eq!(s.count("SELECT COUNT(*) FROM ratings WHERE case_id='EVAL-01'"), 1);
    for (path, form) in [("/admin/safety", RISK), ("/admin/safety/drill", DRILL)] {
        submit(15, path, form);
        assert!(database::setting(&s.db, &format!("workshop.v1{}", &path[6..]))
            .unwrap()
            .is_some());
    }
    s.publish(BED);
    submit(14, "/admin/data", "op=backup");
    assert!(s.copies().iter().any(|f| !f.auto));
    submit(14, "/admin/reset", &s.reset());
    assert_eq!(s.case(BED).phase, Phase::Prepare);
    submit(14, "/admin/restore-reset", &s.restore());
    assert_eq!(s.case(BED).phase, Phase::Receive);
    submit(12, "/admin/accounts", DISABLE);
    assert!(accounts::find(&s.db, Executor).unwrap().disabled);
    assert_eq!(loc(&s.get(Executor, "/overview")), "/login");
}

#[test]
fn rights_read_and_download_by_role() {
    let s = Site::new();
    s.answered();
    for (row, path, needle) in [
        (9, "/admin/dashboard", "id=\"progress\""),
        (9, "/admin/system", "id=\"checks\""),
        (10, "/admin/audit", "id=\"records\""),
        (10, "/admin/audit.csv", "\u{feff}編號,"),
        (14, "/admin/backup.json", "\"tables\""),
        (16, "/flow", "data-flow-stage="),
        (17, "/admin/incidents", "id=\"incidents\""),
    ] {
        for r in Role::ALL {
            let path = if row == 16 && r.portal() == Portal::Back {
                "/admin/flow"
            } else {
                path
            };
            let before = s.state();
            let res = s.get(r, path);
            assert_eq!(before, s.state(), "{r:?} {path} 查閱改變了業務資料");
            if allowed(row, r) {
                status(&res, 200);
                assert!(text(&res).contains(needle), "{r:?} {path} 缺少 {needle}");
                if path.ends_with("json") {
                    assert!(text(&res).contains(DRAFT));
                }
                if r == System {
                    no_clinical(text(&res), path);
                }
            } else {
                assert!(
                    matches!(res.status(), 401 | 403) || res.status() == 303 && loc(&res) == "/admin/login",
                    "{r:?} {path} {}",
                    summary(&res)
                );
                no_clinical(text(&res), path);
            }
        }
    }
}

// MENU 沒有公開。讀宣告裡的網址與 open，並對照實際兩份導覽，避免漏測未顯示的項目。
fn menu() -> Vec<(&'static str, &'static str, bool)> {
    let raw = include_str!("../../src/render/office.rs")
        .split_once("const MENU:")
        .unwrap()
        .1
        .split_once("\n];")
        .unwrap()
        .0;
    let rows = raw
        .split("item(")
        .skip(1)
        .map(|row| {
            let args = row.split_once(')').unwrap().0;
            let mut fields = args.split('"');
            let id = fields.nth(1).unwrap();
            let path = fields.nth(1).unwrap();
            let open = args.rsplit_once(',').unwrap().1.trim().parse().unwrap();
            (id, path, open)
        })
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 23);
    rows
}
fn pages(s: &Site) -> Vec<(String, bool)> {
    let mut items = menu()
        .into_iter()
        .map(|(_, url, open)| (url.to_string(), open))
        .collect::<Vec<_>>();
    items.extend([
        ("/admin/find".into(), false),
        ("/admin/find?q=EVAL-01".into(), false),
        ("/admin/audit.csv".into(), true),
        ("/admin/downtime.html".into(), false),
        ("/admin/backup.json".into(), false),
        (
            format!("/admin/data/backup.json?name={}", url_encode(&s.copies()[0].name)),
            false,
        ),
    ]);
    items
}

#[test]
fn menu_front_roles_refused_and_monitor_sees_no_clinical_text() {
    let s = Site::new();
    s.answered();
    for r in [Admin, System] {
        let home = s.page(r, "/admin/dashboard");
        let nav = home
            .split_once("<nav class=\"o-nav\"")
            .unwrap()
            .1
            .split("</nav>")
            .next()
            .unwrap();
        for (id, path, open) in menu() {
            assert_eq!(
                nav.contains(&format!("data-nav=\"{id}\" href=\"{path}\"")),
                r == Admin || open,
                "{r:?} {path}"
            );
        }
    }
    for (url, open) in pages(&s) {
        for role in Role::ALL {
            let r = s.get(role, &url);
            if role != Admin {
                no_clinical(text(&r), &url);
            }
            match role {
                Admin | System if role == Admin || open => {
                    assert_eq!(r.status(), 200, "{role:?} {url} {}", summary(&r));
                    if url.contains(".csv") || url.contains(".json") || url.contains(".html") {
                        assert!(
                            r.header("Content-Disposition")
                                .is_some_and(|v| v.contains("attachment")),
                            "{url}"
                        );
                        if url.contains(".json") {
                            assert!(serde_json::from_slice::<Value>(r.body()).unwrap()["tables"].is_object());
                        }
                    } else {
                        assert!(
                            text(&r).contains(&format!("data-role=\"{}\"", role.as_str())),
                            "{role:?} {url}"
                        );
                        assert!(text(&r).contains("id=\"main\""), "{url}");
                    }
                }
                System => assert_eq!(r.status(), 403, "監看員 {url}"),
                _ => assert!(
                    matches!(r.status(), 401 | 403) || r.status() == 303 && loc(&r) == "/admin/login",
                    "{role:?} {url} {}",
                    summary(&r)
                ),
            }
        }
    }
    no_clinical(&s.page(System, "/admin/api/state"), "/admin/api/state");
}

fn guest(s: &Site, urls: impl Iterator<Item = String>) {
    let mut failures = Vec::new();
    for url in urls {
        let r = s.e.handle(&mk_get(&url, "", ""));
        if r.status() != 303 || loc(&r) != "/admin/login" {
            failures.push((url, r.status(), loc(&r).to_owned()));
        }
    }
    assert!(failures.is_empty(), "未帶回登入頁 {failures:?}");
    let r = s.e.handle(&mk_get("/admin/login", "", ""));
    assert!(text(&r).contains("data-role-login"));
}
const SPECIAL: [&str; 3] = ["/admin/triage", "/admin/golden", "/admin/backup.json"];

#[test]
fn anonymous_office_visits_redirect_to_login() {
    let s = Site::new();
    guest(
        &s,
        pages(&s)
            .into_iter()
            .map(|p| p.0)
            .filter(|url| !SPECIAL.contains(&url.as_str())),
    );
}

#[test]
fn anonymous_legacy_pages_redirect_to_login() {
    let s = Site::new();
    guest(&s, SPECIAL.into_iter().map(str::to_owned));
}

#[test]
fn old_previews_keep_the_query_and_reach_real_reset_and_restore_forms() {
    let s = Site::new();
    s.publish(BED);
    let root = s.get(Admin, "/admin");
    assert_eq!(loc(&root), "./admin/");
    for path in ["/admin/", "/admin/index.html", "/admin/dashboard"] {
        assert!(s.page(Admin, path).contains("id=\"todo\""));
    }
    let preview = |q: &str, anchor: &str, expected: &str| {
        let r = s.get(Admin, &format!("/admin/dashboard?{q}"));
        status(&r, 303);
        assert_eq!(loc(&r), format!("/admin/data?{q}#{anchor}"));
        let html = s.page(Admin, loc(&r).split('#').next().unwrap());
        assert!(
            section(&html, anchor).contains(expected),
            "{anchor} 找不到 {expected}"
        );
    };
    preview(
        "previewScope=EVAL-01&previewMode=handoff-and-timer",
        "reset",
        "data-reset-expected=\"EVAL-01\"",
    );
    assert!(s
        .save(Admin, "/admin/reset", &s.reset())
        .starts_with("/admin/data?msg="));
    let list = s.page(Admin, "/admin/data");
    let token = attr(&list, "restorePreview=").split('#').next().unwrap();
    preview(
        &format!("restorePreview={token}"),
        "reset-recovery",
        "data-restore-submit",
    );
    assert!(s
        .save(Admin, "/admin/restore-reset", &s.restore())
        .starts_with("/admin/data?msg="));
    assert_eq!(s.case(BED).phase, Phase::Receive);
    let history = s.page(Admin, "/admin/history");
    for key in [
        "id=\"history-bed\"",
        "id=\"history-list\"",
        "/admin/data#reset-recovery",
    ] {
        assert!(history.contains(key));
    }
    for key in ["reset", "reset-recovery", "import", "backups", "downtime"] {
        section(&list, key);
    }
    let class = s.page(Admin, "/admin/class");
    for id in ["desk-quality", "local-work"] {
        assert!(class.contains(&format!("id=\"{id}\"")));
    }
}

#[test]
fn links_inside_each_page_have_a_destination() {
    let s = Site::new();
    // 瀏覽器不會把 # 後的字送到伺服器，要直接看頁面裡有沒有那個位置。
    let mut missing = vec![];
    for path in ["/admin/dashboard", "/admin/class", "/admin/data", "/admin/governance", "/admin/settings", "/admin/safety/value"] {
        let html = s.page(Admin, path);
        for id in html.split("href=\"#").skip(1).filter_map(|rest| rest.split('"').next()) {
            if !html.contains(&format!("id=\"{id}\"")) {
                missing.push(format!("{path}#{id}"));
            }
        }
    }
    assert!(missing.is_empty(), "同頁連結沒有落點 {missing:?}");
}

// 單獨開啟舊連結與送出表單是兩件事。GET 只能引導至操作區，不得直接清除或復原。
