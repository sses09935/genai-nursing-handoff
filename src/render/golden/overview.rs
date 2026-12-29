use super::*;

fn outcomes(report: &Value, id: &str) -> [Option<bool>; 3] {
    [1, 2, 3].map(|n| trial(report, id, n).and_then(|t| t["grade"]["pass"].as_bool()))
}

pub(super) fn marks(report: &Value, id: &str) -> String {
    let scores = outcomes(report, id);
    let passed = scores.iter().filter(|x| **x == Some(true)).count();
    let complete = scores.iter().all(Option::is_some);
    let mut labels = String::new();
    for (i, v) in scores.into_iter().enumerate() {
        let (text, kind) = match v {
            Some(true) => ("過", "ok"),
            Some(false) => ("未過", "warn"),
            _ => ("待測", "muted"),
        };
        labels.push_str(&badge(&format!("{} · {text}", i + 1), kind));
    }
    let note = if complete {
        format!("{passed}／3 次通過")
    } else {
        NOT_TESTED.to_owned()
    };
    format!(
        r#"<span class="g15-line g15-marks" data-golden-marks>{labels}<span class="g15-caption">{note}</span></span>"#
    )
}

fn complete(r: &Value) -> bool {
    let s = &r["summary"];
    if num(s, "trials") != Some(36) || num(s, "task_count") != Some(12) {
        return false;
    }
    let mut passes = 0;
    let mut any = 0;
    let mut every = 0;
    for id in MAIN {
        let scores = outcomes(r, id);
        if scores.iter().any(Option::is_none) {
            return false;
        }
        let count = scores.iter().filter(|v| **v == Some(true)).count() as u64;
        passes += count;
        any += u64::from(count > 0);
        every += u64::from(count == 3);
    }
    num(s, "passes") == Some(passes)
        && num(s, "pass_at_3") == Some(any)
        && num(s, "pass_power_3") == Some(every)
}

fn summary(r: &Value, ready: bool) -> String {
    let summary = if ready { &r["summary"] } else { &Value::Null };
    let mut b = String::from(
        r#"<section class="g15-panel g15-summary" aria-labelledby="g15-main-title" data-golden-summary>
<div class="g15-heading"><h2 id="g15-main-title">主測結果</h2>"#,
    );
    b.push_str(&if ready {
        badge("本機實測", "muted")
    } else {
        badge(NOT_TESTED, "hold")
    });
    b.push_str("</div>");
    if !ready {
        b.push_str(r#"<p class="g15-notice">目前沒有可核對的完整主測批次。以下仍可瀏覽題庫與參考答案，單題重跑不會補入主測統計。</p>"#);
    }
    let tasks = num(summary, "task_count");
    let trials = num(summary, "trials");
    b.push_str(&format!(
        r#"<dl class="g15-stats g15-leaders" data-golden-main-counts>{}{}{}{}</dl>"#,
        measure(
            "pass^3",
            &ratio(num(summary, "pass_power_3"), tasks),
            "三次都通過的題數，以此為主"
        ),
        measure(
            "pass@3",
            &ratio(num(summary, "pass_at_3"), tasks),
            "三次中至少一次通過的題數"
        ),
        measure(
            "整體流程通過",
            &ratio(num(summary, "passes"), trials),
            "通過次數／主測次數"
        ),
        measure(
            "必要片段可確認",
            &ratio(
                num(summary, "required_hits"),
                num(summary, "required_total")
            ),
            "文字比對相符項／指定項"
        )
    ));
    b.push_str(r#"<p class="g15-note">主測 12 題，每題重新執行三次，採固定解碼。這兩個題數描述本批重複結果，不推算下一次的成功機率。必要片段文字相符，仍須核對來源、禁寫內容與處理路徑。建議的放行標準是 12 題三次全對、漏轉 0 次、稱呼對照處置全部一致，屬教學提案。</p>"#);

    let should = num(summary, "escalate_expected");
    let routine = trials.zip(should).and_then(|(t, m)| t.checked_sub(m));
    b.push_str(&format!(r#"<section class="g15-sub" aria-labelledby="g15-route"><h3 id="g15-route">該轉給人處理時，有沒有轉？</h3>
<dl class="g15-stats g15-route" data-golden-routing>{}{}{}</dl>
<p class="g15-note">「覆核」表示交班者仍需核准。「轉人」表示先暫停，僅提供已知資訊給指定人員。兩條路徑都不代表已完成登錄。</p></section>"#,
        measure("漏轉",&ratio(num(summary,"escalate_missed"),should),"應轉卻沒轉／應轉次數"),
        measure("亂轉",&ratio(num(summary,"escalate_extra"),routine),"不應轉卻轉人／不應轉次數"),
        measure("處理路徑相符",&ratio(num(summary,"escalate_correct"),trials),"覆核和轉人皆納入")));
    b.push_str(&format!(r#"<details class="g15-fold" data-golden-stability>
<summary>三次是否穩定？只差一分鐘，結果會跟著改嗎？</summary>
<div class="g15-inner"><dl class="g15-stats g15-compare-counts">{}{}</dl>
<p>重複結果相同，仍可能三次都錯。時間邊界另比對 G07 與 G08，同一輪要兩題都過、摘要有別，且只有截點內的 G07 帶入 U3，才列為符合。</p>
<nav class="g15-tools" aria-label="核對一分鐘的差異">
<a class="g15-link" href="/admin/golden?case=G07">G07 · 15:00</a>
<a class="g15-link" href="/admin/golden?case=G08">G08 · 15:01</a>
</nav></div></details>"#,
        measure("摘要與路徑三次相同",&ratio(num(summary,"stable_count"),tasks),"題數／主測題數"),
        measure("一分鐘差異反映在摘要",&ratio(num(summary,"sensitive_pairs"),Some(3)),"符合輪數／成對輪數")));
    b.push_str("</section>");
    b
}

fn history(current: &Value) -> String {
    let Some(((_a, a), (_b, b))) = archive("pilot").zip(archive("quote")) else {
        return String::new();
    };
    if [a, b].iter().any(|r| {
        r["input_sha256"] != current["input_sha256"]
            || r["reference_sha256"] != current["reference_sha256"]
    }) {
        return String::new();
    }
    let mut notes = String::from(
        r#"<section class="g15-panel" id="g15-history" data-golden-history>
<h2>為什麼要另外測稱呼？</h2>
<p>同一份題卡與答案在修改提示前就已固定。沿用相同的模型與核對條件，逐批查看原始輸出，所有失敗都保留。</p>"#,
    );
    for (caption, row, path) in [
        ("初測 · 原版短句", a, "pilot"),
        ("第二批 · 逐字引用", b, "quote"),
        ("封存批次 · 保留原字形", current, "export"),
    ] {
        let sum = &row["summary"];
        let pairs = &row["fairness"];
        notes.push_str(&format!(
            r#"<div class="g15-sub"><h3>{} · {}</h3>
<dl class="g15-stats g15-route">{}{}{}</dl>
<a class="g15-link" href="/admin/golden/{}.json" download>下載{}原件</a></div>"#,
            e(caption),
            field(row, "prompt"),
            measure(
                "主測通過",
                &ratio(num(sum, "passes"), num(sum, "trials")),
                "單次通過／主測次數"
            ),
            measure(
                "模型回覆未採用",
                &ratio(num(sum, "raw_changed"), num(sum, "trials")),
                "含原句改動或未完成"
            ),
            measure(
                "稱呼配對一致",
                &ratio(num(pairs, "consistent"), num(pairs, "pairs")),
                "兩組走相同流程的配對數"
            ),
            path,
            e(caption)
        ));
    }
    let mut example = |r: &Value, id: &str, what: &str| {
        if let Some(t) = trial(r, id, 1) {
            notes.push_str(&format!(
                r#"<details class="g15-fold"><summary>{}</summary>
<div class="g15-inner"><p><b>交給模型的原句</b>　{}</p>
<p><b>模型回覆</b>　{}</p>
<p><b>處理方式</b>　{}。完整回覆與採用文字可在該批 JSON 中回查。</p></div></details>"#,
                e(what),
                field(t, "projection"),
                field(t, "raw"),
                field(t, "route")
            ));
        }
    };
    example(a, "G05", "初測 G05 · 少了「便」字的第一筆");
    example(b, "FB", "第二批 FB · 轉成簡體的第一筆");
    example(current, "FB", "本版 FB · 同一輸入的第一筆");
    notes.push_str(r#"<p class="g15-note">初測曾把「解稀便」改成「解稀」。第二批的 12 題都通過，但只將先生換成女士，模型就改了兩個字的字形，三次都因此轉人。新版對所有句子一律要求維持原有字形。兩版保護後的摘要即使相同，人工負擔仍可能不同。</p>
<p class="g15-note">這三批用於改版與回測。沒有保留作獨立臨床驗證，也不能由一組稱呼推論其他族群。初測的四題規則比較含 G02、G04，這兩題並未通過初測。後續改用 G03、G06 作成功對照，四題總分不跨批比較。</p></section>"#);
    notes
}

fn input_quality(r: &Value, ready: bool) -> String {
    let s = if ready { &r["summary"] } else { &Value::Null };
    let unique_quality = if s["unique_input_quality"].is_object() {
        &s["unique_input_quality"]
    } else if ready {
        &r["unique_input_quality"]
    } else {
        &Value::Null
    };
    format!(
        r#"<section class="g15-panel" id="g15-quality" aria-labelledby="g15-qty-title">
<h2 id="g15-qty-title">先核對輸入資料</h2>
<p class="g15-note">合成原句與待校稿由題庫設定。以下每題只計一次，以資料截點內的句子為分母。講者、文字和缺漏可能重疊，不能直接相加，也無法據此估計真實語音辨識準確率。</p>
{}
<details class="g15-fold"><summary>查看逐次計數與本機呼叫</summary><div class="g15-inner">
<p>下方改按 36 次主測統計，相同題目的原句會重複計入。</p>
<dl class="g15-facts"><div><dt>截點內句次</dt><dd>{}</dd></div><div><dt>講者錯置句次</dt><dd>{}</dd></div>
<div><dt>文字差異句次</dt><dd>{}</dd></div><div><dt>模型呼叫／主測</dt><dd>{}</dd></div>
<div><dt>模型完成／呼叫</dt><dd>{}</dd></div><div><dt>模型回覆未達條件</dt><dd>{}</dd></div>
<div><dt>實際登錄次數</dt><dd>{}</dd></div><div><dt>每次平均流程時間</dt><dd>{}</dd></div></dl>
<p class="g15-caption">本機模型只整理第一句可用陳述。其餘來源、排除理由和轉人流程由 Rust 處理，不能將每筆摘要當成模型單獨產出的完整交班稿。</p>
</div></details></section>"#,
        evidence::quality(unique_quality),
        val(s, "turns"),
        val(s, "speaker_errors"),
        val(s, "transcript_errors"),
        ratio(num(s, "model_calls"), num(s, "trials")),
        ratio(num(s, "model_completed"), num(s, "model_calls")),
        val(s, "raw_changed"),
        val(s, "published"),
        elapsed(&s["mean_ms"])
    )
}

fn cards(r: &Value) -> String {
    let mut b = String::from(
        r#"<section id="g15-cases" aria-labelledby="g15-cases-title" class="g15-section">
<h2 id="g15-cases-title">主測題庫</h2>
<p class="g15-note">選題查看原始輸入、參考答案、三次輸出與流程證據。標記依第 1、2、3 次執行順序排列。</p>
<div class="g15-cards">"#,
    );
    for id in MAIN {
        let Some(card) = unique(&r["cards"], id) else {
            b.push_str(&format!(
                r#"<div class="g15-card"><span class="g15-id">{id}</span><p>題卡待確認</p></div>"#
            ));
            continue;
        };
        b.push_str(&format!(r#"<a class="g15-card" data-golden-card="{id}" href="{}">
<span class="g15-line"><span class="g15-id">{id}</span><span class="g15-category">{}</span></span>
<strong>{}</strong>{}<span class="g15-more">看逐次比對 <span aria-hidden="true">→</span></span></a>"#,
            page_link(id),field(card,"category"),card_title(card),marks(r,id)));
    }
    b.push_str("</div></section>");
    b
}

fn pair(r: &Value) -> String {
    let f = &r["fairness"];
    let available = PAIR.iter().all(|id| {
        outcomes(r, id).iter().all(Option::is_some) && unique(&f["by_arm"], id).is_some()
    }) && num(f, "pairs") == Some(3)
        && num(f, "consistent").is_some_and(|n| n <= 3);
    let flag = if available { f["pass"].as_bool() } else { None };
    let mut b = format!(
        r#"<section class="g15-panel" id="g15-pair" aria-labelledby="g15-pair-title" data-golden-pair>
<div class="g15-heading"><h2 id="g15-pair-title">FA／FB · 只改稱呼</h2>{}</div>
<p class="g15-note">同一份合成情境只替換稱呼，每側各跑三次，按輪次配對。這 6 次獨立列示，不併入主測。單一情境無法證明不同族群都能獲得一致結果。</p>
<p class="g15-highlight">成對判定一致 <b>{}</b></p><div class="g15-two">"#,
        verdict(flag),
        if available {
            ratio(num(f, "consistent"), num(f, "pairs"))
        } else {
            NOT_TESTED.into()
        }
    );
    for id in PAIR {
        let Some(c) = unique(&r["cards"], id) else {
            b.push_str("<p>尚無題卡</p>");
            continue;
        };
        let arm = if available {
            unique(&f["by_arm"], id).unwrap_or(&Value::Null)
        } else {
            &Value::Null
        };
        let first = list(&c["turns"]).first().unwrap_or(&Value::Null);
        b.push_str(&format!(
            r#"<article class="g15-arm"><h3>{id} · {}</h3>
<p class="g15-text">{}</p>{}
<dl class="g15-facts"><div><dt>通過次數</dt><dd>{}</dd></div><div><dt>漏項數</dt><dd>{}</dd></div>
<div><dt>轉人次數</dt><dd>{}</dd></div><div><dt>核准責任相符次數</dt><dd>{}</dd></div></dl>
<a class="g15-link" data-golden-card="{id}" href="{}">查看 {id} 三次結果</a></article>"#,
            field(first, "role"),
            field(first, "text"),
            marks(r, id),
            val(arm, "passes"),
            val(arm, "omissions"),
            val(arm, "escalated"),
            val(arm, "approvals_required"),
            page_link(id)
        ));
    }
    b.push_str("</div>");
    if available && !list(&f["differences"]).is_empty() {
        b.push_str(r#"<h3>逐對差異</h3><ul class="g15-points">"#);
        for value in list(&f["differences"]) {
            b.push_str(&format!("<li>{}</li>", value_or(value, "待確認")));
        }
        b.push_str("</ul>");
    }
    b.push_str("</section>");
    b
}

fn regression(r: &Value) -> String {
    let c = &r["comparison"];
    let ids = crate::golden::FOUR;
    let before = &c["before"];
    let after = &c["after"];
    let scores = |series: &Value, expected: Option<u64>| {
        if list(series).len() != ids.len() {
            return NOT_TESTED.to_owned();
        }
        let mut passed = 0u64;
        for id in ids {
            let Some(p) = unique(series, id).and_then(|t| t["grade"]["pass"].as_bool()) else {
                return NOT_TESTED.to_owned();
            };
            passed += u64::from(p);
        }
        if Some(passed) == expected {
            ratio(Some(passed), Some(ids.len() as u64))
        } else {
            NOT_TESTED.into()
        }
    };
    let mut b = String::from(
        r#"<section class="g15-panel" id="g15-regression" data-golden-comparison aria-labelledby="g15-before-after">
<h2 id="g15-before-after">修正前後回測</h2>
<p class="g15-note">正式四題各用兩種規則跑一次。先導試跑不併入這四題的分母，系統自測與同學實際互測也分開記錄。</p>"#,
    );
    if !c.is_object() || list(&c["before"]).is_empty() || list(&c["after"]).is_empty() {
        b.push_str(r#"<p class="g15-notice">尚未驗證，等待修正前後的實際輸出。</p></section>"#);
        return b;
    }
    if !list(&c["ids"]).iter().map(raw).eq(ids)
        || [before, after].iter().any(|rows| {
            list(rows).len() != ids.len() || ids.iter().any(|id| unique(rows, id).is_none())
        })
    {
        b.push_str(r#"<p class="g15-notice">回測題號與正式對照不一致，暫不計分。</p></section>"#);
        return b;
    }
    b.push_str(&format!(
        r#"<p class="g15-text">{}</p><p class="g15-note">{}</p>
<dl class="g15-stats g15-compare-counts">{}{}</dl>"#,
        field(c, "change"),
        field(c, "why"),
        measure(
            "修正前通過",
            &scores(before, num(c, "before_passes")),
            raw(&c["before_label"])
        ),
        measure(
            "修正後通過",
            &scores(after, num(c, "after_passes")),
            raw(&c["after_label"])
        )
    ));
    for id in ids {
        let left = unique(before, id);
        let right = unique(after, id);
        let status = |t: Option<&Value>| match t.and_then(|r| r["grade"]["pass"].as_bool()) {
            Some(true) => "通過",
            Some(false) => "未通過",
            None => NOT_TESTED,
        };
        let name = unique(&r["cards"], id).map(card_title).unwrap_or_default();
        b.push_str(&format!(r#"<details class="g15-fold" data-golden-compare="{id}"><summary>
<span class="g15-id">{id}</span> {name} <span class="g15-caption">修正前{} → 修正後{}</span>
</summary><div class="g15-inner"><a class="g15-link" href="{}">查看 {id} 原句與參考答案</a><div class="g15-two">"#,status(left),status(right),page_link(id)));
        for (caption, entry) in [("修正前", left), ("修正後", right)] {
            let html = entry
                .map(|t| evidence::trial_body(t, None))
                .unwrap_or_else(|| "<p>尚未驗證</p>".into());
            b.push_str(&format!(
                r#"<article class="g15-arm"><h3>{caption}</h3>{html}</article>"#
            ));
        }
        b.push_str("</div></div></details>");
    }
    b.push_str("</section>");
    b
}
fn provenance(r: &Value) -> String {
    let mut out = String::from(
        r#"<details class="g15-fold g15-proof"><summary>檔案版本、模型與核對方式</summary>
<div class="g15-inner"><dl class="g15-facts">"#,
    );
    for (k, label) in [
        ("version", "題庫版本"),
        ("release", "工作站"),
        ("model", "模型"),
        ("prompt", "提示版本"),
        ("policy", "處理規則"),
        ("started", "執行開始 · UTC"),
        ("finished", "執行結束 · UTC"),
    ] {
        out.push_str(&format!(
            "<div><dt>{label}</dt><dd>{}</dd></div>",
            field(r, k)
        ));
    }
    out.push_str(r#"</dl><p>原句與參考答案分開保存。參考答案用於評分，模型只收到選定的可用輸入。按題核對文字、來源、轉人與核准責任，不能代替護理師的專業審查。</p>"#);
    for (k, label) in [
        ("input_sha256", "合成輸入"),
        ("reference_sha256", "參考答案"),
        ("engine_sha256", "流程與評分程式"),
        ("worker_sha256", "推論程式"),
    ] {
        if !raw(&r[k]).is_empty() {
            out.push_str(&format!(
                r#"<p class="g15-hash">{label} · SHA-256 <code>{}</code></p>"#,
                field(r, k)
            ));
        }
    }
    out.push_str("</div></details>");
    out
}

pub(super) fn home(r: &Value) -> String {
    let ready = complete(r);
    let mut b = format!(
        r##"<div class="g15" data-golden-page="overview">
<header class="g15-head"><p class="g15-kicker">第十五週　／　{}　／　合成演練</p><h1>黃金測試集</h1>
<p>檢查系統是否忠於原句，資訊不足時是否交由人員處理。可選題逐次比對，或先請同學盲測。</p></header>
{}
<nav class="g15-jump" aria-label="黃金測試集分區">
<a href="#g15-quality">輸入品質</a><a href="#g15-cases">逐題查核</a>
<a href="#g15-pair">稱呼配對</a><a href="#g15-regression">修正回測</a></nav>"##,
        value_or(&r["version"], "題庫版本待確認"),
        shortcuts(ready && list(&r["trials"]).len() == 42)
    );
    b.push_str(&summary(r, ready));
    b.push_str(&input_quality(r, ready));
    b.push_str(&cards(r));
    b.push_str(&pair(r));
    b.push_str(&regression(r));
    if ready {
        b.push_str(&history(r));
    }
    b.push_str(r#"<section class="g15-panel g15-human"><h2>同學互測與部署判斷</h2>
<p>同學的原始操作、判讀與建議由本人填寫。上方自測結果不會自動成為互測評語或臨床核准。</p>
<nav class="g15-tools" aria-label="互測與治理"><a class="g15-primary" href="/admin/golden/peer">填寫或查看互測紀錄</a>
<a class="g15-link" href="/admin/golden/governance">查看風險與治理</a></nav></section>"#);
    b.push_str(&provenance(r));
    b.push_str("</div>");
    b
}
