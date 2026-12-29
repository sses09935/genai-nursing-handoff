//! 人工合成的交班場次。日期屬於教學資料，不取電腦時鐘。
use super::*;
use crate::intake;

const EXERCISE_DATE: &str = "2026-12-16";

fn known(value: &str) -> String {
    if value.trim().is_empty() {
        "待確認".to_string()
    } else {
        e(value)
    }
}

pub(super) fn heading(user: Role, title: &str, open_tasks: usize) -> String {
    let dialogue = if user == Role::Outgoing {
        r#"<a class="shift-intake" href="/intake">從對話開始</a>"#
    } else {
        ""
    };
    format!(
        r#"<header class="page-heading shift-heading"><div><h1>{}</h1><p>成人一般病房 · 合成教學，無真人資料</p></div>
<nav class="shift-links" aria-label="班次操作">{dialogue}<a href="/tasks?filter=open">全病房未完成待辦 <b>{open_tasks}</b> 項</a></nav></header>"#,
        e(title)
    )
}

pub(super) fn schedule(fixtures: &[CaseFixture]) -> String {
    let common = |field: fn(&CaseFixture) -> &str| {
        let Some(first) = fixtures.first() else {
            return "待確認".to_string();
        };
        if fixtures.iter().all(|fx| field(fx) == field(first)) {
            known(field(first))
        } else {
            "依各床紀錄".to_string()
        }
    };
    format!(
        r#"<dl class="shift-clock" aria-label="本班合成演練">
<div><dt>演練日期</dt><dd><time datetime="{EXERCISE_DATE}">{EXERCISE_DATE}</time></dd></div>
<div><dt>班別</dt><dd>{}</dd></div><div><dt>初始資料截點</dt><dd>{}</dd></div>
</dl>"#,
        common(|fx| &fx.shift),
        common(|fx| &fx.cutoff)
    )
}

/// All text in the visible brief must be traceable to this role's source list.
/// In particular, the intake script and later changes are never added to a
/// recipient's earlier publication snapshot.
pub(super) fn profile(
    fx: &CaseFixture,
    cs: &CaseState,
    prof: &PatientProfile,
    sheet: &str,
    timer: &str,
) -> String {
    let brief = cs.sources.iter()
        .find(|r| r.id.ends_with("-P2") && r.case_id == fx.id.as_str())
        .and_then(|r| {
            let part=r.fields.as_ref()?.iter().find(|f| f.label=="本班病況")?;
            Some(format!(
                r##"<p class="shift-observation"><span>本班病況</span> {} <a href="#record-{}" aria-label="查看本班病況來源 {}">{} · {}</a></p>"##,
                known(&part.text),e(&r.id),e(&r.id),e(&r.id),known(&r.time)
            ))
        }).unwrap_or_else(||p_cls("shift-observation","本班病況待確認，請核對此版的來源紀錄。"));
    format!(
        r#"<handoff-patient-profile class="shift-profile" data-case-id="{}">
<div class="shift-identity"><span class="np-dock-bed">{}</span>
<div class="shift-brief"><strong>病人病況</strong><span data-patient-summary>{}</span></div></div>
{timer}
<div class="shift-patient-body">{brief}
<details class="shift-bed-detail"><summary aria-controls="np-sheet">住院資料、生命徵象與照護明細</summary>
<div id="np-sheet" class="np-sheet">{sheet}</div></details></div>
</handoff-patient-profile>"#,
        fx.id.as_str(),
        e(&fx.bed),
        known(&prof.summary)
    )
}

pub(super) fn links(
    user: Role,
    cid: CaseId,
    cs: &CaseState,
    count: usize,
    intake_valid: bool,
) -> String {
    let mut actions = String::new();
    if intake_valid && user == Role::Outgoing && matches!(cs.phase, Phase::Prepare | Phase::Review)
    {
        let href = format!("/intake?bed={}", cid.as_str());
        if intake::pending(cs) {
            w!(
                actions,
                r#"<a class="shift-intake" href="{href}">繼續校對對話</a>"#
            );
        } else if cs.details.intake.as_ref().is_some_and(|r| r.is_confirmed()) {
            w!(
                actions,
                r#"<a class="shift-intake" href="{href}#intake-p2">查看已核對對話</a>"#
            );
        } else if intake::can_start(cs) {
            w!(
                actions,
                r#"<a class="shift-intake" href="{href}">從對話開始</a>"#
            );
        }
    }
    if count > 0 {
        w!(
            actions,
            r##"<a href="#handoff-sources">查看 {count} 筆來源紀錄</a>"##
        );
    }
    if user == Role::Outgoing {
        match cs.phase {
            Phase::Prepare if !cs.resolved => actions.push_str(r##"<a href="#handoff-check">來源互相矛盾，前往查證</a>"##),
            Phase::Prepare => actions.push_str(r##"<a href="#handoff-check">前往首次核對</a>"##),
            Phase::Review => actions.push_str(r##"<a href="#handoff-editor">前往覆核草稿</a>"##),
            _ => {}
        }
    }
    // 稿件很長，送出一次又回到最上面。接班者要能直接跳到疑點和簽認的地方。
    if user == Role::Incoming && cs.phase == Phase::Receive {
        let n = cs.questions.len();
        let asked = if n == 0 { "提出疑點".to_owned() } else { format!("疑點 {n} 則") };
        w!(actions, r##"<a href="#handoff-questions">{asked}</a><a href="#nd-staff-id">簽認或退回</a>"##);
    }
    if actions.is_empty() {
        return String::new();
    }
    format!(r#"<nav class="shift-links shift-bed-links" aria-label="本床操作">{actions}</nav>"#)
}

/// A disposition and a matching immutable P2 record are both required.
/// Never show a simulated recognizer's draft as if it were the source.
fn adopted_p2(source: &SourceRecord, r: &intake::Record) -> bool {
    r.is_confirmed()
        && r.bed == source.case_id.as_ref()
        && r.p2_id == source.id.as_ref()
        && r.p2_version == source.version.as_ref()
        && r.p2_time == source.time.as_ref()
        && !r.p2_text.is_empty()
        && r.adopted_text() == r.p2_text
        && source.fields.as_ref().is_some_and(|fs| {
            fs.iter()
                .any(|f| f.label == "本班病況" && f.text.as_ref() == r.p2_text)
        })
}

pub(super) fn dialogue_note(cid: CaseId, cs: &CaseState) -> String {
    let Some(entry) = cs.details.intake.as_ref() else {
        return String::new();
    };
    let id = cid.as_str();
    if !entry.is_confirmed() {
        return format!(
            r#"<div class="nd-notice nd-alert">合成教學對話尚未完成校對。<a href="/intake?bed={id}">繼續逐句核對或改用書面紀錄</a>，完成後再起草。</div>"#
        );
    }
    if entry.bed != id || !cs.sources.iter().any(|s| adopted_p2(s, entry)) {
        return p_cls(
            "nd-notice nd-alert",
            "對話校對狀態與本床來源不符，請先查證。",
        );
    }
    format!(
        r##"<p class="nd-notice shift-verified">合成教學對話已核對。<a href="#record-{}">查看 {} · {} · {}</a>　<a href="/intake?bed={id}#intake-p2">回查採用的原句</a></p>"##,
        e(&entry.p2_id),
        e(&entry.p2_id),
        e(&entry.p2_version),
        e(&entry.p2_time)
    )
}

fn script_ref(source: &SourceRecord, case: Option<&CaseState>) -> String {
    let Some(record) = case
        .and_then(|c| c.details.intake.as_ref())
        .filter(|r| adopted_p2(source, r))
    else {
        return String::new();
    };
    let id = e(&source.case_id);
    let mut turns = String::new();
    for turn in record
        .turns
        .iter()
        .filter(|t| t.adopted() && t.source == record.p2_id)
    {
        w!(
            turns,
            r#"<li><a href="/intake?bed={id}#turn-{}">第 {} 句 · {} · {}</a><small>{}</small><span>{}</span></li>"#,
            turn.n,
            turn.n,
            known(&turn.at),
            known(&turn.role),
            known(&turn.kind),
            known(&turn.text)
        );
    }
    if turns.is_empty() {
        return turns;
    }
    format!(
        r#"<div class="shift-script"><a class="shift-script-card" href="/intake?bed={id}#intake-p2">合成教學對話 · 已核對採用</a>
<ul aria-label="角色、表達方式與原句">{turns}</ul></div>"#
    )
}

pub(super) fn sources(
    sources: &[SourceRecord],
    live: bool,
    dialogue: Option<&CaseState>,
) -> String {
    let mut sorted: Vec<_> = sources.iter().collect();
    sorted.sort_by(|a, b| b.time.cmp(&a.time));
    let mut html = String::new();
    for source in sorted {
        let id = e(&source.id);
        let version = e(&source.version);
        let time = e(&source.time);
        let (anchor, provenance) = if live {
            let script = script_ref(source, dialogue);
            let visible = if script.is_empty() {
                r#"<small class="shift-source-kind">書面紀錄 · 說話角色待確認</small>"#.to_string()
            } else {
                script
            };
            (
                format!(r#" id="record-{id}" data-source-record="{id}" tabindex="-1""#),
                visible,
            )
        } else {
            (String::new(), String::new())
        };
        // Keep h4 and the first paragraph as exact reader targets.
        w!(
            html,
            r#"<article class="nd-source"{anchor} data-id="{id}" data-version="{version}" data-time="{time}"><header><b>{}</b><span>{} · {}</span></header><h4>{}</h4><p>{}</p>{provenance}</article>"#,
            known(&source.id),
            known(&source.time),
            known(&source.version),
            known(&source.title),
            known(&source.text)
        );
    }
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflow::ActionPayload;

    fn compose(id: CaseId) -> (CaseState, CaseState) {
        let entries = Workflow::initial_state();
        let props = |pairs: [(&str, &str); 6]| {
            pairs
                .into_iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect::<Vec<_>>()
        };
        let start = props([
            ("bed", id.as_str()),
            ("action", "start"),
            ("consent", "yes"),
            ("mode", "noisy"),
            ("revision", "0"),
            ("boot", "local"),
        ]);
        let pending =
            intake::transition(id, &entries[id.idx()], &start, || "1".repeat(32)).unwrap();
        let rec = pending.details.intake.as_ref().unwrap();
        let mut decisions = props([
            ("bed", id.as_str()),
            ("action", "confirm"),
            ("verified", "yes"),
            ("token", &rec.token),
            ("revision", "1"),
            ("boot", "local"),
        ]);
        decisions.extend(
            rec.turns
                .iter()
                .map(|t| (format!("row.{}", t.n), t.choice.clone())),
        );
        let confirmed = intake::transition(id, &pending, &decisions, || unreachable!()).unwrap();
        (pending, confirmed)
    }

    fn page(id: CaseId, state: &CaseState, role: Role) -> String {
        case_page(Portal::Front, role, id, state, 2, 2, None, None)
    }

    #[test]
    fn verified_scripts_link_exactly_the_adopted_turns_for_all_thirteen_beds() {
        for id in CaseId::ALL {
            let (pending, confirmed) = compose(id);
            let old = page(id, &pending, Role::Outgoing);
            assert!(old.contains("繼續校對對話"));
            assert!(old.contains("data-check=\"h1\" required disabled"));
            assert_eq!(old.matches("disabled data-unavailable").count(), 3);
            assert!(!old.contains("#turn-"));
            let after = page(id, &confirmed, Role::Outgoing);
            assert!(after.contains("合成教學對話已核對"));
            assert!(after.contains(&format!("href=\"/intake?bed={}#intake-p2\"", id.as_str())));
            let rec = confirmed.details.intake.as_ref().unwrap();
            assert_eq!(
                after.matches("#turn-").count(),
                rec.turns.iter().filter(|t| t.adopted()).count()
            );
            for t in &rec.turns {
                let link = format!("href=\"/intake?bed={}#turn-{}\"", id.as_str(), t.n);
                assert_eq!(after.contains(&link), t.adopted());
                if t.adopted() {
                    let details = after
                        .split_once(&link)
                        .unwrap()
                        .1
                        .split_once("</li>")
                        .unwrap()
                        .0;
                    assert!(details.contains(&e(&t.role)));
                    assert!(details.contains(&e(&t.at)));
                    assert!(details.contains(&e(&t.kind)));
                    assert!(details.contains(&e(&t.text)));
                }
            }
            for role in [Role::Incoming, Role::Executor] {
                let page = page(id, &confirmed, role);
                assert!(!page.contains("#turn-") && !page.contains("data-source-record="));
            }
        }
    }

    #[test]
    fn rechecking_keeps_the_confirmed_links_and_never_attributes_a_mismatched_role() {
        let id = CaseId::Eval01;
        let (_, mut confirmed) = compose(id);
        let reviewed = Workflow::apply(
            &confirmed,
            id,
            "generate",
            &ActionPayload {
                confirmed: Some(true),
                ..Default::default()
            },
            false,
            ISO8601::now_ms(),
        )
        .unwrap();
        let html = page(id, &reviewed, Role::Outgoing);
        assert!(html.contains("id=\"handoff-editor\"") && html.contains("data-draft=\"versions\""));
        assert!(html.contains("#turn-") && html.contains("合成教學對話已核對"));
        let record = confirmed.details.intake.as_mut().unwrap();
        let adopted = record.turns.iter_mut().find(|t| t.adopted()).unwrap();
        adopted.role = "測試角色與原稿不符".into();
        let invalid = page(id, &confirmed, Role::Outgoing);
        assert!(invalid.contains("data-check=\"h1\" required disabled"));
        assert!(invalid.contains("請先查證"));
        assert!(!invalid.contains("測試角色與原稿不符") && !invalid.contains("#turn-"));
    }
}
