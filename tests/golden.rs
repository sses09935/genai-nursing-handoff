//! Release-level checks on the frozen teaching set and on its HTTP boundary.
mod common;
use common::{login_cookie, mk_form, mk_get, workspace_dir, TempDir};
use handoff_core::{engine::ServerEngine, golden, Portal, Role};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn release() -> Value {
    let v: Value = serde_json::from_str(include_str!("../evidence/week15/report.json")).unwrap();
    golden::verify_report(&v).expect("分享版必須帶入可回查的本機驗收實測");
    v
}
#[test]
fn every_trial_is_distinct_and_each_published_grade_can_be_recomputed() {
    let doc = release();
    let mut keys = BTreeSet::new();
    for group in [
        &doc["trials"],
        &doc["comparison"]["before"],
        &doc["comparison"]["after"],
    ] {
        for row in group.as_array().unwrap() {
            assert!(keys.insert(row["run_id"].as_str().unwrap()));
            assert_eq!(row["model_called"], true);
            assert_eq!(row["model_completed"], true);
            assert_eq!(row["registered"], false);
        }
    }
    assert_eq!(keys.len(), 50);
    assert_eq!(doc["summary"]["trials"], 36);
    assert_eq!(doc["fairness"]["pairs"], 3);
    let mut seen = BTreeSet::new();
    for v in doc["trials"].as_array().unwrap() {
        assert!(seen.insert((v["id"].as_str().unwrap(), v["trial"].as_u64().unwrap())));
    }
    assert_eq!(seen.len(), 42);
}
#[test]
fn inconsistent_trial_evidence_and_lost_failures_cannot_be_exported() {
    let src = release();
    for (path, bad) in [
        ("/trials/0/run_id", src["trials"][1]["run_id"].clone()),
        ("/trials/0/grade/hits", json!(88)),
        ("/trials/0/raw", json!("病人已經簽了。")),
        ("/trials/0/claims/0/role", json!("其他人")),
        ("/trials/9/excluded", json!([])),
        ("/trials/0/model_called", json!(false)),
        ("/trials/0/registered", json!(true)),
        ("/trials/0/elapsed_ms", json!(u64::MAX)),
        ("/comparison/before/1/reasons", json!(["別的原因"])),
        ("/cards/0/context", json!("未核對")),
        ("/summary/trials", json!(42)),
        ("/fairness/pairs", json!(4)),
    ] {
        let mut copy = src.clone();
        *copy.pointer_mut(path).expect("試跑位置必須存在") = bad;
        assert!(
            golden::verify_report(&copy).is_err(),
            "failed to reject {path}"
        );
    }
    let mut missing = src.clone();
    missing["trials"].as_array_mut().unwrap().pop();
    assert!(golden::verify_report(&missing).is_err());
}
#[test]
fn admin_only_export_and_two_blind_cards_are_read_only() {
    let data = TempDir::new("admin-golden-lesson");
    let station = ServerEngine::new(workspace_dir(), data.path(), 18764, None, None, None);
    station.init_store().unwrap();
    let before = station.get_cases_snapshot().2;
    let export = "/admin/golden/export.json";
    let blind = "/admin/golden?section=blind";
    for path in [export, blind, "/admin/golden", "/admin/golden?case=G10"] {
        assert_ne!(station.handle(&mk_get(path, "", "")).status(), 200);
    }
    for role in Role::ALL {
        let cookie = login_cookie(&station, role, role.portal());
        for (archive, bytes) in [
            (
                "/admin/golden/pilot.json",
                include_bytes!("../evidence/week15/pilot.json").as_slice(),
            ),
            (
                "/admin/golden/quote.json",
                include_bytes!("../evidence/week15/quote.json").as_slice(),
            ),
        ] {
            let replay = station.handle(&mk_get(archive, &cookie, ""));
            assert_eq!(replay.status() == 200, role == Role::Admin);
            if role == Role::Admin {
                assert_eq!(replay.body(), bytes);
                assert!(replay.header("Cache-Control").unwrap().contains("no-store"));
                assert!(replay
                    .header("Content-Disposition")
                    .unwrap()
                    .contains("attachment"));
            }
        }
        let resp = station.handle(&mk_get(export, &cookie, ""));
        assert_eq!(resp.status() == 200, role == Role::Admin);
        let masked = station.handle(&mk_get(blind, &cookie, ""));
        assert_eq!(masked.status() == 200, role == Role::Admin);
        if role != Role::Admin {
            continue;
        }
        assert!(resp.header("Cache-Control").unwrap().contains("no-store"));
        assert!(resp
            .header("Content-Disposition")
            .unwrap()
            .contains("attachment"));
        assert_eq!(
            serde_json::from_slice::<Value>(resp.body()).unwrap(),
            release()
        );
        let html = String::from_utf8_lossy(masked.body());
        assert_eq!(html.matches("data-golden-run=").count(), 2);
        for marker in [
            "data-golden-grade",
            "data-golden-reference",
            "data-golden-raw",
            "data-golden-trial",
            "data-golden-export",
        ] {
            assert!(!html.contains(marker), "{marker}");
        }
        for id in golden::IDS {
            let p = format!("/admin/golden?case={id}");
            let r = station.handle(&mk_get(&p, &cookie, ""));
            assert_eq!(r.status(), 200);
            let html = String::from_utf8_lossy(r.body());
            assert_eq!(html.matches("data-golden-trial=").count(), 3);
            assert_eq!(html.matches("data-golden-reference").count(), 1);
        }
        for p in ["/admin/golden/peer", "/admin/golden/governance"] {
            let r = station.handle(&mk_get(p, &cookie, ""));
            assert!(String::from_utf8_lossy(r.body()).contains(export));
        }
    }
    assert_eq!(before, station.get_cases_snapshot().2);
}
#[test]
fn a_client_cannot_send_its_own_model_input() {
    let data = TempDir::new("golden-scope");
    let site = ServerEngine::new(workspace_dir(), data.path(), 18764, None, None, None);
    site.init_store().unwrap();
    let admin = login_cookie(&site, Role::Admin, Portal::Back);
    let request = "/admin/golden/run";
    for body in [
        "case=G01&mode=sample",
        "case=G02&mode=blind&consent=yes",
        "case=G01&mode=sample&consent=yes&extra=test",
        "case=G01&mode=sample&consent=yes&case=G02",
        "case=G01&mode=sample&consent=no",
        "case=G15&mode=sample&consent=yes",
        "case=G09&mode=other&consent=yes",
    ] {
        let r = site.handle(&mk_form(request, &admin, body.as_bytes()));
        assert_ne!(r.status(), 200, "{body}");
    }
    let valid = b"case=G09&mode=blind&consent=yes";
    let nurse = login_cookie(&site, Role::Outgoing, Portal::Front);
    for c in ["", &nurse] {
        assert_ne!(site.handle(&mk_form(request, c, valid)).status(), 200)
    }
    let mut req = mk_form(request, &admin, valid);
    req.origin = "http://elsewhere.invalid";
    assert_ne!(site.handle(&req).status(), 200);
    assert!(golden::run_one(&workspace_dir(), "G99").is_err());
}
#[test]
fn batch_command_never_replaces_existing_work() {
    let tmp = TempDir::new("golden-refuse-overwrite");
    let old = tmp.path().join("keep.txt");
    std::fs::write(&old, b"preserved").unwrap();
    let command = std::process::Command::new(env!("CARGO_BIN_EXE_handoff-station"))
        .env("HANDOFF_SITE_DIR", workspace_dir())
        .arg("--golden-test")
        .arg(tmp.path())
        .output()
        .unwrap();
    assert!(!command.status.success());
    assert_eq!(std::fs::read(old).unwrap(), b"preserved");
    assert!(!tmp.path().join("manifest.json").exists());
}

#[test]
fn prior_unresolved_suspension_requires_retest_before_a_new_prompt_can_publish() {
    use handoff_core::{database, generation, governance};
    for gate in ["paused", "tested"] {
        let dir = TempDir::new("prompt-transition");
        database::setup(dir.path()).unwrap();
        let db = database::open(dir.path()).unwrap();
        let model = generation::MODEL;
        let current = generation::PROMPT;
        let old = generation::PREVIOUS_PROMPT;
        assert_ne!(old, current);
        assert_eq!(release()["prompt"], current);
        for retired in [old, generation::DIALOGUE_PILOT, generation::TEST_PROMPT] {
            let mut run = generation::round("model");
            run.prompt = retired.into();
            assert!(database::allowed(dir.path(), &run).is_err());
        }
        governance::flag_case(&db, "model", model, old, "EVAL-05").unwrap();
        database::governance_event(&db, "model", model, old, gate, "合成遺漏測試", "教學管理者")
            .unwrap();
        assert_eq!(
            database::status(&db, "model", model, current).unwrap().1,
            "paused"
        );
        assert!(database::allowed(dir.path(), &generation::round("model")).is_err());
        assert_eq!(
            governance::affected(&db, "model", model, current).unwrap(),
            ["EVAL-05"]
        );
        assert!(database::allowed(dir.path(), &generation::round("manual")).is_ok());
        assert!(database::allowed(dir.path(), &generation::round("template")).is_ok());
        governance::flag_case(&db, "model", model, current, "EVAL-07").unwrap();
        assert_eq!(
            governance::affected(&db, "model", model, current).unwrap(),
            ["EVAL-05", "EVAL-07"]
        );
        assert_eq!(
            governance::affected(&db, "model", model, old).unwrap(),
            ["EVAL-05"]
        );
    }
}
