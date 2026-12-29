//! Local teaching cases only. No actual administrative records.
mod common;
use handoff_core::{
    clinical::Progress, intake::Record, render::triage, workflow::Workflow, CaseId, CaseState,
    Phase, QuestionItem,
};

type Cases = [CaseState; 13];

fn query(filter: &str, text: &str) -> Vec<(String, String)> {
    vec![("filter".into(), filter.into()), ("q".into(), text.into())]
}

fn csv(cases: &Cases, filter: &str, q: &str) -> String {
    String::from_utf8(triage::export(cases, 7, &query(filter, q)).unwrap()).unwrap()
}

fn count(cases: &Cases, filter: &str) -> usize {
    let summary = triage::summary(cases);
    summary
        .split_once(&format!("data-triage-count=\"{filter}\">"))
        .unwrap()
        .1
        .split_once('<')
        .unwrap()
        .0
        .parse()
        .unwrap()
}

fn unanswered() -> QuestionItem {
    QuestionItem {
        id: "q".into(),
        text: "=私有問題,姓名".into(),
        answer: String::new(),
        version: 1,
        asked_by: None,
        answered_by: None,
    }
}

#[test]
fn initial_tasks_are_not_open_after_acceptance_and_conflict_is_visible() {
    let cases = Workflow::initial_state();
    assert!(cases.iter().all(|c| c.tasks.iter().any(|t| !t.done)));
    assert_eq!(count(&cases, "tasks"), 0);
    assert_eq!(count(&cases, "conflict"), 1);
    assert_eq!(count(&cases, "needs"), 1);
    let view = triage::page(&cases, 1, &[]).unwrap();
    assert!(view.contains(r#"data-triage-case="DEMO-02""#));
    assert_eq!(view.matches("data-triage-case=").count(), 1);
    assert!(view.contains("href=\"/admin/case/DEMO-02\""));
    assert_eq!(csv(&cases, "all", "").lines().count(), 14);
    assert_eq!(csv(&cases, "prepare", "").lines().count(), 13);
    assert_eq!(csv(&cases, "tasks", "").lines().count(), 1);
    assert!(triage::page(&cases, 1, &query("tasks", ""))
        .unwrap()
        .contains("id=\"triage-empty\""));
}

#[test]
fn union_and_priority_count_each_bed_once_even_with_multiple_flags() {
    let mut cases = Workflow::initial_state();
    cases[0].phase = Phase::Review;
    cases[1].details.intake = Some(Record {
        bed: "DEMO-02".into(),
        mode: "clean".into(),
        version: "sample".into(),
        token: String::new(),
        consented_at: String::new(),
        consented_by: String::new(),
        confirmed_at: String::new(),
        confirmed_by: String::new(),
        p2_id: String::new(),
        p2_time: String::new(),
        p2_version: String::new(),
        p2_text: String::new(),
        turns: vec![],
        masked_count: 0,
    });
    cases[2].phase = Phase::Receive;
    cases[3].phase = Phase::Receive;
    cases[3].questions = vec![unanswered(), unanswered()];
    cases[4].phase = Phase::Tasks;
    cases[5].phase = Phase::Done;
    for (key, n) in [
        ("needs", 5),
        ("conflict", 1),
        ("intake", 1),
        ("questions", 1),
        ("tasks", 1),
        ("review", 1),
        ("receive", 2),
    ] {
        assert_eq!(count(&cases, key), n, "{key}");
        assert_eq!(csv(&cases, key, "").lines().count(), n + 1, "{key}");
    }
    let expected = vec!["DEMO-02", "EVAL-01", "EVAL-02", "DEMO-01", "DEMO-03"];
    let export = csv(&cases, "needs", "");
    assert_eq!(
        export
            .lines()
            .skip(1)
            .map(|line| line.split(',').nth(1).unwrap())
            .collect::<Vec<_>>(),
        expected
    );
    let page = triage::page(&cases, 7, &[]).unwrap();
    assert_eq!(
        page.split("data-triage-case=\"")
            .skip(1)
            .map(|row| row.split('"').next().unwrap())
            .collect::<Vec<_>>(),
        expected
    );
    assert!(page.contains("未解疑問 2 則"));
    cases[3]
        .questions
        .iter_mut()
        .for_each(|q| q.answer = "已核對".into());
    for t in cases[4].tasks.to_mut() {
        t.done = true;
    }
    assert_eq!(count(&cases, "questions"), 0);
    assert_eq!(count(&cases, "tasks"), 0);
    assert_eq!(count(&cases, "needs"), 4);
}

#[test]
fn filters_and_search_match_the_same_rows_in_page_and_csv() {
    let mut cases = Workflow::initial_state();
    cases[CaseId::Eval01.idx()].phase = Phase::Review;
    for text in ["11", "11 床", "EVAL-01", "eval01", "eval-01"] {
        let html = triage::page(&cases, 7, &query("review", text)).unwrap();
        let output = csv(&cases, "review", text);
        assert_eq!(html.matches("data-triage-case=").count(), 1);
        assert!(html.contains("data-triage-case=\"EVAL-01\"") && output.lines().count() == 2);
        assert!(output.contains("7,EVAL-01,待覆核"));
        assert!(html.contains("/admin/triage.csv?filter=review&amp;q="));
    }
    assert!(csv(&cases, "all", "01").contains("DEMO-01"));
    assert!(!csv(&cases, "all", "01").contains("EVAL-01"));
    assert_eq!(csv(&cases, "all", "EVAL").lines().count(), 11);
    assert_eq!(csv(&cases, "receive", "11").lines().count(), 1);
    assert_eq!(csv(&cases, "all", "99床").lines().count(), 1);
}

#[test]
fn csv_has_bom_and_only_fixed_columns_and_no_clinical_or_free_text() {
    let mut cases = Workflow::initial_state();
    let c = &mut cases[3];
    c.phase = Phase::Tasks;
    c.draft = "=私有文字".into();
    c.questions.push(unanswered());
    c.details.return_reason = "@簽認輸入".into();
    let task = c.tasks[0].id.to_string();
    c.details.tracks.insert(
        task,
        vec![Progress {
            state: "transfer".into(),
            owner: "私人姓名".into(),
            note: "私有文字\n+公式".into(),
            ..Progress::default()
        }],
    );
    let data = csv(&cases, "all", "");
    assert!(data.as_bytes().starts_with(&[0xef, 0xbb, 0xbf]));
    for field in [
        "私有",
        "簽認輸入",
        "私人姓名",
        "公式",
        "病人",
        "胸壁",
        "床號",
    ] {
        assert!(!data.contains(field));
    }
    for line in data.lines() {
        assert_eq!(line.split(',').count(), 11);
        for field in line.split(',') {
            assert!(!field.starts_with(['=', '+', '-', '@', '\t']));
        }
    }
    cases[3].questions.clear();
    assert!(csv(&cases, "tasks", "11").contains("下一班確認接手"));
}

#[test]
fn reject_ambiguous_inputs_and_escape_search_text() {
    let state = Workflow::initial_state();
    let mut repeated = query("all", "");
    repeated.push(("filter".into(), "tasks".into()));
    for bad in [
        repeated,
        query("other", ""),
        query("all", &"a".repeat(49)),
        query("all", "a\nb"),
    ] {
        assert_eq!(triage::page(&state, 1, &bad).unwrap_err().status, 400);
        assert_eq!(triage::export(&state, 1, &bad).unwrap_err().status, 400);
    }
    let text = "<u>測試</u>";
    let page = triage::page(&state, 1, &query("all", text)).unwrap();
    assert!(!page.contains(text));
    assert!(page.contains("&lt;u&gt;測試&lt;/u&gt;"));
    assert!(!csv(&state, "all", text).contains(text));
}

#[test]
fn page_and_export_only_serve_administrators_and_do_not_change_progress() {
    use common::{login_cookie, mk_get, new_engine, TempDir};
    use handoff_core::{Portal, Role};
    let isolated = TempDir::new("triage-only");
    let service = new_engine(&isolated, None, None);
    let admin = login_cookie(&service, Role::Admin, Portal::Back);
    let monitor = login_cookie(&service, Role::System, Portal::Back);
    let outgoing = login_cookie(&service, Role::Outgoing, Portal::Front);
    let before = service.get_cases_snapshot();
    for path in [
        "/admin/triage?filter=all&q=11",
        "/admin/triage.csv?filter=all&q=11",
    ] {
        for blocked in ["", &monitor, &outgoing] {
            assert_ne!(service.handle(&mk_get(path, blocked, "")).status(), 200);
        }
        let response = service.handle(&mk_get(path, &admin, ""));
        assert_eq!(response.status(), 200);
        let data = std::str::from_utf8(response.body()).unwrap();
        assert!(data.contains("EVAL-01"));
        assert!(!data.contains("EVAL-02"));
        if path.contains(".csv") {
            assert!(response
                .header("Content-Type")
                .unwrap()
                .starts_with("text/csv"));
            assert!(response
                .header("Content-Disposition")
                .unwrap()
                .starts_with("attachment;"));
            assert!(response
                .header("Cache-Control")
                .unwrap()
                .contains("no-store"));
            assert_eq!(data.lines().count(), 2);
        }
    }
    let after = service.get_cases_snapshot();
    assert_eq!(before.0, after.0);
    assert_eq!(before.2, after.2);
}
