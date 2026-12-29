//! Explicitly consented, pre-scripted teaching conversations. No recording,
//! file upload, speech recognition or automatic speaker attribution.
use crate::{
    workflow::Workflow, AppError, AuditEvent, CaseId, CaseState, Phase, Role, SourceRecord, ISO8601,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow::{Borrowed, Owned};

mod scripts;

pub const VERSION: &str = "TW-INTAKE-1.0";
const CONSENT: &str = "確認模擬同意，開啟合成逐句核對";
const CONFIRM: &str = "交班護理師確認本班病況來源";
const WRITTEN: &str = "停止逐句核對，改採書面紀錄";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Turn {
    pub n: usize,
    pub at: String,
    pub role: String,
    pub to: String,
    pub kind: String,
    pub text: String,
    pub heard_role: String,
    pub heard: String,
    pub source: String,
    pub version: String,
    pub source_time: String,
    pub issue: String,
    /// Server-side reference choice. Never accepted as a submitted transcript.
    pub choice: String,
    /// Empty until the operator actually picks a radio button.
    pub selected: String,
    /// Only a supported fragment of the P2 observation. A question carries none.
    pub fact: String,
}
impl Turn {
    pub fn adopted(&self) -> bool {
        !self.fact.is_empty()
            && self.selected == self.choice
            && matches!(self.choice.as_str(), "accept" | "correct")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    /// The unique study identifier (e.g. EVAL-01), not the display bed label.
    pub bed: String,
    pub mode: String,
    pub version: String,
    pub token: String,
    pub consented_at: String,
    pub consented_by: String,
    pub confirmed_at: String,
    pub confirmed_by: String,
    pub p2_id: String,
    pub p2_version: String,
    pub p2_time: String,
    pub p2_text: String,
    pub masked_count: usize,
    pub turns: Vec<Turn>,
}

impl Record {
    pub fn is_confirmed(&self) -> bool {
        !self.confirmed_at.is_empty() && !self.confirmed_by.is_empty()
    }

    /// Reconstruct the intake only from reviewed declarative turns. The
    /// reference P2 is immutable, and is checked separately for exact equality.
    pub fn adopted_text(&self) -> String {
        self.turns
            .iter()
            .filter(|t| t.adopted())
            .map(|t| t.fact.as_str())
            .collect()
    }
}

/// Teaching diagnostics, deliberately literal. A changed negation, decimal,
/// laterality, speaker or quantity must survive this stage as a discrepancy.
pub fn check_turn(role: &str, text: &str, heard_role: &str, heard: &str) -> Vec<String> {
    let mut codes = Vec::new();
    if (!heard.trim().is_empty() || !heard_role.trim().is_empty())
        && role.trim() != heard_role.trim()
    {
        codes.push("role".to_string());
    }
    if heard.trim().is_empty() {
        codes.push("missing".to_string());
    } else if text.trim() != heard.trim() {
        codes.push("text".to_string());
    }
    codes
}

pub fn can_start(state: &CaseState) -> bool {
    state.phase == Phase::Prepare
        && state.draft.is_empty()
        && state.versions.is_empty()
        && state.details.intake.is_none()
}

pub fn pending(state: &CaseState) -> bool {
    state
        .details
        .intake
        .as_ref()
        .is_some_and(|r| !r.is_confirmed())
}

fn invalid() -> AppError {
    AppError::new(
        422,
        "INTAKE_SOURCE",
        "逐句核對與本床來源或版本不一致。請先保留原件，回查本班病況。",
    )
}
fn stale() -> AppError {
    AppError::new(
        409,
        "INTAKE_STALE",
        "床位、版本或登入狀態已變更，未寫入。請重新開啟這床的核對頁。",
    )
}
fn staff() -> &'static str {
    Role::Outgoing
        .staff_id()
        .expect("outgoing role has a teaching staff id")
}

fn source<'a>(
    id: CaseId,
    state: &'a CaseState,
    suffix: &str,
) -> Result<&'a SourceRecord, AppError> {
    let expected = format!("{}-{suffix}", id.as_str());
    let mut found = state.sources.iter().filter(|s| s.id == expected);
    let src = found.next().ok_or_else(invalid)?;
    if found.next().is_some()
        || src.case_id != id.as_str()
        || !ISO8601::is_clock(&src.time)
        || src.time > state.cutoff
        || !Workflow::fixtures().fixture(id).sources.contains(src)
    {
        return Err(invalid());
    }
    Ok(src)
}

fn script(
    id: CaseId,
    state: &CaseState,
    mode: &str,
    token: String,
    consented_at: String,
) -> Result<Record, AppError> {
    if !matches!(mode, "clean" | "noisy") {
        return Err(AppError::new(
            422,
            "INTAKE_MODE",
            "請選擇內建的合成逐字稿或待校稿。",
        ));
    }
    let p2 = source(id, state, "P2")?;
    let anchor = source(id, state, if id == CaseId::Demo02 { "S4" } else { "S1" })?;
    let p2_text = p2
        .fields
        .as_ref()
        .and_then(|fields| fields.iter().find(|f| f.label == "本班病況"))
        .map(|f| f.text.to_string())
        .ok_or_else(invalid)?;
    let (turns, masked_count) = scripts::build(id, p2, anchor, mode == "noisy")?;
    if turns.iter().map(|t| t.fact.as_str()).collect::<String>() != p2_text
        || turns
            .iter()
            .any(|t| !t.fact.is_empty() && t.source != p2.id)
    {
        return Err(invalid());
    }
    Ok(Record {
        bed: id.as_str().into(),
        mode: mode.into(),
        version: VERSION.into(),
        token,
        consented_at,
        consented_by: staff().into(),
        confirmed_at: String::new(),
        confirmed_by: String::new(),
        p2_id: p2.id.to_string(),
        p2_version: p2.version.to_string(),
        p2_time: p2.time.to_string(),
        p2_text,
        masked_count,
        turns,
    })
}

fn event(state: &mut CaseState, at: &str, label: &'static str, detail: String) {
    state.events.push(AuditEvent {
        at: crate::Stamp::from_str(at),
        role: Borrowed(Role::Outgoing.display_name()),
        label: Borrowed(label),
        actor: Some(Role::Outgoing.actor_ref()),
        detail: Owned(detail),
    });
}
fn has_event(state: &CaseState, at: &str, label: &str) -> bool {
    state.events.iter().any(|e| {
        e.label == label
            && e.at.as_str() == at
            && e.actor
                .as_ref()
                .is_some_and(|a| *a == Role::Outgoing.actor_ref())
    })
}

/// Recheck transcript origin and attribution on restore, not only at display.
/// Legacy cases without this optional feature keep their original workflow.
pub(crate) fn valid(id: CaseId, state: &CaseState) -> bool {
    let Some(r) = state.details.intake.as_ref() else {
        return true;
    };
    let Some(consent_ms) = ISO8601::parse_any_ms(&r.consented_at) else {
        return false;
    };
    if r.token.len() != 32
        || !r.token.bytes().all(|c| c.is_ascii_hexdigit())
        || !has_event(state, &r.consented_at, CONSENT)
    {
        return false;
    }
    let Ok(mut reference) = script(id, state, &r.mode, r.token.clone(), r.consented_at.clone())
    else {
        return false;
    };
    if r.is_confirmed() {
        if ISO8601::parse_any_ms(&r.confirmed_at).is_none_or(|t| t < consent_ms)
            || !has_event(state, &r.confirmed_at, CONFIRM)
        {
            return false;
        }
        reference.confirmed_at.clone_from(&r.confirmed_at);
        reference.confirmed_by = staff().into();
        for t in &mut reference.turns {
            t.selected.clone_from(&t.choice);
        }
        if r.adopted_text() != r.p2_text {
            return false;
        }
    } else if state.phase != Phase::Prepare || !state.versions.is_empty() || !state.draft.is_empty()
    {
        return false;
    }
    r == &reference
}

/// Applies to all manual/template/model paths, including calls made outside
/// the form. Never use the simulated mishearing as an inference prompt.
pub(crate) fn ready(id: CaseId, state: &CaseState) -> Result<(), AppError> {
    if pending(state) {
        return Err(AppError::new(
            422,
            "INTAKE_PENDING",
            "尚未完成逐句核對。請先確認本班病況，或取消這次演練並改用書面紀錄。",
        ));
    }
    if !valid(id, state) {
        return Err(invalid());
    }
    Ok(())
}

pub(crate) fn project(state: &CaseState, sources: &mut [SourceRecord]) -> Result<(), AppError> {
    let Some(r) = state.details.intake.as_ref() else {
        return Ok(());
    };
    let s = sources
        .iter_mut()
        .find(|s| s.id == r.p2_id && s.version == r.p2_version && s.case_id == r.bed)
        .ok_or_else(invalid)?;
    let field = s
        .fields
        .as_mut()
        .and_then(|f| f.iter_mut().find(|a| a.label == "本班病況"))
        .ok_or_else(invalid)?;
    let value = r.adopted_text();
    if !r.is_confirmed() || value != field.text || value != r.p2_text {
        return Err(invalid());
    }
    field.text = Owned(value);
    Ok(())
}

type Fields<'a> = std::collections::HashMap<&'a str, &'a str>;
fn posted<'a>(form: &'a [(String, String)]) -> Result<Fields<'a>, AppError> {
    let fields: Fields = form.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    if fields.len() != form.len() {
        return Err(stale());
    }
    Ok(fields)
}

/// Only fixed enum choices are reflected in rejected same-revision forms.
/// In particular a posted sentence or role never enters the saved record.
pub(crate) fn show_selections(state: &CaseState, form: &[(String, String)]) -> Option<Record> {
    let mut r = state.details.intake.clone()?;
    if r.is_confirmed() {
        return None;
    }
    let fields = posted(form).ok()?;
    if fields.get("action") != Some(&"confirm") || fields.get("token") != Some(&r.token.as_str()) {
        return None;
    }
    for t in &mut r.turns {
        if let Some(&v @ ("accept" | "correct" | "exclude")) =
            fields.get(format!("row.{}", t.n).as_str())
        {
            t.selected = v.into();
        }
    }
    Some(r)
}

pub(crate) fn transition(
    id: CaseId,
    state: &CaseState,
    form: &[(String, String)],
    new_token: impl FnOnce() -> String,
) -> Result<CaseState, AppError> {
    let f = posted(form)?;
    let get = |key: &str| f.get(key).copied().unwrap_or("");
    if state.phase != Phase::Prepare || !state.versions.is_empty() || !state.draft.is_empty() {
        return Err(stale());
    }
    if get("bed") != id.as_str()
        || !["revision", "boot", "action"]
            .iter()
            .all(|k| f.contains_key(k))
    {
        return Err(stale());
    }
    let mut next = state.clone();
    match get("action") {
        "start" => {
            if !can_start(state) {
                return Err(stale());
            }
            if get("consent") != "yes" {
                return Err(AppError::new(
                    422,
                    "INTAKE_CONSENT",
                    "請先確認已取得本次模擬同意。未同意時仍可使用原有書面紀錄。",
                ));
            }
            if f.len() != 6 || !f.contains_key("mode") {
                return Err(invalid());
            }
            let at = ISO8601::now();
            let r = script(id, state, get("mode"), new_token(), at.clone())?;
            event(
                &mut next,
                &at,
                CONSENT,
                format!(
                    "{} · {} · {}。僅使用合成腳本。",
                    id.as_str(),
                    VERSION,
                    if r.mode == "clean" {
                        "已標角色"
                    } else {
                        "待校稿"
                    }
                ),
            );
            next.details.intake = Some(r);
        }
        "confirm" | "written" => {
            let r = next
                .details
                .intake
                .as_mut()
                .filter(|r| !r.is_confirmed() && r.token == get("token"))
                .ok_or_else(stale)?;
            if !valid(id, state) {
                return Err(invalid());
            }
            if get("verified") != "yes" {
                return Err(AppError::new(
                    422,
                    "INTAKE_CHECK",
                    "請核對本次選擇，並勾選確認後再送出。",
                ));
            }
            let now =
                ISO8601::now_ms().max(ISO8601::parse_any_ms(&r.consented_at).ok_or_else(invalid)?);
            let at = ISO8601::format_ms(now);
            if get("action") == "written" {
                if f.len() != 6 {
                    return Err(invalid());
                }
                next.details.intake = None;
                event(
                    &mut next,
                    &at,
                    WRITTEN,
                    "已取消待校稿，未將聽打內容帶入交班。".into(),
                );
            } else {
                for t in &mut r.turns {
                    let selected = get(&format!("row.{}", t.n));
                    if selected != t.choice {
                        return Err(AppError::new(422,"INTAKE_TURN",format!("第 {} 句仍需核對。請比較說話者、原句及書面來源，未獲答覆的問題不得當作病況。",t.n)));
                    }
                    t.selected = selected.into();
                }
                if f.len() != 6 + r.turns.len() || r.adopted_text() != r.p2_text {
                    return Err(invalid());
                }
                r.confirmed_by = staff().into();
                r.confirmed_at.clone_from(&at);
                let count = |name: &str| r.turns.iter().filter(|t| t.selected == name).count();
                let detail = format!(
                    "{} · {} · {}。核對 {} 句，依原句修正 {} 句，排除未答 {} 句。",
                    r.p2_id,
                    r.p2_version,
                    r.version,
                    r.turns.len(),
                    count("correct"),
                    count("exclude")
                );
                event(&mut next, &at, CONFIRM, detail);
            }
        }
        _ => return Err(invalid()),
    }
    if !valid(id, &next) {
        return Err(invalid());
    }
    Ok(next)
}
