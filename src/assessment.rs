use crate::{
    database::{self, Result},
    engine::url_encode,
    eval::{EvalEntry, EvalRecord, Evaluation, EvaluationStore},
    generation,
    json::{Json, JsonWriter},
    AppError, ISO8601,
};
use rusqlite::{params, Connection};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Batch {
    pub name: String,
    pub mode: String,
    pub attempt: i64,
}

impl Batch {
    pub fn new(name: &str, mode: &str, attempt: &str) -> Result<Self> {
        let name = match name.trim() {
            "" => "第1批",
            v => v,
        };
        let mode = match mode {
            "" => "model",
            v => v,
        };
        let attempt = if attempt.is_empty() {
            1
        } else {
            attempt.parse().unwrap_or(0)
        };
        if name.chars().count() > 36
            || !name
                .chars()
                .all(|v| v.is_alphanumeric() || matches!(v, '-' | '_'))
            || !matches!(mode, "template" | "model")
            || !(1..=9999).contains(&attempt)
        {
            return Err(AppError::new(
                400,
                "BATCH",
                "批次限 36 個中英數字、連字號或底線，輪次須為 1 至 9999。",
            ));
        }
        Ok(Self {
            name: name.into(),
            mode: mode.into(),
            attempt,
        })
    }
    pub fn params(&self) -> String {
        format!(
            "batch={}&scope={}&attempt={}",
            url_encode(&self.name),
            self.mode,
            self.attempt
        )
    }
    pub fn label(&self) -> &'static str {
        if self.mode == "model" {
            "B · 本機模型"
        } else {
            "C · 固定範本"
        }
    }
    pub fn opposite(&self) -> Self {
        Self {
            mode: if self.mode == "model" {
                "template"
            } else {
                "model"
            }
            .into(),
            ..self.clone()
        }
    }
    pub fn list(dir: &Path) -> Result<Vec<Self>> {
        let conn = database::open(dir)?;
        let mut st=conn.prepare("SELECT batch,mode,attempt FROM ratings GROUP BY batch,mode,attempt ORDER BY MAX(rowid) DESC")?;
        let rows = st.query_map([], |r| {
            Ok(Self {
                name: r.get(0)?,
                mode: r.get(1)?,
                attempt: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

/// Never infer the original execution from a bed number, a similar draft or
/// a user-supplied version alone. The station fills this reference on import.
fn linked_publication(
    conn: &Connection,
    case: &str,
    mode: &str,
    record: &EvalRecord,
) -> Result<Option<database::Publication>> {
    use rusqlite::OptionalExtension;
    let mut parts = record.b.segments.split(" · ");
    let (Some(run), Some(version)) = (
        parts.next().and_then(|s| s.strip_prefix("封存 ")),
        parts
            .next()
            .and_then(|s| s.strip_prefix('v'))
            .and_then(|s| s.parse::<usize>().ok()),
    ) else {
        return Ok(None);
    };
    if run.len() != 32
        || !run.bytes().all(|c| c.is_ascii_hexdigit())
        || version == 0
        || version > i64::MAX as usize
    {
        return Ok(None);
    }
    let Some(raw) = conn
        .query_row(
            "SELECT record FROM publications WHERE id=? AND version=? AND case_id=?",
            params![run, version as i64, case],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    else {
        return Ok(None);
    };
    // An unreadable or mismatched archive must not prevent an incident being reported.
    let Ok(p) = serde_json::from_str::<database::Publication>(&raw) else {
        return Ok(None);
    };
    let matched = p.run.id == run
        && p.version == version
        && p.case_id == case
        && p.run.engine == mode
        && p.source_version == record.source_version
        && p.cutoff == record.cutoff
        && p.run.initial == record.initial.text
        && p.confirmed == record.confirmed.text;
    Ok(matched.then_some(p))
}

pub fn save_rating(
    conn: &Connection,
    batch: &Batch,
    case_id: &str,
    entry: &EvalEntry,
) -> Result<()> {
    let record = &entry.record;
    let mut w = JsonWriter::with_capacity(4096);
    w.write_eval_record(record);
    conn.execute("INSERT INTO ratings(batch,mode,case_id,attempt,revision,stamp,record) VALUES(?,?,?,?,?,?,?)",
        params![batch.name,batch.mode,case_id,batch.attempt,entry.revision, ISO8601::now(),w.buf])?;
    let critical = !record.stop_flags.is_empty()
        || [&record.initial, &record.confirmed]
            .iter()
            .any(|doc| doc.status == "graded" && doc.grade.is_some_and(|v| v >= 2));
    if critical {
        // Never rely on a manually entered version to decide whether the live
        // mode is still usable. Preserve the rating exactly as submitted.
        let (model, prompt) = crate::governance::version(&batch.mode)?;
        let matched = linked_publication(conn, case_id, &batch.mode, record)?;
        let link = matched.as_ref().map_or_else(
            || "無唯一相符封存稿，需人工核對來源及版本".to_string(),
            |p| {
                format!(
                    "執行 {} · v{} · {} / {}",
                    p.run.id, p.version, p.run.model, p.run.prompt
                )
            },
        );
        let declared =
            if (record.model_version.trim(), record.prompt_version.trim()) == (model, prompt) {
                "登錄版本與現行版本相同"
            } else {
                "登錄版本不明或不同，先暫停此起草方式"
            };
        let detail = format!(
            "{} · 第 {} 輪 · {case_id} · 評估修訂 {} 觸及停版門檻\n{declared}\n{link}\n登錄模型及提示　{} / {}",
            batch.name, batch.attempt, entry.revision, record.model_version, record.prompt_version
        );
        crate::governance::hold_rating(
            conn,
            &batch.mode,
            case_id,
            &detail,
            matched.as_ref(),
            &w.buf,
        )?;
    }
    Ok(())
}

impl EvaluationStore {
    pub fn batch_view(&self, batch: &Batch) -> Result<Self> {
        let mut view = Self::new(self.dir(), self.fixtures.clone());
        let db = database::open(self.dir())?;
        let mut st=db.prepare("SELECT case_id,revision,record FROM ratings WHERE batch=? AND mode=? AND attempt=? ORDER BY revision DESC")?;
        let rows = st.query_map(params![batch.name, batch.mode, batch.attempt], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Vec<u8>>(2)?,
            ))
        })?;
        for row in rows {
            let (case_id, revision, body) = row?;
            let idx = view.fixture_idx(&case_id)?;
            if view.entries[idx].is_some() {
                continue;
            }
            let fx = &view.fixtures[idx];
            let record = Evaluation::apply_record(
                fx,
                &EvalRecord::blank(fx.required.len()),
                &Json::parse(&body)?,
            )?;
            view.entries[idx] = Some(EvalEntry::new(revision, record));
        }
        view.loaded = true;
        view.rebuild();
        Ok(view)
    }

    pub fn write_batch(&mut self, batch: &Batch, id: &str, body: &Json) -> Result<()> {
        self.write_reviewed_batch(batch, id, body, [false; 2])
    }

    pub(crate) fn write_reviewed_batch(
        &mut self,
        batch: &Batch,
        id: &str,
        body: &Json,
        refreshed: [bool; 2],
    ) -> Result<()> {
        let idx = self.fixture_idx(id)?;
        let view = self.batch_view(batch)?;
        let old = &view.cached_records[idx];
        if body.ji64("revision") != Some(old.revision) {
            return Err(AppError::new(
                409,
                "STALE_REVISION",
                "此批次已更新，請重新載入後比對。",
            ));
        }
        // The form has cleared the old grades before the evaluator reviewed the
        // new text. Never inherit any omitted fields from the previous review.
        let mut base = old.record.clone();
        if refreshed[0] {
            base.initial = Default::default();
            base.facts.fill(String::new());
        }
        if refreshed[1] {
            base.confirmed = Default::default();
        }
        let mut record = Evaluation::apply_input(
            &self.fixtures[idx],
            &base,
            body.get("record").unwrap_or(&Json::Null),
        )?;
        if !record.engine.is_empty() && record.engine != batch.mode {
            return Err(AppError::new(
                422,
                "BATCH",
                "請在對應的起草方式登錄，避免把範本列入模型組。",
            ));
        }
        record.engine = batch.mode.clone();
        if !record.credible_times() {
            return Err(AppError::new(
                422,
                "TIMING",
                "請核對開始、結束與先後順序。人工和無人等待合計不可超過經過時間。",
            ));
        }
        // A station import carries the actual run and publication number in
        // b.segments. Recover absent labels only when all underlying data match.
        if record.model_version.trim().is_empty() || record.prompt_version.trim().is_empty() {
            let source =
                linked_publication(&database::open(self.dir())?, id, &batch.mode, &record)?;
            if let Some(p) = source {
                if record.model_version.trim().is_empty() {
                    record.model_version = p.run.model;
                }
                if record.prompt_version.trim().is_empty() {
                    record.prompt_version = p.run.prompt;
                }
            } else if record.engine == "template" {
                if record.model_version.trim().is_empty() {
                    record.model_version = generation::TEMPLATE.into();
                }
                if record.prompt_version.trim().is_empty() {
                    record.prompt_version = generation::RULES.into();
                }
            }
        }
        if record == *old.record {
            return Ok(());
        }
        let next = EvalEntry::new(old.revision + 1, record);
        let mut db = database::open(self.dir())?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let previous:i64=tx.query_row("SELECT COALESCE(MAX(revision),0) FROM ratings WHERE batch=? AND mode=? AND case_id=? AND attempt=?",
            params![batch.name,batch.mode,id,batch.attempt],|r|r.get(0))?;
        if previous != old.revision {
            return Err(AppError::new(409, "STALE_REVISION", "此輪評分已被更新。"));
        }
        save_rating(&tx, batch, id, &next)?;
        crate::office::audit::settle(&tx)?;
        tx.commit()?;
        self.loaded = false;
        // 評分已經存下了。後面讀不到其他紀錄時要說清楚，免得以為沒存又填一次。
        self.ensure_loaded()
            .map_err(|problem| AppError::new(problem.status, problem.code, format!("這一筆評分已經存好了，但重新讀取其他評分時發生問題。{}", problem.message)))?;
        Ok(())
    }
}
