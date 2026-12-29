//! 停機交班包。每床最後發布的稿、未結待辦和空白欄位，存成一個檔，斷網也能開、能直接列印。
use super::*;
use crate::questions::{self, Wait};
use crate::{clinical, isbar, workflow::Workflow, CaseState, Phase};

/// 已發布、還沒承接的床現在卡在哪裡。畫面上暫停承接的，紙本也要寫，不然會有人直接簽名。
fn receiving(cs: &CaseState) -> (String, String) {
    let held = cs.details.question_decisions.values().any(|d| d.blocked(cs.versions.len()));
    let who = match questions::waiting(cs) {
        Wait::Admin => "等教學管理者查核",
        Wait::Giver => "等交班者回覆",
        Wait::Receiver => "等接班者核對回覆",
        Wait::Nobody => return ("已發布，還沒有人承接".into(), String::new()),
    };
    let open: String = cs
        .questions
        .iter()
        .filter(|q| questions::turn(cs, q) != Wait::Nobody)
        .map(|q| format!("<li>問　{}<br>答　{}</li>", e(&q.text), if q.answer.trim().is_empty() { "還沒有回覆".into() } else { e(&q.answer) }))
        .collect();
    let warn = if held { "<p class=\"warn\">有重大疑點，暫停承接。先和交班者、當班主管當面查明下面的疑點，再簽名。</p>" } else { "" };
    let stage = format!("已發布，{}{who}", if held { "重大疑點暫停承接，" } else { "還沒有人承接，疑點" });
    (stage, format!("{warn}<h3>還沒解決的疑點</h3><ul>{open}</ul>"))
}

pub(crate) fn package(cases: &[CaseState; 13], wrong: &[CaseId], by: &str) -> String {
    let now = ISO8601::now_ms();
    let clock = when_ms(now);
    let mut beds = String::new();
    for id in CaseId::ALL {
        let (cs, fx) = (&cases[id.idx()], Workflow::fixtures().fixture(id));
        let plain = |text: &str| (text.to_owned(), String::new());
        let (stage, doubts) = match cs.phase {
            Phase::Prepare => plain("還沒開始"),
            Phase::Review => plain("草稿還沒發布，不能當作交班內容"),
            Phase::Receive => receiving(cs),
            Phase::Tasks => plain("已承接，待辦追蹤中"),
            Phase::Done => plain("已結案"),
        };
        let flagged = if wrong.contains(&id) { "<p class=\"warn\">教學管理者複查發現這一版交班稿有錯，還沒撤回。先不要依這份稿交班或執行，請向交班者和當班主管確認。</p>" } else { "" };
        let draft = match cs.versions.last() {
            Some(v) => {
                let parts = isbar::parse(&v.text).unwrap_or_default();
                let rows: String = isbar::SECTIONS.iter().zip(&parts).map(|(s, text)| format!("<dt>{}　{}</dt><dd>{}</dd>", s.code, s.name, e(&clinical::plain(text, &v.sources)))).collect();
                let undone = if cs.phase == Phase::Review { "<p class=\"warn\">這一版已撤回或退回修訂，使用前先向交班者確認。</p>" } else { "" };
                format!("<p>第 {} 版，{} 發布，資料到 {}</p>{undone}<dl>{rows}</dl>", v.number, when(v.at.as_str()), e(&v.cutoff))
            }
            None => "<p>還沒有發布過，請依病歷和口頭交班。</p>".into(),
        };
        let tasks: String = cs
            .tasks
            .iter()
            .filter(|t| clinical::ongoing(cs, t))
            .map(|t| {
                // 由疑點轉來的待辦，要看得到當初問什麼、怎麼約定。
                let asked = questions::for_task(cs, &t.id, Role::Executor).map_or_else(String::new, |(q, a)| format!("<br>接班者原本問「{}」<br>交班者回覆「{}」", e(q), e(a)));
                (t, asked)
            })
            .map(|(t, asked)| format!("<li><b>{}</b><br>{}{asked}<br>結果　　　　　　　　　　　　　　　完成時間　　　　　　　簽名</li>", e(&t.title), e(&super::super::triage::tracking_label(cs, t))))
            .collect();
        let tasks = if tasks.is_empty() { "<p>沒有承接後未結的待辦。</p>".into() } else { format!("<ul>{tasks}</ul>") };
        let _ = write!(
            beds,
            r#"<section><h2>{}　{}</h2><p><b>{stage}</b></p>{flagged}{doubts}{draft}<h3>未結待辦</h3>{tasks}<table><tr><th>停機期間的變化</th><td></td></tr><tr><th>交班者、時間</th><td></td></tr><tr><th>接班者、時間</th><td></td></tr><tr><th>恢復後補登</th><td>□ 已補登　補登者　　　　　　時間</td></tr></table></section>"#,
            e(&fx.bed),
            id.as_str()
        );
    }
    format!(
        r#"<!doctype html><html lang="zh-Hant-TW"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>停機交班包</title><style>
body{{margin:0 auto;max-width:800px;padding:24px;font:16px/1.7 "PingFang TC","Microsoft JhengHei",sans-serif;color:#181817;background:#fff}}h1{{font-size:1.5rem;margin:0}}h2{{margin:0;font-size:1.2rem}}h3{{margin:12px 0 0;font-size:1rem}}
.cover{{border:2px solid #181817;padding:16px;margin-bottom:24px}}section{{padding:16px 0;border-top:2px solid #181817;break-inside:avoid-page}}dl{{margin:8px 0}}dt{{font-weight:700}}dd{{margin:0 0 6px;white-space:pre-wrap}}p{{margin:6px 0}}ul{{margin:6px 0;padding-left:20px}}
table{{width:100%;border-collapse:collapse;margin-top:12px}}th,td{{border:1px solid #181817;padding:8px;text-align:left}}th{{width:10em}}td{{height:2.2em}}.warn{{font-weight:700;border-left:4px solid #181817;padding-left:8px}}
@media print{{body{{padding:0;font-size:11pt}}section{{break-before:page}}}}</style></head><body><div class="cover"><h1>停機交班包</h1><p><b>資料截至 {clock}</b>，由{by}產生。這個時間以後的變化不在裡面。</p><p>合成資料，教學用。檔案含交班內容，用完請收回或刪除。</p>
<ol><li>向當班主管說明系統停用，記下時間。</li><li>逐床核對下面的內容和現況，變化寫在空白欄。</li><li>交班和接班的人當面核對，各自簽名、寫時間。</li><li>系統恢復後逐床補登一次。補登前先看床位是否已經有人登過，避免重複。</li><li>全部補登完，由另一個人對照紙本和系統，再恢復平常流程。</li></ol></div>{beds}</body></html>"#
    )
}
