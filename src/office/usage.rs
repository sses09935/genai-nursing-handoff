//! 三種起草方式用了多少、多快、改了多少、為什麼被擋。只彙整已經存下的紀錄，不另外收集。
use super::audit;
use crate::{clinical::Round, database, database::Result, ISO8601};
use std::{collections::BTreeMap, path::Path};

pub const ENGINES: [(&str, &str); 3] = [("manual", "A 自行撰寫"), ("model", "B 本機模型"), ("template", "C 固定範本")];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    /// 起草次數。沒有發布的也算。
    pub runs: usize,
    /// 起草失敗或逾時，轉成人工撰寫。
    pub failed: usize,
    pub published: usize,
    /// 發布前改過任一欄的份數，和沒改就發布的份數。放棄草稿自己重寫的不算在裡面。
    pub edited: usize,
    pub kept: usize,
    pub abandoned: usize,
    pub recalled: usize,
    pub ms: Vec<u64>,
    pub tokens: usize,
}
impl Line {
    pub fn average_ms(&self) -> Option<u64> {
        (!self.ms.is_empty()).then(|| self.ms.iter().sum::<u64>() / self.ms.len() as u64)
    }
    pub fn slowest_ms(&self) -> Option<u64> {
        self.ms.iter().copied().max()
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    pub lines: BTreeMap<String, Line>,
    /// 臺灣日期，以及那一天三種方式各起草幾次。
    pub days: BTreeMap<String, [usize; 3]>,
    /// 發布被擋下的原因。一次可能有兩種以上的原因。
    pub causes: Vec<(String, usize)>,
    pub blocked: usize,
}

/// `days` 是往回看幾天，0 代表全部。
pub fn collect(data: &Path, days: i64) -> Result<Usage> {
    let db = database::open(data)?;
    let since = if days == 0 { String::new() } else { ISO8601::format_ms(ISO8601::now_ms() - days * 86_400_000) };
    let mut out = Usage::default();
    for (key, _) in ENGINES {
        out.lines.insert(key.into(), Line::default());
    }
    let mut stmt = db.prepare("SELECT details FROM rounds WHERE started>=? ORDER BY started")?;
    let rounds = stmt.query_map([&since], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    for raw in rounds {
        let Ok(run) = serde_json::from_str::<Round>(&raw) else { continue };
        let Some(line) = out.lines.get_mut(&run.engine) else { continue };
        line.runs += 1;
        line.tokens += run.input_tokens + run.output_tokens;
        if run.engine != "manual" {
            if run.status == "generated" {
                line.ms.push(run.generation_ms);
            } else {
                line.failed += 1;
            }
        }
        if let (Some(ms), Some(n)) = (ISO8601::parse_any_ms(&run.started), ENGINES.iter().position(|(k, _)| *k == run.engine)) {
            out.days.entry(crate::clinical::taipei_date(ms)).or_default()[n] += 1;
        }
    }
    // 同一份起草重發好幾版只算一份。
    let mut last = BTreeMap::<String, (String, bool, bool, bool, bool)>::new();
    for p in database::publications(data, None)?.into_iter().filter(|p| p.at.as_str() >= since.as_str()) {
        let row = last.entry(p.run.id.clone()).or_insert((p.run.engine.clone(), false, false, false, false));
        row.1 |= !p.changed.is_empty();
        // 逾時或沒有採用時本來就沒有草稿，不能算成護理師放棄。
        row.2 |= p.run.engine != "manual" && p.run.status != "generated" && !p.run.initial.is_empty();
        row.4 |= p.run.engine != "manual" && p.run.status != "generated";
        row.3 |= p.recalled;
    }
    for (engine, edited, abandoned, recalled, undrafted) in last.into_values() {
        let Some(line) = out.lines.get_mut(&engine) else { continue };
        line.published += 1;
        line.recalled += usize::from(recalled);
        if abandoned {
            line.abandoned += 1;
        } else if engine != "manual" && !undrafted {
            if edited { line.edited += 1 } else { line.kept += 1 }
        }
    }
    let mut stmt = db.prepare("SELECT detail FROM audit WHERE action=? AND at>=?")?;
    let rows = stmt.query_map([crate::BLOCKED, &since], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut causes = BTreeMap::<String, usize>::new();
    out.blocked = rows.len();
    for detail in rows {
        for cause in detail.split('、').filter(|c| !c.is_empty()) {
            *causes.entry(cause.into()).or_default() += 1;
        }
    }
    let order = |name: &str| audit::CAUSES.iter().position(|k| *k == name).unwrap_or(99);
    out.causes = causes.into_iter().collect();
    out.causes.sort_by_key(|(name, n)| (std::cmp::Reverse(*n), order(name)));
    Ok(out)
}
