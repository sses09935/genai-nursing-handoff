//! 帳號狀態、目前登入中的人，以及五個角色各能做什麼。
use super::*;
use crate::engine::Online;
use crate::office::{accounts::Account, config::Config};

/// 一個帳號在畫面上要顯示的資料。
pub(crate) struct Line {
    pub account: Account,
    pub last: Option<String>,
    pub failures: usize,
    pub locked: Option<i64>,
    /// 目前等這個角色處理的事，停用前要先交代。
    pub waiting: String,
}
const TABS: [(&str, &str); 3] = [("", "帳號"), ("online", "登入中"), ("roles", "角色權限")];

pub(crate) fn page(user: Role, tab: &str, lines: &[Line], online: &[Online], cfg: &Config, sver: usize, msg: Option<&str>, err: Option<&str>) -> String {
    let tab = TABS.iter().find(|(k, _)| *k == tab).map_or("", |(k, _)| k);
    let tabs: String = TABS
        .iter()
        .map(|(key, name)| {
            let here = if *key == tab { r#" aria-current="page""# } else { "" };
            let href = if key.is_empty() { "/admin/accounts".to_owned() } else { format!("/admin/accounts?tab={key}") };
            let n = if *key == "online" { format!("　{}", online.len()) } else { String::new() };
            format!(r#"<li><a href="{href}"{here}>{name}{n}</a></li>"#)
        })
        .collect();
    let inner = match tab {
        "online" => sessions(online, cfg),
        "roles" => matrix(),
        _ => accounts(lines, online, cfg),
    };
    let html = format!(
        "{}{}<ul class=\"o-tabs\">{tabs}</ul>{inner}",
        head("帳號與登入", "五個教學帳號各對應一個角色。停用、解鎖和結束登入都會記在稽核紀錄。", ""),
        flash(msg, err)
    );
    super::super::shell(Portal::Back, Some(user), "accounts", "帳號與登入", "", sver, None, &html)
}

fn accounts(lines: &[Line], online: &[Online], cfg: &Config) -> String {
    let rows: Vec<_> = lines
        .iter()
        .map(|l| {
            let role = l.account.role;
            let here = online.iter().filter(|o| o.role == role).count();
            let state = if l.account.disabled {
                format!("{}<small>{}　{}</small>", chip("off", "已停用"), when(&l.account.at), e(&l.account.note))
            } else if let Some(until) = l.locked {
                format!("{}<small>{} 自動解開</small>", chip("down", "鎖住了"), when_ms(until))
            } else if role.portal() == Portal::Front && !cfg.on("front-open") {
                format!(r#"{}<small><a href="/admin/settings#front-open">前台暫停使用中</a></small>"#, chip("off", "暫時不能登入"))
            } else {
                chip("ok", "可以登入")
            };
            let fails = if l.failures == 0 { "沒有".to_owned() } else { format!("{} 次", l.failures) };
            let who = format!(r#"<input type="hidden" name="role" value="{}">"#, role.as_str());
            let mut acts = String::new();
            if l.locked.is_some() {
                acts += &button("/admin/accounts", &[("role", role.as_str()), ("op", "unlock")], "解除鎖定", "");
            }
            if here > 0 && role != Role::Admin {
                acts += &button("/admin/accounts", &[("role", role.as_str()), ("op", "sign-out")], "結束登入", "");
            }
            if role == Role::Admin {
                acts += r#"<small>管理帳號不能停用</small>"#;
            } else {
                let (op, name, hint) = if l.account.disabled { ("enable", "恢復帳號", "例如已重新指派") } else { ("disable", "停用帳號", "例如人員異動，交回帳號") };
                let kind = if l.account.disabled { "main" } else { "danger" };
                let _ = write!(
                    acts,
                    r#"<details class="o-pop"><summary class="o-btn" data-size="s" data-kind="{}">{name}…</summary><form class="o-form policy-form" method="POST" action="/admin/accounts">{who}<input type="hidden" name="op" value="{op}"><label class="o-field">原因<textarea name="why" rows="2" minlength="4" maxlength="200" required placeholder="{hint}"></textarea><small>{}</small></label><div class="end"><button class="o-btn" data-kind="{kind}" type="submit">{name}</button></div></form></details>"#,
                    if l.account.disabled { "" } else { "danger" },
                    if l.account.disabled {
                        "恢復後可以馬上登入。".to_owned()
                    } else if l.waiting.is_empty() {
                        "這個帳號正在使用的畫面會立刻登出，已經存檔的稿不受影響。".into()
                    } else {
                        format!("還有{}在等這個角色，停用後沒有人能處理，請先交代。正在使用的畫面會立刻登出，已經存檔的稿不受影響。", l.waiting)
                    }
                );
            }
            vec![
                format!(r#"{}<small><code>{}</code>　<a href="/admin/audit?role={}">看紀錄</a></small>"#, role_label(role.as_str()), role.username(), role.as_str()),
                if role.portal() == Portal::Front { "前台" } else { "後台" }.into(),
                state,
                l.last.as_deref().map_or("還沒登入過".into(), when),
                format!("{here} 個"),
                fails,
                format!(r#"<div class="o-inline">{acts}</div>"#),
            ]
        })
        .collect();
    let rule = if cfg.lock_fails() == 0 {
        "目前設定為打錯密碼不鎖帳號。".to_owned()
    } else {
        format!("連續打錯 {} 次會鎖住 {} 分鐘。", cfg.lock_fails(), cfg.lock_minutes())
    };
    let list = table(
        "教學帳號",
        &[("帳號", ""), ("入口", ""), ("狀態", ""), ("最近登入", "t"), ("登入中", "n"), ("連續打錯", "n"), ("", "act")],
        &rows,
        "",
    );
    panel("accounts", "帳號", &rule, r#"<a href="/admin/settings#lock-fails">調整規則</a>"#, &list)
        + &panel(
            "limits",
            "這裡沒有的功能",
            "",
            "",
            &body("<p>這套系統用固定的教學帳號和密碼，登入頁就看得到，所以沒有新增帳號、改密碼和密碼期限。代號只能分辨角色，不能證明是哪一位真人。正式使用時要接醫院的單一登入，由醫院管理人員、密碼和兼任代理。</p>"),
        )
}

fn sessions(online: &[Online], cfg: &Config) -> String {
    let now = ISO8601::now_ms();
    let rows: Vec<_> = online
        .iter()
        .map(|o| {
            let idle = cfg.idle_ms();
            let end = if idle > 0 { o.until_ms.min(o.last_ms + idle) } else { o.until_ms };
            let act = if o.own { "<small>這是你現在的登入</small>".to_owned() } else { button("/admin/accounts", &[("op", "end-session"), ("session", &o.id)], "結束這次登入", "danger") };
            vec![
                format!("{}<small><code>{}</code></small>", role_label(o.role.as_str()), o.role.username()),
                format!("<code>{}</code>", o.id),
                when_ms(o.started_ms),
                ago(o.last_ms, now),
                when_ms(end),
                act,
            ]
        })
        .collect();
    let note = if cfg.idle_ms() > 0 { format!("{} 分鐘沒有動作會自動登出。", cfg.idle_ms() / 60_000) } else { "目前設定為不自動登出，登入滿 8 小時才會結束。".into() };
    let list = if rows.is_empty() {
        empty("目前沒有人登入", "")
    } else {
        table("登入中", &[("角色", ""), ("登入代號", ""), ("登入時間", "t"), ("最後動作", "t"), ("沒有動作時結束於", "t"), ("", "act")], &rows, "")
    };
    let all = if online.iter().any(|o| !o.own) { button("/admin/accounts", &[("op", "end-all")], "結束其他全部登入", "danger") } else { String::new() };
    panel("online", "登入中", &format!("{note} 工作站關閉後，所有登入都會結束。"), &all, &list)
}

/// 每一列：功能，以及交班、接班、執行、教學管理、系統監看各能做到什麼。
/// tests/office_pages.rs 會真的送出請求，逐格核對這張表和程式一致。
pub const RIGHTS: [(&str, &str, [&str; 5]); 18] = [
    ("交班流程", "核對來源、起草、改稿、發布、撤回", ["可以", "", "", "", ""]),
    ("交班流程", "閱讀、提問、承接、退回", ["", "可以", "", "", ""]),
    ("交班流程", "回覆疑點", ["可以", "", "", "", ""]),
    ("交班流程", "更新與結案待辦", ["", "", "可以", "", ""]),
    ("交班流程", "確認跨班接手", ["", "可以", "", "", ""]),
    ("交班流程", "查看交班稿與來源", ["可以", "可以", "", "可以", ""]),
    ("交班流程", "載入補充來源、覆核重大疑點", ["", "", "", "可以", ""]),
    ("問題回報", "回報問題", ["可以", "可以", "可以", "", ""]),
    ("問題回報", "處理回報", ["", "", "", "可以", ""]),
    ("後台", "看總覽與系統狀態", ["", "", "", "可以", "可以"]),
    ("後台", "看稽核紀錄並匯出", ["", "", "", "可以", "可以"]),
    ("後台", "停用、回測、恢復起草版本", ["", "", "", "可以", ""]),
    ("後台", "管理帳號與登入", ["", "", "", "可以", ""]),
    ("後台", "變更設定、發布公告", ["", "", "", "可以", ""]),
    ("後台", "備份、匯出、清除、還原", ["", "", "", "可以", ""]),
    ("後台", "評分、風險登錄與演練", ["", "", "", "可以", ""]),
    ("後台", "看流程與職責", ["可以", "可以", "可以", "可以", "可以"]),
    ("事故登錄", "登錄事故、核對補登、結案與檢視改善", ["", "", "", "可以", ""]),
];
fn matrix() -> String {
    let rows: Vec<_> = RIGHTS
        .iter()
        .map(|(group, name, who)| {
            let mut row = vec![format!("{name}<small>{group}</small>")];
            row.extend(who.iter().map(|v| if v.is_empty() { r#"<span class="no">不行</span>"#.to_owned() } else { format!(r#"<span class="yes">{v}</span>"#) }));
            row
        })
        .collect();
    panel(
        "roles",
        "角色權限",
        "權限寫在程式裡，由伺服器檢查，不能在這裡改。待辦執行者只看得到承接後的待辦，看不到整份交班稿和來源。同一個人兼任兩個角色時，要分別登入，紀錄才分得開。",
        "",
        &table("角色權限", &[("功能", ""), ("交班護理師", ""), ("接班護理師", ""), ("待辦執行者", ""), ("教學管理者", ""), ("系統監看員", "")], &rows, "o-matrix keep"),
    )
}
