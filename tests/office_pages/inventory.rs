use super::*;
use handoff_core::generation;

/// 清冊每一列都要寫得出用途、資料、版本和現況，停用以後現況要跟著變。
#[test]
fn ai_inventory_lists_every_part_and_follows_its_state() {
    let s = Site::new();
    let list = || section(&s.page(Admin, "/admin/rules"), "inventory").to_owned();
    let html = list();
    for part in ["B 本機模型", "給模型的提示", "C 固定範本", "發布前的檢查規則", "語音辨識"] {
        assert!(html.contains(part), "清冊少了 {part}");
    }
    for version in ["Phi-4-mini-instruct", generation::PROMPT, generation::RULES, "Whisper-base", &handoff_core::install::MODEL_SHA[..12]] {
        assert!(html.contains(version), "清冊沒有寫 {version}");
    }
    assert!(html.contains("還沒登錄過") && !html.contains("已停用"));
    s.save(Admin, "/admin/routine", "job=model&note=固定題十二題與新題都重測過");
    assert!(!list().contains("還沒登錄過"));
    s.govern(PAUSE, "paused");
    assert!(list().contains("已停用"));
}

/// 後台的疑點清單逐題寫輪到誰，不列出內容。
#[test]
fn open_questions_are_listed_one_by_one_without_their_text() {
    let s = Site::new();
    s.answered();
    s.apply(Incoming, BED, "ask", json!({"text":"第二個問題還沒有人回答"}));
    let html = section(&s.page(Admin, "/admin/triage?filter=questions"), "beds").to_owned();
    assert_eq!(html.matches("data-question=").count(), 2);
    assert!(html.contains("等接班者核對") && html.contains("等交班者回覆") && html.contains("提出後已過"));
    for secret in [QUESTION, ANSWER, "第二個問題還沒有人回答"] {
        assert!(!html.contains(secret));
    }
}

/// 起草紀錄可以依方式和結果挑，亂填的條件當成沒有選。
#[test]
fn draft_attempts_can_be_filtered_by_method_and_result() {
    let s = Site::new();
    s.prepare(BED);
    s.apply(Outgoing, Eval02, "manual", json!({"confirmed":true}));
    let rows = |query: &str| {
        let html = s.page(Admin, &format!("/admin/drafts?view=runs{query}"));
        let list = section(&html, "runs").to_owned();
        list.matches("<tr>").count().saturating_sub(1)
    };
    assert_eq!(rows(""), 2);
    assert_eq!(rows("&engine=template"), 1);
    assert_eq!(rows("&engine=manual&result=manual"), 1);
    assert_eq!(rows("&engine=manual&result=timeout"), 0);
    assert_eq!(rows("&engine=nothing&result=nothing"), 2);
    assert!(s.page(Admin, "/admin/drafts?view=runs&result=timeout").contains("沒有符合條件的起草"));
}

/// 每一頁都看得到是幾點的資料，後台常開著不關。
#[test]
fn every_office_page_shows_when_its_data_was_read() {
    let s = Site::new();
    for path in ["dashboard", "triage", "tickets", "governance", "usage", "drafts", "rules", "accounts", "audit", "system", "data", "routine", "settings"] {
        assert_eq!(s.page(Admin, &format!("/admin/{path}")).matches("資料時間").count(), 1, "{path}");
    }
}
