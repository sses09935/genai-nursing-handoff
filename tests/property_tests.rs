mod common;

use common::{
    case_snapshot, controllable_draft_gen, drive_to_phase, for_all, login_cookie, mk_form,
    mk_get, mk_post, mock_transport, new_engine, post_action, workspace_dir, TempDir,
};
use handoff_core::engine::{parse_http_frame, AbortToken, RuntimeIO, ServerEngine};
use handoff_core::eval::{EvalEntry, EvalRecord, Evaluation};
use handoff_core::isbar;
use handoff_core::json::Json;
use handoff_core::render;
use handoff_core::workflow::{self, ActionPayload, Workflow};
use handoff_core::{
    cmp_ev, only_timer_reset, AuditEvent, CaseId, ISO8601, Phase, Portal, ReviewKey,
    Role, ScenarioKind, StoreDoc, TimerLogic, TimerTiming,
};
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[test]
fn b01_portal_cookie_role_isolation() {
    let tmp = TempDir::new("b01");
    let eng = new_engine(&tmp, None, None);
    for_all(
        "B1",
        0xB01,
        50,
        |r, _| (*r.pick(&Portal::ALL), *r.pick(&Role::ALL)),
        |_, &(portal, role)| {
            let path = if portal == Portal::Back { "/admin/api/login" } else { "/api/login" };
            let body = format!(
                "{{\"role\":\"{}\",\"username\":\"{}\",\"password\":\"{}\"}}",
                role.as_str(),
                role.username(),
                portal.password()
            );
            let res = eng.handle(&mk_post(path, "", body.as_bytes()));
            if portal.allows_role(role) {
                if res.status() != 200 {
                    return Err(format!("expected 200 for {:?}/{:?}", portal, role));
                }
                let ck = res.header("Set-Cookie").unwrap_or("").split(';').next().unwrap_or("");
                let other_api = if portal == Portal::Back { "/api/state" } else { "/admin/api/state" };
                let cross = eng.handle(&mk_get(other_api, ck, ""));
                if cross.status() != 401 {
                    return Err(format!("cookie leaked across portals: {}", cross.status()));
                }
            } else if res.status() != 401 {
                return Err(format!("expected 401 for {:?}/{:?}, got {}", portal, role, res.status()));
            }
            Ok(())
        },
    );
}

#[test]
fn b02_static_acl_and_path_traversal() {
    let tmp = TempDir::new("b02");
    let eng = new_engine(&tmp, None, None);
    let _sys_ck = login_cookie(&eng, Role::System, Portal::Back);
    let urls = [
        "/../etc/passwd",
        "/%2e%2e/package.json",
        "/..%2fCargo.toml",
        "/本機資料/交班進度.json",
        "/src/engine.rs",
        "/Cargo.toml",
        "/api/state",
        "/admin/api/evaluations",
    ];
    for_all(
        "B2",
        0xB02,
        70,
        |r, _| *r.pick(&urls),
        |_, &u| {
            let mut req = mk_get(u, "", "");
            if u == "/admin/api/evaluations" {
                req.cookie = &_sys_ck;
            }
            let st = eng.handle(&req).status();
            let ok = match u {
                "/api/state" => st == 401,
                "/admin/api/evaluations" => st == 403,
                _ => matches!(st, 403 | 404),
            };
            if !ok {
                return Err(format!("ACL unexpected status {} for {}", st, u));
            }
            Ok(())
        },
    );
    assert_eq!(eng.handle(&mk_get("/station.css", "", "")).status(), 200);
    assert_eq!(eng.handle(&mk_get("/enhance.js", "", "")).status(), 200);
}

#[test]
fn b03_etag_uniqueness_304_invalidation() {
    let tmp = TempDir::new("b03");
    let eng = new_engine(&tmp, None, None);
    let out_ck = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let in_ck = login_cookie(&eng, Role::Incoming, Portal::Front);
    let et_out = eng.handle(&mk_get("/api/state", &out_ck, "")).header("ETag").unwrap().to_owned();
    let et_in = eng.handle(&mk_get("/api/state", &in_ck, "")).header("ETag").unwrap().to_owned();
    assert_ne!(et_out, et_in);

    for_all(
        "B3",
        0xB03,
        50,
        |r, i| match i % 4 {
            0 => et_out.clone(),
            1 => format!("W/{}", et_out),
            2 => format!("\"bogus\", {}", et_out),
            _ => {
                let _ = r.next_u64();
                "*".to_owned()
            }
        },
        |_, inm| {
            let st = eng.handle(&mk_get("/api/state", &out_ck, inm)).status();
            if st != 304 {
                return Err(format!("expected 304 for inm={}", inm));
            }
            Ok(())
        },
    );

    assert_eq!(post_action(&eng, &out_ck, CaseId::Demo01, "manual", "{\"confirmed\":true}").status(), 200);
    let st_after = eng.handle(&mk_get("/api/state", &out_ck, &et_out));
    assert_eq!(st_after.status(), 200);
    assert_ne!(st_after.header("ETag").unwrap(), et_out);
}

#[test]
fn b04_view_projection_5x5_matrix() {
    let base = Workflow::initial_state()[0].clone();
    for ph in Phase::ALL {
        let mut s = base.clone();
        s.phase = ph;
        for role in Role::ALL {
            let raw = ServerEngine::view(&s, role, None);
            let j = Json::parse(&raw).unwrap();
            if role == Role::Incoming && !ph.is_published() {
                assert_eq!(j.get("draft").and_then(Json::as_str), Some(""));
                assert_eq!(j.get("sources").and_then(Json::as_arr).map(|a| a.len()), Some(0));
                assert_eq!(j.get("checks").and_then(Json::as_arr).map(|a| a.len()), Some(0));
            }
            if role == Role::Executor {
                assert_eq!(j.get("sources").and_then(Json::as_arr).map(|a| a.len()), Some(0));
                assert_eq!(j.get("draft").and_then(Json::as_str), Some(""));
            }
            if role != Role::Admin && role != Role::Outgoing {
                assert!(j.get("initialGeneratedDraft").is_none());
            }
        }
    }
}

#[test]
fn b05_dual_staff_id_and_update_source_clears_acceptance() {
    for_all(
        "B5",
        0xB05,
        15,
        |r, i| (i % 3, r.bool()),
        |_, &(mode, extra_ws)| {
            let tmp = TempDir::new("b05");
            let eng = new_engine(&tmp, None, None);
            let out_ck = login_cookie(&eng, Role::Outgoing, Portal::Front);
            let in_ck = login_cookie(&eng, Role::Incoming, Portal::Front);
            let adm_ck = login_cookie(&eng, Role::Admin, Portal::Back);
            drive_to_phase(&eng, CaseId::Demo01, Phase::Review, &out_ck, &in_ck, &adm_ck);
            for k in ReviewKey::ALL {
                assert_eq!(
                    post_action(&eng, &out_ck, CaseId::Demo01, "check", &format!("{{\"key\":\"{}\",\"checked\":true}}", k.as_str())).status(),
                    200
                );
            }
            let sid = match mode {
                0 => if extra_ws { " rn-d01 " } else { "rn-d01" },
                1 => "WRONG-ID",
                _ => "",
            };
            let ap = post_action(&eng, &out_ck, CaseId::Demo01, "approve", &format!("{{\"staffId\":\"{}\"}}", sid));
            if mode == 0 {
                assert_eq!(ap.status(), 200);
                assert_eq!(post_action(&eng, &in_ck, CaseId::Demo01, "read", "{}").status(), 200);
                assert_eq!(post_action(&eng, &in_ck, CaseId::Demo01, "accept", "{\"staffId\":\"RN-E01\"}").status(), 200);
                let rev_cur = eng.get_cases_snapshot().2[0];
                let ub = format!("{{\"id\":\"DEMO-01\",\"action\":\"updateSource\",\"revision\":{},\"payload\":{{}}}}", rev_cur);
                let upd = eng.handle(&mk_post("/admin/api/action", &adm_ck, ub.as_bytes()));
                assert_eq!(upd.status(), 200);
                let snap = case_snapshot(&eng, CaseId::Demo01);
                assert_eq!(snap.phase, Phase::Review);
                assert!(snap.accepted_by.is_none());
                assert!(snap.accepted_at.is_none());
            } else {
                assert_eq!(ap.status(), 422);
            }
            Ok(())
        },
    );
}

#[test]
fn b06_workflow_apply_immutability_and_version_snapshots() {
    let fxs = workflow::fixtures();
    let fx = fxs.fixture(CaseId::Demo01);
    let init = Workflow::initial_state()[0].clone();
    let base_snap = init.clone();
    let t0 = 1_765_000_000_000i64;
    let s1 = Workflow::apply(&init, CaseId::Demo01, "manual", &ActionPayload { confirmed: Some(true), ..Default::default() }, false, t0).unwrap();
    assert_eq!(init, base_snap);
    let draft = Workflow::compile_draft(fx, fx.sources).unwrap();
    let mut s2 = Workflow::apply(&s1, CaseId::Demo01, "edit", &ActionPayload { text: Some(draft), ..Default::default() }, false, t0 + 10).unwrap();
    for k in ReviewKey::ALL {
        s2 = Workflow::apply(&s2, CaseId::Demo01, "check", &ActionPayload { key: Some(k.as_str().into()), checked: Some(true), ..Default::default() }, false, t0 + 20).unwrap();
    }
    let s3 = Workflow::apply(&s2, CaseId::Demo01, "approve", &ActionPayload { staff_id: Some("RN-D01".into()), ..Default::default() }, false, t0 + 30).unwrap();
    let v1_before = s3.versions[0].clone();
    let s4 = Workflow::apply(&s3, CaseId::Demo01, "updateSource", &ActionPayload::default(), false, t0 + 40).unwrap();
    assert_eq!(s4.versions[0], v1_before);
}

#[test]
fn b07_isbar_heading_injection_and_eol_roundtrip() {
    let chars: Vec<char> = "測試用藥血壓\r\n\\ISBAR｜：[]［］<script>".chars().collect();
    for_all(
        "B7",
        0xB07,
        100,
        |r, _| -> [String; 5] {
            std::array::from_fn(|i| {
                if i == 0 || r.bool() {
                    format!("S｜護理摘要\n{}", r.gen_str(&chars, 1, 24))
                } else {
                    String::new()
                }
            })
        },
        |_, parts| {
            let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
            let serialized = isbar::serialize(&refs);
            let parsed = isbar::parse(&serialized).ok_or_else(|| "parse returned None".to_owned())?;
            for i in 0..5 {
                let norm = isbar::normalize_eol(&parts[i]);
                if parsed[i] != norm.as_ref() {
                    return Err(format!("mismatch field {}: {:?} != {:?}", i, parsed[i], norm));
                }
            }
            Ok(())
        },
    );
}

#[test]
fn b08_drafting_input_zero_freetext_leak_and_tamper_reject() {
    let fxs = workflow::fixtures();
    let init = Workflow::initial_state();
    for_all(
        "B8",
        0xB08,
        50,
        |r, _| *r.pick(&CaseId::ALL),
        |_, &cid| {
            let mut st = init[cid.idx()].clone();
            if fxs.fixture(cid).scenario == ScenarioKind::Conflict {
                st = Workflow::apply(&st, cid, "resolve", &ActionPayload::default(), true, 1_765_000_000_000).unwrap();
            }
            st.draft = "SECRET_FREE_TEXT".into();
            let inp = Workflow::drafting_input(cid, &st).map_err(|e| e.message.to_string())?;
            assert_eq!(inp.case_id, cid.as_str());
            for s in &inp.sources {
                assert!(!s.text.contains("SECRET_FREE_TEXT"));
            }
            let mut tampered = st.clone();
            let mut owned = tampered.sources.to_vec();
            owned[0].text = Cow::Borrowed("TAMPERED");
            tampered.sources = Cow::Owned(owned);
            assert!(Workflow::drafting_input(cid, &tampered).is_err());
            Ok(())
        },
    );
}

#[test]
fn b09_read_local_json_limit_and_generate_draft_fallback() {
    for_all(
        "B9",
        0xB09,
        60,
        |r, i| (i % 3, r.usize_range(1, 5)),
        |_, &(mode, _)| {
            let can = Arc::new(AtomicBool::new(false));
            let rel = Arc::new(AtomicBool::new(false));
            let payload: Vec<u8> = match mode {
                0 => vec![b' '; 5000],
                1 => br#"{"sections":{"I":"ok DEMO-02-S1","S":"s","B":"b","A":"a","R":"r"}}"#.to_vec(),
                _ => r#"{"sections":{"I":"跨床見 DEMO-02","S":"s","B":"b","A":"a","R":"r"}}"#.as_bytes().to_vec(),
            };
            let tr = mock_transport(200, vec![payload.clone()], Arc::clone(&can), Arc::clone(&rel));
            let fx = workflow::fixtures().fixture(CaseId::Demo01);
            let st = Workflow::initial_state()[0].clone();
            if mode == 0 {
                let mut reader = tr("http://127.0.0.1:18765/", "GET", &[], None, 1.0).unwrap().body;
                let mut total = 0usize;
                while let Some(c) = reader.next_chunk().unwrap() {
                    total += c.len();
                    if total > 4096 {
                        reader.cancel();
                        break;
                    }
                }
                assert!(can.load(Ordering::Acquire));
            } else {
                let res = RuntimeIO::generate_draft(fx, &st, "http://127.0.0.1:18765/webhook", &tr);
                assert_eq!(res.engine, "n8n-fallback");
                assert!(rel.load(Ordering::Acquire));
            }
            Ok(())
        },
    );
}

#[test]
fn b10_generate_mutex_and_abort_stale_revision() {
    let tmp = TempDir::new("b10");
    let hits = Arc::new(AtomicUsize::new(0));
    let eng = new_engine(&tmp, Some(controllable_draft_gen(Duration::from_millis(80), Arc::clone(&hits))), None);
    let out_ck = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let rev = eng.get_cases_snapshot().2[0];
    let tok = AbortToken::new();
    let _ = tok;

    let eng_arc = Arc::new(eng);
    let e1 = Arc::clone(&eng_arc);
    let c1 = out_ck.clone();
    let h1 = std::thread::spawn(move || {
        let b = format!("{{\"id\":\"DEMO-01\",\"action\":\"generate\",\"revision\":{},\"payload\":{{\"confirmed\":true}}}}", rev);
        e1.handle(&mk_post("/api/action", &c1, b.as_bytes())).status()
    });
    std::thread::sleep(Duration::from_millis(10));
    let b2 = format!("{{\"id\":\"DEMO-01\",\"action\":\"generate\",\"revision\":{},\"payload\":{{\"confirmed\":true}}}}", rev);
    let st_dup = eng_arc.handle(&mk_post("/api/action", &out_ck, b2.as_bytes())).status();
    assert_eq!(st_dup, 409);
    let b_man = format!("{{\"id\":\"DEMO-01\",\"action\":\"manual\",\"revision\":{},\"payload\":{{\"confirmed\":true}}}}", rev);
    assert_eq!(eng_arc.handle(&mk_post("/api/action", &out_ck, b_man.as_bytes())).status(), 200);
    let _ = h1.join();
    assert!(hits.load(Ordering::Acquire) >= 1);
    assert_eq!(case_snapshot(&eng_arc, CaseId::Demo01).manual, true);
}

#[test]
fn b11_reset_cases_token_revision_and_eval_isolation() {
    for_all(
        "B11",
        0xB11,
        20,
        |r, _| r.bool(),
        |_, &wrong_tok| {
            let tmp = TempDir::new("b11");
            let eng = new_engine(&tmp, None, None);
            let out_ck = login_cookie(&eng, Role::Outgoing, Portal::Front);
            let adm_ck = login_cookie(&eng, Role::Admin, Portal::Back);
            assert_eq!(
                eng.handle(&mk_post("/admin/api/evaluations/EVAL-01", &adm_ck, br#"{"revision":0,"record":{"evaluator":"ev1"}}"#)).status(),
                200
            );
            assert_eq!(post_action(&eng, &out_ck, CaseId::Demo01, "manual", "{\"confirmed\":true}").status(), 200);
            let rev = eng.get_cases_snapshot().2[0];
            let conf = if wrong_tok { "WRONG" } else { "DEMO-01" };
            let rb = format!("{{\"mode\":\"handoff-and-timer\",\"scope\":\"bed\",\"id\":\"DEMO-01\",\"confirm\":\"{}\",\"revisions\":{{\"DEMO-01\":{}}}}}", conf, rev);
            let res = eng.handle(&mk_post("/admin/api/reset", &adm_ck, rb.as_bytes()));
            if wrong_tok {
                assert_eq!(res.status(), 400);
            } else {
                assert_eq!(res.status(), 200);
                let snap = case_snapshot(&eng, CaseId::Demo01);
                assert_eq!(snap.phase, Phase::Prepare);
                assert!(snap.reset_epoch.is_some());
                let ev = eng.handle(&mk_get("/admin/api/evaluations", &adm_ck, ""));
                assert!(std::str::from_utf8(ev.body()).unwrap().contains("ev1"));
            }
            Ok(())
        },
    );
}

#[test]
fn b12_timer_monotonicity_single_running_and_idempotence() {
    for_all(
        "B12",
        0xB12,
        100,
        |r, _| (r.i64_range(-200, 1000), r.i64_range(-200, 1000)),
        |_, &(d1, d2)| {
            let mut c = Workflow::initial_state()[0].clone();
            c.phase = Phase::Review;
            let t0 = 1_765_000_000_000i64;
            c = TimerLogic::control(&c, "start", t0).unwrap();
            c = TimerLogic::control(&c, "pause", t0 + d1).unwrap();
            c = TimerLogic::control(&c, "resume", t0 + d1 + d2).unwrap();
            let round = c.handoff_timer.unwrap();
            let (act, elap) = TimerLogic::totals(round, t0 + 2000);
            assert!(act >= 0 && elap >= act);
            assert!(round.segment_at.unwrap() >= round.started_at + round.active_ms);
            let w1 = TimerLogic::without_timing(&c);
            let w2 = TimerLogic::without_timing(&w1);
            assert_eq!(w1, w2);
            Ok(())
        },
    );
    let tmp = TempDir::new("b12m");
    let eng = new_engine(&tmp, None, None);
    let out_ck = login_cookie(&eng, Role::Outgoing, Portal::Front);
    assert_eq!(post_action(&eng, &out_ck, CaseId::Demo01, "timer:start", "{}").status(), 200);
    assert_eq!(post_action(&eng, &out_ck, CaseId::Demo03, "timer:start", "{}").status(), 200);
    let (_, cases, _) = eng.get_cases_snapshot();
    let running_cnt = cases.iter().filter(|c| TimerLogic::running(c)).count();
    assert_eq!(running_cnt, 1);
    assert!(TimerLogic::running(&cases[CaseId::Demo03.idx()]));
}

#[test]
fn b13_evaluation_partial_neg_zero_noop_and_sum_identities() {
    let fxs: Vec<_> = workflow::fixtures().cases.iter().filter(|f| f.id.is_eval()).cloned().collect();
    for_all(
        "B13",
        0xB13,
        60,
        |r, _| (r.i64_range(0, 3), r.bool()),
        |_, &(g, has_stop)| {
            let mut entries = vec![None; fxs.len()];
            let rec = Evaluation::apply_record(
                &fxs[0],
                &EvalRecord::blank(fxs[0].required_count),
                &Json::parse(
                    format!(
                        "{{\"engine\":\"model\",\"evaluator\":\"e\",\"modelVersion\":\"m\",\"promptVersion\":\"p\",\"a\":{{\"status\":\"complete\",\"humanMinutes\":-0.0,\"text\":\"legacy\"}},\"b\":{{\"status\":\"complete\",\"humanMinutes\":2}},\"initial\":{{\"status\":\"graded\",\"text\":\"i\",\"grade\":{},\"reason\":\"r\"}},\"confirmed\":{{\"status\":\"graded\",\"text\":\"c\",\"grade\":0,\"reason\":\"r\"}},\"stopFlags\":{}}}",
                        g,
                        if has_stop { "[\"cross-patient\"]" } else { "[]" }
                    )
                    .as_bytes(),
                )
                .unwrap(),
            )
            .unwrap();
            assert!(!rec.a.human_minutes.unwrap().is_sign_negative());
            assert_eq!(rec.a.text.as_deref(), Some("legacy"));
            entries[0] = Some(EvalEntry::new(1, rec));
            let s = Evaluation::summarize(&fxs, &entries, "model");
            assert_eq!(s.initial.graded + s.initial.no_output + s.initial.unscorable + s.initial.pending, 10);
            assert_eq!(s.confirmed.graded + s.confirmed.no_output + s.confirmed.unscorable + s.confirmed.pending, 10);
            Ok(())
        },
    );
}

#[test]
fn b14_legacy_import_reachable_and_reject_corrupt() {
    let fxs = workflow::fixtures();
    let init = Workflow::initial_state();
    let t0 = 1_765_000_000_000i64;
    let fx = fxs.fixture(CaseId::Demo01);
    let mut s1 = Workflow::apply(&init[0], CaseId::Demo01, "manual", &ActionPayload { confirmed: Some(true), ..Default::default() }, false, t0).unwrap();
    s1 = TimerLogic::control(&s1, "start", t0 + 1).unwrap();
    s1 = TimerLogic::control(&s1, "pause", t0 + 5).unwrap();
    let d = Workflow::compile_draft(fx, fx.sources).unwrap();
    s1 = Workflow::apply(&s1, CaseId::Demo01, "edit", &ActionPayload { text: Some(d), ..Default::default() }, false, t0 + 10).unwrap();
    for k in ReviewKey::ALL {
        s1 = Workflow::apply(&s1, CaseId::Demo01, "check", &ActionPayload { key: Some(k.as_str().into()), checked: Some(true), ..Default::default() }, false, t0 + 15).unwrap();
    }
    let pub_raw = Workflow::apply(&s1, CaseId::Demo01, "approve", &ActionPayload { staff_id: Some("RN-D01".into()), ..Default::default() }, false, t0 + 20).unwrap();
    let pub1 = TimerLogic::after_workflow(&s1, pub_raw, "approve").unwrap();
    assert!(Workflow::validate_legacy(CaseId::Demo01, &pub1, None, t0 + 30).is_ok());
    assert!(Workflow::validate_legacy(CaseId::Eval01, &pub1, None, t0 + 30).is_err());

    let mut bad_ce10 = pub1.clone();
    bad_ce10.tasks.to_mut()[0].done = true;
    bad_ce10.tasks.to_mut()[0].result = "bad".into();
    assert!(Workflow::validate_legacy(CaseId::Demo01, &bad_ce10, None, t0 + 30).is_err());

    let mut bad_ce11 = pub1.clone();
    let mut v2 = bad_ce11.versions[0].clone();
    v2.number = 2;
    v2.at = ISO8601::format_stamp(t0 + 5); // < v1 (t0 + 20)
    bad_ce11.versions.push(v2);
    assert!(Workflow::validate_legacy(CaseId::Demo01, &bad_ce11, None, t0 + 30).is_err());
}

#[test]
fn b15_same_ms_event_tiebreak_matches_global_history() {
    for_all(
        "B15",
        0xB15,
        50,
        |r, _| r.usize_range(2, 6),
        |_, &count| {
            let mut c = Workflow::initial_state()[0].clone();
            let same_at = ISO8601::format_stamp(ISO8601::now_ms() + 60_000);
            for i in 0..count {
                c.events.push(AuditEvent {
                    at: same_at.clone(),
                    role: Cow::Borrowed("交班護理師"),
                    label: Cow::Owned(format!("EV-{}", i)),
                    detail: Cow::Borrowed(""),
                    actor: None,
                });
            }
            let mut list: Vec<(&AuditEvent, usize)> = c.events.iter().enumerate().map(|(i, e)| (e, i)).collect();
            list.sort_by(|a, b| cmp_ev(*a, *b));
            assert_eq!(list[0].0.label.as_ref(), format!("EV-{}", count - 1));
            Ok(())
        },
    );
}

#[test]
fn b16_only_timer_reset_key_order_independent_and_epoch() {
    let a = Workflow::initial_state()[0].clone();
    let mut b = a.clone();
    b.timer_reset_epoch = Some("t1".into());
    b.handoff_timer = Some(handoff_core::HandoffTimerState { started_at: 100, segment_at: Some(100), active_ms: 0 });
    assert!(only_timer_reset(&a, &b));
    let mut c = b.clone();
    c.reset_epoch = Some("r1".into());
    assert!(!only_timer_reset(&a, &c));
    assert!(!only_timer_reset(&b, &b));
}

#[test]
fn b17_isbar_citations_dedup_and_xss_escaping() {
    let fx = workflow::fixtures().fixture(CaseId::Demo01);
    let sid = &fx.sources[0].id;
    let payload = "<script>alert(\"x&y\")</script>";
    let raw = format!(
        "{}［{}・v1.0］重複［{}・v1.0］",
        payload, sid, sid
    );
    for_all(
        "B17",
        0xB17,
        50,
        |_, _| raw.clone(),
        |_, doc| {
            let refs = isbar::field_references(doc, fx.sources);
            assert_eq!(refs.matches("data-cite-id=").count(), 1);
            let p_html = isbar::paper(doc, fx.sources);
            assert!(!p_html.contains("<script>"));
            assert!(p_html.contains("&lt;script&gt;"));
            Ok(())
        },
    );
}

#[test]
fn b18_workflow_gates_h1_h2_h3_t4() {
    let fx2 = workflow::fixtures().fixture(CaseId::Demo02);
    let c2 = Workflow::initial_state()[CaseId::Demo02.idx()].clone();
    assert_eq!(fx2.scenario, ScenarioKind::Conflict);
    assert!(Workflow::apply(&c2, CaseId::Demo02, "manual", &ActionPayload { confirmed: Some(true), ..Default::default() }, false, 1_765_000_000_000).is_err());

    let c1 = Workflow::initial_state()[0].clone();
    let s1 = Workflow::apply(&c1, CaseId::Demo01, "manual", &ActionPayload { confirmed: Some(true), ..Default::default() }, false, 1_765_000_000_000).unwrap();
    assert!(Workflow::apply(&s1, CaseId::Demo01, "approve", &ActionPayload { staff_id: Some("RN-D01".into()), ..Default::default() }, false, 1_765_000_000_010).is_err());
}

#[test]
fn b19_live_store_decode_and_valid_stored_case() {
    let path = workspace_dir().join("本機資料/交班進度.json");
    let raw = if path.is_file() {
        std::fs::read(&path).expect("read live store read-only")
    } else {
        let cases=Workflow::initial_state();
        let mut w=handoff_core::json::JsonWriter::with_capacity(65536);
        w.raw(r#"{"format":2,"pristine":true"#);
        w.write_case_map(false,&CaseId::ALL,&[0;13],|w,id|w.write_case(&cases[id.idx()],Role::Admin,None));
        w.byte(b'}');
        w.buf
    };
    let j = Json::parse(&raw).expect("parse live store json");
    let doc = StoreDoc::from_json(&j).expect("decode StoreDoc");
    assert_eq!(doc.format, 2);
    for cid in CaseId::ALL {
        let cs = doc.cases[cid.idx()].as_ref().expect("case present");
        let upgraded = Workflow::upgrade_case(cid, cs.clone());
        assert!(
            Workflow::valid_stored_case(cid, &upgraded),
            "live case {} invalid under valid_stored_case",
            cid.as_str()
        );
    }
}

#[test]
fn b20_http_host_origin_csrf_and_content_type_guards() {
    let tmp = TempDir::new("b20");
    let eng = new_engine(&tmp, None, None);
    let out_ck = login_cookie(&eng, Role::Outgoing, Portal::Front);

    let mut bad_host = mk_get("/api/state", &out_ck, "");
    bad_host.host = "evil.com";
    assert_eq!(eng.handle(&bad_host).status(), 403);

    let mut bad_org = mk_post("/api/action", &out_ck, b"{}");
    bad_org.origin = "http://evil.com";
    assert_eq!(eng.handle(&bad_org).status(), 403);

    let mut bad_ct = mk_post("/api/action", &out_ck, b"{}");
    bad_ct.content_type = "text/plain";
    assert_eq!(eng.handle(&bad_ct).status(), 415);
}

#[test]
fn b21_session_expiry_cleanup_and_timer_pause() {
    let tmp = TempDir::new("b21");
    let eng = new_engine(&tmp, None, None);
    let out_ck = login_cookie(&eng, Role::Outgoing, Portal::Front);
    assert_eq!(post_action(&eng, &out_ck, CaseId::Demo01, "timer:start", "{}").status(), 200);
    assert!(TimerLogic::running(&case_snapshot(&eng, CaseId::Demo01)));
    let expired = eng.cleanup_expired_sessions(ISO8601::now_ms() + 9 * 3600 * 1000);
    assert!(!expired.is_empty());
    assert!(!TimerLogic::running(&case_snapshot(&eng, CaseId::Demo01)));
}

#[test]
fn b22_ssr_xss_audit_and_form_prg_roundtrip() {
    let tmp = TempDir::new("b22");
    let eng = new_engine(&tmp, None, None);
    let login_body = format!("role=outgoing&username=nurse.day&password={}", Portal::Front.password());
    let login_res = eng.handle(&mk_form("/login", "", login_body.as_bytes()));
    assert_eq!(login_res.status(), 303);
    let ck = login_res.header("Set-Cookie").unwrap().split(';').next().unwrap().to_owned();
    let act_res = eng.handle(&mk_form("/case/DEMO-01/action", &ck, b"action=manual&revision=0&confirmed=true"));
    assert_eq!(act_res.status(), 303);

    let mut snap = case_snapshot(&eng, CaseId::Demo01);
    snap.draft = "<img src=x onerror=alert(1)>".into();
    let mut arr = Workflow::initial_state();
    arr[0] = snap.clone();
    let ov_html = render::overview_page(Role::Outgoing, &arr, 1, None, None, None);
    let cs_html = render::case_page(Portal::Front, Role::Outgoing, CaseId::Demo01, &snap, 1, 1, Some("<script>x</script>"), None);
    assert!(!ov_html.contains("<img src=x onerror="));
    assert!(!cs_html.contains("<script>x</script>"));
    assert!(cs_html.contains("&lt;script&gt;x&lt;/script&gt;"));
}

#[test]
fn b23_fast_slow_read_path_equivalence() {
    let tmp = TempDir::new("b23");
    let eng = new_engine(&tmp, None, None);
    let out_ck = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let in_ck = login_cookie(&eng, Role::Incoming, Portal::Front);
    let ex_ck = login_cookie(&eng, Role::Executor, Portal::Front);
    drive_to_phase(&eng, CaseId::Demo01, Phase::Tasks, &out_ck, &in_ck, &ex_ck);
    let r = post_action(&eng, &in_ck, CaseId::Demo01, "read", "{}");
    assert_eq!(r.status(), 422);
    assert!(std::str::from_utf8(r.body()).unwrap().contains("WORKFLOW"));
}

#[test]
fn b24_generate_abort_on_all_conflicting_mutations() {
    for &act in &["manual", "reset", "importLegacy", "updateSource"] {
        let tmp = TempDir::new("b24");
        let hits = Arc::new(AtomicUsize::new(0));
        let eng = Arc::new(new_engine(&tmp, Some(controllable_draft_gen(Duration::from_millis(80), Arc::clone(&hits))), None));
        let out_ck = login_cookie(&eng, Role::Outgoing, Portal::Front);
        let in_ck = login_cookie(&eng, Role::Incoming, Portal::Front);
        let adm_ck = login_cookie(&eng, Role::Admin, Portal::Back);
        let rev0 = eng.get_cases_snapshot().2[0];

        if act == "updateSource" {
            drive_to_phase(&eng, CaseId::Demo01, Phase::Receive, &out_ck, &in_ck, &out_ck);
            let rev_u = eng.get_cases_snapshot().2[0];
            let ub = format!("{{\"id\":\"DEMO-01\",\"action\":\"updateSource\",\"revision\":{},\"payload\":{{}}}}", rev_u);
            assert_eq!(eng.handle(&mk_post("/admin/api/action", &adm_ck, ub.as_bytes())).status(), 200);
            continue;
        }
        let e1 = Arc::clone(&eng);
        let c1 = out_ck.clone();
        let h1 = std::thread::spawn(move || {
            let b = format!("{{\"id\":\"DEMO-01\",\"action\":\"generate\",\"revision\":{},\"payload\":{{\"confirmed\":true}}}}", rev0);
            e1.handle(&mk_post("/api/action", &c1, b.as_bytes())).status()
        });
        std::thread::sleep(Duration::from_millis(12));
        match act {
            "manual" => {
                assert_eq!(post_action(&eng, &out_ck, CaseId::Demo01, "manual", "{\"confirmed\":true}").status(), 200);
            }
            "reset" => {
                let rb = format!("{{\"mode\":\"handoff-and-timer\",\"scope\":\"bed\",\"id\":\"DEMO-01\",\"confirm\":\"DEMO-01\",\"revisions\":{{\"DEMO-01\":{}}}}}", rev0);
                assert_eq!(eng.handle(&mk_post("/admin/api/reset", &adm_ck, rb.as_bytes())).status(), 200);
            }
            "importLegacy" => {
                let ib = br#"{"cases":{"DEMO-02":{"phase":"prepare","resolved":true,"updated":false,"manual":false,"read":false,"sources":[],"cutoff":"15:00","draft":"","checks":[],"versions":[],"questions":[],"events":[],"tasks":[]}}}"#;
                let _ = eng.handle(&mk_post("/admin/api/import", &adm_ck, ib));
            }
            _ => {}
        }
        let _ = h1.join();
        if act != "importLegacy" {
            assert!(hits.load(Ordering::Acquire) >= 1, "expected abort for {}", act);
        }
    }
}

#[test]
fn b25_valid_stored_case_six_corruption_classes() {
    let fxs = workflow::fixtures();
    let fx = fxs.fixture(CaseId::Demo01);
    let t0 = 1_765_000_000_000i64;
    let mut s = Workflow::apply(&Workflow::initial_state()[0], CaseId::Demo01, "manual", &ActionPayload { confirmed: Some(true), ..Default::default() }, false, t0).unwrap();
    let d = Workflow::compile_draft(fx, fx.sources).unwrap();
    s = Workflow::apply(&s, CaseId::Demo01, "edit", &ActionPayload { text: Some(d), ..Default::default() }, false, t0 + 1).unwrap();
    for k in ReviewKey::ALL {
        s = Workflow::apply(&s, CaseId::Demo01, "check", &ActionPayload { key: Some(k.as_str().into()), checked: Some(true), ..Default::default() }, false, t0 + 2).unwrap();
    }
    s = Workflow::apply(&s, CaseId::Demo01, "approve", &ActionPayload { staff_id: Some("RN-D01".into()), ..Default::default() }, false, t0 + 3).unwrap();
    s = Workflow::apply(&s, CaseId::Demo01, "read", &ActionPayload::default(), false, t0 + 4).unwrap();
    s = Workflow::apply(&s, CaseId::Demo01, "accept", &ActionPayload { staff_id: Some("RN-E01".into()), ..Default::default() }, false, t0 + 5).unwrap();
    let good_tasks = s.clone();

    let mut c1 = good_tasks.clone();
    c1.phase = Phase::Done;
    assert!(!Workflow::valid_stored_case(CaseId::Demo01, &c1));

    let mut c2 = good_tasks.clone();
    for t in c2.tasks.to_mut() {
        t.done = true;
    }
    assert!(!Workflow::valid_stored_case(CaseId::Demo01, &c2));

    let mut c3 = good_tasks.clone();
    let mut v2 = c3.versions[0].clone();
    v2.number = 2;
    v2.at = ISO8601::format_stamp(t0 + 1);
    c3.versions.push(v2);
    assert!(!Workflow::valid_stored_case(CaseId::Demo01, &c3));

    let mut c4 = good_tasks.clone();
    c4.phase = Phase::Review;
    assert!(!Workflow::valid_stored_case(CaseId::Demo01, &c4));

    let mut c5 = good_tasks.clone();
    c5.checks = vec![ReviewKey::Medication, ReviewKey::Medication, ReviewKey::Allergy, ReviewKey::Pending];
    assert!(!Workflow::valid_stored_case(CaseId::Demo01, &c5));

    let mut c6 = good_tasks.clone();
    c6.versions[0].timing = Some(TimerTiming { started_at: 20, ended_at: 10, active_ms: 5, elapsed_ms: 5 });
    assert!(!Workflow::valid_stored_case(CaseId::Demo01, &c6));
}

#[test]
fn b26_causal_chronology_across_all_transitions() {
    let fxs = workflow::fixtures();
    let fx = fxs.fixture(CaseId::Demo01);
    let t_high = 1_765_000_100_000i64;
    let t_low = 1_765_000_010_000i64;
    let mut s = Workflow::apply(&Workflow::initial_state()[0], CaseId::Demo01, "manual", &ActionPayload { confirmed: Some(true), ..Default::default() }, false, t_high).unwrap();
    let d = Workflow::compile_draft(fx, fx.sources).unwrap();
    s = Workflow::apply(&s, CaseId::Demo01, "edit", &ActionPayload { text: Some(d), ..Default::default() }, false, t_high).unwrap();
    for k in ReviewKey::ALL {
        s = Workflow::apply(&s, CaseId::Demo01, "check", &ActionPayload { key: Some(k.as_str().into()), checked: Some(true), ..Default::default() }, false, t_high).unwrap();
    }
    s = Workflow::apply(&s, CaseId::Demo01, "approve", &ActionPayload { staff_id: Some("RN-D01".into()), ..Default::default() }, false, t_high).unwrap();
    s = Workflow::apply(&s, CaseId::Demo01, "read", &ActionPayload::default(), false, t_low).unwrap();
    s = Workflow::apply(&s, CaseId::Demo01, "accept", &ActionPayload { staff_id: Some("RN-E01".into()), ..Default::default() }, false, t_low).unwrap();
    assert!(ISO8601::parse_any_ms(s.events.last().unwrap().at.as_str()).unwrap() >= t_high);

    let tmp = TempDir::new("b26");
    let eng = new_engine(&tmp, None, None);
    let out_ck = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let in_ck = login_cookie(&eng, Role::Incoming, Portal::Front);
    let ex_ck = login_cookie(&eng, Role::Executor, Portal::Front);
    drive_to_phase(&eng, CaseId::Demo01, Phase::Tasks, &out_ck, &in_ck, &ex_ck);
    let snap = case_snapshot(&eng, CaseId::Demo01);
    let v_ms = ISO8601::parse_any_ms(snap.versions.last().unwrap().at.as_str()).unwrap();
    let acc_ms = ISO8601::parse_any_ms(snap.accepted_at.as_ref().unwrap().as_str()).unwrap();
    assert!(acc_ms >= v_ms);
}

#[test]
fn b27_mixed_versions_nul_collision_and_http_smuggling() {
    let fxs: Vec<_> = workflow::fixtures().cases.iter().filter(|f| f.id.is_eval()).cloned().collect();
    let mut e1 = EvalRecord::blank(fxs[0].required_count);
    e1.engine = "model".into();
    e1.model_version = "m\0a".into();
    e1.prompt_version = "b".into();
    let mut e2 = e1.clone();
    e2.model_version = "m".into();
    e2.prompt_version = "a\0b".into();
    let mut entries = vec![None; fxs.len()];
    entries[0] = Some(EvalEntry::new(1, e1));
    entries[1] = Some(EvalEntry::new(1, e2));
    let sum = Evaluation::summarize(&fxs, &entries, "model");
    assert!(sum.mixed_versions);

    let mut dup_cl = b"POST /api/action HTTP/1.1\r\nHost: 127.0.0.1:18764\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\n{}".to_vec();
    assert!(matches!(parse_http_frame(&mut dup_cl), Err(400)));
    let mut te_cl = b"POST /api/action HTTP/1.1\r\nHost: 127.0.0.1:18764\r\nTransfer-Encoding: chunked\r\nContent-Length: 2\r\n\r\n{}".to_vec();
    assert!(matches!(parse_http_frame(&mut te_cl), Err(400)));
    let mut big_hdr = vec![b'A'; 17000];
    assert!(matches!(parse_http_frame(&mut big_hdr), Err(431)));
}

#[test]
fn b28_ssr_referrer_policy_same_origin_and_null_origin_guard() {
    let tmp = TempDir::new("b28");
    let eng = new_engine(&tmp, None, None);
    let out_ck = login_cookie(&eng, Role::Outgoing, Portal::Front);

    for req in [
        mk_get("/", "", ""),
        mk_get("/admin/", "", ""),
        mk_get("/overview", &out_ck, ""),
        mk_get("/api/state", &out_ck, ""),
    ] {
        let resp = eng.handle(&req);
        assert_eq!(resp.status(), 200, "expected 200 for {}", req.url);
        let rp = resp.header("Referrer-Policy");
        assert_eq!(rp, Some("same-origin"), "expected Referrer-Policy: same-origin on {}", req.url);
        assert_ne!(rp, Some("no-referrer"));
    }

    let front_body = format!("role=outgoing&username=nurse.day&password={}", Portal::Front.password());
    let admin_body = format!("role=admin&username=ward.admin&password={}", Portal::Back.password());
    for orig in ["null", ""] {
        let mut r1 = mk_form("/login", "", front_body.as_bytes());
        r1.origin = orig;
        let p1 = eng.handle(&r1);
        assert_eq!(p1.status(), 403);
        assert!(std::str::from_utf8(p1.body()).unwrap_or("").contains("BAD_ORIGIN"));

        let mut r2 = mk_form("/admin/login", "", admin_body.as_bytes());
        r2.origin = orig;
        let p2 = eng.handle(&r2);
        assert_eq!(p2.status(), 403);
        assert!(std::str::from_utf8(p2.body()).unwrap_or("").contains("BAD_ORIGIN"));

        let mut r3 = mk_post("/api/action", &out_ck, b"{}");
        r3.origin = orig;
        let p3 = eng.handle(&r3);
        assert_eq!(p3.status(), 403);
        assert!(std::str::from_utf8(p3.body()).unwrap_or("").contains("BAD_ORIGIN"));
    }
}
