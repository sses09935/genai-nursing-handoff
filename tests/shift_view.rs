//! Rendering tests use the local synthetic cases only.
use handoff_core::{
    isbar::escape_html,
    render,
    workflow::{ActionPayload, Workflow},
    CaseId, CaseState, Phase, Portal, ReviewKey, Role, ISO8601,
};
use std::borrow::Cow;

fn page(user: Role, id: CaseId, case: &CaseState) -> String {
    let portal = if matches!(user, Role::Admin | Role::System) {
        Portal::Back
    } else {
        Portal::Front
    };
    render::case_page(portal, user, id, case, 4, 13, None, None)
}
fn summary(page: &str, name: &str) -> usize {
    let key = format!(r#"<span class="metric-label">{name}</span><b class="metric-num">"#);
    let n = page.split_once(&key).unwrap().1.split('<').next().unwrap();
    n.parse().unwrap()
}

/// First quoted sentence and cited record beside one publication check.
fn check_fact(page: &str, key: ReviewKey) -> (String, String) {
    let tag = format!(r#"id="fact-{}">"#, key.as_str());
    let fact = page.split_once(&tag).unwrap().1;
    let (quote, rest) = fact.split_once(" <button").unwrap();
    let cited = rest.split_once(r#"data-cite-id=""#).unwrap().1;
    (quote.into(), cited.split_once('"').unwrap().0.into())
}

#[test]
fn all_thirteen_beds_are_selectable_and_counts_partition_the_shift() {
    let mut rows = Workflow::initial_state();
    let view = |states: &[CaseState; 13], filter, query| {
        render::overview_page(Role::Outgoing, states, 1, filter, None, query)
    };
    let initial = view(&rows, None, None);
    assert!(initial.contains(r#"<time datetime="2026-12-16">2026-12-16</time>"#));
    assert!(initial.contains("演練日期") && initial.contains("合成教學，無真人資料"));
    assert!(initial.contains("白班 → 小夜班") && initial.contains("初始資料截點</dt><dd>15:00"));
    assert!(initial.contains(r#"href="/intake">從對話開始"#));
    assert!(initial.contains("未完成待辦"));
    for (name, n) in [("總床數", 13), ("需交班", 13), ("待承接", 0), ("已承接", 0)] {
        assert_eq!(summary(&initial, name), n);
    }
    assert_eq!(initial.matches("<tr data-case-row").count(), 13);
    for item in Workflow::fixtures().cases.iter() {
        let cid = item.id.as_str();
        for tag in ["case-id shift-bed", "case-link"] {
            assert_eq!(
                initial
                    .matches(&format!(r#"class="{tag}" href="/case/{cid}""#))
                    .count(),
                1
            );
        }
    }
    for (n, case) in rows.iter_mut().enumerate() {
        case.phase = [
            Phase::Prepare,
            Phase::Review,
            Phase::Receive,
            Phase::Tasks,
            Phase::Done,
        ][n % 5];
    }
    let phases = view(&rows, Some("receive"), Some("not-in-the-list"));
    assert_eq!(phases.matches("<tr data-case-row hidden").count(), 3);
    for (name, n) in [("總床數", 13), ("需交班", 6), ("待承接", 3), ("已承接", 4)] {
        assert_eq!(summary(&phases, name), n);
    }
    for role in [Role::Incoming, Role::Executor] {
        let html = render::overview_page(role, &rows, 3, None, None, None);
        assert!(!html.contains("href=\"/intake"));
    }
}

#[test]
fn complete_summary_and_live_sources_precede_initial_confirmation_on_every_bed() {
    let states = Workflow::initial_state();
    for id in CaseId::ALL {
        let item = &states[id.idx()];
        let html = page(Role::Outgoing, id, item);
        let fx = Workflow::fixtures().fixture(id);
        let brief = html.find("data-patient-summary").unwrap();
        let details = html.find(r#"<details class="shift-bed-detail">"#).unwrap();
        let source_start = html.find(r#"id="handoff-sources""#).unwrap();
        let confirm = html.find(r#"id="handoff-check""#).unwrap();
        let raw = &html[source_start..confirm];
        assert!(brief < details && details < source_start && source_start < confirm);
        assert!(html[brief..details].contains(&escape_html(&fx.summary)));
        let condition = item
            .sources
            .iter()
            .find(|s| s.id.ends_with("-P2"))
            .unwrap()
            .fields
            .as_ref()
            .unwrap()
            .iter()
            .find(|field| field.label == "本班病況")
            .unwrap();
        assert!(html[brief..details].contains(&escape_html(&condition.text)));
        assert!(html.contains(&format!(r#"href="/intake?bed={}""#, id.as_str())));
        assert!(html[confirm..].contains("data-check=\"h1\""));
        assert!(html.contains("data-timer-action=\"start\""));
        assert!(html.contains("data-browse-sources"));
        assert_eq!(
            html.matches("data-source-record=").count(),
            item.sources.len()
        );
        assert_eq!(
            raw.matches("書面紀錄 · 說話角色待確認").count(),
            item.sources.len()
        );
        assert!(!raw.contains("合成教學對話 · 已核對採用"));
        for source in item.sources.iter() {
            let marker = format!(r#"id="record-{}""#, source.id);
            assert_eq!(html.matches(&marker).count(), 1);
            let row = raw
                .split_once(&marker)
                .unwrap()
                .1
                .split_once("</article>")
                .unwrap()
                .0;
            assert!(row.contains(&format!(r#"data-source-record="{}""#, source.id)));
            assert!(row.contains(&format!(r#"data-time="{}""#, source.time)));
            assert!(row.contains(&format!(r#"data-version="{}""#, source.version)));
            assert!(row.contains(&format!("<p>{}</p>", escape_html(&source.text))));
            assert!(!row.contains("<details") && !row.contains(" hidden"));
        }
    }
}

#[test]
fn the_shown_prompt_carries_one_observation_and_no_identity() {
    let states = Workflow::initial_state();
    let mut shown = 0;
    for id in CaseId::ALL {
        let html = page(Role::Outgoing, id, &states[id.idx()]);
        let Some((_, rest)) = html.split_once(r#"<pre class="v4-pre">"#) else {
            continue;
        };
        shown += 1;
        let prompt = rest.split_once("</pre>").unwrap().0;
        assert!(prompt.contains("指示　") && prompt.contains("輸入　"));
        for identity in ["床", "歲", "男性", "女性", "RN-", id.as_str(), "住院第"] {
            assert!(!prompt.contains(identity), "{} {identity}", id.as_str());
        }
    }
    // 02 床先查證，03 床直接演練逾時，兩床都不列送出的文字。
    assert_eq!(shown, 11);
}

#[test]
fn role_boundaries_and_signed_snapshot_survive_current_source_changes() {
    let id = CaseId::Eval01;
    let initial = Workflow::initial_state();
    let state = &initial[id.idx()];
    for user in [Role::Incoming, Role::Executor, Role::System] {
        let text = page(user, id, state);
        for private in [
            "data-patient-summary",
            "data-source-record=",
            "/intake?bed=",
            "data-check=\"h1\"",
            "EVAL-01-P2",
        ] {
            assert!(!text.contains(private), "unexpected {private} in {user:?}");
        }
    }
    let admin = page(Role::Admin, id, state);
    assert!(admin.contains("data-source-record="));
    assert!(!admin.contains("/intake?bed="));
    let mut review = Workflow::apply(
        state,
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
    let text = page(Role::Outgoing, id, &review);
    assert!(text.contains("id=\"handoff-editor\""));
    assert!(text.contains("data-draft=\"undo\"") && text.contains("data-act=\"approve\""));
    assert_eq!(text.matches("data-isbar-field=").count(), 5);
    // Each publication check quotes this bed's own record, word for word.
    for key in ReviewKey::ALL {
        let (quote, cited) = check_fact(&text, key);
        let source = review.sources.iter().find(|s| s.id == cited).unwrap();
        assert!(!quote.is_empty() && escape_html(&source.text).contains(&quote));
    }
    review.checks = ReviewKey::ALL.to_vec();
    let mut approved = Workflow::apply(
        &review,
        id,
        "approve",
        &Default::default(),
        false,
        ISO8601::now_ms(),
    )
    .unwrap();
    let p2 = approved
        .sources
        .to_mut()
        .iter_mut()
        .find(|s| s.id.ends_with("-P2"))
        .unwrap();
    let original = p2.text.clone();
    let later = "後續更新的測試字串";
    p2.text = Cow::Borrowed(later);
    p2.fields
        .as_mut()
        .unwrap()
        .iter_mut()
        .find(|f| f.label == "本班病況")
        .unwrap()
        .text = Cow::Borrowed(later);
    let incoming = page(Role::Incoming, id, &approved);
    assert!(incoming.contains("data-patient-summary"));
    assert!(incoming.contains(&escape_html(&original)));
    assert!(!incoming.contains(later));
    // The receiving nurse reads short codes. The button keeps the full record and version.
    assert!(incoming.contains(">P2</button>") && !incoming.contains("［EVAL-01-P2"));
    assert!(incoming.contains(r#"data-cite-id="EVAL-01-P2" data-cite-version="v1.0""#));
    assert!(!incoming.contains("check-fact"));
    assert!(!incoming.contains("data-draft=\"clear\"") && !incoming.contains("/intake?bed="));
    assert!(page(Role::Outgoing, id, &approved).contains(later));
}

#[test]
fn unresolved_schedule_has_no_future_record_or_enabled_draft_control() {
    let id = CaseId::Demo02;
    let initial = Workflow::initial_state();
    let state = &initial[id.idx()];
    let before = page(Role::Outgoing, id, state);
    assert!(before.contains("data-check=\"h1\" required disabled"));
    assert_eq!(before.matches("disabled data-unavailable").count(), 3);
    assert!(!before.contains("id=\"record-DEMO-02-S5\""));
    let resolved = Workflow::apply(
        state,
        id,
        "resolve",
        &Default::default(),
        false,
        ISO8601::now_ms(),
    )
    .unwrap();
    let after = page(Role::Outgoing, id, &resolved);
    assert!(!after.contains("data-check=\"h1\" required disabled"));
    assert_eq!(after.matches("id=\"record-DEMO-02-S5\"").count(), 1);
    assert_eq!(after.matches("disabled data-unavailable").count(), 0);
}

#[test]
fn source_markup_and_missing_metadata_are_rendered_as_text() {
    let id = CaseId::Eval01;
    let mut state = Workflow::initial_state()[id.idx()].clone();
    let source = state
        .sources
        .to_mut()
        .iter_mut()
        .find(|s| s.id.ends_with("-S1"))
        .unwrap();
    source.title = Cow::Borrowed("");
    source.text = Cow::Borrowed("<i>合成文字</i>");
    let output = page(Role::Outgoing, id, &state);
    assert!(output.contains("<h4>待確認</h4>"));
    assert!(output.contains("&lt;i&gt;合成文字&lt;/i&gt;"));
    assert!(!output.contains("<i>合成文字</i>"));
}
