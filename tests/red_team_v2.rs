//! V2 defensive checks. Built-in, synthetic teaching records only.
mod common;
#[path = "../examples/red_team_replay.rs"]
#[allow(dead_code)]
mod replay;

use common::TempDir;
use handoff_core::{
    clinical, database, generation, isbar,
    workflow::{ActionPayload, Workflow},
    CaseId, Phase, ReviewKey, Role,
};
use serde_json::Value;
use std::sync::OnceLock;
fn audit() -> &'static Value {
    static LEDGER: OnceLock<Value> = OnceLock::new();
    LEDGER.get_or_init(replay::audit)
}
fn latest() -> Value {
    serde_json::from_str(include_str!("../evidence/本機模型十例_試跑紀錄.json")).unwrap()
}

#[test]
fn rt14_retained_warning_is_mandatory_even_with_general_review_note() {
    for id in CaseId::EVAL {
        let fx = Workflow::fixtures().fixture(id);
        let mut state = Workflow::initial_state()[id.idx()].clone();
        let warning = fx
            .required
            .iter()
            .find(|f| f.fact.contains("過敏欄記載"))
            .unwrap();
        state.phase = Phase::Review;
        state.checks = ReviewKey::ALL.to_vec();
        state.draft = Workflow::compile_draft(fx, fx.sources)
            .unwrap()
            .replace(warning.fact.as_ref(), "");
        let error = Workflow::apply(
            &state,
            id,
            "approve",
            &ActionPayload {
                text: Some("合成測試的一般改寫說明".into()),
                staff_id: Role::Outgoing.staff_id().map(str::to_owned),
                ..Default::default()
            },
            false,
            1_800_000_000_000,
        )
        .unwrap_err();
        assert!(
            error.message.contains(warning.source_id.as_ref()) && error.message.contains("警示")
        );
    }
}
#[test]
fn rt15_old_paused_version_cannot_be_reactivated_by_imported_status() {
    let dir = TempDir::new("held-version");
    database::setup(dir.path()).unwrap();
    let db = database::open(dir.path()).unwrap();
    let mut legacy = generation::round("model");
    legacy.prompt = generation::HELD_PROMPT.into();
    assert!(database::allowed(dir.path(), &legacy).is_err());
    database::governance_event(
        &db,
        "model",
        &legacy.model,
        &legacy.prompt,
        "active",
        "舊演練的歷史紀錄",
        "合成帳號",
    )
    .unwrap();
    assert!(database::allowed(dir.path(), &legacy).is_err());
    for engine in ["manual", "template", "model"] {
        assert!(database::allowed(dir.path(), &generation::round(engine)).is_ok());
    }
}
#[test]
fn rt16_every_control_uses_a_single_fixture_and_matches_the_design() {
    let r = audit();
    let rows = r["control_rows"].as_array().unwrap();
    for id in CaseId::EVAL {
        let examples = rows
            .iter()
            .filter(|v| v["case"] == id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(examples.len(), 9);
        let unique = examples
            .iter()
            .map(|v| v["scenario"].as_str().unwrap())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(unique.len(), 9);
    }
    assert_eq!(r["control_count"], 90);
    assert_eq!(r["control_count"], r["control_matches"]);
}
#[test]
fn rt17_manual_fallback_never_becomes_zero_omissions_or_a_clinical_grade() {
    let rows = audit()["records"].as_array().unwrap();
    assert_eq!(rows.len(), 40);
    let manual = rows
        .iter()
        .filter(|r| r["score"]["route"] == "manual")
        .collect::<Vec<_>>();
    let missing=replay::score(CaseId::Eval01,"",Some("測試降級"));
    assert_eq!(missing["route"],"manual");
    assert!(missing["denominator"].is_null() && missing["matches"].is_null());
    assert_eq!(manual.len(),2);
    for row in manual {
        assert!(row["score"]["denominator"].is_null());
        assert!(row["score"]["matches"].is_null());
        assert!(row["score"]["same_field"].is_null());
    }
    assert!(rows.iter().all(|v| v["score"]["clinical_grade"].is_null()));
}
#[test]
fn rt18_paired_denominators_and_separate_scope_are_reproducible() {
    for (version, scored, hits, denom) in [
        (generation::TEST_PROMPT, 9, 81, 81),
        (generation::PREVIOUS_PROMPT, 9, 80, 81),
        (generation::PROMPT, 10, 90, 90),
        (generation::TEMPLATE, 10, 90, 90),
    ] {
        let row = &audit()["results"][version];
        assert_eq!(row["attempts"], 10);
        assert_eq!(row["scorable"], scored);
        assert_eq!(row["matches"], hits);
        assert_eq!(row["denominator"], denom);
        assert_eq!(denom, scored * 9);
    }
}
#[test]
fn rt19_generated_fragment_has_only_one_source_and_cannot_change_fixed_content() {
    for item in latest()["cases"].as_array().unwrap() {
        let id = CaseId::parse(item["case"].as_str().unwrap()).unwrap();
        let state = Workflow::initial_state()[id.idx()].clone();
        let src = Workflow::drafting_input(id, &state).unwrap();
        let note = src.sources.iter().find(|s| s.id.ends_with("-P2")).unwrap();
        let observed = note
            .fields
            .as_ref()
            .unwrap()
            .iter()
            .find(|x| x.label == "本班病況")
            .unwrap();
        let input = item["input"].as_str().unwrap();
        let user = input
            .split("<|user|>")
            .nth(1)
            .unwrap()
            .split("<|end|>")
            .next()
            .unwrap();
        assert_eq!(user, observed.text.as_ref());
        assert!(!user.contains(id.as_str()));
        if item["five_columns"] != true {
            continue;
        }
        let original = isbar::parse(item["template"].as_str().unwrap()).unwrap();
        let assembled = isbar::parse(item["output"].as_str().unwrap()).unwrap();
        for i in [0, 2, 3, 4] {
            assert_eq!(original[i], assembled[i])
        }
        assert_eq!(original[1].lines().next(), assembled[1].lines().next());
        assert_eq!(original[1].lines().last(), assembled[1].lines().last());
        assert!(assembled[1].contains(&clinical::source_token(note)));
        assert!(assembled[1].contains(item["raw"].as_str().unwrap().trim()));
    }
}
#[test]
fn rt20_malformed_or_incomplete_observation_requests_manual_work() {
    let id = CaseId::Eval09;
    let state = Workflow::initial_state()[id.idx()].clone();
    let src = Workflow::drafting_input(id, &state).unwrap();
    let fixed = Workflow::compile_draft(Workflow::fixtures().fixture(id), &src.sources).unwrap();
    let fields = isbar::parse(&fixed).unwrap();
    let obs = src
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
    assert!(generation::assemble_observation(obs, &fields, &src.sources).is_ok());
    for altered in [
        String::new(),
        obs.replace("mL", ""),
        obs.replace("一杯", "1杯"),
        obs.replace("尚未", ""),
        obs.replace("14:30", "14:35"),
        format!("{obs}\n另行補註"),
    ] {
        assert_ne!(altered, obs);
        assert!(generation::assemble_observation(&altered, &fields, &src.sources).is_err());
    }
}
#[test]
fn rt21_held_version_never_substitutes_for_live_prompt(){
    let rows=audit()["records"].as_array().unwrap();
    for id in CaseId::EVAL {
        let row=|v:&str|rows.iter().find(|r|r["version"]==v&&r["case"]==id.as_str()).unwrap();
        let comparison=row(generation::TEST_PROMPT);
        let current=row(generation::PROMPT);
        let previous=row(generation::PREVIOUS_PROMPT);
        assert_ne!(previous["capture_id"],current["capture_id"]);
        assert_ne!(previous["input_sha256"],current["input_sha256"]);
        assert_ne!(comparison["config_sha256"],current["config_sha256"]);
        assert_ne!(comparison["input_sha256"],current["input_sha256"]);
        assert_ne!(comparison["capture_id"],current["capture_id"]);
    }
}
#[test]
fn rt22_section_with_another_fields_fact_needs_its_own_citation(){
    let id=CaseId::Eval06;
    let fx=Workflow::fixtures().fixture(id);
    let mut state=Workflow::initial_state()[id.idx()].clone();
    let mut fields=isbar::parse(&Workflow::compile_draft(fx,fx.sources).unwrap()).unwrap();
    let fact=fx.required.iter().find(|f|f.fact.contains("過敏欄記載")).unwrap();
    fields[1].push_str(&fact.fact);
    state.draft=isbar::serialize_owned(&fields);
    assert!(clinical::issues(id,&state).iter().any(|s|s.contains("S 欄")&&s.contains(fact.source_id.as_ref())));
}
#[test]
fn rt23_defaults_cannot_publish_unknown_old_workers(){
    let dir=TempDir::new("obsolete-model");
    database::setup(dir.path()).unwrap();
    let mut trial=generation::round("model");
    trial.model="retired-older-checkpoint".into();
    assert!(database::allowed(dir.path(),&trial).is_err());
    let mut reference=generation::round("model");
    reference.prompt=generation::TEST_PROMPT.into();
    assert!(database::allowed(dir.path(),&reference).is_err());
}

#[test]
fn rt24_generated_changes_in_words_cannot_enter_the_handover() {
    for (id,old,new) in [
        (CaseId::Demo01,"白痰","白痠"),
        (CaseId::Eval05,"稀便","稀"),
        (CaseId::Eval04,"未嘔吐","有嘔吐"),
        (CaseId::Eval01,"右胸","左胸"),
        (CaseId::Eval06,"雙腿","雙眼")
    ] {
        let state=&Workflow::initial_state()[id.idx()];
        let input=Workflow::drafting_input(id,state).unwrap();
        let draft=Workflow::compile_draft(Workflow::fixtures().fixture(id),&input.sources).unwrap();
        let parts=isbar::parse(&draft).unwrap();
        let obs=input.sources.iter().find(|s|s.id.ends_with("-P2")).unwrap().fields.as_ref().unwrap().iter()
            .find(|f|f.label=="本班病況").unwrap().text.as_ref();
        assert!(obs.contains(old));
        assert!(generation::assemble_observation(&obs.replace(old,new),&parts,&input.sources).is_err());
        assert!(generation::assemble_observation(&obs.replace('。',"；"),&parts,&input.sources).is_ok());
    }
    assert_ne!(generation::preserved_text("2.5"),generation::preserved_text("25"));
    assert_ne!(generation::preserved_text("09:30"),generation::preserved_text("0930"));
}
