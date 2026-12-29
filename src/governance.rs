use crate::{
    clinical,
    database::{self, Result},
    engine::AbortToken,
    generation,
    workflow::Workflow,
    AppError, CaseId, Role,
};
use std::path::Path;

pub fn version(mode: &str) -> Result<(&'static str, &'static str)> {
    match mode {
        "template" => Ok((generation::TEMPLATE, generation::RULES)),
        "model" => Ok((generation::MODEL, generation::PROMPT)),
        _ => Err(clinical::invalid("請選起草方式。")),
    }
}

fn retest_key(mode: &str, model: &str, prompt: &str) -> String {
    format!(
        "retest:{}",
        serde_json::to_string(&(mode, model, prompt)).unwrap()
    )
}
pub fn affected(
    conn: &rusqlite::Connection,
    mode: &str,
    model: &str,
    prompt: &str,
) -> Result<Vec<String>> {
    let key = retest_key(mode, model, prompt);
    let mut raw = database::setting(conn, &key)?;
    if raw.is_none()
        && mode == "model"
        && model == generation::MODEL
        && prompt == generation::PROMPT
        && database::status(conn, mode, model, prompt)?.1 == "paused"
    {
        raw = database::setting(conn, &retest_key(mode, model, generation::PREVIOUS_PROMPT))?;
    }
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    serde_json::from_str(&raw).map_err(|_| clinical::invalid("待回測清單格式不符。"))
}
pub fn flag_case(
    conn: &rusqlite::Connection,
    mode: &str,
    model: &str,
    prompt: &str,
    id: &str,
) -> Result<()> {
    let mut ids = affected(conn, mode, model, prompt)?;
    if !ids.iter().any(|v| v == id) {
        ids.push(id.into());
    }
    database::save_setting(
        conn,
        &retest_key(mode, model, prompt),
        &serde_json::to_string(&ids).unwrap(),
    )
}
mod recheck;
use recheck::Review;

pub(crate) fn recover_unbound_holds(db: &rusqlite::Transaction<'_>) -> Result<()> {
    let mut stmt = db.prepare(
        "SELECT seq,engine,model,prompt FROM governance g
        WHERE actor='評估規則' AND action='paused' AND engine IN ('model','template')
        AND NOT EXISTS (SELECT 1 FROM governance n WHERE n.engine=g.engine AND n.model=g.model
            AND n.prompt=g.prompt AND n.seq>g.seq)
        AND NOT EXISTS (SELECT 1 FROM settings WHERE name='policy-430-migrated:'||g.seq)
        ORDER BY seq",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    for (old_seq, mode, old_model, old_prompt) in rows {
        let (model, prompt) = version(&mode)?;
        if (old_model.as_str(), old_prompt.as_str()) == (model, prompt) {
            continue;
        }
        let (seq, status) = database::status(db, &mode, model, prompt)?;
        let mut review = Review::load(db, &mode, seq)?;
        if status != "active" {
            import_legacy(&mut review, &affected(db, &mode, model, prompt)?);
        }
        import_legacy(&mut review, &affected(db, &mode, &old_model, &old_prompt)?);
        review.reset();
        let pending = review.cases();
        let note = format!(
            "承接舊停版紀錄 #{old_seq}　{old_model} / {old_prompt}。請核對影響範圍並重測。"
        );
        commit_review(
            db,
            &mode,
            &mut review,
            &pending,
            "paused",
            &note,
            "版本接續",
        )?;
        database::save_setting(db, &format!("policy-430-migrated:{old_seq}"), "yes")?;
    }
    Ok(())
}

fn commit_review(
    db: &rusqlite::Connection,
    mode: &str,
    review: &mut Review,
    pending: &[String],
    action: &str,
    reason: &str,
    actor: &str,
) -> Result<()> {
    let (model, prompt) = version(mode)?;
    database::save_setting(
        db,
        &retest_key(mode, model, prompt),
        &serde_json::to_string(pending).unwrap(),
    )?;
    database::governance_event(db, mode, model, prompt, action, reason, actor)?;
    review.save(db, db.last_insert_rowid())
}

fn import_legacy(review: &mut Review, pending: &[String]) {
    for item in pending {
        if !review.originals.iter().any(|o| o.case == *item) {
            if let Some(id) = CaseId::parse(item).filter(|id| id.is_eval()) {
                review.add(id, false, "舊版停用記錄，需核對原件".into());
            }
        }
    }
}

/// Called in the same transaction that inserts the rating. Never accept a
/// failure as a new baseline just because a different version was entered.
pub(crate) fn hold_rating(
    db: &rusqlite::Connection,
    mode: &str,
    case: &str,
    detail: &str,
    p: Option<&database::Publication>,
    record: &[u8],
) -> Result<()> {
    use sha2::{Digest, Sha256};
    let id = CaseId::parse(case)
        .filter(|id| id.is_eval())
        .ok_or_else(|| clinical::invalid("無此評估案例。"))?;
    let (model, prompt) = version(mode)?;
    let (seq, status) = database::status(db, mode, model, prompt)?;
    let mut review = Review::load(db, mode, seq)?;
    if status != "active" {
        import_legacy(&mut review, &affected(db, mode, model, prompt)?);
    }
    let reference = format!("{detail}\n評分原件 {:x}", Sha256::digest(record));
    review.add(
        id,
        p.is_some_and(|x| x.cutoff == "15:12"),
        reference.clone(),
    );
    let pending = review.cases();
    let detail = format!("{reference}\n受影響案例　{}", pending.join("、"));
    commit_review(
        db,
        mode,
        &mut review,
        &pending,
        "paused",
        &detail,
        "評估規則",
    )?;
    // 沒有人按停用，是規則自己停的，更要看得出為什麼。
    use crate::office::audit::{append, Event};
    append(db, &Event { kind: "ai", action: "評分達門檻，自動停用", target: mode, detail: &format!("{case} 的評分達 2–3 級或勾選重大事件"), ..Default::default() })?;
    Ok(())
}

pub(crate) fn review_summary(db: &rusqlite::Connection, mode: &str, seq: i64) -> Result<String> {
    let r = Review::load(db, mode, seq)?;
    let mut text = r.summary();
    if let (Some(fixed), Some(fresh)) = (&r.fixed, &r.fresh) {
        text.push_str(&format!(
            "\n固定對照題　{}\n新增合成題　{}",
            fixed.summary(),
            fresh.summary()
        ));
    }
    Ok(text)
}

/// 目前這一版上次停用後，隔離回測全部通過的時間。
pub fn last_passed(db: &rusqlite::Connection, engine: &str) -> Result<Option<i64>> {
    let (model, prompt) = version(engine)?;
    let at: String = db.query_row(
        "SELECT coalesce((SELECT stamp FROM governance WHERE engine=? AND model=? AND prompt=? AND action='tested' ORDER BY seq DESC LIMIT 1),'')",
        rusqlite::params![engine, model, prompt],
        |r| r.get(0),
    )?;
    Ok(crate::ISO8601::parse_any_ms(&at))
}
/// 回傳變更後的狀態，讓畫面說清楚結果。
pub fn change(site: &Path, dir: &Path, fields: &[(String, String)], user: Role) -> Result<&'static str> {
    if user != Role::Admin {
        return Err(AppError::new(403, "FORBIDDEN", "限教學管理者操作。"));
    }
    let get = |name: &str| {
        fields
            .iter()
            .find(|(k, _)| k == name)
            .map_or("", |(_, v)| v.trim())
    };
    let engine = get("engine");
    let (model, prompt) = version(engine)?;
    let mut db = database::open(dir)?;
    let state = database::status(&db, engine, model, prompt)?;
    let stale = || AppError::new(409, "STALE_POLICY", "此版本狀態已變更，請重新載入。");
    if get("seq").parse::<i64>().ok() != Some(state.0) {
        return Err(stale());
    }
    // 只整理人員填寫的說明，簽認帳號、版本和代號仍須逐字核對。
    let note = |key| clinical::visible(get(key)).trim().to_owned();
    let reason = note("reason");
    if !(4..=1200).contains(&reason.chars().count()) {
        return Err(clinical::invalid("請留下 4 至 1200 字處理理由或證據位置。"));
    }
    let mut detail = reason.clone();
    let mut pending = affected(&db, engine, model, prompt)?;
    let mut review = Review::load(&db, engine, state.0)?;
    let selected = || {
        CaseId::parse(get("case"))
            .filter(|id| id.is_eval())
            .ok_or_else(|| clinical::invalid("請指定受影響的評估案例。"))
    };
    let action = match (state.1.as_str(), get("action")) {
        ("active", "pause") | ("tested", "pause") => {
            import_legacy(&mut review, &pending);
            if review.originals.is_empty() {
                let id = selected()?;
                review.add(id, false, format!("人工停用　{reason}"));
            } else {
                review.reset();
            }
            pending = review.cases();
            detail.push_str(&format!("\n受影響案例　{}", pending.join("、")));
            "paused"
        }
        ("paused", "retest") => {
            let id = selected()?;
            if !pending.is_empty() && !pending.iter().any(|v| v == id.as_str()) {
                return Err(clinical::invalid("請先重測觸發本次停版的案例。"));
            }
            let tester = recheck::operator(get("tester"))?;
            import_legacy(&mut review, &pending);
            if review.originals.is_empty() {
                review.add(id, false, "舊版未指定停用床位，依人工確認補登".into());
                pending = review.cases();
            }
            detail.push_str(&format!(
                "\n受影響案例　{}　回測代號　{tester}",
                id.as_str()
            ));
            if review.retest(site, id, &tester, pending.len() == 1, &mut detail)? {
                pending.retain(|v| v != id.as_str());
                if pending.is_empty() {
                    "tested"
                } else {
                    "paused"
                }
            } else {
                "paused"
            }
        }
        ("tested", "resume") => {
            if get("signed") != "yes" || get("confirm") != user.username() {
                return Err(clinical::invalid(
                    "請核對回測原稿、受影響案例與補救紀錄，勾選簽認並輸入教學管理帳號。",
                ));
            }
            if !pending.is_empty() {
                return Err(clinical::invalid("仍有尚未回測的失敗案例。"));
            }
            let reviewer = recheck::operator(get("reviewer"))?;
            review.validate(&reviewer)?;
            let risk = note("residualRisk");
            if get("accepted") != "yes" || !(8..=1200).contains(&risk.chars().count()) {
                return Err(clinical::invalid(
                    "請記下仍有的風險、接受理由與後續監測方式，再確認限合成教學恢復。",
                ));
            }
            let fixed = note("fixedEvidence");
            let fresh = note("freshEvidence");
            if !(5..=500).contains(&fixed.chars().count())
                || !(5..=500).contains(&fresh.chars().count())
                || fixed == fresh
            {
                return Err(clinical::invalid(
                    "請分別填寫固定案例與新增合成題的獨立覆核紀錄。",
                ));
            }
            detail = format!("{reason}\n獨立覆核代號　{reviewer}\n限合成教學接受殘餘風險　{risk}\n固定案例　{fixed}\n新增案例　{fresh}\n來源與本輪證據\n{}",review_summary(&db,engine,state.0)?);
            let left = crate::office::reviews::waiting(&db, &database::publications(dir, None)?, engine)?;
            if left > 0 {
                return Err(clinical::invalid(format!("還有 {left} 份受影響的稿沒有登錄查核結果。請在左邊逐份查完，再簽認恢復。")));
            }
            detail.push_str("\n受影響的稿　都已登錄查核結果");
            for trial in &review.passed {
                detail.push_str(&format!("\n原題　{}", trial.summary()));
            }
            // Keep the mode-qualified key so the completed proof is archived
            // in the decision log and cleared from this mode's work list.
            review.reset();
            review.originals.clear();
            "active"
        }
        _ => return Err(clinical::invalid("停用後須完成回測，才可簽認恢復。")),
    };
    // Inference may take time. A later incident wins even if another operator
    // had already opened this form. Commit the proof and the gate together.
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if database::status(&tx, engine, model, prompt)? != state {
        return Err(stale());
    }
    commit_review(
        &tx,
        engine,
        &mut review,
        &pending,
        action,
        &detail,
        user.display_name(),
    )?;
    crate::office::audit::settle(&tx)?;
    tx.commit()?;
    Ok(action)
}
