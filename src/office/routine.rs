//! 定期檢查。每件工作多久做一次、上次什麼時候做、下次什麼時候到期。
//! 做過的紀錄都在稽核紀錄，這裡只是把最近一次找出來，不另外存一份。
use super::audit::{self, Event};
use crate::{clinical::invalid, database::Result, Role, ISO8601};
use rusqlite::{Connection, OptionalExtension};

const DAY: i64 = 86_400_000;

pub struct Job {
    pub key: &'static str,
    pub name: &'static str,
    pub days: i64,
    pub what: &'static str,
    pub href: &'static str,
    pub act: &'static str,
    /// 做完會自動留下的稽核動作。空的代表要自己登錄。
    pub done_by: &'static str,
}
/// 週期是教學用的建議值，正式使用時由機構訂定。
pub const JOBS: [Job; 6] = [
    Job { key: "audit", name: "檢視稽核紀錄", days: 30, what: "看登入失敗、擋下的發布、停用和匯出有沒有不尋常的地方", href: "/admin/audit", act: "去看紀錄", done_by: "" },
    Job { key: "accounts", name: "清查帳號與權限", days: 180, what: "確認每個帳號還有人負責，角色和實際工作相符", href: "/admin/accounts", act: "去看帳號", done_by: "" },
    Job { key: "restore", name: "試還原備份", days: 30, what: "挑一份備份試還原，確認真的打得開", href: "/admin/data#backups", act: "去試還原", done_by: "試還原備份" },
    Job { key: "downtime", name: "更新停機交班包", days: 1, what: "系統打不開時要用的檔案，內容要跟得上目前進度", href: "/admin/data#downtime", act: "去下載", done_by: "下載停機交班包" },
    Job { key: "drill", name: "停機演練", days: 180, what: "實際改用紙本交班一次，再練習補登和對帳", href: "/admin/safety/drill", act: "去演練", done_by: "" },
    Job { key: "model", name: "重測模型與規則", days: 90, what: "用固定題和沒看過的新題各測一次，換模型或提示時要提前做", href: "/admin/safety/checks", act: "去看結果", done_by: "" },
];
const DONE: &str = "完成定期檢查";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub at_ms: Option<i64>,
    pub note: String,
    pub actor: String,
}
impl Status {
    pub fn due_ms(&self, job: &Job) -> Option<i64> {
        self.at_ms.map(|at| at + job.days * DAY)
    }
    /// 還沒做過，或已經過期。
    pub fn late(&self, job: &Job, now: i64) -> bool {
        self.due_ms(job).is_none_or(|due| now > due)
    }
}
pub fn status(db: &Connection, job: &Job) -> Result<Status> {
    let row = db
        .query_row(
            "SELECT at,detail,actor FROM audit WHERE outcome='ok' AND (action=?1 AND target=?2 OR ?3<>'' AND action=?3) ORDER BY seq DESC LIMIT 1",
            [DONE, job.name, job.done_by],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
        )
        .optional()?;
    Ok(row.map_or(Status { at_ms: None, note: String::new(), actor: String::new() }, |(at, note, actor)| Status {
        at_ms: ISO8601::parse_any_ms(&at),
        note,
        actor,
    }))
}
pub fn all(db: &Connection) -> Result<Vec<(&'static Job, Status)>> {
    JOBS.iter().map(|job| Ok((job, status(db, job)?))).collect()
}

/// 自己登錄做完了。做了什麼、有沒有發現問題都要寫。
pub fn complete(db: &Connection, key: &str, note: &str, by: Role, session: &str) -> Result<&'static str> {
    let job = JOBS.iter().find(|j| j.key == key && j.done_by.is_empty()).ok_or_else(|| invalid("這項工作做完會自動登錄，不必自己填。"))?;
    let note = super::text(note, "檢查結果", 4, 300)?;
    audit::append(db, &Event { kind: "system", action: DONE, actor: Some(by), session, target: job.name, detail: &note, ..Default::default() })?;
    Ok(job.name)
}
