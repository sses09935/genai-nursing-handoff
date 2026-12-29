use super::*;
use serde_json::json;

// The fixture checks server-rendered markup only, not acoustic accuracy.
const SRC: &str =
    "data:audio/wav;base64,UklGRiQAAABXQVZFZm10IBAAAAABAAEAQB8AAEAfAAABAAgAZGF0YQAAAAA=";
fn segment(id: &str) -> Value {
    json!({"id":id,"kind":"護理觀察","role":"護理師","bed":"EVAL-01","reference":"合成腳本甲。",
        "text":"首輪轉寫乙！","seconds":2.3,"elapsed_ms":199,"matched":false,
        "review":"核對用字","audio_sha256":"a".repeat(64),"audio_src":SRC})
}
fn sample() -> Value {
    json!({"model":"MODEL_FIXTURE","revision":"REVISION_FIXTURE","ready":true,"elapsed_ms":1200,
        "load_ms":511,"matched":0,"segments":IDS.map(segment)})
}
#[test]
fn comparison_is_only_in_the_consented_page_and_preserves_unresolved_questions() {
    let mut doc = sample();
    doc["segments"][0]["card"] = json!("G09");
    doc["segments"][0]["turn"] = json!("U1");
    doc["segments"][0]["bed"] = Value::Null;
    doc["effects"] = json!([
        {"id":"G01","ids":"T01、T02","known":"已知甲\n已知乙","pending":["請核對 <12>"],"corrected":"依腳本甲\n依腳本乙","outstanding":[],"note":"只比這兩句"},
        {"id":"G09","ids":"T03、T04、T05","known":"","pending":["請核對講者"],"corrected":"仍有疑點","outstanding":["還要確認病人有無回答"],"note":"不推測回答"},
        {"id":"G10","ids":"T06、T99","known":"第一輪數值","pending":[],"corrected":"更正數值","outstanding":[],"note":"核對 <用量>"}
    ]);
    let hidden = page(Role::Outgoing, 1, &doc, false, None);
    assert!(!hidden.contains("data-audio-card") && !hidden.contains("data-audio-turn"));
    assert!(!hidden.contains("已知甲") && !hidden.contains("還要確認病人有無回答"));
    assert!(!hidden.contains("data-audio-effects"));
    let shown = page(Role::Outgoing, 1, &doc, true, None);
    assert!(shown.contains("data-audio-card>G09</b>") && shown.contains("data-audio-turn>U1</b>"));
    assert!(shown.contains("兩欄都沿用腳本指定的講者") && shown.contains("一般句讀或空白"));
    let first_article = shown
        .split("data-audio-row=\"T01\"")
        .nth(1)
        .unwrap()
        .split("</article>")
        .next()
        .unwrap();
    assert!(!first_article.contains("/intake?bed="));
    let first = shown.find("data-audio-row=\"T06\"").unwrap();
    let details = shown.find("data-audio-effects").unwrap();
    let models = shown.find("id=\"al-models\"").unwrap();
    assert!(first < details && details < models);
    assert_eq!(shown.matches("data-audio-effect=").count(), 3);
    assert!(shown.contains("已知甲\n已知乙") && shown.contains("依腳本甲\n依腳本乙"));
    assert!(shown.contains("暫無可帶入交班的已知資訊") && shown.contains("還要確認病人有無回答"));
    assert!(shown.contains("請核對 &lt;12&gt;") && shown.contains("核對 &lt;用量&gt;"));
    assert!(shown.contains("未執行摘要模型") && shown.contains("未經真人校對"));
    assert!(!shown.contains("href=\"#al-T99\""));
    for id in IDS {
        assert_eq!(shown.matches(&format!("href=\"#al-{id}\"")).count(), 2);
    }
}
#[test]
fn initial_page_does_not_embed_a_recording_or_transcript() {
    let doc = sample();
    let mut retry = segment("T01");
    retry["text"] = json!("本次重試內容");
    let html = page(Role::Outgoing, 1, &doc, false, Some(&retry));
    assert!(html.contains("data-audio-lab=\"consent\"") && html.contains("不等於病人授權"));
    assert!(
        html.contains("name=\"action\" value=\"show\"")
            && html.contains("name=\"consent\" value=\"yes\" required")
    );
    for value in [
        "<audio ",
        "data:audio/",
        "首輪轉寫乙",
        "本次重試內容",
        "合成腳本甲",
        "MODEL_FIXTURE",
        "REVISION_FIXTURE",
        "name=\"action\" value=\"retry\"",
        "data-audio-row",
        "核對用字",
    ] {
        assert!(!html.contains(value));
    }
    assert!(!html.contains(&"a".repeat(64)));
}
#[test]
fn review_and_retest_are_not_available_to_other_roles() {
    let doc = sample();
    for user in [Role::Admin, Role::Incoming, Role::System, Role::Executor] {
        let html = page(user, 1, &doc, true, Some(&segment("T03")));
        assert!(html.contains("data-audio-lab=\"denied\""));
        assert!(
            !html.contains("合成腳本甲") && !html.contains("首輪轉寫乙") && !html.contains(SRC)
        );
        assert!(!html.contains("action=\"/audio-lab\""));
    }
}
#[test]
fn local_playback_and_retest_have_separate_requirements() {
    let mut doc = sample();
    let html = page(Role::Outgoing, 1, &doc, true, None);
    assert_eq!(html.matches("data-audio-row=").count(), 6);
    assert_eq!(html.matches("<audio controls preload=\"none\"").count(), 6);
    assert_eq!(
        html.matches("name=\"consent\" value=\"yes\" required")
            .count(),
        6
    );
    assert_eq!(html.matches("name=\"action\" value=\"retry\"").count(), 6);
    assert!(html.contains("data-audio-matched>0／6 句") && html.contains("/intake?bed=EVAL-01"));
    for id in IDS {
        assert!(html.contains(&format!("href=\"#al-{id}\"")));
        assert!(html.contains(&format!("id=\"al-{id}\"")));
        assert!(html.contains(&format!("name=\"id\" value=\"{id}\"")));
    }
    doc["ready"] = json!(false);
    let offline = page(Role::Outgoing, 1, &doc, true, None);
    assert_eq!(offline.matches("data-audio-player=").count(), 6);
    assert!(!offline.contains("data-audio-retry="));
    for s in doc["segments"].as_array_mut().unwrap() {
        s.as_object_mut().unwrap().remove("audio_src");
    }
    let shared = page(Role::Outgoing, 1, &doc, true, None);
    assert!(
        shared.contains("首輪轉寫乙")
            && shared.contains("核對用字")
            && shared.contains("WAV 音檔 SHA-256")
    );
    assert!(!shared.contains("<audio ") && !shared.contains("data-audio-retry="));
}
#[test]
fn retry_is_paired_by_source_and_never_replaces_the_original() {
    let doc = sample();
    let mut retry = segment("T02");
    retry["text"] = retry["reference"].clone();
    retry["matched"] = json!(true);
    let html = page(Role::Outgoing, 1, &doc, true, Some(&retry));
    assert!(html.contains("data-audio-live-result=\"T02\">合成腳本甲。"));
    assert!(html.contains("data-audio-result=\"T02\">首輪轉寫乙！"));
    assert!(html.contains("data-audio-matched>0／6 句"));
    assert_eq!(html.matches("data-audio-player=").count(), 6);
    retry["audio_sha256"] = json!("b".repeat(64));
    let other = page(Role::Outgoing, 1, &doc, true, Some(&retry));
    assert!(other.contains("無法將這次結果") && !other.contains("data-audio-live-result"));
    let err = page(
        Role::Outgoing,
        1,
        &doc,
        true,
        Some(&json!({"error":"<測試失敗>"})),
    );
    assert!(err.contains("&lt;測試失敗&gt;") && !err.contains("<測試失敗>"));
    assert!(err.contains("data-audio-result=\"T02\">首輪轉寫乙！"));
}
#[test]
fn invalid_source_or_incomplete_capture_does_not_enable_success() {
    let mut d = sample();
    d["matched"] = json!(6);
    d["segments"][0]["audio_src"] = json!("https://invalid.test/a.wav");
    d["segments"][1]["audio_src"] = json!("data:audio/wav;base64,UklG\" onerror=\"unsafe");
    d["segments"][2]["audio_src"] = json!("data:text/html;base64,YQ==");
    d["segments"][3]["text"] = json!("<strong>原樣</strong>");
    d["segments"][4]["id"] = json!("T06");
    let html = page(Role::Outgoing, 1, &d, true, None);
    assert!(html.contains("data-audio-matched>尚未驗證"));
    assert_eq!(html.matches("<audio controls").count(), 1);
    assert_eq!(html.matches("data-audio-retry=").count(), 1);
    assert!(html.contains("&lt;strong&gt;原樣&lt;/strong&gt;"));
    for unexpected in [
        "<strong>原樣</strong>",
        "invalid.test",
        "onerror=",
        "data:text/html",
        "data-audio-row=\"T06\"",
    ] {
        assert!(!html.contains(unexpected));
    }
    let none = page(Role::Outgoing, 1, &Value::Null, true, None);
    assert!(none.contains("尚未驗證") && !none.contains("data-audio-row="));
}
