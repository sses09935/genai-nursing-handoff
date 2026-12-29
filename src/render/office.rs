//! 管理後台的外框、選單和共用元件。各頁內容在 `office/` 底下。
//! 後台只用連結和表單，不靠程式碼也能操作。有開程式碼時，資料更新會自動重新整理。
use super::{e, hidden, role_label, svg};
use crate::office::{audit, health::State, notices, notices::Notice};
use crate::{CaseId, Portal, Role, ISO8601};
use std::{cell::RefCell, fmt::Write};

pub mod accounts;
pub mod ai;
pub mod data;
pub mod downtime;
pub mod drafts;
pub mod home;
pub mod incidents;
pub mod log;
pub mod messages;
pub mod system;

/// 每一頁外框都會用到、但頁面函式拿不到的資料。伺服器在產生畫面前先放好。
/// None 表示這次讀不到，和已確認沒有資料或件數為零分開。
#[derive(Clone, Debug, Default)]
pub(crate) struct Ambient {
    pub notices: Option<Vec<Notice>>,
    pub todo: usize,
    pub urgent: bool,
    pub tickets: Option<usize>,
    pub incidents: Option<(usize, usize)>,
    pub paused: usize,
    pub unhealthy: usize,
    /// 登入頁不列教學帳密。
    pub hide_demo: bool,
    /// 前台暫停使用，還沒登入的人在登入頁就要看到。
    pub front_closed: bool,
    /// 複查判定發布的稿有錯、還沒撤回的床。
    pub wrong: Option<Vec<CaseId>>,
    /// B 本機模型開放給哪些床。
    pub config: crate::office::config::Config,
}
// 直接產生教學頁面時沒有工作站，沿用空清單。實際請求每次都會由 prepare 取代。
thread_local!(static AMBIENT: RefCell<Ambient> = RefCell::new(Ambient {
    notices: Some(Vec::new()), wrong: Some(Vec::new()), tickets: Some(0), incidents: Some((0, 0)),
    ..Default::default()
}));
pub(crate) fn prepare(ambient: Ambient) {
    AMBIENT.with(|slot| *slot.borrow_mut() = ambient);
}
pub(crate) fn ambient<T>(read: impl FnOnce(&Ambient) -> T) -> T {
    AMBIENT.with(|slot| read(&slot.borrow()))
}

pub(super) fn model_open(id: CaseId) -> bool {
    ambient(|a| a.config.model_open(id))
}
pub(super) fn is_flagged(id: CaseId) -> bool {
    ambient(|a| a.wrong.as_ref().is_some_and(|beds| beds.contains(&id)))
}
pub(super) fn reviews_unread() -> bool {
    ambient(|a| a.wrong.is_none())
}
/// 複查判定這一版有錯、還沒撤回時，床位頁先提醒。口頭通知可能漏掉，畫面上也要看得到。
pub(super) fn flagged(id: CaseId, user: Role) -> String {
    if !is_flagged(id) {
        return String::new();
    }
    let what = match user {
        Role::Outgoing => "請撤回這一版，更正後重新發布，並口頭通知接班者、待辦執行者和當班主管。",
        Role::Admin => "這一版還沒撤回。請口頭通知接班者、待辦執行者和當班主管，並請交班者撤回。",
        _ => "先不要依這一版承接或執行，請聯絡交班護理師和當班主管。",
    };
    format!(r#"<p class="nd-notice nd-alert nd-hold" data-wrong-version><strong>教學管理者複查發現這一版交班稿有錯</strong>　{what}</p>"#)
}
/// 提醒讀不到時，登入後的每一頁最上方都要說。
fn unread() -> String {
    ambient(|a| {
        let mut missing = Vec::new();
        if a.wrong.is_none() { missing.push("錯稿提醒"); }
        if a.notices.is_none() { missing.push("公告"); }
        if a.tickets.is_none() { missing.push("問題回報筆數"); }
        if a.incidents.is_none() { missing.push("事故登錄件數"); }
        if missing.is_empty() { return String::new(); }
        let action = if a.wrong.is_none() {
            "發布、承接或執行前，請先向當班主管確認這一版交班稿。"
        } else if a.notices.is_none() {
            "請向當班主管確認最新公告。"
        } else {
            "請稍後重新整理。"
        };
        format!(r#"<p class="nd-notice nd-alert nd-hold" role="alert" data-unread><strong>{}暫時讀不到</strong>，{action}</p>"#, missing.join("、"))
    })
}
pub(super) fn front_closed() -> bool {
    ambient(|a| a.front_closed)
}
pub(super) fn show_demo() -> bool {
    ambient(|a| !a.hide_demo)
}

struct Item {
    id: &'static str,
    href: &'static str,
    icon: &'static str,
    name: &'static str,
    /// 系統監看員也看得到。
    open: bool,
}
const fn item(id: &'static str, href: &'static str, icon: &'static str, name: &'static str, open: bool) -> Item {
    Item { id, href, icon, name, open }
}
/// 左側選單。順序依使用頻率，由每天要看的排到偶爾才用的。
const MENU: [(&str, &[Item]); 7] = [
    ("", &[item("dashboard", "/admin/dashboard", "overview", "總覽", true)]),
    (
        "交班作業",
        &[
            item("triage", "/admin/triage", "tasks", "床位與待辦", false),
            item("tickets", "/admin/tickets", "flag", "問題回報", false),
            item("incidents", "/admin/incidents", "alert", "事故登錄", false),
            item("notices", "/admin/notices", "horn", "公告", false),
        ],
    ),
    (
        "起草與檢查",
        &[
            item("governance", "/admin/governance", "switch", "版本治理", false),
            item("usage", "/admin/usage", "chart", "使用情形", false),
            item("drafts", "/admin/drafts", "outgoing", "稿件複查", false),
            item("rules", "/admin/rules", "book", "模型與檢查規則", false),
        ],
    ),
    (
        "帳號與紀錄",
        &[
            item("accounts", "/admin/accounts", "people", "帳號與登入", false),
            item("audit", "/admin/audit", "shield", "稽核紀錄", true),
            item("history", "/admin/history", "history", "床位歷程", true),
        ],
    ),
    (
        "系統",
        &[
            item("system", "/admin/system", "system", "系統狀態", true),
            item("data", "/admin/data", "disk", "資料與備份", false),
            item("catalog", "/admin/catalog", "ward", "來源與主檔", false),
            item("routine", "/admin/routine", "history", "定期檢查", false),
            item("settings", "/admin/settings", "gear", "系統設定", false),
        ],
    ),
    (
        "品質與評核",
        &[
            item("kpi", "/admin/kpi", "list", "評分登錄", false),
            item("evidence", "/admin/evidence", "chart", "批次與成效", false),
            item("safety", "/admin/safety", "alert", "風險與演練", false),
            item("golden", "/admin/golden", "receive", "黃金測試集", false),
        ],
    ),
    (
        "課堂",
        &[item("class", "/admin/class", "book", "驗收結果", false), item("flow", "/admin/flow", "flow", "流程與職責", true)],
    ),
];
/// 每一頁屬於哪一組，給頁首的位置列用。
fn place(active: &str) -> (&'static str, &'static str) {
    MENU.iter()
        .find_map(|(group, items)| items.iter().find(|i| i.id == active).map(|i| (*group, i.name)))
        .unwrap_or(("", ""))
}
/// 可以從搜尋找到的頁面。
pub(crate) fn pages(user: Role) -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    MENU.iter().flat_map(|(group, items)| items.iter().map(move |i| (*group, i))).filter(move |(_, i)| user == Role::Admin || i.open).map(|(g, i)| (g, i.name, i.href))
}

fn nav(user: Role, active: &str) -> String {
    let count = |id: &str| {
        let (n, level, what) = ambient(|a| match id {
            "triage" => (a.todo, if a.urgent { "down" } else { "warn" }, "件要處理"),
            "tickets" => (a.tickets.unwrap_or(0), "warn", "筆還沒結案"),
            "incidents" => {
                let (open, urgent) = a.incidents.unwrap_or_default();
                (open, if urgent > 0 { "down" } else { "warn" }, "件還沒結案")
            }
            "governance" => (a.paused, "down", "個版本停用中"),
            "system" => (a.unhealthy, "warn", "項要留意"),
            _ => (0, "", ""),
        });
        if n == 0 || user != Role::Admin {
            String::new()
        } else {
            // 急件多一個驚嘆號，不只靠底色分辨。
            let (mark, also) = if level == "down" { (r#"<i aria-hidden="true">!</i>"#, "，有急件") } else { ("", "") };
            format!(r#"<span class="o-count" data-level="{level}">{mark}{n}<span class="sr-only">{what}{also}</span></span>"#)
        }
    };
    let mut out = String::from(r#"<nav class="o-nav" aria-label="後台選單">"#);
    for (group, items) in &MENU {
        let shown: Vec<_> = items.iter().filter(|i| user == Role::Admin || i.open).collect();
        if shown.is_empty() {
            continue;
        }
        if !group.is_empty() {
            let _ = write!(out, "<h2>{group}</h2>");
        }
        out.push_str("<ul>");
        for i in shown {
            let here = if i.id == active { r#" aria-current="page""# } else { "" };
            let _ = write!(out, r#"<li><a data-nav="{}" href="{}"{here}>{}<span>{}</span>{}</a></li>"#, i.id, i.href, svg(i.icon, "ico"), i.name, count(i.id));
        }
        out.push_str("</ul>");
    }
    out + "</nav>"
}

/// 登入後每一頁後台的外框。
pub(super) fn frame(user: Role, active: &str, title: &str, crumb: &str, sver: usize, ctx: (&str, &str), body: &str) -> String {
    let (group, page) = place(active);
    let mut path = String::from("<span>管理後台</span>");
    for part in [group, page, crumb].iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().windows(2) {
        if part[0] != part[1] {
            let _ = write!(path, "<span>/</span><span>{}</span>", e(part[0]));
        }
    }
    let last = if crumb.is_empty() { page } else { crumb };
    let _ = write!(path, "<span>/</span><strong id=\"crumb\">{}</strong>", e(last));
    let menu = nav(user, active);
    let find = if user == Role::Admin {
        format!(
            r#"<form class="o-find" method="GET" action="/admin/find" role="search"><label class="sr-only" for="o-q">找頁面、床位或紀錄</label><input id="o-q" type="search" name="q" maxlength="48" placeholder="找頁面、床位或紀錄" autocomplete="off" required><button type="submit" aria-label="搜尋">{}</button></form>"#,
            svg("search", "ico")
        )
    } else {
        String::new()
    };
    let mark = r#"<span class="brand-mark" aria-hidden="true"><i></i><i></i></span>"#;
    format!(
        r##"<!doctype html><html lang="zh-Hant-TW"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover"><meta name="application-name" content="GenAI護理交接班系統"><meta name="theme-color" content="#1d1828"><title>{title} · 管理後台 · GenAI護理交接班系統</title><link rel="icon" href="data:,"><link rel="stylesheet" href="/station.css"><link rel="stylesheet" href="/office.css"><script type="module" src="/enhance.js"></script></head><body class="office" data-access="session" data-portal="back" data-case="{case}" data-role="{role}" data-user-name="{name}" data-reset-epoch="{epoch}" data-state-ver="{sver}"><a class="skip" href="#main">跳到主要內容</a>
<aside class="o-side"><a class="o-brand" href="/admin/dashboard" aria-label="GenAI護理交接班系統管理後台首頁">{mark}<span><b>GenAI護理交接班系統</b><small>管理後台</small></span></a>{menu}
<div class="o-side-foot"><button type="button" data-help aria-haspopup="dialog">{help}操作指引</button><noscript><style>.o-side-foot [data-help],#close-guide{{display:none}}#guide:target{{display:block;position:static;margin:24px auto}}</style><a href="#guide">操作指引</a><br></noscript>只在這台電腦使用<br>版本 {ver}，{rev} 修訂</div></aside>
<div class="o-main"><header class="o-top"><details class="o-menu"><summary>選單</summary>{menu}</details><p class="o-crumb">{path}</p><span class="o-env">教學版　合成資料</span>{find}<div class="o-who"><span id="account-name">{name}{label}</span><form method="POST" action="/admin/logout"><button type="submit" id="log-out">登出</button></form></div></header>
<main id="main" tabindex="-1">{unread}{body}</main></div>{guide}<div id="save-note" role="status" aria-live="polite"></div></body></html>"##,
        title = e(title),
        case = ctx.0,
        epoch = e(ctx.1),
        role = user.as_str(),
        name = e(user.display_name()),
        label = if user.display_name() == role_label(user.as_str()) { String::new() } else { format!(r#"<small id="account-role">{}</small>"#, role_label(user.as_str())) },
        help = svg("book", "ico"),
        ver = env!("CARGO_PKG_VERSION"),
        rev = crate::REVISION,
        guide = super::guide_dialog(Portal::Back),
        unread = unread(),
    )
}

/// 前台每一頁上方的公告。
pub(super) fn banner() -> String {
    let now = ISO8601::now_ms();
    let notices: String = ambient(|a| {
        a.notices
            .iter()
            .flatten()
            .filter(|n| n.live(now))
            .map(|n| {
                let until = if n.until.is_empty() { String::new() } else { format!("<small>顯示到 {}</small>", when(&n.until)) };
                format!(
                    r#"<div class="o-banner" data-level="{}" role="note"><span><b>{}　{}</b>{}{until}</span></div>"#,
                    n.level,
                    notices::level_name(&n.level),
                    e(&n.title),
                    e(&n.body)
                )
            })
            .collect()
    });
    format!("{}{notices}", unread())
}

// ——— 共用元件 ———

/// 臺灣時間的年月日時分。
pub(super) fn when(at: &str) -> String {
    ISO8601::parse_any_ms(at).map_or_else(String::new, when_ms)
}
pub(super) fn when_ms(ms: i64) -> String {
    let text = ISO8601::format_ms(ms + 8 * 3_600_000);
    format!(r#"<time datetime="{}">{} {}</time>"#, ISO8601::format_ms(ms), &text[..10], &text[11..16])
}
/// 距離現在多久。
pub(super) fn ago(ms: i64, now: i64) -> String {
    if now - ms < 60_000 { "剛剛".into() } else { format!("{}前", crate::office::health::span(now - ms)) }
}
/// 狀態標籤：圖示加文字。
pub(super) fn chip(state: &str, text: &str) -> String {
    let icon = match state {
        "ok" => r#"<path d="m5 12.5 4.5 4.5L19 7.5"/>"#,
        "warn" => r#"<path d="M12 4 2.8 20h18.4zM12 10v4m0 3v.01"/>"#,
        "down" => r#"<circle cx="12" cy="12" r="9"/><path d="m8.5 8.5 7 7m0-7-7 7"/>"#,
        "info" => r#"<circle cx="12" cy="12" r="9"/><path d="M12 11v5m0-8.5v.01"/>"#,
        _ => r#"<path d="M6 12h12"/>"#,
    };
    format!(r#"<span class="o-chip" data-s="{state}"><svg viewBox="0 0 24 24" aria-hidden="true">{icon}</svg>{}</span>"#, e(text))
}
pub(super) fn service(state: State) -> String {
    chip(state.key(), state.name())
}
pub(super) fn outcome(key: &str) -> String {
    chip(match key { "ok" => "ok", "denied" => "warn", _ => "down" }, audit::outcome_name(key))
}
pub(super) fn head(title: &str, sub: &str, acts: &str) -> String {
    // 後台常開著不關，看得到這一頁是幾點的資料，才知道要不要重新整理。
    format!(r#"<header class="o-head"><div><h1>{title}</h1><p>{sub}</p></div><div class="o-head-act"><span class="o-asof">資料時間 {}</span>{acts}</div></header>"#, when_ms(ISO8601::now_ms()))
}
/// 做完或沒做成的訊息。跟著畫面走，不蓋住內容。
pub(super) fn flash(msg: Option<&str>, err: Option<&str>) -> String {
    match (err, msg) {
        (Some(text), _) => format!(r#"<div class="o-flash nd-feedback nd-error" role="alert"><span>{}</span></div>"#, e(text)),
        (_, Some(text)) => format!(r#"<div class="o-flash nd-feedback"{} role="status"><span>{}</span></div>"#, if super::care(msg) { r#" data-s="warn""# } else { "" }, e(text)),
        _ => String::new(),
    }
}
pub(super) fn panel(id: &str, title: &str, note: &str, side: &str, body: &str) -> String {
    let note = if note.is_empty() { String::new() } else { format!("<p>{note}</p>") };
    format!(r#"<section class="o-panel" id="{id}" aria-labelledby="{id}-h"><header><h2 id="{id}-h">{title}</h2>{side}{note}</header>{body}</section>"#)
}
pub(super) fn body(inner: &str) -> String {
    format!(r#"<div class="o-body">{inner}</div>"#)
}
/// 表格。`cols` 是欄名和對齊類別，窄螢幕時欄名會跟著每一格。
pub(super) fn table(caption: &str, cols: &[(&str, &str)], rows: &[Vec<String>], class: &str) -> String {
    sortable(caption, cols, rows, class, |_| None)
}
/// 欄名可以按的表格。`by` 回傳那一欄的連結，以及目前是不是照這一欄由小到大排。
pub(super) fn sortable(caption: &str, cols: &[(&str, &str)], rows: &[Vec<String>], class: &str, by: impl Fn(&str) -> Option<(String, Option<bool>)>) -> String {
    let mut out = format!(r#"<div class="o-scroll"><table class="o-table {class}"><caption class="sr-only">{caption}</caption><thead><tr>"#);
    for (name, kind) in cols {
        let (mark, text) = match by(name) {
            Some((href, on)) => {
                let (aria, arrow) = match on {
                    Some(true) => (r#" aria-sort="ascending""#, " ↑"),
                    Some(false) => (r#" aria-sort="descending""#, " ↓"),
                    None => ("", ""),
                };
                (aria, format!(r#"<a href="{href}">{name}<span aria-hidden="true">{arrow}</span></a>"#))
            }
            None if name.is_empty() => ("", r#"<span class="sr-only">操作</span>"#.to_owned()),
            None => ("", (*name).to_owned()),
        };
        let _ = write!(out, r#"<th scope="col" class="{kind}"{mark}>{text}</th>"#);
    }
    out.push_str("</tr></thead><tbody>");
    for row in rows {
        out.push_str("<tr>");
        for (n, cell) in row.iter().enumerate() {
            let (name, kind) = cols.get(n).copied().unwrap_or_default();
            if n == 0 {
                let _ = write!(out, r#"<th scope="row" class="{kind}">{cell}</th>"#);
            } else {
                let label = if name.is_empty() { String::new() } else { format!(r#" data-l="{name}""#) };
                let _ = write!(out, r#"<td class="{kind}"{label}>{cell}</td>"#);
            }
        }
        out.push_str("</tr>");
    }
    out + "</tbody></table></div>"
}
pub(super) fn empty(title: &str, text: &str) -> String {
    format!(r#"<p class="o-empty"><b>{title}</b>{text}</p>"#)
}
/// 數字卡。說明寫清楚分母或範圍。
pub(super) fn stats(items: &[(&str, String, &str, String, &str)]) -> String {
    let mut out = String::from(r#"<ul class="o-stats">"#);
    for (name, value, unit, note, level_href) in items {
        let (level, href) = level_href.split_once('|').unwrap_or(("", level_href));
        let inner = format!("<span>{name}</span><b>{value}<small>{unit}</small></b><em>{note}</em>");
        let level = if level.is_empty() { String::new() } else { format!(r#" data-level="{level}""#) };
        if href.is_empty() {
            let _ = write!(out, "<li{level}><div>{inner}</div></li>");
        } else {
            let _ = write!(out, r#"<li{level}><a href="{href}">{inner}</a></li>"#);
        }
    }
    out + "</ul>"
}
pub(super) fn options(items: &[(&str, &str)], current: &str) -> String {
    items
        .iter()
        .map(|(key, name)| format!(r#"<option value="{key}"{}>{name}</option>"#, if *key == current { " selected" } else { "" }))
        .collect()
}
/// 只有一個按鈕的表單。
pub(super) fn button(action: &str, fields: &[(&str, &str)], label: &str, kind: &str) -> String {
    let inputs: String = fields.iter().map(|(k, v)| hidden(k, &e(v))).collect();
    format!(r#"<form class="o-inline" method="POST" action="{action}">{inputs}<button class="o-btn" data-kind="{kind}" data-size="s" type="submit">{label}</button></form>"#)
}
/// 床號加代碼。
pub(super) fn bed(id: CaseId) -> String {
    let fx = crate::workflow::Workflow::fixtures().fixture(id);
    format!("{}<small>{}</small>", e(&fx.bed), id.as_str())
}
/// 這筆紀錄是誰做的。打錯密碼的人還沒登入，不算在任何帳號頭上。
pub(super) fn who(kind: &str, username: &str) -> &'static str {
    match (kind, username) {
        ("signin", "") => "未登入",
        _ => account_name(username),
    }
}
pub(super) fn account_name(username: &str) -> &'static str {
    Role::ALL.into_iter().find(|r| r.username() == username).map_or("系統", |r| role_label(r.as_str()))
}
