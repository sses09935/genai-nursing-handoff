//! 公告。後台發布，前台每一頁的上方都看得到，到期或撤下後就不顯示，紀錄留著。
use super::audit::{self, Event};
use crate::{clinical, clinical::invalid, database::Result, Role, ISO8601};
use rusqlite::{params, Connection};

pub const LEVELS: [(&str, &str); 3] = [("info", "一般"), ("warn", "注意"), ("stop", "停用")];
pub fn level_name(key: &str) -> &'static str {
    LEVELS.iter().find(|(k, _)| *k == key).map_or("一般", |(_, v)| v)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Notice {
    pub no: i64,
    pub at: String,
    pub level: String,
    pub title: String,
    pub body: String,
    pub until: String,
    pub actor: String,
    pub closed_at: String,
    pub closed_by: String,
}
impl Notice {
    pub fn live(&self, now_ms: i64) -> bool {
        self.closed_at.is_empty() && ISO8601::parse_any_ms(&self.until).is_none_or(|t| now_ms < t)
    }
}

pub fn list(db: &Connection) -> Result<Vec<Notice>> {
    let mut stmt = db.prepare("SELECT no,at,level,title,body,until,actor,closed_at,closed_by FROM notices ORDER BY no DESC")?;
    let rows = stmt.query_map([], |r| {
        Ok(Notice {
            no: r.get(0)?,
            at: r.get(1)?,
            level: r.get(2)?,
            title: r.get(3)?,
            body: r.get(4)?,
            until: r.get(5)?,
            actor: r.get(6)?,
            closed_at: r.get(7)?,
            closed_by: r.get(8)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// 發布一則公告。日期和時間都沒填，就一直顯示到撤下。
pub fn publish(db: &Connection, level: &str, title: &str, body: &str, date: &str, time: &str, by: Role, session: &str) -> Result<i64> {
    if !LEVELS.iter().any(|(k, _)| *k == level) {
        return Err(invalid("請選擇公告的類別。"));
    }
    let (title, body) = (super::text(title, "標題", 2, 40)?, super::text(body, "內容", 4, 300)?);
    if let Some(found) = clinical::personal_all(&format!("{title} {body}")).first() {
        return Err(invalid(format!("公告會讓所有人看到，請拿掉「{found}」這類姓名或號碼。")));
    }
    let until = match (date, time) {
        ("", "") => String::new(),
        _ => {
            let ms = clinical::deadline_ms(date, if time.is_empty() { "23:59" } else { time }).ok_or_else(|| invalid("請選擇正確的到期日期與時間。"))?;
            if ms <= ISO8601::now_ms() {
                return Err(invalid("到期時間要晚於現在。"));
            }
            ISO8601::format_ms(ms)
        }
    };
    let showing: Vec<_> = list(db)?.into_iter().filter(|n| n.live(ISO8601::now_ms())).collect();
    // 同一張表單送兩次時只留一則，不然撤下一則以後前台還看得到。
    if let Some(same) = showing.iter().find(|n| n.level == level && n.title == title && n.body == body) {
        return Err(crate::AppError::new(409, "SAME_NOTICE", format!("公告 {} 的內容完全相同，而且還在顯示，所以沒有再發一次。", same.no)));
    }
    if showing.len() >= 3 {
        return Err(invalid("最多同時顯示三則公告。請先撤下一則。"));
    }
    db.execute(
        "INSERT INTO notices(at,level,title,body,until,actor,closed_at,closed_by) VALUES(?,?,?,?,?,?,'','')",
        params![ISO8601::now(), level, title, body, until, by.username()],
    )?;
    let no = db.last_insert_rowid();
    audit::append(
        db,
        &Event { kind: "config", action: "發布公告", actor: Some(by), session, target: &format!("公告 {no}"), detail: &title, ..Default::default() },
    )?;
    Ok(no)
}
pub fn close(db: &Connection, no: i64, by: Role, session: &str) -> Result<()> {
    let done = db.execute("UPDATE notices SET closed_at=?,closed_by=? WHERE no=? AND closed_at=''", params![ISO8601::now(), by.username(), no])?;
    if done != 1 {
        return Err(invalid("這則公告已經撤下，或不存在。"));
    }
    audit::append(
        db,
        &Event { kind: "config", action: "撤下公告", actor: Some(by), session, target: &format!("公告 {no}"), ..Default::default() },
    )?;
    Ok(())
}
