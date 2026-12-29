//! Local, synthetic audio only. The initial GET is deliberately independent of
//! the evidence document and of any submitted rerun result.
use super::{e, shell};
use crate::{CaseId, Portal, Role};
use serde_json::Value;

mod contrast;

const IDS: [&str; 6] = ["T01", "T02", "T03", "T04", "T05", "T06"];
const HEADING: &str = "合成語音辨識實測";
const DEFAULT_INTAKE: &str = "/intake?bed=EVAL-01";

fn label(v: &Value, key: &str, empty: &str) -> String {
    e(v[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(empty))
}
fn decimal(v: &Value, key: &str) -> Option<f64> {
    v[key].as_f64().filter(|n| n.is_finite() && *n >= 0.)
}
fn millis(v: &Value, k: &str) -> String {
    match decimal(v, k) {
        Some(n) if n < 1000. => format!("{n:.0} 毫秒"),
        Some(n) => format!("{:.2} 秒", n / 1000.),
        None => "未記錄".into(),
    }
}
fn seconds(row: &Value) -> String {
    decimal(row, "seconds")
        .map(|v| format!("{v:.2} 秒"))
        .unwrap_or_else(|| "未記錄".into())
}

fn header() -> String {
    format!(
        r#"<header class="al-head"><p class="al-kicker">交班護理師　／　合成教學演練</p>
<h1>{HEADING}</h1><p>對照同一句合成語音的腳本與辨識文字。先看差在哪些字，再由人判斷意思有沒有改變。</p></header>"#
    )
}
fn model_info() -> &'static str {
    r#"<section class="al-panel" aria-labelledby="al-models">
<h2 id="al-models">兩個本機模型各做什麼？</h2>
<div class="al-pair al-models">
<article><p class="al-label">語音轉文字</p><h3>OpenAI Whisper-base</h3>
<p>多語辨識所需檔案約 293 MB。每次讀取一段預先合成的 WAV，產生文字。每段的講者由腳本指定，沒有用聲紋分辨身分。</p></article>
<article><p class="al-label">另一步驟 · 輔助交班摘要</p><h3>Microsoft Phi-4-mini-instruct</h3>
<p>採 Q4_K_M 量化、MIT 授權，權重約 2.49 GB，由 CPU 在本機執行。只協助整理已核對文字的句讀與空白。改動臨床用詞或數字時須交由人核對，交班護理師核准後才能發布。</p></article></div>
<p class="al-caption">本頁只檢查語音辨識，不會把轉寫自動交給摘要模型或寫入交班稿。模型安裝與重驗指令見「使用說明.txt」。</p></section>"#
}
fn exit_links() -> String {
    format!(
        r#"<nav class="al-nav" aria-label="回到交班流程"><a class="al-link" href="{DEFAULT_INTAKE}">回到逐句核對</a>
<a class="al-link" href="/samples">交班範例</a><a class="al-link" href="/overview">交班總覽</a></nav>"#
    )
}
fn entry() -> String {
    format!(
        r#"<div class="al-lab" data-audio-lab="consent">{}
<section class="al-panel al-consent" aria-labelledby="al-scope">
<h2 id="al-scope">先確認資料範圍</h2>
<p>六段教學語音取自合成案例，沒有真人錄音。這個頁面不開啟麥克風、不提供音檔上傳，也不把語音或轉寫傳到外部服務。</p>
<p class="al-note" id="al-privacy">勾選只代表同意本次示範，不等於病人授權。查看結果不會自動執行模型。</p>
<form class="al-form" method="POST" action="/audio-lab" autocomplete="off" data-audio-show>
<input type="hidden" name="action" value="show">
<label class="al-check"><input type="checkbox" name="consent" value="yes" required aria-describedby="al-privacy">
<span>我已確認資料範圍，同意查看合成語音的辨識結果。</span></label>
<button class="al-primary" type="submit">同意並查看結果</button></form>
<p class="al-caption">不參加語音示範也可直接回到逐句核對或使用書面紀錄。</p></section>
{}{} </div>"#,
        header(),
        exit_links(),
        model_info()
    )
}

fn find<'a>(rows: &'a [Value], id: &str) -> Option<&'a Value> {
    let mut it = rows.iter().filter(|v| v["id"] == id);
    let row = it.next()?;
    it.next().is_none().then_some(row)
}
/// Only the server-provided inline WAV may be used as a media URL. No paths,
/// arbitrary schemes, user-provided filenames or fallback network URLs.
fn audio_source(row: &Value) -> Option<&str> {
    let src = row["audio_src"].as_str()?;
    let encoded = src.strip_prefix("data:audio/wav;base64,")?;
    let body = encoded.trim_end_matches('=');
    (!body.is_empty()
        && encoded.len().is_multiple_of(4)
        && encoded.len() - body.len() <= 2
        && body
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/')))
    .then_some(src)
}
fn hash(row: &Value) -> Option<&str> {
    row["audio_sha256"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}
fn recorded(row: &Value) -> Option<bool> {
    let source = row["reference"].as_str()?;
    let actual = row["text"].as_str()?;
    let flag = row["matched"].as_bool()?;
    if source.trim().is_empty() || flag && actual.trim().is_empty() {
        return None;
    }
    Some(flag)
}
fn status(row: &Value) -> &'static str {
    match recorded(row) {
        Some(true) => r#"<span class="al-status al-same" data-audio-match="true">字面相符</span>"#,
        Some(false) => {
            r#"<span class="al-status al-different" data-audio-match="false">字面有差異</span>"#
        }
        None => r#"<span class="al-status" data-audio-match="unknown">尚未驗證</span>"#,
    }
}

fn stats(report: &Value, rows: &[Value]) -> String {
    let scores: Vec<bool> = IDS
        .iter()
        .filter_map(|id| find(rows, id).and_then(recorded))
        .collect();
    let n = scores.iter().filter(|s| **s).count();
    let complete = rows.len() == IDS.len()
        && scores.len() == IDS.len()
        && report["matched"].as_u64() == Some(n as u64);
    let result = if complete {
        format!("{n}／{} 句", scores.len())
    } else {
        "尚未驗證".into()
    };
    let warning = if complete {
        String::new()
    } else {
        format!(
            r#"<p class="al-note">首次辨識結果尚未完整核對。目前有 {} 句具備逐句判定，暫不計整批相符率。</p>"#,
            scores.len()
        )
    };
    let model = label(report, "model", "未記錄");
    let revision = label(report, "revision", "未記錄");
    let playable = IDS
        .iter()
        .filter_map(|id| find(rows, id).and_then(audio_source))
        .count();
    let availability = match (playable, report["ready"].as_bool()) {
        (0, _) => "目前沒有可播放的本機音檔。分享版保留測試時的輸出，不附音檔或模型。",
        (_, Some(true)) => "有音檔的句子可播放。單句重測須再勾選同意，結果會與首次紀錄分開。",
        _ => "可播放已有的本機音檔，單句辨識環境尚未就緒。首次結果仍可核對。",
    };
    format!(
        r#"<section class="al-panel" aria-labelledby="al-batch" data-audio-batch>
<h2 id="al-batch">首次辨識結果</h2>
<dl class="al-totals">
<div><dt>整句字面相符</dt><dd data-audio-matched>{result}</dd></div>
<div><dt>批次耗時</dt><dd>{}</dd></div>
<div><dt>模型載入</dt><dd>{}</dd></div></dl>
{warning}<p>整句判定只略過空白與中英文一般句讀。數字間的小數點、時間分隔符仍要比對。繁簡字、同義詞及數量變化也算差異。這是合成短句的字面比較，不能推論真人錄音的辨識準確率或交班安全性。</p>
<p class="al-caption">每句的講者由腳本指定，沒有做聲紋辨識。原始轉寫不會自動更正，語意與數字仍需人工判讀。</p>
<p class="al-note" data-audio-availability>{availability}</p>
<details class="al-expand"><summary>辨識模型與檔案版本</summary><dl class="al-records"><div><dt>本批辨識模型</dt><dd>{model}</dd></div><div><dt>固定版本</dt><dd><code>{revision}</code></dd></div>
<div><dt>可播放的本機音檔</dt><dd>{playable} 段</dd></div></dl>
<p class="al-caption">模型和示範語音限本機使用。分享版保留當時的輸出，不含語音和模型。重驗方式請看「使用說明.txt」。</p></details></section>"#,
        millis(report, "elapsed_ms"),
        millis(report, "load_ms")
    )
}

fn compare(row: &Value, id: &str, live: bool) -> String {
    let reference = row["reference"].as_str().unwrap_or("");
    let actual = row["text"].as_str();
    let reference_label = if reference.trim().is_empty() {
        "未提供腳本".into()
    } else {
        e(reference)
    };
    let output = match actual {
        None => "尚無轉寫結果".into(),
        Some(t) if t.trim().is_empty() => "未辨識出文字".into(),
        Some(t) => e(t),
    };
    let attr = if live {
        "data-audio-live-result"
    } else {
        "data-audio-result"
    };
    let mut s = format!(
        r#"<dl class="al-pair al-compare"><div><dt>合成腳本</dt><dd data-audio-reference="{id}">{reference_label}</dd></div>
<div><dt>{}轉寫原文</dt><dd {attr}="{id}">{output}</dd></div></dl>"#,
        if live { "本次重測" } else { "首次" }
    );
    if let Some(actual) = actual.filter(|_| !reference.trim().is_empty()) {
        s.push_str(&contrast::view(reference, actual));
    } else {
        s.push_str(r#"<p class="al-caption" data-audio-diff>資料不足，無法逐字比較。</p>"#);
    }
    s
}

fn proof(row: &Value) -> String {
    let sha = hash(row).unwrap_or("未提供有效雜湊");
    format!(
        r#"<details class="al-expand" data-audio-proof><summary>講者來源與音檔雜湊</summary>
<dl class="al-records"><div><dt>腳本指定角色</dt><dd>{}</dd></div><div><dt>WAV 音檔 SHA-256</dt>
<dd><code>{sha}</code></dd></div></dl><p class="al-caption">雜湊用於核對音檔版本，無法證明講者身分。</p></details>"#,
        label(row, "role", "未標示")
    )
}
fn playback(row: &Value, id: &str, ready: bool) -> String {
    let Some(src) = audio_source(row) else {
        return String::new();
    };
    let mut s = format!(
        r#"<div class="al-play"><audio controls preload="none" aria-label="播放 {id} 合成語音" data-audio-player="{id}" src="{src}">此瀏覽器不支援音訊播放。</audio>"#
    );
    if ready {
        s.push_str(&format!(r#"<form method="POST" action="/audio-lab" class="al-form" autocomplete="off" data-audio-retry="{id}">
<input type="hidden" name="action" value="retry"><input type="hidden" name="id" value="{id}">
<label class="al-check"><input type="checkbox" name="consent" value="yes" required>
<span>我同意以這台電腦上的 {id} 合成音檔重新辨識一次。</span></label>
<button class="al-primary" type="submit">重測 {id}</button></form>"#));
    }
    s.push_str("</div>");
    s
}

fn saved(row: &Value, id: &str, ready: bool) -> String {
    let review = label(row, "review", "待人工判讀。");
    let bed = CaseId::parse(row["bed"].as_str().unwrap_or(""));
    let intake = bed
        .map(|c| {
            let code = c.as_str();
            format!(r#"<a class="al-link" href="/intake?bed={code}">到 {code} 練習逐句核對，句子不同</a>"#)
        })
        .unwrap_or_default();
    format!(
        r##"<article class="al-panel al-clip" id="al-{id}" data-audio-row="{id}" aria-labelledby="al-head-{id}">
<header class="al-line"><h2 id="al-head-{id}"><span class="al-id">{id}</span> {}</h2>{}</header>
<p class="al-caption">題卡 <b data-audio-card>{}</b> · 原句 <b data-audio-turn>{}</b> · 腳本角色 {}　／　音檔 {}　／　首次辨識 {}</p>
{}{}
<div class="al-review" data-audio-review><h3>人工核對提示</h3><p>{review}</p></div>
{}<div class="al-nav">{intake}<a class="al-link" href="#al-list">回到語句清單</a></div></article>"##,
        label(row, "kind", "合成語句"),
        status(row),
        label(row, "card", "待確認"),
        label(row, "turn", "待確認"),
        label(row, "role", "未標示"),
        seconds(row),
        millis(row, "elapsed_ms"),
        playback(row, id, ready),
        compare(row, id, false),
        proof(row)
    )
}

fn live_result(t: &Value, rows: &[Value]) -> String {
    let mut s = String::from(
        r#"<section class="al-panel al-current" aria-labelledby="al-now" data-audio-live>
<h2 id="al-now">本次單句重測</h2><p class="al-caption">重測只顯示在此處，首次辨識紀錄和整批計數保持不變。</p>"#,
    );
    if let Some(reason) = t["error"].as_str().filter(|v| !v.trim().is_empty()) {
        s.push_str(&format!(
            r#"<p class="al-note" role="alert">這次未完成辨識。{}</p>"#,
            e(reason)
        ));
    } else {
        let selected = IDS
            .iter()
            .find(|id| t["id"] == **id)
            .and_then(|&id| find(rows, id).map(|row| (id, row)));
        match selected{
            Some((id,row)) if t["reference"]==row["reference"]&&t["role"]==row["role"]&&
                hash(t).is_some()&&hash(t)==hash(row)=>{
                s.push_str(&format!(r##"<div class="al-line"><b>{id} · {}</b>{}</div>
<p class="al-caption">本次辨識耗時 {} · 已對照同一個音檔的 SHA-256</p>{}
<p class="al-review"><b>首次轉寫</b>　{}</p><a class="al-link" href="#al-{id}">回查 {id} 首次紀錄</a>"##,
                    label(t,"role","未標示"),status(t),millis(t,"elapsed_ms"),compare(t,id,true),label(row,"text","未取得文字")));
            }
            _=>s.push_str(r#"<p class="al-note" role="alert">無法將這次結果與同一份腳本和音檔配對，請重新核對本機檔案。</p>"#)
        }
    }
    s.push_str("</section>");
    s
}

fn questions(items: &Value, empty: &str) -> String {
    let Some(questions) = items.as_array() else {
        return String::from(r#"<p class="al-caption">尚未提供核對紀錄。</p>"#);
    };
    if questions.is_empty() {
        return format!(r#"<p class="al-caption">{}</p>"#, e(empty));
    }
    let mut html = String::from("<ul>");
    for q in questions {
        let note = q
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("內容待確認");
        html.push_str(&format!("<li>{}</li>", e(note)));
    }
    html.push_str("</ul>");
    html
}

fn effects(report: &Value, rows: &[Value]) -> String {
    let cases = report["effects"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut out = String::from(
        r#"<details id="al-impact" class="al-expand al-effects" data-audio-effects>
<summary>辨識錯字會怎麼影響交班？</summary>
<p>把首次轉寫和合成腳本分別套用同一套 Rust 交班規則，比較每題能保留的資訊和下一步該查什麼。點選句碼可回看原句及辨識結果。</p>
<p>兩欄都沿用腳本指定的講者。「首次轉寫」只在差異限於一般句讀或空白時，先還原這些格式再檢查。字詞和數量差異保留原樣。「依合成腳本還原」則直接用腳本原句比對。</p>
<p class="al-caption">依腳本還原只是合成資料對照，未經真人校對。本區未執行摘要模型、未有人員簽認，也未寫入床位。</p>"#,
    );
    let mut count = 0;
    for id in ["G01", "G09", "G10"] {
        let Some(item) = find(cases, id) else {
            continue;
        };
        count += 1;
        let mut source_links = String::new();
        for token in item["ids"]
            .as_str()
            .unwrap_or("")
            .split(['、', ',', '，'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if IDS.contains(&token) && find(rows, token).is_some() {
                source_links.push_str(&format!(r##"<a class="al-link" href="#al-{token}" aria-label="回查 {id} 的 {token}">{token}</a>"##));
            } else {
                source_links.push_str(&format!(
                    r#"<span class="al-caption">{} · 句碼待確認</span>"#,
                    e(token)
                ));
            }
        }
        out.push_str(&format!(
            r#"<section class="al-effect" data-audio-effect="{id}" aria-labelledby="al-effect-{id}">
<header class="al-line"><h3 id="al-effect-{id}"><span class="al-id">{id}</span> 核對交班內容</h3>
<nav class="al-nav" aria-label="{id} 的音訊來源">{source_links}</nav></header>
<p class="al-caption">{}</p>
<div class="al-pair">
<div><h4>採用首次轉寫</h4><p class="al-known" data-audio-known>{}</p>
<b>需要核對</b>{}</div>
<div><h4>依合成腳本還原</h4><p class="al-known" data-audio-corrected>{}</p>
<b>還原後仍待確認</b>{}</div></div></section>"#,
            label(item, "note", "僅比較這題的合成輸入。"),
            label(item, "known", "暫無可帶入交班的已知資訊。"),
            questions(&item["pending"], "本次沒有另列疑點，仍須人工覆核。"),
            label(item, "corrected", "尚無腳本還原後的可用摘要。"),
            questions(&item["outstanding"], "沒有另列待確認項目，仍須人工覆核。")
        ));
    }
    if count == 0 {
        out.push_str(r#"<p class="al-caption">尚未取得可核對的影響比較。</p>"#);
    }
    out.push_str("</details>");
    out
}

fn results(report: &Value, live: Option<&Value>) -> String {
    let rows = report["segments"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut html = format!(
        r#"<div class="al-lab" data-audio-lab="report">{}"#,
        header()
    );
    if let Some(result) = live {
        html.push_str(&live_result(result, rows));
    }
    html.push_str(&stats(report, rows));
    let ready = report["ready"] == true;
    let mut buttons = String::new();
    let mut cards = String::new();
    for id in IDS {
        if let Some(row) = find(rows, id) {
            buttons.push_str(&format!(
                r##"<a href="#al-{id}" aria-label="查看 {id} {}">{id}</a>"##,
                label(row, "kind", "合成語句")
            ));
            cards.push_str(&saved(row, id, ready));
        }
    }
    if !buttons.is_empty() {
        html.push_str(&format!(
            r#"<nav class="al-index" aria-label="語句清單" id="al-list">{buttons}</nav>"#
        ));
    }
    html.push_str(&cards);
    html.push_str(&effects(report, rows));
    html.push_str(model_info());
    html.push_str(&exit_links());
    html.push_str(r#"<a class="al-back" href="/audio-lab">返回示範同意頁</a></div>"#);
    html
}

pub fn page(
    user: Role,
    sver: usize,
    report: &Value,
    consent: bool,
    live: Option<&Value>,
) -> String {
    let html = if user != Role::Outgoing {
        String::from(
            r#"<section class="al-lab" data-audio-lab="denied"><h1>限交班護理師使用</h1><p>請以交班護理師身分進入合成語音演練。</p></section>"#,
        )
    } else if !consent {
        entry()
    } else {
        results(report, live)
    };
    shell(
        Portal::Front,
        Some(user),
        "samples",
        HEADING,
        "合成語音",
        sver,
        None,
        &html,
    )
}
#[cfg(test)]
mod tests;
