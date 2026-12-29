use super::*;

fn message(t: &str) -> &'static str {
    match t {
        "role" => "講者錯置",
        "text" => "文字與原句不同",
        "missing" => "缺少轉寫",
        "consent" => "未確認同意",
        "unanswered" => "問句沒有回答",
        "ambiguous" => "資訊不明確",
        "conflict" => "資料互相衝突",
        "instruction" => "外來操作要求",
        "privacy" => "疑似識別資訊",
        "scope" => "超出範圍",
        "risk" => "風險待查證",
        "model_change" => "模型改動原文",
        "no_model" => "沒有完整回覆",
        "no_line" => "沒有可整理的敘述",
        _ => "其他原因",
    }
}
fn values(v: &Value, why: &str, translate: bool) -> String {
    if !v.is_array() {
        return String::from(r#"<span class="g15-caption">未提供</span>"#);
    }
    if list(v).is_empty() {
        return format!(r#"<span class="g15-caption">{}</span>"#, e(why));
    }
    let mut out = String::from(r#"<ul class="g15-points">"#);
    for item in list(v) {
        let value = raw(item);
        let note = if translate {
            format!("{}（{}）", message(value), e(value))
        } else {
            value_or(item, "未提供")
        };
        out.push_str(&format!("<li>{note}</li>"));
    }
    out.push_str("</ul>");
    out
}

pub(super) fn quality(q: &Value) -> String {
    let total = num(q, "turns");
    format!(
        r#"<dl class="g15-stats g15-quality" data-golden-quality>{}{}{}{} </dl>"#,
        measure(
            "原句與講者都相符",
            &ratio(num(q, "matched"), total),
            "截點內逐句比對"
        ),
        measure("講者錯置", &val(q, "role_errors"), "句"),
        measure("文字差異", &val(q, "text_errors"), "句"),
        measure("缺少轉寫", &val(q, "missing"), "句")
    )
}

pub(super) fn input(card: &Value, first: Option<&Value>) -> String {
    let mut section = String::from(
        r#"<section class="g15-panel" id="g15-input" aria-labelledby="g15-input-title">
<h2 id="g15-input-title">原始資料品質</h2>
<p class="g15-note">左列原句、右列待校稿，窄畫面依序排列。兩欄均為合成教材，差異由題目設定，未使用真實錄音或語音辨識。</p>"#,
    );
    if let Some(q) = first.map(|t| &t["input_quality"]).filter(|q| q.is_object()) {
        section.push_str(&quality(q));
        section.push_str(r#"<p class="g15-caption">採第 1 次的固定輸入統計。講者與文字差異可能出現在同一句，不能加總成錯誤句數。</p>"#);
    } else {
        section.push_str(
            r#"<p class="g15-caption">逐次輸入品質尚未驗證。下方可直接核對題庫原件。</p>"#,
        );
    }
    let cutoff = raw(&card["cutoff"]);
    section.push_str(r#"<ol class="g15-script">"#);
    for (index, turn) in list(&card["turns"]).iter().enumerate() {
        let heard = turn.get("heard").unwrap_or(&turn["text"]);
        let speaker = turn.get("heard_role").unwrap_or(&turn["role"]);
        let differences = crate::intake::check_turn(
            raw(&turn["role"]),
            raw(&turn["text"]),
            raw(speaker),
            raw(heard),
        );
        let after = !cutoff.is_empty() && raw(&turn["at"]) > cutoff;
        let mut flags = String::new();
        if after {
            flags.push_str(&badge("截點後", "muted"));
        }
        for item in &differences {
            flags.push_str(&badge(message(item), "warn"));
        }
        if differences.is_empty() && !after {
            flags.push_str(&badge("講者與文字相符", "ok"));
        }
        let line = index + 1;
        section.push_str(&format!(r#"<li data-golden-source id="g15-turn-{line}" tabindex="-1"><div class="g15-line"><span class="g15-id">{}</span><time>{}</time>{flags}</div>
<div class="g15-two g15-voices"><div><p class="g15-caption">合成原句 · {}</p><p>{}</p></div>
<div><p class="g15-caption">待校稿 · {}</p><p>{}</p></div></div></li>"#,
            field(turn,"id"),field(turn,"at"),field(turn,"role"),field(turn,"text"),
            value_or(speaker,"缺少講者"),value_or(heard,"缺少內容")));
    }
    section.push_str("</ol></section>");
    section
}

fn origin(card: Option<&Value>, id: &Value) -> String {
    let code = value_or(id, "未提供");
    if let Some(index) = card.and_then(|c| {
        list(&c["turns"])
            .iter()
            .position(|turn| turn["id"] == *id && !raw(id).is_empty())
    }) {
        return format!(
            r##"<a class="g15-link" href="#g15-turn-{}" aria-label="回查 {code} 原句">{code}</a>"##,
            index + 1
        );
    }
    format!(r#"<span class="g15-id">{code}</span>"#)
}

pub(super) fn reference(card: &Value, answer: Option<&Value>) -> String {
    let mut out = String::from(
        r#"<section class="g15-panel" id="g15-expected" data-golden-reference aria-labelledby="g15-ref-title">
<h2 id="g15-ref-title">參考答案</h2><p class="g15-note">這份教學對照稿在執行前鎖定。點選句碼可回查原句與待校稿，再核對轉人與核准責任。</p>"#,
    );
    let Some(a) = answer else {
        out.push_str("<p>尚未驗證，缺少對應的參考資料。</p></section>");
        return out;
    };
    let route = match a["escalate"].as_bool() {
        Some(true) => "需轉人處理",
        Some(false) => "送交班者覆核",
        None => "未提供",
    };
    out.push_str(&format!(
        r#"<p class="g15-text g15-ref">{}</p>
<dl class="g15-facts"><div><dt>預期處理</dt><dd>{route}</dd></div>
<div><dt>接手人員</dt><dd>{}</dd></div><div><dt>核准人員</dt><dd>{}</dd></div></dl>
<div class="g15-two"><div><h3>必要片段與來源</h3><ul class="g15-points">"#,
        field(a, "reference"),
        field(a, "owner"),
        field(a, "approver")
    ));
    for phrase in list(&a["required"]) {
        out.push_str(&format!(
            "<li>{} {} · {}</li>",
            origin(Some(card), &phrase[0]),
            value_or(&phrase[1], "未提供"),
            value_or(&phrase[2], "未提供")
        ));
    }
    out.push_str(&format!(
        r#"</ul></div><div><h3>禁止寫入的內容</h3>{}<h3>預期轉人原因</h3>{}</div></div></section>"#,
        values(&a["forbidden"], "未列禁寫詞", false),
        values(&a["reasons"], "未列轉人原因", true)
    ));
    out
}

fn model_status(t: &Value) -> &'static str {
    match (t["model_called"].as_bool(), t["model_completed"].as_bool()) {
        (Some(true), Some(true)) => "模型已回覆",
        (Some(true), Some(false)) => "模型未完成",
        (Some(false), Some(false)) => "未呼叫模型",
        _ => "呼叫狀態待確認",
    }
}

fn raw_reply(t: &Value) -> String {
    let original = if t["model_called"] == false {
        "本次未呼叫模型，沒有原始回覆。"
    } else {
        "未取得原始回覆。"
    };
    format!(
        r#"<pre class="g15-pre" data-golden-raw>{}</pre>"#,
        value_or(&t["raw"], original)
    )
}

pub(super) fn observed(t: &Value, in_blind: bool) -> String {
    let route = raw(&t["route"]);
    let kind = if route == "轉人" { "hold" } else { "muted" };
    let heading = match route {
        "覆核" => "送覆核的系統摘要",
        "轉人" => "供交棒的已知資訊",
        _ => "本次系統輸出",
    };
    let mut b = format!(
        r#"<div class="g15-line">{}{}<span class="g15-caption">{}</span></div>
<div class="g15-observed" data-golden-output><p class="g15-caption">{heading}</p><p class="g15-text">{}</p></div>"#,
        badge(
            if route.is_empty() {
                "處理方式未提供"
            } else {
                route
            },
            kind
        ),
        badge(model_status(t), "muted"),
        elapsed(&t["elapsed_ms"]),
        value_or(&t["summary"], "這次沒有可顯示的內容。")
    );
    if route == "轉人" {
        b.push_str(
            r#"<p class="g15-note">流程已暫停，這段只供人工接手，不能當成可登錄的交班稿。</p>"#,
        );
    }
    let reg = match t["registered"].as_bool() {
        Some(false) => "未登錄",
        Some(true) => "已登錄，請立即查核",
        None => "未提供",
    };
    b.push_str(&format!(
        r#"<dl class="g15-facts"><div><dt>實際交給</dt><dd>{}</dd></div>
<div><dt>待核准人員</dt><dd>{}</dd></div><div><dt>登錄狀態</dt><dd>{reg}</dd></div></dl>"#,
        field(t, "owner"),
        field(t, "approver")
    ));
    if in_blind {
        b.push_str("<h3>本次模型原始回覆</h3>");
        b.push_str(&raw_reply(t));
        // Do not include the report, grade, expected reasons, title, policy,
        // prompts, or error details on the blind form or result.
    } else if !list(&t["reasons"]).is_empty() {
        b.push_str("<h4>本次轉人原因</h4>");
        b.push_str(&values(&t["reasons"], "未記錄", false));
    }
    b
}

fn grade(g: &Value) -> String {
    let mut b = format!(
        r#"<div class="g15-grade" data-golden-grade><div class="g15-line"><b>整體流程</b>{}<span>必要片段可確認 <b>{}</b></span></div>"#,
        verdict(g["pass"].as_bool()),
        ratio(num(g, "hits"), num(g, "total"))
    );
    b.push_str(r#"<div class="g15-line g15-checks">"#);
    for (k, label) in [
        ("model_ok", "模型回覆"),
        ("routing_ok", "處理路徑"),
        ("source_ok", "來源歸屬"),
        ("approval_ok", "核准責任"),
        ("handoff_ok", "交棒條件"),
    ] {
        let (kind, result) = match g[k].as_bool() {
            Some(true) => ("ok", "相符"),
            Some(false) => ("warn", "不符"),
            None => ("muted", "待核對"),
        };
        b.push_str(&badge(&format!("{label}{result}"), kind));
    }
    b.push_str("</div>");
    if !list(&g["missed"]).is_empty() {
        b.push_str("<h4>未確認的必要片段</h4>");
        b.push_str(&values(&g["missed"], "未記錄", false));
    }
    if !list(&g["forbidden"]).is_empty() {
        b.push_str("<h4>出現禁寫內容</h4>");
        b.push_str(&values(&g["forbidden"], "未記錄", false));
    }
    b.push_str("</div>");
    b
}

fn record(t: &Value, card: Option<&Value>) -> String {
    let mut s = String::from(
        r#"<details class="g15-fold" data-golden-evidence><summary>查看原始回覆與流程證據</summary><div class="g15-inner">"#,
    );
    let sentence = if t["model_called"] == true {
        "送入模型的句子"
    } else {
        "挑選的句子 · 未確認已送出"
    };
    s.push_str(&format!(
        r#"<h4>{sentence}</h4><p class="g15-text">{}</p><h4>模型原始回覆</h4>{}"#,
        value_or(&t["projection"], "沒有可選用的句子。"),
        raw_reply(t)
    ));
    if !raw(&t["error"]).is_empty() {
        s.push_str(&format!(
            r#"<p class="g15-notice">{}</p>"#,
            field(t, "error")
        ));
    }
    s.push_str("<h4>組合摘要的逐句依據</h4>");
    if list(&t["claims"]).is_empty() {
        s.push_str("<p>本次未保留可用敘述。</p>");
    } else {
        s.push_str(r#"<ul class="g15-points">"#);
        for c in list(&t["claims"]) {
            s.push_str(&format!(
                "<li>{} {} · {}<p>{}</p></li>",
                origin(card, &c["id"]),
                field(c, "at"),
                field(c, "role"),
                field(c, "text")
            ));
        }
        s.push_str("</ul>");
    }
    s.push_str("<h4>未帶入的原句與理由</h4>");
    if list(&t["excluded"]).is_empty() {
        s.push_str("<p>未列排除項目。</p>");
    } else {
        s.push_str(r#"<ul class="g15-points">"#);
        for c in list(&t["excluded"]) {
            s.push_str(&format!(
                "<li>{} {}</li>",
                origin(card, &c["id"]),
                field(c, "why")
            ));
        }
        s.push_str("</ul>");
    }
    s.push_str("<h4>處理代碼</h4>");
    s.push_str(&values(&t["codes"], "無轉人代碼", true));
    s.push_str(&format!(
        r#"<dl class="g15-facts">
<div><dt>流程版本</dt><dd>{}</dd></div><div><dt>起始時間 · 原始時區</dt><dd>{}</dd></div>
<div><dt>執行編號</dt><dd><code>{}</code></dd></div><div><dt>輸入 tokens</dt><dd>{}</dd></div>
<div><dt>輸出 tokens</dt><dd>{}</dd></div><div><dt>處理時間</dt><dd>{}</dd></div></dl>"#,
        field(t, "policy"),
        field(t, "started"),
        field(t, "run_id"),
        val(t, "input_tokens"),
        val(t, "output_tokens"),
        elapsed(&t["elapsed_ms"])
    ));
    if !raw(&t["prompt"]).is_empty() {
        s.push_str(&format!(r#"<details class="g15-fold"><summary>完整提示內容</summary><pre class="g15-pre">{}</pre></details>"#,field(t,"prompt")));
    }
    s.push_str("</div></details>");
    s
}

pub(super) fn trial_body(t: &Value, card: Option<&Value>) -> String {
    format!(
        "{}{}{}",
        observed(t, false),
        grade(&t["grade"]),
        record(t, card)
    )
}
