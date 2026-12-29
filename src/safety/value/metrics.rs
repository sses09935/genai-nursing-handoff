use super::*;
use crate::eval::{EvalSummary, GroupCounts, SafetyCounts};
use crate::reports::Faster;

/// 可以選的操作順序。模型輔助沒有一起做的床，只比人工和固定範本。
pub(super) fn orders(model: bool) -> &'static [&'static str] {
    if model { &["ABC", "ACB", "BAC", "BCA", "CAB", "CBA"] } else { &["AC", "CA"] }
}
fn rate(n: usize, d: usize) -> String {
    if d == 0 {
        "待測（0 份）".into()
    } else {
        format!("{n}／{d}（{:.1}%）", 100.0 * n as f64 / d as f64)
    }
}
fn count(g: GroupCounts) -> String {
    if g.required == 0 {
        return "待核對".into();
    }
    format!(
        "{} 份 · {} 項 · {:.1}%",
        g.cases,
        format_args!("{}／{}", g.missing, g.required),
        g.rate().unwrap()
    )
}
fn harm(h: SafetyCounts) -> String {
    format!(
        "{}。未出稿 {}、不可評 {}、待評 {}",
        rate(h.moderate, h.graded),
        h.no_output,
        h.unscorable,
        h.pending
    )
}
fn delta(s: EvalSummary) -> String {
    match s.fairness_diff {
        Some(d) if d > 0.0 => format!("+{d:.1} 個百分點，額外需求組較高"),
        Some(d) if d < 0.0 => format!("{d:.1} 個百分點，一般組較高"),
        Some(_) if s.general.missing + s.extra.missing > 0 => "0 個百分點，兩組皆有漏項".into(),
        Some(_) => "0 個百分點，已核對項目無漏項".into(),
        None => "兩組都需有可評項目".into(),
    }
}
fn column(view: &EvaluationStore, s: EvalSummary) -> [String; 7] {
    let mut retries = 0u64;
    let mut retry_n = 0;
    let mut fallback = 0;
    let mut finished = 0;
    let mut waiting = 0.;
    let mut wait_n = 0;
    for r in &view.cached_records {
        let b = &r.record.b;
        if r.revision <= 0 || b.status.is_empty() {
            continue;
        }
        finished += 1;
        if let Some(r) = b.retries {
            retry_n += 1;
            retries += r as u64;
        }
        if let Some(t) = b.wait_minutes {
            wait_n += 1;
            waiting += t;
        }
        fallback += usize::from(b.fallback);
    }
    let status = if s.stop_required {
        "觸及停版條件"
    } else if s.mixed_versions {
        "混合版本，分版重核"
    } else if !s.complete {
        "資料未齊"
    } else {
        "資料齊備"
    };
    let workload = if finished == 0 {
        "尚無狀態紀錄".into()
    } else {
        format!(
            "轉人工 {}。重試 {}，無人等待 {}",
            rate(fallback, finished),
            if retry_n == 0 {
                "待記".into()
            } else {
                format!("{retries} 次／{retry_n} 份")
            },
            if wait_n == 0 {
                "待記".into()
            } else {
                format!("{waiting:.2} 分／{wait_n} 份")
            }
        )
    };
    [
        format!("{status} · 完整可追溯 {}／{} 份", s.traceable, s.planned),
        workload,
        harm(s.initial),
        harm(s.confirmed),
        count(s.general),
        count(s.extra),
        delta(s),
    ]
}

/// 幾床比較快、平均省下多少，以及算不算省時。
fn ahead(what: &str, f: Faster) -> String {
    if f.beds == 0 {
        return format!("{what}：還沒有可以比的床。");
    }
    let verdict = if f.holds() { "算省時" } else { "還不算省時" };
    format!("{what}：{} 床裡有 {} 床較快，平均差 {:.2} 分鐘，{verdict}。", f.beds, f.ahead, f.saved / f.beds as f64)
}

/// 先看危害與漏項，省時不能抵銷。
fn quality(r: &Review) -> String {
    let b = column(&r.b, r.b.cached_summary);
    let c = column(&r.c, r.c.cached_practice);
    let mut out = r#"<section class="s430-panel"><h2>省時的同時，有沒有漏掉事情？</h2>
<p>保留各流程自己的分母，避免只看成功的配對。轉人工按已填狀態的份數統計。初稿與確認稿分開判級。兩組漏項率依各自已核對的初稿必要項目計算。</p>
<div class="s430-table"><table><thead><tr><th>本輪指標</th><th>B 模型</th><th>C 範本</th></tr></thead><tbody>"#
        .to_string();
    for (i, label) in [
        "評分進度",
        "額外工作",
        "初稿危害 ≥ 2 級／已評",
        "確認稿危害 ≥ 2 級／已評",
        "一般組漏項／必要項",
        "額外溝通需求組漏項／必要項",
        "額外需求減一般",
    ]
    .iter()
    .enumerate()
    {
        let _ = write!(
            out,
            r#"<tr><th scope="row">{label}</th><td>{}</td><td>{}</td></tr>"#,
            b[i], c[i]
        );
    }
    out+="</tbody></table></div><p>兩組都漏很多時，差值也可能為零。任一方向有差距都需查原件。整批未完成只描述已觀察到的結果。評分表只核對 B 和 C 的初稿，A 自行撰寫的漏項尚未收集，不能據此說模型比人工少漏。</p></section>";
    out
}

pub(super) fn render(r: &Review, t: &Trial, batch: &Batch, rev: i64, ident: &str) -> String {
    let n = r.abc.rows.len();
    let beds = r.beds();
    let mut out = quality(r);
    let _ = write!(
        out,
        r#"<section class="s430-panel"><h2>人工、模型與範本，哪一種省時？</h2>
<p><strong>可配對 {n}／10 床</strong>　三種都做的床才算進來。人工和固定範本已配對 {} 床。比較 A 人工、B 模型加覆核、C 固定範本加覆核。點各床的補錄連結即可分別登記 A 與 B、A 與 C。兩張表須共用同一份 A 稿、起訖、分鐘、來源版本及截點。</p>
<p>{}　{}</p>
<p>同一時段只計一次。守候、改稿、重試和轉人工補做都計入實際人工分鐘。可離開的等待另記。提前中止仍需記錄耗時與原因，未完成的配對不納入三組平均。</p>"#,
        beds.len(),
        ahead("固定範本比人工", Faster::than_manual(&r.c)),
        ahead("模型輔助比固定範本", Faster::of(r.abc.rows.iter().map(|x| (x.3, x.2))))
    );
    if n > 0 {
        let [a, b, c] = r.abc.totals.map(|x| x / n as f64);
        let _ = write!(
            out,
            r#"<p class="s430-note">平均每份 A {a:.2}、B {b:.2}、C {c:.2} 分鐘。A 減 B 為 <strong>{:.2}</strong>，A 減 C 為 {:.2}，C 減 B 為 <strong>{:.2}</strong> 分鐘。C 減 B 為正才表示模型比範本少用人工。</p>"#,
            a - b,
            a - c,
            c - b
        );
    } else {
        out +=
            "<p class=\"s430-note\">等待同一床三份計時。工時空白或來源不同都不能當成零分鐘。</p>";
    }
    out += r#"<details><summary>逐床查看與補錄工時（分鐘）</summary><div class="s430-table"><table><thead><tr><th>評估床</th><th>A</th><th>B</th><th>C</th><th>補錄原表</th></tr></thead><tbody>"#;
    let pb = e(&batch.params());
    let pc = e(&batch.opposite().params());
    let mut forms = String::new();
    let mut seen = 0;
    let mut edits = [0.; 3];
    let mut understood = [0; 3];
    let mut count_in = [0; 3];
    for fx in &r.b.fixtures {
        let id = fx.id.as_str();
        let _ = write!(out, "<tr><th scope=\"row\">{} · {id}</th>", e(&fx.bed));
        if let Some((_, a, b, c)) = beds.iter().find(|v| v.0 == id) {
            let model = b.map_or_else(|| "沒有配對".into(), |b| format!("{b:.2}"));
            let _ = write!(out, "<td>{a:.2}</td><td>{model}</td><td>{c:.2}</td>");
            let prev = r.current(t, id);
            if let Some(p) = prev {
                seen += 1;
                for i in (0..3).filter(|i| p.has(*i)) {
                    count_in[i] += 1;
                    edits[i] += p.edits[i];
                    understood[i] += usize::from(p.understood[i]);
                }
            }
            let status = if prev.is_some() {
                "已登錄"
            } else if t.checks.contains_key(id) {
                "原評分異動，需重核"
            } else {
                "待登錄"
            };
            let _ = write!(
                forms,
                r#"<details><summary>{id} · {status}</summary>{}{ident}<input type="hidden" name="case" value="{id}"><div class="s430-grid">"#,
                start(rev, "reading")
            );
            forms += &choose(
                "order",
                "實際順序",
                &orders(b.is_some()).iter().map(|v| (*v, *v)).collect::<Vec<_>>(),
                prev.map_or("", |p| &p.order),
            );
            forms += &reference("evidence", "原件代碼", prev.map_or("", |p| &p.reference));
            for (i, (name, max)) in [("A", Some(*a)), ("B", *b), ("C", Some(*c))].into_iter().enumerate() {
                let Some(max) = max else { continue };
                forms += &numeric(
                    &format!("edits{i}"),
                    &format!("{name} 修訂分鐘（含在 {max:.2} 分內）"),
                    0.,
                    max,
                    "any",
                    prev.filter(|p| p.has(i)).map(|p| p.edits[i]),
                );
                forms += &choose(
                    &format!("understood{i}"),
                    &format!("{name} 接班複述"),
                    &[("yes", "完整正確"), ("no", "漏項或錯誤")],
                    // 沒做過的那一種不能預填，免得沒觀察過也存成「漏項」。
                    prev.filter(|p| p.has(i)).map_or("", |p| if p.understood[i] { "yes" } else { "no" }),
                );
            }
            forms += "</div>";
            forms += &submit("儲存本床補充觀察");
            forms += "</details>";
        } else {
            out += r#"<td colspan="3">待補或不符合配對條件</td>"#;
        }
        let _ = write!(
            out,
            r#"<td><a href="/admin/kpi/{id}?{pb}" aria-label="{id} 補錄 A 與 B">A／B</a>　<a href="/admin/kpi/{id}?{pc}" aria-label="{id} 補錄 A 與 C">A／C</a></td></tr>"#
        );
    }
    out += "</tbody></table></div></details></section>";
    let _ = write!(
        out,
        r#"<section class="s430-panel"><h2>接班者能否複述？</h2><p>已補充 {seen}／{} 份配對。輪替每一種做法，請接班者分別說明待追蹤項目、時間和負責人。只填實際觀察，原評分換版後需重新登記。</p>"#,
        beds.len()
    );
    if seen > 0 {
        out += r#"<div class="s430-table"><table><thead><tr><th>流程</th><th>平均修訂分鐘</th><th>複述完整率</th></tr></thead><tbody>"#;
        for (i, arm) in ["A", "B", "C"].iter().enumerate().filter(|(i, _)| count_in[*i] > 0) {
            let _ = write!(
                out,
                r#"<tr><th scope="row">{arm}</th><td>{:.2}</td><td>{}</td></tr>"#,
                edits[i] / count_in[i] as f64,
                rate(understood[i], count_in[i])
            );
        }
        out += "</tbody></table></div>";
    }
    if beds.is_empty() {
        out += "<p>完成首筆同床配對後，可在這裡補修訂分鐘和複述結果。</p>"
    }
    out + &forms + "</section>"
}
