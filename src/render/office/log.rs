//! 稽核紀錄的查詢、匯出，以及找頁面和紀錄。
use super::*;
use crate::office::audit::{Chain, Entry, Filter, KINDS, NOT_OK, OUTCOMES, SORTS};

pub(crate) const PAGE: i64 = 50;
/// 停用帳號和改設定常要一起看。
const BOTH: &str = "account,config";
/// 常用的查法，一按就套好條件。
const VIEWS: [(&str, &str, &str, &str); 6] = [
    ("", "全部", "", ""),
    ("signin", "登入失敗與鎖定", "signin", NOT_OK),
    ("blocked", "擋下的發布", "handoff", "denied"),
    ("versions", "起草與版本", "ai", ""),
    ("changes", "帳號與設定", BOTH, ""),
    ("exports", "匯出與備份", "data", ""),
];

pub(crate) struct Request {
    pub view: String,
    pub filter: Filter,
    pub page: i64,
}
impl Request {
    /// 只收認得的條件。日期不完整就當作沒填。
    pub(crate) fn read(qs: &[(String, String)]) -> Self {
        let get = |key: &str| qs.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v.trim());
        let one = |value: &str, known: Vec<&'static str>| if known.contains(&value) { value.to_owned() } else { String::new() };
        let day = |value: &str| if ISO8601::parse_any_ms(&format!("{value}T00:00:00+08:00")).is_some() { value.to_owned() } else { String::new() };
        let view = VIEWS.iter().find(|(k, ..)| *k == get("view")).copied().unwrap_or(VIEWS[0]);
        let mut filter = Filter {
            kind: one(get("kind"), KINDS.iter().map(|(k, _)| *k).chain([BOTH]).collect()),
            outcome: one(get("outcome"), OUTCOMES.iter().map(|(k, _)| *k).chain([NOT_OK]).collect()),
            role: one(get("role"), Role::ALL.iter().map(|r| r.as_str()).collect()),
            target: CaseId::parse(get("bed")).map_or(String::new(), |id| id.as_str().into()),
            text: crate::clinical::visible(get("q")).chars().take(48).collect(),
            from: day(get("from")),
            to: day(get("to")),
            sort: one(get("sort"), SORTS.iter().map(|(k, ..)| *k).collect()),
            up: get("way") == "up",
            masked: false,
        };
        if filter.kind.is_empty() {
            filter.kind = view.2.into();
        }
        if filter.outcome.is_empty() {
            filter.outcome = view.3.into();
        }
        // 剛打開時只列最近七天。自己選過條件就照選的查。
        if qs.iter().all(|(k, _)| k == "view") {
            filter.from = crate::clinical::taipei_date(ISO8601::now_ms() - 6 * 86_400_000);
        }
        Self { view: view.0.into(), filter, page: get("page").parse().unwrap_or(1).clamp(1, 100_000) }
    }
    fn query(&self, page: i64) -> String {
        self.sorted(page, &self.filter.sort, self.filter.up)
    }
    fn sorted(&self, page: i64, sort: &str, up: bool) -> String {
        let f = &self.filter;
        let mut out = Vec::new();
        for (key, value) in [
            ("view", self.view.as_str()), ("kind", &f.kind), ("outcome", &f.outcome), ("role", &f.role), ("bed", &f.target), ("q", &f.text), ("from", &f.from), ("to", &f.to),
            ("sort", sort), ("way", if up { "up" } else { "" }),
        ] {
            // 沒有起始日就明寫出來。整串都沒有時會被當成剛打開，只列最近七天。
            if !value.is_empty() || key == "from" {
                out.push(format!("{key}={}", crate::engine::url_encode(value)));
            }
        }
        if page > 1 {
            out.push(format!("page={page}"));
        }
        out.join("&amp;")
    }
}

fn row(r: &Entry) -> Vec<String> {
    let who = if r.actor.is_empty() { who(&r.kind, "").to_owned() } else { format!("{}<small>{}</small>", account_name(&r.actor), e(&r.actor)) };
    vec![
        when(&r.at),
        who,
        format!("{}<small>{}</small>", e(&r.action), audit::kind_name(&r.kind)),
        e(&home::target(&r.target)),
        outcome(&r.outcome),
        e(&r.detail),
        format!("<code>{}</code>", e(&r.session)),
    ]
}

pub(crate) fn page(user: Role, req: &Request, total: i64, rows: &[Entry], chain: &Chain, first: Option<&str>, sver: usize) -> String {
    let f = &req.filter;
    let tabs: String = VIEWS
        .iter()
        .map(|(key, name, ..)| {
            let here = if *key == req.view { r#" aria-current="page""# } else { "" };
            let href = if key.is_empty() { "/admin/audit".to_owned() } else { format!("/admin/audit?view={key}") };
            format!(r#"<li><a href="{href}"{here}>{name}</a></li>"#)
        })
        .collect();
    let beds: String = CaseId::ALL
        .into_iter()
        .map(|id| {
            let on = if f.target == id.as_str() { " selected" } else { "" };
            format!(r#"<option value="{0}"{on}>{1} · {0}</option>"#, id.as_str(), e(&crate::workflow::Workflow::fixtures().fixture(id).bed))
        })
        .collect();
    let roles: String = Role::ALL
        .into_iter()
        .map(|r| format!(r#"<option value="{}"{}>{}</option>"#, r.as_str(), if f.role == r.as_str() { " selected" } else { "" }, role_label(r.as_str())))
        .collect();
    let outcomes: Vec<_> = OUTCOMES.into_iter().chain([(NOT_OK, "擋下和失敗")]).collect();
    let kinds: Vec<_> = KINDS.into_iter().chain([(BOTH, "帳號、權限、設定與公告")]).collect();
    let narrowed = [&f.kind, &f.outcome, &f.role, &f.target, &f.text, &f.to].iter().any(|v| !v.is_empty());
    let clear = if narrowed { r#"<a class="o-btn" href="/admin/audit">清除條件</a>"# } else { "" };
    let form = format!(
        r#"<form class="o-filter" method="GET" action="/admin/audit"><input type="hidden" name="view" value="{}">
<label>從<input type="date" name="from" value="{}"></label><label>到<input type="date" name="to" value="{}"></label>
<label>類別<select name="kind"><option value="">全部</option>{}</select></label><label>結果<select name="outcome"><option value="">全部</option>{}</select></label>
<label>角色<select name="role"><option value="">全部</option>{roles}</select></label><label>床位<select name="bed"><option value="">全部</option>{beds}</select></label>
<label class="wide">動作、說明或登入代號<input type="search" name="q" maxlength="48" value="{}" autocomplete="off"></label>
<button class="o-btn" data-kind="main" type="submit">查詢</button><a class="o-btn" href="/admin/audit?from=">查全部日期</a>{clear}</form>"#,
        e(&req.view),
        f.from,
        f.to,
        options(&kinds, &f.kind),
        options(&outcomes, &f.outcome),
        e(&f.text)
    );
    let list = if rows.is_empty() {
        empty("沒有符合的紀錄", "換一個日期或條件再查一次。")
    } else {
        let rows: Vec<_> = rows.iter().map(row).collect();
        sortable("稽核紀錄", &[("時間", "t"), ("誰", "w"), ("做了什麼", ""), ("對象", ""), ("結果", ""), ("說明", ""), ("登入代號", "")], &rows, "", |name| {
            let (key, ..) = SORTS.iter().find(|(_, title, _)| *title == name)?;
            let now = if f.sort.is_empty() { "time" } else { &f.sort };
            // 再按一次同一欄就反過來排。
            let on = (now == *key).then_some(f.up);
            Some((format!("/admin/audit?{}", req.sorted(1, key, on == Some(false))), on))
        })
    };
    let last = (total + PAGE - 1) / PAGE;
    let turn = |to: i64, name: &str| {
        if to < 1 || to > last { String::new() } else { format!(r#"<a class="o-btn" data-size="s" href="/admin/audit?{}">{name}</a>"#, req.query(to)) }
    };
    let pages = format!(
        r#"<div class="o-pages"><span>共 {total} 筆{}</span><nav aria-label="換頁">{}{}</nav></div>"#,
        if last > 1 { format!("，第 {}／{last} 頁", req.page) } else { String::new() },
        turn(req.page - 1, "上一頁"),
        turn(req.page + 1, "下一頁")
    );
    let proof = match chain.broken {
        None => chip("ok", &format!("全部 {} 筆，前後相符", chain.total)),
        Some(at) => chip("down", &format!("第 {at} 筆起對不上")),
    };
    // 只有日期範圍時也說清楚，免得以為紀錄只有這些。
    let since = if f.from.is_empty() { String::new() } else { format!("目前從 {} 開始列。", f.from) };
    let export = format!(r#"<a class="o-btn" href="/admin/audit.csv?{}">匯出這次查到的 CSV</a>"#, req.query(1));
    let kinds: String = audit::CATALOG.iter().map(|(k, text)| format!("<dt>{}</dt><dd>{text}</dd>", audit::kind_name(k))).collect();
    let kept = first.map_or(String::new(), |at| format!("最早一筆是 {}，紀錄不會自動刪除。", when(at)));
    let html = format!(
        "{}<ul class=\"o-tabs\">{tabs}</ul>{}{}",
        head("稽核紀錄", "誰、什麼時候、對什麼做了什麼。只增加不修改，清除床位後仍然保留。不含交班內容。", &export),
        panel("records", "查詢結果", &format!("{since}登入代號相同，代表是同一次登入做的事。{kept}"), &proof, &format!("{form}{list}{pages}")),
        panel("catalog", "會記錄哪些事", "任何人都不能關閉、修改或刪除稽核紀錄，看過這一頁也會留下紀錄。", "", &body(&format!(r#"<dl class="o-kv">{kinds}</dl>"#)))
    );
    super::super::shell(Portal::Back, Some(user), "audit", "稽核紀錄", "", sver, None, &html)
}

/// 給試算表開的檔。開頭是公式符號的字前面加一撇，避免被當成公式執行。
pub(crate) fn csv(rows: &[Entry]) -> Vec<u8> {
    let cell = |text: &str| {
        let safe = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{text}") } else { text.to_owned() };
        format!("\"{}\"", safe.replace('"', "\"\""))
    };
    let mut out = String::from("\u{feff}編號,時間（臺灣）,類別,動作,帳號,角色,對象,結果,說明,登入代號,雜湊\r\n");
    for r in rows {
        let at = ISO8601::parse_any_ms(&r.at).map_or(String::new(), |ms| ISO8601::format_ms(ms + 8 * 3_600_000)[..19].replace('T', " "));
        let line = [
            r.seq.to_string(), at, audit::kind_name(&r.kind).into(), r.action.clone(), r.actor.clone(), role_label(&r.role).into(),
            r.target.clone(), audit::outcome_name(&r.outcome).into(), r.detail.clone(), r.session.clone(), r.hash.clone(),
        ];
        out.push_str(&line.iter().map(|c| cell(c)).collect::<Vec<_>>().join(","));
        out.push_str("\r\n");
    }
    out.into_bytes()
}

/// 輸入的是不是床號或案例代碼。
pub(crate) fn bed_of(text: &str) -> Option<CaseId> {
    let text = text.trim();
    let digits = text.trim_end_matches('床').trim().trim_start_matches('0');
    CaseId::parse(&text.to_uppercase()).or_else(|| {
        let whole = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
        CaseId::ALL.into_iter().find(|id| whole && crate::workflow::Workflow::fixtures().fixture(*id).bed.trim_end_matches('床').trim().trim_start_matches('0') == digits)
    })
}

/// 頁首的搜尋：頁面、設定、床位、稽核紀錄一起找。
pub(crate) fn find(user: Role, text: &str, found: &[Entry], total: i64, sver: usize) -> String {
    let q = crate::clinical::visible(text).trim().chars().take(48).collect::<String>();
    let low = q.to_lowercase();
    let mut hits: Vec<(String, String, String)> = Vec::new();
    if !low.is_empty() {
        for (group, name, href) in pages(user) {
            let incident = href == "/admin/incidents" && ["停機補登", "改善檢視", "漏交班", "嚴重度"].iter().any(|s| s.contains(&q));
            if name.to_lowercase().contains(&low) || group.contains(&low) || incident {
                hits.push((name.into(), href.into(), format!("頁面{}{group}", if group.is_empty() { "" } else { "　" })));
            }
        }
        for spec in &crate::office::config::SPECS {
            if spec.label.contains(&q) || spec.help.contains(&q) {
                hits.push((spec.label.into(), format!("/admin/settings#{}", spec.key), "系統設定".into()));
            }
        }
        for id in CaseId::ALL {
            let fx = crate::workflow::Workflow::fixtures().fixture(id);
            if bed_of(&q) == Some(id) || id.as_str().to_lowercase().contains(&low) || low.chars().count() > 1 && fx.title.to_lowercase().contains(&low) {
                hits.push((format!("{}　{}", fx.bed, fx.title), format!("/admin/case/{}", id.as_str()), id.as_str().into()));
            }
        }
    }
    let list = if hits.is_empty() {
        empty("沒有符合的頁面、設定或床位", "試試看床號、頁面名稱，或在稽核紀錄用日期查。")
    } else {
        let rows: Vec<_> = hits.iter().map(|(name, href, kind)| vec![format!(r#"<a href="{href}">{}</a>"#, e(name)), e(kind)]).collect();
        table("頁面、設定與床位", &[("名稱", ""), ("種類", "")], &rows, "")
    };
    let query = bed_of(&q).map_or_else(|| format!("q={}", crate::engine::url_encode(&q)), |id| format!("bed={}&amp;from=", id.as_str()));
    let more = format!(r#"<a href="/admin/audit?{query}">在稽核紀錄看全部 {total} 筆</a>"#);
    let records = if found.is_empty() {
        empty("稽核紀錄裡沒有符合的", "")
    } else {
        let rows: Vec<_> = found.iter().map(row).collect();
        table("稽核紀錄", &[("時間", "t"), ("誰", "w"), ("做了什麼", ""), ("對象", ""), ("結果", ""), ("說明", ""), ("登入代號", "")], &rows, "")
    };
    let html = format!(
        "{}{}{}",
        head("搜尋結果", &format!("「{}」", e(&q)), ""),
        panel("places", "頁面、設定與床位", "", "", &list),
        panel("entries", "稽核紀錄", "", if total > 0 { &more } else { "" }, &records)
    );
    super::super::shell(Portal::Back, Some(user), "", "搜尋結果", "搜尋結果", sver, None, &html)
}
