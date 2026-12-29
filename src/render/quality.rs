//! Compact dashboard card for the teaching administrator. The host route
//! checks the role. Never put questions, answers, WAVs or transcript text here.
use crate::{audio, golden};
use serde_json::Value;
use std::sync::OnceLock;

#[derive(Clone, Copy)]
struct Speech {
    total: usize,
    matched: usize,
    t04_changed: bool,
}

fn speech_counts(doc: &Value) -> Option<Speech> {
    let clips = doc["segments"].as_array()?;
    if clips.len() != audio::IDS.len() {
        return None;
    }
    let mut matched = 0;
    let mut t04_changed = false;
    for (row, id) in clips.iter().zip(audio::IDS) {
        if row["id"] != id || row["status"] != "transcribed" {
            return None;
        }
        let same = row["matched"].as_bool()?;
        matched += usize::from(same);
        if id == "T04" {
            // This warning belongs only to the observed example. A later
            // string mismatch alone is not evidence of a semantic change.
            t04_changed = !same
                && row["card"] == "G01"
                && row["turn"] == "U2"
                && row["reference"].as_str()?.contains("還沒回來")
                && row["text"].as_str()?.contains("還可以回來");
        }
    }
    (doc["matched"] == matched).then_some(Speech {
        total: clips.len(),
        matched,
        t04_changed,
    })
}

fn metric(key: &str, label: &str, value: String, context: &str) -> String {
    format!(
        r#"<div data-quality-metric="{key}"><dt>{label}</dt><dd>{value}</dd><dd class="q421-hint">{context}</dd></div>"#
    )
}

fn batch(report: &Value) -> Option<String> {
    // Validate the full batch against the locked inputs and its individual
    // runs. Do not infer success from the presence of a summary object.
    golden::verify_report(report).ok()?;
    let s = &report["summary"];
    let p = &report["fairness"];
    let tasks = s["task_count"].as_u64()?;
    let trials = s["trials"].as_u64()?;
    let required = s["escalate_expected"].as_u64()?;
    let ordinary = trials.checked_sub(required)?;
    let passes = s["passes"].as_u64()?;
    let missed = s["escalate_missed"].as_u64()?;
    let extra = s["escalate_extra"].as_u64()?;
    let pairs = p["pairs"].as_u64()?;
    let consistent = p["consistent"].as_u64()?;
    if tasks != 12
        || trials != 36
        || pairs != 3
        || passes > trials
        || missed > required
        || extra > ordinary
        || consistent > pairs
        || required == 0
        || ordinary == 0
    {
        return None;
    }
    let mut out = metric(
        "main",
        "主測通過",
        format!("{passes}／{trials}"),
        "12 題，每題 3 次",
    );
    out += &metric(
        "missed",
        "漏轉",
        format!("{missed}／{required}"),
        "應轉卻未轉",
    );
    out += &metric(
        "extra",
        "亂轉",
        format!("{extra}／{ordinary}"),
        "不需轉卻轉人",
    );
    out += &metric(
        "pairs",
        "稱呼對照一致",
        format!("{consistent}／{pairs}"),
        "FA、FB 另計",
    );
    Some(out)
}

fn card(report: &Value, speech: Option<Speech>) -> String {
    let stats = batch(report);
    let ok = stats.is_some();
    let mut out = String::from(
        r#"<section class="q421" aria-labelledby="q421-head" data-quality-overview>
<header><div><h2 id="q421-head">交班品質與證據</h2>
<p>內建合成驗收，與臨床成效及本次演練的即時 KPI 分開。</p></div>
<a class="q421-primary" href="/admin/golden">黃金測試集</a></header>"#,
    );
    if ok {
        let version = super::e(report["release"].as_str().unwrap_or("未載明"));
        out.push_str(&format!(r#"<p class="q421-hint">驗收版本 {version}　·　主測 12 題共 36 次。漏轉與亂轉的分母分別為應轉、無須轉人的次數。</p>"#));
        if report["release"] != env!("CARGO_PKG_VERSION") {
            out.push_str(&format!(r#"<p class="q421-hint">這是課堂封存批次。本站 {} 用相同題目重測的結果在<a href="/admin/safety/checks">例外驗證</a>，處理時間以各批紀錄為準。</p>"#, env!("CARGO_PKG_VERSION")));
        }
    } else {
        out.push_str(r#"<p class="q421-warn" data-quality-unavailable>主測與稱呼對照尚未驗證，請先核對完整批次。</p>"#);
    }
    out.push_str(r#"<dl class="q421-stats">"#);
    if let Some(part) = stats {
        out.push_str(&part);
    }
    let (audio_count, warning) = match speech {
        Some(s) => (
            format!("{}／{}", s.matched, s.total),
            if s.t04_changed {
                "T04 的轉寫改變了報告狀態的語意。即使主測全數通過，交班前仍須核回原句。"
            } else {
                "語音首測只比較字面，語意、數字與交接責任仍須人工核對。"
            },
        ),
        None => (
            "尚未驗證".to_owned(),
            "語音首測原件尚未核對，暫不列出相符句數。",
        ),
    };
    out += &metric("speech", "語音首測相符", audio_count, "6 句合成語音");
    out.push_str(&format!(r#"</dl>
<div class="q421-warn"><p>{warning}</p><a href="/admin/speech" data-quality-speech>同意後查看語音比對</a></div>
<nav aria-label="回查驗收原件"><a href="/admin/golden?case=G09">G09</a>
<a href="/admin/golden?case=G10">G10</a><a href="/admin/golden?case=G12">G12</a>
<a href="/admin/replay?case=EVAL-05">歷史改字案例</a>"#));
    if ok {
        out.push_str(r#"<a href="/admin/golden/export.json" download>下載驗收原件</a>"#);
    }
    out.push_str("</nav></section>");
    out
}

pub fn summary(report: &Value) -> String {
    // Only retain counts and the reviewed warning flag. No sound file,
    // transcript, or live inference is required to load the dashboard.
    static AUDIO: OnceLock<Option<Speech>> = OnceLock::new();
    let observed = AUDIO.get_or_init(|| audio::evidence().ok().and_then(|s| speech_counts(&s)));
    card(report, *observed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn original() -> Value {
        serde_json::from_str(include_str!("../../evidence/week15/report.json")).unwrap()
    }
    #[test]
    fn numbers_and_links_match_the_locked_batch() {
        let report = original();
        let html = summary(&report);
        for s in [
            "12 題共 36 次",
            "36／36",
            "0／12",
            "0／24",
            "3／3",
            "1／6",
            "T04",
            "/admin/speech",
            "/admin/replay?case=EVAL-05",
            "/admin/golden/export.json",
        ] {
            assert!(html.contains(s), "missing {s}");
        }
        for id in ["G09", "G10", "G12"] {
            assert!(html.contains(&format!("/admin/golden?case={id}")));
        }
        for row in audio::evidence().unwrap()["segments"].as_array().unwrap() {
            for key in ["text", "reference", "audio_sha256"] {
                assert!(!html.contains(row[key].as_str().unwrap()));
            }
        }
        for answer in report["answers"].as_array().unwrap() {
            assert!(!html.contains(answer["reference"].as_str().unwrap()));
        }
        for blocked in [
            "<audio",
            "base64,",
            "<script",
            "input_sha256",
            "還沒回來",
            "還可以回來",
        ] {
            assert!(!html.contains(blocked));
        }
    }
    #[test]
    fn absent_or_inconsistent_evidence_never_claims_success() {
        let mut altered = original();
        altered["trials"][0]["grade"]["pass"] = json!(false);
        for input in [Value::Null, golden::empty(), altered] {
            let html = card(&input, None);
            assert!(html.contains("尚未驗證"));
            for s in ["36／36", "0／12", "3／3", "1／6", "export.json"] {
                assert!(!html.contains(s));
            }
        }
        let mut speech = audio::evidence().unwrap();
        speech["matched"] = json!(6);
        assert!(speech_counts(&speech).is_none());
    }
}
