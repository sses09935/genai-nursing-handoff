//! 管理後台自己的資料：稽核紀錄、帳號狀態、設定、公告、問題回報、備份與服務狀態。
//!
//! 這些資料表和臨床流程分開。清除床位、還原進度都不會動到它們。
//! 會影響前台的只有四項：帳號能不能登入、多久沒動作會登出、模型起草開放到哪裡，以及公告。
use crate::database::Result;
use rusqlite::Connection;

pub mod accounts;
pub mod audit;
pub mod backups;
pub mod config;
pub mod health;
pub mod incidents;
pub mod notices;
pub mod reviews;
pub mod routine;
pub mod tickets;
pub mod usage;

/// 新增的資料表。舊版工作站開同一份資料時會略過它們，所以資料庫版號不用改。
pub(crate) fn setup(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS audit(seq INTEGER PRIMARY KEY,at TEXT NOT NULL,kind TEXT NOT NULL,action TEXT NOT NULL,
            actor TEXT NOT NULL,role TEXT NOT NULL,session TEXT NOT NULL,target TEXT NOT NULL,outcome TEXT NOT NULL,detail TEXT NOT NULL,hash TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS audit_time ON audit(at);
        CREATE INDEX IF NOT EXISTS audit_target ON audit(target,action,seq);
        CREATE TABLE IF NOT EXISTS accounts(username TEXT PRIMARY KEY,state TEXT NOT NULL,note TEXT NOT NULL,at TEXT NOT NULL,actor TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS notices(no INTEGER PRIMARY KEY,at TEXT NOT NULL,level TEXT NOT NULL,title TEXT NOT NULL,body TEXT NOT NULL,
            until TEXT NOT NULL,actor TEXT NOT NULL,closed_at TEXT NOT NULL,closed_by TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS tickets(no INTEGER PRIMARY KEY,at TEXT NOT NULL,actor TEXT NOT NULL,kind TEXT NOT NULL,bed TEXT NOT NULL,
            edition TEXT NOT NULL,engine TEXT NOT NULL,body TEXT NOT NULL,state TEXT NOT NULL,steps TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS incidents(no INTEGER PRIMARY KEY,at TEXT NOT NULL,actor TEXT NOT NULL,kind TEXT NOT NULL,
            level TEXT NOT NULL,bed TEXT NOT NULL,edition TEXT NOT NULL,engine TEXT NOT NULL,happened TEXT NOT NULL,
            body TEXT NOT NULL,action TEXT NOT NULL,state TEXT NOT NULL,beds TEXT NOT NULL,steps TEXT NOT NULL,
            cause TEXT NOT NULL,fix TEXT NOT NULL,owner TEXT NOT NULL,due TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS reviews(hold INTEGER NOT NULL,run TEXT NOT NULL,edition TEXT NOT NULL,result TEXT NOT NULL,note TEXT NOT NULL,
            at TEXT NOT NULL,actor TEXT NOT NULL,PRIMARY KEY(hold,run,edition));",
    )?;
    Ok(())
}

pub(crate) fn field<'a>(form: &'a [(String, String)], key: &str) -> &'a str {
    form.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v.as_str())
}

/// 自由文字欄位的共同檢查。去掉看不見的字元，再看有沒有內容、有沒有太長。
pub(crate) fn text(raw: &str, label: &str, min: usize, max: usize) -> Result<String> {
    let text = crate::clinical::visible(raw).trim().to_owned();
    let n = text.chars().count();
    if n < min {
        return Err(crate::clinical::invalid(if n == 0 {
            format!("請填寫{label}。")
        } else {
            format!("{label}至少要 {min} 個字，現在 {n} 個字。")
        }));
    }
    if n > max {
        return Err(crate::clinical::invalid(format!("{label}最多 {max} 個字，現在 {n} 個字。")));
    }
    Ok(text)
}
