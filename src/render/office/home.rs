//! 總覽：先列要處理的事，再看交班進度、服務狀態和最近的重要紀錄。
use super::*;
use crate::office::{accounts, audit::Entry, health::Check, tickets::Ticket};
use crate::{CaseState, Phase};

/// 一件要處理的事。寫清楚哪一床或哪一項、為什麼、由誰接手，按鈕帶到能處理的地方。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Todo {
    pub level: &'static str,
    pub rank: u8,
    pub title: String,
    pub detail: String,
    pub href: String,
    pub act: &'static str,
}
pub(crate) struct Glance<'a> {
    pub cases: &'a [CaseState; 13],
    pub todo: &'a [Todo],
    pub checks: &'a [Check],
    pub recent: &'a [Entry],
    /// 今天的發布、擋下、撤回次數。
    pub today: [i64; 3],
    /// 今天起草沒成功的次數，包含逾時和沒有採用。
    pub misses: usize,
    pub online: usize,
}

/// 床位以外要處理的事：服務異常、停用的版本、沒結案的回報、鎖住的帳號。
pub(crate) fn beyond_beds(checks: &[Check], tickets: &[Ticket], locked: &[(Role, i64)]) -> Vec<Todo> {
    let mut out = Vec::new();
    for c in checks {
        let (level, rank) = match c.state {
            State::Down => ("down", 0),
            State::Warn if matches!(c.key, "model" | "template") => ("down", 1),
            State::Warn => ("warn", 8),
            _ => continue,
        };
        out.push(Todo {
            level,
            rank,
            title: format!("{}　{}", c.name, c.value),
            detail: c.note.clone(),
            href: if c.href.is_empty() { "/admin/system".into() } else { c.href.into() },
            act: "查看",
        });
    }
    for t in tickets.iter().filter(|t| t.open()) {
        let fresh = t.state == "new";
        out.push(Todo {
            level: if fresh && t.kind == "draft" { "down" } else { "warn" },
            rank: if fresh { 3 } else { 9 },
            title: format!("問題回報 {}　{}", t.no, crate::office::tickets::kind_name(&t.kind)),
            detail: format!(
                "{}{}回報，{}",
                if t.bed.is_empty() { String::new() } else { format!("{}，", target(&t.bed)) },
                account_name(&t.actor),
                crate::office::tickets::state_name(&t.state)
            ),
            href: format!("/admin/tickets#t{}", t.no),
            act: if fresh { "處理" } else { "繼續處理" },
        });
    }
    for (role, until) in locked {
        let at = ISO8601::format_ms(until + 8 * 3_600_000);
        out.push(Todo {
            level: "warn",
            rank: 5,
            title: format!("{}的帳號鎖住了", role_label(role.as_str())),
            detail: format!("連續打錯密碼，{} 會自動解開", &at[11..16]),
            href: "/admin/accounts".into(),
            act: "查看",
        });
    }
    out
}

pub(crate) fn incidents(items: &[crate::office::incidents::Incident], now: i64) -> Vec<Todo> {
    use crate::office::incidents::{label, KINDS, LEVELS};
    let today = crate::clinical::taipei_date(now);
    let mut out = Vec::new();
    for i in items {
        let title = format!("事故 {}　{}", i.no, label(&KINDS, &i.kind));
        if i.state == "open" {
            let what = if i.kind == "system" {
                format!("停機補登還有 {} 床沒核對", i.remaining())
            } else if i.bed.is_empty() {
                "處理中".into()
            } else {
                target(&i.bed)
            };
            out.push(Todo {
                level: if i.urgent() { "down" } else { "warn" },
                rank: if i.urgent() { 2 } else { 5 },
                title, detail: format!("{}　{what}", label(&LEVELS, &i.level)),
                href: format!("/admin/incidents#i{}", i.no), act: "處理事故",
            });
        } else if i.due_by(&today) {
            out.push(Todo {
                level: "warn", rank: 8, title, detail: format!("改善檢視到期　{}", i.due),
                href: format!("/admin/incidents?tab=closed#i{}", i.no), act: "檢視改善",
            });
        }
    }
    out
}

fn list(user: Role, items: &[Todo]) -> String {
    if items.is_empty() {
        return empty("目前沒有要處理的事", "有逾時、疑點、回報或服務異常時，會列在這裡。");
    }
    let mut out = String::from(r#"<ol class="o-todo">"#);
    // 事故沒有其他床位清單可以代查，排在前八件以後的也要列出。
    let mut shown = 0;
    for t in items {
        if shown >= 8 && !t.href.starts_with("/admin/incidents") {
            continue;
        }
        shown += 1;
        let act = if user == Role::Admin {
            format!(r#"<a class="o-btn" data-size="s" href="{}">{}<span class="sr-only">　{}</span></a>"#, e(&t.href), t.act, e(&t.title))
        } else {
            String::new()
        };
        let _ = write!(
            out,
            r#"<li data-todo="{}">{}<div><strong>{}</strong><p>{}</p></div>{act}</li>"#,
            t.level,
            chip(t.level, if t.level == "down" { "先處理" } else { "要留意" }),
            e(&t.title),
            e(&t.detail)
        );
    }
    out.push_str("</ol>");
    if items.len() > shown {
        let more = if user == Role::Admin { r#"<nav><a class="o-btn" data-size="s" href="/admin/triage">看全部床位</a><a class="o-btn" data-size="s" href="/admin/tickets">看全部回報</a></nav>"# } else { "" };
        let _ = write!(out, r#"<div class="o-pages"><span>另有 {} 件</span>{more}</div>"#, items.len() - shown);
    }
    out
}

const STAGES: [(Phase, &str, &str); 5] = [
    (Phase::Prepare, "核對來源", "#6d6480"),
    (Phase::Review, "草稿覆核", "#8a5a0b"),
    (Phase::Receive, "等候承接", "#2f56ab"),
    (Phase::Tasks, "待辦追蹤", "#5a3ea8"),
    (Phase::Done, "已結案", "#1c6e47"),
];
fn progress(cases: &[CaseState; 13]) -> String {
    let (mut bar, mut keys) = (String::new(), String::new());
    for (phase, name, color) in STAGES {
        let beds: Vec<_> = CaseId::ALL.into_iter().filter(|id| cases[id.idx()].phase == phase).collect();
        if !beds.is_empty() {
            let _ = write!(bar, r#"<span style="flex:{};background:{color}">{}</span>"#, beds.len(), beds.len());
        }
        let _ = write!(keys, r#"<li><i style="background:{color}"></i>{name} {} 床</li>"#, beds.len());
    }
    body(&format!(r#"<div class="o-flow" aria-hidden="true">{bar}</div><ul class="o-keys">{keys}</ul>"#))
}
/// 答辯和展示常用的入口。內容都在別頁，這裡只指路。
fn shortcuts() -> String {
    let rows: String = [
        ("/admin/class#desk-quality", "驗收結果", "12 題主測、漏轉與亂轉，以及語音比對"),
        ("/admin/golden", "黃金測試集", "三版提示逐題對照，也可以做兩題盲測"),
        ("/admin/safety/checks", "例外驗證", "本版模型的試跑原件和 25 題規則檢查"),
        ("/admin/safety/value#day30", "第 30 天的決定", "目前的十床結果符合哪一列，下一步是什麼"),
    ]
    .iter()
    .map(|(href, name, text)| format!(r#"<li><a href="{href}"><b>{name}</b><span>{text}</span></a></li>"#))
    .collect();
    body(&format!(r#"<ul class="o-short">{rows}</ul>"#))
}
/// 有問題的逐項列出，正常的收成一行。全部明細在系統狀態。
pub(super) fn services(checks: &[Check]) -> String {
    let mut out = String::from(r#"<ul class="o-svc">"#);
    let fine: Vec<_> = checks.iter().filter(|c| c.state == State::Ok).map(|c| c.name).collect();
    if !fine.is_empty() {
        let _ = write!(out, r#"<li data-check="fine"><div><b>{} 項正常</b><small>　{}</small></div>{}</li>"#, fine.len(), fine.join("、"), service(State::Ok));
    }
    for c in checks.iter().filter(|c| c.state != State::Ok) {
        let _ = write!(out, r#"<li data-check="{}"><div><b>{}</b><small>　{}</small></div>{}</li>"#, c.key, c.name, e(&c.value), service(c.state));
    }
    out + "</ul>"
}
fn recent(rows: &[Entry]) -> String {
    if rows.is_empty() {
        return empty("還沒有紀錄", "登入、發布、設定變更等動作都會記在這裡。");
    }
    // 連續幾筆一樣的動作併成一列，免得打錯三次密碼就占掉三列。
    let mut merged: Vec<(&Entry, usize)> = Vec::new();
    for r in rows {
        match merged.last_mut() {
            Some((last, n)) if (&last.action, &last.target, &last.actor, &last.outcome) == (&r.action, &r.target, &r.actor, &r.outcome) => *n += 1,
            _ => merged.push((r, 1)),
        }
    }
    let rows: Vec<_> = merged
        .iter()
        .take(8)
        .map(|(r, n)| {
            let times = if *n > 1 { format!("　連續 {n} 次") } else { String::new() };
            vec![when(&r.at), format!("{}{times}", e(&r.action)), e(&target(&r.target)), who(&r.kind, &r.actor).into(), outcome(&r.outcome)]
        })
        .collect();
    table("最近的重要紀錄", &[("時間", "t"), ("做了什麼", ""), ("對象", ""), ("誰", "w"), ("結果", "")], &rows, "")
}
/// 床位代碼加上床號，其他照原樣。
pub(super) fn target(raw: &str) -> String {
    match CaseId::parse(raw) {
        Some(id) => format!("{} {raw}", crate::workflow::Workflow::fixtures().fixture(id).bed),
        None if raw == "all" => "全部 13 床".into(),
        None => match raw {
            "model" => "B 本機模型".into(),
            "template" => "C 固定範本".into(),
            // 設定的代碼給程式用，畫面上寫它屬於哪一組設定。
            _ => crate::office::config::SPECS.iter().find(|s| s.key == raw).map(|s| s.group.to_owned())
                .or_else(|| Role::ALL.into_iter().find(|r| r.username() == raw).map(|r| role_label(r.as_str()).to_owned()))
                .unwrap_or_else(|| raw.to_owned()),
        },
    }
}

pub(crate) fn page(user: Role, g: &Glance<'_>, sver: usize, msg: Option<&str>, err: Option<&str>) -> String {
    let now = ISO8601::now_ms();
    let admin = user == Role::Admin;
    let of = |phase: Phase| g.cases.iter().filter(|c| c.phase == phase).count();
    let accepted = of(Phase::Tasks) + of(Phase::Done);
    let waiting: Vec<i64> = g.cases.iter().filter(|c| c.phase == Phase::Receive).filter_map(|c| c.versions.last()).filter_map(|v| ISO8601::parse_any_ms(v.at.as_str())).collect();
    let tasks = |late: bool| -> usize {
        g.cases
            .iter()
            .map(|c| c.tasks.iter().filter(|t| crate::clinical::ongoing(c, t)).filter(|t| !late || crate::clinical::latest(c, t).is_some_and(|p| p.overdue(now))).count())
            .sum()
    };
    let (open, late) = (tasks(false), tasks(true));
    // 沒有填日期的待辦不會判定逾時。不說出來，會以為每一件都有人在追。
    let undated: usize = g.cases.iter().map(|c| c.tasks.iter().filter(|t| crate::clinical::ongoing(c, t)).filter(|t| crate::clinical::latest(c, t).is_none_or(|p| p.due_date.is_empty())).count()).sum();
    let due = match (late, undated) {
        (0, 0) => "沒有逾時".to_owned(),
        (0, n) => format!("沒有逾時，{n} 項還沒填追蹤期限"),
        (late, 0) => format!("{late} 項已逾時"),
        (late, n) => format!("{late} 項已逾時，{n} 項還沒填追蹤期限"),
    };
    let link = |path: &str, level: &str| format!("{level}|{}", if admin { path } else { "" });
    let ([published, blocked, recalled], misses) = (g.today, g.misses);
    let cards = stats(&[
        ("已承接", accepted.to_string(), "／13 床", format!("其中 {} 床已結案", of(Phase::Done)), &link("/admin/triage?filter=all", "")),
        (
            "等候承接",
            waiting.len().to_string(),
            "床",
            waiting.iter().min().map_or("沒有發布後等人承接的床".into(), |at| crate::office::health::lasted("等最久的一床等了", now - at)),
            &link("/admin/triage?filter=receive", ""),
        ),
        ("承接後未結待辦", open.to_string(), "項", due, &link("/admin/triage?filter=tasks", if late > 0 { "down" } else { "" })),
        ("今天擋下的發布", blocked.to_string(), "次", format!("今天發布 {published} 版，撤回 {recalled} 版，起草沒成功 {misses} 次"), &link("/admin/audit?view=blocked", "")),
    ]);
    let urgent = g.todo.iter().filter(|t| t.level == "down").count();
    let note = if g.todo.is_empty() { String::new() } else { format!("共 {} 件，{urgent} 件要先處理。逾時依這台電腦的時間判斷。", g.todo.len()) };
    let more = if admin { r#"<a href="/admin/triage">床位與待辦</a>"# } else { "" };
    let all = r#"<a href="/admin/audit">全部稽核紀錄</a>"#;
    let status = r#"<a href="/admin/system">系統狀態</a>"#;
    let shown = if admin { panel("shortcuts", "驗收與評核", "", r#"<a href="/admin/class">全部</a>"#, &shortcuts()) } else { String::new() };
    let html = format!(
        "{}{}{}{}<div class=\"o-split\"><div class=\"o-stack\">{}{}</div><div class=\"o-stack\">{}{shown}</div></div>",
        head(if admin { "總覽" } else { "系統監看" }, if admin { "先處理下面列出的事，再看今天的進度和服務狀態。" } else { "只能查看，不能變更。看得到進度、服務狀態和誰做了什麼，看不到交班內容。" }, r#"<a class="o-btn" href="/admin/dashboard">重新整理</a>"#),
        flash(msg, err),
        panel("todo", "需要處理", &note, more, &list(user, g.todo)),
        cards,
        panel("progress", "交班進度", "", "", &progress(g.cases)),
        panel("recent", "最近的重要紀錄", "發布、擋下、撤回、停用、設定和帳號變更。一般登入、查閱和流程步驟到稽核紀錄看。", all, &recent(g.recent)),
        panel("services", "服務狀態", &format!("目前有 {} 個登入中。", g.online), status, &services(g.checks)),
    );
    let (id, title) = if admin { ("dashboard", "總覽") } else { ("dashboard", "系統監看") };
    super::super::shell(Portal::Back, Some(user), id, title, "", sver, None, &html)
}
/// 帳號目前是不是鎖住，給總覽用。
pub(crate) fn locked(db: &rusqlite::Connection, cfg: &crate::office::config::Config, now: i64) -> crate::database::Result<Vec<(Role, i64)>> {
    let mut out = Vec::new();
    for role in Role::ALL {
        if let Some(until) = accounts::locked_until(db, role, cfg, now)? {
            out.push((role, until));
        }
    }
    Ok(out)
}
