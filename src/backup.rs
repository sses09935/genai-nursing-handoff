//! Explicit local backup, separate from the de-identified evaluation export.
//! Restore writes to a new directory only. All SQL table and field names
//! are fixed here, never taken from an imported file.
use crate::{
    database::{self, Result},
    eval::EvaluationStore,
    json::Json,
    workflow::Workflow,
    AppError, CaseId, StoreDoc,
};
use rusqlite::{
    params_from_iter,
    types::{Value as Sql, ValueRef},
};
use serde_json::{json, Value};
use std::{fs, path::Path};
const TABLES: &[(&str, &str)] = &[
    ("state", "name,payload"),
    ("rounds", "id,case_id,started,details"),
    ("publications", "id,version,case_id,posted,record"),
    ("reads", "event_id,round,kind,at"),
    (
        "ratings",
        "batch,mode,case_id,attempt,revision,stamp,record",
    ),
    (
        "governance",
        "seq,engine,model,prompt,action,reason,stamp,actor",
    ),
    ("settings", "name,value"),
];
/// 後台自己的資料。12 月 29 日以前的備份沒有這幾張表，還原時略過。
const OFFICE: &[(&str, &str)] = &[
    ("audit", "seq,at,kind,action,actor,role,session,target,outcome,detail,hash"),
    ("accounts", "username,state,note,at,actor"),
    ("notices", "no,at,level,title,body,until,actor,closed_at,closed_by"),
    ("tickets", "no,at,actor,kind,bed,edition,engine,body,state,steps"),
    ("incidents", "no,at,actor,kind,level,bed,edition,engine,happened,body,action,state,beds,steps,cause,fix,owner,due"),
    ("reviews", "hold,run,edition,result,note,at,actor"),
];

fn bad() -> AppError {
    AppError::new(422, "BACKUP", "檔案內容、版次或欄位不符合工作站備份格式。")
}
pub fn export(dir: &Path) -> Result<Vec<u8>> {
    let mut base = database::open(dir)?;
    let tx = base.transaction()?;
    let mut doc = json!({"format":"handoff-v4.1","exportedAt":crate::ISO8601::now(),"tables":{}});
    for (table, cols) in TABLES.iter().chain(OFFICE) {
        let mut st = tx.prepare(&format!("SELECT {cols} FROM {table} ORDER BY rowid"))?;
        let mut cursor = st.query([])?;
        let mut rows = Vec::new();
        while let Some(row) = cursor.next()? {
            let mut record = Vec::new();
            for i in 0..cols.split(',').count() {
                record.push(match row.get_ref(i)? {
                    ValueRef::Text(t) | ValueRef::Blob(t) => {
                        Value::String(std::str::from_utf8(t).map_err(|_| bad())?.into())
                    }
                    ValueRef::Integer(n) => json!(n),
                    _ => return Err(bad()),
                });
            }
            rows.push(record);
        }
        doc["tables"][table] = json!(rows);
    }
    tx.commit()?;
    serde_json::to_vec_pretty(&doc).map_err(|_| bad())
}

pub fn restore(input: &Path, destination: &Path) -> Result<()> {
    if destination.exists() {
        return Err(AppError::new(
            409,
            "EXISTS",
            "請指定尚不存在的還原資料夾，舊進度會保留。",
        ));
    }
    let bytes = fs::read(input).map_err(|_| {
        AppError::new(404, "MISSING", format!("找不到或讀不到備份檔「{}」。請確認檔名和位置。", input.display()))
    })?;
    let doc: Value = serde_json::from_slice(&bytes).map_err(|_| bad())?;
    if doc["format"] != "handoff-v4.1" {
        return Err(bad());
    }
    let stage = destination.with_file_name(format!(
        ".handoff-restore-{}",
        crate::generation::round("manual").id
    ));
    fs::create_dir(&stage).map_err(|_| {
        AppError::new(422, "FOLDER", "無法建立還原資料夾。請先確認上一層資料夾已經存在，而且可以寫入。")
    })?;
    // 內容要讀得懂才算數。先在暫存位置檢查，壞掉的備份不會變成一個打不開的新資料夾。
    let result = restore_tables(&doc, &stage).and_then(|_| readable(&stage)).and_then(|_| {
        if destination.exists() {
            return Err(bad());
        }
        fs::rename(&stage, destination).map_err(|_| bad())
    });
    if result.is_err() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}
/// 還原出來的內容是不是真的讀得懂。格式對、內容卻壞掉的備份不能算可以用。
pub fn readable(dir: &Path) -> Result<()> {
    let db = database::open(dir)?;
    let intact: String = db.query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))?;
    let mut st = db.prepare("SELECT id,details FROM rounds")?;
    let rounds = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    // 欄位都有預設值，空的也讀得進來，所以要看編號和起草方式還在不在。
    if intact != "ok" || rounds.iter().any(|(id, raw)| !serde_json::from_str::<crate::clinical::Round>(raw).is_ok_and(|run| run.id == *id && !run.engine.is_empty())) {
        return Err(bad());
    }
    // 畫面遇到讀不懂的處理歷程會當成沒有，這裡要抓出來。
    let mut st = db.prepare("SELECT steps FROM tickets")?;
    let steps = st.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    // 複查結果一定對得到一份發布過的稿，對不到的話，錯稿提醒會不見。
    let orphans: i64 = db.query_row("SELECT count(*) FROM reviews r WHERE NOT EXISTS (SELECT 1 FROM publications p WHERE p.id=r.run AND CAST(p.version AS TEXT)=r.edition)", [], |r| r.get(0))?;
    // 外層的編號、版次、床位和發布時間要和封存內容一致，畫面用的是裡面那一份。
    let mut st = db.prepare("SELECT id,version,case_id,posted,record FROM publications")?;
    let papers = st
        .query_map([], |r| {
            let outer = (r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?);
            let inner = serde_json::from_str::<database::Publication>(&r.get::<_, String>(4)?);
            Ok(inner.is_ok_and(|p| outer == (p.run.id, p.version as i64, p.case_id, p.at)))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // 稽核紀錄說登錄過的回報、公告和事故，都要找得到那一筆。
    let mut lost = 0;
    for (action, name, table) in [("回報問題", "回報 ", "tickets"), ("發布公告", "公告 ", "notices"), ("登錄事故", "事故 ", "incidents")] {
        let sql = format!("SELECT count(*) FROM audit a WHERE a.action=?1 AND a.outcome='ok' AND NOT EXISTS (SELECT 1 FROM {table} t WHERE ?2||t.no=a.target)");
        lost += db.query_row(&sql, [action, name], |r| r.get::<_, i64>(0))?;
    }
    if orphans != 0
        || lost != 0
        || !crate::office::reviews::intact(&db)?
        || papers.contains(&false)
        || !crate::safety::intact(&db)
        || steps.iter().any(|raw| serde_json::from_str::<Vec<crate::office::tickets::Step>>(raw).is_err())
    {
        return Err(bad());
    }
    crate::office::notices::list(&db)?;
    crate::office::tickets::list(&db)?;
    crate::office::incidents::list(&db).map_err(|_| bad())?;
    crate::office::reviews::findings(&db)?;
    Ok(())
}
fn restore_tables(doc: &Value, dir: &Path) -> Result<()> {
    database::setup(dir)?;
    // 早期備份沒有後台，之後才加事故登錄。其他組合代表缺表，不能讓停用的帳號恢復登入。
    let missing = OFFICE.iter().filter(|(name, _)| doc["tables"].get(name).is_none()).count();
    let before_incidents = missing == 1 && doc["tables"].get("incidents").is_none();
    if missing != 0 && missing != OFFICE.len() && !before_incidents {
        return Err(bad());
    }
    let mut db = database::open(dir)?;
    let tx = db.transaction()?;
    for (table, cols) in TABLES.iter().chain(OFFICE) {
        let rows = match doc["tables"][table].as_array() {
            Some(rows) => rows,
            None if doc["tables"].get(table).is_none() && OFFICE.iter().any(|(name, _)| name == table) => continue,
            None => return Err(bad()),
        };
        let names = cols.split(',').collect::<Vec<_>>();
        let placeholders = vec!["?"; names.len()].join(",");
        let mut st = tx.prepare(&format!(
            "INSERT INTO {table}({cols}) VALUES({placeholders})"
        ))?;
        for row in rows {
            let items = row
                .as_array()
                .filter(|a| a.len() == names.len())
                .ok_or_else(bad)?;
            let mut vals = Vec::new();
            for (v, col) in items.iter().zip(&names) {
                vals.push(match *col {
                    "payload" | "record" if *table != "publications" => {
                        Sql::Blob(v.as_str().ok_or_else(bad)?.as_bytes().to_vec())
                    }
                    // 停版追查是治理紀錄的編號，平常抽查是 -1。
                    "hold" => Sql::Integer(v.as_i64().filter(|n| *n >= -1).ok_or_else(bad)?),
                    "attempt" | "revision" | "seq" | "version" | "no" => {
                        Sql::Integer(v.as_i64().filter(|n| *n > 0).ok_or_else(bad)?)
                    }
                    _ => Sql::Text(v.as_str().ok_or_else(bad)?.to_string()),
                });
            }
            st.execute(params_from_iter(vals))?;
        }
    }
    tx.commit()?;
    let raw = database::snapshot(dir, "station")?.ok_or_else(bad)?;
    let state = StoreDoc::from_json(&Json::parse(&raw)?).ok_or_else(bad)?;
    if state.format != 2
        || !CaseId::ALL.iter().all(|&id| {
            state.revisions[id.idx()].is_some_and(|r| r >= 0)
                && state.cases[id.idx()]
                    .as_ref()
                    .is_some_and(|c| Workflow::valid_stored_case(id, c))
        })
    {
        return Err(bad());
    }
    // Old backups without an undo entry remain valid. A present entry must
    // correspond to the exact restored revisions before promoting the stage.
    database::recovery::validate_backup(dir, &state).map_err(|_| bad())?;
    let mut ev = EvaluationStore::new(dir, Workflow::fixtures().cases[3..].to_vec());
    ev.ensure_loaded()?;
    for b in crate::assessment::Batch::list(dir)? {
        ev.batch_view(&b)?;
    }
    database::publications(dir, None)?;
    let db = database::open(dir)?;
    // 目前發布中的稿一定有一份封存。少了的話，停版追查會以為沒有受影響的稿。
    for id in CaseId::ALL {
        let Some(case) = state.cases[id.idx()].as_ref().filter(|c| c.phase.is_published() && !c.details.round.id.is_empty()) else { continue };
        let Some(v) = case.versions.last() else { continue };
        let kept: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM publications WHERE id=? AND version=? AND case_id=? AND posted=?)",
            rusqlite::params![case.details.round.id, v.number as i64, id.as_str(), v.at.as_str()],
            |r| r.get(0),
        )?;
        if !kept {
            return Err(bad());
        }
    }
    if before_incidents && db.query_row("SELECT EXISTS(SELECT 1 FROM audit WHERE action='登錄事故' AND outcome='ok')", [], |r| r.get::<_, bool>(0))? {
        return Err(bad());
    }
    if missing == OFFICE.len() {
        // 舊備份沒有稽核紀錄，把床位歷程抄進來，之前發布和撤回過的才查得到。
        let cases = state.cases.map(|c| c.expect("13 床都核對過"));
        crate::office::audit::backfill(&db, &cases)?;
    }
    // 稽核紀錄要整串對得起來才算還原成功。
    if crate::office::audit::verify(&db)?.broken.is_some() {
        return Err(bad());
    }
    Ok(())
}
