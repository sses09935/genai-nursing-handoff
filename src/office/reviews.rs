//! 停版追查。起草版本停用後，用它起草又發布出去的每一份稿，都要有人核對並登錄結果。
//! 和「事故演練」分開，這裡記的是真的停用之後做的事。
//! 平常抽查稿件的結果也存在同一張表，用 `SAMPLE` 分開，停用以後仍要重新逐份查。
use super::audit::{self, Event};
use crate::{clinical::invalid, database, database::Publication, database::Result, governance, CaseId, CaseState, Role, ISO8601};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::BTreeMap;

pub const RESULTS: [(&str, &str); 2] = [("clear", "核對過，沒有受影響"), ("fixed", "有錯，已通知並更正")];
pub fn result_name(key: &str) -> &'static str {
    RESULTS.iter().find(|(k, _)| *k == key).map_or("還沒查", |(_, v)| v)
}

/// 平常抽查。治理紀錄的編號從 1 開始，不會和這個值重複。
const SAMPLE: i64 = -1;
/// 抽查看完以後的判斷。最後一種代表已經發布的內容不能用，要馬上處理。
pub const FINDINGS: [(&str, &str); 5] = [
    ("fine", "草稿和發布的稿都沒有問題"),
    ("draft", "草稿寫錯，護理師已改對"),
    ("added", "護理師補了現場的情況"),
    ("source", "來源本身沒寫清楚"),
    (WRONG, "發布的稿有錯"),
];
pub const WRONG: &str = "wrong";
pub fn finding_name(key: &str) -> &'static str {
    FINDINGS.iter().find(|(k, _)| *k == key).map_or("還沒複查", |(_, v)| v)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    pub result: String,
    pub note: String,
    pub at: String,
    pub actor: String,
}
/// 一份受影響的稿，和它的查核結果。
#[derive(Clone, Debug)]
pub struct Item {
    pub draft: Publication,
    pub review: Option<Review>,
}

/// 這一次停用從哪一筆治理紀錄開始。重測沒過會再記一筆停用，仍算同一次。使用中就沒有。
pub fn incident(db: &Connection, mode: &str) -> Result<Option<i64>> {
    let (model, prompt) = governance::version(mode)?;
    if database::status(db, mode, model, prompt)?.1 == "active" {
        return Ok(None);
    }
    let first = db
        .query_row(
            "SELECT min(seq) FROM governance WHERE engine=?1 AND action<>'active' AND seq>(SELECT coalesce(max(seq),0) FROM governance WHERE engine=?1 AND action='active')",
            [mode],
            |r| r.get::<_, Option<i64>>(0),
        )
        .optional()?
        .flatten();
    Ok(Some(first.unwrap_or(0)))
}

/// 用目前這個版本起草、後來發布的稿。同一份起草重發好幾版時每一版各列一筆。
/// 起草沒成功時按「帶入本床原文」，用的是固定範本的規則，範本停用時也要一起查。
pub fn affected(db: &Connection, all: &[Publication], mode: &str) -> Result<Vec<Item>> {
    let (model, prompt) = governance::version(mode)?;
    let hold = incident(db, mode)?;
    let mut out = Vec::new();
    let filled = |p: &Publication| p.run.filled == prompt || p.run.took_source().is_none() && took_source(p);
    let used = |p: &&Publication| p.run.engine == mode && p.run.model == model && p.run.prompt == prompt || mode == "template" && filled(p);
    for p in all.iter().filter(used) {
        let review = match hold {
            Some(hold) => db
                .query_row("SELECT result,note,at,actor FROM reviews WHERE hold=? AND run=? AND edition=?", params![hold, p.run.id, p.version.to_string()], |r| {
                    Ok(Review { result: r.get(0)?, note: r.get(1)?, at: r.get(2)?, actor: r.get(3)? })
                })
                .optional()?,
            None => None,
        };
        out.push(Item { draft: p.clone(), review });
    }
    Ok(out)
}
/// 起草沒有採用、改用「帶入本床原文」的稿。現在每次都會記，有記的照紀錄。
/// 以前沒有記，那時的稿看內容是不是和固定規則整理的一樣。
/// 追查清單、接班者看到的提醒和發布前的檢查都用這一個判斷，說法才不會不同。
pub(crate) fn from_rules(id: CaseId, run: &crate::clinical::Round, text: &str) -> bool {
    run.took_source().unwrap_or_else(|| {
        let own = crate::render::own_lines(text);
        run.engine == "model" && run.status != "generated" && crate::workflow::Workflow::rule_texts(id).iter().any(|full| crate::clinical::same_text(full, &own))
    })
}
pub(crate) fn took_source(p: &Publication) -> bool {
    CaseId::parse(&p.case_id).is_some_and(|id| from_rules(id, &p.run, &p.confirmed))
}
/// 這份發布過的稿怎麼來的。
pub(crate) fn origin(p: &Publication) -> &'static str {
    p.run.origin(p.run.status != "generated", took_source(p))
}
/// 停用中的版本，還有幾份稿沒有登錄結果。
pub fn waiting(db: &Connection, all: &[Publication], mode: &str) -> Result<usize> {
    if incident(db, mode)?.is_none() {
        return Ok(0);
    }
    Ok(affected(db, all, mode)?.iter().filter(|i| i.review.is_none()).count())
}

/// 送來的一份結果。`hold` 是打開頁面時的那一次停用。
pub struct Entry<'a> {
    pub hold: &'a str,
    pub run: &'a str,
    pub edition: &'a str,
    pub result: &'a str,
    pub note: &'a str,
    /// 打開頁面時看到的那一次登錄時間，還沒有人登錄過就是空的。
    pub seen: &'a str,
}
/// 開著頁面的時候，另一個視窗可能已經登錄過。後送的不能直接蓋掉，要先看過前一次的結果。
fn unseen(before: Option<&Review>, seen: &str, name: fn(&str) -> &'static str) -> Result<()> {
    match before {
        Some(r) if r.at != seen => Err(crate::AppError::new(409, "REVIEWED", format!("剛才已經有人登錄「{}」，說明是「{}」，所以這一次沒有存。請看過前一次的結果，要改再送一次。", name(&r.result), r.note))),
        _ => Ok(()),
    }
}
pub fn record(db: &Connection, all: &[Publication], mode: &str, given: &Entry<'_>, by: Role, session: &str) -> Result<()> {
    let Entry { run, edition, result, note, .. } = *given;
    let hold = incident(db, mode)?.ok_or_else(|| invalid("這個版本目前沒有停用，不必登錄追查結果。"))?;
    // 恢復後又停用是另一件事。舊頁面留著的結果不能拿來充數。
    if given.hold != hold.to_string() {
        return Err(crate::AppError::new(409, "OLD_HOLD", "這是上一次停用的頁面，結果沒有存。請重新整理，對照這一次的情況再登錄。"));
    }
    let found = affected(db, all, mode)?.into_iter().find(|i| i.draft.run.id == run && i.draft.version.to_string() == edition);
    let Item { draft, review } = found.ok_or_else(|| invalid("這份稿不在受影響的清單裡，請重新整理後再試。"))?;
    unseen(review.as_ref(), given.seen, result_name)?;
    if !RESULTS.iter().any(|(k, _)| *k == result) {
        return Err(invalid("請選擇查核結果。"));
    }
    let note = super::text(note, "查核說明", 4, 300)?;
    save(db, (hold, run, edition), result, &note, by)?;
    let detail = format!("第 {edition} 版　{}", result_name(result));
    audit::append(db, &Event { kind: "ai", action: "登錄停版追查", actor: Some(by), session, target: &draft.case_id, detail: &detail, ..Default::default() })?;
    Ok(())
}
fn save(db: &Connection, key: (i64, &str, &str), result: &str, note: &str, by: Role) -> Result<()> {
    db.execute(
        "INSERT INTO reviews(hold,run,edition,result,note,at,actor) VALUES(?,?,?,?,?,?,?)
         ON CONFLICT(hold,run,edition) DO UPDATE SET result=excluded.result,note=excluded.note,at=excluded.at,actor=excluded.actor",
        params![key.0, key.1, key.2, result, note, ISO8601::now(), by.username()],
    )?;
    Ok(())
}

/// 抽查過的稿，以起草編號和版次對照。
pub type Findings = BTreeMap<(String, usize), Review>;
pub fn findings(db: &Connection) -> Result<Findings> {
    let mut stmt = db.prepare("SELECT run,edition,result,note,at,actor FROM reviews WHERE hold=?")?;
    let rows = stmt.query_map([SAMPLE], |r| {
        let key = (r.get(0)?, r.get::<_, String>(1)?.parse().unwrap_or(0));
        Ok((key, Review { result: r.get(2)?, note: r.get(3)?, at: r.get(4)?, actor: r.get(5)? }))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
/// 抽查判定有錯，而且這一床現在還在用的稿。撤回、退回修訂、重新發布或清除過就不算。
pub fn standing<'a>(all: &'a [Publication], found: &Findings, cases: &[CaseState; 13]) -> Vec<&'a Publication> {
    let in_use = |p: &Publication| {
        CaseId::parse(&p.case_id).map(|id| &cases[id.idx()]).filter(|c| c.phase.is_published() && c.details.round.id == p.run.id).and_then(|c| c.versions.last()).is_some_and(|v| v.number == p.version && v.at.as_str() == p.at)
    };
    all.iter()
        .filter(|p| !p.recalled && in_use(p) && found.get(&(p.run.id.clone(), p.version)).is_some_and(|r| r.result == WRONG))
        .collect()
}
/// 這一床現在用的這一版，是不是複查判定有錯、還沒撤回。意思和 `standing` 相同，只看床位現況。
pub(crate) fn flagged(db: &Connection, cs: &CaseState) -> Result<bool> {
    let Some(v) = cs.versions.last().filter(|_| cs.phase.is_published()) else { return Ok(false) };
    let key = params![SAMPLE, WRONG, cs.details.round.id, v.number.to_string()];
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM reviews WHERE hold=? AND result=? AND run=? AND edition=?)", key, |r| r.get(0))?)
}
pub fn wrong_beds(db: &Connection, cases: &[CaseState; 13]) -> Result<Vec<CaseId>> {
    let mut out = Vec::new();
    for id in CaseId::ALL {
        if flagged(db, &cases[id.idx()])? {
            out.push(id);
        }
    }
    Ok(out)
}
/// 存下來的結果是不是都認得。認不得的會被當成沒查過，錯稿提醒就不見了。
pub(crate) fn intact(db: &Connection) -> Result<bool> {
    let mut stmt = db.prepare("SELECT hold,result FROM reviews")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.iter().all(|(hold, result)| if *hold == SAMPLE { FINDINGS.iter().any(|(k, _)| k == result) } else { RESULTS.iter().any(|(k, _)| k == result) }))
}
/// 登錄一份稿的抽查結果。改過判斷就蓋掉前一次，每一次都留在稽核紀錄。`seen` 是打開頁面時看到的登錄時間。
pub fn sample(db: &Connection, draft: &Publication, seen: &str, (result, note): (&str, &str), by: Role, session: &str) -> Result<()> {
    unseen(findings(db)?.get(&(draft.run.id.clone(), draft.version)), seen, finding_name)?;
    if !FINDINGS.iter().any(|(k, _)| *k == result) {
        return Err(invalid("請選擇複查結果。"));
    }
    let note = super::text(note, "複查說明", 4, 300)?;
    save(db, (SAMPLE, &draft.run.id, &draft.version.to_string()), result, &note, by)?;
    let detail = format!("第 {} 版　{}", draft.version, finding_name(result));
    audit::append(db, &Event { kind: "quality", action: "登錄稿件複查", actor: Some(by), session, target: &draft.case_id, detail: &detail, ..Default::default() })?;
    Ok(())
}
