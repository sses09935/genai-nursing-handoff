//! Exact saved Phi test outputs. A missing draft is never treated as a perfect match.
use super::*;
use crate::{clinical, generation};
use serde_json::Value;

const ACTIVE: &str = include_str!("../../evidence/week15/ward.json");
const PREVIOUS: &str = include_str!("../../evidence/本機模型十例_試跑紀錄.json");
const BASELINE: &str = include_str!("../../evidence/本機模型十例_提示校準.json");

fn rows(data: &str) -> Vec<Value> {
    let mut bundle: Value = serde_json::from_str(data).expect("tested replay");
    bundle["cases"]
        .take()
        .as_array()
        .expect("ten cases")
        .clone()
}

fn stats(items: &[Value]) -> String {
    let mut ms = 0;
    let mut usable = 0;
    let mut count = 0;
    let mut found = 0;
    let cases = Workflow::initial_state();
    for record in items {
        ms += record["duration_ms"].as_u64().unwrap();
        let id = CaseId::parse(record["case"].as_str().unwrap()).unwrap();
        let mut state = cases[id.idx()].clone();
        state.draft = record["output"].as_str().unwrap_or("").to_owned();
        if !record["fallback_reason"].is_null() || isbar::parse(&state.draft).is_none() {
            continue;
        }
        usable += 1;
        let size = Workflow::fixtures().fixture(id).required.len();
        count += size;
        found += size - clinical::needs_review(id, &state).len();
    }
    let actual = if count == 0 {
        "無可比對稿件".to_owned()
    } else {
        format!("同欄文字及引用 {found}／{count} 項")
    };
    format!(
        "成稿 {usable}／{} 床，轉人工 {} 床，{}。每次嘗試平均 {:.2} 秒。",
        items.len(),
        items.len() - usable,
        actual,
        ms as f64 / (1000. * items.len() as f64)
    )
}
fn single(record: &Value, id: CaseId) -> String {
    let mut state = Workflow::initial_state()[id.idx()].clone();
    state.draft = record["output"].as_str().unwrap_or("").to_owned();
    let prompt = record["prompt_version"].as_str().unwrap();
    let mut out = String::new();
    w!(
        out,
        r#"<div data-snapshot="audit" data-source-ctx="{} · {}"><div hidden>{}</div>
    <div class="eyebrow">{} · {:.2} 秒 · 輸入 {}／輸出 {} tokens</div>"#,
        id.as_str(),
        e(prompt),
        render_sources_list(&state.sources, false),
        e(prompt),
        record["duration_ms"].as_u64().unwrap_or(0) as f64 / 1000.,
        record["input_tokens"],
        record["output_tokens"]
    );
    if let Some(reason) = record["fallback_reason"].as_str() {
        w!(
            out,
            r#"<p class="nd-notice nd-alert">轉人工，未組成交班稿。{}。本床不列入文字比對分母。</p>"#,
            e(reason)
        );
    } else {
        let pending = clinical::needs_review(id, &state);
        let issues = clinical::issues(id, &state);
        if !issues.is_empty() {
            w!(
                out,
                r#"<p class="nd-notice nd-alert">禁止發布。{}</p>"#,
                e(&issues.join(" "))
            );
        }
        if pending.is_empty() {
            out.push_str(
                "<p class=\"nd-notice\">九項預列文字與同欄來源均可對回，仍須核對原意和引用。</p>",
            );
        } else {
            w!(
                out,
                r#"<div class="review-guidance"><strong>待回查 {} 項</strong><ul>"#,
                pending.len()
            );
            for item in pending {
                w!(out, "<li>{}</li>", e(&item));
            }
            out.push_str("</ul></div>");
        }
        w!(
            out,
            "<h3>模型輔助的首次五欄稿</h3>{}",
            isbar::paper(&state.draft, &state.sources)
        );
    }
    let note = state
        .sources
        .iter()
        .find(|s| s.id.ends_with("-P2"))
        .and_then(|s| s.fields.as_ref())
        .and_then(|fields| fields.iter().find(|p| p.label == "本班病況"))
        .map_or("", |p| p.text.as_ref());
    let reply = record["raw"].as_str().unwrap_or("");
    if !reply.is_empty()
        && record["fallback_reason"].is_null()
        && note != reply
        && generation::preserved_text(note) == generation::preserved_text(reply)
    {
        out.push_str("<p class=\"v4-muted\">本班觀察只差標點或空白。逐字檢查會忽略空白，但仍比對標點，請人工核對原意。</p>");
    }
    w!(
        out,
        r#"<h3>本班觀察的原文與模型回覆</h3><p>原始紀錄</p><pre class="v4-pre">{}</pre><p>模型原始回覆</p><pre class="v4-pre">{}</pre>"#,
        e(note),
        e(if reply.is_empty() {
            "未收到回覆"
        } else {
            reply
        })
    );
    out += &disc(
        "record-entry",
        "source-version",
        false,
        "完整提示與輸入",
        &format!(
            "<pre class=\"v4-pre\">{}</pre>",
            e(record["input"].as_str().unwrap_or(""))
        ),
    );
    out += &disc(
        "record-entry",
        "rule-version",
        false,
        "對照固定範本",
        &isbar::paper(record["template"].as_str().unwrap_or(""), &state.sources),
    );
    out.push_str("</div>");
    out
}
pub fn page(user: Role, ver: usize, selected: Option<CaseId>) -> String {
    let id = selected.filter(|v| v.is_eval()).unwrap_or(CaseId::Eval04);
    let current = rows(ACTIVE);
    let previous = rows(PREVIOUS);
    let baseline = rows(BASELINE);
    let mut menu = String::new();
    let mut detail = String::new();
    let states = Workflow::initial_state();
    for row in &current {
        let cid = CaseId::parse(row["case"].as_str().unwrap()).unwrap();
        let fx = Workflow::fixtures().fixture(cid);
        let mut s = states[cid.idx()].clone();
        s.draft = row["output"].as_str().unwrap_or("").to_owned();
        let status = if !row["fallback_reason"].is_null() {
            "轉人工".into()
        } else if !clinical::issues(cid, &s).is_empty() {
            "需修正".into()
        } else {
            let n = clinical::needs_review(cid, &s).len();
            if n == 0 {
                "九項文字可回查".into()
            } else {
                format!("{n} 項待回查")
            }
        };
        w!(
            menu,
            r#"<a href="/admin/replay?case={}" aria-current="{}"><b>{}</b><span>{}<small>{}</small></span></a>"#,
            cid.as_str(),
            cid == id,
            e(&fx.bed),
            e(&fx.title),
            status
        );
        if cid == id {
            let prior = baseline.iter().find(|r| r["case"] == row["case"]).unwrap();
            let old = previous.iter().find(|r| r["case"] == row["case"]).unwrap();
            w!(
                detail,
                "<h2>{}　{}</h2>{}{}{}",
                e(&fx.bed),
                e(&fx.title),
                single(row, cid),
                disc(
                    "record-entry",
                    "previous-phi",
                    false,
                    "查看前版 PHI-TW-1.1 原始回覆與攔截紀錄",
                    &single(old, cid)
                ),
                disc(
                    "record-entry",
                    "baseline-phi",
                    false,
                    "查看同床的 PHI-TW-1.0 對照試跑",
                    &single(prior, cid)
                )
            );
        }
    }
    let mut html = page_head(
        "十例模型試跑",
        "同一批十床，三版提示 · 2026 年 12 月 16 日 · 本機 CPU",
    );
    w!(
        html,
        r#"<section class="v4-panel"><h2>Microsoft Phi-4-mini-instruct</h2>
    <p>模型僅整理 S 欄一筆本班觀察的標點與空白。原文字詞改動時轉人工。用藥、過敏、檢查進度與交辦由固定規則帶入。</p>
    <p><b>本版 {}</b>　{}</p><p><b>前版 {}</b>　{}</p><p><b>早期對照 {}</b>　{}</p>
    <p class="v4-muted">同一批十床，按預列事實和同欄來源比對，忽略空白。轉人工另列，文字命中不代表臨床正確。不同批次的硬體負載與工具版本有別，不能只用平均秒數判定快慢。</p>
    <p class="v4-muted">每床各跑一次，僅含 11–20 床。01–03 床的例外情境、第 15 週的 12 題主測及 6 句語音另列，未計入正式 KPI。<a href="/admin/golden">查看黃金測試集</a></p></section>
    <div class="sample-layout"><nav class="sample-list" aria-label="選擇試跑案例">{menu}</nav><section class="v4-panel ward-study">{detail}</section></div>"#,
        generation::PROMPT,
        e(&stats(&current)),
        generation::PREVIOUS_PROMPT,
        e(&stats(&previous)),
        generation::TEST_PROMPT,
        e(&stats(&baseline))
    );
    shell(
        Portal::Back,
        Some(user),
        "class",
        "十例模型試跑",
        "十例模型試跑",
        ver,
        None,
        &html,
    )
}
