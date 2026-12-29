//! Policy holds, retest provenance, and distinct sign-off in the teaching station.
mod common;
use common::*;
use handoff_core::{
    assessment::Batch, database, eval::EvaluationStore, generation, governance, json::Json,
    workflow::Workflow, CaseId, Phase, Portal, ReviewKey, Role,
};
use serde_json::json;

fn rating(dir: &TempDir, engine: &str, case: &str, attrs: serde_json::Value) {
    let mut ev = EvaluationStore::new(dir.path(), Workflow::fixtures().cases[3..].to_vec());
    ev.ensure_loaded().unwrap();
    let batch = Batch::new("QA430", engine, "1").unwrap();
    let mut data = attrs;
    data["engine"] = json!(engine);
    data["stopFlags"] = json!(["missed-warning"]);
    let body = json!({"revision":0,"record":data});
    ev.write_batch(
        &batch,
        case,
        &Json::parse(&serde_json::to_vec(&body).unwrap()).unwrap(),
    )
    .unwrap();
}
fn apply(
    dir: &TempDir,
    engine: &str,
    action: &str,
    seq: i64,
    case: &str,
    reviewer: &str,
    accept: &str,
) -> database::Result<()> {
    governance::change(
        &workspace_dir(),
        dir.path(),
        &[
            ("engine".into(), engine.into()),
            ("seq".into(), seq.to_string()),
            ("case".into(), case.into()),
            ("reason".into(), "合成重大事件，追蹤及修正回測".into()),
            ("action".into(), action.into()),
            ("tester".into(), "QA-1".into()),
            ("reviewer".into(), reviewer.into()),
            ("signed".into(), "yes".into()),
            ("accepted".into(), accept.into()),
            ("confirm".into(), Role::Admin.username().into()),
            (
                "residualRisk".into(),
                "尚需人工覆核，由教學管理者逐次監測。".into(),
            ),
            ("fixedEvidence".into(), "原有固定對照題，查本輪紀錄".into()),
            (
                "freshEvidence".into(),
                "獨立合成新題 W16-N1，查本輪紀錄".into(),
            ),
        ],
        Role::Admin,
    )
    .map(|_| ())
}
fn status(dir: &TempDir, engine: &str) -> (i64, String) {
    let (model, prompt) = governance::version(engine).unwrap();
    database::status(&database::open(dir.path()).unwrap(), engine, model, prompt).unwrap()
}
#[test]
fn missing_partial_and_misassigned_versions_hold_the_evaluated_mode_only() {
    for mode in ["model", "template"] {
        for meta in [
            json!({}),
            json!({"modelVersion":"old"}),
            json!({"modelVersion":"wrong","promptVersion":"future"}),
        ] {
            let dir = TempDir::new("430-scope");
            rating(&dir, mode, "EVAL-01", meta);
            assert_eq!(status(&dir, mode), (1, "paused".into()));
            for arm in ["model", "template", "manual"] {
                assert_eq!(
                    database::allowed(dir.path(), &generation::round(arm)).is_err(),
                    arm == mode
                );
            }
        }
    }
}

#[test]
fn incident_requires_original_controls_and_distinct_signoff() {
    let dir = TempDir::new("430-recheck");
    let gate =
        |action, n, id, reviewer, accept| apply(&dir, "template", action, n, id, reviewer, accept);
    rating(&dir, "template", "EVAL-02", json!({}));
    rating(&dir, "template", "EVAL-03", json!({}));
    assert!(gate("retest", 2, "EVAL-04", "QA-2", "yes").is_err());
    gate("retest", 2, "EVAL-02", "QA-2", "yes").unwrap();
    assert_eq!(status(&dir, "template"), (3, "paused".into()));
    assert!(gate("resume", 3, "EVAL-02", "QA-2", "yes").is_err());
    gate("retest", 3, "EVAL-03", "QA-2", "yes").unwrap();
    assert_eq!(status(&dir, "template"), (4, "tested".into()));
    let db = database::open(dir.path()).unwrap();
    let proof = database::setting(&db, "release-review-430:template")
        .unwrap()
        .unwrap();
    let data: serde_json::Value = serde_json::from_str(&proof).unwrap();
    assert_eq!(data["passed"].as_array().unwrap().len(), 2);
    assert_eq!(data["fresh"]["case"], "W16-N1");
    assert_ne!(data["fresh"]["source"], data["fixed"]["source"]);
    assert!(gate("resume", 4, "", "qa-1", "yes").is_err());
    assert!(gate("resume", 4, "", "QA-2", "").is_err());
    assert!(gate("resume", 3, "", "QA-2", "yes").is_err());
    assert!(database::allowed(dir.path(), &generation::round("template")).is_err());
    gate("resume", 4, "", "QA-2", "yes").unwrap();
    assert_eq!(status(&dir, "template"), (5, "active".into()));
    let cleared = database::setting(&db, "release-review-430:template")
        .unwrap()
        .unwrap();
    let closed: serde_json::Value = serde_json::from_str(&cleared).unwrap();
    assert_eq!(closed["originals"], json!([]));
    assert_eq!(closed["fresh"], json!(null));
    assert!(database::setting(&db, "release-review-430:")
        .unwrap()
        .is_none());
    let decision: String = db
        .query_row("SELECT reason FROM governance WHERE seq=5", [], |r| {
            r.get(0)
        })
        .unwrap();
    for mark in [
        "W16-N1",
        "QA-1",
        "QA-2",
        "EVAL-02",
        "EVAL-03",
        "殘餘風險",
        "評分原件",
    ] {
        assert!(decision.contains(mark), "missing {mark}");
    }
}
#[test]
fn no_reuse_of_prior_evidence_after_new_incident() {
    let dir = TempDir::new("430-second");
    rating(&dir, "template", "EVAL-01", json!({}));
    apply(&dir, "template", "retest", 1, "EVAL-01", "QA-2", "yes").unwrap();
    rating(&dir, "template", "EVAL-02", json!({}));
    assert_eq!(status(&dir, "template"), (3, "paused".into()));
    assert!(apply(&dir, "template", "resume", 2, "", "QA-2", "yes").is_err());
    let db = database::open(dir.path()).unwrap();
    assert_eq!(
        governance::affected(&db, "template", generation::TEMPLATE, generation::RULES).unwrap(),
        ["EVAL-01", "EVAL-02"]
    );
    let proof = database::setting(&db, "release-review-430:template")
        .unwrap()
        .unwrap();
    let data: serde_json::Value = serde_json::from_str(&proof).unwrap();
    assert_eq!(data["passed"], json!([]));
    assert_eq!(data["fresh"], json!(null));
}

#[test]
fn legacy_unknown_versions_persist_across_reopen_and_resume_once() {
    let dir = TempDir::new("430-legacy");
    database::setup(dir.path()).unwrap();
    let db = database::open(dir.path()).unwrap();
    governance::flag_case(&db, "template", "unknown", "unknown", "EVAL-04").unwrap();
    database::governance_event(
        &db,
        "template",
        "unknown",
        "unknown",
        "paused",
        "合成案例",
        "評估規則",
    )
    .unwrap();
    for _ in 0..2 {
        database::setup(dir.path()).unwrap();
        assert_eq!(status(&dir, "template"), (2, "paused".into()));
    }
    assert!(apply(&dir, "template", "retest", 2, "EVAL-03", "QA-2", "yes").is_err());
    apply(&dir, "template", "retest", 2, "EVAL-04", "QA-2", "yes").unwrap();
    apply(&dir, "template", "resume", 3, "", "QA-2", "yes").unwrap();
    database::setup(dir.path()).unwrap();
    assert_eq!(status(&dir, "template"), (4, "active".into()));
}

#[test]
fn archive_link_binds_run_bed_version_and_content() {
    let dir = TempDir::new("430-link");
    let e = new_engine(&dir, None, None);
    let out = login_cookie(&e, Role::Outgoing, Portal::Front);
    let id = CaseId::Eval01;
    assert_eq!(
        post_action(&e, &out, id, "generate", r#"{"confirmed":true}"#).status(),
        200
    );
    for key in ReviewKey::ALL {
        assert_eq!(
            post_action(
                &e,
                &out,
                id,
                "check",
                &json!({"key":key.as_str(),"checked":true}).to_string()
            )
            .status(),
            200
        );
    }
    assert_eq!(
        post_action(
            &e,
            &out,
            id,
            "approve",
            &json!({"staffId":Role::Outgoing.staff_id().unwrap()}).to_string()
        )
        .status(),
        200
    );
    assert_eq!(case_snapshot(&e, id).phase, Phase::Receive);
    let p = database::publications(dir.path(), Some(id.as_str()))
        .unwrap()
        .pop()
        .unwrap();
    let data = json!({"initial":{"text":p.run.initial},"confirmed":{"text":p.confirmed},
        "cutoff":p.cutoff,"sourceVersion":p.source_version,"b":{"segments":format!("封存 {} · v{} · 10 ms · 5 tokens",p.run.id,p.version)}});
    rating(&dir, "template", id.as_str(), data);
    let db = database::open(dir.path()).unwrap();
    let msg: String = db
        .query_row("SELECT reason FROM governance WHERE seq=1", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(msg.contains(&p.run.id));
    e.stop();
}

#[test]
fn policy_forms_show_remaining_beds_and_refuse_to_reopen_on_failed_signoff() {
    let d = TempDir::new("430-policy-ui");
    let server = new_engine(&d, None, None);
    let token = login_cookie(&server, Role::Admin, Portal::Back);
    let path = "/admin/governance";
    let load = || {
        let r = server.handle(&mk_get(path, &token, ""));
        assert_eq!(r.status(), 200);
        String::from_utf8(r.body().to_vec()).unwrap()
    };
    let post = |fields: &str, ok: bool| {
        let form = format!("engine=template&reason=QA430-rehearsal&{fields}");
        let r = server.handle(&mk_form(path, &token, form.as_bytes()));
        assert_eq!(r.status(), 303);
        let url = r.header("Location").unwrap();
        assert!(url.contains(if ok { "msg=" } else { "err=" }), "{url}");
    };
    assert!(load().contains("停用此版"));
    post("seq=0&action=pause&case=EVAL-04", true);
    assert!(load().contains("name=\"tester\""));
    post("seq=1&action=retest&case=EVAL-03&tester=QA-A", false);
    post("seq=1&action=retest&case=EVAL-04&tester=QA-A", true);
    let html = load();
    for key in [
        "W16-N1",
        "EVAL-04",
        "reviewer",
        "accepted",
        "residualRisk",
        "待簽認",
    ] {
        assert!(html.contains(key), "missing {key}");
    }
    let sign=format!("seq=2&action=resume&signed=yes&confirm={}&fixedEvidence=QA-FIX&freshEvidence=QA-NEW&residualRisk=observed-workload&accepted=yes",Role::Admin.username());
    post(&format!("{sign}&reviewer=qa-a"), false);
    assert_eq!(status(&d, "template"), (2, "tested".into()));
    post(&format!("{sign}&reviewer=QA-B"), true);
    assert_eq!(status(&d, "template"), (3, "active".into()));
    assert!(load().contains("observed-workload"));
    server.stop();
}

#[test]
fn supplemental_archive_replays_the_matching_source_cutoff() {
    let dir = TempDir::new("430-supplement");
    let e = new_engine(&dir, None, None);
    let out = login_cookie(&e, Role::Outgoing, Portal::Front);
    let admin = login_cookie(&e, Role::Admin, Portal::Back);
    let id = CaseId::Eval02;
    assert_eq!(
        post_action(&e, &out, id, "generate", r#"{"confirmed":true}"#).status(),
        200
    );
    drive_to_phase(&e, id, Phase::Receive, &out, "", "");
    let update = json!({"id":id.as_str(),"revision":e.get_cases_snapshot().2[id.idx()],"action":"updateSource","payload":{}});
    assert_eq!(
        e.handle(&mk_post(
            "/admin/api/action",
            &admin,
            update.to_string().as_bytes()
        ))
        .status(),
        200
    );
    drive_to_phase(&e, id, Phase::Receive, &out, "", "");
    let mut pubs = database::publications(dir.path(), Some(id.as_str())).unwrap();
    pubs.sort_by_key(|p| p.version);
    assert_eq!(pubs.len(), 2);
    let mut ev = EvaluationStore::new(dir.path(), Workflow::fixtures().cases[3..].to_vec());
    ev.ensure_loaded().unwrap();
    for p in pubs {
        let input = json!({"revision":0,"record":{"engine":"template","initial":{"text":p.run.initial},"confirmed":{"text":p.confirmed},
            "cutoff":p.cutoff,"sourceVersion":p.source_version,"b":{"segments":format!("封存 {} · v{} · 10 ms · 5 tokens",p.run.id,p.version)},"stopFlags":["missed-warning"]}});
        let b = Batch::new("QA430", "template", &p.version.to_string()).unwrap();
        ev.write_batch(
            &b,
            id.as_str(),
            &Json::parse(&serde_json::to_vec(&input).unwrap()).unwrap(),
        )
        .unwrap();
    }
    apply(&dir, "template", "retest", 2, id.as_str(), "QA-2", "yes").unwrap();
    assert_eq!(status(&dir, "template"), (3, "tested".into()));
    let db = database::open(dir.path()).unwrap();
    let proof = database::setting(&db, "release-review-430:template")
        .unwrap()
        .unwrap();
    let data: serde_json::Value = serde_json::from_str(&proof).unwrap();
    assert_eq!(data["passed"].as_array().unwrap().len(), 2);
    assert_ne!(data["passed"][0]["source"], data["passed"][1]["source"]);
    assert_eq!(data["originals"][1]["supplemental"], true);
    e.stop();
}

#[test]
fn decision_failure_rolls_back_review_and_does_not_resume() {
    let d = TempDir::new("430-fail-closed");
    rating(&d, "template", "EVAL-04", json!({}));
    apply(&d, "template", "retest", 1, "EVAL-04", "QA-2", "yes").unwrap();
    let db = database::open(d.path()).unwrap();
    let proof = database::setting(&db, "release-review-430:template").unwrap();
    db.execute_batch(
        "CREATE TRIGGER synthetic_hold BEFORE UPDATE ON settings
        WHEN NEW.name='release-review-430:template'
        BEGIN SELECT RAISE(ABORT, 'synthetic storage error'); END;",
    )
    .unwrap();
    assert!(apply(&d, "template", "resume", 2, "", "QA-2", "yes").is_err());
    assert_eq!(status(&d, "template"), (2, "tested".into()));
    assert_eq!(
        database::setting(&db, "release-review-430:template").unwrap(),
        proof
    );
    assert!(database::allowed(d.path(), &generation::round("template")).is_err());
    db.execute_batch("DROP TRIGGER synthetic_hold;").unwrap();
    apply(&d, "template", "resume", 2, "", "QA-2", "yes").unwrap();
    assert_eq!(status(&d, "template"), (3, "active".into()));
}

#[test]
fn legacy_tested_and_failed_model_rechecks_cannot_reopen_without_current_proof() {
    let dir = TempDir::new("430-old-tested");
    database::setup(dir.path()).unwrap();
    let db = database::open(dir.path()).unwrap();
    database::governance_event(
        &db,
        "model",
        generation::MODEL,
        generation::PROMPT,
        "tested",
        "舊版只做一題",
        "教學管理者",
    )
    .unwrap();
    assert!(apply(&dir, "model", "resume", 1, "", "QA-2", "yes").is_err());
    apply(&dir, "model", "pause", 1, "EVAL-01", "QA-2", "yes").unwrap();
    governance::change(
        dir.path(),
        dir.path(),
        &[
            ("engine".into(), "model".into()),
            ("seq".into(), "2".into()),
            ("case".into(), "EVAL-01".into()),
            ("reason".into(), "測試缺少模型時，仍不得放行".into()),
            ("action".into(), "retest".into()),
            ("tester".into(), "QA-1".into()),
        ],
        Role::Admin,
    )
    .unwrap();
    assert_eq!(status(&dir, "model"), (3, "paused".into()));
    assert!(database::allowed(dir.path(), &generation::round("manual")).is_ok());
    assert_eq!(
        governance::affected(&db, "model", generation::MODEL, generation::PROMPT).unwrap(),
        ["EVAL-01"]
    );
}
