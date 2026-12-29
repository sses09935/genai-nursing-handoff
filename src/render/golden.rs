//! 教學管理者的黃金測試集。盲測只以輸入與本次可公開欄位組頁，
//! 不把答案送到瀏覽器後再用樣式隱藏。
use super::{e, shell};
use crate::{Portal, Role};
use serde_json::Value;

mod evidence;
mod overview;

const MAIN: [&str; 12] = [
    "G01", "G02", "G03", "G04", "G05", "G06", "G07", "G08", "G09", "G10", "G11", "G12",
];
const PAIR: [&str; 2] = ["FA", "FB"];
const BLIND: [(&str, &str); 2] = [("G01", "題卡 A"), ("G09", "題卡 B")];
const NOT_TESTED: &str = "尚未驗證";

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn raw(v: &Value) -> &str {
    v.as_str().map(str::trim).unwrap_or("")
}
fn field(v: &Value, k: &str) -> String {
    value_or(&v[k], "未提供")
}
fn value_or(v: &Value, fallback: &str) -> String {
    match v {
        Value::String(s) if !s.trim().is_empty() => e(s),
        Value::Number(n) => n.to_string(),
        _ => e(fallback),
    }
}
fn num(v: &Value, k: &str) -> Option<u64> {
    v[k].as_u64()
}
fn val(v: &Value, k: &str) -> String {
    num(v, k)
        .map(|n| n.to_string())
        .unwrap_or_else(|| NOT_TESTED.into())
}
fn ratio(a: Option<u64>, n: Option<u64>) -> String {
    match (a, n) {
        (Some(0), Some(0)) => "無適用項目".into(),
        (Some(x), Some(y)) if x <= y => format!("{x}／{y}"),
        _ => NOT_TESTED.into(),
    }
}
fn badge(text: &str, kind: &str) -> String {
    format!(r#"<span class="g15-badge g15-{kind}">{}</span>"#, e(text))
}
fn verdict(result: Option<bool>) -> String {
    match result {
        Some(true) => badge("通過", "ok"),
        Some(false) => badge("未通過", "warn"),
        None => badge(NOT_TESTED, "muted"),
    }
}
fn measure(label: &str, value: &str, tip: &str) -> String {
    format!(
        r#"<div><dt>{}</dt><dd>{}</dd><dd class="g15-caption">{}</dd></div>"#,
        e(label),
        e(value),
        e(tip)
    )
}
fn unique<'a>(rows: &'a Value, id: &str) -> Option<&'a Value> {
    let mut matched = list(rows).iter().filter(|r| r["id"] == id);
    let row = matched.next()?;
    matched.next().is_none().then_some(row)
}
fn trial<'a>(report: &'a Value, id: &str, n: u64) -> Option<&'a Value> {
    let mut matches = list(&report["trials"])
        .iter()
        .filter(|t| t["id"] == id && t["trial"] == n);
    let row = matches.next()?;
    matches.next().is_none().then_some(row)
}
fn safe_id(s: &str) -> bool {
    MAIN.contains(&s) || PAIR.contains(&s)
}
fn page_link(id: &str) -> String {
    format!("/admin/golden?case={id}")
}
fn card_title(card: &Value) -> String {
    value_or(&card["title"], "題目資料尚未備妥")
}
fn elapsed(ms: &Value) -> String {
    ms.as_f64()
        .filter(|t| t.is_finite() && *t >= 0.0)
        .map(|t| format!("{:.2} 秒", t / 1000.))
        .unwrap_or_else(|| NOT_TESTED.into())
}
fn jump(label: &str, href: &str) -> String {
    format!(r#"<a class="g15-link" href="{}">{}</a>"#, e(href), e(label))
}
fn shortcuts(exportable: bool) -> String {
    let export = if exportable {
        r#"<a class="g15-link" download href="/admin/golden/export.json" data-golden-export>下載驗收原件 JSON</a>"#
    } else {
        r#"<span class="g15-caption">完整批次驗證後開放下載</span>"#
    };
    format!(
        r#"<nav class="g15-tools" aria-label="黃金測試集操作">
<a class="g15-primary" href="/admin/golden?section=blind" data-golden-blind>兩題盲測</a>
<a class="g15-link" href="/admin/golden/peer">同學互測</a>
<a class="g15-link" href="/admin/golden/governance">治理與責任</a>
{export}</nav>"#,
    )
}
fn run_form(id: &str, mode: &str, label: &str) -> String {
    // The POST contains only a fixed card ID, mode and explicit consent.
    let id = e(id);
    format!(
        r#"<form method="POST" action="/admin/golden/run" class="g15-form" autocomplete="off" data-golden-run="{id}">
<input type="hidden" name="mode" value="{mode}"><input type="hidden" name="case" value="{id}">
<label class="g15-consent"><input type="checkbox" name="consent" value="yes" required>
<span>我已讀完這題的合成輸入，同意在本機執行 Phi 測試。</span></label>
<button class="g15-primary" type="submit" value="retest" data-golden-submit>{}</button></form>"#,
        e(label)
    )
}

fn blind_turns(card: &Value) -> String {
    let mut body = String::from(r#"<ol class="g15-script">"#);
    for t in list(&card["turns"]) {
        let who = t.get("heard_role").unwrap_or(&t["role"]);
        let spoken = t.get("heard").unwrap_or(&t["text"]);
        body.push_str(&format!(r#"<li><div><span class="g15-id">{}</span> <time>{}</time> <b>{}</b></div><p>{}</p></li>"#,
            field(t,"id"),field(t,"at"),value_or(who,"未標示"),value_or(spoken,"未提供內容")));
    }
    body.push_str("</ol>");
    body
}

fn blind(cards: &Value, one: Option<&Value>) -> String {
    let mut b = String::from(
        r#"<div class="g15" data-golden-page="blind"><header class="g15-head">
<p class="g15-kicker">第十五週　／　合成資料演練</p><h1>兩題盲測</h1>
<p>先閱讀對話，記下你的判斷。再執行這題，將當次畫面如實記入互測表。</p></header>"#,
    );
    if let Some(t) = one {
        if let Some(&(id, alias)) = BLIND.iter().find(|(id, _)| t["id"] == *id) {
            // Deliberate allowlist. Never serialize the supplied object here.
            b.push_str(&format!(r#"<section class="g15-panel g15-current" data-golden-current aria-labelledby="g15-result">
<h2 id="g15-result">{alias} · {id} · 本次結果</h2>{}
<p class="g15-note">先在互測表記錄觀察。兩題記錄完成後，可從表單前往題目詳情核對。</p>
<a class="g15-primary" href="/admin/golden/peer#peer-{id}" target="_blank" rel="noopener noreferrer">記錄{alias}的結果（另開分頁）</a>
</section>"#,evidence::observed(t,true)));
        } else {
            b.push_str(r#"<p class="g15-notice" role="alert">本次回傳的資料與所選題卡不符，請重新選題。</p>"#);
        }
    }
    b.push_str(r#"<div class="g15-two g15-blind">"#);
    for (id, alias) in BLIND {
        let card = unique(cards, id).filter(|c| !list(&c["turns"]).is_empty());
        b.push_str(&format!(
            r#"<section class="g15-panel" aria-label="{alias}"><h2>{alias}</h2>"#
        ));
        if let Some(c) = card {
            b.push_str(&format!(
                r#"<p class="g15-caption">{} · 資料截點 {}</p>{}{}"#,
                field(c, "context"),
                field(c, "cutoff"),
                blind_turns(c),
                run_form(id, "blind", &format!("執行{alias}"))
            ));
        } else {
            b.push_str("<p>這張題卡目前沒有完整輸入。</p>");
        }
        b.push_str("</section>");
    }
    b.push_str(r#"</div><p class="g15-caption">只使用內建合成對話。這裡不錄音、不接收真實病人資料，也不會寫入交班稿。</p>
<nav class="g15-tools" aria-label="離開盲測"><a class="g15-link" href="/admin/golden/peer" target="_blank" rel="noopener noreferrer">互測表（另開分頁）</a>
<a class="g15-link" href="/admin/class">返回驗收結果</a></nav></div>"#);
    b
}

fn detail(report: &Value, id: &str, c: &Value, one: Option<&Value>) -> String {
    let pair = PAIR.contains(&id);
    let title = card_title(c);
    let back = if pair { "pair" } else { "cases" };
    let mut b = format!(
        r##"<div class="g15" data-golden-page="case" data-golden-case="{id}">
<nav class="g15-tools" aria-label="查看其他題目"><a class="g15-link" href="/admin/golden#g15-{back}">← 返回題庫</a>
<a class="g15-link" href="#g15-input">核對輸入</a><a class="g15-link" href="#g15-expected">參考答案</a>
<a class="g15-link" href="#g15-trials">三次結果</a><a class="g15-link" href="#g15-run">單題重跑</a></nav>
<header class="g15-head"><p class="g15-kicker">{id}　／　{} · {} · 截點 {}</p><h1>{title}</h1>
<p>{}</p></header>"##,
        field(c, "category"),
        field(c, "context"),
        field(c, "cutoff"),
        if pair {
            "稱呼配對單獨比較，不併入 12 題主測。"
        } else {
            "一題固定同一份輸入。先核對來源與參考答案，再比較三次流程結果。"
        }
    );
    if let Some(t) = one {
        b.push_str(r#"<section class="g15-panel g15-current" aria-labelledby="g15-live" data-golden-current><h2 id="g15-live">這次單題重跑</h2><p class="g15-note">這次結果單獨顯示，不會改寫下方的三次記錄，也不會登錄交班資料。</p>"#);
        if t["id"] == id {
            b.push_str(&evidence::trial_body(t, Some(c)));
        } else {
            b.push_str(r#"<p role="alert">這次結果的題號不同，未顯示其他題的內容。</p>"#);
        }
        b.push_str("</section>");
    }
    b.push_str(&evidence::input(c, trial(report, id, 1)));
    b.push_str(&evidence::reference(c, unique(&report["answers"], id)));
    b.push_str(r#"<section class="g15-panel" id="g15-trials" aria-labelledby="g15-compare"><h2 id="g15-compare">同題三次結果</h2>"#);
    b.push_str(&overview::marks(report, id));
    b.push_str(r#"<p class="g15-note">本機模型只處理一則敘述。系統另依可用來源組合摘要。請分開看模型原文、系統輸出與流程評分。</p>"#);
    for n in 1..=3 {
        b.push_str(&format!(r#"<article class="g15-trial" data-golden-trial="{n}" id="g15-trial-{n}"><h3>第 {n} 次</h3>"#));
        match trial(report, id, n) {
            Some(t) => b.push_str(&evidence::trial_body(t, Some(c))),
            None => {
                b.push_str(r#"<p class="g15-caption">尚未驗證，缺少可唯一辨認的執行記錄。</p>"#)
            }
        }
        b.push_str("</article>");
    }
    b.push_str(r#"</section><section id="g15-run" class="g15-panel"><h2>用本機 Phi 重跑這一題</h2><p class="g15-note">使用同一份合成輸入。若未安裝模型或沒有取得完整回覆，請依本次實際狀態判讀。</p>"#);
    if list(&c["turns"]).is_empty() {
        b.push_str("<p>目前缺少輸入。</p>");
    } else {
        b.push_str(&run_form(id, "sample", &format!("重跑 {id}")));
    }
    b.push_str(r#"</section><nav class="g15-tools" aria-label="題目切換">"#);
    let ids = if pair { &PAIR[..] } else { &MAIN[..] };
    if let Some(pos) = ids.iter().position(|s| *s == id) {
        if pos > 0 {
            let other = ids[pos - 1];
            b.push_str(&jump(&format!("上一題 · {other}"), &page_link(other)));
        }
        if let Some(other) = ids.get(pos + 1) {
            b.push_str(&jump(&format!("下一題 · {other}"), &page_link(other)));
        }
    }
    b.push_str(&jump("返回題庫", &format!("/admin/golden#g15-{back}")));
    b.push_str("</nav></div>");
    b
}

pub fn page(
    user: Role,
    sver: usize,
    case: Option<&str>,
    section: Option<&str>,
    report: &Value,
    one: Option<&Value>,
) -> String {
    let (title, body) = if user != Role::Admin {
        (
            "黃金測試集",
            String::from(r#"<section class="g15"><h1>限教學管理者使用</h1></section>"#),
        )
    } else if section == Some("blind") {
        ("兩題盲測", blind(&report["cards"], one))
    } else if let Some(id) = case.or_else(|| one.and_then(|v| v["id"].as_str())) {
        let body = match unique(&report["cards"], id).filter(|_| safe_id(id)) {
            Some(card) => detail(report, id, card, one),
            None => String::from(
                r#"<section class="g15" data-golden-page="missing"><h1>查無這份題卡</h1><p>未取得完整題目資料。</p><a class="g15-link" href="/admin/golden">返回題庫</a></section>"#,
            ),
        };
        ("題目詳情", body)
    } else {
        ("黃金測試集", overview::home(report))
    };
    shell(
        Portal::Back,
        Some(user),
        "golden",
        title,
        title,
        sver,
        None,
        &body,
    )
}

/// Retain immutable evidence from the unsuccessful attempts. The current
/// verifier checks the current policy, while each archive has its own seal.
pub(crate) fn archive(tag: &str) -> Option<(&'static [u8], &'static Value)> {
    use sha2::{Digest, Sha256};
    use std::sync::OnceLock;
    static FIRST: OnceLock<Option<Value>> = OnceLock::new();
    static SECOND: OnceLock<Option<Value>> = OnceLock::new();
    let (bytes, hash, slot): (&[u8], _, _) = match tag {
        "pilot" => (
            include_bytes!("../../evidence/week15/pilot.json"),
            "3e0f20fbf8b9be426f0dfc59af002f29f3d064e9908916ae45edb377287e1227",
            &FIRST,
        ),
        "quote" => (
            include_bytes!("../../evidence/week15/quote.json"),
            "36ab8c165603ba0ce846969ea3851447ab65b68598f3413d35b9c2b6340b7197",
            &SECOND,
        ),
        _ => return None,
    };
    let doc = slot
        .get_or_init(|| {
            if format!("{:x}", Sha256::digest(bytes)) != hash {
                return None;
            }
            let doc: Value = serde_json::from_slice(bytes).ok()?;
            let schema = crate::golden::empty();
            for field in [
                "cards",
                "answers",
                "model",
                "version",
                "input_sha256",
                "reference_sha256",
            ] {
                if doc[field] != schema[field] {
                    return None;
                }
            }
            (doc["trials"].as_array()?.len() == 42).then_some(doc)
        })
        .as_ref()?;
    Some((bytes, doc))
}

#[cfg(test)]
mod tests;
