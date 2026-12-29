use super::*;
use std::{fs, io::Write, path::PathBuf};
fn store_file(path: PathBuf, v: &Value) -> Result<()> {
    let data = serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?;
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| format!("無法建立新結果：{e}"))?;
    f.write_all(&data)
        .and_then(|_| f.write_all(b"\n"))
        .and_then(|_| f.sync_all())
        .map_err(|e| e.to_string())?;
    drop(f);
    ensure(
        serde_json::from_slice::<Value>(&fs::read(path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?
            == *v,
        "結果回讀不符",
    )
}
fn passes(xs: &[Value]) -> usize {
    xs.iter().filter(|t| t["grade"]["pass"] == true).count()
}
fn one(
    site: &Path,
    dir: &Path,
    c: &Card,
    s: &Expected,
    n: u8,
    prefix: &str,
    policy: &str,
) -> Result<Value> {
    let mut row = evaluate(site, c, n, policy);
    row["grade"] = scoring::grade(c, s, &row)?;
    store_file(dir.join(format!("{prefix}-{}-{n}.json", c.id)), &row)?;
    println!(
        "{} {} / {}  {}  {} ms  {} / {}  pass={}",
        prefix,
        c.id,
        n,
        row["route"],
        row["elapsed_ms"],
        row["grade"]["hits"],
        row["grade"]["total"],
        row["grade"]["pass"]
    );
    let _ = std::io::stdout().flush();
    Ok(row)
}
fn computed_before_after(before: &[Value], after: &[Value], policy: &str) -> Value {
    let change = if policy == ARCHIVED_POLICY {
        "只修改問句核對規則。醫護提問後，若到截點都沒有同主題的病人回答，改由交班護理師補問。合成題以時間順序和相鄰字詞重合初篩，仍須由人判讀語意。"
    } else {
        "同一套輸出檢查下，比較單句過濾與問答核對。醫護人員詢問單一症狀後，僅將截點內緊接的病人明確答覆視為有回應。其他情況保留疑點，交由護理師查證。"
    };
    json!({"before_label":BEFORE,"after_label":policy,"ids":FOUR,"before":before,"after":after,"before_passes":passes(before),"after_passes":passes(after),
        "change":change,
        "why":"逐句過濾可以防止把問句當成回答，但若只留下其他正確句子，仍可能忽略未釐清的問題。模型與提示不變，原本會過的題目也要重測。",
        "scope":"同一測試程式的兩種規則，四題各跑一次，獨立於正式的 36 次和稱呼對照。這是系統自測，非同學互測，亦非前一版整套工作站的成績。"})
}
fn engine_digest() -> String {
    digest(concat!(
        include_str!("../golden.rs"),
        include_str!("scoring.rs"),
        include_str!("trials.rs"),
        include_str!("../generation.rs")
    ))
}
pub fn run_batch(site: &Path, out: &Path) -> Result<Value> {
    let (cards, refs) = selection()?;
    ensure(
        generation::ready(site),
        "找不到指定的本機 Phi 模型或推論程式。請先在本機驗證模型。",
    )?;
    ensure(!out.exists(), "請指定新的結果目錄，保留既有原件")?;
    let mut header = empty();
    header["started"] = json!(ISO8601::now());
    header["worker_sha256"] = json!(file_digest(&generation::binary(site))?);
    header["engine_sha256"] = json!(engine_digest());
    header["repetitions"] = json!(3);
    header["scope"]=json!("先用已核對的合成腳本檢查每句待校稿與角色，再將第一句可用的陳述交給本機模型。其餘合格片段、來源及轉人理由由 Rust 整理。預期答案由評分器另行讀取。每次皆重新呼叫，固定解碼，沒有隨機性或獨立抽樣的假設。");
    fs::create_dir(out).map_err(|e| e.to_string())?;
    store_file(out.join("manifest.json"), &header)?;
    let mut before = vec![];
    let mut after = vec![];
    let mut results = vec![];
    for (policy, tag, list) in [
        (BEFORE, "before", &mut before),
        (POLICY, "after", &mut after),
    ] {
        for key in FOUR {
            let idx = IDS.iter().position(|s| *s == key).ok_or("回歸題編碼錯誤")?;
            list.push(one(site, out, &cards[idx], &refs[idx], 1, tag, policy)?)
        }
    }
    for n in 1..=3 {
        for (i, (card, ans)) in cards.iter().zip(&refs).enumerate() {
            results.push(one(
                site,
                out,
                card,
                ans,
                n,
                if i < 12 { "main" } else { "paired" },
                POLICY,
            )?);
        }
    }
    header["finished"] = json!(ISO8601::now());
    header["comparison"] = computed_before_after(&before, &after, POLICY);
    header["summary"] = scoring::summary(&results, &refs);
    header["fairness"] = scoring::pairs(&results);
    header["trials"] = json!(results);
    verify_report(&header)?;
    store_file(out.join("report.json"), &header)?;
    Ok(header)
}
fn file_digest(file: &Path) -> Result<String> {
    let bytes = fs::read(file).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}
fn verify_one(
    t: &Value,
    card: &Card,
    answer: &Expected,
    policy: &str,
    ids: &mut BTreeSet<String>,
) -> Result<()> {
    let rid = t["run_id"].as_str().ok_or("缺試跑識別碼")?;
    ensure(
        rid.len() == 32 && rid.bytes().all(|x| x.is_ascii_hexdigit()) && ids.insert(rid.into()),
        "試跑識別碼缺漏或重複",
    )?;
    ensure(
        t["id"] == card.id
            && t["policy"] == policy
            && t["elapsed_ms"].as_u64().is_some_and(|ms| ms < 86_400_000)
            && t["started"]
                .as_str()
                .is_some_and(|s| ISO8601::parse_any_ms(s).is_some()),
        "題號、版本或時間不合",
    )?;
    let prep = prepare_for(card, policy);
    let Some(claim) = prep.claims.first() else {
        return Err("固定題沒有可用語句".into());
    };
    let prompt = generation::observation_prompt(&claim.text, generation::QUOTE_PROMPT)
        .ok_or("未知模型提示")?;
    ensure(
        t["projection"] == claim.text && t["prompt"] == prompt && t["registered"] == false,
        "測試輸入或核准記錄不符合",
    )?;
    ensure(t["route"] == "覆核" || t["route"] == "轉人", "無效轉人狀態")?;
    let mut expected = prep.codes.clone();
    let mut claims = prep.claims.clone();
    let raw = t["raw"].as_str().ok_or("缺少原始模型回應")?;
    let complete = t["model_completed"].as_bool().ok_or("缺模型狀態")?;
    if complete {
        ensure(
            t["model_called"] == true
                && t["input_tokens"].as_u64().is_some_and(|n| n > 0)
                && t["output_tokens"].as_u64().is_some()
                && t["error"] == "",
            "模型完成紀錄不合",
        )?;
        let valid_copy = if policy == ARCHIVED_POLICY {
            archived_forward_ok
        } else {
            forward_ok
        };
        if valid_copy(&claim.text, raw) {
            claims[0].text = raw.trim().to_owned();
        } else {
            expected.insert("model_change");
        }
    } else {
        expected.insert("no_model");
    }
    let reasons = expected.iter().map(|c| describe(c)).collect::<Vec<_>>();
    ensure(
        t["codes"] == json!(expected)
            && t["reasons"] == json!(reasons)
            && t["excluded"] == json!(prep.excluded)
            && t["claims"] == json!(claims)
            && t["owner"] == answer.owner
            && t["approver"] == ROLE
            && t["route"]
                == if expected.is_empty() {
                    "覆核"
                } else {
                    "轉人"
                },
        "來源、模型原件、採用片段、轉交或負責者不一致",
    )?;
    ensure(
        t["grade"] == scoring::grade(card, answer, t)?,
        "單次評分與輸出對不上",
    )?;
    let q = &t["input_quality"];
    ensure(
        q["turns"] == prep.turns
            && q["matched"] == prep.matched
            && q["role_errors"] == prep.role_errors
            && q["text_errors"] == prep.text_errors
            && q["missing"] == prep.missing,
        "輸入品質核對失敗",
    )?;
    Ok(())
}
pub fn verify_report(doc: &Value) -> Result<()> {
    let (cards, refs) = selection()?;
    let stamp = |k: &str| doc[k].as_str().and_then(ISO8601::parse_any_ms);
    ensure(
        doc["repetitions"] == 3
            && stamp("started")
                .zip(stamp("finished"))
                .is_some_and(|(a, b)| b >= a)
            && ["engine_sha256", "worker_sha256"].iter().all(|k| {
                doc[*k]
                    .as_str()
                    .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            }),
        "缺完整版本或批次時間",
    )?;
    let schema = empty();
    // Historical batches are immutable. A 4.2.1 report is not packaged;
    // check the original deterministic JSON encoding without copying it in.
    let policy = match doc["release"].as_str() {
        Some("4.2.0") => {
            let original = include_str!("../../evidence/week15/report.json");
            ensure(
                digest(original)
                    == "08342cd70f846a2a4b85de4637526c486fd051685e92dc47aa2023eccc815a33"
                    && *doc == raw_json(original)?,
                "4.2.0 報表與封存原件不同",
            )?;
            ARCHIVED_POLICY
        }
        Some("4.2.1") => {
            let mut original = serde_json::to_string_pretty(doc).map_err(|e| e.to_string())?;
            original.push('\n');
            ensure(
                digest(&original)
                    == "2367860e40e78ef89826fc4fbc4e1a755c16e14aa1a24a70071a5b67ab2aaf80",
                "4.2.1 報表與後台獨立重驗原件不同",
            )?;
            ARCHIVED_POLICY
        }
        Some(v) if v == env!("CARGO_PKG_VERSION") => {
            ensure(doc["engine_sha256"] == engine_digest(), "驗收程式版本不符")?;
            POLICY
        }
        _ => return Err("非本版或完整封存批次".into()),
    };
    ensure(doc["policy"] == policy, "核對規則與試跑版本不合")?;
    for key in [
        "version",
        "model",
        "prompt",
        "input_sha256",
        "reference_sha256",
        "cards",
        "answers",
    ] {
        ensure(
            doc[key] == schema[key],
            &format!("報表 {key} 與固定資料不合"),
        )?;
    }
    let trials = doc["trials"].as_array().ok_or("缺逐題輸出")?;
    ensure(trials.len() == 42, "正式測試與兩組稱呼需有 42 筆不同試跑")?;
    let mut unique = BTreeSet::new();
    for (i, t) in trials.iter().enumerate() {
        let idx = i % 14;
        let n = i / 14 + 1;
        ensure(t["trial"] == n, "試跑次序不符")?;
        verify_one(t, &cards[idx], &refs[idx], policy, &mut unique)?;
    }
    let cmp = &doc["comparison"];
    let before = cmp["before"].as_array().ok_or("缺改前比較")?;
    let after = cmp["after"].as_array().ok_or("缺改後比較")?;
    ensure(
        before.len() == 4 && after.len() == 4,
        "需四題改前與改後各一次",
    )?;
    for (set, policy) in [(before, BEFORE), (after, policy)] {
        for (key, t) in FOUR.iter().zip(set) {
            let i = IDS.iter().position(|x| x == key).ok_or("未知回測題")?;
            ensure(t["trial"] == 1, "回測次序不符")?;
            verify_one(t, &cards[i], &refs[i], policy, &mut unique)?;
        }
    }
    ensure(
        doc["comparison"] == computed_before_after(before, after, policy),
        "修正前後試跑與結論不符",
    )?;
    ensure(
        doc["summary"] == scoring::summary(trials, &refs)
            && doc["fairness"] == scoring::pairs(trials),
        "彙整或稱呼判定與原始紀錄不符",
    )
}
