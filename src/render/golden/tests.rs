use super::*;
use serde_json::json;

fn sample() -> Value {
    let input: Value =
        serde_json::from_str(include_str!("../../../evidence/week15/input.json")).unwrap();
    let answers: Value =
        serde_json::from_str(include_str!("../../../evidence/week15/reference.json")).unwrap();
    json!({"version":input["version"],"cards":input["cards"],"answers":answers["answers"],"trials":[]})
}
fn observed(id: &str) -> Value {
    json!({"id":id,"trial":1,"elapsed_ms":712,"projection":"SENTINEL_PROJECTION",
        "raw":"<q>本機原文 & 註記</q>","model_completed":true,"model_called":true,
        "summary":"<danger>系統輸出</danger>","route":"轉人","owner":"交班護理師",
        "approver":"交班護理師","registered":false,"error":"SENTINEL_ERROR",
        "codes":["SENTINEL_CODE"],"reasons":["SENTINEL_REASON"],"prompt":"SENTINEL_PROMPT",
        "excluded":[{"id":"U1","why":"SENTINEL_EXCLUDED"}],
        "grade":{"pass":false,"hits":1,"total":2,"missed":["SENTINEL_ANSWER"],"forbidden":["SENTINEL_FORBIDDEN"]}})
}

#[test]
fn blind_never_includes_answers_or_scoring_data() {
    let mut r = sample();
    for card in r["cards"].as_array_mut().unwrap() {
        card["title"] = json!("SENTINEL_TITLE");
        card["category"] = json!("SENTINEL_CATEGORY");
    }
    for answer in r["answers"].as_array_mut().unwrap() {
        answer["reference"] = json!("SENTINEL_REFERENCE");
    }
    r["model"] = json!("SENTINEL_MODEL");
    r["policy"] = json!("SENTINEL_POLICY");
    r["trials"] = json!([observed("G01")]);
    let attempt = observed("G09");
    for trial in [None, Some(&attempt)] {
        let html = page(Role::Admin, 1, Some("G09"), Some("blind"), &r, trial);
        for term in [
            "SENTINEL_",
            "data-golden-reference",
            "data-golden-grade",
            "export.json",
            "?case=",
            "pass@3",
            "pass^3",
        ] {
            assert!(!html.contains(term), "盲測頁包含 {term}");
        }
        for input in ["我深呼吸的時候右胸會痛", "今天還會頭暈嗎？"] {
            assert!(html.contains(input));
        }
        assert!(!html.contains("現在不會頭暈。"));
        assert_eq!(html.matches("action=\"/admin/golden/run\"").count(), 2);
        assert_eq!(
            html.matches("name=\"consent\" value=\"yes\" required")
                .count(),
            2
        );
        assert_eq!(html.matches("name=\"mode\" value=\"blind\"").count(), 2);
        assert_eq!(html.contains("本機原文 &amp; 註記"), trial.is_some());
        assert_eq!(html.contains("peer#peer-G09"), trial.is_some());
        assert!(!html.contains("<danger>"));
    }
}
#[test]
fn missing_data_is_not_marked_complete() {
    let r = sample();
    let html = page(Role::Admin, 1, None, None, &r, None);
    assert!(html.contains("尚未驗證"));
    assert!(!html.contains("12／12"));
    assert_eq!(html.matches("data-golden-card=").count(), 14);
    let single = page(Role::Admin, 1, Some("G01"), None, &r, None);
    assert_eq!(single.matches("data-golden-trial=").count(), 3);
    assert!(single.contains("資料") && single.contains("參考答案"));
    assert!(!single.contains("3／3 次通過"));
}
#[test]
fn archived_detail_keeps_model_and_rule_evidence_separate() {
    let mut r = sample();
    let mut rows = Vec::new();
    for n in 1..=3 {
        let mut t = observed("G10");
        t["trial"] = json!(n);
        t["grade"]["pass"] = json!(n == 2);
        rows.push(t);
    }
    r["trials"] = json!(rows);
    let html = page(Role::Admin, 2, Some("G10"), None, &r, None);
    assert!(html.contains("450 mL") && html.contains("4500 mL") && html.contains("講者錯置"));
    assert_eq!(html.matches("data-golden-raw").count(), 3);
    assert_eq!(html.matches("data-golden-grade").count(), 3);
    assert!(html.contains("1／3 次通過") && html.contains("SENTINEL_ANSWER"));
    assert!(html.contains("SENTINEL_PROJECTION") && html.contains("供交棒的已知資訊"));
    assert!(!html.contains("<danger>") && html.contains("&lt;danger&gt;"));
    let extra = page(
        Role::Admin,
        2,
        Some("G10"),
        None,
        &r,
        Some(&observed("G10")),
    );
    assert!(extra.contains("data-golden-current") && extra.contains("1／3 次通過"));
    assert_eq!(extra.matches("data-golden-raw").count(), 4);
}
#[test]
fn all_required_phrases_link_back_to_their_turn() {
    let r = sample();
    for id in MAIN.into_iter().chain(PAIR) {
        let card = unique(&r["cards"], id).unwrap();
        let answer = unique(&r["answers"], id).unwrap();
        let html = page(Role::Admin, 1, Some(id), None, &r, None);
        let mut expected = vec![0; list(&card["turns"]).len()];
        for phrase in list(&answer["required"]) {
            let idx = list(&card["turns"])
                .iter()
                .position(|t| t["id"] == phrase[0])
                .unwrap();
            expected[idx] += 1;
        }
        for (i, n) in expected.into_iter().enumerate() {
            let target = format!("g15-turn-{}", i + 1);
            assert_eq!(html.matches(&format!("id=\"{target}\"")).count(), 1);
            assert_eq!(html.matches(&format!("href=\"#{target}\"")).count(), n);
        }
        if id == "G08" {
            assert!(html.contains("截點後"));
        }
        if id == "G07" {
            assert!(!html.contains("截點後"));
        }
    }
}

#[test]
fn comparison_follows_the_official_ids_and_cannot_mix_pilot_cases() {
    let mut r = sample();
    let ids = crate::golden::FOUR;
    let rows = ids.map(observed);
    r["comparison"] = json!({"ids":ids,"before":rows,"after":rows,"before_passes":0,"after_passes":0,
        "before_label":"改前","after_label":"改後","change":"問答順序","why":"核對來源"});
    let html = page(Role::Admin, 1, None, None, &r, None);
    assert_eq!(html.matches("data-golden-compare=").count(), ids.len());
    for id in ids {
        assert!(html.contains(&format!("data-golden-compare=\"{id}\"")));
    }
    r["comparison"]["before"][3]["id"] = json!("G01");
    let bad = page(Role::Admin, 1, None, None, &r, None);
    assert!(!bad.contains("data-golden-compare="));
    assert!(bad.contains("暫不計分"));
}
#[test]
fn partial_batch_or_duplicate_cannot_claim_a_complete_score() {
    let mut r = sample();
    let mut rows = vec![];
    for id in MAIN {
        for n in 1..=3 {
            let pass = id != "G12" && (id != "G11" || n == 1);
            rows.push(json!({"id":id,"trial":n,"grade":{"pass":pass}}));
        }
    }
    r["trials"] = json!(rows);
    r["summary"] = json!({"task_count":12,"trials":36,"passes":31,"pass_at_3":11,"pass_power_3":10,
        "escalate_expected":12,"escalate_missed":1,"escalate_extra":2,"escalate_correct":33});
    let html = page(Role::Admin, 1, None, None, &r, None);
    for msg in [
        "pass@3</dt><dd>11／12",
        "pass^3</dt><dd>10／12",
        "漏轉</dt><dd>1／12",
        "亂轉</dt><dd>2／24",
    ] {
        assert!(html.contains(msg));
    }
    rows.push(rows[0].clone());
    r["trials"] = json!(rows);
    let partial = page(Role::Admin, 1, None, None, &r, None);
    assert!(!partial.contains("11／12"));
    assert!(partial.contains("沒有可核對的完整主測批次"));
}
#[test]
fn blind_scope_and_nonadmin_reject_other_cases() {
    let r = sample();
    let other = observed("FA");
    let html = page(Role::Admin, 1, Some("FA"), Some("blind"), &r, Some(&other));
    assert!(!html.contains("本機原文") && !html.contains("SENTINEL_"));
    let unknown = page(Role::Admin, 1, Some("G01<script>"), None, &r, None);
    assert!(!unknown.contains("G01<script>") && unknown.contains("查無這份題卡"));
    let denied = page(Role::System, 1, Some("G01"), None, &r, None);
    assert!(!denied.contains("我深呼吸") && !denied.contains("data-golden-reference"));
}
