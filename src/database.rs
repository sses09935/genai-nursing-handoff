//! SQLite is the sole live store. Previous JSON files are read once and
//! left intact. A workflow transition and its measurement commit together.
use crate::{
    clinical::Round,
    AppError, CaseId, CaseState, TimerLogic, ISO8601,
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub(crate) mod recovery;

pub const DB_NAME: &str = "handoff-v4.sqlite3";
pub type Result<T> = std::result::Result<T, AppError>;
impl From<rusqlite::Error> for AppError {
    fn from(e: rusqlite::Error) -> Self {
        eprintln!("SQLite: {e}");
        AppError::new(
            500,
            "STORE",
            "本機資料庫未完成讀寫。請保留現有內容，檢查磁碟空間及資料夾權限後重試。",
        )
    }
}

pub fn open(dir: &Path) -> Result<Connection> {
    let conn = Connection::open(dir.join(DB_NAME))?;
    conn.busy_timeout(std::time::Duration::from_secs(4))?;
    conn.execute_batch(
        "PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL; PRAGMA trusted_schema=OFF;",
    )?;
    Ok(conn)
}

pub fn setup(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)
        .map_err(|_| AppError::new(500, "IO_ERROR", "無法建立本機資料目錄"))?;
    let mut conn = open(dir)?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > 1 {
        return Err(AppError::new(
            500,
            "STORE_VERSION",
            "資料庫來自較新版本，請使用對應工作站開啟。",
        ));
    }
    conn.execute_batch("BEGIN IMMEDIATE;
        CREATE TABLE IF NOT EXISTS state(name TEXT PRIMARY KEY,payload BLOB NOT NULL);
        CREATE TABLE IF NOT EXISTS rounds(id TEXT PRIMARY KEY,case_id TEXT NOT NULL,started TEXT NOT NULL,details TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS publications(id TEXT NOT NULL,version INTEGER NOT NULL,case_id TEXT NOT NULL,posted TEXT NOT NULL,record TEXT NOT NULL,PRIMARY KEY(id,version));
        CREATE TABLE IF NOT EXISTS reads(event_id TEXT PRIMARY KEY,round TEXT NOT NULL,kind TEXT NOT NULL,at TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS ratings(batch TEXT NOT NULL,mode TEXT NOT NULL,case_id TEXT NOT NULL,attempt INTEGER NOT NULL,revision INTEGER NOT NULL,stamp TEXT NOT NULL,record BLOB NOT NULL,PRIMARY KEY(batch,mode,case_id,attempt,revision));
        CREATE TABLE IF NOT EXISTS governance(seq INTEGER PRIMARY KEY,engine TEXT NOT NULL,model TEXT NOT NULL,prompt TEXT NOT NULL,action TEXT NOT NULL,reason TEXT NOT NULL,stamp TEXT NOT NULL,actor TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS version_history ON governance(engine,model,prompt,seq);
        CREATE TABLE IF NOT EXISTS settings(name TEXT PRIMARY KEY,value TEXT NOT NULL);
        PRAGMA user_version=1; COMMIT;")?;
    crate::office::setup(&conn)?;
    // Earlier releases could pause a placeholder name while leaving the
    // deployed model active. Preserve that row and carry the hold forward.
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    crate::governance::recover_unbound_holds(&tx)?;
    tx.commit()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join(DB_NAME), std::fs::Permissions::from_mode(0o600))
            .map_err(|_| AppError::new(500, "IO_ERROR", "無法設定資料庫權限"))?;
    }
    Ok(())
}

pub fn snapshot(dir: &Path, name: &str) -> Result<Option<Vec<u8>>> {
    Ok(open(dir)?
        .query_row("SELECT payload FROM state WHERE name=?1", [name], |r| {
            r.get(0)
        })
        .optional()?)
}
pub fn save(tx: &Transaction<'_>, name: &str, data: &[u8]) -> Result<()> {
    tx.execute("INSERT INTO state(name,payload) VALUES (?1,?2) ON CONFLICT(name) DO UPDATE SET payload=excluded.payload",params![name,data])?;
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Publication {
    pub case_id: String,
    pub run: Round,
    pub version: usize,
    pub cutoff: String,
    pub source_version: String,
    pub confirmed: String,
    pub at: String,
    pub started_ms: Option<i64>,
    pub ended_ms: Option<i64>,
    pub human_ms: Option<i64>,
    pub elapsed_ms: Option<i64>,
    pub review_ms: Option<i64>,
    pub changed: Vec<String>,
    pub used: Vec<String>,
    pub viewed: i64,
    pub returned: i64,
    /// 發布後由交班者撤回。
    #[serde(default)]
    pub recalled: bool,
    /// 這一輪計時曾因工作站關閉而中斷。
    #[serde(default)]
    pub gap: bool,
}
impl Publication {
    pub fn from_case(case_id: CaseId, c: &CaseState) -> Option<Self> {
        let v = c.versions.last()?;
        let run = &c.details.round;
        if run.id.is_empty() || !c.phase.is_published() {
            return None;
        }
        let changed = if run.initial.is_empty() {
            Vec::new()
        } else {
            crate::clinical::edited_fields(&run.initial, &v.text)
                .into_iter()
                .map(str::to_owned)
                .collect()
        };
        let sources = v
            .sources
            .iter()
            .map(|s| format!("{}@{}", s.id, s.version))
            .collect::<Vec<_>>()
            .join(",");
        let mut review_ms = None;
        if let (Some(t), Some(base)) = (v.timing, run.review_base_ms) {
            if v.number == 1 && base <= t.active_ms {
                review_ms = Some(t.active_ms - base);
            }
        }
        Some(Self {
            case_id: case_id.as_str().into(),
            run: run.clone(),
            version: v.number,
            cutoff: v.cutoff.to_string(),
            source_version: sources,
            confirmed: v.text.clone(),
            at: v.at.to_string(),
            started_ms: v.timing.map(|t| t.started_at),
            ended_ms: v.timing.map(|t| t.ended_at),
            human_ms: v.timing.map(|t| t.active_ms),
            elapsed_ms: v.timing.map(|t| t.elapsed_ms),
            review_ms,
            changed,
            used: crate::clinical::cited_ids(&v.text, &v.sources)
                .iter()
                .map(|i| i.to_string())
                .collect(),
            viewed: 0,
            returned: 0,
            recalled: false,
            gap: c.details.timer_gap,
        })
    }
}

pub(crate) const FILL_HELD: &str = "固定範本已停用。這份稿是用「帶入本床原文」整理的，內容還沒有改過，不能直接發布。請逐欄對照來源改寫後再發布。";
pub(crate) fn store_cases(
    dir: &Path,
    bytes: &[u8],
    cases: &[CaseState; 13],
    changed: &[CaseId],
    previous: Option<&(bool, [CaseState; 13], [i64; 13])>,
    expected: Option<&[u8]>,
    action: recovery::Change<'_>,
    session: &str,
) -> Result<()> {
    let mut db = open(dir)?;
    let tx = db.transaction()?;
    // The engine mutex protects one process only. A second station opened on
    // this directory must not write over a newer clear, restore, or draft.
    let written = match expected {
        Some(last) => tx.execute(
            "UPDATE state SET payload=?1 WHERE name='station' AND payload=?2",
            params![bytes, last],
        )?,
        None => tx.execute(
            "INSERT OR IGNORE INTO state(name,payload) VALUES('station',?1)",
            [bytes],
        )?,
    };
    if written != 1 {
        return Err(AppError::new(
            409,
            "STORE_CHANGED",
            "其他工作站已更新本機資料。請保留輸入並重新啟動，以讀取最新進度。",
        ));
    }
    let workflow = matches!(action, recovery::Change::Workflow);
    recovery::update(&tx, changed, action)?;
    for &id in changed {
        let c = &cases[id.idx()];
        // 和進度寫在同一筆交易，床位有動，稽核紀錄就一定有。
        crate::office::audit::mirror(&tx, id.as_str(), previous.map(|(_, before, _)| &before[id.idx()]), c, session, workflow)?;
        if let Some((_, before, revs)) = previous {
            // Recheck while holding SQLite's write lock. A pause committed
            // after the first engine check cannot race with a new draft or
            // publication. Never prevent reading or tracking prior material.
            let prior = &before[id.idx()];
            let run = &c.details.round;
            if workflow
                && !c.manual
                && !run.id.is_empty()
                && (prior.details.round.id != run.id || prior.versions.len() < c.versions.len())
            {
                check_gate(&tx, run)?;
            }
            // 複查判定有錯、還沒撤回的稿，不能再承接或結案。開著的舊頁面看不到提醒，所以在寫入時擋。
            let done = |c: &CaseState| c.tasks.iter().filter(|t| t.done).count();
            let relied = prior.phase == crate::Phase::Receive && matches!(c.phase, crate::Phase::Tasks | crate::Phase::Done) || done(c) > done(prior);
            if workflow && relied && crate::office::reviews::flagged(&tx, prior)? {
                return Err(AppError::new(409, "WRONG_VERSION", "教學管理者複查發現這一版交班稿有錯，還沒有撤回，所以先不能承接或結案。請聯絡交班護理師和當班主管，等更正後的新版發布再繼續。"));
            }
            // 帶入的原文和 C 是同一套規則。拿到寫入權以後再看一次有沒有停用，和上面同樣道理。
            if workflow && c.manual && prior.versions.len() < c.versions.len() {
                let whole = c.versions.last().is_some_and(|v| crate::render::untouched_fill(id, prior, &v.text));
                if whole && !matches!(run.engine.as_str(), "" | "manual") && run.took_source() != Some(false) && status(&tx, "template", crate::generation::TEMPLATE, crate::generation::RULES)?.1 != "active" {
                    return Err(AppError::new(409, "SUSPENDED", FILL_HELD));
                }
            }
            if c.events
                .last()
                .is_some_and(|ev| ev.label == "從相同來源開始下一輪評估")
                && before[id.idx()].phase == crate::Phase::Done
            {
                let snapshot =
                    crate::engine::ServerEngine::view(&before[id.idx()], crate::Role::Admin, None);
                save_setting(
                    &tx,
                    &format!("session-{}-{}", id.as_str(), revs[id.idx()]),
                    std::str::from_utf8(&snapshot).unwrap(),
                )?;
            }
        }
        let run = &c.details.round;
        if run.id.is_empty() {
            continue;
        }
        // 撤回記在封存稿本身，重置或開始下一輪後仍分得出來。
        // 還原清除前進度也會讓撤回次數變多，但那是舊事，不能再撤一次目前的版本。
        let undone = |c: &CaseState| c.events.as_slice().iter().filter(|ev| ev.label == crate::RECALLED).count();
        if workflow && previous.is_some_and(|(_, before, _)| undone(c) > undone(&before[id.idx()])) {
            tx.execute(
                "UPDATE publications SET record=json_set(record,'$.recalled',json('true')) WHERE id=?1 AND version=?2",
                params![run.id, c.versions.len() as i64],
            )?;
        }
        tx.execute(
            "INSERT OR IGNORE INTO rounds(id,case_id,started,details) VALUES(?,?,?,?)",
            params![
                run.id,
                id.as_str(),
                run.started,
                serde_json::to_string(run).unwrap()
            ],
        )?;
        if let Some(mut p) = Publication::from_case(id, c) {
            (p.viewed,p.returned)=tx.query_row("SELECT count(*) FILTER (WHERE kind='open'),count(*) FILTER (WHERE kind='return') FROM reads WHERE round=?",
                    [&run.id],|r|Ok((r.get(0)?,r.get(1)?)))?;
            tx.execute("INSERT OR IGNORE INTO publications(id,version,case_id,posted,record) VALUES(?,?,?,?,?)",
                params![run.id,p.version as i64,p.case_id,p.at,serde_json::to_string(&p).unwrap()])?;
        }
    }
    crate::office::audit::settle(&tx)?;
    tx.commit()?;
    Ok(())
}

pub fn publications(dir: &Path, case: Option<&str>) -> Result<Vec<Publication>> {
    let db = open(dir)?;
    let mut q=db.prepare("SELECT record FROM publications WHERE (?1 IS NULL OR case_id=?1) ORDER BY posted DESC,rowid DESC")?;
    let rows = q.query_map([case], |r| r.get::<_, String>(0))?;
    let mut out = vec![];
    for row in rows {
        out.push(
            serde_json::from_str(&row?)
                .map_err(|_| AppError::new(500, "RECORD", "封存稿讀取失敗。"))?,
        )
    }
    Ok(out)
}

/// 每一次起草的紀錄，包含沒有發布的。新的在前。
pub fn rounds(dir: &Path) -> Result<Vec<(String, Round)>> {
    let db = open(dir)?;
    let mut q = db.prepare("SELECT case_id,details FROM rounds ORDER BY started DESC,rowid DESC")?;
    let rows = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = Vec::new();
    for row in rows {
        let (case, raw) = row?;
        if let Ok(run) = serde_json::from_str(&raw) {
            out.push((case, run));
        }
    }
    Ok(out)
}

pub fn record_read(dir: &Path, id: &str, kind: &str, event: &str) -> Result<()> {
    if id.is_empty()
        || !matches!(kind, "open" | "return")
        || event.len() > 90
        || event.len() < 6
        || !event
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        return Err(AppError::new(400, "READ", "查閱事件格式不符。"));
    }
    open(dir)?.execute(
        "INSERT OR IGNORE INTO reads(event_id,round,kind,at) VALUES(?,?,?,?)",
        params![event, id, kind, ISO8601::now()],
    )?;
    Ok(())
}

pub fn review_start(state: &mut CaseState) {
    let now = ISO8601::now_ms();
    state.details.round.review_start = now;
    state.details.round.review_base_ms = state.handoff_timer.map(|r| TimerLogic::totals(r, now).0);
}

pub fn status(db: &Connection, engine: &str, model: &str, prompt: &str) -> Result<(i64, String)> {
    // Retired and calibration configurations never authorize new publication.
    // Restoring history must not grant permission to use an old model.
    if engine == "model"
        && (model != crate::generation::MODEL || prompt != crate::generation::PROMPT)
    {
        return Ok((0, "paused".into()));
    }
    if engine == "template"
        && (model != crate::generation::TEMPLATE || prompt != crate::generation::RULES)
    {
        return Ok((0, "paused".into()));
    }
    let latest = |version: &str| {
        db.query_row("SELECT seq,action FROM governance WHERE engine=? AND model=? AND prompt=? ORDER BY seq DESC LIMIT 1",
            params![engine,model,version], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).optional()
    };
    if let Some(current) = latest(prompt)? {
        return Ok(current);
    }
    // Upgrading a prompt must not clear a previous pause or carry a preliminary
    // test forward as approval. Query only and keep the old ledger intact.
    if engine == "model" && prompt == crate::generation::PROMPT {
        if let Some((seq, state)) = latest(crate::generation::PREVIOUS_PROMPT)? {
            if state != "active" {
                return Ok((seq, "paused".into()));
            }
        }
    }
    Ok((0, "active".into()))
}
pub fn allowed(dir: &Path, run: &Round) -> Result<()> {
    if run.engine == "manual" {
        return Ok(());
    }
    check_gate(&open(dir)?, run)
}
fn check_gate(conn: &Connection, run: &Round) -> Result<()> {
    if run.engine != "manual" && status(conn, &run.engine, &run.model, &run.prompt)?.1 != "active" {
        return Err(AppError::new(
            409,
            "SUSPENDED",
            "此起草版本已停用。請改用人工交班，或由管理者完成驗收與恢復簽認。",
        ));
    }
    Ok(())
}
pub fn governance_event(
    db: &Connection,
    engine: &str,
    model: &str,
    prompt: &str,
    action: &str,
    reason: &str,
    actor: &str,
) -> Result<()> {
    db.execute("INSERT INTO governance(engine,model,prompt,action,reason,stamp,actor) VALUES(?,?,?,?,?,?,?)",
        params![engine,model,prompt,action,reason,ISO8601::now(),actor])?;
    Ok(())
}

pub fn setting(db: &Connection, name: &str) -> Result<Option<String>> {
    Ok(db
        .query_row("SELECT value FROM settings WHERE name=?", [name], |r| {
            r.get(0)
        })
        .optional()?)
}
pub fn save_setting(db: &Connection, name: &str, value: &str) -> Result<()> {
    db.execute("INSERT INTO settings(name,value) VALUES(?,?) ON CONFLICT(name) DO UPDATE SET value=excluded.value",params![name,value])?;
    Ok(())
}

pub fn installation_id(site: &Path, data: &Path) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for p in [site, data] {
        let canonical = p.canonicalize().unwrap_or_else(|_| p.into());
        hash.update(canonical.as_os_str().as_encoded_bytes());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}
