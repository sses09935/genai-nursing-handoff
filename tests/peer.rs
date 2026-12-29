//! 第 15 週互測表單、治理備忘錄與系統自測的界線。
mod common;
use common::{login_cookie, mk_get, workspace_dir, TempDir};
use handoff_core::{engine::ServerEngine, render::peer, Role};
use serde_json::{json, Value};
use std::collections::BTreeSet;

const IDS: [&str; 4] = ["G01", "G09", "G03", "G06"];
fn test_report() -> Value {
    let row = |id: &&str, before: bool| {
        json!({
            "id":id,"summary":"示範原文 <測試> & \"引用\"",
            "run_id":format!("{}-{id}",if before{"before"}else{"after"}),
            "route":"覆核","reasons":[],"grade":{"pass":!before||*id!="G09"}
        })
    };
    let before = IDS.iter().map(|i| row(i, true)).collect::<Vec<_>>();
    let after = IDS.iter().map(|i| row(i, false)).collect::<Vec<_>>();
    json!({"comparison":{"ids":IDS,"before_label":"規則甲","after_label":"規則乙",
        "change":"改動 <一>","why":"調整問句處置","before":before,"after":after,"before_passes":3,"after_passes":4}})
}
fn fields(page: &str) -> Vec<&str> {
    page.split("data-peer-field=\"")
        .skip(1)
        .map(|s| s.split('"').next().unwrap())
        .collect()
}
#[test]
fn workbook_routes_require_admin_session_and_do_not_write_to_handoff_state() {
    let data = TempDir::new("peer-lesson15");
    let station = ServerEngine::new(workspace_dir(), data.path(), 18764, None, None, None);
    station.init_store().unwrap();
    let snapshot = station.get_cases_snapshot().2;
    let paths = ["/admin/golden/peer", "/admin/golden/governance"];
    for path in paths {
        let resp = station.handle(&mk_get(path, "", ""));
        assert_ne!(resp.status(), 200);
        assert!(!String::from_utf8_lossy(resp.body()).contains("data-peer-page"));
    }
    for actor in Role::ALL {
        let cookie = login_cookie(&station, actor, actor.portal());
        for path in paths {
            let resp = station.handle(&mk_get(path, &cookie, ""));
            let out = String::from_utf8_lossy(resp.body());
            let authorized = actor == Role::Admin;
            assert_eq!(resp.status() == 200, authorized, "{actor:?} {path}");
            assert_eq!(out.contains("data-peer-page"), authorized);
            if authorized {
                assert!(out.contains(r#"data-role="admin""#));
                assert!(out.contains(r#"data-portal="back""#));
                assert!(resp.header("Cache-Control").unwrap().contains("no-store"));
                if path.ends_with("/governance") {
                    let report = station.handle(&mk_get("/admin/golden/export.json", &cookie, ""));
                    match report.status() {
                        200 => {
                            let v: Value = serde_json::from_slice(report.body()).unwrap();
                            assert_eq!(v["comparison"]["ids"], json!(IDS));
                            for side in ["before", "after"] {
                                for trial in v["comparison"][side].as_array().unwrap() {
                                    assert!(out.contains(trial["run_id"].as_str().unwrap()));
                                }
                            }
                            assert_eq!(out.matches("class=\"p15-proof\"").count(), 4);
                        }
                        503 => assert!(out.contains("尚無可完整核對")),
                        _ => panic!("系統自測原件回應有誤"),
                    }
                }
            }
        }
    }
    let response = station.handle(&mk_get("/admin/api/health", "", ""));
    assert_eq!(response.status(), 200);
    let health: Value = serde_json::from_slice(response.body()).unwrap();
    assert_eq!(health["app"], "handoff-station");
    assert_eq!(health["release"], env!("CARGO_PKG_VERSION"));
    assert_eq!(health["site"].as_str().unwrap().len(), 64);
    assert_eq!(snapshot, station.get_cases_snapshot().2);
}
#[test]
fn no_client_editing_for_unauthorised_role() {
    for role in [Role::Outgoing, Role::Incoming, Role::Executor, Role::System] {
        for gov in [false, true] {
            let html = peer::page(role, 0, gov, &test_report());
            assert!(!html.contains("data-peer-page"));
            assert!(!html.contains("data-peer-field"));
            assert!(!html.contains("示範原文"));
            assert!(!html.contains("data-peer-act"));
        }
    }
}
#[test]
fn two_pages_cover_one_workbook_and_have_no_prefilled_fields() {
    assert_eq!(IDS, handoff_core::golden::FOUR);
    let testing = peer::page(Role::Admin, 0, false, &Value::Null);
    let governance = peer::page(Role::Admin, 0, true, &Value::Null);
    let mut all = BTreeSet::new();
    for doc in [&testing, &governance] {
        assert!(doc.contains(handoff_core::golden::VERSION));
        assert!(doc.contains("data-peer-total=\"45\""));
        assert!(doc.contains("本機工作站專用進度"));
        assert!(doc.contains("課堂網站⑧需另行匯出"));
        assert!(!doc.contains("/admin/golden/export.json"));
        assert!(doc.contains("暫不提供原件下載"));
        assert!(doc.contains("id=\"peer-edit\" disabled"));
        for k in fields(doc) {
            assert!(all.insert(k), "欄位鍵重複 {k}");
            let (before, control) = doc
                .split_once(&format!("data-peer-field=\"{k}\""))
                .unwrap();
            // 標籤要對得上欄位，代號在整頁只能出現一次，否則報讀器讀不到欄位名稱。
            let id = before.rsplit_once("id=\"").unwrap().1.split('"').next().unwrap();
            assert!(doc.contains(&format!("for=\"{id}\"")), "{k}");
            assert_eq!(doc.matches(&format!("id=\"{id}\"")).count(), 1, "{id}");
            let (attrs, body) = control.split_once('>').unwrap();
            assert!(!attrs.contains("value="));
            assert!(
                body.starts_with("</textarea>")
                    || body.starts_with("</label>")
                    || body.starts_with("<option value=\"\">尚未填寫</option>")
            );
        }
        for op in [
            "download", "copy", "show", "inspect", "confirm", "cancel", "clear", "undo",
        ] {
            assert_eq!(doc.matches(&format!("data-peer-act=\"{op}\"")).count(), 1);
        }
    }
    assert_eq!(all.len(), 45);
    assert_eq!(fields(&testing).len(), 34);
    assert_eq!(fields(&governance).len(), 11);
    assert!(all.contains("reviewer") && all.contains("approval") && all.contains("cause"));
}
#[test]
fn cards_keep_the_expected_answer_and_system_scores_out_of_the_peer_form() {
    let html = peer::page(Role::Admin, 3, false, &test_report());
    assert!(html.contains("/admin/golden?section=blind"));
    assert!(html.contains("第 6 組") && html.contains("第 5 組自行演練"));
    assert!(html.contains("id=\"peer-G01\"") && html.contains("id=\"peer-G09\""));
    assert!(
        !html.contains("示範原文")
            && !html.contains("調整問句處置")
            && !html.contains("改前通過 3")
    );
    assert!(html.contains("data-peer-reveal hidden"));
    for id in IDS {
        assert!(html.contains(&format!("id=\"peer-repeat-{id}\"")));
        let key = id.to_ascii_lowercase();
        for part in ["before", "after", "repeat"] {
            assert!(html.contains(&format!("data-peer-field=\"{key}_{part}\"")));
        }
    }
    let key: Value =
        serde_json::from_str(include_str!("../evidence/week15/reference.json")).unwrap();
    let answers = key["answers"].as_array().unwrap();
    assert_eq!(answers.len(), handoff_core::golden::IDS.len());
    for answer in answers {
        let text = answer["reference"].as_str().unwrap();
        assert!(!text.is_empty() && !html.contains(text));
    }
}
#[test]
fn governance_validates_the_four_separate_self_tests_and_escapes_record_text() {
    let v = test_report();
    let view = |r: &Value| peer::page(Role::Admin, 3, true, r);
    let html = view(&v);
    assert!(html.contains("改前通過 3／4，改後通過 4／4"));
    assert!(html.contains("G03、G06 在改前已通過"));
    assert!(html.contains("示範原文 &lt;測試&gt; &amp;"));
    assert!(!html.contains("<測試>") && !html.contains("<一>"));
    assert_eq!(html.matches("class=\"p15-proof\"").count(), 4);
    assert!(html.contains("EVAL-05") && html.contains("交班護理師"));
    assert!(html.contains("衛生福利部（2026，頁 10–11）") && html.contains("待核准"));
    assert!(html.contains("與人工互測分列") && html.contains("目前未上線"));
    assert!(html.contains("/admin/replay?case=EVAL-05"));
    assert!(html.contains("應用模型卡") && html.contains("依課程教材擬定"));
    let mut bad = v.clone();
    bad["comparison"]["after_passes"] = json!(0);
    assert!(view(&bad).contains("尚無可完整核對"));
    let mut failed_control = v.clone();
    failed_control["comparison"]["before"][2]["grade"]["pass"] = json!(false);
    failed_control["comparison"]["before_passes"] = json!(2);
    let h = view(&failed_control);
    assert!(h.contains("G03 改前未通過，不能列為原有成功對照"));
    assert!(!h.contains("G03、G06 在改前已通過"));
    let mut duplicate = v.clone();
    duplicate["comparison"]["before"][0]["id"] = json!("G03");
    assert!(view(&duplicate).contains("尚無可完整核對"));
    let mut wrong_route = v.clone();
    wrong_route["comparison"]["before"][0]["route"] = json!("自動簽認");
    assert!(view(&wrong_route).contains("尚無可完整核對"));
    let mut wrong_ids = v.clone();
    wrong_ids["comparison"]["ids"][2] = json!("G10");
    assert!(view(&wrong_ids).contains("尚無可完整核對"));
    assert!(view(&Value::Null).contains("尚無可完整核對"));
}
