use super::*;
use crate::{
    assessment::Batch,
    database::{self, Publication, Result},
    generation, governance, reports,
};
use std::path::Path;

pub fn filters(b: &Batch, path: &str) -> String {
    let modes = opts_html(
        &[("model", "B　指定模型"), ("template", "C　固定範本")],
        &b.mode,
    );
    format!(
        r#"<form class="v4-filters" action="{path}" method="get">
    <label>評估批次<input name="batch" required maxlength="36" value="{}"></label>
    <label>第幾輪<input name="attempt" type="number" min="1" max="9999" value="{}" required></label>
    <label>對照方式<select name="scope">{modes}</select></label>
    <button class="ac-outline" type="submit">載入批次</button></form>"#,
        e(&b.name),
        b.attempt
    )
}
fn mins(ms: Option<i64>) -> String {
    ms.map_or_else(
        || "未計時".into(),
        |x| format!("{:.2} 分", x as f64 / 60000.),
    )
}
fn arm(code: &str) -> &'static str {
    match code {
        "model" => "B 模型",
        "template" => "C 範本",
        _ => "A 人工",
    }
}
fn stamp(ms: Option<i64>) -> String {
    ms.map_or(String::new(), |v| {
        ISO8601::format_ms(v + 28_800_000)[..19].to_string()
    })
}

pub fn originals(pubs: &[Publication], mode: &str) -> String {
    if pubs.is_empty() {
        return p_cls("v4-muted", "這床還沒有 v4 封存稿，可手動登錄。");
    }
    let mut content = String::new();
    for p in pubs
        .iter()
        .filter(|p| p.run.engine == mode || p.run.engine == "manual")
    {
        let group = if p.run.engine == "manual" { "a" } else { "b" };
        let elapsed = p
            .human_ms
            .map_or(String::new(), |x| format!("{:.5}", x as f64 / 60_000.));
        let payload = serde_json::json!({
            "target":group,"engine":p.run.engine,"sourceVersion":p.source_version,"cutoff":p.cutoff,
            "startedAt":stamp(p.started_ms),"endedAt":stamp(p.ended_ms),"humanMinutes":elapsed,
            "initial":p.run.initial,"confirmed":p.confirmed,"modelVersion":p.run.model,"promptVersion":p.run.prompt,
            "fallback":matches!(p.run.status.as_str(),"fallback"|"timeout"),"status":p.run.status,
            "version":p.version,"id":p.run.id,"duration":p.run.generation_ms,
            "tokens":p.run.input_tokens+p.run.output_tokens, "waitMinutes":format!("{:.5}",p.run.wait_ms as f64/60000.)
        });
        w!(
            content,
            r#"<div class="captured-run"><span><strong>{} · 第 {} 版{}</strong>　{}　{}{}</span><button class="ke-secondary" type="button" data-run="{}">帶入{}紀錄</button></div>"#,
            arm(&p.run.engine),
            p.version,
            if p.recalled { "　已撤回" } else { "" },
            fmt_time(&p.at),
            mins(p.human_ms),
            if p.gap { "　計時曾中斷，採計前請核對" } else { "" },
            e(&payload.to_string()),
            if group == "a" { "人工" } else { "輔助" }
        );
    }
    if content.is_empty() {
        return p_cls("v4-muted", "本床尚無相符的封存稿。");
    }
    disc(
        "nd-inline-disclosure",
        "local-runs",
        false,
        "帶入工作站計時與稿件",
        &format!(
            "<p>選同一資料截點的 A 與對照稿。帶入後請核對量測範圍及原件，再儲存評分。</p>{content}"
        ),
    )
}

pub fn evidence(
    dir: &Path,
    store: &EvaluationStore,
    batch: &Batch,
    user: Role,
    sver: usize,
) -> Result<String> {
    let mut html = page_head(
        "批次與成效",
        "同一床、相同來源與人工基準，才納入三種流程的工時比較。",
    );
    html.push_str(r#"<p class="trial-link"><a class="v4-link" href="/admin/replay">回看十例試跑與缺漏 →</a>　合成測試獨立留存。</p>"#);
    html.push_str(&filters(batch, "/admin/evidence"));
    let mut model = batch.clone();
    model.mode = "model".into();
    let rules = model.opposite();
    let b = store.batch_view(&model)?;
    let c = store.batch_view(&rules)?;
    let cmp = reports::paired(&b, &c);
    let n = cmp.rows.len();
    let mut rows = String::new();
    for (id, a, b, c) in &cmp.rows {
        w!(rows,"<tr><th scope=\"row\">{}</th><td>{a:.2}</td><td>{b:.2}</td><td>{c:.2}</td><td>{:.2}</td><td>{:.2}</td><td>{:.2}</td></tr>",e(id),a-b,a-c,c-b);
    }
    let mut avg = None;
    if n > 0 {
        let [a, b, c] = cmp.totals.map(|x| x / n as f64);
        avg = Some(a - b);
        w!(rows,"<tr class=\"total\"><th>平均</th><td>{a:.2}</td><td>{b:.2}</td><td>{c:.2}</td><td>{:.2}</td><td>{:.2}</td><td>{:.2}</td></tr>",a-b,a-c,c-b);
    }
    if rows.is_empty() {
        rows.push_str("<tr><td colspan=\"7\">尚無三組都完成的同床紀錄。</td></tr>")
    }
    let mut minutes = String::new();
    w!(
        minutes,
        r#"<section class="v4-panel"><h2>逐床工時比較 <small>分鐘／份</small></h2><p>{} · 第 {} 輪　可比較 {n}／10 床，另有 {} 床待補或基準不同。</p><div class="table-scroll">{}</div><p class="v4-muted">A 為自行撰寫，B 為本機模型，C 為固定範本。正差值代表減數一方用時較少。兩份評分的 A 稿、起訖、分鐘、來源及截點必須一致。</p><a class="v4-link" href="/admin/kpi?{}">回到該批登錄 →</a></section>"#,
        e(&batch.name),
        batch.attempt,
        store.fixtures.len() - n,
        tbl_h(
            "v4-table numeric",
            "",
            &["案例", "A 人工", "B 模型", "C 範本", "A − B", "A − C", "C − B"],
            &rows
        ),
        batch.params()
    );

    let mut history = String::new();
    for item in Batch::list(dir)? {
        let v = store.batch_view(&item)?;
        let s = reports::summary(&v, &item);
        let versions = v
            .cached_records
            .iter()
            .filter(|x| x.revision > 0)
            .map(|x| format!("{} / {}", x.record.model_version, x.record.prompt_version))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join("、");
        w!(
            history,
            r#"<tr><th><a href="/admin/kpi?{}">{} · {}</a></th><td>{}<small>{}</small></td><td>{}/10</td><td>{}</td><td>{}/{} → {}/{}</td><td>{}</td><td>{}</td></tr>"#,
            item.params(),
            e(&item.name),
            item.attempt,
            item.label(),
            e(&versions),
            s.pairs,
            fmt_num(s.mean_saved_minutes, " 分", true),
            s.initial.moderate,
            s.initial.graded,
            s.confirmed.moderate,
            s.confirmed.graded,
            fmt_num(s.fairness_diff, " 個百分點", true),
            if s.stop_required {
                "觸及停版"
            } else if s.mixed_versions {
                "混合版本"
            } else if s.complete {
                "原件齊備"
            } else {
                "待補件"
            }
        );
    }
    if history.is_empty() {
        history.push_str(
            r#"<tr><td colspan="7">尚未儲存評估。可先從 11 床登錄，再回來檢查分母。</td></tr>"#,
        );
    }
    w!(
        html,
        r#"<section class="v4-panel"><h2>歷次評估與版本</h2><div class="table-scroll">{}</div><p class="v4-muted">危害欄為達 2–3 級稿件數／已判級份數。漏項率差為額外溝通需求組減一般組。混合版本只供描述。</p></section>"#,
        tbl_h(
            "v4-table",
            "",
            &[
                "批次 · 輪次",
                "方式與版本",
                "配對",
                "淨省",
                "危害　原稿 → 確認",
                "漏項率差",
                "核對"
            ],
            &history
        )
    );

    // 先看危害與漏項，再看工時。
    html += &minutes;
    let pubs = database::publications(dir, None)?;
    let mut captures = String::new();
    for p in &pubs {
        let run = &p.run;
        let edits = if run.initial.is_empty() {
            "—".into()
        } else {
            format!("{}／5", p.changed.len())
        };
        let mut body=format!("<p>起草編號 {}　{}　{}</p><p>資料截點 {}，點選來源 {} 次、返回 {} 次，存稿變更 {} 次，退回 {} 次。原始輸入 {} tokens，輸出 {} tokens。</p>",
            e(&run.id),e(&run.model),e(&run.prompt),e(&p.cutoff),p.viewed,p.returned,run.edits,run.rejections,run.input_tokens,run.output_tokens);
        if run.wait_ms > 0 {
            w!(
                body,
                "<p>無須守候 {:.2} 秒，人工投入已排除這段時間。</p>",
                run.wait_ms as f64 / 1000.
            );
        }
        if !run.initial.is_empty() {
            body += &bed::diff("首次原稿與確認稿", &run.initial, &p.confirmed);
        }
        if !run.model_input.is_empty() {
            w!(
                body,
                "<h3>模型實際收到的指示與文字</h3><pre class=\"v4-pre\">{}</pre>",
                e(&bed::readable_prompt(&run.model_input))
            );
        }
        if !run.raw.is_empty() {
            w!(
                body,
                "<h3>起草原文</h3><pre class=\"v4-pre\">{}</pre>",
                e(&run.raw)
            );
        }
        w!(
            body,
            "<h4>確認稿</h4><pre class=\"v4-pre\">{}</pre>",
            e(&p.confirmed)
        );
        for (ver, note) in &run.field_notes {
            let (ver, kind) = ver.split_once(' ').map_or((ver.as_str(), "覆核說明"), |(ver, _)| (ver, "和來源不同的地方"));
            w!(body, "<p>{} {kind}　{}</p>", e(ver), e(&note.lines().collect::<Vec<_>>().join("；")));
        }
        let label = format!(
            "{} · {} · v{} · {}　人工 {}，覆核 {}，起草 {:.1} 秒，修改 {} 欄　編號 {}",
            e(&p.case_id),
            arm(&run.engine),
            p.version,
            fmt_time(&p.at),
            mins(p.human_ms),
            mins(p.review_ms),
            run.generation_ms as f64 / 1000.,
            edits,
            e(run.id.get(..8).unwrap_or(&run.id))
        );
        captures += &disc("record-entry", "publication", false, &label, &body);
    }
    if captures.is_empty() {
        captures = p_cls(
            "v4-muted",
            "完成一份交班稿並發布後，這裡會留下版本、計時與查閱紀錄。",
        );
    }
    // 同一份起草重發好幾版只算一次。放棄後改人工撰寫的另外列，不混進「沒有修改」。
    let edited = |engine: &str| {
        let mut runs = std::collections::BTreeMap::<&str, (bool, bool)>::new();
        for p in pubs.iter().filter(|p| p.run.engine == engine && !p.run.initial.is_empty()) {
            let run = runs.entry(p.run.id.as_str()).or_default();
            run.0 |= p.run.status != "generated";
            run.1 |= !p.changed.is_empty();
        }
        let kept: Vec<_> = runs.values().filter(|run| !run.0).collect();
        let changed = kept.iter().filter(|run| run.1).count();
        format!("{changed}／{} 份，另有 {} 份沒有採用草稿、改由人工撰寫", kept.len(), runs.len() - kept.len())
    };
    w!(
        html,
        r#"<section class="v4-panel"><h2>人工修改率</h2><p>模型輔助 {}。固定範本 {}。同一份起草只算一次，發布前改過任一欄就算有改。自行撰寫的稿和系統附上的補充紀錄不列入。</p><p class="v4-muted">比例連續上升時先查原因，必要時到<a href="/admin/governance">版本治理</a>停用。份數少時只看個別稿件，不解讀比例。</p></section>"#,
        edited("model"),
        edited("template")
    );
    w!(
        html,
        r#"<section class="v4-panel"><h2>工作站封存稿 <small>{} 份</small></h2><p class="v4-muted">只記錄實際有計時的區間。覆核從產稿完成起算，人工稿或未啟動計時會顯示未計時。</p>{captures}</section>"#,
        pubs.len()
    );
    let preset = avg.map_or(String::new(), |v| format!("{v:.3}"));
    w!(
        html,
        r#"<section class="v4-panel cost-panel"><h2>成本效益試算 <small>新臺幣</small></h2>
    <p>淨省分鐘預帶本批 A − B 可比平均，其他參數自行輸入。變更後均為情境估算。</p>
    <form id="cost-form" class="track-fields">
    <label>每月件數<input type="number" name="volume" min="0" step="1" required></label>
    <label>每件淨省分鐘<input name="saved" type="number" step="any" value="{preset}" required></label>
    <label>人力時薪（元）<input type="number" name="wage" min="0" step="any" required></label>
    <label>首年固定成本（元）<input type="number" min="0" step="any" name="fixed" required></label>
    <label>每件額外成本（元）<input type="number" min="0" step="any" name="variable" value="0" required></label>
    <button class="ac-outline" type="reset">還原輸入</button></form><output id="cost-result" aria-live="polite">請填入件量與成本假設。</output>
    <p class="v4-muted">年淨值＝月件數 × 12 ×（每件淨省分鐘 × 時薪 ÷ 60 − 每件額外成本）− 首年固定成本。工時折值能否實現，需評估實際人力安排。</p></section>
    <section class="v4-panel"><h2>匯出與備份</h2><div class="v4-actions"><a href="/admin/metrics.json" download="交班評估_去識別.json">下載去識別數據</a><button type="button" data-print>列印本頁報告</button><a href="/admin/backup.json" download="交班工作站_本機完整備份.json">完整 JSON 備份</a></div>
    <p class="v4-muted">去識別數據只含合成案例編號、量測與評分。完整備份包含原稿、輸入、簽認及自由文字，限本機復原。還原方式見使用說明。</p></section>"#
    );
    Ok(shell(
        Portal::Back,
        Some(user),
        "evidence",
        "批次與成效",
        "批次與成效",
        sver,
        None,
        &html,
    ))
}

/// 歷次提示和核對規則的驗收，數字直接讀封存原件。
fn versions(site: &Path) -> Vec<Vec<String>> {
    let row = |doc: &serde_json::Value, state: String, note: &str| -> Vec<String> {
        let (t, n) = (&doc["summary"], |v: &serde_json::Value| v.as_i64().unwrap_or(0));
        let day = doc["finished"].as_str().and_then(ISO8601::parse_any_ms).map_or(String::new(), crate::clinical::taipei_date);
        vec![
            format!("{}<small>{}</small>", e(doc["prompt"].as_str().unwrap_or("")), e(doc["policy"].as_str().unwrap_or(""))),
            state,
            day,
            format!("{}／{} 次", n(&t["passes"]), n(&t["model_calls"])),
            format!("{}／12 題", n(&t["pass_power_3"])),
            note.to_owned(),
        ]
    };
    let retired = || office::chip("off", "已退役");
    let mut out = Vec::new();
    if let Some(doc) = crate::safety::trial(site) {
        out.push(row(&doc, office::chip("ok", "使用中"), r#"<a href="/admin/safety/checks">本版驗收</a>"#));
    }
    let report = crate::engine::teaching_report();
    if report["prompt"].is_string() {
        out.push(row(report, office::chip("off", "規則已更新"), r#"同一個提示，換成對話核對 1.2 後重新驗收"#));
    }
    if let Some((_, doc)) = golden::archive("quote") {
        out.push(row(doc, retired(), r#"<a href="/admin/golden/quote.json" download>下載原件</a>"#));
    }
    if let Some((_, doc)) = golden::archive("pilot") {
        out.push(row(doc, retired(), r#"模型會改字，沒有採用　<a href="/admin/golden/pilot.json" download>下載原件</a>"#));
    }
    out
}

pub fn policy(
    site: &Path,
    dir: &Path,
    user: Role,
    sver: usize,
    msg: Option<&str>,
    err: Option<&str>,
    // 訊息屬於哪一個版本。空的就放在頁首。
    at: &str,
) -> Result<String> {
    let db = database::open(dir)?;
    let pubs = database::publications(dir, None)?;
    let cfg = crate::office::config::Config::load(&db)?;
    let month = crate::office::usage::collect(dir, 30)?;
    let label = |s: &str| match s {
        "active" => "可使用",
        "tested" => "回測完成，待簽認",
        _ => "已停用",
    };
    let mark = |s: &str| office::chip(match s { "active" => "ok", "tested" => "warn", _ => "down" }, label(s));
    let used = |mode: &str| {
        let l = month.lines.get(mode).cloned().unwrap_or_default();
        let drafted = l.edited + l.kept;
        let changed = if drafted == 0 { "還沒有發布過的稿".into() } else { format!("發布前改過 {}／{drafted} 份", l.edited) };
        let bad = if l.failed == 0 { String::new() } else { format!("，失敗 {} 次", l.failed) };
        format!("起草 {} 次{bad}<small>{changed}，撤回 {} 份</small>", l.runs, l.recalled)
    };
    let (mut table, mut panels) = (Vec::new(), String::new());
    for mode in ["model", "template"] {
        let (model, prompt) = governance::version(mode)?;
        let (seq, status) = database::status(&db, mode, model, prompt)?;
        let title = if mode == "model" { "B　本機生成模型" } else { "C　固定範本" };
        let missing = mode == "model" && !generation::ready(site);
        let state = if missing { office::chip("off", "沒有安裝") } else { mark(&status) };
        let scope = match cfg.get("model-scope") {
            "off" if mode == "model" => "<small>沒有開放</small>",
            "eval" if mode == "model" => "<small>只開放評估案例</small>",
            _ => "",
        };
        table.push(vec![
            if mode == "model" { "B 本機模型" } else { "C 固定範本" }.to_owned(),
            format!("{state}{scope}"),
            if mode == "model" { format!("Phi-4-mini-instruct<small>{}</small>", e(prompt)) } else { format!("{}<small>{}</small>", e(model), e(prompt)) },
            if mode == "model" { crate::safety::trial_line(site) } else { "同樣的來源每次結果都相同<small>由自動測試核對</small>".into() },
            used(mode),
            format!(r##"<a class="o-btn" data-size="s" href="#engine-{mode}">管理</a>"##),
        ]);
        let pending = governance::affected(&db, mode, model, prompt)?;
        let choices = Workflow::fixtures()
            .cases
            .iter()
            .filter(|f| f.id.is_eval() && (pending.is_empty() || pending.iter().any(|id| id == f.id.as_str())))
            .map(|f| {
                // 停錯版本時，出事的稿照樣發得出去。選床的時候就看得到那一床最近用哪一種。
                let used = pubs.iter().find(|p| p.case_id == f.id.as_str()).map_or("", |p| match p.run.engine.as_str() { _ if crate::office::reviews::took_source(p) => if p.run.took_source().is_some() { "（最近發布的稿帶入原文，用的是 C 的規則）" } else { "（最近發布的稿可能是帶入原文，用的是 C 的規則）" }, "model" => "（最近發布的稿用 B）", "template" => "（最近發布的稿用 C）", _ => "（最近發布的稿是自行撰寫）" });
                format!(r#"<option value="{}">{}　{}{used}</option>"#, f.id.as_str(), e(&f.bed), e(&f.title))
            })
            .collect::<String>();
        let scope = governance::review_summary(&db, mode, seq)?;
        let affected = if scope.is_empty() {
            String::new()
        } else {
            disc("record-entry", "scope", false, "受影響案例與本輪測試依據", &format!("<pre class=\"v4-pre\">{}</pre>", e(&scope)))
        };
        // 不預選床位，免得趕時間時把事故記在第一床。
        let (blank, note) = if pending.is_empty() {
            (r#"<option value="">請選實際出錯的床</option>"#, "<small>01–03 床出錯時，請選情況最接近的評估床，並在理由寫明實際床號。</small>")
        } else {
            ("", "")
        };
        let pick = format!(r#"<label class="o-field">受影響的評估案例<select name="case" required>{blank}{choices}</select>{note}</label>"#);
        // 停用前就看得到有哪些稿會受影響，停用後直接展開，逐份登錄查核結果。
        let paused = status != "active";
        let items = crate::office::reviews::affected(&db, &pubs, mode)?;
        let left = items.iter().filter(|i| i.review.is_none()).count();
        let hold = crate::office::reviews::incident(&db, mode)?.map_or(String::new(), |n| n.to_string());
        let rows: String = items.iter().map(|item| trace(mode, &hold, item, paused)).collect();
        let issued = disc(
            "record-entry",
            "issued",
            paused,
            &format!("用這個版本起草、後來發布的稿 <span>{} 份</span>", items.len()),
            &format!("<span id=\"issued-{mode}\"></span>{}", if items.is_empty() {
                "<p>目前沒有。這個版本停用時，已發布的稿會列在這裡，逐筆回查。</p>".to_owned()
            } else if paused {
                let sum = if left == 0 { office::chip("ok", "全部查完了") } else { office::chip("warn", &format!("還有 {left} 份沒查")) };
                format!("<p>這些稿受影響。請逐份對照來源，登錄查核結果。{sum}</p><ul class=\"o-trace\">{rows}</ul>")
            } else {
                format!("<p>這個版本若停用，以下各份要逐筆回查。</p><ul class=\"o-trace\">{rows}</ul>")
            }),
        );
        let owed = if status == "tested" && left > 0 {
            format!(r#"<p class="o-flash" data-s="warn"><span>重測都通過了，但還有 {left} 份受影響的稿沒有登錄查核結果。逐份查完，才能簽認恢復。</span></p>"#)
        } else {
            String::new()
        };
        let retest = r#"<label class="o-field">回測人員代號<input name="tester" required type="text" minlength="2" maxlength="24" pattern="[A-Za-z0-9\-]{2,24}" placeholder="至少含一個英文字母，例如 QA-1"><small>先按來源截點回測受影響床位。最後一床通過後，自動執行一筆固定對照和新增合成題 W16-N1。每次模型推論上限 60 秒，完成前請勿重複送出。</small></label><div class="end"><button class="o-btn" data-kind="main" type="submit" name="action" value="retest">隔離回測</button></div>"#;
        let actions = match status.as_str() {
            "active" => format!(r#"{pick}<div class="end"><button class="o-btn v4-stop" data-kind="danger" type="submit" name="action" value="pause">停用此版</button></div>"#),
            "paused" => format!("{pick}{retest}"),
            "tested" if left > 0 => format!(r##"{owed}<div class="end"><a class="o-btn" data-kind="main" href="#issued-{mode}">去查受影響的稿</a><button class="o-btn" type="submit" name="action" value="pause">維持停用</button></div>"##),
            "tested" if !governance::review_summary(&db, mode, seq)?.is_empty() => format!(
                r#"{owed}<label class="o-field">固定案例重測結果與位置<input type="text" name="fixedEvidence" required minlength="5" maxlength="500"></label><label class="o-field">新增獨立案例重測結果與位置<input type="text" name="freshEvidence" required minlength="5" maxlength="500"></label>
            <label class="o-field">獨立覆核人員代號<input name="reviewer" type="text" required minlength="2" maxlength="24" pattern="[A-Za-z0-9\-]{{2,24}}" placeholder="使用不同於回測者的代號，例如 QA-2"></label>
            <label class="o-field">殘餘風險、接受理由與監測方式<textarea name="residualRisk" rows="3" required minlength="8" maxlength="1200" placeholder="尚有何種風險？為何能接受？誰在何時重新檢查？"></textarea></label>
            <label class="ke-check"><input type="checkbox" name="signed" value="yes" required>我已逐床核對原始紀錄、版本歸屬、回測稿與必要補救</label>
            <label class="ke-check"><input type="checkbox" name="accepted" value="yes" required>我接受上述殘餘風險，僅限本機合成資料教學</label>
            <label class="o-field">輸入教學管理帳號 {} 簽認<input autocomplete="off" name="confirm" required></label><div class="end"><button class="o-btn" data-kind="main" type="submit" name="action" value="resume">簽認並恢復</button><button class="o-btn" type="submit" name="action" value="pause" formnovalidate>維持停用</button></div>"#,
                e(user.username())
            ),
            _ => format!(r#"<p>舊版回測無本版證據。請指定原事故床位，重新停用並補測。</p>{pick}<div class="end"><button class="o-btn" type="submit" name="action" value="pause">維持停用</button></div>"#),
        };
        let step = match status.as_str() { "active" => "發現錯誤時停用", "tested" => "簽認後恢復", _ => "重測後才能恢復" };
        let said = if at == mode { office::flash(msg, err) } else { String::new() };
        w!(
            panels,
            r#"<section class="o-panel" id="engine-{mode}" data-policy="{mode}" aria-labelledby="engine-{mode}-h"><header><h2 id="engine-{mode}-h">{title}</h2>{state}<p>{model}　／　{prompt}</p></header>{said}<div class="o-body o-two"><div>{affected}{issued}</div><form action="/admin/governance" method="post" class="policy-form o-form">
        <h3>{step}</h3><input type="hidden" name="engine" value="{mode}"><input type="hidden" name="seq" value="{seq}">
        <label class="o-field">處理理由與證據位置<textarea rows="2" name="reason" minlength="4" maxlength="1200" required placeholder="說明影響範圍、已處理的問題或核對依據…"></textarea></label>{actions}</form></div></section>"#
        );
    }
    let checks = golden_checks();
    table.push(vec![
        "發布前檢查".into(),
        office::chip("ok", "使用中"),
        format!("{}<small>程式規則，不是 AI</small>", crate::golden::POLICY),
        checks,
        format!("擋下 {} 次", month.blocked),
        r#"<a class="o-btn" data-size="s" href="/admin/rules">看規則</a>"#.into(),
    ]);
    table.push(vec![
        "A 自行撰寫".into(),
        office::chip("ok", "隨時可用"),
        "沒有用到範本或 AI".into(),
        "B、C 都停用時，仍可用這個方式交班".into(),
        format!("撰寫 {} 次", month.lines.get("manual").map_or(0, |l| l.runs)),
        String::new(),
    ]);
    let status = office::table("起草方式與規則", &[("名稱", "w"), ("狀態", ""), ("版本", ""), ("最近一次驗收", ""), ("最近 30 天", ""), ("", "act")], &table, "");
    let rules = office::table(
        "什麼時候停用",
        &[("發生什麼", ""), ("停什麼", ""), ("誰決定", ""), ("怎麼恢復", "")],
        &[
            [
                "有一位把 1 份輔助稿判到 2 級或 3 級，或出現 1 件重大事件",
                "當日停用那種起草方式",
                "評分存檔時系統自動停用，教學管理者登錄並裁定。錯在程式帶入的欄位時，當班主管把兩種輔助做法一起停",
                "重測受影響、固定及新增案例，由沒有參與操作的人核准恢復",
            ],
            [
                "任何一組有漏項",
                "固定範本漏就暫緩擴大。只有模型輔助漏，就拿掉模型",
                "院務決策會議",
                "修正後整批重測，兩組都沒有漏項",
            ],
            [
                "沒有省時",
                r#"依<a href="/admin/safety/value#day30">第 30 天的決定</a>拿掉模型，或維持人工"#,
                "院務決策會議",
                "修正流程後重新配對計時",
            ],
            ["等模型滿 60 秒", "這一床改人工", "系統自動，交班者接手", "下一床可以再試"],
            [
                "模型輔助的評分查不到版本",
                "那一筆不列入統計，模型輔助不能送審。不影響固定範本",
                "系統自動",
                "補齊版本後重新評分",
            ],
            [
                "第 1 週跑固定題時，該轉給人卻沒轉",
                "兩種輔助做法先不開始",
                "當班主管決定，護理督導登錄事故",
                "修好後重跑十二題，沒有漏轉就可以開始",
            ],
            [
                "開始試行後，該轉給人卻沒轉，或沒有核准就發布",
                "兩種輔助做法都停，因為流程是共用的",
                "當班主管決定，教學管理者在本頁登錄",
                "重測並由沒有參與操作的人核准恢復",
            ],
        ]
        .map(|row| row.map(String::from).to_vec()),
        "",
    );
    let history = versions(site);
    let history = if history.is_empty() {
        office::empty("找不到可以核對的驗收原件", "")
    } else {
        office::table("歷次版本", &[("提示與規則", ""), ("狀態", ""), ("驗收日期", "t"), ("通過次數", "n"), ("三次全對", "n"), ("說明", "")], &history, "")
    };
    let prompt = generation::observation_prompt("（該床「本班病況」這一句）", generation::PROMPT).unwrap_or_default();
    let mut log = String::new();
    let mut stmt = db.prepare("SELECT engine,model,prompt,action,reason,stamp,actor FROM governance ORDER BY seq DESC")?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?, r.get::<_, String>(6)?))
    })?;
    for (n, row) in rows.enumerate() {
        let (mode, model, prompt, state, note, at, actor) = row?;
        let title = format!("{} · {} · {} · {}", fmt_time(&at), arm(&mode), label(&state), e(&actor));
        log += &disc("record-entry", "decision", n == 0, &title, &format!("<p>{} · {}</p><pre class=\"v4-pre\">{}</pre>", e(&model), e(&prompt), e(&note)));
    }
    if log.is_empty() {
        log.push_str("<p>目前尚無停用或恢復紀錄。</p>")
    }
    let html = format!(
        "{}{}{}{panels}{}{}{}{}",
        office::head("版本治理", "看得到現在用哪個模型、範本和規則。出錯時在這裡停用，重測並由另一位簽認後才恢復，停用期間仍可自行撰寫交班稿。", r#"<a class="o-btn" href="/admin/audit?kind=ai">停用與起草紀錄</a>"#),
        if matches!(at, "model" | "template") { String::new() } else { office::flash(msg, err) },
        office::panel("status", "目前狀態", "", r#"<a href="/admin/settings#model-scope">調整 B 的開放範圍</a>"#, &status),
        office::panel(
            "criteria",
            "什麼時候停用，由誰決定？",
            "門檻由提案人訂定，屬教學提案，正式使用前須由機構核定。",
            "",
            &format!("{rules}{}", office::body("<p>主管不在時，由事先指定的代理人決定。停用後前台改用人工交班，已發布的稿要逐床查證。</p><p>發現已承接的稿有錯時，先口頭通知接班者、待辦執行者和當班主管，再由交班者在床位頁撤回該版。逐床登錄通知時間與簽收，逾時轉指定代理人。通報時限由機構訂定，本系統沒有預設。</p><p>演練這個過程請到<a href=\"/admin/safety/drill\">事故演練</a>。演練紀錄和此處的實際版本狀態分開保存。</p>"))
        ),
        office::panel("versions", "歷次版本與驗收", "每次換提示或規則都用同一套固定題重測。舊版只供回查，不能再用來發布。", "", &history),
        office::panel("log", "處理紀錄", "不同代號是教學簽認紀錄，無法驗證操作者的真人身分。", "", &office::body(&log)),
        office::panel(
            "prompt",
            &format!("目前提示詞　{}", generation::PROMPT),
            "模型只收到以下指示和一句本班病況。床號、姓名、護理師帳號與工作識別碼都不送進模型。",
            "",
            &office::body(&format!("<pre class=\"v4-pre\">{}</pre><p>適用成人一般病房白班交小夜班的合成交班文件。加護、急診、急救與轉院交班不適用，請改用原有程序，由當班主管決定。</p><p><a href=\"/admin/replay?case=EVAL-04\">回查同床的三版 Phi 試跑</a></p>", e(&bed::readable_prompt(&prompt))))
        ),
    );
    Ok(shell(Portal::Back, Some(user), "governance", "版本治理", "", sver, None, &html))
}
/// 受影響的一份稿。停用期間可以在這裡登錄查核結果。
fn trace(mode: &str, hold: &str, item: &crate::office::reviews::Item, paused: bool) -> String {
    use crate::office::reviews::{result_name, RESULTS};
    let p = &item.draft;
    // 放棄草稿後常按「帶入本床原文」，用的是同一套規則，出錯時同樣要查。
    let how = if p.run.took_source() == Some(true) { "起草沒有採用，用「帶入本床原文」整理五欄" } else if p.run.status == "generated" { "採用這份草稿" } else if p.run.initial.is_empty() { "起草沒有成功，改人工撰寫或帶入原文" } else { "放棄草稿，改人工撰寫或帶入原文" };
    let bed = CaseId::parse(&p.case_id).map_or_else(String::new, |id| format!("{} · ", e(&Workflow::fixtures().fixture(id).bed)));
    let state = match &item.review {
        _ if !paused => String::new(),
        None => office::chip("warn", "還沒查"),
        Some(r) => format!("{}<small>{}　{}　{}</small>", office::chip("ok", result_name(&r.result)), fmt_time(&r.at), office::account_name(&r.actor), e(&r.note)),
    };
    let form = if paused {
        format!(
            r#"<details class="o-pop"><summary class="o-btn" data-size="s">{}…</summary><form class="o-form policy-form" method="POST" action="/admin/reviews"><input type="hidden" name="engine" value="{mode}"><input type="hidden" name="hold" value="{hold}"><input type="hidden" name="run" value="{}"><input type="hidden" name="edition" value="{}"><input type="hidden" name="seen" value="{}"><label class="o-field">查核結果<select name="result" required><option value="">請選擇</option>{}</select></label><label class="o-field">對照了什麼、通知了誰<textarea name="note" rows="2" minlength="4" maxlength="300" required placeholder="例如已對照生命徵象紀錄，已口頭通知接班護理師"></textarea></label><div class="end"><button class="o-btn" data-kind="main" type="submit">登錄</button></div></form></details>"#,
            if item.review.is_some() { "更新結果" } else { "登錄結果" },
            e(&p.run.id),
            p.version,
            item.review.as_ref().map_or("", |r| r.at.as_str()),
            office::options(&RESULTS, item.review.as_ref().map_or("", |r| r.result.as_str()))
        )
    } else {
        String::new()
    };
    format!(
        r#"<li><div><a href="/admin/drafts?id={}&amp;v={1}">{bed}{2} · 第 {1} 版</a>　{3}　{how}{4}{state}</div>{form}</li>"#,
        e(&p.run.id),
        p.version,
        e(&p.case_id),
        fmt_time(&p.at),
        if p.recalled { "　已撤回" } else { "" }
    )
}
/// 規則檢查的題數與通過數，開頁時當場重跑。
fn golden_checks() -> String {
    let doc = crate::golden::challenge_report();
    format!("{} 題規則檢查，通過 {}<small>開這一頁時當場重跑</small>", doc["total"], doc["passed"])
}
