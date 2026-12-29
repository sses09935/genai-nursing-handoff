//! Exercise the rendered forms and their actual server routes with isolated teaching cases.
mod common;
use common::*;
use handoff_core::{
    engine::{url_encode, HttpResponse, ServerEngine},
    generation,
    intake::Record,
    isbar::escape_html,
    CaseId, Phase, Portal, Role,
};
use std::sync::Arc;

fn station(d: &TempDir) -> (ServerEngine, String) {
    let e = new_engine(d, Some(Arc::new(generation::template)), None);
    let ck = login_cookie(&e, Role::Outgoing, Portal::Front);
    (e, ck)
}

fn page(e: &ServerEngine, ck: &str, id: CaseId) -> String {
    let q = format!("/intake?bed={}", id.as_str());
    let r = e.handle(&mk_get(&q, ck, ""));
    assert_eq!(r.status(), 200);
    let html = std::str::from_utf8(r.body()).unwrap();
    assert!(html.contains(&format!("data-intake-bed=\"{}\"", id.as_str())));
    assert!(html.contains("<h1>從對話開始</h1>") && html.contains("2026-12-16"));
    assert!(html.contains("href=\"/audio-lab\""));
    assert!(!html.contains("type=\"file\"") && !html.contains("contenteditable"));
    html.to_owned()
}

fn form<'a>(html: &'a str, action: &str) -> &'a str {
    html.split_once(&format!("data-intake-form=\"{action}\""))
        .unwrap()
        .1
        .split_once("</form>")
        .unwrap()
        .0
}
// Replay only the controls that the page actually provides. Never manufacture a token.
fn fields(html: &str, action: &str) -> String {
    let fragment = form(html, action);
    let params: Vec<_> = fragment
        .split("<input type=\"hidden\" name=\"")
        .skip(1)
        .map(|raw| {
            let (k, data) = raw.split_once("\" value=\"").unwrap();
            let v = data.split_once('"').unwrap().0;
            format!("{}={}", url_encode(k), url_encode(v))
        })
        .collect();
    assert_eq!(params.len(), if action == "start" { 4 } else { 5 });
    params.join("&")
}
fn post(e: &ServerEngine, ck: &str, body: &str) -> HttpResponse {
    e.handle(&mk_form("/intake", ck, body.as_bytes()))
}
fn start(e: &ServerEngine, ck: &str, id: CaseId, mode: &str) -> Record {
    let html = page(e, ck, id);
    let body = format!("{}&mode={mode}&consent=yes", fields(&html, "start"));
    let response = post(e, ck, &body);
    assert_eq!(response.status(), 303);
    assert!(response
        .header("Location")
        .unwrap()
        .starts_with(&format!("/intake?bed={}", id.as_str())));
    let r = case_snapshot(e, id).details.intake.unwrap();
    assert!(!r.is_confirmed() && r.turns.iter().all(|t| t.selected.is_empty()));
    r
}
fn selections(html: &str, r: &Record, wrong: Option<usize>) -> String {
    let mut body = fields(html, "confirm");
    for turn in &r.turns {
        let v = if wrong == Some(turn.n) {
            if turn.choice == "accept" {
                "correct"
            } else {
                "accept"
            }
        } else {
            &turn.choice
        };
        assert!(form(html, "confirm")
            .contains(&format!("name=\"row.{}\" value=\"{v}\" required", turn.n)));
        body.push_str(&format!("&row.{}={v}", turn.n));
    }
    body.push_str("&verified=yes");
    body
}

#[test]
fn before_consent_all_thirteen_pages_have_a_written_path_and_no_dialogue() {
    let d = TempDir::new("intake-entry");
    let (e, ck) = station(&d);
    for id in CaseId::ALL {
        let html = page(&e, &ck, id);
        assert_eq!(html.matches("<option value=").count(), 13);
        assert!(html.contains(&format!("<option value=\"{}\" selected", id.as_str())));
        assert!(html.contains(&format!("href=\"/case/{}#handoff-check\"", id.as_str())));
        assert!(html.contains("本機去識別") && html.contains("不對外傳送"));
        assert!(
            !html.contains("data-intake-original")
                && !html.contains("data-intake-transcript")
                && !html.contains("data-intake-turn=")
        );
        assert!(!html.contains("data-consent-record") && !html.contains("name=\"token\""));
        let offered = form(&html, "start");
        assert!(offered.contains("name=\"mode\" value=\"clean\" required"));
        assert!(offered.contains("name=\"mode\" value=\"noisy\" required"));
        assert!(offered.contains("name=\"consent\" value=\"yes\" required"));
        assert!(!offered.contains(" checked"));
    }
    let id = CaseId::Eval03;
    let b = format!("{}&mode=noisy", fields(&page(&e, &ck, id), "start"));
    let failed = post(&e, &ck, &b);
    assert_eq!(failed.status(), 422);
    assert!(!std::str::from_utf8(failed.body())
        .unwrap()
        .contains("data-intake-original"));
    assert!(case_snapshot(&e, id).details.intake.is_none());
    assert!(!page(&e, &ck, id).contains("data-intake-turn="));
}

#[test]
fn consent_and_each_choice_are_separate_and_a_question_cannot_become_a_finding() {
    let d = TempDir::new("intake-choices");
    let (e, ck) = station(&d);
    let id = CaseId::Eval03;
    let record = start(&e, &ck, id, "noisy");
    let html = page(&e, &ck, id);
    assert!(html.contains("data-consent-record") && html.contains("已確認模擬錄音同意"));
    assert!(html.contains("未獲答覆的提問") && html.contains("書面原件"));
    assert!(html.find("輸入可靠度").unwrap() < html.find("摘要品質").unwrap());
    assert!(html.find("摘要品質").unwrap() < html.find("合成語音辨識實測").unwrap());
    assert_eq!(record.masked_count, 2);
    assert!(record.turns.iter().any(|t| t.role != t.heard_role));
    assert!(record.turns.iter().any(|t| t.text != t.heard));
    let pending = form(&html, "confirm");
    assert!(!pending.contains(" checked") && !pending.contains("name=\"consent\""));
    assert_eq!(
        pending.matches("type=\"radio\"").count(),
        record.turns.len() * 3
    );
    assert!(pending.contains("name=\"verified\" value=\"yes\" required"));
    for t in &record.turns {
        assert!(pending.contains(&format!("id=\"turn-{}\"", t.n)));
        for value in [
            &t.role,
            &t.heard_role,
            &t.text,
            &t.heard,
            &t.source,
            &t.version,
            &t.source_time,
            &t.at,
        ] {
            assert!(pending.contains(&escape_html(value)));
        }
        assert_eq!(pending.matches(&format!("name=\"row.{}\"", t.n)).count(), 3);
    }
    let q = record.turns.iter().find(|t| t.choice == "exclude").unwrap();
    assert!(q.fact.is_empty());
    // A rejected free-text value must not become a label, a saved choice, or a new fact.
    let typed = "合成表單外部備註";
    let changed = selections(&html, &record, None).replace(
        &format!("row.{}=exclude", q.n),
        &format!("row.{}={}", q.n, url_encode(typed)),
    );
    let rejected = post(&e, &ck, &changed);
    assert_eq!(rejected.status(), 422);
    let retried = std::str::from_utf8(rejected.body()).unwrap();
    assert!(!retried.contains(typed));
    assert_eq!(
        form(retried, "confirm").matches(" checked").count(),
        record.turns.len() - 1
    );
    assert!(retried.contains(&format!("href=\"#turn-{}\">跳到尚需核對", q.n)));
    assert_eq!(case_snapshot(&e, id).details.intake.as_ref(), Some(&record));
    let wrong = post(&e, &ck, &selections(&html, &record, Some(q.n)));
    assert_eq!(wrong.status(), 422);
    let feedback = std::str::from_utf8(wrong.body()).unwrap();
    assert!(feedback.contains("請再核對這句"));
    assert_eq!(
        form(feedback, "confirm").matches(" checked").count(),
        record.turns.len()
    );
    assert!(!form(feedback, "confirm").contains("name=\"verified\" value=\"yes\" required checked"));
    assert_eq!(case_snapshot(&e, id).details.intake.as_ref(), Some(&record));
    let sent = post(&e, &ck, &selections(&html, &record, None));
    assert_eq!(sent.status(), 303);
    assert!(sent
        .header("Location")
        .unwrap()
        .starts_with("/case/EVAL-03"));
    let initial = case_snapshot(&e, id);
    assert_eq!(initial.phase, Phase::Prepare);
    assert!(initial.draft.is_empty());
    let saved = initial.details.intake.as_ref().unwrap();
    assert!(saved.is_confirmed());
    assert_eq!(saved.adopted_text(), saved.p2_text);
    assert!(!saved.adopted_text().contains(&q.text));
    let checked = page(&e, &ck, id);
    assert!(!checked.contains("data-intake-form=") && !checked.contains("name=\"token\""));
    assert!(checked.contains("id=\"intake-p2\"") && checked.contains(&escape_html(&saved.p2_text)));
    assert_eq!(
        checked.matches("class=\"ia-fact\"").count(),
        saved.turns.iter().filter(|t| t.adopted()).count()
    );
    assert!(
        checked.contains("/case/EVAL-03#record-EVAL-03-P2")
            && checked.contains("/case/EVAL-03#handoff-check")
    );
    assert_eq!(
        post_action(&e, &ck, id, "generate", r#"{"confirmed":true}"#).status(),
        200
    );
    assert_eq!(case_snapshot(&e, id).phase, Phase::Review);
    let h2 = page(&e, &ck, id);
    assert!(h2.contains("data-intake-cited") && h2.contains("/case/EVAL-03#handoff-editor"));
}

#[test]
fn board_is_not_speech_and_switching_to_written_requires_a_separate_decision() {
    let d = TempDir::new("intake-board");
    let (e, ck) = station(&d);
    let id = CaseId::Eval07;
    let r = start(&e, &ck, id, "clean");
    let html = page(&e, &ck, id);
    assert!(html.contains("溝通板指認，非口述") && html.contains("溝通板指認 · <strong>病人"));
    assert!(html.contains("書面原件 · <strong>書面紀錄"));
    let body = fields(&html, "written");
    assert!(!form(&html, "written").contains(" checked"));
    post(&e, &ck, &body);
    assert_eq!(case_snapshot(&e, id).details.intake.as_ref(), Some(&r));
    let done = post(&e, &ck, &format!("{body}&verified=yes"));
    assert_eq!(done.status(), 303);
    assert!(done
        .header("Location")
        .unwrap()
        .starts_with("/case/EVAL-07"));
    let state = case_snapshot(&e, id);
    assert!(state.details.intake.is_none() && state.draft.is_empty());
    assert!(!page(&e, &ck, id).contains("data-intake-turn="));
}

#[test]
fn other_roles_cannot_read_the_review_or_submit_the_outgoing_form() {
    let d = TempDir::new("intake-permissions");
    let (e, ck) = station(&d);
    let id = CaseId::Demo01;
    let pending = start(&e, &ck, id, "clean");
    let b = selections(&page(&e, &ck, id), &pending, None);
    for role in [Role::Incoming, Role::Executor] {
        let other = login_cookie(&e, role, Portal::Front);
        let r = e.handle(&mk_get("/intake?bed=DEMO-01", &other, ""));
        assert_eq!(r.status(), 403);
        let html = std::str::from_utf8(r.body()).unwrap();
        assert!(html.contains("僅供交班護理師使用"));
        assert!(!html.contains("data-intake-turn=") && !html.contains(&pending.token));
        assert_eq!(post(&e, &other, &b).status(), 403);
        assert_eq!(
            case_snapshot(&e, id).details.intake.as_ref(),
            Some(&pending)
        );
    }
}

#[test]
fn two_editions_per_bed_trace_only_confirmed_turns_to_their_own_p2() {
    let mut pages = 0usize;
    let mut sentences = 0usize;
    let mut adopted = 0usize;
    let mut excluded = 0usize;
    let mut corrections = 0usize;
    for mode in ["clean", "noisy"] {
        let d = TempDir::new("intake-link-audit");
        let (e, ck) = station(&d);
        for id in CaseId::ALL {
            let r = start(&e, &ck, id, mode);
            let p = page(&e, &ck, id);
            assert_eq!(r.bed, id.as_str());
            assert_eq!(r.mode, mode);
            assert!(p.contains("〔姓名已遮罩〕") && p.contains("〔識別碼已遮罩〕"));
            assert_eq!(p.matches("data-intake-turn=").count(), r.turns.len());
            assert_eq!(p.matches("data-intake-original").count(), r.turns.len());
            assert_eq!(p.matches("data-intake-transcript").count(), r.turns.len());
            assert_eq!(
                p.matches("data-intake-missing").count(),
                usize::from(mode == "noisy")
            );
            assert!(!p.contains("data-p2-text") && !p.contains("data-intake-cited"));
            assert!(!form(&p, "confirm").contains(" checked"));
            let pending = case_snapshot(&e, id);
            let mut inputs = 0usize;
            let mut matching_words = 0usize;
            let mut matching_speakers = 0usize;
            for (idx, t) in r.turns.iter().enumerate() {
                assert_eq!(t.n, idx + 1);
                let branch = p
                    .split_once(&format!("id=\"turn-{}\"", t.n))
                    .unwrap()
                    .1
                    .split_once("</li>")
                    .unwrap()
                    .0;
                let original = pending
                    .sources
                    .iter()
                    .find(|s| s.id.as_ref() == t.source)
                    .expect("current source");
                assert_eq!(original.case_id.as_ref(), id.as_str());
                assert_eq!(original.version.as_ref(), t.version);
                assert_eq!(original.time.as_ref(), t.source_time);
                for text in [
                    &t.text,
                    &t.heard,
                    &t.kind,
                    &t.role,
                    &t.heard_role,
                    &t.to,
                    &t.at,
                    &t.source,
                    &t.version,
                    &t.source_time,
                ] {
                    assert!(branch.contains(&escape_html(text)));
                }
                if t.role != "書面紀錄" && !t.kind.contains("溝通板") {
                    inputs += 1;
                    matching_words += usize::from(t.text == t.heard);
                    matching_speakers += usize::from(t.role == t.heard_role);
                }
                assert_eq!(branch.matches("type=\"radio\"").count(), 3);
                assert!(!branch.contains("data-answer="));
                assert!(branch.contains(&format!("name=\"row.{}\"", t.n)));
            }
            assert!(p.contains(&format!(
                "原句文字相符</dt><dd>{matching_words} / {inputs} 句"
            )));
            assert!(p.contains(&format!(
                "講者標示相符</dt><dd>{matching_speakers} / {inputs} 句"
            )));
            let t = post(&e, &ck, &selections(&p, &r, None));
            assert_eq!(t.status(), 303);
            let receipt = page(&e, &ck, id);
            let reviewed = case_snapshot(&e, id).details.intake.unwrap();
            assert!(reviewed.is_confirmed());
            assert_eq!(reviewed.p2_id, format!("{}-P2", id.as_str()));
            let h1 = e.handle(&mk_get(&format!("/case/{}", id.as_str()), &ck, ""));
            assert_eq!(h1.status(), 200);
            let h1 = std::str::from_utf8(h1.body()).unwrap();
            assert!(h1.contains("id=\"handoff-check\""));
            assert!(h1.contains(&format!("id=\"record-{}\"", r.p2_id)));
            assert!(receipt.contains(&format!("data-p2-text>{}</p>", escape_html(&r.p2_text))));
            assert!(!receipt.contains("data-intake-form="));
            for t in &reviewed.turns {
                let anchor = format!("/intake?bed={}#turn-{}\"", id.as_str(), t.n);
                assert_eq!(h1.contains(&anchor), t.adopted());
                if t.adopted() {
                    assert_eq!(t.source, r.p2_id);
                    assert!(r.p2_text.contains(&t.fact));
                    assert!(receipt.contains(&format!("href=\"#turn-{}\">回查第", t.n)));
                    adopted += 1;
                }
                excluded += usize::from(t.selected == "exclude");
                corrections += usize::from(t.selected == "correct");
            }
            assert_eq!(reviewed.adopted_text(), r.p2_text);
            if id.is_eval() {
                // Revisit each evaluation case through H2 using the real fixed-template path.
                assert_eq!(
                    post_action(&e, &ck, id, "generate", r#"{"confirmed":true}"#).status(),
                    200
                );
                let editor = e.handle(&mk_get(&format!("/case/{}", id.as_str()), &ck, ""));
                let detail = std::str::from_utf8(editor.body()).unwrap();
                assert!(detail.contains("id=\"handoff-editor\""));
                assert!(detail.contains(&format!("/intake?bed={}#intake-p2", id.as_str())));
                let traced = page(&e, &ck, id);
                assert!(traced.contains(&format!("/case/{}#handoff-editor", id.as_str())));
                assert!(
                    traced.contains("逐字相符的採入片段為 2 / 2"),
                    "{} on {mode}",
                    id.as_str()
                );
                let cited: Vec<_> = traced
                    .split("data-intake-cited>")
                    .skip(1)
                    .map(|line| line.split_once("</p>").unwrap().0)
                    .collect();
                assert!(!cited.is_empty());
                assert!(cited
                    .iter()
                    .all(|line| line.contains(&format!("［{}・{}］", r.p2_id, r.p2_version))));
                assert!(cited
                    .iter()
                    .any(|line| line.contains(&escape_html(&r.p2_text))));
                for bad in reviewed
                    .turns
                    .iter()
                    .filter(|t| t.text != t.heard && !t.heard.is_empty())
                {
                    assert!(!cited
                        .iter()
                        .any(|line| line.contains(&escape_html(&bad.heard))));
                }
            }
            sentences += r.turns.len();
            pages += 1;
        }
    }
    assert_eq!(
        (pages, sentences, adopted, excluded, corrections),
        (26, 162, 52, 2, 39)
    );
}

#[test]
fn the_plain_link_resumes_the_unfinished_bed_and_offers_only_plain_sentences_at_once() {
    let d = TempDir::new("intake-resume");
    let (e, ck) = station(&d);
    let landing = || {
        let r = e.handle(&mk_get("/intake", &ck, ""));
        assert_eq!(r.status(), 200);
        let html = String::from_utf8_lossy(r.body()).into_owned();
        let bed = html.split("data-intake-bed=\"").nth(1).unwrap();
        bed.split('"').next().unwrap().to_owned()
    };
    assert_eq!(landing(), "EVAL-01");
    let id = CaseId::Eval03;
    let r = start(&e, &ck, id, "noisy");
    assert_eq!(landing(), "EVAL-03");

    // 有差異、漏句或沒人回答的句子不能跟著一次採用。
    let html = page(&e, &ck, id);
    assert!(html.contains("data-intake-bulk hidden"));
    let flagged = r.turns.iter().filter(|t| !t.issue.is_empty()).count();
    assert!(flagged > 0 && flagged < r.turns.len());
    assert_eq!(html.matches(" data-intake-issue").count(), flagged);
    for t in r.turns.iter().filter(|t| t.issue.is_empty()) {
        assert_eq!(t.choice, "accept", "第 {} 句沒有標示差異", t.n);
    }
    e.stop();
}
