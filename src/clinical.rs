//! Additional state is nested so v1/v2 JSON remains readable. No generated
//! content, unreviewed edit, or question is sent back to the inference process.
use crate::{isbar, AppError, CaseId, CaseState, SourceRecord, TaskItem, ISO8601};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Round {
    pub id: String,
    pub engine: String,
    pub model: String,
    pub prompt: String,
    pub started: String,
    pub generated: String,
    pub raw: String,
    pub model_input: String,
    pub initial: String,
    pub status: String,
    pub input_tokens: usize,
    pub output_tokens: usize,
    pub generation_ms: u64,
    pub unattended: bool,
    pub wait_ms: i64,
    pub edits: usize,
    pub rejections: usize,
    pub review_start: i64,
    pub review_base_ms: Option<i64>,
    pub field_notes: BTreeMap<String, String>,
    /// 用「帶入本床原文」整理五欄時，記下那一套規則的版本。空的代表確定沒有帶入。
    /// 開始記以前的起草讀進來是 `UNRECORDED`，存回去時照樣不寫。
    #[serde(default = "unrecorded", skip_serializing_if = "is_unrecorded")]
    pub filled: String,
}
const UNRECORDED: &str = "?";
fn unrecorded() -> String {
    UNRECORDED.into()
}
fn is_unrecorded(text: &str) -> bool {
    text == UNRECORDED
}
impl Round {
    /// 五欄是不是用「帶入本床原文」整理的。以前的起草沒有記，回傳 None。
    pub fn took_source(&self) -> Option<bool> {
        (!is_unrecorded(&self.filled)).then(|| !self.filled.is_empty())
    }
    /// 這份稿怎麼來的。床位清單、稿件複查、問題回報和版本治理都用這一句，說法才會一致。
    pub fn origin(&self, manual: bool, took: bool) -> &'static str {
        match (self.engine.as_str(), manual) {
            ("", _) => "—",
            ("model", false) => "B 本機模型",
            ("template", false) => "C 固定範本",
            ("model", true) if took => "B 未採用，帶入 C 原文",
            ("template", true) if took => "C 未採用，帶入本床原文",
            ("model" | "template", true) if self.initial.is_empty() => "起草沒成功，自行撰寫",
            ("model" | "template", true) => "放棄草稿重寫",
            _ => "A 自行撰寫",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Progress {
    pub state: String,
    pub due: String,
    pub owner: String,
    pub note: String,
    pub at: String,
    pub shift: String,
    // Keep 4.2.x snapshots byte-compatible when no date or deputy was recorded.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub due_date: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub backup_shift: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Details {
    pub round: Round,
    // Do not alter the serialization of earlier snapshots and recovery hashes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intake: Option<crate::intake::Record>,
    pub tracks: BTreeMap<String, Vec<Progress>>,
    pub return_reason: String,
    pub question_fields: BTreeMap<String, String>,
    pub new_answer: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub question_decisions: BTreeMap<String, crate::questions::Decision>,
    /// 計時途中工作站曾關閉或中斷。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub timer_gap: bool,
}

pub fn invalid(msg: impl Into<String>) -> AppError {
    AppError::new(422, "WORKFLOW", msg.into())
}

pub fn source_token(s: &SourceRecord) -> String {
    format!("［{}・{}］", s.id, s.version)
}

pub fn cited_ids(text: &str, sources: &[SourceRecord]) -> Vec<crate::Str> {
    sources
        .iter()
        .filter(|s| text.contains(&source_token(s)))
        .map(|s| s.id.clone())
        .collect()
}

pub fn plain(text: &str, sources: &[SourceRecord]) -> String {
    sources
        .iter()
        .fold(text.to_owned(), |s, source| {
            s.replace(&source_token(source), "")
        })
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

mod critical;
mod reason;
pub use critical::{marks, received, validate_review_notes, visible};
pub use reason::{arranged, kept};

/// 不是這一床、這一版的代碼。說清楚是哪一個、出自哪一床、要刪掉哪一段。
fn bad_markers(id: CaseId, label: &str, part: &str, allowed: &std::collections::HashSet<String>) -> Vec<String> {
    let bed = |code: &str| {
        let other = CaseId::ALL.iter().find(|other| **other != id && code.contains(other.as_str()))?;
        let bed = crate::workflow::Workflow::fixtures().fixture(*other).bed.trim_end_matches('床').trim();
        Some(format!("{bed} 床"))
    };
    let (mut out, mut rest) = (Vec::<String>::new(), part);
    while let Some((body, tail)) = rest.split_once('［') {
        let Some((code, after)) = tail.split_once('］') else { break };
        rest = after;
        let token = format!("［{code}］");
        if allowed.contains(&token) {
            continue;
        }
        let said: Vec<char> = body.lines().rev().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default().chars().collect();
        let short: String = said.iter().take(18).collect();
        let quote = if said.len() > 18 { format!("「{short}…」") } else if short.is_empty() { String::new() } else { format!("「{short}」") };
        let told = match bed(code) {
            Some(bed) => format!("{label} 欄{quote}附的是 {token}，那是 {bed}的紀錄，不是這一床的。請把這一段連同代碼刪除。"),
            None if code.contains(id.as_str()) => format!("{label} 欄的 {token} 不是本版的代碼。請刪除，再用「加入來源」附上正確的。"),
            None => format!("{label} 欄的 {token} 不是來源代碼。全形方括號只用來寫代碼，請刪除，或改用圓括號。"),
        };
        if !out.contains(&told) {
            out.push(told);
        }
    }
    if out.is_empty() {
        out.push(match bed(part) {
            Some(bed) => format!("{label} 欄寫到 {bed}的案例代號，不是這一床的。請刪除那一段。"),
            None => format!("{label} 欄有一個方括號沒有成對。請補成完整的來源代碼，或刪除。"),
        });
    }
    out
}

/// 畫面上要列出的擋下原因。比 `issues` 多一項：發布時才會退回的溝通需求，先在這裡說。
pub fn blocked(id: CaseId, cs: &CaseState) -> Vec<String> {
    let mut out = issues(id, cs);
    // 前面已經說過那一句該附哪個代碼時，不必再說一次。
    let said = |told: &String| told.split('「').nth(1).and_then(|t| t.split('」').next()).is_some_and(|need| out.iter().any(|t| t.contains(need)));
    let need = critical::lost_need(cs).filter(|told| !said(told));
    out.extend(need);
    out
}

pub fn issues(id: CaseId, cs: &CaseState) -> Vec<String> {
    let Some(parts) = isbar::parse(&cs.draft) else {
        return vec!["請整理成五欄 ISBAR，再逐欄核對來源。".into()];
    };
    let mut issues = contradictions(cs);
    let allowed = cs
        .sources
        .iter()
        .map(source_token)
        .collect::<std::collections::HashSet<_>>();
    for (part, spec) in parts.iter().zip(&isbar::SECTIONS) {
        let label = spec.code;
        let body = plain(part, &cs.sources);
        if body.trim().is_empty() {
            issues.push(format!("{label} 欄缺少內容。"));
            continue;
        }
        let unknown = body.starts_with("待確認")
            && body
                .trim_start_matches("待確認")
                .trim_matches(|c: char| c.is_whitespace() || "：:，。、-".contains(c))
                .chars()
                .count()
                >= 2;
        let has_bad_marker = body.contains(['［', '］'])
            || crate::CaseId::ALL
                .iter()
                .any(|other| *other != id && body.contains(other.as_str()));
        if has_bad_marker {
            issues.extend(bad_markers(id, label, part, &allowed));
        } else if !unknown
            && !crate::engine::RuntimeIO::scan_section_refs(part, &allowed, id.as_str())
        {
            issues.push(format!(
                "{label} 欄需附本版來源。缺資料請填「待確認」及原因。"
            ));
        }
    }
    // A general paraphrase note must never override an omitted, known warning.
    // These synthetic records use the explicit marker in their medication record.
    for src in cs
        .sources
        .iter()
        .filter(|s| s.title.contains("用藥") && s.title.contains("過敏"))
    {
        if let Some((_, after)) = src.text.split_once("過敏欄記載") {
            let warning = after.split('。').next().unwrap_or("").trim();
            // 待確認行問的可能是家屬，不拿來判斷病人的過敏警示。
            let own = critical::known(&parts[2]);
            let body = plain(&own, &cs.sources);
            let compact = body.split_whitespace().collect::<String>();
            if !warning.is_empty()
                && (!compact.contains(warning)
                    || !own.contains(&source_token(src))
                    || ["無", "否認", "非", "沒有"]
                        .iter()
                        .any(|n| compact.contains(&format!("{n}{warning}"))))
            {
                let (row, token) = (format!("過敏欄記載{warning}"), source_token(src));
                let short = |part: &str| part.split_whitespace().collect::<String>();
                let away = parts.iter().zip(&isbar::SECTIONS).find(|(part, spec)| spec.code != "B" && short(part).contains(&short(&row)));
                issues.push(match away.filter(|_| !compact.contains(warning)) {
                    Some((_, spec)) => format!("{} 欄寫了過敏警示。過敏要留在 B 欄，請把「{row}」移回 B 欄，句尾附 {token}。", spec.code),
                    None => format!("B 欄的過敏警示和來源不同。請寫成「{row}」，句尾附 {token}，寫理由也不能發布。"),
                });
            }
        }
    }
    if cs.updated
        && !cs
            .sources
            .iter()
            .any(|s| s.time == "15:12" && parts[4].contains(&source_token(s)))
    {
        issues.push("請在 R 欄核對並引用 15:12 的補充紀錄。".into());
    }
    if cs.questions.iter().any(|q| q.answer.trim().is_empty()) {
        issues.push("請先回覆接班者留下的疑點。".into());
    }
    critical::check(id, cs, &parts, &mut issues);
    issues
}

/// 只差空白或一行空的「待確認」，仍是同一份稿。
pub fn same_text(a: &str, b: &str) -> bool {
    let core = |text: &str| -> String {
        text.lines()
            .filter(|line| line.trim().trim_end_matches(['：', ':', '。']) != "待確認")
            .flat_map(|line| line.chars().filter(|c| !c.is_whitespace()))
            .collect()
    };
    core(a) == core(b)
}

/// 發布前由人改過哪些欄位。管理者載入的補充紀錄由系統附上，不算人工修改。
pub fn edited_fields(original: &str, final_text: &str) -> Vec<&'static str> {
    let own: Vec<_> = final_text
        .lines()
        .filter(|line| !line.starts_with(crate::workflow::SUPPLEMENT))
        .collect();
    let mut own = own.join("\n");
    if final_text.contains(crate::workflow::SUPPLEMENT) {
        own.truncate(own.trim_end().len());
    }
    compare(original, &own).into_iter().map(|diff| diff.0).collect()
}

pub fn compare(original: &str, final_text: &str) -> Vec<(&'static str, String, String)> {
    match (isbar::parse(original), isbar::parse(final_text)) {
        (Some(a), Some(b)) => isbar::SECTIONS
            .iter()
            .zip(a.into_iter().zip(b))
            .filter(|(_, (x, y))| x != y)
            .map(|(s, (x, y))| (s.code, x, y))
            .collect(),
        _ if original != final_text => vec![("全文", original.to_owned(), final_text.to_owned())],
        _ => Vec::new(),
    }
}

pub fn status_label(state: &str) -> &'static str {
    match state {
        "working" => "執行中",
        "waiting" => "等待外部結果",
        "followup" => "需再次追蹤",
        "transfer" => "交由下一班",
        "received" => "下一班已接手",
        "done" => "已結案",
        _ => "待執行",
    }
}

pub fn latest<'a>(cs: &'a CaseState, task: &TaskItem) -> Option<&'a Progress> {
    cs.details
        .tracks
        .get(task.id.as_ref())
        .and_then(|items| items.last())
}

/// Reopening a draft does not cancel an accepted assignment. The initial
/// synthetic task list, on its own, does not mean anyone accepted the work.
pub fn ongoing(cs: &CaseState, task: &TaskItem) -> bool {
    !task.done
        && (cs.phase == crate::Phase::Tasks
            || (matches!(cs.phase, crate::Phase::Review | crate::Phase::Receive)
                && (cs.versions.iter().any(|v| v.accepted_at.is_some())
                    || cs.events.iter().any(|ev| ev.label.starts_with("H3 確認承接 v")))))
}

pub fn taipei_date(now_ms: i64) -> String {
    ISO8601::format_ms(now_ms.saturating_add(8 * 3_600_000))[..10].into()
}

/// Operational reminders use the station clock (Taiwan time). Synthetic
/// observation times and old HH:MM-only entries cannot anchor a deadline.
pub fn deadline_ms(date: &str, due: &str) -> Option<i64> {
    if date.len() != 10 || date.starts_with("0000") || !ISO8601::is_clock(due) {
        return None;
    }
    ISO8601::parse_any_ms(&format!("{date}T{due}:00+08:00"))
}

pub fn valid_backup(shift: &str, backup: &str) -> bool {
    matches!(shift, "白班" | "小夜班" | "大夜班")
        && shift != backup
        && matches!(backup, "白班" | "小夜班" | "大夜班" | "值班護理主管")
}

impl Progress {
    pub fn overdue(&self, now_ms: i64) -> bool {
        self.state != "done"
            && deadline_ms(&self.due_date, &self.due).is_some_and(|d| now_ms > d)
    }

    pub fn schedule(&self) -> String {
        let time = if self.due_date.is_empty() {
            format!("{}（日期待確認）", self.due)
        } else {
            format!("{} {} 前", self.due_date, self.due)
        };
        let deputy = match self.backup_shift.as_str() {
            "" => "待指定".to_string(),
            "值班護理主管" => self.backup_shift.clone(),
            s => format!("{s}責任護理師"),
        };
        format!("{time} · 代理人 {deputy}")
    }
}

/// Until the next shift acknowledges ownership, show the last confirmed
/// owner, including for old transfers where `owner` contained the destination.
pub fn task_owner<'a>(cs: &'a CaseState, task: &'a TaskItem) -> &'a str {
    cs.details
        .tracks
        .get(task.id.as_ref())
        .and_then(|steps| steps.iter().rev().find(|p| p.state != "transfer" && !p.owner.is_empty()))
        .map_or(task.owner.as_ref(), |p| p.owner.as_str())
}

pub fn track(
    cs: &mut CaseState,
    pay: &crate::workflow::ActionPayload,
    stamp: &str,
) -> Result<(), AppError> {
    let id = pay.id.as_deref().unwrap_or("");
    let task = cs
        .tasks
        .iter()
        .find(|t| t.id == id && !t.done)
        .ok_or_else(|| invalid("此待辦已結案或不存在。"))?;
    let state = pay.key.as_deref().unwrap_or("");
    let last = latest(cs, task).cloned().unwrap_or_default();
    let handed_off = last.state == "transfer";
    if !matches!(
        state,
        "working" | "waiting" | "followup" | "transfer" | "received"
    ) || handed_off != (state == "received")
    {
        return Err(invalid("請先由下一班確認接手，再繼續更新。"));
    }
    let note = pay.result.as_deref().unwrap_or("").trim();
    if note.is_empty() || note.chars().count() > 1200 {
        return Err(invalid("請填寫 1 至 1200 字處理紀錄。"));
    }
    let mut progress = Progress {
        state: state.into(),
        note: note.into(),
        at: stamp.into(),
        ..last
    };
    if state == "received" {
        progress.owner = format!("{}責任護理師", progress.shift);
    } else {
        let due = pay.due.as_deref().unwrap_or("");
        let shift = pay.shift.as_deref().unwrap_or("");
        if !ISO8601::is_clock(due) || !matches!(shift, "白班" | "小夜班" | "大夜班") {
            return Err(invalid("請指定負責班別與下一次追蹤時間。"));
        }
        let current = if progress.shift.is_empty() {
            "小夜班"
        } else {
            &progress.shift
        };
        if state != "transfer" && shift != current {
            return Err(invalid(
                "更換負責班別時，請選「交由下一班」並由接班者確認。",
            ));
        }
        if state == "transfer" && shift == current {
            return Err(invalid("跨班交接請選擇另一個班別。"));
        }
        let date = pay.due_date.as_deref().unwrap_or("");
        let backup = pay.backup_shift.as_deref().unwrap_or("");
        // Old clients may send only the clock. A dated commitment must never
        // silently become undated when a different client updates the task.
        if pay.due_date.is_some() || pay.backup_shift.is_some() || !progress.due_date.is_empty() {
            if deadline_ms(date, due).is_none() {
                return Err(invalid("請指定完整的臺灣日期與追蹤時間，跨日請選次日。"));
            }
            if !valid_backup(shift, backup)
                || (state == "transfer" && backup == current)
            {
                return Err(invalid("請指定與目前及預定負責班別不同的代理人。"));
            }
        }
        progress.due_date = date.into();
        progress.backup_shift = backup.into();
        progress.due = due.into();
        progress.shift = shift.into();
        progress.owner = if state == "transfer" {
            task_owner(cs, task).to_owned()
        } else {
            format!("{shift}責任護理師")
        };
    }
    let history = cs.details.tracks.entry(id.into()).or_default();
    if history.len() >= 500 {
        return Err(invalid("本輪追蹤紀錄已達上限。"));
    }
    history.push(progress);
    Ok(())
}

/// 結案文字裡還沒有結果的那一句。已經寫出結果時，只看後面有沒有又說別的結果還在等。
/// 只認得常見說法，所以說明書也寫明沒有結果時不要按結案。
fn unfinished(text: &str) -> Option<&str> {
    const WAIT: &[&str] = &[
        "等候", "等待", "還在等", "仍在等", "正在等", "在等", "要等", "再等", "等報告", "等結果", "等放射", "等檢驗", "等通知", "還要",
        "待確認", "待追", "待回傳", "待回報", "待回覆", "待簽發", "待補登", "待通知", "待處理", "待查", "尚待", "仍待", "未結案",
        "明天才", "明天再", "明天出", "明日才", "明日再", "明早才", "明早再", "晚點", "晚一點", "稍後", "預計", "才會", "才有", "不會出", "還在跑", "還在做", "在判讀", "處理中",
        "檢驗中", "判讀中", "排隊", "延後", "再查", "再看", "再追", "繼續追", "續追", "大夜追", "大夜查", "沒消息", "沒下文", "查不到",
        "看不到", "不在系統", "沒人接", "無法查", "不知道", "不清楚", "pending", "Pending",
    ];
    const YET: [&str; 10] = ["尚未", "還沒", "還未", "仍未", "尚無", "還無", "仍無", "暫無", "目前無", "目前沒有"];
    // 只寫「未」「沒」時，後面要接結果或回報這類字才算。
    const NOT: [&str; 4] = ["沒有", "未", "沒", "無"];
    const COME: [&str; 16] = [
        "結果", "報告", "回傳", "回報", "回覆", "回來", "收到", "取得", "拿到", "簽發", "出具", "出來", "上傳", "登錄", "完成", "通知",
    ];
    let has = |part: &str, words: &[&str]| words.iter().any(|w| part.contains(w));
    // 說的是檢查結果。「已回報醫師」是通知人，不是結果回來了。
    let result = |part: &str| {
        has(part, &["報告", "結果", "判讀", "數值"])
            || has(part, &["回傳", "回報", "回覆", "出具", "簽發"]) && !has(part, &["醫師", "主管", "護理長", "家屬", "病人", "本人"])
    };
    let waits = |part: &str| {
        // 「不需等待」「病人還沒吃晚餐」不是在等結果。
        if has(part, &["不需", "不用", "不必", "無須", "無需", "毋須"]) || has(part, &["病人", "家屬", "本人"]) && !result(part) {
            return false;
        }
        let near = |at: usize| part[at..].chars().take(6).collect::<String>();
        // 「已補登尚未計入的尿量」說的是處理完的東西，「無明顯出血」「無結果異常」是結果。
        let fine = |after: &str| has(after, &["的", "異常", "特殊", "不適", "明顯", "其他"]);
        let said = |word: &str, need: &[&str]| {
            part.match_indices(word).any(|(at, _)| {
                let after = near(at + word.len());
                !fine(&after) && (need.is_empty() || has(&after, need))
            })
        };
        YET.iter().any(|w| said(w, &[]))
            || NOT.iter().any(|w| said(w, &COME))
            || has(part, WAIT)
            || ["未出", "未回", "沒回", "未到", "沒好"].iter().any(|w| part.ends_with(w))
    };
    let parts: Vec<(&str, String)> = text
        .split(['。', '，', '；', '、', '\n'])
        .map(|part| (part.trim(), part.chars().filter(|c| !c.is_whitespace()).collect::<String>()))
        .filter(|(_, part)| !part.is_empty())
        .collect();
    let part = match parts.iter().rposition(|(_, part)| result(part) && !waits(part)) {
        Some(at) => parts[at + 1..].iter().find(|(_, part)| result(part) && waits(part)),
        None => parts.iter().find(|(_, part)| waits(part)),
    };
    // 「已查詢」「OK」「同前」看不出查到什麼。
    const EMPTY: [&str; 25] = [
        "已", "了", "查詢", "詢問", "問", "打", "電話", "聯絡", "放射科", "檢驗科", "內視鏡室", "排程室", "單位", "完成", "處理", "好", "OK", "ok",
        "還是", "一樣", "同前", "無", "沒有", "未知", "目前",
    ];
    let left = EMPTY.iter().fold(text.to_owned(), |left, w| left.replace(w, ""));
    let thin = left.chars().filter(|c| c.is_alphanumeric()).count() < 2;
    part.map(|(raw, _)| *raw).or_else(|| thin.then(|| text.trim()))
}

pub fn finish_task(
    cs: &mut CaseState,
    id: &str,
    result: &str,
    stamp: &str,
) -> Result<(), AppError> {
    let history = cs.details.tracks.entry(id.into()).or_default();
    let last = history.last().cloned().unwrap_or_default();
    if last.state == "transfer" {
        return Err(invalid("待辦移交後須由下一班先確認接手。"));
    }
    if let Some(part) = unfinished(result) {
        return Err(invalid(format!(
            "結果仍待確認，「{part}」像是還沒有結果。有結果時，請寫出查到什麼。還沒有時，請選「等待外部結果」或「需再次追蹤」，留下接手班別與時間。"
        )));
    }
    history.push(Progress {
        state: "done".into(),
        note: result.into(),
        at: stamp.into(),
        ..last
    });
    Ok(())
}

pub fn validate_details(cs: &CaseState) -> bool {
    let keys = cs
        .tasks
        .iter()
        .map(|t| t.id.as_ref())
        .collect::<BTreeSet<_>>();
    if keys.len() != cs.tasks.len() {
        return false;
    }
    cs.details.tracks.iter().all(|(id, h)| {
        keys.contains(id.as_str())
            && !h.is_empty()
            && h.iter().all(|v| {
                matches!(
                    v.state.as_str(),
                    "working" | "waiting" | "followup" | "transfer" | "received" | "done"
                ) && ISO8601::parse_any_ms(&v.at).is_some()
                    && (v.due.is_empty() || ISO8601::is_clock(&v.due))
                    && ((v.due_date.is_empty() && v.backup_shift.is_empty())
                        || (deadline_ms(&v.due_date, &v.due).is_some()
                            && valid_backup(&v.shift, &v.backup_shift)))
            })
            && cs
                .tasks
                .iter()
                .any(|t| t.id == *id && t.done == h.last().is_some_and(|v| v.state == "done"))
    })
}

const PEOPLE: &[&str] = &[
    "先生", "小姐", "女士", "太太", "阿公", "阿嬤", "阿媽", "伯伯", "奶奶", "爺爺", "婆婆", "阿婆", "阿姨", "叔叔", "媽媽",
    "爸爸", "外婆", "外公", "舅舅", "姑姑", "大哥", "大姐", "大姊", "大叔", "大嬸", "伯母", "伯父", "夫人", "妹妹", "弟弟",
    "小妹", "小弟", "寶寶", "小朋友",
];
const STAFF: &[&str] = &[
    "護理師", "護理長", "醫師", "督導", "主任", "醫生", "護士", "藥師", "營養師", "社工", "社工師", "個管師", "個案管理師", "治療師",
    "復健師", "心理師", "技師", "專師", "組長", "院長", "檢驗師", "放射師", "照服員", "居服員", "藥劑師", "護理人員",
    "傳送員", "看護", "老師", "教授", "同學", "師傅", "學姊", "學姐", "學長", "學妹", "學弟", "阿長", "里長", "牧師", "NP",
    "VS", "CR",
];
/// 職稱前面的職級。「張主治醫師」的姓在職級前面。
const RANK: [&str; 11] = ["主治", "住院", "總", "值班", "專科", "實習", "代理", "副", "責任", "主責", "心理"];
const COMPOUND: [&str; 8] = ["歐陽", "司馬", "上官", "諸葛", "司徒", "皇甫", "張簡", "范姜"];
/// 很少出現在一般詞尾的姓。後面直接接稱謂，就當成姓名。
const PLAIN: &str = "陳林李王吳劉蔡楊鄭謝洪郭邱廖徐蘇莊呂蕭羅潘朱鍾彭詹胡沈盧梁趙柯翁魏孫戴范宋鄧杜傅侯曹薛丁卓阮董蔣姚馮歐姜汪鄒尤巫黎龔嚴韓袁童邵錢倪熊甘秦毛俞陸凃涂駱饒龎";
/// 也常是詞的最後一個字，例如「血糖高」「少許」「四周」「緊張」。
const MIXED: &str = "黃張許曾賴周葉江何高簡游施余顏方馬溫唐藍石古紀連程湯田康白鐘金夏柳顧雷萬關麥伍史塗辛龍";
/// 含有姓氏用字的常用詞。整個詞在稱謂前面，或稱謂前的字用它開頭，就不是姓名。
const WORDS: &[&str] = &[
    "任何", "如何", "為何", "有何", "何時", "何種", "何位", "何人", "何處", "何以", "何日", "何年", "何故", "何況", "對方",
    "院方", "雙方", "上方", "下方", "外方", "官方", "前方", "後方", "左方", "右方", "藥方", "處方", "地方", "警方", "校方",
    "各方", "一方", "我方", "配方", "方便", "方才", "方法", "方向", "方式", "方形", "感謝", "謝謝", "婉謝", "代謝", "答謝",
    "緊張", "主張", "擴張", "慌張", "誇張", "一張", "兩張", "紙張", "上周", "本周", "下周", "每周", "這周", "一周", "兩周",
    "隔周", "四周", "外周", "周一", "周二", "周三", "周四", "周五", "周六", "周日", "周末", "周邊", "周身", "周圍", "周全",
    "周詳", "周歲", "周期", "周轉", "室溫", "體溫", "低溫", "耳溫", "額溫", "腋溫", "肛溫", "水溫", "保溫", "降溫", "量溫",
    "太溫", "溫度", "溫水", "溫開", "溫毛", "溫熱", "溫差", "溫牛", "溫和", "溫柔", "上葉", "下葉", "中葉", "肺葉", "額葉",
    "茶葉", "葉克", "葉酸", "葉狀", "許多", "許可", "許久", "也許", "或許", "允許", "准許", "少許", "些許", "稍許", "石膏",
    "石頭", "石英", "結石", "膽石", "腎石", "黃疸", "黃色", "黃昏", "黃豆", "發黃", "蠟黃", "泛黃", "偏黃", "變黃", "蛋黃",
    "金黃", "淡黃", "馬上", "馬偕", "馬桶", "馬鈴", "馬尾", "施打", "施行", "施作", "施術", "施壓", "施用", "施測", "施藥",
    "施針", "施予", "施以", "設施", "措施", "實施", "曾經", "曾有", "曾請", "曾告", "曾通", "曾詢", "曾向", "曾帶", "未曾",
    "不曾", "簡單", "精簡", "湯藥", "湯匙", "湯麵", "湯品", "湯太", "魚湯", "雞湯", "喝湯", "連絡", "連續", "連同", "連日",
    "連假", "連接", "連到", "連帶", "連夜", "連一", "連二", "連兩", "連三", "連四", "連五", "接連", "白天", "白內", "白帶",
    "白色", "白血", "白粥", "白飯", "白蛋", "白開", "白袍", "白日", "蒼白", "蛋白", "泛白", "發白", "明白", "空白", "康復",
    "健康", "高年", "高階", "高級", "高危", "高風", "高血", "高燒", "高溫", "高壓", "高度", "高齡", "高興", "高敏", "高蛋",
    "高鈣", "高鉀", "高纖", "高氧", "高中", "高職", "偏高", "過高", "升高", "增高", "壓高", "糖高", "太高", "較高", "很高",
    "身高", "抬高", "墊高", "調高", "金屬", "金額", "金飾", "金戒", "金項", "現金", "夏天", "雷射", "鐘點", "分鐘", "點鐘",
    "秒鐘", "時鐘", "唐氏", "羅氏", "余氏", "顧問", "顧慮", "照顧", "看顧", "兼顧", "程度", "程序", "全程", "過程", "療程",
    "流程", "課程", "行程", "病程", "姜片", "江湖", "江邊", "幾何", "病童", "兒童", "學童", "幼童", "孩童", "童語", "童言",
    "童軍", "童年", "依賴", "信賴", "仰賴", "毛巾", "毛毯", "毛玻", "羽毛", "汗毛", "剃毛", "孫子", "孫女", "孫媳", "外孫",
    "顏面", "顏色", "柳橙", "柳丁", "布丁", "古早", "古銅", "古柯", "藍色", "藍光", "有關", "相關", "無關", "關於", "關心",
    "關切", "關注", "關懷", "膝關", "髖關", "開關", "機關", "病史", "敏史", "族史", "燕麥", "辛苦", "塗抹", "塗藥", "萬一",
    "龍鳳", "尼龍", "雲林", "士林", "樹林", "林口", "行李", "大陸", "陸籍", "陸續", "年紀", "世紀", "紀錄", "游泳", "鼻梁",
    "梁骨", "葛根", "洪亮", "杜絕", "康健", "余下", "沈默", "宋體", "丁等", "甘油", "熊貓", "錢包", "付錢",
    "黎明", "根湯", "色黃", "西林", "多謝", "高雄",
];

/// 疑似真人資料的一處：姓氏或姓名加稱謂、電話、證號或長串號碼。
struct Hit<'a> {
    at: usize,
    text: &'a str,
    /// 有把握的不能寫在說明欄。沒把握的只在稿件列出，由人判斷。
    sure: bool,
    number: bool,
}

/// 傳回原文中的片段，同一段文字裡的每一處都列出。沒有稱謂的姓名認不出來，仍靠人工留意。
pub fn personal_all(text: &str) -> Vec<String> {
    found(text).into_iter().map(|hit| hit.text.to_owned()).collect()
}

fn found(text: &str) -> Vec<Hit<'_>> {
    let mut out: Vec<Hit> = Vec::new();
    let titles = PEOPLE.iter().map(|t| (t, true)).chain(STAFF.iter().map(|t| (t, false)));
    for (title, person) in titles {
        for (at, _) in text.match_indices(title) {
            // 姓名和稱謂之間可能有空白。
            let (head, end) = (text[..at].trim_end_matches([' ', '　']), at + title.len());
            // 「高CRP」的 CR 不是住院醫師。
            if title.is_ascii() && text[end..].starts_with(|c: char| c.is_ascii_alphanumeric()) {
                continue;
            }
            let rank = RANK.iter().filter(|_| !person).find_map(|rank| head.strip_suffix(rank));
            let name = named(head, &text[end..]).or_else(|| named(rank?, &text[end..]));
            out.extend(name.map(|(start, sure)| Hit { at: start, text: &text[start..end], sure, number: false }));
        }
    }
    out.extend(titled(text));
    out.extend(numbers(text).into_iter().map(|(at, text, sure)| Hit { at, text, sure, number: true }));
    // 依原文順序列出，同一個稱呼只列一次。長的在前，「張主治醫師」不再另列「醫師」。
    out.sort_by_key(|hit| (hit.at, usize::MAX - hit.text.len()));
    let mut seen = std::collections::HashSet::new();
    let mut to = 0;
    out.retain(|hit| {
        let fresh = hit.at + hit.text.len() > to && seen.insert(hit.text);
        to = to.max(hit.at + hit.text.len());
        fresh
    });
    out
}

/// 稱謂前面是不是姓名。傳回姓氏的位置，和有沒有把握。
fn named(head: &str, after: &str) -> Option<(usize, bool)> {
    // 不會出現在名字裡的字，用來排除「施打後先生」這類斷句。
    const PARTICLES: &str = "時後的了會便打已未不與或及但而就也都再被把讓給從向到在是無沒要能應請將告知通詢問聯繫絡回報轉交由經科院班病房診療治責住護醫師長任督導值需須該每各此這那其他她它們多性度低提醒衛教協助陪測藥慮自己氏";
    // 這些字後面常接姓名。容易混淆的姓前面是這些字，或在句首，才算有把握。
    const LEADS: &str = "謝覆床洽須需要找跟電由請給向和與及對跟讓經依知絡繫會同的為是班治問告訴託找叫到科部院長位名師夜晚早午天後診組區站室樓房外另待等候因接排屬人者報代轉交認日剛電示醒助求夫婿妻父母兄弟姊姐妹子女媳友患案鄰居叔公婆孫姪甥介護責照按上煩才前次定蹤掛約鏡言主治科語東署籍哥兒太民偶工佐全病邊晨但另換有獲徵諮遵見返回看聽";
    let cjk = |c: char| ('一'..='鿿').contains(&c);
    // 由近到遠取五個字。第三個值是這個字前面有沒有空白，「王 大明 先生」也要認得。
    let mut before: Vec<(usize, char, bool)> = Vec::new();
    for (n, c) in head.char_indices().rev() {
        if let Some(last) = before.last_mut().filter(|last| matches!(c, ' ' | '　') && !last.2) {
            last.2 = true;
            continue;
        }
        before.push((n, c, false));
        if before.len() == 5 || !cjk(c) {
            break;
        }
    }
    let name = |size: usize| before[..size].iter().rev().map(|b| b.1).collect::<String>();
    let clean = |size: usize| before[..size].iter().all(|b| !PARTICLES.contains(b.1));
    let given = |size: usize| before[..size].iter().all(|b| cjk(b.1));
    for size in 2..=before.len().min(4) {
        if COMPOUND.iter().any(|c| name(size).starts_with(c)) && given(size) && clean(size - 2) {
            return Some((before[size - 1].0, true));
        }
    }
    // 「阿芬護理師」「阿明先生」。「阿公」「阿姨」是稱呼。分不出來，只列出。
    if before.len() > 1 && before[1].1 == '阿' && cjk(before[0].1) && !"公嬤媽姨伯婆祖長兄姊姐叔弟妹嫂舅姑爸母爹".contains(before[0].1) {
        return Some((before[1].0, false));
    }
    (1..=before.len().min(3)).rev().find_map(|size| {
        let (start, surname, gap) = before[size - 1];
        let (plain, mixed) = (PLAIN.contains(surname), MIXED.contains(surname));
        if !(plain || mixed) || !given(size) {
            return None;
        }
        let ahead = before.get(size).map(|b| b.1).filter(|c| !gap && cjk(*c));
        let joined: String = ahead.into_iter().chain([surname]).collect();
        if WORDS.iter().any(|w| *w == joined || name(size).starts_with(w)) {
            return None;
        }
        // 完整的三字姓名可以有「時中」「自強」這類字，其餘有這些字就是斷錯句。
        let opens = ahead.is_none();
        if !clean(size - 1) && !(size == 3 && opens && plain) {
            return None;
        }
        let leads = ahead.is_none_or(|c| LEADS.contains(c));
        let rest = after.split(['，', '。', '；', '\n']).next().unwrap_or_default();
        match surname {
            // 「連太太都認不得」的連不是姓。句首的「連先生」分不出來，只列出。
            '連' if size == 1 && rest.contains(['都', '也', '仍', '亦', '還']) => None,
            '連' if size == 1 && opens => Some((start, false)),
            // 「兒子顧阿公」的顧是動詞。
            '顧' if size == 1 => Some((start, false)),
            // 兩個字的名字前面還有別的字時，常常是斷錯句，例如「家屬想念奶奶」。
            _ if size == 2 => (leads || plain && ahead.is_none()).then_some((start, true)),
            _ if size == 3 => (leads || plain).then_some((start, true)),
            _ => Some((start, plain || leads)),
        }
    })
}

/// 稱謂寫在前面：「Dr. Chen」「Mr.王」「VS 陳」「姓名：王大明」「護理師陳美玲交班」。
fn titled(text: &str) -> Vec<Hit<'_>> {
    let mut out = Vec::new();
    let han = |c: char| ('一'..='鿿').contains(&c);
    for (at, _) in text.char_indices().filter(|(_, c)| c.is_ascii_alphabetic()) {
        if text[..at].ends_with(|c: char| c.is_ascii_alphanumeric()) {
            continue;
        }
        let size = text[at..].find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(text.len() - at);
        let (word, tail) = (&text[at..at + size], &text[at + size..]);
        let doctor = word.eq_ignore_ascii_case("dr") || word.eq_ignore_ascii_case("doctor");
        if !doctor && !["Mr", "Mrs", "Ms", "VS", "CR", "R1", "R2", "R3", "R4", "R5"].contains(&word) {
            continue;
        }
        // 「洪Dr.」。
        if let Some((start, sure)) = named(&text[..at], tail).filter(|_| doctor) {
            out.push(Hit { at: start, text: &text[start..at + size], sure, number: false });
            continue;
        }
        let rest = tail.trim_start_matches(['.', ' ']);
        let from = text.len() - rest.len();
        let latin = rest.find(|c: char| !(c.is_ascii_alphabetic() || c == '-')).unwrap_or(rest.len());
        // 「Dr. Order」「Dr. ICU」不是人名。
        let word_ = rest[..latin].to_ascii_lowercase();
        let other = ["order", "round", "on", "note", "visit", "call", "said", "icu", "er", "ent", "opd"].contains(&word_.as_str())
            || latin > 0 && rest[..latin].chars().all(|c| c.is_ascii_uppercase());
        if let Some(c) = rest.chars().next().filter(|c| PLAIN.contains(*c)) {
            out.push(Hit { at, text: &text[at..from + c.len_utf8()], sure: true, number: false });
        } else if (doctor || word.starts_with('M')) && rest.starts_with(|c: char| c.is_ascii_uppercase()) && latin > 1 && !other {
            out.push(Hit { at, text: &text[at..from + latin], sure: true, number: false });
        } else if doctor && latin > 2 && !other {
            out.push(Hit { at, text: &text[at..from + latin], sure: false, number: false });
        }
    }
    // 稱謂後面接大姓加兩個字。分不出是不是姓名，只在稿件列出。
    for title in STAFF.iter().filter(|t| t.chars().all(han)).chain(&["姓名", "聯絡人"]) {
        for (at, _) in text.match_indices(title) {
            let tail = &text[at + title.len()..];
            let rest = tail.trim_start_matches(['：', ':', ' ', '　']);
            let field = ["姓名", "聯絡人"].contains(title);
            let marked = tail.starts_with(['：', ':']) || field && tail.starts_with([' ', '　']);
            let name: Vec<char> = rest.chars().take(3).collect();
            let next = rest.chars().nth(3);
            let ends = next.is_none_or(|c| !han(c) || "已來交說表於會將在為到訪評協查看換陪追請".contains(c));
            let whole: String = name.iter().collect();
            if name.len() == 3 && PLAIN.contains(name[0]) && name.iter().all(|c| han(*c)) && ends
                && (marked || title.chars().count() > 1 && !field)
                && !WORDS.iter().any(|w| whole.starts_with(w)) && !STAFF.iter().chain(PEOPLE).any(|t| whole.ends_with(t))
            {
                let end = text.len() - rest.len() + whole.len();
                out.push(Hit { at, text: &text[at..end], sure: marked, number: false });
            }
        }
    }
    out
}

/// 電話與證號，附原文位置，以及有沒有把握。只認下面列出的寫法，先找有把握的，剩下的才找看起來像的。
/// 有把握的不能保留。沒把握的若是來源原有的編號，寫明是什麼就能留。來源沒有的數字另由 critical.rs 擋下。
fn numbers(text: &str) -> Vec<(usize, &str, bool)> {
    let digit = |c: char| c.is_ascii_digit() || ('０'..='９').contains(&c);
    // 先取出每一段連續數字：起訖位置，和換成半形的內容。
    let mut runs: Vec<(usize, usize, String)> = Vec::new();
    for (at, c) in text.char_indices().filter(|(_, c)| digit(*c)) {
        let half = if c.is_ascii() { c } else { char::from_u32(c as u32 - 0xFEE0).unwrap_or(c) };
        match runs.last_mut().filter(|run| run.1 == at) {
            Some(run) => {
                run.1 += c.len_utf8();
                run.2.push(half);
            }
            None => runs.push((at, at + c.len_utf8(), half.into())),
        }
    }
    let clock = |s: &str| s.len() == 4 && s <= "2400" && &s[2..] < "60";
    let year = |s: &str| s.len() == 4 && ("1900".."2100").contains(&s);
    let round = |s: &str| s.ends_with("00") || s.ends_with("50");
    let quarter = |s: &str| clock(s) && ["00", "15", "30", "45"].contains(&&s[2..]);
    // 緊接在「電話」「手機」後面的數字不當成時段。「已電話通知家屬 1400-1600 會客」的電話是動作。
    let called = |at: usize| {
        let near = text[..at].trim_end_matches([' ', '　', '：', ':', '（', '(', '為', '是', '號', '碼']);
        ["電話", "市話", "手機", "專線", "家用", "住家", "Tel", "tel", "TEL"].iter().any(|w| near.ends_with(w))
    };
    // 從第 `at` 段起連續 `size` 段：合起來的數字、各段內容、長度、第一個間隔。中間只能隔一小段連接符號。
    let join = |at: usize, size: usize, marks: &str| {
        // 「12/09 0800」的 09 是日期。
        let day = text[..runs.get(at)?.0].strip_suffix(['/', '-', '－']).is_some_and(|t| t.ends_with(digit));
        if day && runs[at].2.len() < 3 {
            return None;
        }
        let parts: Vec<&str> = runs.get(at..at + size)?.iter().map(|run| run.2.as_str()).collect();
        let gaps: Vec<&str> = runs[at..at + size].windows(2).map(|w| &text[w[0].1..w[1].0]).collect();
        let near = |gap: &&str| gap.chars().count() <= 3 && gap.chars().all(|c| c.is_whitespace() || marks.contains(c));
        let lens: Vec<usize> = parts.iter().map(|part| part.len()).collect();
        let first = gaps.first().copied().unwrap_or_default();
        let blank = gaps.iter().all(|gap| gap.trim().is_empty());
        gaps.iter().all(near).then(|| (parts.concat(), parts, lens, first, blank))
    };
    const DASH: &str = "-－–—‐−";
    const TIGHT: &str = "-－–—‐−.．()（）";
    const LOOSE: &str = "-－–—‐−.．()（）/／_・·~～,，、";
    // 市話：臺灣現有的區碼，接不是 0 開頭的號碼。「床號」後面的不是區碼，日期裡的也不是。
    // 回傳區碼後面有沒有連字號或括號。
    const AREA: [&str; 17] = [
        "02", "03", "037", "04", "049", "05", "06", "07", "070", "08", "080", "0800", "0809", "082", "0826", "0836", "089",
    ];
    let landline = |at: usize, size: usize| {
        let (all, parts, lens, first, _) = join(at, size, TIGHT)?;
        let (net, free) = (parts[0] == "070", matches!(parts[0], "0800" | "0809"));
        let total = if net { 11..=11 } else { 9..=10 };
        let shape = matches!(lens[1..], [5..=8] | [3 | 4, 3 | 4]) && total.contains(&all.len());
        let before = &text[..runs[at].0];
        let head = before.trim_end_matches([' ', '　', '(', '（', '：', ':']);
        let bed = head.ends_with("床號") || head.ends_with("床位") || head.strip_suffix('床').is_some_and(|h| !h.trim_end().ends_with(digit));
        if !AREA.contains(&parts[0]) || !shape || bed || before.ends_with(['-', '－', '/']) || parts[1].starts_with('0') && !free {
            return None;
        }
        let said = called(runs[at].0);
        let bracket = before.ends_with(['(', '（']) && first.starts_with([')', '）']);
        let coded = said || free || first.contains(|c| "-－–—‐−)）".contains(c));
        // 「03 2000-2300」是床號接時段，「07-2030-2230」是日期接時段。寫成「(02)2311-1531」就是電話。
        let pair = parts.len() == 3 && parts[1..].iter().all(|part| clock(part));
        let shift = pair && (parts[1].starts_with('1') || parts[1..].iter().all(|part| quarter(part)) && parts[1] < parts[2]);
        let split = if coded { shift } else { pair || real_date(parts[1]) };
        (net || said || bracket || !split).then_some(coded)
    };
    // 日期接時間的紀錄編號，例如 202612280800。
    let stamp = |s: &str| {
        let day = |n: usize| s.len() > n && real_date(&s[..n]) && clock(&s[n..n + 4]);
        s.len() == 12 && day(8) || s.len() == 11 && day(7) || s.len() == 14 && day(8) && &s[12..] < "60"
    };
    // 後面接單位的是數值，例如「1000000 CFU」。
    let measured = |at: usize| {
        let after = text[runs[at].1..].trim_start();
        !runs[at].2.starts_with('0') && ["CFU", "cfu", "copies", "U", "IU", "單位", "個", "萬", "/", "unit", "cell"].iter().any(|u| after.starts_with(u))
    };
    // 證號是單獨一個英文字母接九碼。「BP 128/76 1430」「HR 110 108 112」的字母是項目名稱。
    let letter = |at: usize| {
        let latin = |c: char| c.is_ascii_alphabetic() || ('Ａ'..='Ｚ').contains(&c);
        let head = &text[..runs[at].0];
        let near = head.trim_end_matches(['-', ' ']);
        let alone = near.strip_suffix(latin).is_some_and(|t| !t.ends_with(|c: char| latin(c) || c == '/'));
        let said = ["證", "號", "ID", "ＩＤ"].iter().any(|w| near.trim_end_matches(latin).trim_end().ends_with(w));
        alone && (head.len() == near.len() || said)
    };
    let sure = |at: usize| {
        (1..=5).rev().find(|&size| {
            let Some((all, parts, lens, _, blank)) = join(at, size, LOOSE) else { return false };
            let most = lens.iter().max().copied().unwrap_or_default();
            // 常見的分法才算，免得把一串時間或「0900-1500 60 ml」當成手機。前面寫了「手機」就不管怎麼分。
            let said = called(runs[at].0);
            let comma = text[runs[at].0..runs[at + size - 1].1].contains([',', '，', '、']);
            let usual = matches!(lens[..], [10] | [4, 6] | [4, 3, 3] | [2, 8] | [2, 4, 4] | [3, 3, 4] | [4, 2, 4] | [4, 4, 2]);
            let split = lens[..] == [4, 2, 2, 2] && !blank;
            let times = parts.iter().filter(|part| clock(part)).count() > 1;
            let mobile = all.starts_with("09") && all.len() == 10 && (said || !comma && most > 2 && (usual || split) && !times);
            let abroad = (11..=13).contains(&all.len()) && all.starts_with("886") && (text[..runs[at].0].ends_with(['+', '＋']) || all.starts_with("8869"));
            // 英文字母接九碼是證號，分段寫也算。
            let card = letter(at) && all.len() == 9 && all.starts_with(['1', '2', '8', '9']) && size < 4 && !comma;
            let insured = lens[..] == [4, 4, 4] && all.starts_with("0000");
            let long = size == 1 && all.len() >= 7 && !real_date(&all) && !stamp(&all) && !measured(at);
            let abroad = abroad && !comma;
            abroad || mobile || card || insured || long || size < 4 && landline(at, size) == Some(true)
        })
    };
    // 沒有區碼的「2345-6789」。「2000-2500 ml」「1998-2005」「0800-1600」是範圍或時段。
    let short = |at: usize| {
        let (all, parts, lens, first, _) = join(at, 2, DASH)?;
        let after = text[runs[at + 1].1..].trim_start().chars().next();
        let unit = after.is_some_and(|c| c.is_ascii_alphabetic() || "毫公大卡元步年月日人次升克西%％".contains(c));
        let range = parts.iter().all(|p| clock(p)) || parts.iter().all(|p| year(p)) || parts.iter().all(|p| round(p)) || real_date(&all);
        let said = called(runs[at].0);
        (matches!(lens[..], [3 | 4, 4]) && (said || first.contains(|c| DASH.contains(c)) && !range) && !unit).then_some(2)
    };
    let mut out: Vec<(usize, usize, bool)> = Vec::new();
    for (certain, find) in [(true, &sure as &dyn Fn(usize) -> Option<usize>), (false, &|at| (2..=3).rev().find(|&n| landline(at, n).is_some()).or_else(|| short(at)))] {
        let mut at = 0;
        while at < runs.len() {
            let free = |size: &usize| out.iter().all(|(from, to, _)| at + size <= *from || at >= *to);
            match find(at).filter(free) {
                Some(size) => {
                    // 寫了「電話」的短號碼也算有把握。
                    out.push((at, at + size, certain || called(runs[at].0)));
                    at += size;
                }
                None => at += 1,
            }
        }
    }
    let mut out: Vec<_> = out.into_iter().map(|(from, to, certain)| (runs[from].0, &text[runs[from].0..runs[to - 1].1], certain)).collect();
    // 用國字寫的號碼，中間可以有空白或連字號。
    let han = |c: char| "零〇一二三四五六七八九".contains(c);
    let mut rest = text;
    while let Some(at) = rest.find(han) {
        let from = text.len() - rest.len() + at;
        let size = text[from..].find(|c| !(han(c) || matches!(c, ' ' | '-' | '－'))).unwrap_or(text.len() - from);
        let whole = text[from..from + size].trim_end_matches([' ', '-', '－']);
        if whole.chars().filter(|c| han(*c)).count() >= 7 {
            out.push((from, whole, true));
        }
        rest = &text[from + size.max(3)..];
    }
    out
}

/// 西元八碼或民國七碼，而且真的有這一天。出生日期也會這樣寫。
fn real_date(s: &str) -> bool {
    let (year, day) = s.split_at(s.len().saturating_sub(4));
    let year = match (year.len(), year.parse::<u32>()) {
        (4, Ok(y)) if (1900..2100).contains(&y) => y,
        (3, Ok(y)) if (1..200).contains(&y) => y + 1911,
        _ => return false,
    };
    let (Ok(month), Ok(day)) = (day[..2].parse::<usize>(), day[2..].parse::<u32>()) else { return false };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    month.checked_sub(1).and_then(|m| days.get(m)).is_some_and(|last| (1..=*last).contains(&day))
}

/// 有把握的第一處。說明欄只憑這個退回，沒把握的不擋。
pub fn personal(text: &str) -> Option<String> {
    found(text).into_iter().find(|hit| hit.sure).map(|hit| hit.text.to_owned())
}

/// 只留稱謂，名字用圈代替。稱謂寫在前面的也一樣。
fn masked(hit: &str) -> String {
    let own = |t: &&&str| hit.ends_with(**t);
    let title = PEOPLE.iter().chain(STAFF).filter(own).max_by_key(|t| t.len());
    if let Some(title) = title {
        let name = hit[..hit.len() - title.len()].trim_end();
        return format!("{}{title}", "○".repeat(name.chars().count()));
    }
    let front = STAFF.iter().chain(&["姓名", "聯絡人"]).filter(|t| hit.starts_with(**t)).max_by_key(|t| t.len());
    match front {
        Some(title) => format!("{title}○○○"),
        None => {
            let word: String = hit.chars().take_while(char::is_ascii_alphanumeric).collect();
            if word.is_empty() { "○Dr".into() } else { format!("{word} ○○○") }
        }
    }
}

/// 說明欄被退回時的提示。
pub fn personal_hint(text: &str) -> Option<String> {
    personal_hint_beside(text, "")
}

/// 同上。稿件已經列出的稱呼可以在依據裡引用，例如「P01 高氧治療師是職稱」。號碼不行。
pub fn personal_hint_beside(text: &str, draft: &str) -> Option<String> {
    let listed = personal_all(draft);
    let hit = found(text).into_iter().find(|hit| hit.sure && (hit.number || !listed.iter().any(|own| own == hit.text)))?;
    Some(if hit.number {
        "說明裡有電話或 7 位以上的號碼。電話和證號請拿掉，或只留末三碼。數值請加單位或千分位，時段請寫成 14:00-16:00。".into()
    } else {
        format!("說明裡有「{}」，像是真人姓名。請改寫床號或職稱。不是姓名時，請換個說法再送出。", masked(hit.text))
    })
}

/// 電話和證號寫理由也不能留。
const NO_NUMBER: &str = "號碼不能保留，請刪除";
const MAYBE_NUMBER: &str = "是電話請刪除，是來源原有的編號請寫明是什麼";
const ADVICE: [&str; 6] = [
    "，是電話請刪除，是來源原有的編號請寫明是什麼",
    "。請刪除，或寫明依據",
    "。請寫由誰、何時查證",
    "，請改用職稱或關係，例如責任護理師、家屬",
    "。請換成具體狀態",
    "，號碼不能保留，請刪除",
];

/// 給接班者看的項目，拿掉寫給交班者的處理提示。
pub fn without_advice(item: &str) -> &str {
    // 代碼選錯的那一項，提示寫了該附哪個代碼。
    let item = item.strip_suffix("，或寫明依據").and_then(|item| item.rsplit_once("。請")).map_or(item, |(item, _)| item);
    ADVICE.iter().find_map(|tail| item.strip_suffix(tail)).unwrap_or(item)
}

/// 用詞要由人處理才能發布。姓名改用職稱或關係，含糊說法須問清楚或標待確認。
fn wording(fields: &[String; 5], sources: &[SourceRecord]) -> Vec<String> {
    const VAGUE: [&str; 9] = [
        "老樣子", "跟之前一樣", "跟上次一樣", "同前班", "那個情況", "差不多啦", "注意一下", "再看看",
        "怪怪的",
    ];
    let mut out = Vec::new();
    for (part, spec) in fields.iter().zip(&isbar::SECTIONS) {
        let body = plain(part, sources);
        for hit in found(&body) {
            // 這份清單會留在紀錄裡，姓名只寫遮蔽後的稱呼，號碼只寫末三碼。
            let (kind, shown, advice) = if hit.number {
                let digits: Vec<char> = hit.text.chars().filter(|c| c.is_numeric() || "零〇一二三四五六七八九".contains(*c)).collect();
                let last: String = digits[digits.len().saturating_sub(3)..].iter().collect();
                let kind = if hit.sure { ("電話或證號", NO_NUMBER) } else { ("看起來像電話", MAYBE_NUMBER) };
                (kind.0, format!("末三碼 {last}"), kind.1)
            } else {
                ("疑似真人姓名", masked(hit.text), "請改用職稱或關係，例如責任護理師、家屬")
            };
            out.push(format!("P{:02}　{} 欄　{kind}「{shown}」，{advice}", out.len() + 1, spec.code));
        }
        // 寫出是哪一句，依據才不會配到另一句「再看看」。
        let vague = |part: &&str| VAGUE.iter().any(|w| part.contains(w));
        let mut seen = BTreeSet::new();
        for said in body.split(['，', '。', '；', ',', ';']).map(str::trim).filter(vague).filter(|said| seen.insert(*said)) {
            out.push(format!("V{:02}　{} 欄　「{said}」說得不清楚。請換成具體狀態", out.len() + 1, spec.code));
        }
    }
    out
}

/// 預列的必要事實中，稿件沒有照原文寫出並引用的項目。
fn missing_facts(id: CaseId, cs: &CaseState) -> Vec<usize> {
    let fx = crate::workflow::Workflow::fixtures().fixture(id);
    // 換標點不算改。
    let normalized = |text: &str| critical::tidy(text).replace(['、', '；'], "，");
    let Some(fields) = isbar::parse(&cs.draft) else {
        return Vec::new();
    };
    let found = |fact: &crate::RequiredFact| {
        let needle = normalized(&fact.fact);
        let source = cs.sources.iter().find(|s| s.id == fact.source_id);
        fields.iter().any(|field| {
            // 寫在待確認行的不算已經交代。
            let field = critical::known(field);
            normalized(&field).contains(&needle)
                && source.is_some_and(|s| field.contains(&source_token(s)))
        })
    };
    (0..fx.required.len()).filter(|&i| !found(&fx.required[i])).collect()
}

pub fn needs_review(id: CaseId, cs: &CaseState) -> Vec<String> {
    let required = &crate::workflow::Workflow::fixtures().fixture(id).required;
    missing_facts(id, cs)
        .into_iter()
        .map(|i| format!("F{:02}　{}　{}", i + 1, required[i].source_id, required[i].fact))
        .collect()
}

/// 發布前待處理的全部項目。必要事實之外，也列出改寫過的敘述、來源沒有的句子、待確認的事、疑似姓名與含糊說法。
pub fn pending(id: CaseId, cs: &CaseState) -> Vec<String> {
    let required = &crate::workflow::Workflow::fixtures().fixture(id).required;
    let covered: Vec<_> = missing_facts(id, cs).into_iter().map(|i| &required[i]).collect();
    let mut out = needs_review(id, cs);
    let Some(fields) = isbar::parse(&cs.draft) else {
        return out;
    };
    if let Some(found) = critical::review(id, cs, &fields, &covered) {
        // 必要事實要逐字相同，題庫的舊紀錄也這樣算。字都在、只多一個停頓時，直接說差在哪裡。
        let intact = critical::intact(&fields, &cs.sources);
        for ((item, now), fact) in out.iter_mut().zip(&found.facts).zip(&covered) {
            let same = || intact.iter().any(|(src, text)| cs.sources[*src].id == fact.source_id && text.contains(&critical::tidy(&fact.fact)));
            let now = if now.is_empty() && same() { "字都一樣，只多了停頓或換行，拿掉就不必寫依據" } else { now };
            if !now.is_empty() {
                item.push_str(&format!("。{now}"));
            }
        }
        out.extend(found.items);
    }
    out.extend(wording(&fields, &cs.sources));
    out
}

pub fn contradictions(cs: &CaseState) -> Vec<String> {
    let mut out = Vec::new();
    // 待確認行另外列成 Q，由交班者寫誰去查，不在這裡判斷。
    let t = plain(&critical::known(&cs.draft), &cs.sources);
    let has = |v: &str| cs.sources.iter().any(|s| s.text.contains(v));
    if (has("過敏欄記載") || has("過敏欄仍待核對"))
        && ["無過敏", "無已知過敏", "否認過敏", "沒有過敏"]
            .iter()
            .any(|s| t.contains(s))
    {
        out.push("過敏敘述與來源不符，請回查原紀錄。".into());
    }
    // 「檢查結果看起來正常」這類中間夾字的寫法也算。衛教、溝通的結果不是檢查報告。
    let normal = |text: &str| -> Option<String> {
        let judged = |part: &&str| {
            let part: String = part.chars().filter(|c| !c.is_whitespace()).collect();
            ["結果", "報告"].iter().any(|word| {
                part.match_indices(word).any(|(at, _)| {
                    let after: String = part[at..].chars().skip(2).take(6).collect();
                    let talk = ["衛教", "溝通", "討論", "協調", "教導", "訓練"].iter().any(|w| part[..at].ends_with(w));
                    !talk && (after.contains("正常") || after.contains("良好"))
                })
            })
        };
        text.split(['。', '，', '、', '；', '\n']).map(str::trim).find(judged).map(str::to_owned)
    };
    let waiting = [
        "待回傳", "尚未回傳", "尚未回報", "尚未簽發", "仍待回傳", "待回報", "尚待紀錄", "尚未登錄", "尚待讀取",
        "尚待量讀", "尚未回覆", "尚未計入", "尚未出具", "仍待回報", "尚未送回", "待通知",
    ];
    // 來源自己寫正常的不算。
    let judged = normal(&t).filter(|_| !cs.sources.iter().any(|s| normal(&s.text).is_some()));
    // 「報告已回傳」由逐句對照擋下，照訊息改寫成「待確認」時才寫得進去。
    if let Some(said) = judged.filter(|_| waiting.iter().any(|s| has(s))) {
        out.push(format!("來源仍在等待結果，請更正「{said}」這類結果判讀的敘述。"));
    }
    if let Some(fields) = isbar::parse(&cs.draft) {
        let r = plain(&critical::known(&fields[4]), &cs.sources);
        if cs.tasks.iter().any(|task| !task.done)
            && [
                "已結案",
                "已完成待辦",
                "所有待辦已完成",
                "無需追蹤",
                "不需追蹤",
            ]
            .iter()
            .any(|phrase| r.contains(phrase))
        {
            out.push("仍有未結事項，請更正 R 欄的完成狀態。".into());
        }
        let Some(cid) = cs
            .sources
            .first()
            .and_then(|src| CaseId::parse(&src.case_id))
        else {
            return out;
        };
        for fact in &crate::workflow::Workflow::fixtures().fixture(cid).required {
            let source = cs.sources.iter().find(|s| s.id == fact.source_id);
            if let Some(src) = source {
                for (part, spec) in fields.iter().zip(&isbar::SECTIONS) {
                    if part.contains(fact.fact.as_ref()) && !part.contains(&source_token(src)) {
                        out.push(format!(
                            "{} 欄提到「{}」，請補上對應的 {}。",
                            spec.code, fact.fact, src.id
                        ));
                    }
                }
            }
        }
    }
    out
}
