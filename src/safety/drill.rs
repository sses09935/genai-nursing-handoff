//! Week 16 tabletop log. This deliberately has no control over a live ward or model.
use crate::{isbar::escape_html as e, CaseId, ISO8601};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

#[cfg(test)]
mod tests;

type Fields = [(String, String)];
type Result<T> = std::result::Result<T, String>;

const PATH: &str = "/admin/safety/drill";
const STEPS: [&str; 8] = [
    "發現異常",
    "暫停使用",
    "人工接手",
    "逐床通知與簽收",
    "保存原件與復機對帳",
    "原因分析與改善",
    "修正後回測",
    "核准恢復",
];
fn risk_catalog() -> Vec<Value> {
    match super::register::catalog() {
        Value::Array(rows) => rows,
        _ => Vec::new(),
    }
}
const MODES: &[(&str, &str)] = &[
    ("model", "模型異常"),
    ("template", "範本異常"),
    ("offline", "整站停機"),
    ("unknown", "來源版本待查"),
];
const STAGES: &[(&str, &str)] = &[
    ("draft", "待發布"),
    ("published", "已發布"),
    ("accepted", "已承接"),
];
const CAUSES: &[(&str, &str)] = &[
    ("word", "模型變更原句"),
    ("missing", "資料缺漏或版本不符"),
    ("review", "覆核未攔下異常"),
    ("owner", "交接責任不清"),
    ("outage", "工作站中斷"),
    ("policy", "治理流程缺漏"),
];
const FIXES: &[(&str, &str)] = &[
    ("source", "更正來源並逐項核對"),
    ("gate", "調整攔截規則"),
    ("review", "加入第二人覆核"),
    ("handoff", "補上代理與交接機制"),
    ("restore", "驗證備援與復原方式"),
    ("training", "修訂規範並重訓"),
];
const LIMITS: &[(&str, &str)] = &[
    ("shadow", "僅准背景比對，結果不得發布"),
    ("limited", "限合成床逐筆雙人覆核"),
];
const REMAINS: &[(&str, &str)] = &[
    ("novel", "新句型仍可能誤判"),
    ("delay", "跨班通知仍可能延遲"),
    ("attention", "忙碌時仍可能漏核"),
    ("repeat", "服務仍可能再中斷"),
    ("assignment", "權責異動仍可能漏接"),
];

#[derive(Serialize, Deserialize, Default)]
struct Book {
    incidents: Vec<Drill>,
}

// Every correction is appended. Past discrepancies and denied restarts remain visible.
#[derive(Serialize, Deserialize)]
struct Drill {
    id: String,
    risk: String,
    mode: String,
    version: String,
    sla: u32,
    #[serde(default)]
    proxy: String,
    beds: BTreeMap<String, String>,
    events: Vec<Event>,
}

#[derive(Serialize, Deserialize)]
struct Event {
    step: usize,
    minute: u32,
    recorded_at: String,
    actor: String,
    detail: String,
    next: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    receipt: String,
}

pub(super) fn intact(data: &Value) -> bool {
    load(data).is_ok()
}
fn load(data: &Value) -> Result<Book> {
    if data.is_null() {
        return Ok(Book::default());
    }
    let book: Book =
        serde_json::from_value(data.clone()).map_err(|_| "演練格式不符，保留原件。")?;
    let risks = risk_catalog();
    for (i, d) in book.incidents.iter().enumerate() {
        if !risks.iter().any(|r| r["id"] == d.risk)
            || d.id != format!("DR-{:04}", i + 1)
            || choice(&d.mode, MODES).is_err()
            || d.events.is_empty()
            || d.beds.is_empty()
            || d.beds.keys().any(|b| CaseId::parse(b).is_none())
            || d.events.iter().any(|s| !(1..=8).contains(&s.step))
        {
            return Err("演練資料不完整，請核對原件。".into());
        }
    }
    Ok(book)
}

fn get<'a>(f: &'a Fields, name: &str) -> &'a str {
    f.iter()
        .find(|(n, _)| n == name)
        .map_or("", |(_, v)| v.trim())
}

fn choice<'a>(key: &str, items: &'a [(&str, &str)]) -> Result<&'a str> {
    items
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, label)| *label)
        .ok_or_else(|| "請選擇演練提供的項目。".into())
}

fn code(f: &Fields, field: &str) -> Result<String> {
    let s = get(f, field).to_ascii_uppercase();
    if (2..=24).contains(&s.len())
        && s.starts_with(|c: char| c.is_ascii_uppercase())
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
        && s.bytes().any(|b| b.is_ascii_digit())
    {
        Ok(s)
    } else {
        Err("代碼請用英文字母開頭，含數字、可加連字號，共 2–24 碼。勿填姓名、帳號或病歷號。".into())
    }
}

fn number(f: &Fields, field: &str, lo: u32, hi: u32) -> Result<u32> {
    get(f, field)
        .parse::<u32>()
        .ok()
        .filter(|n| (lo..=hi).contains(n))
        .ok_or_else(|| format!("請填寫 {lo} 到 {hi} 之間的整數。"))
}

fn confirm(f: &Fields, field: &str) -> Result<()> {
    if get(f, field) != "yes" {
        return Err("請逐項完成當步的演練確認。".into());
    }
    Ok(())
}

fn step(next: &str) -> usize {
    match next {
        "pause" => 2,
        "take" => 3,
        "notify" => 4,
        "save" | "balance" => 5,
        "cause" => 6,
        "test" => 7,
        "approve" => 8,
        _ => 0,
    }
}

impl Drill {
    fn next(&self) -> &str {
        self.events.last().map_or("start", |v| &v.next)
    }
    fn pending(&self) -> Vec<&str> {
        self.beds
            .keys()
            .map(String::as_str)
            .filter(|bed| !self.events.iter().any(|ev| ev.receipt == *bed))
            .collect()
    }
    fn new(id: String, f: &Fields) -> Result<Self> {
        let risk = get(f, "risk");
        if !risk_catalog().iter().any(|r| r["id"] == risk) {
            return Err("請選擇四層風險代碼。".into());
        }
        let mode = get(f, "mode");
        choice(mode, MODES)?;
        let version = match mode {
            "model" => format!(
                "{} / {}",
                crate::generation::MODEL,
                crate::generation::PROMPT
            ),
            "template" => format!(
                "{} / {}",
                crate::generation::TEMPLATE,
                crate::generation::RULES
            ),
            "unknown" => "待查，先暫停相關模式".into(),
            _ => "整站及使用中的草稿".into(),
        };
        let mut beds = BTreeMap::new();
        for id in CaseId::ALL {
            let stage = get(f, &format!("stage_{}", id.as_str()));
            if !stage.is_empty() {
                beds.insert(id.as_str().to_owned(), choice(stage, STAGES)?.to_owned());
            }
        }
        if beds.is_empty() {
            return Err("請至少指定一張受影響的合成床及交接狀態。".into());
        }
        let release = env!("CARGO_PKG_VERSION");
        let actor = code(f, "actor")?;
        let detail = format!(
            "{} · 已圈定 {} 床，待主管確認範圍。",
            choice(mode, MODES)?,
            beds.len()
        );
        Ok(Self {
            id,
            risk: risk.to_owned(),
            mode: mode.to_owned(),
            version: format!("{release} · {version}"),
            sla: number(f, "sla", 1, 1440)?,
            proxy: String::new(),
            beds,
            events: vec![Event {
                step: 1,
                minute: 0,
                recorded_at: ISO8601::now(),
                actor,
                detail,
                next: "pause".into(),
                receipt: String::new(),
            }],
        })
    }
    fn advance(&mut self, f: &Fields) -> Result<String> {
        let action = get(f, "op");
        let current_step = step(self.next());
        if get(f, "incident") != self.id
            || current_step == 0
            || (action != self.next() && action != "stop")
        {
            return Err("這張演練單已更新，請重新載入後核對目前步驟。".into());
        }
        let last = self.events.last().ok_or("請先建立事件。")?;
        let actor = code(f, "actor")?;
        let minute = number(f, "minute", last.minute, 43_200)?;
        let mut receipt = String::new();
        let (after, detail) = match action {
            "pause" => {
                confirm(f, "suspended")?;
                let scope = match self.mode.as_str() {
                    "model" => "暫停模型起草與發布",
                    "template" => "暫停範本起草與發布",
                    _ => "暫停全站使用，清查影響範圍",
                };
                (
                    "take",
                    format!("模擬{scope}。主管決定單 {}", code(f, "pause_ref")?),
                )
            }
            "take" => {
                confirm(f, "paper")?;
                let backup = code(f, "backup")?;
                if backup == actor {
                    return Err("接手者和代理人請分別指定。".into());
                }
                self.proxy.clone_from(&backup);
                (
                    "notify",
                    format!("人工接手，代理人 {backup}。各床以事件號加合成床號建立一份交班單。"),
                )
            }
            "notify" => {
                let bed = get(f, "bed");
                let pending = self.pending();
                if !pending.contains(&bed) {
                    return Err("請選擇本次尚未簽收的床位。".into());
                }
                let sent = number(
                    f,
                    "sent",
                    self.events.get(2).ok_or("缺少人工接手紀錄。")?.minute,
                    minute,
                )?;
                let recipient = code(f, "recipient")?;
                let manager = code(f, "manager")?;
                if recipient == actor || manager == recipient {
                    return Err("簽收人請與通知人及主管使用不同代碼。".into());
                }
                let outcome = if minute > self.sla {
                    confirm(f, "escalate")
                        .map_err(|_| "已超過自訂時限，請確認代理人接手並完成主管升級通報。")?;
                    if recipient != self.proxy {
                        return Err("已逾時，簽收人應與第 3 步指定的代理人相符。".into());
                    }
                    "逾時，由代理人簽收並升級通報"
                } else {
                    "期限內簽收"
                };
                confirm(f, "corrected")?;
                receipt = bed.to_owned();
                (if pending.len()==1 {"save"}else{"notify"},
                 format!("{bed}（{}）第 {sent} 分鐘通知，{outcome}。收件代碼 {recipient}，主管 {manager}，已核對受影響稿件。",self.beds[bed]))
            }
            "save" => {
                if !self.pending().is_empty() {
                    return Err("還有床位未簽收。".into());
                }
                confirm(f, "preserved")?;
                let reference = code(f, "original")?;
                let version = code(f, "source")?;
                (
                    "balance",
                    format!(
                        "原始事件單 {reference}，已查明並保存來源版本代碼 {version}、對話與異動。"
                    ),
                )
            }
            "balance" => self.reconcile(f)?,
            "cause" => {
                let reason = choice(get(f, "cause"), CAUSES)?;
                let fix = choice(get(f, "fix"), FIXES)?;
                let owner = code(f, "owner")?;
                let reference = code(f, "repair")?;
                (
                    "test",
                    format!(
                        "原因為{reason}。改善措施為{fix}，改善單 {reference}，負責人 {owner}。"
                    ),
                )
            }
            "test" => {
                let before = code(f, "failed")?;
                let fixed = code(f, "fixed")?;
                let fresh = code(f, "fresh")?;
                if before == fixed || fixed == fresh || before == fresh {
                    return Err("請分別記錄原失敗題、既有固定題與獨立新題的回測編號。".into());
                }
                let release = code(f, "build")?;
                let (destination, outcome) = match get(f, "result") {
                    "pass" => ("approve", "三項均通過，待獨立覆核"),
                    "fail" => ("cause", "仍有失敗，維持暫停並重新改善"),
                    _ => return Err("請登錄回測判斷。".into()),
                };
                (destination,format!("修正版 {release}，原失敗題 {before}，固定題 {fixed}，新題 {fresh}。{outcome}。"))
            }
            "approve" => {
                if !self.pending().is_empty() || last.step != 7 || last.actor == actor {
                    return Err("恢復須由不同於回測者的主管覆核，並完成所有簽收。".into());
                }
                let remains = choice(get(f, "remains"), REMAINS)?;
                let approval = code(f, "decision")?;
                match get(f, "decision_kind") {
                    "allow" => {
                        confirm(f, "accept")?;
                        let limit = choice(get(f, "limit"), LIMITS)?;
                        let days = number(f, "days", 1, 90)?;
                        ("closed",format!("演練核准單 {approval}。仍有風險「{remains}」。{limit}，{days} 天內複查。"))
                    }
                    "hold" => (
                        "cause",
                        format!(
                            "暫緩單 {approval}。風險「{remains}」仍不可接受，維持暫停並重新分析。"
                        ),
                    ),
                    _ => return Err("請選擇本次演練決定。".into()),
                }
            }
            "stop" => {
                if get(f, "stop_id") != self.id {
                    return Err("請輸入本次事件編號以確認中止。".into());
                }
                ("aborted", "演練中止，保留未完成紀錄，未核准恢復。".into())
            }
            _ => return Err("請核對演練步驟。".into()),
        };
        let saved = match after {
            "closed" => "已完成模擬核准。實際版本狀態沒有變更。",
            "aborted" => "已記錄中止。未核准恢復。",
            "balance" if action == "balance" => "仍有補登差異。保留本輪結果，請更正後重新對帳。",
            "cause" if action != "balance" => "維持暫停。請重新分析與改善。",
            _ => "已保存本次演練步驟。",
        };
        self.events.push(Event {
            step: current_step,
            minute,
            recorded_at: ISO8601::now(),
            actor,
            detail,
            next: after.into(),
            receipt,
        });
        Ok(saved.to_owned())
    }

    // Each impacted bed has one uniquely keyed downtime sheet. Recount from per-bed
    // responses rather than accepting a self-reported "all clear" checkbox.
    fn reconcile(&self, f: &Fields) -> Result<(&'static str, String)> {
        let (mut missing, mut extra, mut unowned, mut open) = (0, 0, 0, 0);
        let mut rows = Vec::new();
        for bed in self.beds.keys() {
            let copies = number(f, &format!("copies_{bed}"), 0, 99)?;
            let pending = number(f, &format!("open_{bed}"), 0, 99)?;
            let owner = if pending > 0 {
                let field = format!("owner_{bed}");
                if get(f, &field).is_empty() {
                    unowned += pending;
                    "未指派".to_owned()
                } else {
                    code(f, &field)?
                }
            } else {
                "無待辦".to_owned()
            };
            missing += u32::from(copies == 0);
            extra += copies.saturating_sub(1);
            open += pending;
            rows.push(format!(
                "{bed} 補登 {copies} 份，未結 {pending} 件（{owner}）"
            ));
        }
        let ok = missing + extra + unowned == 0;
        let detail = format!(
            "漏補 {missing} 份，重複 {extra} 份，未結 {open} 件，其中無人承接 {unowned} 件。{}。",
            rows.join("。")
        );
        Ok((if ok { "cause" } else { "balance" }, detail))
    }
}

pub fn update(data: &mut Value, form: &Fields) -> Result<String> {
    let mut fields = BTreeSet::new();
    if form.iter().any(|(k, _)| !fields.insert(k)) {
        return Err("收到重複欄位，請重新載入演練。".into());
    }
    let mut book = load(data)?;
    let active = book.incidents.last_mut().filter(|d| step(d.next()) != 0);
    let msg = if let Some(current) = active {
        current.advance(form)?
    } else {
        if get(form, "op") != "start" {
            return Err("請先建立新的演練。".into());
        }
        let id = format!("DR-{:04}", book.incidents.len() + 1);
        let incident = Drill::new(id.clone(), form)?;
        book.incidents.push(incident);
        format!("{id} 已建立，請演練暫停與人工接手。")
    };
    *data = serde_json::to_value(book).map_err(|_| "無法保存演練紀錄。")?;
    Ok(msg)
}

fn options(items: &[(&str, &str)], blank: &str) -> String {
    let mut out = format!(r#"<option value="">{blank}</option>"#);
    for (key, label) in items {
        let _ = write!(out, r#"<option value="{key}">{label}</option>"#);
    }
    out
}
fn select(name: &str, label: &str, items: &[(&str, &str)]) -> String {
    format!(
        r#"<label class="nd-field">{label}<select name="{name}" required>{}</select></label>"#,
        options(items, "請選擇")
    )
}
fn id_field(name: &str, label: &str, example: &str) -> String {
    format!(
        r#"<label class="nd-field">{label}<input name="{name}" type="text" required minlength="2" maxlength="24" autocomplete="off" placeholder="例 {example}"></label>"#
    )
}
fn count(name: &str, label: &str, lo: u32, hi: u32) -> String {
    format!(
        r#"<label class="nd-field">{label}<input type="number" min="{lo}" max="{hi}" name="{name}" inputmode="numeric" required></label>"#
    )
}
fn check(name: &str, label: &str) -> String {
    format!(r#"<label><input name="{name}" type="checkbox" value="yes" required> {label}</label>"#)
}
fn sheet(
    rev: i64,
    op: &str,
    id: &str,
    actor: &str,
    minute: Option<u32>,
    body: &str,
    submit: &str,
) -> String {
    let t = minute.map_or(String::new(), |m| {
        count("minute", &format!("距發現幾分鐘（至少 {m}）"), m, 43_200)
    });
    let a = id_field("actor", actor, "RN01");
    let id = e(id);
    format!(
        r#"<form method="post" action="{PATH}">
<input type="hidden" name="revision" value="{rev}"><input type="hidden" name="op" value="{op}"><input type="hidden" name="incident" value="{id}">
<div class="s430-grid">{a}{t}</div>
{body}
<div class="s430-actions"><button type="submit" class="nd-button nd-primary">{submit}</button></div></form>"#
    )
}

fn start(rev: i64, risk: &str) -> String {
    let mut risks = String::new();
    for row in risk_catalog() {
        let r = row["id"].as_str().unwrap_or_default();
        let name = e(row["risk"].as_str().unwrap_or_default());
        let _ = write!(
            risks,
            r#"<option value="{r}"{}>{r}　{name}</option>"#,
            if risk == r { " selected" } else { "" }
        );
    }
    let mut body = format!(
        r#"<div class="s430-grid"><label class="nd-field">風險編號<select name="risk" required><option value="">請選擇</option>{risks}</select></label>{}<label class="nd-field">自訂簽收期限（從發現起算，分鐘）<input type="number" min="1" max="1440" name="sla" inputmode="numeric" required></label></div>
<p>本次只納入有選擇交接狀態的床位。請用合成案例重現情境，其他床位保留「未受影響」。</p><div class="s430-grid">"#,
        select("mode", "演練情境", MODES)
    );
    let stages = options(STAGES, "未受影響");
    for id in CaseId::ALL {
        let bed = id.as_str();
        let no = if id.is_demo() {
            id.idx() + 1
        } else {
            id.idx() + 8
        };
        let _ = write!(
            body,
            r#"<label class="nd-field">{no:02} 床 · {bed}<select name="stage_{bed}">{stages}</select></label>"#
        );
    }
    body.push_str("</div>");
    let form = sheet(
        rev,
        "start",
        "",
        "發現者代碼",
        None,
        &body,
        "建立事故演練單",
    );
    format!(
        r#"<section class="s430-panel"><h2>1　發現異常</h2><p>以發現時刻作為第 0 分鐘。後續填寫演練經過時間，系統另存每次登錄的時間。</p>{form}</section>"#
    )
}
fn current(d: &Drill, rev: i64) -> String {
    let next = d.next();
    let pos = step(next);
    if pos == 0 {
        return String::new();
    }
    let last = d.events.last().map_or(0, |s| s.minute);
    let (actor, body, button) = match next {
        "pause" => (
            "當班主管代碼",
            format!(
                "{}{}",
                id_field("pause_ref", "暫停決定單號", "PAUSE-01"),
                check("suspended", "已演練停止問題流程、辨識待發布及已發布稿件")
            ),
            "記錄模擬暫停",
        ),
        "take" => (
            "人工接手代碼",
            format!(
                "{}{}",
                id_field("backup", "代理人代碼", "RN02"),
                check(
                    "paper",
                    "已改用人工交班，每床一張備援單，保留版次與未結事項"
                )
            ),
            "記錄人工接手",
        ),
        "notify" => {
            let pending = d.pending();
            let mut beds = String::new();
            for b in &pending {
                let _ = write!(
                    beds,
                    r#"<option value="{b}">{b} · {}</option>"#,
                    e(&d.beds[*b])
                );
            }
            let first = d.events.get(2).map_or(0, |s| s.minute);
            let body = format!(
                r#"<p>已簽收 {}／{} 床。上方經過分鐘填此床簽收時間。超過第 {} 分鐘時，須由代理人 {} 簽收並向主管升級通報。</p>
<div class="s430-grid"><label class="nd-field">尚未簽收的床位<select name="bed" required>{beds}</select></label>{}{}{}</div>
<p><label><input type="checkbox" name="escalate" value="yes"> 已完成逾時代理與升級通報（逾時必填）</label></p>
{}"#,
                d.beds.len() - pending.len(),
                d.beds.len(),
                d.sla,
                e(&d.proxy),
                count("sent", "通知時間（距發現分鐘）", first, 43_200),
                id_field("recipient", "簽收人或代理人代碼", "RN03"),
                id_field("manager", "受通知主管代碼", "S01"),
                check(
                    "corrected",
                    "已通知該床相關人員及主管，並逐筆核對原稿、撤回或更正狀態"
                )
            );
            ("通知人代碼", body, "記錄這一床的簽收")
        }
        "save" => (
            "保管人代碼",
            format!(
                r#"<div class="s430-grid">{}{}</div>{}"#,
                id_field("original", "保留的原始事件單號", "LOG-01"),
                id_field("source", "已確認的來源版本代碼", "V421"),
                check(
                    "preserved",
                    "已保留原始輸入、輸出、使用版本與異動時間，未在此輸入原文"
                )
            ),
            "記錄證據位置",
        ),
        "balance" => {
            let mut body=String::from("<p>復機後先在演練環境核對，不開放使用。每床應有一張備援單，逐床清點。若尚有未結事項，請填接手者代碼。有缺漏也能先留存這一輪再修正。</p>");
            for bed in d.beds.keys() {
                let _ = write!(
                    body,
                    r#"<fieldset><legend>備援單 {}-{bed}</legend><div class="s430-grid">{}{}<label class="nd-field">未結事項接手代碼<input name="owner_{bed}" autocomplete="off" maxlength="24" placeholder="無未結可留白"></label></div></fieldset>"#,
                    e(&d.id),
                    count(&format!("copies_{bed}"), "補登份數", 0, 99),
                    count(&format!("open_{bed}"), "未結件數", 0, 99)
                );
            }
            ("對帳者代碼", body, "核對缺件、重複與未結待辦")
        }
        "cause" => (
            "復盤人代碼",
            format!(
                r#"<div class="s430-grid">{}{}{}{}</div>"#,
                select("cause", "根本原因", CAUSES),
                select("fix", "改善措施", FIXES),
                id_field("owner", "改善負責人代碼", "IT01"),
                id_field("repair", "改善單號", "FIX-01")
            ),
            "保存復盤與改善紀錄",
        ),
        "test" => (
            "回測人代碼",
            format!(
                r#"<p>將三份測試紀錄分別編號。若仍有失敗，維持暫停並回到原因分析。</p><div class="s430-grid">{}{}{}{}{}</div>"#,
                id_field("build", "修正版代碼", "V430"),
                id_field("failed", "原失敗題回測單號", "RE-01"),
                id_field("fixed", "固定題回測單號", "G-01"),
                id_field("fresh", "獨立新題回測單號", "NEW-01"),
                select(
                    "result",
                    "本次演練結果",
                    &[("pass", "三項均通過"), ("fail", "仍有失敗")]
                )
            ),
            "記錄模擬回測",
        ),
        "approve" => (
            "獨立主管代碼",
            format!(
                r#"<p>請由回測者以外的角色核對三份證據。選擇暫緩時，保留紀錄並回到改善階段。</p><div class="s430-grid">{}{}{}
<label class="nd-field">准予恢復的範圍<select name="limit">{}</select></label>
<label class="nd-field">複查日數（准予恢復時填 1–90 日）<input name="days" type="number" inputmode="numeric" min="1" max="90"></label></div>
<label><input type="checkbox" name="accept" value="yes"> 已查核對帳和回測紀錄，接受此範圍的殘餘風險（核准時必填）</label>"#,
                select("remains", "控制後仍有的風險", REMAINS),
                id_field("decision", "決定單號", "DEC-01"),
                select(
                    "decision_kind",
                    "主管決定",
                    &[("hold", "繼續暫停"), ("allow", "限範圍模擬恢復")]
                ),
                options(LIMITS, "暫緩時留白")
            ),
            "登錄演練決定",
        ),
        _ => return String::new(),
    };
    let form = sheet(rev, next, &d.id, actor, Some(last), &body, button);
    let stop = sheet(
        rev,
        "stop",
        &d.id,
        "中止人代碼",
        Some(last),
        &id_field("stop_id", "再次輸入此次事件編號", &e(&d.id)),
        "確認中止並保留紀錄",
    );
    format!(
        r#"<section class="s430-panel"><h2>{pos}　{}</h2>{form}</section>
<details class="s430-panel s430-noprint"><summary>中止本次演練</summary><p>中止後會保留目前進度。這筆紀錄不列為核准恢復，也無法續填。</p>{stop}</details>"#,
        STEPS[pos - 1]
    )
}

fn paper() -> String {
    let mut out = format!(
        r#"<section class="s430-panel"><a class="s430-noprint" href="{PATH}">返回事故演練</a>
<h2>停機備援單　／　合成教學用</h2><p>停機前先以瀏覽器列印。每床一張，按事件與合成床號配對。請勿登錄真人資料。</p>
<p>事件 DR-＿＿＿＿　床位代碼 ＿＿＿＿＿＿＿＿　版本 ＿＿＿＿＿＿</p>
<p>日期 ＿＿＿＿＿＿＿　班別 ＿＿＿＿　暫停時間 ＿＿＿＿　接手代碼 ＿＿＿＿</p>
<p>通知時間 ＿＿＿＿　簽收時間 ＿＿＿＿　主管代碼 ＿＿＿＿　逾時代理 ＿＿＿＿</p>
<p>先前狀態　□ 待發布　□ 已發布　□ 已承接　　　□ 已撤回或更正</p>"#
    );
    for label in [
        "I　合成識別與來源版本",
        "S　本班變化",
        "B　背景與過敏",
        "A　核對所得",
        "R　未結事項、責任人與期限",
    ] {
        let _=write!(out,"<p><strong>{label}</strong></p><p>＿＿＿＿＿＿＿＿＿＿＿＿＿＿＿＿＿＿＿＿＿＿＿＿＿＿＿＿＿＿</p>");
    }
    out.push_str("<p>復機補登單號 ＿＿＿＿＿＿　補登 ＿＿ 份　未結 ＿＿ 件　接手代碼 ＿＿＿＿</p><p>□ 已核對漏補與重複　□ 未結事項均完成移交　對帳代碼 ＿＿＿＿</p></section>");
    out
}

fn history(d: &Drill) -> String {
    let state = match d.next() {
        "closed" => "已模擬核准",
        "aborted" => "已中止，未核准",
        _ => "演練中",
    };
    let mut out = format!(
        r#"<section class="s430-panel"><h3>{}　<span class="s430-badge">{state}</span>　<a href="/admin/safety?risk={}">{}</a></h3>
<p>{} · {}。簽收時限 {} 分鐘。</p><p>"#,
        e(&d.id),
        d.risk,
        d.risk,
        choice(&d.mode, MODES).unwrap_or("待確認"),
        e(&d.version),
        d.sla
    );
    for (bed, status) in &d.beds {
        let _ = write!(out, "{bed} {}　", e(status));
    }
    out.push_str("</p>");
    if step(d.next()) > 0 {
        let _ = write!(
            out,
            "<details><summary>展開本次 {} 筆演練紀錄</summary>",
            d.events.len()
        );
    }
    out.push_str("<ol>");
    for v in &d.events {
        let _ = write!(
            out,
            r#"<li><strong>{} · 第 {} 分鐘</strong>　{} ／ {} <small>（登錄於 {}）</small></li>"#,
            STEPS[v.step - 1],
            v.minute,
            e(&v.actor),
            e(&v.detail),
            crate::render::fmt_time(&v.recorded_at)
        );
    }
    out.push_str("</ol>");
    if step(d.next()) > 0 {
        out.push_str("</details>");
        if let Some(latest) = d.events.last() {
            let _ = write!(out, "<p>最近一步　{}</p>", e(&latest.detail));
        }
    }
    out.push_str("</section>");
    out
}

pub fn render(data: &Value, query: &Fields, rev: i64) -> String {
    if get(query, "paper") == "1" {
        return paper();
    }
    let book = match load(data) {
        Ok(v) => v,
        Err(error) => return format!(r#"<p role="alert">{}</p>"#, e(&error)),
    };
    let mut out = format!(
        r#"<section class="s430-panel"><h2>事故桌上演練</h2>
<p>只記錄模擬處置，不會停用或恢復工作站，也不會發送通知。簽收、演練證據及主管代碼均為自行登錄。</p>
<nav class="s430-actions s430-noprint"><a href="{PATH}?paper=1">列印空白停機備援單</a><a href="/admin/governance">前往實際版本治理</a></nav>
<p>系統打不開時，請直接開啟系統資料夾裡的「停機備援交班單.html」，內有停機步驟和空白交班單，不需要啟動工作站。平時先印好備用。</p>
<p class="s430-note">僅限合成資料。代碼以英文字母開頭並含數字，限 2–24 碼，可用連字號。勿輸入姓名、帳號或病歷號。</p></section>"#
    );
    let active = book.incidents.last().filter(|d| step(d.next()) != 0);
    if let Some(d) = active {
        out.push_str(&history(d));
        out.push_str(&current(d, rev));
    } else {
        out.push_str(&start(rev, get(query, "risk")));
    }
    for d in book
        .incidents
        .iter()
        .rev()
        .skip(usize::from(active.is_some()))
    {
        let _ = write!(
            out,
            r#"<details class="s430-panel"><summary>{}　{}</summary>{}</details>"#,
            e(&d.id),
            if d.next() == "closed" {
                "已模擬核准"
            } else {
                "已中止，未核准"
            },
            history(d)
        );
    }
    out
}
