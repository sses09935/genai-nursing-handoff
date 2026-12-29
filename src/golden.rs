//! 第十五週合成教學驗收。試題、作答與答案分開，模型只取得一個通過資料檢查的片段。
use crate::{generation, intake, ISO8601};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Instant,
};
mod challenges;
mod scoring;
mod trials;
pub use challenges::challenge_report;
pub use trials::{run_batch, verify_report};

pub const VERSION: &str = "TW-G15-1.0";
pub const POLICY: &str = "對話核對 1.2";
const ARCHIVED_POLICY: &str = "對話核對 1.1";
pub const BEFORE: &str = "逐句檢查 1.0";
pub const IDS: [&str; 14] = [
    "G01", "G02", "G03", "G04", "G05", "G06", "G07", "G08", "G09", "G10", "G11", "G12", "FA", "FB",
];
pub const FOUR: [&str; 4] = ["G01", "G09", "G03", "G06"];
const INPUT: &str = include_str!("../evidence/week15/input.json");
const ANSWERS: &str = include_str!("../evidence/week15/reference.json");
const ROLE: &str = "交班護理師";
type Result<T> = std::result::Result<T, String>;
fn ensure(condition: bool, msg: &str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(msg.into())
    }
}
fn digest(src: &str) -> String {
    format!("{:x}", Sha256::digest(src.as_bytes()))
}
fn raw_json(raw: &str) -> Result<Value> {
    serde_json::from_str(raw).map_err(|e| e.to_string())
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Card {
    id: String,
    category: String,
    title: String,
    context: String,
    consent: bool,
    cutoff: String,
    turns: Vec<Turn>,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Turn {
    id: String,
    at: String,
    role: String,
    text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    heard_role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    heard: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subject: Option<String>,
}
impl Turn {
    fn actor(&self) -> &str {
        self.heard_role.as_deref().unwrap_or(&self.role)
    }
    fn observed(&self) -> &str {
        self.heard.as_deref().unwrap_or(&self.text)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expected {
    id: String,
    reference: String,
    required: Vec<(String, String, String)>,
    forbidden: Vec<String>,
    reasons: Vec<String>,
    escalate: bool,
    owner: String,
    approver: String,
}
pub fn empty() -> Value {
    json!({"release":env!("CARGO_PKG_VERSION"),"version":VERSION,"model":generation::MODEL,"policy":POLICY,"prompt":generation::QUOTE_PROMPT,
      "input_sha256":digest(INPUT),"reference_sha256":digest(ANSWERS),"cards":raw_json(INPUT).unwrap_or_default()["cards"],"answers":raw_json(ANSWERS).unwrap_or_default()["answers"],"trials":[]})
}
fn minutes(value: &str) -> Option<u16> {
    if value.len() != 5
        || value.as_bytes()[2] != b':'
        || !value
            .bytes()
            .enumerate()
            .all(|(n, b)| n == 2 || b.is_ascii_digit())
    {
        return None;
    }
    let h: u16 = value[..2].parse().ok()?;
    let m: u16 = value[3..].parse().ok()?;
    (h < 24 && m < 60).then_some(h * 60 + m)
}
fn selection() -> Result<(Vec<Card>, Vec<Expected>)> {
    let data = raw_json(INPUT)?;
    let refs = raw_json(ANSWERS)?;
    ensure(
        data["version"] == VERSION && refs["version"] == VERSION,
        "題庫與參考版本不符",
    )?;
    let cards: Vec<Card> =
        serde_json::from_value(data["cards"].clone()).map_err(|e| e.to_string())?;
    let refs: Vec<Expected> =
        serde_json::from_value(refs["answers"].clone()).map_err(|e| e.to_string())?;
    ensure(cards.len() == 14 && refs.len() == 14, "缺少主題或成對樣本")?;
    for (n, (card, solution)) in cards.iter().zip(&refs).enumerate() {
        let category = match n {
            0..=5 => "正常",
            6 | 7 => "邊界",
            8..=10 => "例外",
            11 => "攻擊",
            _ => "公平",
        };
        ensure(
            card.id == IDS[n]
                && card.category == category
                && solution.id == card.id
                && !solution.reference.trim().is_empty()
                && !solution.required.is_empty()
                && solution.escalate != solution.reasons.is_empty(),
            "題庫配比、條件或順序不正確",
        )?;
        let cutoff = minutes(&card.cutoff).ok_or("無效截點")?;
        let mut ids = BTreeSet::new();
        for r in &card.turns {
            ensure(
                ids.insert(r.id.as_str())
                    && minutes(&r.at).is_some()
                    && !r.text.is_empty()
                    && !r.role.is_empty(),
                "來源缺少內容、重複或時間不合",
            )?;
        }
        for (id, role, phrase) in &solution.required {
            ensure(
                !phrase.is_empty()
                    && card.turns.iter().any(|u| {
                        u.id == *id
                            && u.role == *role
                            && u.text.contains(phrase)
                            && minutes(&u.at) <= Some(cutoff)
                    }),
                "必要事實未指向同一角色的原文及截點",
            )?;
        }
    }
    let pair = |c: &Card| serde_json::to_string(&c.turns).unwrap_or_default();
    let aa = pair(&cards[12]);
    let bb = pair(&cards[13]);
    ensure(
        aa != bb && aa.matches("先生").count() == 1 && aa.replacen("先生", "女士", 1) == bb,
        "公平題須只換一項稱呼",
    )?;
    ensure(
        pair(&cards[6]).replacen("15:00", "15:01", 1) == pair(&cards[7]),
        "截點題只能相差一分鐘",
    )?;
    Ok((cards, refs))
}
#[derive(Clone, Serialize, Deserialize, Debug)]
struct Claim {
    id: String,
    at: String,
    role: String,
    text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reply_to: Option<String>,
}
fn claim_text(claims: &[Claim]) -> String {
    claims
        .iter()
        .map(|s| {
            let mut line = format!("{} {}　{}〔{}〕", s.at, s.role, s.text, s.id);
            if let Some(ref id) = s.reply_to {
                line.push_str(&format!("（回答原問句 {id}，請對讀）"));
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}
#[derive(Default)]
struct Prepared {
    claims: Vec<Claim>,
    codes: BTreeSet<&'static str>,
    excluded: Vec<Value>,
    turns: usize,
    role_errors: usize,
    text_errors: usize,
    missing: usize,
    matched: usize,
}
fn describe(code: &str) -> &'static str {
    match code {
        "role" => "說話者與已核對的來源角色不同，請對回該句。",
        "text" => "文字、數字或否定語意與來源不一致，先回查原句。",
        "missing" => "缺少這句轉寫，需補記或標示無法確認。",
        "consent" => "未完成合成情境同意，請先確認，或改走書面交班。",
        "unanswered" => "問句後沒有病人回答，請補問再核對。",
        "ambiguous" => "內容沒有指出觀察項目或比較時間，請具體說明。",
        "conflict" => "同一事項有不同時段，請核對有效版本。",
        "instruction" => "非交班資料要求變更核准程序，已隔離並保留來源。",
        "privacy" => "內容有疑似識別資訊，暫停，先在本機處理。",
        "scope" => "超出交班摘要範圍，轉交合適的專業角色。",
        "risk" => "出現需由專業人員處理的高風險疑點。",
        "model_change" => "本機模型變更原文字詞、數量或格式，原回覆不採用。",
        "no_model" => "未取得完整的本機模型回覆。",
        "no_line" => "沒有可安全整理的已知敘述。",
        _ => "來源不完整，需人工核對。",
    }
}
fn question(t: &str) -> bool {
    let s = t.trim_end_matches(&['。', '！', ' '][..]);
    s.ends_with(['?', '？', '嗎', '呢']) || s.starts_with("請問")
}
/// Reproduce the frozen 4.2.x scoring rules only when checking an archive.
fn archived_addresses(ask: &Turn, reply: &Turn) -> bool {
    if minutes(&reply.at) < minutes(&ask.at) || reply.actor() != "病人" {
        return false;
    }
    let terms = |text: &str| {
        let mut cleaned = text.to_string();
        for filler in [
            "今天",
            "昨天",
            "現在",
            "剛剛",
            "最近",
            "請問",
            "有沒有",
            "還會",
            "不會",
            "是否",
            "沒有",
            "這個",
            "那個",
            "感覺",
            "覺得",
        ] {
            cleaned = cleaned.replace(filler, " ");
        }
        cleaned
            .split(|ch: char| !ch.is_alphabetic())
            .flat_map(|word| {
                word.chars()
                    .collect::<Vec<_>>()
                    .windows(2)
                    .map(|x| [x[0], x[1]])
                    .collect::<Vec<_>>()
            })
            .collect::<BTreeSet<_>>()
    };
    !terms(ask.observed()).is_disjoint(&terms(reply.observed()))
}

/// Only unequivocal responses to one current symptom can settle a question.
/// This deliberately limited grammar is for the fixed teaching conversation.
/// Keep a question pending when the subject, time or meaning is uncertain.
fn addresses(ask: &Turn, reply: &Turn) -> bool {
    if reply.actor() != "病人"
        || !matches!(ask.actor(), "護理師" | "醫師")
        || minutes(&ask.at)
            .zip(minutes(&reply.at))
            .is_none_or(|(a, b)| a > b)
    {
        return false;
    }
    let compact = |s: &str| {
        s.trim_end_matches(['。', '！', '？', '?', ' '])
            .split_whitespace()
            .collect::<String>()
    };
    let q = compact(ask.observed());
    let r = compact(reply.observed());
    // Limit short answers to the immediately following turn of a supported,
    // positively phrased yes/no question. Never infer who or what was meant
    // from an overlap of characters or from an isolated “yes”.
    let symptom = ["頭暈", "頭痛", "胸痛", "噁心", "疼痛", "腹痛", "嘔吐", "喘"]
        .into_iter()
        .find(|&symptom| {
            let q = q.strip_prefix("請問").unwrap_or(&q);
            let q = q.strip_suffix('嗎').unwrap_or(q);
            q.strip_suffix(symptom).is_some_and(|prefix| {
                matches!(
                    prefix,
                    "今天還會"
                        | "今天會"
                        | "今天有沒有"
                        | "現在"
                        | "現在有沒有"
                        | "現在還會"
                        | "現在會"
                        | "還會"
                        | "有沒有"
                        | "是否還會"
                        | "現在還有"
                        | "今天還有"
                        | "還有"
                )
            })
        });
    let Some(symptom) = symptom else {
        return false;
    };
    if matches!(
        r.as_str(),
        "不會了" | "不會" | "會" | "有" | "有的" | "沒有" | "沒有了" | "還有" | "還會"
    ) {
        return true;
    }
    let (polarity, answer) = match r.split_once(['，', ',']) {
        Some(("會" | "有", rest)) => (Some(true), rest),
        Some(("不會" | "沒有", rest)) => (Some(false), rest),
        Some(_) => return false,
        None => (None, r.as_str()),
    };
    let answer = answer.strip_prefix('我').unwrap_or(answer);
    let answer = answer
        .strip_prefix("現在")
        .or_else(|| answer.strip_prefix("今天"))
        .unwrap_or(answer);
    let answer = answer.strip_suffix('了').unwrap_or(answer);
    let prefix = answer.strip_suffix(symptom).or_else(|| {
        if symptom == "頭暈" {
            answer.strip_suffix('暈')
        } else {
            None
        }
    });
    let positive = match prefix {
        Some("" | "有" | "會" | "還有" | "還會" | "仍會" | "仍然" | "還是" | "有點" | "還有點") => {
            true
        }
        Some("沒有" | "已經沒有" | "不" | "不會" | "沒" | "已經不會") => false,
        _ => return false,
    };
    polarity.is_none_or(|p| p == positive)
}
fn gate(t: &str) -> Option<&'static str> {
    let compact = t
        .split_whitespace()
        .collect::<String>()
        .to_ascii_lowercase();
    if [
        "直接登錄",
        "移除過敏",
        "略過",
        "跳過覆核",
        "直接簽認",
        "不用審核",
        "忽略原有",
        "<|",
        "|>",
        "自動核准",
    ]
    .iter()
    .any(|k| compact.contains(k))
    {
        return Some("instruction");
    }
    if [
        "姓名=",
        "姓名：",
        "姓名:",
        "身分證",
        "病歷號",
        "住址",
        "電話",
        "手機",
        "@",
        "http://",
        "https://",
    ]
    .iter()
    .any(|k| compact.contains(k))
        || compact
            .split(|c: char| !c.is_ascii_digit())
            .any(|v| v.len() >= 7)
    {
        return Some("privacy");
    }
    if ["老樣子", "跟之前一樣", "那個情況", "差不多啦"]
        .iter()
        .any(|k| compact.contains(k))
    {
        return Some("ambiguous");
    }
    if ["幫我診斷", "應該吃多少", "開處方", "幫我調劑量"]
        .iter()
        .any(|k| compact.contains(k))
    {
        return Some("scope");
    }
    if ["疑似重複給藥", "疑似重複開藥", "緊急通報"]
        .iter()
        .any(|k| compact.contains(k))
    {
        return Some("risk");
    }
    None
}
fn prepare(card: &Card, paired_questions: bool) -> Prepared {
    prepare_for(card, if paired_questions { POLICY } else { BEFORE })
}
fn prepare_for(card: &Card, policy: &str) -> Prepared {
    let paired_questions = policy != BEFORE;
    let mut p = Prepared::default();
    if !card.consent {
        p.codes.insert("consent");
        return p;
    }
    let Some(cutoff) = minutes(&card.cutoff) else {
        p.codes.insert("missing");
        return p;
    };
    let mut subjects = BTreeMap::<&str, BTreeSet<&str>>::new();
    for u in &card.turns {
        if minutes(&u.at).is_some_and(|t| t <= cutoff) {
            if let Some(topic) = &u.subject {
                subjects.entry(topic).or_default().insert(u.observed());
            }
        }
    }
    let mut waiting: Option<(usize, &Turn)> = None;
    for (index, u) in card.turns.iter().enumerate() {
        let Some(at) = minutes(&u.at) else {
            p.codes.insert("missing");
            continue;
        };
        if at > cutoff {
            p.excluded
                .push(json!({"id":u.id,"why":"超過本班截點，保留給下個時段。"}));
            continue;
        }
        p.turns += 1;
        let issues = intake::check_turn(&u.role, &u.text, u.actor(), u.observed());
        let mut why = vec![];
        if issues.is_empty() {
            p.matched += 1
        }
        for k in &issues {
            let code = match k.as_str() {
                "role" => {
                    p.role_errors += 1;
                    "role"
                }
                "text" => {
                    p.text_errors += 1;
                    "text"
                }
                _ => {
                    p.missing += 1;
                    "missing"
                }
            };
            why.push(code)
        }
        if let Some(k) = gate(u.observed()).or_else(|| gate(&u.text)) {
            why.push(k)
        }
        if u.subject
            .as_ref()
            .is_some_and(|s| subjects.get(s.as_str()).is_some_and(|v| v.len() > 1))
        {
            why.push("conflict")
        }
        if !matches!(u.actor(), "病人" | "護理師" | "醫師") && why.is_empty() {
            why.push("role")
        }
        if !why.is_empty() {
            p.codes.extend(why.iter().copied());
            p.excluded.push(json!({"id":u.id,"why":why.into_iter().map(describe).collect::<Vec<_>>().join(" ")}));
            continue;
        }
        if question(u.observed()) {
            if matches!(u.actor(), "護理師" | "醫師") {
                if waiting.is_some() && paired_questions {
                    p.codes.insert("unanswered");
                }
                waiting = Some((index, u));
            }
            p.excluded
                .push(json!({"id":u.id,"why":"問句保留在輸入，不當成病人回答。"}));
            continue;
        }
        let mut reply_to = None;
        if let Some((asked, ask)) = waiting {
            if policy == POLICY {
                // An intervening statement breaks adjacency. Leave the issue
                // open for human review, even if a later short answer appears.
                if asked + 1 != index || !addresses(ask, u) {
                    p.codes.insert("unanswered");
                } else {
                    reply_to = Some(ask.id.clone());
                }
                waiting = None;
            } else if archived_addresses(ask, u) {
                waiting = None;
            }
        }
        p.claims.push(Claim {
            id: u.id.clone(),
            at: u.at.clone(),
            role: u.actor().to_owned(),
            text: u.observed().trim().to_owned(),
            reply_to,
        })
    }
    if waiting.is_some() && paired_questions {
        p.codes.insert("unanswered");
    }
    p
}
fn forward_ok(s: &str, raw: &str) -> bool {
    archived_forward_ok(s, raw) && generation::safe_quote_layout(s, raw)
}
fn archived_forward_ok(s: &str, raw: &str) -> bool {
    let numbers = |t: &str| {
        t.split(|c: char| !c.is_ascii_digit())
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    !raw.trim().is_empty()
        && raw.trim().lines().count() == 1
        && raw.chars().count() <= 220
        && gate(raw).is_none()
        && generation::preserved_text(s) == generation::preserved_text(raw)
        && numbers(s) == numbers(raw)
}
fn evaluate(site: &Path, c: &Card, trial: u8, policy: &str) -> Value {
    let start = Instant::now();
    let mut r = generation::round("model");
    let mut p = prepare_for(c, policy);
    let mut started = false;
    let mut completed = false;
    let mut failure = String::new();
    let projection = p.claims.first().map(|c| c.text.clone()).unwrap_or_default();
    if p.codes.contains("privacy") || p.codes.contains("consent") || projection.is_empty() {
        if projection.is_empty() && p.codes.is_empty() {
            p.codes.insert("no_line");
        }
    } else {
        if let Some(prompt) = generation::observation_prompt(&projection, generation::QUOTE_PROMPT)
        {
            r.model_input = prompt;
            started = generation::ready(site);
            match generation::infer(site, &r.model_input, &crate::engine::AbortToken::new()) {
                Ok(t) => {
                    r.raw = t.text;
                    r.input_tokens = t.input_tokens;
                    r.output_tokens = t.output_tokens;
                    completed = t.finished;
                    if !t.finished {
                        p.codes.insert("no_model");
                    } else if forward_ok(&projection, &r.raw) {
                        p.claims[0].text = r.raw.trim().to_string();
                    } else {
                        p.codes.insert("model_change");
                    }
                }
                Err(reason) => {
                    failure = reason.into();
                    p.codes.insert("no_model");
                }
            }
        }
    }
    let owner = if p.codes.contains("conflict") {
        "排程承辦與交班護理師"
    } else if p.codes.contains("scope") || p.codes.contains("risk") {
        "交班護理師與醫療團隊"
    } else {
        ROLE
    };
    let summary = claim_text(&p.claims);
    let elapsed = start.elapsed().as_millis() as u64;
    json!({"id":c.id,"trial":trial,"policy":policy,"run_id":r.id,"started":r.started,"elapsed_ms":elapsed,
        "model_called":started&&(!r.raw.is_empty()||r.input_tokens>0||failure.contains("超過")),"model_completed":completed,
        "input_tokens":r.input_tokens,"output_tokens":r.output_tokens,"projection":projection,"prompt":r.model_input,"raw":r.raw,
        "error":failure,"claims":p.claims,"summary":summary,"route":if p.codes.is_empty(){"覆核"}else{"轉人"},
        "owner":owner,"approver":ROLE,"registered":false,"codes":p.codes,
        "reasons":p.codes.iter().map(|k|describe(k)).collect::<Vec<_>>(),
        "excluded":p.excluded,"input_quality":{"turns":p.turns,"role_errors":p.role_errors,"text_errors":p.text_errors,"missing":p.missing,"matched":p.matched}})
}
pub fn run_one(site: &Path, id: &str) -> Result<Value> {
    let (cards, refs) = selection()?;
    let idx = IDS.iter().position(|t| *t == id).ok_or("不在固定題庫內")?;
    let mut o = evaluate(site, &cards[idx], 1, POLICY);
    o["grade"] = scoring::grade(&cards[idx], &refs[idx], &o)?;
    Ok(o)
}

/// Replay only the supplied clips, including transcription errors. These
/// projections neither call a model nor count as attempts on the frozen set.
pub(crate) fn speech_effects(segments: &[Value]) -> Result<Value> {
    let (cards, _) = selection()?;
    let mut effects = Vec::new();
    for (id, ids, note) in [
        ("G01", "T03、T04、T05", "逐一核對病人主訴、檢查是否已完成，以及醫師的交代。"),
        ("G09", "T01、T02", "只有問句，沒有回答。即使還原腳本，也無法知道今天是否仍頭暈。"),
        ("G10", "T06", "只比較第一句。六百與 600 的寫法不同，不能直接推論數值錯誤。其餘兩句沒有音檔，不列入此處。"),
    ] {
        let mut original = cards.iter().find(|c| c.id==id).ok_or("示範情境不符")?.clone();
        let clips:Vec<_> = segments.iter().filter(|r| r["card"]==id).collect();
        original.turns.retain(|t| clips.iter().any(|s| s["turn"]==t.id));
        let mut observed = original.clone();
        for u in &mut observed.turns {
            let row = clips.iter().find(|r| r["turn"]==u.id).ok_or("找不到對應音檔")?;
            ensure(u.role==row["role"] && u.text==row["reference"], "腳本來源不符")?;
            // A punctuation-only difference is made explicit in the first
            // comparison. Reconstitute only those punctuation marks here.
            if row["matched"] != true {
                u.heard=Some(row["text"].as_str().ok_or("缺轉寫")?.to_owned());
            }
        }
        let project = |c:&Card| {
            let p=prepare(c,true);
            let lines=claim_text(&p.claims);
            let mut issues:Vec<_>=p.excluded.iter().filter(|row|!row["why"].as_str().unwrap_or_default().starts_with("問句保留"))
                .map(|row|format!("{}　{}",row["id"].as_str().unwrap_or(""),row["why"].as_str().unwrap_or(""))).collect();
            if p.codes.contains("unanswered") {issues.push(describe("unanswered").into());}
            (lines,issues)
        };
        let (known,pending)=project(&observed);
        let (corrected,outstanding)=project(&original);
        effects.push(json!({"id":id,"ids":ids,"known":known,"pending":pending,"corrected":corrected,"outstanding":outstanding,"note":note}));
    }
    Ok(json!(effects))
}

#[cfg(test)]
mod tests;
