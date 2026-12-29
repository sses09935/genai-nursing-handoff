//! 操作歷程始終由工作站的事件組成。畫面隱藏與復原不改動資料庫。
use super::*;
use sha2::{Digest, Sha256};
use std::fmt::Write;
type Entry<'a> = (&'a CaseFixture, &'a AuditEvent, usize);

fn key(fx: &CaseFixture, event: &AuditEvent, order: usize, epoch: &str) -> String {
    let mut h = Sha256::new();
    for part in [
        fx.id.as_str(),
        epoch,
        event.at.as_str(),
        &event.label,
        &event.role,
    ] {
        h.update((part.len() as u64).to_be_bytes());
        h.update(part.as_bytes());
    }
    h.update((order as u64).to_be_bytes());
    format!("{:x}", h.finalize())[..32].to_string()
}
fn rows(
    entries: &[&Entry<'_>],
    portal: Portal,
    user: Role,
    cases: &[CaseState; 13],
    origin: bool,
) -> String {
    let mut body = if origin {
        "<ol class=\"activity-list\">".to_string()
    } else {
        "<ol class=\"activity-list\" id=\"history-list\" aria-label=\"演練操作\">".to_string()
    };
    // 同一毫秒可能先回覆再撤回，依各床的寫入順序找出這次重新覆核的起點。
    let review = cases.each_ref().map(|cs| {
        if cs.phase.is_published() {
            return usize::MAX;
        }
        cs.events.as_slice().iter().rposition(|ev|
            matches!(ev.label.as_ref(), crate::RECALLED | "退回草稿修訂" | "新增來源，退回 H2")
        ).unwrap_or(0)
    });
    // 匯入的歷程說明是別人檔案裡的字，可能夾著還沒發布的稿。接班者只看標題，起草方式看稿件上的說明。
    let imported = cases.each_ref().map(|cs| cs.events.as_slice().iter().position(|ev| ev.label == crate::IMPORTED).unwrap_or(0));
    for &&(fx, ev, order) in entries {
        let k = key(
            fx,
            ev,
            order,
            cases[fx.id.idx()].reset_epoch.as_deref().unwrap_or(""),
        );
        let bed = format!("{} · {}", e(&fx.bed), fx.id.as_str());
        let link = if user == Role::System {
            bed
        } else {
            format!(
                r#"<a data-record-link href="{}case/{}?from=history&amp;record={k}">{bed}</a>"#,
                portal.path(),
                fx.id.as_str()
            )
        };
        let detail = if matches!(user, Role::Incoming | Role::Executor)
            && order >= review[fx.id.idx()]
            && matches!(ev.label.as_ref(), "回覆交班疑點" | "轉入人工交班" | "新增來源，退回 H2")
        {
            tag("small", "", if cases[fx.id.idx()].versions.is_empty() { "發布後才看得到" } else { "重新發布後才看得到" })
        } else if ev.detail.is_empty()
            || matches!(user, Role::System | Role::Executor)
            || (user == Role::Incoming && ev.label == crate::BLOCKED)
            || (user == Role::Incoming && (order < imported[fx.id.idx()] || crate::office::audit::drafting(ev)
                || ev.label == "H1 核對來源" && !own_words(&ev.detail, &fx.shift)))
        {
            String::new()
        } else {
            tag("small", "", &e(&ev.detail))
        };
        let _ = write!(
            body,
            r#"<li id="event-{k}" data-record="{k}" data-bed="{}"{}><span class="event-mark">{}</span><div><b>{}</b><small class="history-meta">{link}<span>{}</span></small>{detail}</div><time datetime="{}">{}</time></li>"#,
            fx.id.as_str(),
            if [crate::BLOCKED, crate::RECALLED].contains(&ev.label.as_ref()) {
                " data-stopped"
            } else {
                ""
            },
            svg("history", "ico"),
            e(&ev.label),
            e(&event_actor(ev)),
            e(ev.at.as_str()),
            fmt_time(ev.at.as_str())
        );
    }
    body.push_str("</ol>");
    body
}
pub fn history_page(portal: Portal, user: Role, cases: &[CaseState; 13], sver: usize) -> String {
    let fixtures = &Workflow::fixtures().cases;
    let mut all: Vec<_> = fixtures
        .iter()
        .flat_map(|fx| {
            cases[fx.id.idx()]
                .events
                .iter()
                .enumerate()
                .map(move |(i, ev)| (fx, ev, i))
        })
        .collect();
    all.sort_by(|a, b| cmp_ev((a.1, a.2), (b.1, b.2)));
    let (acts, snaps): (Vec<_>, Vec<_>) = all.iter().partition(|x| x.1.label != "建立來源快照");
    let mut beds = String::from(r#"<option value="all">全部床位</option>"#);
    for fx in fixtures {
        let _ = write!(
            beds,
            r#"<option value="{}">{} · {}</option>"#,
            fx.id.as_str(),
            e(&fx.bed),
            fx.id.as_str()
        );
    }
    let manage = if user == Role::System {
        ""
    } else {
        r#"<div class="history-actions"><button type="button" id="history-clear" disabled>清除紀錄</button><button type="button" id="history-undo" disabled>復原清除</button></div>"#
    };
    let notice = if user == Role::System {
        "此帳號僅供檢視。"
    } else {
        "清除只影響此分頁目前顯示的紀錄，可逐批復原。原始紀錄、交班稿和評分都會保留。"
    };
    let restore = if portal == Portal::Back && user == Role::Admin {
        r#"<a class="history-manage" href="/admin/data#reset-recovery">管理演練進度與還原</a>"#
    } else {
        ""
    };
    let dialog = if user == Role::System {
        ""
    } else {
        r#"<dialog id="history-clear-dialog" class="history-confirm" aria-labelledby="history-clear-title" aria-describedby="history-preview history-warn">
        <h2 id="history-clear-title">清除畫面上的紀錄？</h2>
        <p id="history-preview"></p>
        <p id="history-warn">只會從此分頁移除所選紀錄。新操作仍會出現，可按「復原上一批」找回所選紀錄。</p>
        <div class="history-actions"><button type="button" id="history-cancel" autofocus>取消</button><button type="button" id="history-confirm">確認清除</button></div>
    </dialog>"#
    };
    let back = portal == Portal::Back;
    let heading = page_head(if back { "床位歷程" } else { "操作紀錄" }, "按時間回看交班、接班、計時和待辦進度。");
    let count = |label: &str| acts.iter().filter(|x: &&&Entry<'_>| x.1.label == label).count();
    let (blocked, recalled) = (count(crate::BLOCKED), count(crate::RECALLED));
    let stopped = if blocked + recalled == 0 {
        String::new()
    } else {
        format!(
            r#"<p class="history-help">全部床位合計，發布前擋下（含忘了寫依據）<strong>{blocked}</strong> 次，撤回已發布稿 <strong>{recalled}</strong> 次。這兩類紀錄左側有紅線。</p>"#
        )
    };
    let items = rows(&acts, portal, user, cases, false);
    let sources = rows(&snaps, portal, user, cases, true);
    let empty = if acts.is_empty() { "" } else { " hidden" };
    let body = format!(
        r#"{heading}<section class="panel history-panel" aria-labelledby="history-heading">
        <div class="panel-head"><h2 id="history-heading">本機演練歷程</h2><span id="history-count" class="count-tag">{} 筆</span></div>
        <div id="history-tools" hidden>
          <div class="history-controls"><label for="history-bed">床位<select id="history-bed">{beds}</select></label>{manage}</div>
          <p class="history-help">{notice} {restore}</p>
          <p id="history-status" role="status" aria-live="polite" tabindex="-1"></p>
        </div>
        {stopped}<p class="empty" id="history-empty"{empty}>目前沒有交接班或計時操作紀錄。</p>
        {items}</section>
        <details class="panel history-sources"><summary>初始合成病況來源（{} 床）</summary>{sources}</details>{dialog}"#,
        acts.len(),
        snaps.len()
    );
    shell(
        portal,
        Some(user),
        "history",
        if back { "床位歷程" } else { "操作紀錄" },
        if back { "" } else { "操作紀錄" },
        sver,
        None,
        &body,
    )
}

/// 系統自己寫的這一筆只有班別和資料截點。舊資料夾帶進來的別的字不顯示。
fn own_words(detail: &str, shift: &str) -> bool {
    detail.strip_prefix(shift).and_then(|rest| rest.strip_prefix("・資料截點 ")).is_some_and(crate::ISO8601::is_clock)
}
