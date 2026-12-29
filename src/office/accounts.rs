//! 五個教學帳號的狀態。帳號、角色和密碼是固定的，這裡只管能不能登入，以及打錯太多次時先鎖住。
use super::{
    audit::{self, Event},
    config::Config,
};
use crate::{clinical::invalid, database::Result, Role, ISO8601};
use rusqlite::{params, Connection, OptionalExtension};

pub const SIGNED_IN: &str = "登入成功";
pub const REFUSED: &str = "登入失敗";
pub const UNLOCKED: &str = "解除鎖定";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub role: Role,
    pub disabled: bool,
    pub note: String,
    pub at: String,
    pub by: String,
}

pub fn find(db: &Connection, role: Role) -> Result<Account> {
    let row = db
        .query_row("SELECT state,note,at,actor FROM accounts WHERE username=?", [role.username()], |r| {
            Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()?;
    Ok(match row {
        Some((state, note, at, by)) => Account { role, disabled: state == "disabled", note, at, by },
        None => Account { role, disabled: false, note: String::new(), at: String::new(), by: String::new() },
    })
}
pub fn list(db: &Connection) -> Result<Vec<Account>> {
    Role::ALL.into_iter().map(|role| find(db, role)).collect()
}

/// 停用或恢復一個帳號。管理者帳號不能停用，否則沒有人能把它開回來。
pub fn set(db: &Connection, role: Role, disable: bool, why: &str, by: Role, session: &str) -> Result<()> {
    if role == Role::Admin {
        return Err(invalid("教學管理者是唯一能管理帳號的人，不能停用。"));
    }
    let now = find(db, role)?;
    if now.disabled == disable {
        return Err(invalid(if disable { "這個帳號已經停用了。" } else { "這個帳號目前可以使用，不必恢復。" }));
    }
    let why = super::text(why, "原因", 4, 200)?;
    let at = ISO8601::now();
    db.execute(
        "INSERT INTO accounts(username,state,note,at,actor) VALUES(?,?,?,?,?)
         ON CONFLICT(username) DO UPDATE SET state=excluded.state,note=excluded.note,at=excluded.at,actor=excluded.actor",
        params![role.username(), if disable { "disabled" } else { "active" }, why, at, by.username()],
    )?;
    audit::append(
        db,
        &Event {
            kind: "account",
            action: if disable { "停用帳號" } else { "恢復帳號" },
            actor: Some(by),
            session,
            target: role.username(),
            detail: &why,
            ..Default::default()
        },
    )?;
    Ok(())
}

/// 連續打錯幾次以後，鎖到什麼時候。從稽核紀錄往回數，重新啟動也不會歸零。
pub fn locked_until(db: &Connection, role: Role, cfg: &Config, now_ms: i64) -> Result<Option<i64>> {
    let (fails, window) = (cfg.lock_fails(), cfg.lock_minutes() * 60_000);
    if fails == 0 {
        return Ok(None);
    }
    let times = recent_failures(db, role, fails)?;
    let (Some(&last), Some(&first)) = (times.first(), times.get(fails as usize - 1)) else {
        return Ok(None);
    };
    let until = last + window;
    Ok((last - first <= window && now_ms < until).then_some(until))
}
/// 上次成功登入或解除鎖定之後，最近幾次打錯的時間，新的在前。
pub fn recent_failures(db: &Connection, role: Role, limit: i64) -> Result<Vec<i64>> {
    let since: i64 = db.query_row(
        "SELECT coalesce(max(seq),0) FROM audit WHERE target=? AND action IN (?,?)",
        [role.username(), SIGNED_IN, UNLOCKED],
        |r| r.get(0),
    )?;
    let mut stmt = db.prepare("SELECT at FROM audit WHERE target=? AND action=? AND seq>? ORDER BY seq DESC LIMIT ?")?;
    let rows = stmt
        .query_map(params![role.username(), REFUSED, since, limit], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.iter().filter_map(|at| ISO8601::parse_any_ms(at)).collect())
}
pub fn unlock(db: &Connection, role: Role, by: Role, session: &str) -> Result<()> {
    audit::append(
        db,
        &Event { kind: "account", action: UNLOCKED, actor: Some(by), session, target: role.username(), ..Default::default() },
    )?;
    Ok(())
}

/// 每個帳號最近一次成功登入的時間。
pub fn last_signin(db: &Connection, role: Role) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT at FROM audit WHERE target=? AND action=? ORDER BY seq DESC LIMIT 1",
            [role.username(), SIGNED_IN],
            |r| r.get(0),
        )
        .optional()?)
}
