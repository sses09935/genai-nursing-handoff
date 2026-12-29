//! The undo payload never leaves the local station except in a full backup.
//! A pending all-bed operation is one indivisible group. The first later
//! change to any of its beds expires that entire group, never just one row.
use super::{open, Result};
use crate::{
    engine::ServerEngine, json::Json, workflow::Workflow, AppError, CaseId, CaseState, Role,
    StoreDoc, TimerLogic, ISO8601,
};
use rusqlite::{params, Connection, Transaction};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
const PREFIX: &str = "reset-undo-v1/";
const LOG: &str = "reset-log-v1/";
const ALL: &str = "all";

pub(crate) fn stale() -> AppError {
    AppError::new(
        409,
        "STALE_RESET",
        "清除後已有其他操作，或這次進度已還原。已保留目前進度，請重新檢視。",
    )
}

fn invalid() -> AppError {
    AppError::new(
        422,
        "RESET_DATA",
        "還原點和床位資料不符，未變更進度。請檢查本機備份。",
    )
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Previous {
    id: String,
    revision_after: i64,
    hash_after: String,
    state_before: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Point {
    pub token: String,
    pub mode: String,
    pub scope: String,
    pub cleared_ms: i64,
    rows: Vec<Previous>,
}

fn hash_case(case: &CaseState) -> String {
    format!(
        "{:x}",
        Sha256::digest(ServerEngine::view(case, Role::Admin, None))
    )
}

fn hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Point {
    pub(crate) fn capture(
        token: String,
        mode: &str,
        next: &[(CaseId, CaseState)],
        revisions: &[i64; 13],
        current: &[Vec<u8>; 13],
    ) -> Result<Self> {
        let mut rows = Vec::with_capacity(next.len());
        for (id, after) in next {
            let idx = id.idx();
            rows.push(Previous {
                id: id.as_str().into(),
                revision_after: revisions[idx].checked_add(1).ok_or_else(invalid)?,
                hash_after: hash_case(after),
                state_before: String::from_utf8(current[idx].clone()).map_err(|_| invalid())?,
            });
        }
        let scope = match rows.as_slice() {
            [row] => row.id.clone(),
            _ => ALL.to_string(),
        };
        let point = Self {
            token,
            mode: mode.into(),
            scope,
            cleared_ms: ISO8601::now_ms(),
            rows,
        };
        point.validate()?;
        Ok(point)
    }

    fn validate(&self) -> Result<()> {
        if !hex(&self.token, 32)
            || !matches!(self.mode.as_str(), "timer-only" | "handoff-and-timer")
            || !(0..=253_402_271_999_999).contains(&self.cleared_ms)
        {
            return Err(invalid());
        }
        let ids = self.ids()?;
        if ids.len() != self.rows.len() {
            return Err(invalid());
        }
        for (id, row) in ids.iter().zip(&self.rows) {
            if id.as_str() != row.id
                || row.revision_after < 1
                || row.revision_after == i64::MAX
                || !hex(&row.hash_after, 64)
            {
                return Err(invalid());
            }
            row.prior(*id)?;
        }
        Ok(())
    }

    pub(crate) fn ids(&self) -> Result<Vec<CaseId>> {
        if self.scope == ALL {
            Ok(CaseId::ALL.to_vec())
        } else {
            Ok(vec![CaseId::parse(&self.scope).ok_or_else(invalid)?])
        }
    }

    pub(crate) fn confirmation(&self) -> &str {
        if self.scope == ALL {
            "還原全部13床"
        } else {
            &self.scope
        }
    }

    fn key(&self) -> String {
        format!("{PREFIX}{}", self.scope)
    }
    fn encode(&self) -> Result<String> {
        let data = serde_json::to_string(self).map_err(|_| invalid())?;
        Ok(format!("{:x}:{data}", Sha256::digest(data.as_bytes())))
    }
    fn decode(key: &str, text: &str) -> Result<Self> {
        let (hash, data) = text.split_once(':').ok_or_else(invalid)?;
        if hash != format!("{:x}", Sha256::digest(data.as_bytes())) {
            return Err(invalid());
        }
        let p: Self = serde_json::from_str(data).map_err(|_| invalid())?;
        p.validate()?;
        if p.key() != key {
            return Err(invalid());
        }
        Ok(p)
    }

    pub(crate) fn matches(&self, cases: &[CaseState; 13], revisions: &[i64; 13]) -> bool {
        self.rows.iter().all(|row| {
            CaseId::parse(&row.id).is_some_and(|id| {
                let idx = id.idx();
                revisions[idx] == row.revision_after && hash_case(&cases[idx]) == row.hash_after
            })
        })
    }

    pub(crate) fn restore_cases(&self, now: i64) -> Result<Vec<(CaseId, CaseState)>> {
        let mut selected = Vec::with_capacity(self.rows.len());
        for row in &self.rows {
            let id = CaseId::parse(&row.id).ok_or_else(invalid)?;
            let mut prior = row.prior(id)?;
            if let Some(t) = prior.handoff_timer {
                // Retain measured work and elapsed time as of clearing. The
                // interval without a live round must not become work time.
                let (active, elapsed) = TimerLogic::totals(t, self.cleared_ms);
                let offset = now
                    .checked_sub(elapsed)
                    .filter(|&x| x >= 0)
                    .ok_or_else(invalid)?;
                prior.handoff_timer = Some(crate::HandoffTimerState {
                    started_at: offset,
                    segment_at: None,
                    active_ms: active,
                });
            }
            selected.push((id, prior));
        }
        Ok(selected)
    }
}

impl Previous {
    fn prior(&self, id: CaseId) -> Result<CaseState> {
        let j = Json::parse(self.state_before.as_bytes()).map_err(|_| invalid())?;
        let c = CaseState::from_json(&j).ok_or_else(invalid)?;
        if c.handoff_timer
            .is_some_and(|t| t.started_at.checked_add(t.active_ms).is_none())
            || !Workflow::valid_stored_case(id, &c)
        {
            return Err(invalid());
        }
        Ok(c)
    }
}

pub(crate) enum Change<'a> {
    Workflow,
    Clear(&'a Point),
    Restore(&'a Point),
}

// All operations below are called inside the same transaction as the station CAS.
pub(crate) fn update(tx: &Transaction<'_>, changed: &[CaseId], action: Change<'_>) -> Result<()> {
    if changed.is_empty() {
        return Ok(());
    }
    let (point, kind) = match action {
        Change::Restore(point) => {
            let count = tx.execute(
                "DELETE FROM settings WHERE name=?1 AND value=?2",
                params![point.key(), point.encode()?],
            )?;
            if count != 1 {
                return Err(stale());
            }
            (point, "restore")
        }
        _ => {
            // Invalidate every overlapping checkpoint, leaving other beds alone.
            let mut remove = tx.prepare_cached("DELETE FROM settings WHERE name=?1")?;
            remove.execute([format!("{PREFIX}{ALL}")])?;
            for id in changed {
                remove.execute([format!("{PREFIX}{}", id.as_str())])?;
            }
            let Change::Clear(point) = action else {
                return Ok(());
            };
            tx.execute(
                "INSERT INTO settings(name,value) VALUES(?1,?2)",
                params![point.key(), point.encode()?],
            )?;
            (point, "clear")
        }
    };
    // Only metadata is retained after expiry. Nothing is copied into ratings
    // or the de-identified export.
    let record = serde_json::json!({
        "actor":"admin","action":kind,"mode":point.mode,"scope":point.scope,
        "at":ISO8601::now(),"clearedAt":ISO8601::format_ms(point.cleared_ms)
    });
    tx.execute(
        "INSERT INTO settings(name,value) VALUES(?1,?2)",
        params![format!("{LOG}{}/{kind}", point.token), record.to_string()],
    )?;
    Ok(())
}

fn load(db: &Connection) -> Result<Vec<Point>> {
    let mut stmt = db.prepare(
        "SELECT name,value FROM settings WHERE name GLOB ?1 ORDER BY rowid DESC LIMIT 14",
    )?;
    let mut rows = stmt.query([format!("{PREFIX}*")])?;
    let mut points = Vec::new();
    let mut seen = [false; 13];
    while let Some(row) = rows.next()? {
        let p = Point::decode(&row.get::<_, String>(0)?, &row.get::<_, String>(1)?)?;
        for id in p.ids()? {
            if std::mem::replace(&mut seen[id.idx()], true) {
                return Err(invalid());
            }
        }
        points.push(p);
    }
    Ok(points)
}
pub(crate) fn points(dir: &Path) -> Result<Vec<Point>> {
    load(&open(dir)?)
}

pub(crate) fn validate_backup(dir: &Path, doc: &StoreDoc) -> Result<()> {
    for p in points(dir)? {
        for row in &p.rows {
            let idx = CaseId::parse(&row.id).ok_or_else(invalid)?.idx();
            let c = doc.cases[idx].as_ref().ok_or_else(invalid)?;
            if doc.revisions[idx] != Some(row.revision_after) || hash_case(c) != row.hash_after {
                return Err(invalid());
            }
        }
    }
    Ok(())
}
