//! 公告、問題回報，以及前台的回報頁。
use super::*;
use crate::office::{
    notices::LEVELS,
    tickets::{self, Ticket},
};

pub(crate) fn notices_page(user: Role, items: &[Notice], sver: usize, msg: Option<&str>, err: Option<&str>, kept: &[(String, String)]) -> String {
    let now = ISO8601::now_ms();
    let was = |key: &str| kept.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v.as_str());
    let rows: Vec<_> = items
        .iter()
        .map(|n| {
            let live = n.live(now);
            let state = if live { chip("ok", "顯示中") } else if n.closed_at.is_empty() { chip("off", "已到期") } else { chip("off", "已撤下") };
            let until = if n.until.is_empty() { "撤下為止".into() } else { when(&n.until) };
            vec![
                format!("{}<small>{}</small>", e(&n.title), e(&n.body)),
                chip(match n.level.as_str() { "stop" => "down", "warn" => "warn", _ => "info" }, notices::level_name(&n.level)),
                state,
                when(&n.at),
                until,
                if live { button("/admin/notices", &[("op", "close"), ("no", &n.no.to_string())], "撤下", "danger") } else { String::new() },
            ]
        })
        .collect();
    let list = if rows.is_empty() {
        empty("還沒有發布過公告", "停機、停用起草版本或規則改變時，可以在這裡告訴前台。")
    } else {
        table("公告", &[("公告", ""), ("類別", ""), ("狀態", ""), ("發布", "t"), ("顯示到", "t"), ("", "act")], &rows, "")
    };
    let form = body(&format!(
        r#"<form class="o-form policy-form" method="POST" action="/admin/notices"><input type="hidden" name="op" value="publish"><div class="row"><label class="o-field">類別<select name="level">{}</select></label><label class="o-field">顯示到哪一天<input type="date" name="date" value="{}"><small>沒有填就一直顯示到撤下</small></label><label class="o-field">時間<input type="time" name="time" value="{}"></label></div>
<label class="o-field">標題<input name="title" maxlength="40" required value="{}" placeholder="例如今晚 20:00 暫停使用"></label><label class="o-field">內容<textarea name="body" rows="3" maxlength="300" required placeholder="發生什麼事、要怎麼做、找誰">{}</textarea><small>前台三個角色每一頁都看得到。請不要寫姓名或電話。</small></label><div class="end"><button class="o-btn" data-kind="main" type="submit">發布公告</button></div></form>"#,
        options(&LEVELS, was("level")),
        e(was("date")),
        e(was("time")),
        e(was("title")),
        e(was("body"))
    ));
    let html = format!(
        "{}{}{}{}",
        head("公告", "發布後會顯示在前台每一頁的上方。最多同時三則。", ""),
        flash(msg, err),
        panel("new", "發布新公告", "", "", &form),
        panel("notices", "公告紀錄", "", "", &list)
    );
    super::super::shell(Portal::Back, Some(user), "notices", "公告", "", sver, None, &html)
}

fn steps(t: &Ticket) -> String {
    if t.steps.is_empty() {
        return String::new();
    }
    let rows: String = t.steps.iter().map(|s| format!("<li>{}　{}　{}</li>", when(&s.at), tickets::state_name(&s.state), e(&s.note))).collect();
    format!("<ul class=\"o-steps\">{rows}</ul>")
}
fn state(t: &Ticket) -> String {
    chip(match t.state.as_str() { "new" => "warn", "working" => "info", _ => "ok" }, tickets::state_name(&t.state))
}
fn about(t: &Ticket) -> String {
    let Some(id) = CaseId::parse(&t.bed) else { return "沒有指定床位".into() };
    let how = match t.engine.as_str() { "model" => "，B 模型起草", "template" => "，C 範本起草", "filled" => "，B 未採用，帶入 C 原文", "manual" => "，自行撰寫", _ => "" };
    let version = if t.edition.is_empty() { "還沒發布過".to_owned() } else { format!("第 {} 版", t.edition) };
    format!(r#"<a href="/admin/case/{0}">{1}</a>　<a href="/admin/audit?bed={0}&amp;from=">查這床的稽核紀錄</a><small>{version}{how}</small>"#, id.as_str(), e(&crate::workflow::Workflow::fixtures().fixture(id).bed))
}

pub(crate) fn tickets_page(user: Role, items: &[Ticket], closed: bool, sver: usize, msg: Option<&str>, err: Option<&str>, kept: &[(String, String)], at: Option<i64>) -> String {
    // 別人先更新過時，這裡打好的說明還在，看過新的進度再決定要不要送。
    let was = |key: &str| kept.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v.as_str());
    let mut shown: Vec<_> = items.iter().filter(|t| t.open() != closed).collect();
    if !closed {
        // 稿件有錯的先處理，其他的先送先處理。
        shown.sort_by_key(|t| (t.kind != "draft", t.no));
    }
    // 送出後會停在那一筆，訊息跟著放在那裡。那一筆不在清單時才放頁首。
    let at = at.filter(|no| shown.iter().any(|t| t.no == *no));
    let (open, done) = (items.iter().filter(|t| t.open()).count(), items.iter().filter(|t| !t.open()).count());
    let tab = |on: bool, href: &str, name: &str, n: usize| format!(r#"<li><a href="{href}"{}>{name}　{n}</a></li>"#, if on { r#" aria-current="page""# } else { "" });
    let list = if shown.is_empty() {
        empty(if closed { "還沒有結案的回報" } else { "沒有待處理的回報" }, "前台每一頁左側的「回報問題」都可以送出。")
    } else {
        let mut out = String::from(r#"<ol class="o-tickets">"#);
        for t in &shown {
            let mut stop = if t.kind == "draft" && matches!(t.engine.as_str(), "model" | "template" | "filled") && t.open() {
                format!(r#"<p class="o-note">這份稿{}。確認是起草造成的錯誤時，請先到<a href="/admin/governance">版本治理</a>停用，再逐床查證。</p>"#, match t.engine.as_str() { "model" => "由 B 本機模型起草", "template" => "由 C 固定範本起草", _ => "帶入的原文和 C 固定範本是同一套規則" })
            } else {
                String::new()
            };
            if t.kind == "draft" && t.open() {
                let _ = write!(stop, r#"<p class="o-note"><a href="/admin/incidents?ticket={}#new">登錄成事故</a></p>"#, t.no);
            }
            let form = if t.open() {
                format!(
                    r#"<form class="o-form policy-form" method="POST" action="/admin/tickets"><input type="hidden" name="no" value="{}"><input type="hidden" name="steps" value="{}"><label class="o-field">做了什麼，結果如何<textarea name="note" rows="2" minlength="4" maxlength="400" required>{}</textarea><small>回報的人看得到這段文字。</small></label><div class="end"><button class="o-btn" data-kind="main" type="submit" name="state" value="working">記錄處理進度</button><button class="o-btn" type="submit" name="state" value="closed">結案</button></div></form>"#,
                    t.no,
                    t.steps.len(),
                    if was("no") == t.no.to_string() { e(was("note")) } else { Default::default() }
                )
            } else {
                String::new()
            };
            let _ = write!(
                out,
                r#"<li id="t{0}" data-ticket="{0}"><header><h3>{0}　{1}</h3>{2}</header>{8}<dl class="o-kv"><dt>回報</dt><dd>{3}　{4}</dd><dt>床位</dt><dd>{5}</dd><dt>回報者的說法</dt><dd>{6}</dd></dl>{7}{stop}{form}</li>"#,
                t.no,
                tickets::kind_name(&t.kind),
                state(t),
                when(&t.at),
                account_name(&t.actor),
                about(t),
                e(&t.body),
                steps(t),
                if at == Some(t.no) { flash(msg, err) } else { String::new() }
            );
        }
        out + "</ol>"
    };
    // 別人已經結案時，那一筆不在這個清單，打好的字另外列出來讓人複製。
    let lost = items.iter().find(|t| !t.open() && was("no") == t.no.to_string()).filter(|_| err.is_some() && !was("note").is_empty());
    let lost = lost.map_or_else(String::new, |t| panel("unsaved", "還沒存的說明", "", &format!(r#"<a href="/admin/tickets?closed=1#t{0}">看回報 {0} 的結案內容</a>"#, t.no), &body(&format!("<p>{}</p>", e(was("note"))))));
    let html = format!(
        "{}{}{lost}<ul class=\"o-tabs\">{}{}</ul>{}",
        head("問題回報", "前台回報稿件有錯、畫面問題或流程卡住時，在這裡處理到結案。回報的人看得到進度。", ""),
        if at.is_some() { String::new() } else { flash(msg, err) },
        tab(!closed, "/admin/tickets", "未結案", open),
        tab(closed, "/admin/tickets?closed=1", "已結案", done),
        panel("tickets", if closed { "已結案" } else { "還沒結案" }, "", "", &list)
    );
    super::super::shell(Portal::Back, Some(user), "tickets", "問題回報", "", sver, None, &html)
}

/// 前台的回報頁。看得到自己這個角色送出的回報和處理進度。
pub(crate) fn report_page(user: Role, items: &[Ticket], bed_id: Option<CaseId>, sver: usize, msg: Option<&str>, err: Option<&str>, kept: &[(String, String)]) -> String {
    let was = |key: &str| kept.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v.as_str());
    let picked = CaseId::parse(was("bed")).or(bed_id);
    let beds: String = CaseId::ALL
        .into_iter()
        .map(|id| format!(r#"<option value="{0}"{1}>{2} · {0}</option>"#, id.as_str(), if picked == Some(id) { " selected" } else { "" }, e(&crate::workflow::Workflow::fixtures().fixture(id).bed)))
        .collect();
    let mine: Vec<_> = items.iter().filter(|t| t.actor == user.username()).collect();
    let list = if mine.is_empty() {
        "<p class=\"v4-muted\">還沒有送出過回報。</p>".to_owned()
    } else {
        mine.iter()
            .map(|t| {
                let bed = if t.bed.is_empty() { String::new() } else { format!("　{}", home::target(&t.bed)) };
                format!(
                    r#"<li><p><strong>{}　{}</strong>{bed}　{}　{}</p><p>{}</p>{}</li>"#,
                    t.no,
                    tickets::kind_name(&t.kind),
                    tickets::state_name(&t.state),
                    when(&t.at),
                    e(&t.body),
                    steps(t)
                )
            })
            .collect::<String>()
    };
    let list = if mine.is_empty() { list } else { format!("<ol class=\"trace-list\">{list}</ol>") };
    let kind = if was("kind").is_empty() { if picked.is_some() { "draft" } else { "" } } else { was("kind") };
    let html = format!(
        r#"{}{}<section class="v4-panel"><h2>送出回報</h2><form class="policy-form" method="POST" action="/report"><input type="hidden" name="opened" value="{}"><label>哪一類問題<select name="kind" required><option value="">請選擇</option>{}</select></label><label>床位<select name="bed"><option value="">和床位無關</option>{beds}</select></label><label>發生什麼事<textarea name="body" rows="4" minlength="6" maxlength="600" required placeholder="例如 11 床第 2 版的血氧寫成 92 %，來源是 97 %">{}</textarea></label><p class="v4-muted">不要寫姓名或電話。已承接的稿有錯時，請先口頭通知接班者、待辦執行者和當班主管，並請交班者撤回更正。送出回報不會代替撤回。</p><button type="submit">送出回報</button></form></section><section class="v4-panel"><h2>我送出的回報</h2>{list}</section>"#,
        super::super::page_head("回報問題", "稿件有錯、畫面有問題或不知道怎麼繼續時，從這裡告訴管理者。"),
        super::super::fb_div("nd-feedback", msg, err, false),
        ISO8601::now_ms(),
        options(&tickets::KINDS, kind),
        e(was("body")),
    );
    super::super::shell(Portal::Front, Some(user), "report", "回報問題", "回報問題", sver, None, &html)
}
