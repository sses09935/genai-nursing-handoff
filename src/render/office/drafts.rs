//! 稿件複查：發布出去的稿改了多少，逐列對照系統寫的、發布的和來源原文。
use super::*;
use crate::office::reviews::{finding_name, Findings, Review, FINDINGS, WRONG};
use crate::{database::Publication, isbar, workflow::Workflow};

/// 一列的對照。`before` 空的是新增，`after` 空的是刪掉。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub field: &'static str,
    pub before: String,
    pub after: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compared {
    /// 系統寫的列數、沒有照原樣留下的列數、另外加上的列數。
    pub drafted: usize,
    pub touched: usize,
    pub added: usize,
    pub rows: Vec<Change>,
}
impl Compared {
    /// 改掉或刪掉的列數占系統寫的列數多少。新增的列不算，那通常是現場觀察。
    pub fn percent(&self) -> usize {
        (self.touched * 100).checked_div(self.drafted).unwrap_or(0)
    }
}

/// 逐列比對，先抵掉完全相同的，再把引用同一筆來源的兩列配成一組。
pub fn compare(initial: &str, last: &str) -> Compared {
    let mut out = Compared::default();
    let (Some(a), Some(b)) = (isbar::parse(initial), isbar::parse(last)) else { return out };
    let lines = |text: &str| text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect::<Vec<_>>();
    for ((old, new), spec) in a.iter().zip(&b).zip(&isbar::SECTIONS) {
        let (old, mut new) = (lines(old), lines(new));
        out.drafted += old.len();
        let mut left = Vec::new();
        for line in old {
            match new.iter().position(|l| *l == line) {
                Some(at) => {
                    new.remove(at);
                    out.rows.push(Change { field: spec.code, before: line.clone(), after: line });
                }
                None => left.push(line),
            }
        }
        for line in left {
            let code = |text: &str| text.rsplit_once('［').map(|(_, t)| t.trim_end_matches(['］', '。', ' ']).to_owned());
            // 引用同一筆的才算改寫。引用別筆的是刪一列、加一列。整欄只剩一列又沒寫代碼時，當成把這一列改掉。
            let mate = new.iter().position(|l| code(l).is_some() && code(l) == code(&line)).or(if new.len() == 1 && code(&new[0]).is_none() { Some(0) } else { None });
            let after = mate.map_or(String::new(), |at| new.remove(at));
            out.touched += 1;
            out.rows.push(Change { field: spec.code, before: line, after });
        }
        out.added += new.len();
        out.rows.extend(new.into_iter().map(|line| Change { field: spec.code, before: String::new(), after: line }));
    }
    out
}
fn level(percent: usize) -> &'static str {
    match percent {
        // 沒有人改不等於沒有錯，所以不用綠色打勾。
        0..=25 => "off",
        26..=60 => "warn",
        _ => "down",
    }
}
fn how(p: &Publication) -> &'static str {
    crate::office::reviews::origin(p)
}

fn tabs(runs: bool) -> String {
    let one = |on: bool, href: &str, name: &str| format!(r#"<li><a href="{href}"{}>{name}</a></li>"#, if on { r#" aria-current="page""# } else { "" });
    format!(r#"<ul class="o-tabs">{}{}</ul>"#, one(!runs, "/admin/drafts", "已發布的稿"), one(runs, "/admin/drafts?view=runs", "每一次起草"))
}

/// 每一次起草，包含失敗、逾時和後來沒有發布的。模型那幾次可以展開看它收到什麼、回了什麼。
pub(crate) fn runs(user: Role, all: &[(String, crate::clinical::Round)], pubs: &[Publication], (engine, result): (&str, &str), sver: usize) -> String {
    const RESULTS: [(&str, &str); 5] = [("", "全部"), ("generated", "有產生草稿"), ("timeout", "逾時"), ("dropped", "沒有採用"), ("manual", "自行撰寫")];
    let engine = if matches!(engine, "model" | "template" | "manual") { engine } else { "" };
    let result = if RESULTS.iter().any(|(k, _)| *k == result) { result } else { "" };
    let ended = |run: &crate::clinical::Round| match (run.engine.as_str(), run.status.as_str()) {
        ("manual", _) => "manual",
        (_, "generated") => "generated",
        (_, "timeout") => "timeout",
        _ => "dropped",
    };
    let hits: Vec<_> = all.iter().filter(|(_, run)| (engine.is_empty() || run.engine == engine) && (result.is_empty() || ended(run) == result)).collect();
    let rows: Vec<_> = hits
        .iter()
        .take(200)
        .map(|(case, run)| {
            let name = match run.engine.as_str() { "model" => "B 本機模型", "template" => "C 固定範本", _ => "A 自行撰寫" };
            let key = ended(run);
            let state = chip(match key { "manual" => "off", "generated" => "ok", _ => "down" }, RESULTS.iter().find(|(k, _)| *k == key).map_or("", |(_, name)| name));
            let sent = pubs.iter().filter(|p| p.run.id == run.id).map(|p| p.version).max();
            let after = sent.map_or("沒有發布".to_owned(), |v| format!(r#"<a href="/admin/drafts?id={}&amp;v={v}">第 {v} 版</a>"#, e(&run.id)));
            let took = if run.engine == "manual" { "—".into() } else if run.generation_ms < 1000 { "不到 1 秒".into() } else { format!("{:.1} 秒", run.generation_ms as f64 / 1000.0) };
            let more = if run.model_input.is_empty() {
                String::new()
            } else {
                format!(
                    r#"<details class="o-more"><summary>模型收到和回覆的文字</summary><p class="o-note">收到</p><pre class="v4-pre">{}</pre><p class="o-note">回覆</p><pre class="v4-pre">{}</pre></details>"#,
                    e(&super::super::bed::readable_prompt(&run.model_input)),
                    e(&run.raw)
                )
            };
            let id = CaseId::parse(case);
            vec![
                when(&run.started),
                id.map_or_else(|| e(case), |id| e(&Workflow::fixtures().fixture(id).bed)),
                format!("{name}<small>{}</small>{more}", e(&run.prompt)),
                state,
                took,
                after,
            ]
        })
        .collect();
    let list = if rows.is_empty() && !all.is_empty() {
        empty("沒有符合條件的起草", "換一個起草方式或結果再套用。")
    } else if rows.is_empty() {
        empty("還沒有起草過", "前台選 A、B 或 C 之後，每一次都會列在這裡。")
    } else {
        table("每一次起草", &[("時間", "t"), ("床位", ""), ("起草方式", ""), ("結果", ""), ("花多久", "n"), ("後來", "")], &rows, "")
    };
    let filter = format!(
        r#"<form class="o-filter" method="GET" action="/admin/drafts"><input type="hidden" name="view" value="runs"><label>起草方式<select name="engine">{}</select></label><label>結果<select name="result">{}</select></label><button class="o-btn" data-kind="main" type="submit">套用</button></form>"#,
        options(&[("", "全部"), ("model", "B 本機模型"), ("template", "C 固定範本"), ("manual", "A 自行撰寫")], engine),
        options(&RESULTS, result)
    );
    let count = if hits.len() == all.len() { format!("共 {} 次", all.len()) } else { format!("共 {} 次，符合條件 {} 次", all.len(), hits.len()) };
    let html = format!(
        "{}{}{}",
        head("稿件複查", "抽查發布出去的稿改了哪裡，也看得到每一次起草的結果。", ""),
        tabs(true),
        panel("runs", "每一次起草", &format!("{count}，列出最近 200 次，都由交班護理師起草。沒有採用的，是模型改了字或沒有照格式回覆。"), "", &format!("{filter}{list}"))
    );
    super::super::shell(Portal::Back, Some(user), "drafts", "每一次起草", "每一次起草", sver, None, &html)
}

/// 抽查結果的標籤。有錯的用紅色，其他只代表看過了。
fn verdict(r: Option<&Review>) -> String {
    match r {
        None => chip("off", "還沒複查"),
        Some(r) => chip(if r.result == WRONG { "down" } else { "ok" }, finding_name(&r.result)),
    }
}

pub(crate) fn list(user: Role, all: &[Publication], found: &Findings, engine: &str, sort: &str, waiting: bool, sver: usize) -> String {
    let engine = if matches!(engine, "model" | "template" | "manual") { engine } else { "" };
    // 看改了多少才有意義的，是有草稿的稿。自行撰寫的另外選才列出。
    let mut rows: Vec<_> = all
        .iter()
        .filter(|p| if engine.is_empty() { p.run.engine != "manual" } else { p.run.engine == engine })
        .map(|p| {
            let drafted = p.run.status == "generated" && !p.run.initial.is_empty();
            (p, drafted.then(|| compare(&p.run.initial, &p.confirmed)))
        })
        .collect();
    let checked = |p: &Publication| found.get(&(p.run.id.clone(), p.version));
    let (total, done) = (rows.len(), rows.iter().filter(|(p, _)| checked(p).is_some()).count());
    if waiting {
        rows.retain(|(p, _)| checked(p).is_none());
    }
    if sort != "time" {
        rows.sort_by_key(|(_, c)| std::cmp::Reverse(c.as_ref().map_or(0, |c| c.percent() * 1000 + c.added)));
    }
    let cells: Vec<_> = rows
        .iter()
        .take(200)
        .map(|(p, c)| {
            let id = CaseId::parse(&p.case_id);
            let link = format!(r#"<a class="o-btn" data-size="s" href="/admin/drafts?id={}&amp;v={}">逐列對照</a>"#, e(&p.run.id), p.version);
            vec![
                format!("{}<small>第 {} 版{}</small>", id.map_or_else(|| e(&p.case_id), |id| e(&Workflow::fixtures().fixture(id).bed)), p.version, if p.recalled { "，已撤回" } else { "" }),
                format!("{}<small>{}</small>", how(p), e(&p.run.prompt)),
                c.as_ref().map_or("沒有草稿可比".into(), |c| chip(level(c.percent()), &format!("{} %", c.percent()))),
                c.as_ref().map_or(String::new(), |c| format!("{}／{}", c.touched, c.drafted)),
                c.as_ref().map_or(String::new(), |c| c.added.to_string()),
                when(&p.at),
                verdict(checked(p)),
                link,
            ]
        })
        .collect();
    let list = if cells.is_empty() && total > 0 {
        empty("都複查完了", "選「全部」可以看已經複查過的稿。")
    } else if cells.is_empty() {
        empty("還沒有發布過的稿", "前台用 B 或 C 起草並發布後，會列在這裡。")
    } else {
        table("已發布的稿", &[("床位", ""), ("起草方式", ""), ("改寫比例", ""), ("改寫或刪掉的列", "n"), ("新增的列", "n"), ("發布時間", "t"), ("複查", ""), ("", "act")], &cells, "")
    };
    let filter = format!(
        r#"<form class="o-filter" method="GET" action="/admin/drafts"><label>起草方式<select name="engine">{}</select></label><label>排序<select name="sort">{}</select></label><label>複查<select name="review">{}</select></label><button class="o-btn" data-kind="main" type="submit">套用</button></form>"#,
        options(&[("", "B 和 C"), ("model", "B 本機模型"), ("template", "C 固定範本"), ("manual", "A 自行撰寫")], engine),
        options(&[("", "改寫比例由高到低"), ("time", "最近發布的在前")], sort),
        options(&[("", "全部"), ("none", "還沒複查的")], if waiting { "none" } else { "" })
    );
    let html = format!(
        "{}{}{}{}",
        head("稿件複查", "抽查發布出去的稿改了哪裡，判斷是草稿寫錯，還是護理師補了現場的情況。", ""),
        tabs(false),
        panel("drafts", "已發布的稿", &format!("共發布 {total} 版，已複查 {done} 版。同一份起草重發時，每一版各列一筆。改寫比例是改掉或刪掉的列數，除以系統寫的列數，新增的列不算。"), "", &format!("{filter}{list}")),
        panel(
            "reading",
            "怎麼抽查",
            "",
            "",
            &body("<p>先看改寫比例高的，再從沒改過的稿裡隨機抽幾份。沒有人改，不代表沒有錯。</p><p>25 % 以下、26 % 到 60 %、超過 60 % 分成三段，只用來決定先抽哪一份，不是合格標準。比例高也可能是來源沒寫清楚。</p><p>不要拿來比較或考核個人。大家為了數字好看而不敢改稿，錯誤反而會留下來。</p>")
        )
    );
    super::super::shell(Portal::Back, Some(user), "drafts", "稿件複查", "", sver, None, &html)
}

pub(crate) fn one(user: Role, p: &Publication, found: Option<&Review>, sver: usize, msg: Option<&str>, err: Option<&str>, kept: &[(String, String)]) -> String {
    let id = CaseId::parse(&p.case_id).unwrap_or(CaseId::Demo01);
    let fx = Workflow::fixtures().fixture(id);
    let known: Vec<_> = fx.sources.iter().chain(Workflow::fixtures().pre(id).by_id.values()).collect();
    let source = |line: &str| {
        known
            .iter()
            .find(|s| line.contains(&crate::clinical::source_token(s)))
            .map_or(String::new(), |s| format!("{}<small>{}　{}</small>", e(&s.text), e(&s.id), e(&s.time)))
    };
    let drafted = p.run.status == "generated" && !p.run.initial.is_empty();
    let c = compare(if drafted { &p.run.initial } else { &p.confirmed }, &p.confirmed);
    let rows: Vec<_> = c
        .rows
        .iter()
        .map(|r| {
            let same = r.before == r.after;
            let what = if !drafted {
                String::new()
            } else if same {
                chip("off", "相同")
            } else if r.before.is_empty() {
                chip("info", "新增")
            } else if r.after.is_empty() {
                chip("down", "刪掉")
            } else {
                chip("warn", "改寫")
            };
            let plain = |t: &str| e(&crate::clinical::plain(t, &known.iter().map(|s| (*s).clone()).collect::<Vec<_>>()));
            let before = if !drafted { "沒有草稿".into() } else if r.before.is_empty() { "—".into() } else { plain(&r.before) };
            let after = if r.after.is_empty() { "—".into() } else { plain(&r.after) };
            vec![r.field.to_owned(), what, before, after, source(if r.after.is_empty() { &r.before } else { &r.after })]
        })
        .collect();
    let notes: String = p
        .run
        .field_notes
        .iter()
        .filter(|(k, _)| k.split(' ').next() == Some(&format!("v{}", p.version)))
        .map(|(k, v)| format!("<dt>{}</dt><dd>{}</dd>", if k.contains(' ') { "和來源不同的地方" } else { "覆核說明" }, v.lines().map(e).collect::<Vec<_>>().join("<br>")))
        .collect();
    let info = [
        ("起草方式", format!("{}<small>{} {}</small>", how(p), e(&p.run.model), e(&p.run.prompt))),
        ("發布", format!("{}{}", when(&p.at), if p.recalled { "　已撤回" } else { "" })),
        ("改寫比例", if drafted { format!("{} %<small>改寫或刪掉 {}／{} 列，另新增 {} 列</small>", c.percent(), c.touched, c.drafted, c.added) } else { "沒有草稿可比".into() }),
        ("起草時間", if p.run.engine == "manual" { "不適用".into() } else { ai::seconds(Some(p.run.generation_ms)) }),
        ("來源點選", format!("{} 次", p.viewed)),
    ];
    let info: String = info.iter().map(|(k, v)| format!("<dt>{k}</dt><dd>{v}</dd>")).collect();
    let acts = format!(r#"<a class="o-btn" href="/admin/drafts">回稿件清單</a><a class="o-btn" href="/admin/case/{0}">查看這床</a><a class="o-btn" href="/admin/audit?bed={0}">這床的稽核紀錄</a>"#, id.as_str());
    let was = |key: &str, saved: &str| kept.iter().find(|(k, _)| k == key).map_or_else(|| saved.to_owned(), |(_, v)| v.clone());
    let seen = found.map_or(String::new(), |r| format!("<p>{}　{}　{}</p>", when(&r.at), account_name(&r.actor), e(&r.note)));
    let mut form = format!(
        r#"{seen}<form class="o-form policy-form" method="POST" action="/admin/drafts"><input type="hidden" name="id" value="{}"><input type="hidden" name="v" value="{}"><input type="hidden" name="seen" value="{}"><label class="o-field">判斷<select name="result" required><option value="">請選擇</option>{}</select></label><label class="o-field">對照了什麼、發現什麼<textarea name="note" rows="2" minlength="4" maxlength="300" required placeholder="例如 A 欄血氧和 14:09 的紀錄相同">{}</textarea><small>判定發布的稿有錯時，先口頭通知接班者、待辦執行者和當班主管，再請交班者撤回。錯在起草方式時，到<a href="/admin/governance">版本治理</a>停用。</small></label><div class="end"><button class="o-btn" data-kind="main" type="submit">{}</button></div></form>"#,
        e(&p.run.id),
        p.version,
        found.map_or("", |r| r.at.as_str()),
        options(&FINDINGS, &was("result", found.map_or("", |r| r.result.as_str()))),
        e(&was("note", "")),
        if found.is_some() { "更新複查結果" } else { "登錄複查結果" }
    );
    if found.is_some_and(|r| r.result == WRONG) {
        let _ = write!(form, r#"<p class="o-next"><a class="o-btn" href="/admin/incidents?run={}&amp;v={}#new">登錄成事故</a></p>"#, crate::engine::url_encode(&p.run.id), p.version);
    }
    let title = format!("{} 第 {} 版", fx.bed, p.version);
    let html = format!(
        r#"{}{}<div class="o-pair">{}{}</div>{}"#,
        head(&e(&title), "左邊是系統寫的，中間是發布出去的，右邊是來源原文。", &acts),
        flash(msg, err),
        panel("summary", "這份稿", "", "", &body(&format!(r#"<dl class="o-kv">{info}{notes}</dl>"#))),
        panel("finding", "複查結果", "", &verdict(found), &body(&form)),
        panel("lines", "逐列對照", "", "", &table("逐列對照", &[("欄位", ""), ("比較", ""), ("系統寫的", ""), ("發布的", ""), ("來源原文", "")], &rows, "o-compare"))
    );
    super::super::shell(Portal::Back, Some(user), "drafts", &title, &title, sver, None, &html)
}
