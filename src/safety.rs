//! 第 16 週獨立練習。沿用工作站 SQLite 備份及還原，與第 15 週自填進度隔離。
mod batch;
mod drill;
mod human;
mod register;
mod value;

use crate::{
    database::{self, Result},
    engine::url_encode,
    isbar::escape_html as e,
    AppError, Portal, Role, ISO8601,
};
use serde_json::{json, Value};
use std::{fmt::Write, path::Path};
type Fields = [(String, String)];
const PAGES: [(&str, &str); 5] = [
    ("/safety", "風險登錄"),
    ("/safety/checks", "例外驗證"),
    ("/safety/human", "人因盲測"),
    ("/safety/drill", "事故演練"),
    ("/safety/value", "試行與效益"),
];
pub(crate) fn path(p: &str) -> bool {
    matches!(p, "/safety/export.json" | "/safety/batch.json") || PAGES.iter().any(|(s, _)| *s == p)
}
fn field<'a>(f: &'a Fields, k: &str) -> &'a str {
    f.iter()
        .find(|(n, _)| n == k)
        .map(|(_, v)| v.trim())
        .unwrap_or_default()
}
fn problem(msg: impl Into<String>) -> AppError {
    AppError::new(422, "SAFETY_RECORD", msg.into())
}
fn key(p: &str) -> String {
    format!("workshop.v1{p}")
}
fn load(db: &rusqlite::Connection, p: &str) -> Result<Value> {
    let Some(raw) = database::setting(db, &key(p))? else {
        return Ok(json!({"revision":0,"data":null}));
    };
    let state: Value =
        serde_json::from_str(&raw).map_err(|_| problem("資料格式異常，請保留資料並檢查備份。"))?;
    if state["revision"].as_i64().is_none_or(|v| v < 0) || state.get("data").is_none() {
        return Err(problem("無法辨識練習修訂版。"));
    }
    Ok(state)
}
pub(crate) fn change(dir: &Path, p: &str, form: &Fields) -> Result<String> {
    if !path(p)
        || matches!(
            p,
            "/safety/checks" | "/safety/export.json" | "/safety/batch.json"
        )
    {
        return Err(problem("此頁只供查閱。"));
    }
    if form.iter().filter(|(k, _)| k == "revision").count() != 1 {
        return Err(problem("缺少唯一的紀錄版次。"));
    }
    let mut db = database::open(dir)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut state = load(&tx, p)?;
    let rev = state["revision"].as_i64().unwrap();
    if field(form, "revision").parse::<i64>().ok() != Some(rev) {
        return Err(AppError::new(
            409,
            "STALE_SAFETY",
            "另一分頁已更新這份練習。已保留最新紀錄，請核對後再次操作。",
        ));
    }
    let data = &mut state["data"];
    let notice = match p {
        "/safety/human" => human::update(data, form),
        "/safety/drill" => drill::update(data, form),
        "/safety/value" => value::update(data, form, dir),
        _ => register::update(data, form),
    }
    .map_err(problem)?;
    let next = rev
        .checked_add(1)
        .ok_or_else(|| problem("修訂次數已達上限。"))?;
    state["revision"] = json!(next);
    state["updated"] = json!(ISO8601::now());
    state["notice"] = json!(notice);
    let raw = serde_json::to_string(&state).map_err(|_| problem("無法寫入演練紀錄。"))?;
    if raw.len() > 4 * 1024 * 1024 {
        return Err(problem(
            "本組演練紀錄已達 4 MiB，請先匯出並另開練習資料夾。",
        ));
    }
    database::save_setting(&tx, &key(p), &raw)?;
    crate::office::audit::settle(&tx)?;
    tx.commit()?;
    let mut loc = format!("/admin{p}?saved={next}");
    if p == "/safety" {
        let _ = write!(loc, "&risk={}", url_encode(field(form, "risk")));
    }
    if p == "/safety/value" {
        for k in ["batch", "attempt"] {
            let s = field(form, k);
            if !s.is_empty() && s.chars().count() <= 36 {
                let _ = write!(loc, "&{k}={}", url_encode(s));
            }
        }
    }
    loc.push_str("#saved-workshop");
    Ok(loc)
}
/// 風險、盲測、演練和試行的紀錄是不是都讀得懂。還原備份時用，讀不懂的不能算還原成功。
pub(crate) fn intact(db: &rusqlite::Connection) -> bool {
    PAGES.iter().filter(|(p, _)| *p != "/safety/checks").all(|(p, _)| {
        load(db, p).is_ok_and(|record| match *p {
            "/safety" => register::intact(&record["data"]),
            "/safety/human" => human::intact(&record["data"]),
            "/safety/drill" => drill::intact(&record["data"]),
            "/safety/value" => value::intact(&record["data"]),
            _ => true,
        })
    })
}
pub(crate) fn report(site: &Path) -> Result<Vec<u8>> {
    batch::read(site)
        .map(|(raw, _)| raw)
        .ok_or_else(|| AppError::new(404, "NO_REPORT", "找不到通過核對的本版模型報表。"))
}
/// 通過核對的本版模型驗收原件。
pub(crate) fn trial(site: &Path) -> Option<Value> {
    batch::read(site).map(|(_, doc)| doc)
}
pub(crate) fn trial_line(site: &Path) -> String {
    batch::line(site)
}
pub(crate) fn export(dir: &Path) -> Result<Vec<u8>> {
    let mut db = database::open(dir)?;
    let tx = db.transaction()?;
    let mut doc = json!({"format":"handoff.safety.v1","release":env!("CARGO_PKG_VERSION"),"at":ISO8601::now(),
        "scope":"僅合成教學。含演練代碼與自填紀錄，不含床位原稿。下載不等於繳交或核准。","catalog":register::catalog(),"sections":{}});
    for (p, _) in PAGES {
        if p == "/safety/checks" {
            doc["checks"] = crate::golden::challenge_report();
            continue;
        }
        let mut record = load(&tx, p)?;
        if p == "/safety/human" {
            record["data"] = human::export(&record["data"]).map_err(problem)?;
        }
        if let Some(obj) = record.as_object_mut() {
            obj.remove("notice");
        }
        doc["sections"][p] = record;
    }
    tx.commit()?;
    serde_json::to_vec_pretty(&doc).map_err(|_| problem("匯出時無法讀取資料。"))
}
fn challenges() -> String {
    let doc = crate::golden::challenge_report();
    let mut out = format!(
        r#"<section class="s430-panel"><h2>獨立合成題　{} / {} 通過</h2>
    <p>原規則通過 {} / {} 題。新版與原規則採用同組合成情境。</p><p>{}</p><p>下表即時檢查規則，與<a href="/admin/golden">第十五週封存的模型試跑</a>各自計數。通過規則檢查無法證明真人能辨識錯誤。</p>
    <div class="s430-table" role="region" aria-label="逐題結果" tabindex="0"><table><thead><tr><th>題號</th><th>情境</th><th>預期</th><th>原規則</th><th>新版</th><th>判定</th></tr></thead><tbody>"#,
        doc["passed"],
        doc["total"],
        doc["previous_passed"],
        doc["total"],
        e(doc["scope"].as_str().unwrap_or_default())
    );
    for r in doc["rows"].as_array().into_iter().flatten() {
        let get = |k: &str| e(r[k].as_str().unwrap_or_default());
        let _ = write!(
            out,
            "<tr><th>{}</th><td>{}<br>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            get("id"),
            get("kind"),
            get("scenario"),
            get("expected"),
            get("previous"),
            get("actual"),
            if r["pass"] == true {
                "通過"
            } else {
                "需複查"
            }
        );
    }
    out.push_str("</tbody></table></div></section>");
    out
}
pub(crate) fn page(
    site: &Path,
    dir: &Path,
    p: &str,
    q: &Fields,
    sver: usize,
    error: Option<&str>,
) -> Result<String> {
    let title = PAGES
        .iter()
        .find(|(s, _)| *s == p)
        .map(|(_, t)| *t)
        .ok_or_else(|| problem("找不到演練項目。"))?;
    let state = load(&database::open(dir)?, p)?;
    let rev = state["revision"].as_i64().unwrap();
    let mut body = String::from(
        r#"<div class="s430"><div class="s430-noprint"><div class="s430-actions"><a href="/admin/class">← 驗收結果</a><a href="/admin/governance">版本治理</a><a href="/admin/safety/export.json" download>匯出 JSON</a></div>"#,
    );
    let _ = write!(
        body,
        r#"<h1>{title}</h1><p class="s430-note">第 16 週 · 5、7 組提問練習　僅限合成資料，請用代號。紀錄保存在本站。</p><nav class="s430-actions" aria-label="風險與演練">"#
    );
    for (route, name) in PAGES {
        let current = if p == route {
            r#" aria-current="page""#
        } else {
            ""
        };
        let _ = write!(body, r#"<a href="/admin{route}"{current}>{name}</a>"#);
    }
    body.push_str("</nav></div>");
    if let Some(msg) = error {
        let _ = write!(
            body,
            r#"<div class="s430-error" role="alert">{} 原紀錄未變更。</div>"#,
            e(msg)
        );
    } else if rev > 0 && field(q, "saved").parse::<i64>().ok() == Some(rev) {
        let _ = write!(
            body,
            r#"<p class="s430-saved" role="status" id="saved-workshop" tabindex="-1">{}</p>"#,
            e(state["notice"].as_str().unwrap_or("已儲存。"))
        );
    }
    let data = &state["data"];
    body.push_str(&match p {
        "/safety/checks" => batch::panel(site) + &challenges(),
        "/safety/human" => human::render(data, q, rev),
        "/safety/drill" => drill::render(data, q, rev),
        "/safety/value" => value::render(data, q, rev, dir),
        _ => register::render(data, q, rev),
    });
    body.push_str("</div>");
    Ok(crate::render::shell(
        Portal::Back,
        Some(Role::Admin),
        "safety",
        title,
        title,
        sver,
        None,
        &body,
    ))
}
