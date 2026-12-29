//! No local inference is performed in these tests. Check the rule paths
//! separately from any raw generator samples and any human evaluation.
use handoff_core::{generation, golden, isbar, workflow::Workflow, CaseId};
use serde_json::Value;
use std::collections::BTreeSet;

#[test]
fn challenge_rows_cover_distinct_failures_without_adding_to_the_frozen_batch() {
    let report = golden::challenge_report();
    let rows = report["rows"].as_array().unwrap();
    assert_eq!(report["policy"], golden::POLICY);
    assert_ne!(report["previous_policy"], report["policy"]);
    assert_eq!(report["total"], rows.len());
    assert_eq!(rows.len(), 25);
    let mut ids = BTreeSet::new();
    for row in rows {
        let id = row["id"].as_str().unwrap();
        assert!(ids.insert(id) && !golden::IDS.contains(&id));
        assert_eq!(row["pass"], row["expected"] == row["actual"]);
        assert_eq!(row["previous_pass"], row["expected"] == row["previous"]);
        assert_eq!(row["pass"], true, "{row}");
        println!("{row}");
    }
    assert_eq!(report["passed"], rows.len());
    assert_eq!(
        report["previous_passed"],
        rows.iter()
            .filter(|row| row["previous_pass"] == true)
            .count()
    );
    for key in [
        "Q01", "Q02", "Q03", "Q04", "Q05", "Q06", "Q11", "O01", "O02", "O03",
    ] {
        let row = rows.iter().find(|row| row["id"] == key).unwrap();
        assert_eq!(row["previous_pass"], false, "{key}");
    }
    assert_eq!(report, golden::challenge_report());
    assert_eq!(golden::empty()["trials"].as_array().unwrap().len(), 0);
}

#[test]
fn altered_boundaries_do_not_enter_the_s_column_even_if_characters_match() {
    let id = CaseId::Eval09;
    let fixture = Workflow::fixtures().fixture(id);
    let state = &Workflow::initial_state()[id.idx()];
    let input = Workflow::drafting_input(id, state).unwrap();
    let draft = Workflow::compile_draft(fixture, &input.sources).unwrap();
    let fields = isbar::parse(&draft).unwrap();
    let text = input
        .sources
        .iter()
        .find(|s| s.id.ends_with("-P2"))
        .unwrap()
        .fields
        .as_ref()
        .unwrap()
        .iter()
        .find(|f| f.label == "本班病況")
        .unwrap()
        .text
        .as_ref();
    for candidate in [
        text.replace("尚未", "尚，未"),
        text.replace("14:30", "14:，30"),
        text.replace("一杯", "一 杯"),
        text.replace("mL", "m、L"),
    ] {
        assert_ne!(candidate, text);
        assert_eq!(
            generation::preserved_text(&candidate),
            generation::preserved_text(text)
        );
        assert!(generation::assemble_observation(&candidate, &fields, &input.sources).is_err());
    }
    assert_eq!(
        generation::assemble_observation(text, &fields, &input.sources).unwrap(),
        draft
    );
}

#[test]
fn archived_evidence_cannot_be_relabelled_as_a_new_run() {
    let mut source: Value =
        serde_json::from_str(include_str!("../evidence/week15/report.json")).unwrap();
    assert!(golden::verify_report(&source).is_ok());
    source["release"] = "4.2.1".into();
    assert!(golden::verify_report(&source).is_err());
    source["release"] = env!("CARGO_PKG_VERSION").into();
    source["policy"] = golden::POLICY.into();
    assert!(golden::verify_report(&source).is_err());
}
