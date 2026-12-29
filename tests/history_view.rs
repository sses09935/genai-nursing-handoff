//! 清除與復原只影響本分頁。原始操作歷程和初始來源仍在站端。
use handoff_core::{
    engine::AbortToken, generation, render, workflow::Workflow, CaseId, Phase, Portal, Role,
};
use std::collections::BTreeSet;

fn initial() -> [handoff_core::CaseState; 13] {
    Workflow::fixtures_init_or_get(std::path::Path::new(env!("CARGO_MANIFEST_DIR")));
    Workflow::initial_state()
}
fn markers(html: &str) -> Vec<&str> {
    html.split("data-record=\"")
        .skip(1)
        .map(|s| s.split('"').next().unwrap())
        .collect()
}
#[test]
fn history_has_unique_stable_bookmarks_and_preserves_every_event() {
    let mut state = initial();
    let slot = CaseId::Eval04.idx();
    let mut e = state[slot].events.last().unwrap().clone();
    e.label = "開啟合成案例".into();
    e.detail = "演練明細 <核對>&".into();
    state[slot].events.push(e.clone());
    state[slot].events.push(e.clone());
    let before = state.clone();
    let html = render::history_page(Portal::Front, Role::Outgoing, &state, 1);
    assert_eq!(state, before);
    let old = markers(&html);
    assert_eq!(
        old.len(),
        state.iter().map(|s| s.events.len()).sum::<usize>()
    );
    assert_eq!(old.iter().collect::<BTreeSet<_>>().len(), old.len());
    assert!(old
        .iter()
        .all(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())));
    assert!(html.contains("id=\"history-clear\"") && html.contains("id=\"history-undo\""));
    assert!(html.contains("id=\"history-clear-dialog\"") && html.contains("id=\"history-cancel\""));
    assert!(html.contains("/case/EVAL-04?from=history&amp;record="));
    assert!(html.contains("演練明細 &lt;核對&gt;&amp;"));
    state[slot].events.push(e);
    let refreshed = render::history_page(Portal::Front, Role::Outgoing, &state, 2);
    let more = markers(&refreshed);
    assert_eq!(more.len(), old.len() + 1);
    assert!(old.iter().all(|id| more.contains(id)));
}
#[test]
fn roles_keep_their_own_navigation_and_details() {
    let mut state = initial();
    let mut e = state[0].events.last().unwrap().clone();
    e.label = "查閱測試".into();
    e.detail = "僅限本班可閱說明".into();
    state[0].events.push(e);
    let unprivileged = render::history_page(Portal::Back, Role::System, &state, 2);
    assert!(
        !unprivileged.contains("data-record-link")
            && !unprivileged.contains("id=\"history-clear\"")
    );
    assert!(!unprivileged.contains("僅限本班可閱說明"));
    let other = render::history_page(Portal::Front, Role::Executor, &state, 2);
    assert!(!other.contains("僅限本班可閱說明"));
    assert!(other.contains("/case/DEMO-01?from=history&amp;record="));
    let admin = render::history_page(Portal::Back, Role::Admin, &state, 2);
    assert!(admin.contains("/admin/case/DEMO-01?from=history&amp;record="));
    assert!(admin.contains("僅限本班可閱說明"));
    assert!(admin.contains("/admin/data#reset-recovery"));
    assert!(admin.contains("history-sources"));
}
#[test]
fn clean_state_and_reset_do_not_inherit_hidden_records() {
    let mut state = initial();
    let first = render::history_page(Portal::Front, Role::Incoming, &state, 1);
    let before = markers(&first);
    state[0].reset_epoch = Some("replacement-epoch".to_string());
    let after = render::history_page(Portal::Front, Role::Incoming, &state, 2);
    let next = markers(&after);
    assert_eq!(before.len(), next.len());
    assert_eq!(
        before.iter().filter(|x| !next.contains(x)).count(),
        state[0].events.len()
    );
    assert!(first.contains("初始合成病況來源（13 床）"));
}
#[test]
fn only_an_editable_outgoing_draft_exposes_clear_and_revisions() {
    let id = CaseId::Eval04;
    let mut bed = initial()[id.idx()].clone();
    let page = |r, s: &handoff_core::CaseState| {
        render::case_page(Portal::Front, r, id, s, 1, 1, None, None)
    };
    assert!(!page(Role::Outgoing, &bed).contains("data-draft=\"clear\""));
    bed.draft =
        generation::template(Workflow::fixtures().fixture(id), &bed, &AbortToken::new()).draft;
    bed.phase = Phase::Review;
    let editing = page(Role::Outgoing, &bed);
    for action in [
        "clear",
        "undo",
        "redo",
        "versions",
        "confirm-clear",
        "restore",
    ] {
        assert!(editing.contains(&format!("data-draft=\"{action}\"")));
    }
    assert!(!page(Role::Incoming, &bed).contains("data-draft=\"clear\""));
    bed.phase = Phase::Receive;
    assert!(!page(Role::Outgoing, &bed).contains("data-draft=\"clear\""));
}
