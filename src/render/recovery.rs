//! Server-rendered, admin-only restore preview. Keep the original draft and
//! the raw snapshot in SQLite, never in form fields or query strings.
use super::{e, hidden, CaseId, CaseState, Workflow, ISO8601};
use crate::database::recovery::{self, Point};
use std::path::Path;

fn scope(point: &Point) -> String {
    if let Some(id) = CaseId::parse(&point.scope) {
        format!(
            "{} · {}",
            e(&Workflow::fixtures().fixture(id).bed),
            id.as_str()
        )
    } else {
        "全部 13 床".into()
    }
}
fn mode(point: &Point) -> &'static str {
    if point.mode == "timer-only" {
        "交班計時"
    } else {
        "交班紀錄與計時"
    }
}
fn timestamp(point: &Point) -> String {
    let local = ISO8601::format_ms(point.cleared_ms + 8 * 3_600_000);
    format!(
        r#"<time datetime="{}">{} {}（臺灣時間）</time>"#,
        ISO8601::format_ms(point.cleared_ms),
        &local[..10],
        &local[11..19]
    )
}
fn confirmation(point: &Point, revs: &[i64; 13], boot: &str) -> String {
    let mut guard = hidden("boot", &e(boot));
    guard += &hidden("restoreId", &point.token);
    guard += &hidden("scope", &point.scope);
    guard += &hidden("mode", &point.mode);
    let Ok(ids) = point.ids() else {
        return String::from(r#"<p role="alert">還原範圍不符，請重新檢視目前進度。</p>"#);
    };
    for id in ids {
        guard += &hidden(&format!("rev.{}", id.as_str()), &revs[id.idx()].to_string());
    }
    let token = point.confirmation();
    let summary = if point.mode == "timer-only" {
        "恢復交班計時與先前的計時事件，交班稿和待辦狀態維持原樣。"
    } else {
        "恢復清除前的交班稿、來源、簽認、待辦和計時。"
    };
    format!(
        r#"<form class="ac-reset-confirm ac-restore-confirm" method="POST" action="/admin/restore-reset" data-restore-confirm>{guard}
<h3>{}｜還原{}</h3>
<p>清除時間　{}</p>
<p>{summary} 清除期間不計時，還原後須手動繼續。評分和封存原件不會變動。</p>
<label><span>輸入「{token}」確認還原。</span>
<input name="confirm" data-restore-token data-restore-expected="{token}" pattern="{token}" title="請輸入{token}" autocomplete="off" autocapitalize="characters" spellcheck="false" required></label>
<div class="ac-reset-actions"><a href="/admin/data#reset-recovery" class="ac-outline">取消</a>
<button type="submit" class="ac-primary" data-restore-submit>確認還原</button></div></form>"#,
        scope(point),
        mode(point),
        timestamp(point)
    )
}

/// 資訊主管會問資料存在哪裡。放在雲端硬碟裡的資料夾會跟著同步，要講清楚。
/// 家目錄縮成 ~，畫面投影時不露出使用者名稱。
pub(crate) fn short(dir: &Path) -> String {
    let shown = dir.display().to_string();
    for key in ["HOME", "USERPROFILE"] {
        let home = std::env::var(key).unwrap_or_default();
        if !home.is_empty() && shown.starts_with(&home) {
            return format!("~{}", &shown[home.len()..]);
        }
    }
    shown
}
pub(crate) fn location(dir: &Path) -> String {
    let shown = short(dir);
    let synced = ["Mobile Documents", "CloudStorage", "OneDrive", "Dropbox", "Google Drive"]
        .iter()
        .any(|k| shown.contains(k));
    format!(
        r#"<p class="ac-recovery-note" data-storage>資料存在這台電腦的 {}。系統不會把它傳出去，也不用來訓練模型。{}</p>"#,
        e(&shown),
        if synced {
            "這個資料夾會跟著雲端硬碟同步。展示或試行前，請把整個系統改放到不同步的位置。"
        } else if ["Desktop", "Documents", "桌面", "文件"].iter().any(|k| shown.split(['/', '\\']).nth(1) == Some(k)) {
            // 這兩個資料夾可以另外開同步，系統看不出有沒有開。
            "桌面和文件資料夾可能開了雲端同步。若已開啟，請改放到不同步的位置。"
        } else {
            ""
        }
    )
}

pub(crate) fn panel(
    dir: &Path,
    cases: &[CaseState; 13],
    revs: &[i64; 13],
    boot: &str,
    preview: Option<&str>,
) -> String {
    let mut html = String::from(
        r#"<section id="reset-recovery" class="o-panel ac-reset ac-recovery" data-restore-panel aria-labelledby="recovery-title"><header><h2 id="recovery-title">還原清除前進度</h2></header><div class="o-body">"#,
    );
    let Ok(mut points) = recovery::points(dir) else {
        html.push_str(r#"<p class="ac-error" role="alert">無法核對本機還原點。請先保留備份，確認資料庫狀態後再試。</p></div></section>"#);
        return html;
    };
    points.retain(|p| p.matches(cases, revs));
    if let Some(token) = preview {
        if let Some(p) = points.iter().find(|p| p.token == token) {
            html += &confirmation(p, revs, boot);
        } else {
            html.push_str(r#"<p class="ac-error" role="alert">此還原點已失效或已使用，請重新檢視目前進度。</p>"#)
        }
    }
    if points.is_empty() {
        html.push_str(r#"<p>目前沒有可還原的進度。</p>"#);
    } else {
        html.push_str(r#"<ul class="ac-recovery-list">"#);
        for point in points.iter() {
            html += &format!(
                r#"<li><div class="ac-recovery-scope"><strong>{} · {}</strong><small>清除於 {}</small></div><a class="ac-outline" data-restore-preview href="/admin/data?restorePreview={}#reset-recovery">檢視還原範圍<span class="sr-only"> · {}</span></a></li>"#,
                scope(point),
                mode(point),
                timestamp(point),
                point.token,
                scope(point)
            );
        }
        html.push_str("</ul>");
    }
    html.push_str(r#"<p class="ac-recovery-note">每次清除可還原一次，重新啟動後仍可使用。清除範圍內任一床的進度或計時變更時，該次還原點即失效。需要長期保留時，請先下載完整備份。</p>"#);
    html.push_str("</div></section>");
    html
}
