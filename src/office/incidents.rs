//! 實際事故和改善追蹤。停機時只記紙本補登的核對結果，不代替交班者寫稿。
use super::{
    audit::{self, Event},
    field,
    tickets::Step,
};
use crate::{
    clinical::{self, invalid},
    database::Result,
    workflow::Workflow,
    AppError, CaseId, Role, ISO8601,
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};

pub const KINDS: [(&str, &str); 6] = [
    ("draft", "稿件有錯，已經發布"),
    ("missed", "漏交班或延誤"),
    ("model", "起草或檢查規則異常"),
    ("system", "系統停機，改用紙本"),
    ("privacy", "出現不該有的個人資料"),
    ("other", "其他"),
];
pub const LEVELS: [(&str, &str); 4] = [("0", "0 級　無潛在危害"), ("1", "1 級　輕度"), ("2", "2 級　中度"), ("3", "3 級　重度")];
pub const STATES: [(&str, &str); 3] = [("open", "處理中"), ("closed", "已結案，等改善檢視"), ("checked", "改善已檢視")];

pub fn label(items: &[(&str, &'static str)], key: &str) -> &'static str {
    items.iter().find(|(k, _)| *k == key).map_or("", |(_, v)| v)
}

#[derive(Debug, PartialEq, Eq)]
pub struct Incident {
    pub no: i64,
    pub at: String,
    pub actor: String,
    pub kind: String,
    pub level: String,
    pub bed: String,
    pub edition: String,
    pub engine: String,
    pub happened: String,
    pub body: String,
    pub action: String,
    pub state: String,
    pub beds: Vec<CaseId>,
    pub steps: Vec<Step>,
    pub cause: String,
    pub fix: String,
    pub owner: String,
    pub due: String,
}
impl Incident {
    pub fn urgent(&self) -> bool {
        matches!(self.level.as_str(), "2" | "3")
    }
    pub fn due_by(&self, today: &str) -> bool {
        self.state == "closed" && self.due.as_str() <= today
    }
    pub fn remaining(&self) -> usize {
        CaseId::ALL.len() - self.beds.len()
    }
    fn valid(&self) -> bool {
        let mut state = "open";
        for step in &self.steps {
            if !ISO8601::is_valid_strict(&step.at)
                || !matches!((state, step.state.as_str()), ("open", "open" | "closed") | ("closed", "checked"))
            {
                return false;
            }
            state = &step.state;
        }
        if state != self.state || !self.beds.is_empty() && (self.kind != "system" || self.steps.first().is_none_or(|s| s.state != "open")) {
            return false;
        }
        if state != "open"
            && (self.kind == "system" && self.remaining() > 0
                || clinical::deadline_ms(&self.due, "00:00").is_none()
                || self.cause.is_empty()
                || self.fix.is_empty()
                || self.owner.is_empty())
        {
            return false;
        }
        !label(&KINDS, &self.kind).is_empty()
            && !label(&LEVELS, &self.level).is_empty()
            && (CaseId::parse(&self.bed).is_some() || self.bed.is_empty() && !needs_bed(&self.kind))
            && ISO8601::is_valid_strict(&self.at)
            && ISO8601::is_valid_strict(&self.happened)
    }
}

fn needs_bed(kind: &str) -> bool {
    matches!(kind, "draft" | "missed")
}
fn unreadable() -> AppError {
    AppError::new(500, "INCIDENT", "讀不到事故紀錄。請保留目前資料，另找一份備份試還原。")
}

/// 不把讀壞的歷程當成零步。重複的床號也不能拿來湊足 13 床。
pub fn list(db: &Connection) -> Result<Vec<Incident>> {
    let mut stmt = db.prepare("SELECT no,at,actor,kind,level,bed,edition,engine,happened,body,action,state,beds,steps,cause,fix,owner,due FROM incidents ORDER BY no DESC")?;
    let mut rows = stmt.query([])?;
    let mut items = Vec::new();
    while let Some(r) = rows.next()? {
        let raw: String = r.get(12)?;
        let mut beds = Vec::new();
        if !raw.is_empty() {
            for code in raw.split(',') {
                let id = CaseId::parse(code).ok_or_else(unreadable)?;
                if beds.contains(&id) {
                    return Err(unreadable());
                }
                beds.push(id);
            }
        }
        let item = Incident {
            no: r.get(0)?,
            at: r.get(1)?,
            actor: r.get(2)?,
            kind: r.get(3)?,
            level: r.get(4)?,
            bed: r.get(5)?,
            edition: r.get(6)?,
            engine: r.get(7)?,
            happened: r.get(8)?,
            body: r.get(9)?,
            action: r.get(10)?,
            state: r.get(11)?,
            beds,
            steps: serde_json::from_str(&r.get::<_, String>(13)?).map_err(|_| unreadable())?,
            cause: r.get(14)?,
            fix: r.get(15)?,
            owner: r.get(16)?,
            due: r.get(17)?,
        };
        if !item.valid() {
            return Err(unreadable());
        }
        items.push(item);
    }
    Ok(items)
}

/// 選單只需要未結案件數與其中的急件數。
pub(crate) fn counts(db: &Connection) -> Result<(usize, usize)> {
    Ok(db.query_row("SELECT count(*),count(*) FILTER (WHERE level IN ('2','3')) FROM incidents WHERE state='open'", [], |r| {
        Ok((r.get::<_, u32>(0)? as usize, r.get::<_, u32>(1)? as usize))
    })?)
}

fn text(raw: &str, field: &str, min: usize, max: usize) -> Result<String> {
    let s = super::text(raw, field, min, max)?;
    if !clinical::personal_all(&s).is_empty() {
        return Err(invalid(format!("「{field}」請拿掉姓名或電話，改寫床號、角色或代號。")));
    }
    Ok(s)
}

pub(crate) fn action(op: &str) -> &'static str {
    match op {
        "create" => "登錄事故",
        "update" => "更新事故",
        "beds" => "核對停機補登",
        "close" => "結案事故",
        "check" => "檢視事故改善",
        _ => "處理事故",
    }
}
fn log(tx: &Transaction<'_>, op: &str, no: i64, kind: &str, level: &str, by: Role, session: &str) -> Result<()> {
    let detail = format!("{}　{}", label(&KINDS, kind), label(&LEVELS, level));
    audit::append(
        tx,
        &Event {
            kind: "quality",
            action: action(op),
            actor: Some(by),
            session,
            target: &format!("事故 {no}"),
            detail: &detail,
            ..Default::default()
        },
    )?;
    Ok(())
}

type Form = [(String, String)];

pub(crate) fn create(
    tx: &Transaction<'_>,
    form: &Form,
    (bed, edition, engine): (Option<CaseId>, String, String),
    by: Role,
    session: &str,
) -> Result<i64> {
    let get = |key: &str| field(form, key);
    let (kind, level) = (get("kind"), get("level"));
    if label(&KINDS, kind).is_empty() {
        return Err(invalid("請選擇事故類別。"));
    }
    if label(&LEVELS, level).is_empty() {
        return Err(invalid("請選擇嚴重度，從 0 級到 3 級。"));
    }
    if needs_bed(kind) && bed.is_none() {
        return Err(invalid("稿件有錯、漏交班或延誤時，請選擇床位。"));
    }
    let bed = bed.map_or("", CaseId::as_str);
    let now = ISO8601::now_ms();
    let happened = match (get("date"), get("time")) {
        ("", "") => now,
        (date, time) => clinical::deadline_ms(date, time).ok_or_else(|| invalid("請填正確的發生日期和時間，或兩欄都留白。"))?,
    };
    if happened > now {
        return Err(invalid("發生時間不能晚於現在。請核對日期和時間，或兩欄都留白。"));
    }
    let body = text(get("body"), "發生什麼事", 6, 600)?;
    let action = text(get("action"), "當下做了什麼", 4, 400)?;
    let same = tx
        .query_row("SELECT no FROM incidents WHERE kind=? AND bed=? AND body=? AND state='open'", params![kind, bed, body], |r| {
            r.get::<_, i64>(0)
        })
        .optional()?;
    if let Some(no) = same {
        return Err(AppError::new(409, "SAME_INCIDENT", format!("事故 {no} 的內容相同，還在處理中。請到原來那一筆更新進度。")));
    }
    tx.execute(
        "INSERT INTO incidents(at,actor,kind,level,bed,edition,engine,happened,body,action,state,beds,steps,cause,fix,owner,due)
         VALUES(?,?,?,?,?,?,?,?,?,?,'open','','[]','','','','')",
        params![ISO8601::format_ms(now), by.username(), kind, level, bed, edition, engine, ISO8601::format_ms(happened), body, action],
    )?;
    let no = tx.last_insert_rowid();
    log(tx, "create", no, kind, level, by, session)?;
    Ok(no)
}

fn reconcile(item: &mut Incident, form: &Form) -> Result<String> {
    let mut added = Vec::new();
    for id in CaseId::ALL {
        match field(form, id.as_str()) {
            "" => continue,
            "yes" if item.beds.contains(&id) => continue,
            "yes" => {
                item.beds.push(id);
                added.push(Workflow::fixtures().fixture(id).bed.as_ref());
            }
            _ => return Err(invalid("床位勾選不正確。請重新整理後再勾選。")),
        }
    }
    if added.is_empty() {
        return Err(invalid("請勾選這次已補登並由另一人核對的床位。"));
    }
    Ok(format!("{} 紙本已補登，並由另一人核對，累計 {}／13 床。", added.join("、"), item.beds.len()))
}

pub(crate) fn advance(tx: &Transaction<'_>, form: &Form, by: Role, session: &str) -> Result<i64> {
    let get = |key: &str| field(form, key);
    let no = get("no").parse().unwrap_or(0);
    let mut item = list(tx)?.into_iter().find(|i| i.no == no).ok_or_else(|| invalid("找不到這筆事故。請回事故清單重新選擇。"))?;
    if get("steps").parse::<usize>().ok() != Some(item.steps.len()) {
        return Err(AppError::new(409, "STALE_INCIDENT", "這筆事故剛剛有人更新過。請看過最新進度，再決定是否送出。"));
    }
    let op = get("op");
    let note = match (item.state.as_str(), op) {
        ("open", "update") => text(get("note"), "處理進度", 4, 400)?,
        ("open", "beds") if item.kind == "system" => reconcile(&mut item, form)?,
        ("open", "close") => {
            if item.kind == "system" && item.remaining() > 0 {
                return Err(invalid(format!("還有 {} 床沒核對。請逐床核對停機補登並儲存，再結案。", item.remaining())));
            }
            item.cause = text(get("cause"), "原因", 4, 400)?;
            item.fix = text(get("fix"), "怎麼避免再發生", 4, 400)?;
            item.owner = text(get("owner"), "負責角色或代號", 2, 40)?;
            // 負責欄常只寫姓名。加上稱謂，讓現有的姓名檢查看得出來。
            let digits = item.owner.chars().filter(char::is_ascii_digit).count();
            if !clinical::personal_all(&format!("{}先生", item.owner)).is_empty()
                || digits >= 7 && item.owner.chars().all(|c| c.is_ascii_digit() || " -()+".contains(c))
            {
                return Err(invalid("請改填負責角色或代號，例如值班主管或 RN01。"));
            }
            item.due = get("due").to_owned();
            if clinical::deadline_ms(&item.due, "00:00").is_none() || item.due < clinical::taipei_date(ISO8601::now_ms()) {
                return Err(invalid("請選今天或之後的日期，安排改善檢視。"));
            }
            item.state = "closed".into();
            "已記下原因和改善做法，等改善檢視。".into()
        }
        ("closed", "check") => {
            item.state = "checked".into();
            text(get("note"), "改善檢視結果", 4, 400)?
        }
        _ => return Err(invalid("目前不能做這項操作。請回事故清單查看最新進度。")),
    };
    item.steps.push(Step { at: ISO8601::now(), actor: by.username().into(), state: item.state.clone(), note });
    let beds = item.beds.iter().map(|id| id.as_str()).collect::<Vec<_>>().join(",");
    let steps = serde_json::to_string(&item.steps).map_err(|_| unreadable())?;
    tx.execute(
        "UPDATE incidents SET state=?,beds=?,steps=?,cause=?,fix=?,owner=?,due=? WHERE no=?",
        params![item.state, beds, steps, item.cause, item.fix, item.owner, item.due, no],
    )?;
    log(tx, op, no, &item.kind, &item.level, by, session)?;
    Ok(no)
}
