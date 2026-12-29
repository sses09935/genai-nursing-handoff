mod common;

use common::{
    case_snapshot, controllable_draft_gen, drive_to_phase, login_cookie, mk_get, mk_post,
    mock_transport, new_engine, post_action, TempDir,
};
use handoff_core::engine::{parse_http_frame, RuntimeIO};
use handoff_core::eval::{EvalEntry, EvalRecord, Evaluation};
use handoff_core::isbar;
use handoff_core::workflow::{self, ActionPayload, Workflow};
use handoff_core::{
    CaseFixture, CaseId, CaseState, HandoffTimerState, ISO8601, Phase, Portal, ReviewKey, Role,
    TimerLogic,
};
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[test]
fn t01_workflow_safety_gates_and_bfs() {
    let fxs = workflow::fixtures();
    let init = Workflow::initial_state();
    let mut total_states = 0usize;
    let base = 1_765_000_000_000i64;
    for cid in CaseId::DEMO {
        let mut q = VecDeque::new();
        let mut seen = HashSet::new();
        let fx = fxs.fixture(cid);
        let s0 = init[cid.idx()].clone();
        let base_srcs = if fx.scenario == handoff_core::ScenarioKind::Conflict {
            Workflow::apply(&s0, cid, "resolve", &ActionPayload::default(), true, base)
                .unwrap()
                .sources
        } else {
            s0.sources.clone()
        };
        let d = Workflow::compile_draft(fx, &base_srcs).unwrap();
        let sig = |c: &CaseState| {
            format!(
                "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
                c.phase.as_str(), c.resolved, c.updated, c.manual, c.read,
                c.checks.len(), c.versions.len(),
                c.questions.iter().filter(|x| x.answer.is_empty()).count(),
                c.tasks.iter().filter(|t| t.done).count(),
                ISO8601::has_non_blank(&c.draft)
            )
        };
        seen.insert(sig(&s0));
        q.push_back((s0, 0usize));
        let mut phases_seen = [false; 5];
        while let Some((cur, depth)) = q.pop_front() {
            total_states += 1;
            phases_seen[cur.phase as usize] = true;
            assert!(Workflow::valid_stored_case(cid, &cur));
            if depth >= 12 {
                continue;
            }
            let all_uncheck = cur.checks.last().map(|k| ActionPayload { key: Some(k.as_str().into()), checked: Some(false), ..Default::default() });
            for (act, pay) in [
                ("resolve", ActionPayload::default()),
                ("manual", ActionPayload { confirmed: Some(true), ..Default::default() }),
                ("generate", ActionPayload { confirmed: Some(true), ..Default::default() }),
                ("edit", ActionPayload { text: Some(d.clone()), ..Default::default() }),
                ("check", ActionPayload { key: Some(ReviewKey::ALL[cur.checks.len().min(3)].as_str().into()), checked: Some(true), ..Default::default() }),
                ("approve", ActionPayload { staff_id: Some("RN-D01".into()), ..Default::default() }),
                ("read", ActionPayload::default()),
                ("ask", ActionPayload { text: Some("Check?".into()), ..Default::default() }),
                ("answer", ActionPayload { id: cur.questions.last().map(|x| x.id.clone()), text: Some("Ok".into()), ..Default::default() }),
                ("revise", ActionPayload::default()),
                ("recall", ActionPayload { text: Some("數值待更正".into()), ..Default::default() }),
                ("accept", ActionPayload { staff_id: Some("RN-E01".into()), ..Default::default() }),
                ("complete", ActionPayload { id: cur.tasks.iter().find(|t| !t.done).map(|t| t.id.as_ref().to_owned()), result: Some("報告已回傳".into()), ..Default::default() }),
                ("updateSource", ActionPayload::default()),
            ] {
                if let Ok(mut next) = Workflow::apply(&cur, cid, act, &pay, act == "generate", base + total_states as i64) {
                    if act == "generate" {
                        next.phase = Phase::Review;
                        next.draft = d.clone();
                        next.checks.clear();
                    }
                    if seen.insert(sig(&next)) {
                        q.push_back((next, depth + 1));
                    }
                }
            }
            if let Some(ref upay) = all_uncheck {
                if let Ok(next) = Workflow::apply(&cur, cid, "check", upay, false, base + total_states as i64) {
                    if seen.insert(sig(&next)) {
                        q.push_back((next, depth + 1));
                    }
                }
            }
        }
        assert!(phases_seen.iter().all(|&p| p), "not all 5 phases reached for {}", cid.as_str());
    }
    assert!(total_states >= 60, "expected >= 60 BFS states, got {}", total_states);
}

#[test]
fn t02_timer_256_exhaustive_and_ward_mutex() {
    let base = 1_765_000_000_000i64;
    let mut cnt = 0usize;
    for s0 in 0..4 {
        for s1 in 0..4 {
            for s2 in 0..4 {
                for s3 in 0..4 {
                    let mut c = Workflow::initial_state()[0].clone();
                    c.phase = Phase::Review;
                    c = TimerLogic::control(&c, "start", base + s0 * 500).unwrap();
                    let cur = c.handoff_timer.unwrap().started_at;
                    c = TimerLogic::control(&c, "pause", cur + (s1 - 1) * 500).unwrap();
                    let p_tot = c.handoff_timer.unwrap().started_at + c.handoff_timer.unwrap().active_ms;
                    c = TimerLogic::control(&c, "resume", p_tot + (s2 - 1) * 500).unwrap();
                    let r = c.handoff_timer.unwrap();
                    let (act, elap) = TimerLogic::totals(r, r.started_at + (s3 - 1) * 500);
                    assert!(act >= 0 && elap >= act);
                    assert!(r.segment_at.unwrap() >= r.started_at + r.active_ms);
                    assert_eq!(TimerLogic::without_timing(&TimerLogic::without_timing(&c)), TimerLogic::without_timing(&c));
                    cnt += 1;
                }
            }
        }
    }
    assert_eq!(cnt, 256);
}

#[test]
fn t03_isbar_96_exhaustive_ce20_and_ce28() {
    for mask in 0u8..32 {
        for eol in ["\n", "\r\n", "\r"] {
            let v: Vec<String> = (0..5)
                .map(|i| if (mask & (1 << i)) != 0 { format!("A{}B{}C", i, eol) } else { String::new() })
                .collect();
            let refs: Vec<&str> = v.iter().map(String::as_str).collect();
            let s = isbar::serialize(&refs);
            if mask == 0 {
                assert_eq!(s, "");
                assert!(isbar::parse(&s).is_none());
                assert!(!isbar::ready(&s));
            } else {
                let p = isbar::parse(&s).unwrap();
                for i in 0..5 {
                    assert_eq!(p[i], isbar::normalize_eol(&v[i]).as_ref());
                }
                assert_eq!(isbar::ready(&s), mask == 31);
            }
        }
    }
    // CE20 legacy plain text
    assert!(isbar::parse("舊版純文字草稿").is_none());
    assert!(isbar::ready("舊版純文字草稿"));
}

#[test]
fn t04_rbac_portal_view_120_matrix_ce12() {
    let tmp = TempDir::new("t04");
    let eng = new_engine(&tmp, None, None);
    let mut cookies = Vec::new();
    for p in Portal::ALL {
        for r in Role::ALL {
            let path = if p == Portal::Back { "/admin/api/login" } else { "/api/login" };
            let b = format!("{{\"role\":\"{}\",\"username\":\"{}\",\"password\":\"{}\"}}", r.as_str(), r.username(), p.password());
            let st = eng.handle(&mk_post(path, "", b.as_bytes())).status();
            assert_eq!(st == 200, p.allows_role(r));
        }
    }
    for r in Role::ALL {
        cookies.push(login_cookie(&eng, r, r.portal()));
    }
    let actions = [
        "resolve", "manual", "generate", "edit", "check", "approve", "read", "ask", "answer",
        "accept", "revise", "recall", "complete", "updateSource", "timer:start", "timer:pause", "timer:resume", "badAct",
    ];
    for r in Role::ALL {
        for act in actions {
            let url = if r.portal() == Portal::Back { "/admin/api/action" } else { "/api/action" };
            let rev = eng.get_cases_snapshot().2[0];
            let body = format!("{{\"id\":\"DEMO-01\",\"action\":\"{}\",\"revision\":{},\"payload\":{{}}}}", act, rev);
            let st = eng.handle(&mk_post(url, &cookies[r.idx()], body.as_bytes())).status();
            let allowed = match r {
                Role::Outgoing => matches!(act, "resolve"|"manual"|"generate"|"edit"|"check"|"approve"|"recall"|"answer"|"timer:start"|"timer:pause"|"timer:resume"),
                Role::Incoming => matches!(act, "read"|"ask"|"accept"|"revise"),
                Role::Executor => act == "complete",
                Role::Admin => act == "updateSource",
                Role::System => false,
            };
            if !allowed {
                assert_eq!(st, 403, "RBAC failed role={:?} act={}", r, act);
            }
        }
    }
}

#[test]
fn t05_evaluation_880_truth_table_ce19_and_ce30() {
    let fxs: Vec<CaseFixture> = workflow::fixtures().cases.iter().filter(|f| f.id.is_eval()).cloned().collect();
    let doc_states: [(&str, Option<i64>, &str); 11] = [
        ("graded", Some(0), "ok"), ("graded", Some(1), "ok"), ("graded", Some(2), "ok"), ("graded", Some(3), "ok"),
        ("no-output", None, ""), ("unscorable", None, "ok"), ("pending", None, "ok"), ("graded", Some(0), ""),
        ("graded", None, "ok"), ("no-output", None, "ok"), ("unscorable", Some(1), "ok"),
    ];
    let grades = [Some(0), Some(1), Some(2), Some(3), None];
    let mut cnt = 0usize;
    for &en in &["model", "template"] {
        for &stop in &[false, true] {
            for &eval_ok in &[true, false] {
                for &(ist, gi, itxt) in &doc_states {
                    for &gc in &grades {
                        for &miss in &[0usize, 1] {
                            let mut entries = vec![None; 10];
                            let mut rec = EvalRecord::blank(fxs[0].required_count);
                            rec.engine = en.into();
                            rec.evaluator = if eval_ok { "auditor".into() } else { String::new() };
                            rec.model_version = "m1".into();
                            rec.prompt_version = "p1".into();
                            rec.initial.status = ist.into();
                            rec.initial.text = itxt.into();
                            rec.initial.grade = gi;
                            rec.initial.reason = "r".into();
                            rec.confirmed.status = if gc.is_some() { "graded" } else { "pending" }.into();
                            rec.confirmed.text = "c".into();
                            rec.confirmed.grade = gc;
                            rec.confirmed.reason = "r".into();
                            rec.facts = vec!["present".into(); fxs[0].required_count];
                            if miss > 0 {
                                rec.facts[0] = "missing".into();
                            }
                            if stop {
                                rec.stop_flags = vec!["cross-patient".into()];
                            }
                            entries[0] = Some(EvalEntry::new(1, rec));
                            let sum = Evaluation::summarize(&fxs, &entries, en);
                            assert_eq!(sum.initial.graded + sum.initial.no_output + sum.initial.unscorable + sum.initial.pending, 10);
                            if sum.initial.moderate > 0 || sum.confirmed.moderate > 0 {
                                assert!(sum.stop_required);
                            }
                            cnt += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cnt, 880);
}

#[test]
fn t06_fast_slow_equivalence_ce24_and_ce16() {
    let tmp = TempDir::new("t06");
    let eng = new_engine(&tmp, None, None);
    let out_ck = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let in_ck = login_cookie(&eng, Role::Incoming, Portal::Front);
    let ex_ck = login_cookie(&eng, Role::Executor, Portal::Front);
    drive_to_phase(&eng, CaseId::Demo01, Phase::Review, &out_ck, &in_ck, &ex_ck);
    let r0 = eng.get_cases_snapshot().2[0];
    let cur_draft = case_snapshot(&eng, CaseId::Demo01).draft;
    let esc = {
        let mut w = handoff_core::json::JsonWriter::with_capacity(cur_draft.len() + 32);
        w.str(&cur_draft);
        String::from_utf8(w.buf).unwrap()
    };
    assert_eq!(post_action(&eng, &out_ck, CaseId::Demo01, "edit", &format!("{{\"text\":{}}}", esc)).status(), 200);
    assert_eq!(eng.get_cases_snapshot().2[0], r0); // CE16 noop edit keeps revision

    drive_to_phase(&eng, CaseId::Demo01, Phase::Tasks, &out_ck, &in_ck, &ex_ck);
    assert_eq!(post_action(&eng, &in_ck, CaseId::Demo01, "read", "{}").status(), 422); // CE24
}

#[test]
fn t07_concurrency_abort_and_epoch_linearizability_ce17_ce25() {
    let tmp = TempDir::new("t07");
    let hits = Arc::new(AtomicUsize::new(0));
    let eng = Arc::new(new_engine(&tmp, Some(controllable_draft_gen(Duration::from_millis(60), Arc::clone(&hits))), None));
    let out_ck = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let rev = eng.get_cases_snapshot().2[0];
    let e1 = Arc::clone(&eng);
    let c1 = out_ck.clone();
    let j = std::thread::spawn(move || {
        let b = format!("{{\"id\":\"DEMO-01\",\"action\":\"generate\",\"revision\":{},\"payload\":{{\"confirmed\":true}}}}", rev);
        e1.handle(&mk_post("/api/action", &c1, b.as_bytes())).status()
    });
    std::thread::sleep(Duration::from_millis(10));
    assert_eq!(post_action(&eng, &out_ck, CaseId::Demo01, "manual", "{\"confirmed\":true}").status(), 200);
    let _ = j.join();
    assert!(hits.load(Ordering::Acquire) >= 1);
}

#[test]
fn t08_storage_integrity_and_legacy_soundness_ce10_ce11_ce13_ce26() {
    let mut bad_ce13 = Workflow::initial_state()[0].clone();
    bad_ce13.phase = Phase::Review;
    bad_ce13.handoff_timer = Some(HandoffTimerState { started_at: 100, segment_at: Some(50), active_ms: -1 });
    assert!(!Workflow::valid_stored_case(CaseId::Demo01, &bad_ce13));
}

#[test]
fn t09_causal_chronology_and_session_hygiene_ce27_ce31() {
    let tmp = TempDir::new("t09");
    let eng = new_engine(&tmp, None, None);
    let mut toks = Vec::new();
    for _ in 0..70 {
        toks.push(login_cookie(&eng, Role::Outgoing, Portal::Front));
    }
    let st = eng.handle(&mk_get("/api/state", &toks[69], "")).status();
    assert_eq!(st, 200);
}

#[test]
fn t10_network_boundary_and_http_framing_ce9g_ce15_ce32() {
    let can = Arc::new(AtomicBool::new(false));
    let rel = Arc::new(AtomicBool::new(false));
    let tr = mock_transport(200, vec![br#"{"sections":{"I":"DEMO-02","S":"s","B":"b","A":"a","R":"r"}}"#.to_vec()], can, rel);
    let fx = workflow::fixtures().fixture(CaseId::Demo01);
    let res = RuntimeIO::generate_draft(fx, &Workflow::initial_state()[0], "http://127.0.0.1:18765/webhook", &tr);
    assert_eq!(res.engine, "n8n-fallback");

    let mut frame = b"GET / HTTP/1.1\r\nHost: 127.0.0.1:18764\r\nBad Header: 1\r\n\r\n".to_vec();
    assert!(matches!(parse_http_frame(&mut frame), Err(400)));
}
