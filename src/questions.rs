//! A reply, a reader's decision and a signed handoff are separate events.
//! Only the most recent published version can be accepted. Previously signed
//! versions and scope-filtered views remain readable without this optional state.
use crate::{
    clinical::{self, invalid, Progress},
    workflow::ActionPayload,
    AppError, CaseId, CaseState, Phase, QuestionItem, TaskItem, ISO8601,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow::Owned;

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Decision {
    pub confirmed_version: usize,
    pub reason: String,
    pub prior_replies: Vec<(String, String)>,
    pub escalation: String,
    pub release_version: usize,
    pub release_note: String,
    // Plan first, then create a real task atomically when the receiver signs.
    pub plan: Option<Progress>,
    pub task: String,
    /// 承接時確認過的問與答。之後撤回更正時，執行者仍看得到這件待辦原本在問什麼。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agreed: Option<(String, String)>,
}

impl Decision {
    pub fn blocked(&self, version: usize) -> bool {
        !self.escalation.is_empty() && self.release_version != version
    }

    fn current(&self, version: usize) -> bool {
        self.confirmed_version == version && !self.blocked(version) && substantiated(&self.reason)
    }
}

// This rejects bare acknowledgements. Interpreting a reply still requires a
// clinical reviewer. Do not equate a character count with semantic correctness.
pub fn substantive_reply(text: &str) -> bool {
    let compact = text
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>();
    !compact.is_empty()
        && !matches!(
            compact.to_ascii_lowercase().as_str(),
            "ok" | "收到"
                | "已收到"
                | "好"
                | "好的"
                | "了解"
                | "已了解"
                | "知道了"
                | "知道"
                | "謝謝"
                | "收到謝謝"
                | "已讀"
                | "已確認"
                | "已核對"
                | "確認"
                | "是"
                | "否"
        )
}

pub fn substantiated(text: &str) -> bool {
    text.chars().filter(|c| c.is_alphanumeric()).count() >= 4 && substantive_reply(text)
}

fn decided(cs: &CaseState, q: &QuestionItem) -> bool {
    if q.answer.trim().is_empty() {
        return false;
    }
    // No H3 confirmation was captured on older, already accepted rounds.
    if cs.versions.is_empty() || matches!(cs.phase, Phase::Done | Phase::Tasks) {
        return true;
    }
    cs.details
        .question_decisions
        .get(&q.id)
        .is_some_and(|d| d.current(cs.versions.len()) && substantive_reply(&q.answer))
}

pub fn open(cs: &CaseState, q: &QuestionItem) -> bool {
    !decided(cs, q)
}

pub fn pending(cs: &CaseState) -> usize {
    cs.questions.iter().filter(|q| open(cs, q)).count()
}

/// 已發布、還沒承接的床卡在誰手上。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wait {
    /// 重大疑點，等教學管理者查核。
    Admin,
    /// 等交班者回覆。
    Giver,
    /// 有回覆了，等接班者確認。
    Receiver,
    /// 沒有未解的疑點，可以簽認。
    Nobody,
}
/// 這一題現在輪到誰。
pub(crate) fn turn(cs: &CaseState, q: &QuestionItem) -> Wait {
    let blocked = cs.details.question_decisions.get(&q.id).is_some_and(|d| d.blocked(cs.versions.len()));
    if !blocked && !open(cs, q) {
        Wait::Nobody
    } else if q.answer.trim().is_empty() {
        // 還沒有回覆時，主管也沒有東西可以查核。
        Wait::Giver
    } else if blocked && substantive_reply(&q.answer) {
        Wait::Admin
    } else {
        // 只答「收到」時，要由接班者請對方補充，交班者才能再寫。
        Wait::Receiver
    }
}
/// 交班者送出回覆後的說明。修訂中的稿要先重新發布，重大疑點要先由主管查核，不能都說等接班者。
pub(crate) fn replied(cs: &CaseState, id: &str) -> &'static str {
    let next = cs.questions.iter().find(|q| q.id.as_str() == id).map(|q| turn(cs, q));
    if cs.phase == Phase::Review {
        "已儲存回覆。這份稿正在修訂，重新發布後接班者才看得到。"
    } else if next == Some(Wait::Admin) {
        "已送出回覆。這一題要由教學管理者查核，查核前仍暫停承接。"
    } else {
        "已送出回覆，等接班者查看。內容列在下面的「交接疑點與回覆」。"
    }
}
/// 整床輪到誰。好幾題時，先講最急的那一方。
pub(crate) fn waiting(cs: &CaseState) -> Wait {
    let all: Vec<_> = cs.questions.iter().map(|q| turn(cs, q)).collect();
    [Wait::Admin, Wait::Giver, Wait::Receiver].into_iter().find(|w| all.contains(w)).unwrap_or(Wait::Nobody)
}

pub fn valid(cs: &CaseState) -> bool {
    let n = cs.versions.len();
    let closed = matches!(cs.phase, Phase::Tasks | Phase::Done);
    let decisions = &cs.details.question_decisions;
    if decisions.is_empty() {
        return true;
    }
    if closed && cs.questions.len() != decisions.len() {
        return false;
    }
    let mut linked = std::collections::BTreeSet::new();
    decisions.iter().all(|(id, d)| {
        let Some(q) = cs.questions.iter().find(|q| q.id == *id) else {
            return false;
        };
        if d.confirmed_version > n
            || d.release_version > n
            || d.release_version != 0
                && (d.escalation.is_empty() || !substantiated(&d.release_note))
            || closed && !d.current(n)
            || d.confirmed_version == n && (!substantive_reply(&q.answer) || !d.current(n))
        {
            return false;
        }
        let Some(plan) = &d.plan else {
            return d.task.is_empty();
        };
        if !plan_ok(plan) {
            return false;
        }
        if d.task.is_empty() {
            return !closed;
        }
        linked.insert(&d.task)
            && cs.tasks.iter().any(|t| t.id == d.task)
            && cs
                .details
                .tracks
                .get(&d.task)
                .is_some_and(|rows| rows.first() == Some(plan))
    })
}

fn plan_ok(p: &Progress) -> bool {
    p.state == "followup"
        && substantiated(&p.note)
        && matches!(p.shift.as_str(), "白班" | "小夜班" | "大夜班")
        && p.owner == format!("{}責任護理師", p.shift)
        && clinical::valid_backup(&p.shift, &p.backup_shift)
        && clinical::deadline_ms(&p.due_date, &p.due).is_some()
        && ISO8601::parse_any_ms(&p.at).is_some()
}

pub fn decide(
    item: &mut CaseState,
    pay: &ActionPayload,
    release: bool,
    stamp: &str,
) -> Result<(&'static str, String), AppError> {
    let version = item.versions.len();
    let id = pay.id.as_deref().unwrap_or("");
    let note = pay.text.as_deref().unwrap_or("").trim();
    if !substantiated(note) || note.chars().count() > 1200 {
        return Err(invalid(
            "請用 4 至 1200 字說明核對依據、待查事項或需補充的內容。",
        ));
    }
    let q = item
        .questions
        .iter_mut()
        .find(|q| q.id == id)
        .ok_or_else(|| invalid("請選取本床的交接疑點。"))?;
    let d = item
        .details
        .question_decisions
        .entry(id.to_string())
        .or_default();
    let details = format!("第 {version} 版 · {id} · {note}");
    if release {
        if !d.blocked(version) || !substantive_reply(&q.answer) {
            return Err(invalid("僅能覆核本版已升級且已有具體回覆的疑點。"));
        }
        d.release_version = version;
        d.release_note = note.to_owned();
        item.read = false;
        item.details.new_answer = true;
        return Ok(("管理者覆核重大疑點", details));
    }

    let key = pay.key.as_deref().unwrap_or("");
    let mut detail = details;
    let label = match key {
        "return" => {
            if q.answer.is_empty() {
                return Err(invalid("此疑點已在等待交班者回覆。"));
            }
            detail = format!("{detail} · 前次回覆 {}", q.answer);
            d.prior_replies
                .push((std::mem::take(&mut q.answer), note.to_owned()));
            q.answered_by = None;
            d.release_version = 0;
            d.release_note.clear();
            item.read = false;
            "請交班者補充說明"
        }
        "escalate" => {
            if d.blocked(version) {
                return Err(invalid("此疑點已送管理者覆核。"));
            }
            d.escalation = note.to_owned();
            d.release_version = 0;
            d.release_note.clear();
            item.read = false;
            "重大疑點升級待覆核"
        }
        "confirm" | "followup" => {
            if d.blocked(version) {
                return Err(invalid("請先由教學管理者查明本版重大疑點。"));
            }
            if !substantive_reply(&q.answer) {
                return Err(invalid(
                    "缺少具體回覆。請交班者補充依據，單純回覆收到不能解除疑點。",
                ));
            }
            if !item.read {
                return Err(invalid("請先閱讀本版交班稿及最新回覆。"));
            }
            if d.current(version) {
                return Err(invalid("本版已登錄此題的接班決定。"));
            }
            if key == "followup" {
                if !d.escalation.is_empty() {
                    return Err(invalid("重大疑點須先明確解除，無法只轉待辦。"));
                }
                if !d.task.is_empty() {
                    return Err(invalid("此題已有追蹤單，請先核對原單狀態。"));
                }
                let shift = pay.shift.clone().unwrap_or_default();
                let plan = Progress {
                    state: "followup".into(),
                    owner: format!("{shift}責任護理師"),
                    shift,
                    due: pay.due.clone().unwrap_or_default(),
                    due_date: pay.due_date.clone().unwrap_or_default(),
                    backup_shift: pay.backup_shift.clone().unwrap_or_default(),
                    at: stamp.to_owned(),
                    note: note.to_owned(),
                };
                if !plan_ok(&plan) {
                    return Err(invalid("請選擇負責班別、不同的代理人及追蹤日期與時間。"));
                }
                if clinical::deadline_ms(&plan.due_date, &plan.due) <= ISO8601::parse_any_ms(stamp)
                {
                    return Err(invalid("轉追蹤時請選擇晚於現在的日期與時間。"));
                }
                detail.push_str(&format!(
                    " · {} · {} {} · 代理 {}",
                    plan.owner, plan.due_date, plan.due, plan.backup_shift
                ));
                d.plan = Some(plan);
                "疑點轉追蹤待承接"
            } else {
                "接班者確認交接疑點"
            }
        }
        _ => return Err(invalid("請選擇逐題核對、追蹤、補問或升級。")),
    };
    if d.task.is_empty() && key != "followup" {
        d.plan = None;
    }
    if matches!(key, "return" | "escalate") {
        d.confirmed_version = 0;
        d.reason.clear();
    } else {
        d.confirmed_version = version;
        d.reason = note.into();
    }
    Ok((label, detail))
}

/// 由疑點轉來的待辦，原本問什麼、交班者怎麼回。執行者才知道要決定什麼。
pub fn behind<'a>(cs: &'a CaseState, task: &str) -> Option<&'a QuestionItem> {
    let (qid, _) = cs.details.question_decisions.iter().find(|(_, d)| !d.task.is_empty() && d.task == task)?;
    let earlier = cs.versions.iter().rev().flat_map(|v| &v.questions);
    cs.questions.iter().chain(earlier).find(|q| q.id == *qid)
}

/// 上一版的待辦仍在追蹤時，交班者可能已補寫下一版的回覆。接班者和執行者只能回看發布時的問答。
pub(crate) fn for_task<'a>(cs: &'a CaseState, task: &str, role: crate::Role) -> Option<(&'a str, &'a str)> {
    let q = behind(cs, task)?;
    let pair = |q: &'a QuestionItem| (q.text.as_str(), q.answer.as_str());
    // 新的一版還沒有人承接以前，執行者照舊的約定做，不看還在討論的新回覆。
    let unsettled = match role {
        crate::Role::Executor => !matches!(cs.phase, Phase::Tasks | Phase::Done),
        crate::Role::Incoming => !cs.phase.is_published(),
        _ => false,
    };
    if unsettled {
        // 執行者照承接時確認的那一次做事。發布之後才問、才答的，稿件裡沒有，要看承接時記下的。
        let agreed = cs.details.question_decisions.get(&q.id).and_then(|d| d.agreed.as_ref());
        let published = cs.versions.last()?.questions.iter().find(|published| published.id == q.id);
        return agreed.map(|(text, answer)| (text.as_str(), answer.as_str())).or(published.map(pair));
    }
    Some(pair(q))
}

/// 承接後才撤回或補充來源時，現在的問答就是承接當時的。這一版以前承接的床沒有另外記，退回覆核前補上。
pub(crate) fn remember(cs: &mut CaseState) {
    for (qid, d) in &mut cs.details.question_decisions {
        if !d.task.is_empty() && d.agreed.is_none() {
            d.agreed = cs.questions.iter().find(|q| q.id == *qid).map(|q| (q.text.clone(), q.answer.clone()));
        }
    }
}

pub fn finalize(cs: &mut CaseState, id: CaseId, stamp: &str) -> Result<(), AppError> {
    if pending(cs) != 0 || !valid(cs) {
        return Err(invalid(
            "仍有未釐清的交接疑點，請逐題核對最新回覆或指定追蹤責任。",
        ));
    }
    for (qid, d) in &mut cs.details.question_decisions {
        let asked = cs.questions.iter().find(|q| q.id == *qid).map(|q| (q.text.clone(), q.answer.clone()));
        let Some(plan) = d.plan.as_mut() else {
            continue;
        };
        if !d.task.is_empty() {
            d.agreed = asked;
            continue;
        }
        let tid = format!("{}-T{}", id.as_str(), cs.tasks.len() + 1);
        let title = format!("交接疑點 {qid} · {}", plan.note);
        plan.at = stamp.to_owned();
        cs.tasks.to_mut().push(TaskItem {
            id: Owned(tid.clone()),
            title: Owned(title),
            owner: Owned(plan.owner.clone()),
            done: false,
            result: String::new(),
            at: String::new(),
            completed_by: None,
        });
        cs.details.tracks.insert(tid.clone(), vec![plan.clone()]);
        d.agreed = asked;
        d.task = tid;
    }
    Ok(())
}
