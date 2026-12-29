//! 事故登錄、停機補登與結案後的改善檢視。
use super::*;
use crate::{
    clinical,
    database::Publication,
    engine::url_encode,
    office::{
        field,
        incidents::{label, Incident, KINDS, LEVELS, STATES},
    },
    workflow::Workflow,
};

type Fields = [(String, String)];

/// 上方小結，和最近 90 天的統計。清單放中間，打開頁面先看到要處理的。
fn summary(items: &[Incident], now: i64) -> (String, String) {
    let today = clinical::taipei_date(now);
    let open = items.iter().filter(|i| i.state == "open");
    let urgent = open.clone().filter(|i| i.urgent()).count();
    let due = items.iter().filter(|i| i.due_by(&today)).count();
    let cards = stats(&[
        ("未結案", open.count().to_string(), "件", "所有處理中的事故".into(), "/admin/incidents#incidents"),
        (
            "其中 2 級以上",
            urgent.to_string(),
            "件",
            "中度或重度，請先處理".into(),
            if urgent > 0 { "down|/admin/incidents#incidents" } else { "/admin/incidents#incidents" },
        ),
        ("改善檢視到期", due.to_string(), "件", "含今天到期，尚未檢視".into(), "/admin/incidents?tab=closed#incidents"),
    ]);
    let from = clinical::taipei_date(now - 89 * 86_400_000);
    let start = clinical::deadline_ms(&from, "00:00").unwrap_or(now);
    let mut counts = [(0, ""); KINDS.len()];
    for i in items {
        if ISO8601::parse_any_ms(&i.happened).is_some_and(|t| (start..=now).contains(&t)) {
            if let Some(n) = KINDS.iter().position(|(k, _)| *k == i.kind) {
                counts[n].0 += 1;
                counts[n].1 = counts[n].1.max(i.level.as_str());
            }
        }
    }
    let rows: Vec<_> = KINDS
        .iter()
        .zip(counts)
        .map(|((_, kind), (count, level))| {
            let high = if count == 0 { "—" } else { label(&LEVELS, level) };
            vec![(*kind).into(), count.to_string(), high.into()]
        })
        .collect();
    let list = table("最近 90 天的事故", &[("類別", ""), ("件數", "n"), ("最高嚴重度", "")], &rows, "");
    let recent = panel("recent", "最近 90 天的事故", &format!("依發生時間統計，從 {from} 到今天，含已結案的事故。"), "", &list);
    (cards, recent)
}

fn area(name: &str, title: &str, raw: &str) -> String {
    let (min, max) = if name == "body" { (6, 600) } else { (4, 400) };
    format!(
        r#"<label class="o-field">{title}<textarea name="{name}" rows="2" minlength="{min}" maxlength="{max}" required>{}</textarea><small>{min} 到 {max} 字</small></label>"#,
        e(raw)
    )
}

fn register(fields: &Fields, now: i64) -> String {
    let was = |k: &str| field(fields, k);
    let beds: String = CaseId::ALL
        .into_iter()
        .map(|id| {
            let selected = if was("bed") == id.as_str() { " selected" } else { "" };
            format!(r#"<option value="{}"{selected}>{}</option>"#, id.as_str(), home::target(id.as_str()))
        })
        .collect();
    let source: String = ["ticket", "run", "v"].iter().filter(|k| !was(k).is_empty()).map(|k| hidden(k, &e(was(k)))).collect();
    let note = if source.is_empty() {
        ""
    } else {
        "<p>已帶入原來的床位和說明。請先核對，補上嚴重度和當下處置再送出。</p>"
    };
    let form = format!(
        r#"{note}<form class="o-form policy-form" method="POST" action="/admin/incidents">{source}
<input type="hidden" name="op" value="create"><input type="hidden" name="opened" value="{now}">
<div class="row"><label class="o-field">類別<select name="kind" required><option value="">請選擇</option>{}</select></label>
<label class="o-field">嚴重度<select name="level" required><option value="">請選擇</option>{}</select></label>
<label class="o-field">床位<select name="bed"><option value="">沒有指定床位</option>{beds}</select><small>稿件有錯、漏交班或延誤時必填。</small></label></div>
<div class="row"><label class="o-field">發生日期<input type="date" name="date" max="{}" value="{}"></label>
<label class="o-field">發生時間<input type="time" name="time" value="{}"><small>臺灣時間。兩欄都留白就用現在。</small></label></div>
{}{}<div class="end"><button class="o-btn" type="submit" data-kind="main">登錄事故</button></div></form>"#,
        options(&KINDS, was("kind")),
        options(&LEVELS, was("level")),
        clinical::taipei_date(now),
        e(was("date")),
        e(was("time")),
        area("body", "發生什麼事", was("body")),
        area("action", "當下做了什麼", was("action"))
    );
    panel("new", "登錄新事故", "請用床號、角色或代號。不要填姓名、電話或貼上交班稿。", "", &body(&form))
}

fn about(i: &Incident, all: &[Publication]) -> String {
    let Some(id) = CaseId::parse(&i.bed) else { return "沒有指定床位".into() };
    let mut out = format!(r#"<a href="/admin/case/{}">{}</a>"#, id.as_str(), e(&home::target(id.as_str())));
    if i.edition.is_empty() {
        out.push_str("　還沒發布過");
    } else {
        // 清除後版次會重新編號。若有同版次的舊稿，列出發布時間供核對。
        let matches: Vec<_> = all.iter().filter(|p| p.case_id == i.bed && p.version.to_string() == i.edition && p.at <= i.at).collect();
        if matches.is_empty() {
            let _ = write!(out, "　第 {} 版（沒有封存稿）", e(&i.edition));
        }
        for p in &matches {
            let time = if matches.len() > 1 { format!("　{} 發布", when(&p.at)) } else { String::new() };
            let _ =
                write!(out, r#"　<a href="/admin/drafts?id={}&amp;v={}">第 {} 版{time}</a>"#, url_encode(&p.run.id), p.version, p.version);
        }
    }
    let how = match i.engine.as_str() {
        "model" => "B 本機模型",
        "template" => "C 固定範本",
        "filled" => "帶入本床原文",
        "manual" => "自行撰寫",
        _ => "沒有起草紀錄",
    };
    out + "　" + how
}

fn form(i: &Incident, op: &str, fields: &str, submit: &str) -> String {
    format!(
        r#"<form class="o-form policy-form" method="POST" action="/admin/incidents">
<input type="hidden" name="op" value="{op}"><input type="hidden" name="no" value="{}"><input type="hidden" name="steps" value="{}">
{fields}<div class="end"><button class="o-btn" data-kind="main" type="submit">{submit}</button></div></form>"#,
        i.no,
        i.steps.len()
    )
}

fn actions(i: &Incident, fields: &Fields, today: &str) -> String {
    let was = |k: &str| field(fields, k);
    if i.state == "checked" {
        return String::new();
    }
    if i.state == "closed" {
        return form(i, "check", &area("note", "改善檢視結果", was("note")), "登錄檢視結果");
    }
    let mut out = form(i, "update", &area("note", "這次做了什麼", was("note")), "更新進度");
    if i.kind == "system" {
        let boxes: String = CaseId::ALL
            .into_iter()
            .map(|id| {
                let checked = if i.beds.contains(&id) {
                    " checked disabled"
                } else if was(id.as_str()) == "yes" {
                    " checked"
                } else {
                    ""
                };
                format!(
                    r#"<label class="ke-check"><input type="checkbox" name="{}" value="yes"{checked}> {}</label>"#,
                    id.as_str(),
                    e(&Workflow::fixtures().fixture(id).bed)
                )
            })
            .collect();
        let status = if i.remaining() > 0 {
            format!("還有 {} 床沒核對。可分次儲存，存過的床位不能取消。全部核對後再填原因與改善做法。", i.remaining())
        } else {
            "13 床都已核對。".into()
        };
        let beds = format!(
            r#"<fieldset><legend>紙本已補登，並由另一人核對</legend><div class="row">{boxes}</div><small>{status}</small></fieldset>"#
        );
        if i.remaining() > 0 {
            out.push_str(&form(i, "beds", &beds, "儲存核對結果"));
            if was("op") != "close" {
                return out;
            }
        } else {
            out.push_str(&beds);
        }
    }
    let close = format!(
        r#"{}{}<div class="row"><label class="o-field">負責角色或代號<input name="owner" minlength="2" maxlength="40" value="{}" required><small>例如值班主管或 RN01。不要寫姓名或電話。</small></label>
<label class="o-field">改善檢視日期<input type="date" name="due" min="{today}" value="{}" required></label></div>"#,
        area("cause", "原因", was("cause")),
        area("fix", "怎麼避免再發生", was("fix")),
        e(was("owner")),
        e(was("due"))
    );
    let open = if was("op") == "close" { " open" } else { "" };
    let _ = write!(
        out,
        r#"<details class="o-more"{open}><summary>填寫原因與改善做法，辦理結案</summary>{}</details>"#,
        form(i, "close", &close, "結案")
    );
    out
}

fn entry(i: &Incident, all: &[Publication], fields: &Fields, today: &str, said: &str) -> String {
    let mut info = format!(
        r#"<dl class="o-kv"><dt>床位與版次</dt><dd>{}</dd><dt>發生</dt><dd>{}</dd><dt>登錄</dt><dd>{}　{}</dd><dt>發生什麼事</dt><dd>{}</dd><dt>當下處置</dt><dd>{}</dd>"#,
        about(i, all),
        when(&i.happened),
        when(&i.at),
        account_name(&i.actor),
        e(&i.body),
        e(&i.action)
    );
    if i.state != "open" {
        let due = if i.due_by(today) { chip("warn", "已到期") } else { String::new() };
        let _ = write!(
            info,
            "<dt>原因</dt><dd>{}</dd><dt>改善做法</dt><dd>{}</dd><dt>負責角色或代號</dt><dd>{}</dd><dt>改善檢視日期</dt><dd>{} {due}</dd>",
            e(&i.cause),
            e(&i.fix),
            e(&i.owner),
            e(&i.due)
        );
    }
    info.push_str("</dl>");
    if i.state == "open" && matches!(i.kind.as_str(), "draft" | "model") {
        info.push_str(r#"<p class="o-note">確認是起草版本造成的錯誤時，請先<a href="/admin/governance">到版本治理停用</a>，再逐份查核已發布的稿。登錄事故不會自動停用。</p>"#);
    }
    if !i.steps.is_empty() {
        info.push_str(r#"<ul class="o-steps" aria-label="處理歷程">"#);
        for step in &i.steps {
            let _ = write!(
                info,
                "<li>{}　{}　{}　{}</li>",
                when(&step.at),
                account_name(&step.actor),
                label(&STATES, &step.state),
                e(&step.note)
            );
        }
        info.push_str("</ul>");
    }
    format!(
        r#"<li id="i{0}" data-incident="{0}"><header><h3>事故 {0}　{1}</h3>{2}</header>{said}<div>{info}</div><div class="o-form">{3}</div></li>"#,
        i.no,
        label(&KINDS, &i.kind),
        chip(if i.urgent() { "down" } else { "warn" }, label(&LEVELS, &i.level)),
        actions(i, fields, today)
    )
}

pub(crate) fn page(
    user: Role,
    items: &[Incident],
    all: &[Publication],
    tab: &str,
    sver: usize,
    msg: Option<&str>,
    err: Option<&str>,
    fields: &Fields,
    at: Option<i64>,
) -> String {
    let now = ISO8601::now_ms();
    let today = clinical::taipei_date(now);
    let no = field(fields, "no").parse::<i64>().ok();
    let current = items.iter().find(|i| Some(i.no) == no);
    let tab = current.map_or(tab, |i| &i.state);
    let tab = if label(&STATES, tab).is_empty() { "open" } else { tab };
    let mut html = head(
        "事故登錄",
        "「問題回報」讓前台反映問題，「事故演練」用來練習，這裡記下實際發生的事故，追蹤到改善檢視完成。",
        r##"<a class="o-btn" href="#new">登錄新事故</a>"##,
    );
    // 送出後會停在那一筆，訊息跟著放在那裡。那一筆不在這個分頁時才放頁首。
    let at = at.filter(|no| items.iter().any(|i| i.no == *no && i.state == tab));
    if at.is_none() {
        html.push_str(&flash(msg, err));
    }
    // 另一個視窗已經結案或檢視過時，原表單已經不在，仍要讓人取回打好的字。
    let op = field(fields, "op");
    let lost =
        err.is_some() && !matches!(op, "" | "create") && current.is_none_or(|i| i.state != if op == "check" { "closed" } else { "open" });
    if lost {
        let lines: String = ["note", "cause", "fix", "owner", "due"]
            .iter()
            .map(|k| field(fields, k))
            .filter(|s| !s.is_empty())
            .map(|s| format!("<p>{}</p>", e(s)))
            .collect();
        if !lines.is_empty() {
            html.push_str(&panel("unsaved", "還沒存的內容", "原來的表單已經關閉。請先複製要保留的文字。", "", &body(&lines)));
        }
    }
    let (cards, recent) = summary(items, now);
    html.push_str(&cards);
    html.push_str(r#"<ul class="o-tabs">"#);
    for (key, name) in [("open", "處理中"), ("closed", "等改善檢視"), ("checked", "已完成")] {
        let on = if tab == key { r#" aria-current="page""# } else { "" };
        let n = items.iter().filter(|i| i.state == key).count();
        let _ = write!(html, r#"<li><a href="/admin/incidents?tab={key}#incidents"{on}>{name}　{n}</a></li>"#);
    }
    html.push_str("</ul>");
    let rows: String = items
        .iter()
        .filter(|i| i.state == tab)
        .map(|i| {
            let kept = if !lost && Some(i.no) == no { fields } else { &[] };
            entry(i, all, kept, &today, &if at == Some(i.no) { flash(msg, err) } else { String::new() })
        })
        .collect();
    let list = if rows.is_empty() {
        empty("這一頁目前沒有事故", "可切換頁籤查看其他進度。")
    } else {
        format!(r#"<ol class="o-tickets">{rows}</ol>"#)
    };
    html.push_str(&panel("incidents", label(&STATES, tab), "", "", &list));
    html.push_str(&register(if no.is_none() { fields } else { &[] }, now));
    html.push_str(&recent);
    super::super::shell(Portal::Back, Some(user), "incidents", "事故登錄", "", sver, None, &html)
}
