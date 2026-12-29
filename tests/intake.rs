//! All records are built-in, synthetic, and written only to a new test station.
mod common;
use common::*;
use handoff_core::{
    backup, database,
    engine::{HttpResponse, ServerEngine, SyncDispatch},
    eval::EvaluationStore,
    intake::{check_turn, pending, Record, VERSION},
    reports,
    workflow::{ActionPayload, Workflow},
    CaseId, Phase, Portal, Role, ISO8601,
};
use serde_json::{json, Value};

fn outgoing(e: &ServerEngine) -> String {
    login_cookie(e, Role::Outgoing, Portal::Front)
}
fn admin(e: &ServerEngine) -> String {
    login_cookie(e, Role::Admin, Portal::Back)
}
fn form(e: &ServerEngine, ck: &str, id: CaseId, action: &str) -> String {
    let url = format!("/intake?bed={}", id.as_str());
    let r = e.handle(&mk_get(&url, ck, ""));
    assert_eq!(r.status(), 200);
    let h = std::str::from_utf8(r.body()).unwrap();
    let guard = h
        .split_once("name=\"boot\" value=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let rev = e.get_cases_snapshot().2[id.idx()];
    format!(
        "bed={}&revision={rev}&boot={guard}&action={action}",
        id.as_str()
    )
}
fn post(e: &ServerEngine, ck: &str, s: &str) -> HttpResponse {
    e.handle(&mk_form("/intake", ck, s.as_bytes()))
}
fn start(e: &ServerEngine, ck: &str, id: CaseId, mode: &str) -> Record {
    let p = format!("{}&mode={mode}&consent=yes", form(e, ck, id, "start"));
    let r = post(e, ck, &p);
    assert_eq!(r.status(), 303, "start {}", id.as_str());
    let x = case_snapshot(e, id).details.intake.unwrap();
    assert_eq!(x.mode, mode);
    x
}
fn confirmation(e: &ServerEngine, ck: &str, id: CaseId, r: &Record) -> String {
    let mut f = format!(
        "{}&token={}&verified=yes",
        form(e, ck, id, "confirm"),
        r.token
    );
    for t in &r.turns {
        f.push_str(&format!("&row.{}={}", t.n, t.choice));
    }
    f
}
fn accept(e: &ServerEngine, ck: &str, id: CaseId, r: &Record) {
    let p = confirmation(e, ck, id, r);
    let response = post(e, ck, &p);
    assert_eq!(response.status(), 303);
    assert!(response
        .header("Location")
        .unwrap()
        .starts_with(&format!("/case/{}", id.as_str())));
}
fn station(dir: &TempDir) -> ServerEngine {
    let s = ServerEngine::new(workspace_dir(), dir.path(), 18764, None, None, None);
    s.init_store().unwrap();
    s
}

#[test]
fn compare_input_is_literal_and_separates_uncertain_speaker_from_omission() {
    assert!(check_turn("病人", "沒有喘。", "病人", " 沒有喘。 ").is_empty());
    assert_eq!(
        check_turn("病人", "沒有喘。", "護理師", "沒有喘。"),
        ["role"]
    );
    assert_eq!(check_turn("病人", "沒有喘。", "病人", "有喘。"), ["text"]);
    assert_eq!(
        check_turn("護理師", "右側 3 分", "護理師", "左側 3 分"),
        ["text"]
    );
    assert_eq!(
        check_turn("護理師", "尿量 450 mL", "護理師", "尿量 540 mL"),
        ["text"]
    );
    assert_eq!(check_turn("病人", "無噁心", "病人", ""), ["missing"]);
    assert_eq!(check_turn("病人", "無噁心", "", ""), ["missing"]);
    assert_eq!(
        check_turn("病人", "無噁心", "醫師", "有噁心"),
        ["role", "text"]
    );
}

#[test]
fn all_beds_both_transcripts_project_only_confirmed_p2_and_roundtrip() {
    for mode in ["clean", "noisy"] {
        let dir = TempDir::new("tw-intake-projection");
        let e = station(&dir);
        let ck = outgoing(&e);
        for id in CaseId::ALL {
            let original = case_snapshot(&e, id);
            let rec = start(&e, &ck, id, mode);
            let pending_case = case_snapshot(&e, id);
            assert_eq!(rec.bed, id.as_str());
            assert_eq!(rec.version, VERSION);
            assert_eq!(rec.masked_count, 2);
            assert!(pending(&pending_case));
            assert!(rec.adopted_text().is_empty());
            assert_eq!(
                rec.turns.iter().filter(|t| t.choice == "correct").count(),
                if mode == "noisy" { 3 } else { 0 }
            );
            assert_eq!(
                rec.turns.iter().filter(|t| t.choice == "exclude").count(),
                usize::from(id == CaseId::Eval03)
            );
            assert!(rec
                .turns
                .iter()
                .all(|t| t.selected.is_empty() && t.text != rec.p2_text));
            for role in ["護理師", "病人", "醫師", "書面紀錄"] {
                assert!(rec.turns.iter().any(|t| t.role == role));
            }
            for (i, t) in rec.turns.iter().enumerate() {
                assert_eq!(i + 1, t.n);
                assert!(t.at.len() == 8 && t.at.get(..5).is_some_and(ISO8601::is_clock));
                assert!(t.at.starts_with(&t.source_time) || t.at.starts_with(&rec.p2_time));
                assert!(original
                    .sources
                    .iter()
                    .any(|original| original.id == t.source
                        && original.case_id == id.as_str()
                        && original.version == t.version
                        && original.time == t.source_time));
                assert_eq!(
                    t.choice == "correct",
                    !check_turn(&t.role, &t.text, &t.heard_role, &t.heard).is_empty()
                );
                if t.kind.contains("提問") {
                    assert!(t.fact.is_empty())
                }
            }
            assert!(Workflow::drafting_input(id, &pending_case).is_err());
            accept(&e, &ck, id, &rec);
            let checked = case_snapshot(&e, id);
            assert_eq!(checked.sources, original.sources);
            assert_eq!(checked.phase, Phase::Prepare);
            let record = checked.details.intake.as_ref().unwrap();
            assert!(record.is_confirmed());
            assert_eq!(record.confirmed_by, Role::Outgoing.staff_id().unwrap());
            assert_eq!(record.p2_text, record.adopted_text());
            assert_eq!(record.turns.iter().filter(|t| t.adopted()).count(), 2);
            assert_eq!(checked.events.len(), original.events.len() + 2);
            assert!(Workflow::valid_stored_case(id, &checked));
            if id == CaseId::Demo02 {
                assert!(!checked.resolved);
                assert!(Workflow::drafting_input(id, &checked).is_err());
                assert_eq!(post_action(&e, &ck, id, "resolve", "{}").status(), 200);
            }
            let ready = case_snapshot(&e, id);
            let prepared = Workflow::drafting_input(id, &ready).unwrap();
            let note = prepared
                .sources
                .iter()
                .find(|s| s.id == record.p2_id)
                .unwrap();
            assert_eq!(note.version, record.p2_version);
            let f = note
                .fields
                .as_ref()
                .unwrap()
                .iter()
                .find(|x| x.label == "本班病況")
                .unwrap();
            assert_eq!(f.text, record.adopted_text());
            let prompt = handoff_core::generation::observation_prompt(
                &f.text,
                handoff_core::generation::PROMPT,
            )
            .unwrap();
            for x in &record.turns {
                assert!(!prompt.contains(&x.text));
                if x.choice == "correct" && !x.heard.is_empty() {
                    assert!(!prompt.contains(&x.heard));
                }
            }
            let gen = post_action(&e, &ck, id, "generate", r#"{"confirmed":true}"#);
            assert_eq!(gen.status(), 200, "case {}", id.as_str());
            let after = case_snapshot(&e, id);
            assert_eq!(after.phase, Phase::Review);
            assert_eq!(after.details.intake.as_ref(), Some(record));
            if id == CaseId::Demo03 {
                assert!(after.manual);
            } else {
                let fields = handoff_core::isbar::parse(&after.draft).unwrap();
                assert!(fields[1].contains(&record.p2_text));
                assert!(fields[1].contains(&handoff_core::clinical::source_token(note)));
                assert!(!after.draft.contains("明天到底幾點"));
            }
        }
        let stored = database::snapshot(dir.path(), "station").unwrap().unwrap();
        let body = std::str::from_utf8(&stored).unwrap();
        assert!(!body.contains("教學姓名甲") && !body.contains("教學識別碼000"));
        assert!(body.contains("姓名已遮罩") && body.contains("識別碼已遮罩"));
        let copy = station(&dir);
        assert_eq!(copy.get_cases_snapshot(), e.get_cases_snapshot());
    }
}

#[test]
fn source_decision_required_for_manual_template_and_model() {
    let d = TempDir::new("tw-intake-gate");
    let e = station(&d);
    let ck = outgoing(&e);
    let id = CaseId::Eval03;
    let rec = start(&e, &ck, id, "noisy");
    let before = e.get_cases_snapshot();
    for action in ["manual", "generate", "model"] {
        assert_eq!(
            post_action(&e, &ck, id, action, r#"{"confirmed":true}"#).status(),
            422
        );
    }
    let body = confirmation(&e, &ck, id, &rec);
    let wrong = body.replace("=exclude", "=accept");
    assert_ne!(wrong, body);
    assert_eq!(post(&e, &ck, &wrong).status(), 422);
    assert_eq!(
        post(&e, &ck, &body.replace("=correct", "=accept")).status(),
        422
    );
    assert_eq!(
        post(&e, &ck, &body.replace("verified=yes", "verified=no")).status(),
        422
    );
    assert_eq!(
        post(&e, &ck, &format!("{body}&row.1=correct")).status(),
        409
    );
    assert_eq!(
        post(&e, &ck, &format!("{body}&heard=not_allowed")).status(),
        422
    );
    assert_eq!(before, e.get_cases_snapshot());
    assert_eq!(post(&e, &ck, &body).status(), 303);
    assert_eq!(post(&e, &ck, &body).status(), 409);
    assert_eq!(
        post_action(&e, &ck, id, "manual", r#"{"confirmed":true}"#).status(),
        200
    );
}

#[test]
fn stale_scope_invalidates_consent_and_prevents_cross_bed_correction() {
    let d = TempDir::new("tw-intake-scope");
    let e = station(&d);
    let a = outgoing(&e);
    let b = outgoing(&e);
    let id = CaseId::Eval01;
    let p = format!("{}&mode=noisy&consent=yes", form(&e, &a, id, "start"));
    assert_eq!(post(&e, &b, &p).status(), 409);
    assert_eq!(post(&e, &a, &p.replace("EVAL-01", "EVAL-02")).status(), 409);
    assert_eq!(post(&e, &a, &format!("{p}&bed=EVAL-02")).status(), 409);
    assert_eq!(post(&e, &a, &p.replace("noisy", "upload")).status(), 422);
    assert_eq!(post(&e, &a, &format!("{p}&name=free-text")).status(), 422);
    assert_eq!(post(&e, &a, &p.replace("yes", "no")).status(), 422);
    assert!(e
        .get_cases_snapshot()
        .1
        .iter()
        .all(|s| s.details.intake.is_none()));
    let first = start(&e, &a, id, "noisy");
    let second = start(&e, &a, CaseId::Eval02, "clean");
    let body = confirmation(&e, &a, id, &first);
    assert_eq!(
        post(&e, &a, &body.replace(&first.token, &second.token)).status(),
        409
    );
    assert_eq!(
        post(&e, &a, &body.replace("EVAL-01", "EVAL-02")).status(),
        409
    );
    assert_eq!(post(&e, &b, &body).status(), 409);
    assert_eq!(post_action(&e, &a, id, "timer:start", "{}").status(), 200);
    assert_eq!(post(&e, &a, &body).status(), 409);
    assert!(pending(&case_snapshot(&e, id)));
    assert!(pending(&case_snapshot(&e, CaseId::Eval02)));
}

#[test]
fn cannot_enter_during_generation_or_replace_an_approved_version() {
    let d = TempDir::new("tw-intake-publish");
    let e = station(&d);
    let out = outgoing(&e);
    let id = CaseId::Eval04;
    let f = format!("{}&consent=yes&mode=clean", form(&e, &out, id, "start"));
    let data =
        json!({"id":id.as_str(),"action":"generate","revision":0,"payload":{"confirmed":true}})
            .to_string();
    let SyncDispatch::AsyncGen { tok, .. } =
        e.dispatch_sync(&mk_post("/api/action", &out, data.as_bytes()))
    else {
        panic!("expected pending generation")
    };
    assert_eq!(post(&e, &out, &f).status(), 409);
    assert!(!tok.is_aborted());
    let target = CaseId::Eval05;
    let before_start = format!("{}&consent=yes&mode=noisy", form(&e, &out, target, "start"));
    let r = start(&e, &out, target, "noisy");
    let before_confirm = confirmation(&e, &out, target, &r);
    let abandon = format!(
        "{}&verified=yes&token={}",
        form(&e, &out, target, "written"),
        r.token
    );
    accept(&e, &out, target, &r);
    drive_to_phase(&e, target, Phase::Receive, &out, "", "");
    let published = case_snapshot(&e, target);
    for old in [before_start, before_confirm, abandon] {
        assert_eq!(post(&e, &out, &old).status(), 409)
    }
    assert_eq!(published, case_snapshot(&e, target));
    assert_eq!(published.versions.len(), 1);
    assert_eq!(
        published.versions[0]
            .approved_by
            .as_ref()
            .unwrap()
            .staff_id
            .as_deref(),
        Role::Outgoing.staff_id()
    );
    e.stop();
    assert!(tok.is_aborted());
}

#[test]
fn only_outgoing_reads_transcript_and_admin_changes_leave_it_intact() {
    let d = TempDir::new("tw-intake-roles");
    let e = station(&d);
    let out = outgoing(&e);
    let id = CaseId::Eval04;
    let record = start(&e, &out, id, "noisy");
    let incoming = login_cookie(&e, Role::Incoming, Portal::Front);
    let executor = login_cookie(&e, Role::Executor, Portal::Front);
    let ck = admin(&e);
    let system = login_cookie(&e, Role::System, Portal::Back);
    let verify_hidden = |r: &HttpResponse| {
        let html = String::from_utf8_lossy(r.body());
        assert!(!html.contains(&record.token));
        assert!(!html.contains(&record.turns[1].heard));
        assert!(!html.contains(&record.turns[1].text));
        assert!(!html.contains(&record.turns[0].text));
        assert!(!html.contains("heard_role"));
    };
    let check_views = || {
        for (path, session) in [
            ("/api/state", &incoming),
            ("/api/state", &executor),
            ("/admin/api/state", &ck),
            ("/admin/api/state", &system),
            ("/admin/case/EVAL-04", &ck),
            ("/case/EVAL-04", &incoming),
            ("/case/EVAL-04", &executor),
        ] {
            let r = e.handle(&mk_get(path, session, ""));
            assert_eq!(r.status(), 200, "{path}");
            verify_hidden(&r);
        }
    };
    check_views();
    let body = confirmation(&e, &out, id, &record);
    for (url, session) in [
        ("/intake", &incoming),
        ("/intake", &executor),
        ("/admin/intake", &ck),
        ("/admin/intake", &system),
    ] {
        let r = e.handle(&mk_form(url, session, body.as_bytes()));
        assert_eq!(r.status(), 403);
        verify_hidden(&r);
    }
    accept(&e, &out, id, &record);
    check_views();
    drive_to_phase(&e, id, Phase::Review, &out, "", "");
    check_views();
    drive_to_phase(&e, id, Phase::Receive, &out, "", "");
    check_views();
    let approved = case_snapshot(&e, id);
    let cmd = json!({"id":id.as_str(),"action":"updateSource","revision":e.get_cases_snapshot().2[id.idx()],"payload":{}});
    let response = e.handle(&mk_post(
        "/admin/api/action",
        &ck,
        cmd.to_string().as_bytes(),
    ));
    assert_eq!(response.status(), 200);
    verify_hidden(&response);
    check_views();
    assert_eq!(
        case_snapshot(&e, id).details.intake,
        approved.details.intake
    );
    assert!(Workflow::valid_stored_case(id, &case_snapshot(&e, id)));
    let again = station(&d);
    assert_eq!(again.get_cases_snapshot(), e.get_cases_snapshot());
}

#[test]
fn pending_or_inconsistent_material_never_enters_drafting() {
    let d = TempDir::new("tw-intake-revalidation");
    let e = station(&d);
    let ck = outgoing(&e);
    let id = CaseId::Eval09;
    let r = start(&e, &ck, id, "noisy");
    let cur = case_snapshot(&e, id);
    assert!(Workflow::apply(
        &cur,
        id,
        "manual",
        &ActionPayload {
            confirmed: Some(true),
            ..Default::default()
        },
        false,
        ISO8601::now_ms()
    )
    .is_err());
    accept(&e, &ck, id, &r);
    let correct = case_snapshot(&e, id);
    for i in 0..8 {
        let mut wrong = correct.clone();
        let record = wrong.details.intake.as_mut().unwrap();
        match i {
            0 => record.turns[2].fact = "已知尿量 500 mL".into(),
            1 => record.turns[1].selected = "accept".into(),
            2 => record.turns[2].source = "EVAL-01-P2".into(),
            3 => record.confirmed_by = "unconfirmed".into(),
            4 => record.version = "unknown".into(),
            5 => record.p2_version = "v9".into(),
            6 => record.consented_at.clear(),
            _ => {
                wrong
                    .sources
                    .to_mut()
                    .iter_mut()
                    .find(|s| s.id == "EVAL-09-P2")
                    .unwrap()
                    .fields
                    .as_mut()
                    .unwrap()[0]
                    .text = "替換的病況".into()
            }
        }
        assert!(!Workflow::valid_stored_case(id, &wrong), "case {i}");
        assert!(Workflow::drafting_input(id, &wrong).is_err());
    }
    assert!(Workflow::valid_stored_case(id, &correct));
}

#[test]
fn full_backup_readback_includes_review_but_statistics_exclude_it() {
    let d = TempDir::new("tw-intake-backup");
    let e = station(&d);
    let ck = outgoing(&e);
    let id = CaseId::Eval04;
    let old = backup::export(&e.data_dir).unwrap();
    let file = d.path().join("copy.json");
    std::fs::write(&file, &old).unwrap();
    let prior = d.path().join("without");
    backup::restore(&file, &prior).unwrap();
    let previous = ServerEngine::new(workspace_dir(), prior, 18764, None, None, None);
    previous.init_store().unwrap();
    assert_eq!(previous.get_cases_snapshot(), e.get_cases_snapshot());
    let r = start(&e, &ck, id, "noisy");
    let pending_id = CaseId::Eval07;
    start(&e, &ck, pending_id, "clean");
    accept(&e, &ck, id, &r);
    drive_to_phase(&e, id, Phase::Receive, &ck, "", "");
    let data = backup::export(&e.data_dir).unwrap();
    let json_text = String::from_utf8_lossy(&data);
    assert!(json_text.contains(&r.turns[1].heard));
    assert!(!json_text.contains("教學姓名甲") && !json_text.contains("教學識別碼000"));
    std::fs::write(&file, &data).unwrap();
    let restored = d.path().join("with");
    backup::restore(&file, &restored).unwrap();
    let copy = ServerEngine::new(workspace_dir(), restored, 18764, None, None, None);
    copy.init_store().unwrap();
    assert_eq!(copy.get_cases_snapshot(), e.get_cases_snapshot());
    let mut store = EvaluationStore::new(&e.data_dir, Workflow::fixtures().cases[3..].to_vec());
    store.ensure_loaded().unwrap();
    let minimal = String::from_utf8(reports::export(&e.data_dir, &store).unwrap()).unwrap();
    let report: Value = serde_json::from_str(&minimal).unwrap();
    assert_eq!(report["published"][0]["case"], id.as_str());
    assert_eq!(report["published"][0]["version"], 1);
    for raw in [
        &r.turns[0].text,
        &r.turns[1].heard,
        &r.token,
        &r.p2_text,
        &r.consented_at,
    ] {
        assert!(!minimal.contains(raw))
    }
    let mut damaged: Value = serde_json::from_slice(&data).unwrap();
    let pair = damaged["tables"]["state"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row[0] == "station")
        .unwrap();
    let mut detail: Value = serde_json::from_str(pair[1].as_str().unwrap()).unwrap();
    detail["cases"][id.as_str()]["details"]["intake"]["turns"][0]["role"] = json!("編造講者");
    pair[1] = json!(detail.to_string());
    std::fs::write(&file, serde_json::to_vec(&damaged).unwrap()).unwrap();
    let rejected = d.path().join("rejected");
    assert!(backup::restore(&file, &rejected).is_err());
    assert!(!rejected.exists());
}

#[test]
fn reset_restore_keeps_original_review_and_disallows_old_form() {
    let d = TempDir::new("tw-intake-reset");
    let e = station(&d);
    let ck = outgoing(&e);
    let management = admin(&e);
    let id = CaseId::Eval02;
    let r = start(&e, &ck, id, "noisy");
    let before = confirmation(&e, &ck, id, &r);
    let rev = e.get_cases_snapshot().2[id.idx()];
    let reset = format!(
        "scope=EVAL-02&mode=handoff-and-timer&confirm=EVAL-02&boot={}&rev.EVAL-02={rev}",
        e.boot_id
    );
    let result = e.handle(&mk_form("/admin/reset", &management, reset.as_bytes()));
    assert!(result.header("Location").unwrap().contains("msg="));
    assert!(case_snapshot(&e, id).details.intake.is_none());
    let dashboard = e.handle(&mk_get("/admin/data", &management, ""));
    let html = std::str::from_utf8(dashboard.body()).unwrap();
    let key = html
        .split_once("restorePreview=")
        .unwrap()
        .1
        .split('#')
        .next()
        .unwrap();
    let back=format!("boot={}&scope=EVAL-02&mode=handoff-and-timer&confirm=EVAL-02&restoreId={key}&rev.EVAL-02={}",e.boot_id,e.get_cases_snapshot().2[id.idx()]);
    let result = e.handle(&mk_form(
        "/admin/restore-reset",
        &management,
        back.as_bytes(),
    ));
    assert!(result.header("Location").unwrap().contains("msg="));
    assert_eq!(case_snapshot(&e, id).details.intake.as_ref(), Some(&r));
    assert_eq!(post(&e, &ck, &before).status(), 409);
    accept(&e, &ck, id, &r);
}

#[test]
fn explicit_withdrawal_revokes_first_token_and_requires_new_consent() {
    let d = TempDir::new("tw-intake-revoke");
    let e = station(&d);
    let out = outgoing(&e);
    let id = CaseId::Demo02;
    let r = start(&e, &out, id, "clean");
    let go_back = format!(
        "{}&token={}&verified=yes",
        form(&e, &out, id, "written"),
        r.token
    );
    assert_eq!(
        post(&e, &out, &go_back.replace("verified=yes", "verified=no")).status(),
        422
    );
    assert_eq!(post(&e, &out, &go_back).status(), 303);
    assert!(case_snapshot(&e, id).details.intake.is_none());
    let new = start(&e, &out, id, "noisy");
    assert_ne!(r.token, new.token);
    let mismatched = confirmation(&e, &out, id, &new).replace(&new.token, &r.token);
    assert_eq!(post(&e, &out, &mismatched).status(), 409);
    assert_eq!(case_snapshot(&e, id).details.intake.as_ref(), Some(&new));
}
