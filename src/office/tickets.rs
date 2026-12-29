//! 問題回報。前台遇到稿件有錯或操作卡住時送出，後台分派、處理到結案，回報的人看得到進度。
//! 稿件有錯的回報會記下床號、版次和起草方式，後台才能判斷要不要停用那個版本。
use super::audit::{self, Event};
use crate::{clinical, clinical::invalid, database::Result, CaseId, Role, ISO8601};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

pub const KINDS: [(&str, &str); 4] = [
    ("draft", "稿件內容有錯"),
    ("screen", "畫面或按鈕有問題"),
    ("process", "流程卡住，不知道怎麼繼續"),
    ("idea", "改善建議"),
];
pub const STATES: [(&str, &str); 3] = [("new", "新收到"), ("working", "處理中"), ("closed", "已結案")];
pub fn kind_name(key: &str) -> &'static str {
    KINDS.iter().find(|(k, _)| *k == key).map_or("其他", |(_, v)| v)
}
pub fn state_name(key: &str) -> &'static str {
    STATES.iter().find(|(k, _)| *k == key).map_or("未知", |(_, v)| v)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub at: String,
    pub actor: String,
    pub state: String,
    pub note: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ticket {
    pub no: i64,
    pub at: String,
    pub actor: String,
    pub kind: String,
    pub bed: String,
    /// 回報當時看到的版次，沒有發布過就留空。
    pub edition: String,
    pub engine: String,
    pub body: String,
    pub state: String,
    pub steps: Vec<Step>,
}
impl Ticket {
    pub fn open(&self) -> bool {
        self.state != "closed"
    }
}

pub fn list(db: &Connection) -> Result<Vec<Ticket>> {
    let mut stmt = db.prepare("SELECT no,at,actor,kind,bed,edition,engine,body,state,steps FROM tickets ORDER BY no DESC")?;
    let rows = stmt.query_map([], |r| {
        Ok(Ticket {
            no: r.get(0)?,
            at: r.get(1)?,
            actor: r.get(2)?,
            kind: r.get(3)?,
            bed: r.get(4)?,
            edition: r.get(5)?,
            engine: r.get(6)?,
            body: r.get(7)?,
            state: r.get(8)?,
            steps: serde_json::from_str(&r.get::<_, String>(9)?).unwrap_or_default(),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub struct Report<'a> {
    pub kind: &'a str,
    pub bed: Option<CaseId>,
    pub edition: String,
    pub engine: &'a str,
    pub body: &'a str,
}
pub fn create(db: &Connection, report: &Report<'_>, by: Role, session: &str) -> Result<i64> {
    if !KINDS.iter().any(|(k, _)| *k == report.kind) {
        return Err(invalid("請選擇問題的類別。"));
    }
    if report.kind == "draft" && report.bed.is_none() {
        return Err(invalid("稿件有錯時，請選是哪一床。"));
    }
    let body = super::text(report.body, "說明", 6, 600)?;
    if let Some(found) = clinical::personal_all(&body).first() {
        return Err(invalid(format!("請拿掉「{found}」這類姓名或號碼，改寫床號和角色。")));
    }
    let bed = report.bed.map_or("", CaseId::as_str);
    db.execute(
        "INSERT INTO tickets(at,actor,kind,bed,edition,engine,body,state,steps) VALUES(?,?,?,?,?,?,?,'new','[]')",
        params![ISO8601::now(), by.username(), report.kind, bed, report.edition, report.engine, body],
    )?;
    let no = db.last_insert_rowid();
    let detail = format!("{}{}", kind_name(report.kind), if bed.is_empty() { String::new() } else { format!("　{bed}") });
    audit::append(
        db,
        &Event { kind: "quality", action: "回報問題", actor: Some(by), session, target: &format!("回報 {no}"), detail: &detail, ..Default::default() },
    )?;
    Ok(no)
}

/// 更新進度。每一步都要寫做了什麼，結案後不能再改。
pub fn advance(db: &Connection, no: i64, steps: usize, state: &str, note: &str, by: Role, session: &str) -> Result<()> {
    let mut ticket = list(db)?.into_iter().find(|t| t.no == no).ok_or_else(|| invalid("找不到這筆回報。"))?;
    if !ticket.open() {
        return Err(invalid("這筆回報已經結案。若問題又出現，請重新回報一筆。"));
    }
    if ticket.steps.len() != steps {
        return Err(crate::AppError::new(409, "STALE_TICKET", "這筆回報剛剛有人更新過，請重新查看後再送出。"));
    }
    if !matches!(state, "working" | "closed") {
        return Err(invalid("請選擇處理中或已結案。"));
    }
    let note = super::text(note, "處理說明", 4, 400)?;
    ticket.steps.push(Step { at: ISO8601::now(), actor: by.username().into(), state: state.into(), note });
    db.execute(
        "UPDATE tickets SET state=?,steps=? WHERE no=?",
        params![state, serde_json::to_string(&ticket.steps).unwrap_or_default(), no],
    )?;
    let action = if state == "closed" { "結案問題回報" } else { "處理問題回報" };
    audit::append(db, &Event { kind: "quality", action, actor: Some(by), session, target: &format!("回報 {no}"), ..Default::default() })?;
    Ok(())
}
