use handoff_core::engine::{
    frame_response, parse_http_frame, DraftResult, HttpRequest, ServerEngine,
};
use handoff_core::eval::{EvalEntry, EvalRecord, Evaluation};
use handoff_core::isbar;
use handoff_core::json::{Json, JsonWriter};
use handoff_core::workflow::{self, ActionPayload, Workflow};
use handoff_core::{
    CaseFixture, CaseId, CaseState, ISO8601, Phase, Portal, ReviewKey, Role, ScenarioKind,
    TimerLogic,
};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

struct TempDir(PathBuf);
impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("{}-{}-{}", prefix, std::process::id(), nanos));
        let _ = std::fs::create_dir_all(&dir);
        Self(dir)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Copy)]
struct Stats {
    samples: usize,
    median_us: f64,
    p95_us: f64,
    mean_us: f64,
    ops_per_sec: f64,
}

fn measure<F: FnMut(usize, usize) -> usize>(samples: usize, batch: usize, warmup: usize, mut f: F) -> Stats {
    for i in 0..warmup {
        black_box(f(0, i));
    }
    let mut times = Vec::with_capacity(samples);
    let mut acc = 0usize;
    for s in 0..samples {
        let t0 = Instant::now();
        for b in 0..batch {
            acc = acc.wrapping_add(f(s, b));
        }
        times.push((t0.elapsed().as_nanos() as f64 / 1000.0) / batch as f64);
    }
    black_box(acc);
    times.sort_by(|a, b| a.total_cmp(b));
    let median_us = if samples % 2 == 1 {
        times[samples / 2]
    } else {
        (times[samples / 2 - 1] + times[samples / 2]) * 0.5
    };
    let p95_idx = ((samples as f64 * 0.95).ceil() as usize).saturating_sub(1).min(samples - 1);
    let p95_us = times[p95_idx];
    let mean_us = times.iter().sum::<f64>() / samples as f64;
    let ops_per_sec = if median_us > 0.0 { 1_000_000.0 / median_us } else { 0.0 };
    Stats { samples, median_us, p95_us, mean_us, ops_per_sec }
}

fn cookie_from(set_cookie: &str) -> String {
    set_cookie.split(';').next().unwrap_or("").trim().to_owned()
}

fn login_cookie(engine: &ServerEngine, role: Role, portal: Portal) -> String {
    let path = if portal == Portal::Back { "/admin/api/login" } else { "/api/login" };
    let body = format!(
        "{{\"role\":\"{}\",\"username\":\"{}\",\"password\":\"{}\"}}",
        role.as_str(),
        role.username(),
        portal.password()
    );
    let mut req = HttpRequest::new("POST", path, "127.0.0.1:18764");
    req.origin = "http://127.0.0.1:18764";
    req.content_type = "application/json";
    req.body = body.as_bytes();
    let resp = engine.handle(&req);
    assert_eq!(resp.status(), 200, "bench login failed");
    cookie_from(resp.header("Set-Cookie").unwrap_or(""))
}

fn mk_get<'a>(url: &'a str, cookie: &'a str, inm: &'a str) -> HttpRequest<'a> {
    let mut r = HttpRequest::new("GET", url, "127.0.0.1:18764");
    r.cookie = cookie;
    r.if_none_match = inm;
    r
}

fn mk_post<'a>(url: &'a str, cookie: &'a str, body: &'a [u8]) -> HttpRequest<'a> {
    let mut r = HttpRequest::new("POST", url, "127.0.0.1:18764");
    r.origin = "http://127.0.0.1:18764";
    r.cookie = cookie;
    r.content_type = "application/json";
    r.body = body;
    r
}

fn fast_draft_gen() -> handoff_core::engine::DraftGenerator {
    Arc::new(|fx, _, _| {
        let draft = Workflow::compile_draft(fx, fx.sources).unwrap_or_default();
        DraftResult {
            draft,
            engine: "n8n-template".into(),
            reason: None,
            execution_id: Some("bench-exec".into()),
        }
    })
}

fn run_benchmarks(site_dir: &Path) -> String {
    let _ = workflow::fixtures();
    let tmp = TempDir::new("handoff-rust-bench");
    let eng = ServerEngine::new(site_dir, &tmp.0, 18764, None, Some(fast_draft_gen()), None);
    eng.init_store().expect("init_store");

    let out_ck = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let in_ck = login_cookie(&eng, Role::Incoming, Portal::Front);
    let adm_ck = login_cookie(&eng, Role::Admin, Portal::Back);

    // Populate an eval record so W3 & W14 have realistic payload
    let _ = eng.handle(&mk_post("/admin/api/evaluations/EVAL-01", &adm_ck, br#"{"revision":0,"record":{"testDate":"2026-12-10","evaluator":"tester","sourceVersion":"v1.0","cutoff":"15:00","modelVersion":"gpt-test","promptVersion":"p1","order":"AB","engine":"model","a":{"status":"complete","humanMinutes":10},"b":{"status":"complete","humanMinutes":4},"initial":{"status":"graded","text":"ok","grade":1,"reason":"minor"},"confirmed":{"status":"graded","text":"ok","grade":0,"reason":"none"}}}"#));

    let st_req = mk_get("/api/state", &out_ck, "");
    let st_etag = eng.handle(&st_req).header("ETag").unwrap_or("").to_owned();
    let st_304 = mk_get("/api/state", &out_ck, &st_etag);
    let ev_req = mk_get("/admin/api/evaluations", &adm_ck, "");
    let css_req = mk_get("/station.css", "", "");
    let css_etag = eng.handle(&css_req).header("ETag").unwrap_or("").to_owned();
    let css_304 = mk_get("/station.css", "", &css_etag);
    let ov_req = mk_get("/overview", &out_ck, "");
    let det_req = mk_get("/case/DEMO-01", &out_ck, "");
    let kpi_req = mk_get("/admin/kpi", &adm_ck, "");

    let w1 = measure(60, 500, 50, |_, _| eng.handle_sync(&st_req).unwrap().body().len());
    let w2 = measure(60, 500, 50, |_, _| eng.handle_sync(&st_304).unwrap().status() as usize);
    let w3 = measure(60, 500, 50, |_, _| eng.handle_sync(&ev_req).unwrap().body().len());
    let w7a = measure(60, 500, 50, |_, _| eng.handle_sync(&css_req).unwrap().body().len());
    let w7b = measure(60, 500, 50, |_, _| eng.handle_sync(&css_304).unwrap().status() as usize);

    // Prepare EVAL-01 in Review phase for W5_noop_edit, W4a_edit_ack, W4b_edit_flushed (matching v2 benchmark)
    let valid_isbar = |tag: &str| isbar::serialize(&[
        &format!("病人資料 {}［DEMO-01-P3・v1.0］", tag),
        &format!("目前狀況 {}［DEMO-01-S1・v1.0］", tag),
        &format!("過去病史 {}［DEMO-01-P1・v1.0］", tag),
        &format!("護理評估 {}［DEMO-01-V1・v1.0］", tag),
        &format!("接班追蹤 {}［DEMO-01-S3・v1.0］", tag),
    ]);
    let (t0, t1) = (valid_isbar("A"), valid_isbar("B"));
    let quote_json = |s: &str| {
        let mut w = JsonWriter::with_capacity(s.len() + 32);
        w.str(s);
        String::from_utf8(w.buf).unwrap()
    };
    let (qt0, qt1) = (quote_json(&t0), quote_json(&t1));
    let e1_idx = CaseId::Eval01.idx();
    let rev_e1 = eng.get_cases_snapshot().2[e1_idx];
    assert_eq!(eng.handle(&mk_post("/api/action", &out_ck, format!("{{\"id\":\"EVAL-01\",\"action\":\"manual\",\"revision\":{},\"payload\":{{\"confirmed\":true}}}}", rev_e1).as_bytes())).status(), 200);
    let rev_e1 = eng.get_cases_snapshot().2[e1_idx];
    assert_eq!(eng.handle(&mk_post("/api/action", &out_ck, format!("{{\"id\":\"EVAL-01\",\"action\":\"edit\",\"revision\":{},\"payload\":{{\"text\":{}}}}}", rev_e1, qt0).as_bytes())).status(), 200);
    eng.flush_persistence_sync();
    let noop_rev = eng.get_cases_snapshot().2[e1_idx];
    let noop_edit_body = format!("{{\"id\":\"EVAL-01\",\"action\":\"edit\",\"revision\":{},\"payload\":{{\"text\":{}}}}}", noop_rev, qt0);
    let w5 = measure(60, 500, 50, |_, _| eng.handle_sync(&mk_post("/api/action", &out_ck, noop_edit_body.as_bytes())).unwrap().status() as usize);

    // Prepare EVAL-02 into Receive (read=true) for W6_noop_read
    let e2_idx = CaseId::Eval02.idx();
    let rev_e2 = eng.get_cases_snapshot().2[e2_idx];
    assert_eq!(eng.handle(&mk_post("/api/action", &out_ck, format!("{{\"id\":\"EVAL-02\",\"action\":\"manual\",\"revision\":{},\"payload\":{{\"confirmed\":true}}}}", rev_e2).as_bytes())).status(), 200);
    let rev_e2 = eng.get_cases_snapshot().2[e2_idx];
    assert_eq!(eng.handle(&mk_post("/api/action", &out_ck, format!("{{\"id\":\"EVAL-02\",\"action\":\"edit\",\"revision\":{},\"payload\":{{\"text\":{}}}}}", rev_e2, qt0).as_bytes())).status(), 200);
    for k in ReviewKey::ALL {
        let rev_e2 = eng.get_cases_snapshot().2[e2_idx];
        assert_eq!(eng.handle(&mk_post("/api/action", &out_ck, format!("{{\"id\":\"EVAL-02\",\"action\":\"check\",\"revision\":{},\"payload\":{{\"key\":\"{}\",\"checked\":true}}}}", rev_e2, k.as_str()).as_bytes())).status(), 200);
    }
    let rev_e2 = eng.get_cases_snapshot().2[e2_idx];
    assert_eq!(eng.handle(&mk_post("/api/action", &out_ck, format!("{{\"id\":\"EVAL-02\",\"action\":\"approve\",\"revision\":{},\"payload\":{{\"staffId\":\"RN-D01\"}}}}", rev_e2).as_bytes())).status(), 200);
    let rev_e2 = eng.get_cases_snapshot().2[e2_idx];
    assert_eq!(eng.handle(&mk_post("/api/action", &in_ck, format!("{{\"id\":\"EVAL-02\",\"action\":\"read\",\"revision\":{},\"payload\":{{}}}}", rev_e2).as_bytes())).status(), 200);
    let noop_read_rev = eng.get_cases_snapshot().2[e2_idx];
    let noop_read_body = format!("{{\"id\":\"EVAL-02\",\"action\":\"read\",\"revision\":{},\"payload\":{{}}}}", noop_read_rev);
    let w6 = measure(60, 500, 50, |_, _| eng.handle_sync(&mk_post("/api/action", &in_ck, noop_read_body.as_bytes())).unwrap().status() as usize);

    // Prebuild W4a alternating edit requests (100 warmup + 35*100 batched)
    let mut rev_cur = eng.get_cases_snapshot().2[e1_idx];
    let mut next_is_t1 = true;
    for _ in 0..100 {
        let qt = if next_is_t1 { &qt1 } else { &qt0 };
        let b = format!("{{\"id\":\"EVAL-01\",\"action\":\"edit\",\"revision\":{},\"payload\":{{\"text\":{}}}}}", rev_cur, qt);
        assert_eq!(eng.handle_sync(&mk_post("/api/action", &out_ck, b.as_bytes())).unwrap().status(), 200);
        rev_cur += 1;
        next_is_t1 = !next_is_t1;
    }
    eng.flush_persistence_sync();
    let (w4_samples, w4_batch) = (35usize, 100usize);
    let mut w4a_bodies: Vec<String> = Vec::with_capacity(w4_samples * w4_batch);
    for _ in 0..(w4_samples * w4_batch) {
        let qt = if next_is_t1 { &qt1 } else { &qt0 };
        w4a_bodies.push(format!("{{\"id\":\"EVAL-01\",\"action\":\"edit\",\"revision\":{},\"payload\":{{\"text\":{}}}}}", rev_cur, qt));
        rev_cur += 1;
        next_is_t1 = !next_is_t1;
    }
    let w4a = measure(w4_samples, w4_batch, 0, |s, b| {
        let idx = s * w4_batch + b;
        let r = eng.handle_sync(&mk_post("/api/action", &out_ck, w4a_bodies[idx].as_bytes())).unwrap();
        debug_assert_eq!(r.status(), 200);
        r.status() as usize
    });
    eng.flush_persistence_sync();

    let mut w4b_bodies = Vec::with_capacity(30);
    for _ in 0..30 {
        let qt = if next_is_t1 { &qt1 } else { &qt0 };
        w4b_bodies.push(format!("{{\"id\":\"EVAL-01\",\"action\":\"edit\",\"revision\":{},\"payload\":{{\"text\":{}}}}}", rev_cur, qt));
        rev_cur += 1;
        next_is_t1 = !next_is_t1;
    }
    let mut w4b_idx = 0usize;
    let w4b = measure(25, 1, 5, |_, _| {
        let idx = w4b_idx;
        w4b_idx += 1;
        let r = eng.handle_sync(&mk_post("/api/action", &out_ck, w4b_bodies[idx].as_bytes())).unwrap();
        debug_assert_eq!(r.status(), 200);
        eng.flush_persistence_sync();
        r.status() as usize
    });

    let fxs = workflow::fixtures();
    let w8 = measure(60, 400, 50, |_, _| Workflow::initial_state().len());

    let isbar_vals = [
        "I1 ［DEMO-01-P3・v1.0］",
        "S1 ［DEMO-01-S1・v1.0］",
        "B1 ［DEMO-01-P1・v1.0］",
        "A1 ［DEMO-01-V1・v1.0］",
        "R1 ［DEMO-01-S3・v1.0］",
    ];
    let demo1_srcs = fxs.fixture(CaseId::Demo01).sources;
    let w9 = measure(60, 400, 50, |_, _| {
        let doc = isbar::serialize(&isbar_vals);
        let p = isbar::paper(&doc, demo1_srcs);
        let e = isbar::editor(&doc, false, demo1_srcs);
        p.len().wrapping_add(e.len())
    });

    let eval_fxs: Vec<CaseFixture> = fxs.cases.iter().filter(|f| f.id.is_eval()).cloned().collect();
    let entries: Vec<Option<EvalEntry>> = eval_fxs
        .iter()
        .enumerate()
        .map(|(i, fx)| {
            let mut r = EvalRecord::blank(fx.required_count);
            r.engine = "model".into();
            r.evaluator = "bench".into();
            r.model_version = "m1".into();
            r.prompt_version = "p1".into();
            r.a.status = "complete".into();
            r.a.human_minutes = Some(10.0);
            r.b.status = "complete".into();
            r.b.human_minutes = Some(4.0);
            r.initial.status = "graded".into();
            r.initial.text = "draft".into();
            r.initial.grade = Some(if i == 0 { 1 } else { 0 });
            r.initial.reason = "ok".into();
            r.confirmed.status = "graded".into();
            r.confirmed.text = "conf".into();
            r.confirmed.grade = Some(0);
            r.confirmed.reason = "ok".into();
            r.facts = vec!["present".into(); fx.required_count];
            Some(EvalEntry::new(1, r))
        })
        .collect();
    let w10 = measure(60, 500, 50, |_, _| Evaluation::summarize(&eval_fxs, &entries, "model").pairs);

    let demo_init = Workflow::initial_state();
    let now_ms = 1_770_000_005_000i64;
    let w11 = measure(60, 200, 25, |_, _| {
        let mut s = 0usize;
        for cid in CaseId::DEMO {
            if let Ok(v) = Workflow::validate_legacy(cid, &demo_init[cid.idx()], None, now_ms) {
                s = s.wrapping_add(v.sources.len());
            }
        }
        s
    });

    let w12 = measure(60, 20, 10, |_, _| eng.handle(&ov_req).body().len());
    let w13 = measure(60, 20, 10, |_, _| eng.handle(&det_req).body().len());
    let w14 = measure(60, 20, 10, |_, _| eng.handle(&kpi_req).body().len());

    eng.stop();

    let rows = [
        ("W1_state_200", w1),
        ("W2_state_304", w2),
        ("W3_evaluations", w3),
        ("W4a_edit_ack", w4a),
        ("W4b_edit_flushed", w4b),
        ("W5_noop_edit", w5),
        ("W6_noop_read", w6),
        ("W7a_static_200", w7a),
        ("W7b_static_304", w7b),
        ("W8_workflow_init", w8),
        ("W9_isbar_render", w9),
        ("W10_eval_summarize", w10),
        ("W11_legacy_validate", w11),
        ("W12_ssr_overview", w12),
        ("W13_ssr_case_detail", w13),
        ("W14_ssr_kpi", w14),
    ];

    let mut out = String::from("{\n  \"engine\": \"rust-v3\",\n  \"workloads\": {\n");
    for (i, (name, st)) in rows.iter().enumerate() {
        let comma = if i + 1 < rows.len() { "," } else { "" };
        out.push_str(&format!(
            "    \"{}\": {{\"samples\": {}, \"medianUs\": {:.3}, \"p95Us\": {:.3}, \"meanUs\": {:.3}, \"opsPerSec\": {:.1}}}{}\n",
            name, st.samples, st.median_us, st.p95_us, st.mean_us, st.ops_per_sec, comma
        ));
    }
    out.push_str("  }\n}");
    out
}

fn verify_timer_256() -> Result<usize, String> {
    let mut cnt = 0usize;
    for s0 in 0..4 {
        for s1 in 0..4 {
            for s2 in 0..4 {
                for s3 in 0..4 {
                    let mut c = Workflow::initial_state()[0].clone();
                    c.phase = Phase::Review;
                    let mut p_at = ISO8601::now_ms();
                    c = TimerLogic::control(&c, "start", p_at + s0 * 1000).map_err(|e| e.message.to_string())?;
                    let mut cur_t = c.handoff_timer.unwrap().started_at;
                    p_at = cur_t + (s1 - 1) * 500; // includes -500ms clock regression
                    c = TimerLogic::control(&c, "pause", p_at).map_err(|e| e.message.to_string())?;
                    cur_t = c.handoff_timer.unwrap().started_at + c.handoff_timer.unwrap().active_ms;
                    p_at = cur_t + (s2 - 1) * 500;
                    c = TimerLogic::control(&c, "resume", p_at).map_err(|e| e.message.to_string())?;
                    let round = c.handoff_timer.unwrap();
                    let end_t = round.started_at + (s3 - 1) * 500;
                    let (act, elap) = TimerLogic::totals(round, end_t);
                    if act < 0 || elap < act || round.segment_at.is_some_and(|sg| sg < round.started_at + round.active_ms) {
                        return Err("timer invariant violated".into());
                    }
                    let wt1 = TimerLogic::without_timing(&c);
                    let wt2 = TimerLogic::without_timing(&wt1);
                    if wt1 != wt2 || wt1.handoff_timer.is_some() {
                        return Err("without_timing not idempotent".into());
                    }
                    cnt += 1;
                }
            }
        }
    }
    Ok(cnt)
}

fn verify_isbar_96() -> Result<usize, String> {
    let mut cnt = 0usize;
    let eols = ["\n", "\r\n", "\r"];
    for mask in 0u8..32 {
        for eol in eols {
            let raw_parts: Vec<String> = (0..5)
                .map(|i| {
                    if (mask & (1 << i)) != 0 {
                        format!("項目{}{}細項", i, eol)
                    } else {
                        if i == 0 { String::new() } else { "  ".to_owned() }
                    }
                })
                .collect();
            let norm_parts: Vec<String> = raw_parts.iter().map(|s| isbar::normalize_eol(s).into_owned()).collect();
            let refs: Vec<&str> = raw_parts.iter().map(String::as_str).collect();
            let doc = isbar::serialize(&refs);
            if mask == 0 {
                if !doc.is_empty() || isbar::parse(&doc).is_some() || isbar::ready(&doc) {
                    return Err("CE28 violated for mask==0".into());
                }
            } else {
                let parsed = isbar::parse(&doc).ok_or_else(|| "parse returned None for mask>0".to_owned())?;
                for i in 0..5 {
                    if parsed[i] != norm_parts[i] {
                        return Err(format!("roundtrip mismatch at mask={} idx={}", mask, i));
                    }
                }
                if isbar::ready(&doc) != (mask == 31) {
                    return Err("CE20 condition theorem failed".into());
                }
            }
            cnt += 1;
        }
    }
    Ok(cnt)
}

fn verify_bfs_and_gates() -> Result<(usize, usize, usize), String> {
    let fxs = workflow::fixtures();
    let init = Workflow::initial_state();
    let mut total_states = 0usize;
    let mut total_edges = 0usize;
    let mut ce10_rejected = 0usize;
    let base_ms = ISO8601::now_ms();

    for cid in CaseId::DEMO {
        let mut q = VecDeque::new();
        let mut seen = HashSet::new();
        let start = init[cid.idx()].clone();
        let sig = |c: &CaseState| -> String {
            format!(
                "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
                c.phase.as_str(),
                c.resolved,
                c.updated,
                c.manual,
                c.read,
                c.checks.len(),
                c.versions.len(),
                c.questions.iter().filter(|x| x.answer.is_empty()).count(),
                c.tasks.iter().filter(|t| t.done).count(),
                ISO8601::has_non_blank(&c.draft)
            )
        };
        seen.insert(sig(&start));
        q.push_back((start, 0usize));

        let fx = fxs.fixture(cid);
        let base_srcs = if fx.scenario == ScenarioKind::Conflict {
            Workflow::apply(&init[cid.idx()], cid, "resolve", &ActionPayload::default(), true, base_ms)
                .map_err(|e| e.message.to_string())?
                .sources
        } else {
            init[cid.idx()].sources.clone()
        };
        let good_draft = if fx.scenario == ScenarioKind::Timeout {
            isbar::serialize(&["病人識別 I", "目前狀況 S", "過去病史 B", "護理評估 A", "接班追蹤 R"])
        } else {
            Workflow::compile_draft(fx, &base_srcs).map_err(|e| e.message.to_string())?
        };
        let mut step_tick = 10i64;

        while let Some((cur, depth)) = q.pop_front() {
            total_states += 1;
            if !Workflow::valid_stored_case(cid, &cur) {
                return Err(format!("valid_stored_case false for {} phase={}", cid.as_str(), cur.phase.as_str()));
            }
            if Workflow::validate_legacy(cid, &cur, None, base_ms + step_tick).is_err() {
                return Err(format!("validate_legacy rejected reachable state on {}", cid.as_str()));
            }
            // Inject CE10 corrupt task.done without H3
            let has_h3 = cur.events.iter().any(|e| e.label.starts_with("H3 確認承接 v"));
            if !has_h3 {
                let mut bad = cur.clone();
                bad.tasks.to_mut()[0].done = true;
                bad.tasks.to_mut()[0].result = "bad".into();
                if Workflow::valid_stored_case(cid, &bad) {
                    return Err("CE10 accepted by valid_stored_case".into());
                }
                if Workflow::validate_legacy(cid, &bad, None, base_ms + step_tick).is_ok() {
                    return Err("CE10 accepted by validate_legacy".into());
                }
                ce10_rejected += 1;
            }
            if depth >= 12 {
                continue;
            }
            let cands: Vec<(&str, ActionPayload)> = vec![
                ("resolve", ActionPayload::default()),
                ("manual", ActionPayload { confirmed: Some(true), ..Default::default() }),
                ("generate", ActionPayload { confirmed: Some(true), ..Default::default() }),
                ("edit", ActionPayload { text: Some(good_draft.clone()), ..Default::default() }),
                ("check", ActionPayload { key: Some(ReviewKey::ALL[cur.checks.len().min(3)].as_str().into()), checked: Some(true), ..Default::default() }),
                ("approve", ActionPayload { staff_id: Some("RN-D01".into()), ..Default::default() }),
                ("read", ActionPayload::default()),
                ("ask", ActionPayload { text: Some("Confirm SpO2?".into()), ..Default::default() }),
                ("answer", ActionPayload { id: cur.questions.last().map(|x| x.id.clone()), text: Some("Yes".into()), ..Default::default() }),
                ("accept", ActionPayload { staff_id: Some("RN-E01".into()), ..Default::default() }),
                ("complete", ActionPayload { id: cur.tasks.iter().find(|t| !t.done).map(|t| t.id.as_ref().to_owned()), result: Some("Done".into()), ..Default::default() }),
                ("updateSource", ActionPayload::default()),
            ];
            for (act, pay) in cands {
                step_tick += 5;
                if let Ok(mut next) = Workflow::apply(&cur, cid, act, &pay, act == "generate", base_ms + step_tick) {
                    if act == "generate" {
                        next.phase = Phase::Review;
                        next.draft = good_draft.clone();
                        next.checks.clear();
                    }
                    total_edges += 1;
                    let s = sig(&next);
                    if seen.insert(s) {
                        q.push_back((next, depth + 1));
                    }
                }
            }
        }
    }
    Ok((total_states, total_edges, ce10_rejected))
}

fn verify_matrices_and_eval(site_dir: &Path) -> Result<(usize, usize, usize, usize), String> {
    let tmp = TempDir::new("handoff-verify-mat");
    let eng = ServerEngine::new(site_dir, &tmp.0, 18764, None, Some(fast_draft_gen()), None);
    eng.init_store().map_err(|e| e.message.to_string())?;

    // 10 portal x role
    let mut portal_checks = 0usize;
    for p in Portal::ALL {
        for r in Role::ALL {
            let path = if p == Portal::Back { "/admin/api/login" } else { "/api/login" };
            let body = format!("{{\"role\":\"{}\",\"username\":\"{}\",\"password\":\"{}\"}}", r.as_str(), r.username(), p.password());
            let mut req = HttpRequest::new("POST", path, "127.0.0.1:18764");
            req.origin = "http://127.0.0.1:18764";
            req.content_type = "application/json";
            req.body = body.as_bytes();
            let res = eng.handle(&req);
            let ok = if p.allows_role(r) { res.status() == 200 } else { res.status() == 401 };
            if !ok {
                return Err(format!("login matrix mismatch {:?} {:?}", p, r));
            }
            portal_checks += 1;
        }
    }

    // 25 view projection (5 role x 5 phase)
    let mut view_checks = 0usize;
    let mut cookies = Vec::new();
    for r in Role::ALL {
        cookies.push((r, login_cookie(&eng, r, r.portal())));
    }
    let st_base = Workflow::initial_state()[0].clone();
    for ph in Phase::ALL {
        let mut s = st_base.clone();
        s.phase = ph;
        for r in Role::ALL {
            let vb = ServerEngine::view(&s, r, None);
            let j = Json::parse(&vb).map_err(|e| e.message.to_string())?;
            if r == Role::Incoming && !ph.is_published() {
                if j.get("draft").and_then(Json::as_str) != Some("")
                    || j.get("sources").and_then(Json::as_arr).is_none_or(|a| !a.is_empty())
                    || j.get("checks").and_then(Json::as_arr).is_none_or(|a| !a.is_empty())
                {
                    return Err("CE12 view leak for incoming".into());
                }
            }
            if r == Role::Executor
                && (j.get("sources").and_then(Json::as_arr).is_none_or(|a| !a.is_empty())
                    || j.get("draft").and_then(Json::as_str) != Some(""))
            {
                return Err("CE12 view leak for executor".into());
            }
            if !matches!(r, Role::Admin | Role::Outgoing) && j.get("initialGeneratedDraft").is_some() {
                return Err("CE12 initialGeneratedDraft leak".into());
            }
            view_checks += 1;
        }
    }

    // 85 RBAC (5 role x 17 action)
    let actions = [
        "resolve", "manual", "generate", "edit", "check", "approve", "read", "ask", "answer",
        "accept", "revise", "complete", "updateSource", "timer:start", "timer:pause", "timer:resume", "badAct",
    ];
    let mut rbac_checks = 0usize;
    for (r, ck) in &cookies {
        let url = if r.portal() == Portal::Back { "/admin/api/action" } else { "/api/action" };
        for act in actions {
            let b = format!("{{\"id\":\"DEMO-01\",\"action\":\"{}\",\"revision\":0,\"payload\":{{}}}}", act);
            let res = eng.handle(&mk_post(url, ck, b.as_bytes()));
            let expect_403 = !match r {
                Role::Outgoing => matches!(act, "resolve"|"manual"|"generate"|"edit"|"check"|"approve"|"answer"|"timer:start"|"timer:pause"|"timer:resume"),
                Role::Incoming => matches!(act, "read"|"ask"|"accept"|"revise"),
                Role::Executor => act == "complete",
                Role::Admin => act == "updateSource",
                Role::System => false,
            };
            if expect_403 && res.status() != 403 {
                return Err(format!("RBAC hole role={:?} act={} status={}", r, act, res.status()));
            }
            rbac_checks += 1;
        }
    }

    // CE24 live check on DEMO-01 in tasks phase read=true
    {
        let oc = &cookies[Role::Outgoing.idx()].1;
        let ic = &cookies[Role::Incoming.idx()].1;
        let post_act = |ck: &str, act: &str, pay: &str| {
            let rv = eng.get_cases_snapshot().2[0];
            let b = format!("{{\"id\":\"DEMO-01\",\"action\":\"{}\",\"revision\":{},\"payload\":{}}}", act, rv, pay);
            eng.handle(&mk_post("/api/action", ck, b.as_bytes()))
        };
        if post_act(oc, "manual", "{\"confirmed\":true}").status() != 200 {
            return Err("CE24 setup manual failed".into());
        }
        let fx0 = workflow::fixtures().fixture(CaseId::Demo01);
        let d0 = Workflow::compile_draft(fx0, fx0.sources).map_err(|e| e.message.to_string())?;
        let mut dj = JsonWriter::with_capacity(d0.len() + 32);
        dj.str(&d0);
        let d_json = std::str::from_utf8(&dj.buf).unwrap();
        if post_act(oc, "edit", &format!("{{\"text\":{}}}", d_json)).status() != 200 {
            return Err("CE24 setup edit failed".into());
        }
        for k in ReviewKey::ALL {
            if post_act(oc, "check", &format!("{{\"key\":\"{}\",\"checked\":true}}", k.as_str())).status() != 200 {
                return Err("CE24 setup check failed".into());
            }
        }
        if post_act(oc, "approve", "{\"staffId\":\"RN-D01\"}").status() != 200
            || post_act(ic, "read", "{}").status() != 200
            || post_act(ic, "accept", "{\"staffId\":\"RN-E01\"}").status() != 200
        {
            return Err("CE24 setup advance failed".into());
        }
        let ce24_res = post_act(ic, "read", "{}");
        if ce24_res.status() != 422 {
            return Err(format!("CE24 failed: expected 422 got {}", ce24_res.status()));
        }
    }
    let eval_fxs: Vec<CaseFixture> = workflow::fixtures().cases.iter().filter(|f| f.id.is_eval()).cloned().collect();
    let mut eval_rows = 0usize;
    let grades = [Some(0), Some(1), Some(2), Some(3), None];
    let doc_states: [(&str, Option<i64>, &str); 11] = [
        ("graded", Some(0), "ok"),
        ("graded", Some(1), "ok"),
        ("graded", Some(2), "ok"),
        ("graded", Some(3), "ok"),
        ("no-output", None, ""),
        ("unscorable", None, "ok"),
        ("pending", None, "ok"),
        ("graded", Some(0), ""),
        ("graded", None, "ok"),
        ("no-output", None, "ok"),
        ("unscorable", Some(1), "ok"),
    ];
    for &en in &["model", "template"] {
        for &stop in &[false, true] {
            for &eval_ok in &[true, false] {
                for &(ist, gi, itxt) in &doc_states {
                    for &gc in &grades {
                        for &miss in &[0usize, 1] {
                            let mut entries = vec![None; eval_fxs.len()];
                            let mut rec = EvalRecord::blank(eval_fxs[0].required_count);
                            rec.engine = en.into();
                            rec.evaluator = if eval_ok { "auditor".into() } else { String::new() };
                            rec.model_version = "m1".into();
                            rec.prompt_version = "p1".into();
                            rec.a.status = "complete".into();
                            rec.a.human_minutes = Some(-0.0);
                            rec.b.status = "complete".into();
                            rec.b.human_minutes = Some(1.0);
                            rec.initial.status = ist.into();
                            rec.initial.text = itxt.into();
                            rec.initial.grade = gi;
                            rec.initial.reason = "r".into();
                            rec.confirmed.status = if gc.is_some() { "graded" } else { "pending" }.into();
                            rec.confirmed.text = "c".into();
                            rec.confirmed.grade = gc;
                            rec.confirmed.reason = "r".into();
                            rec.facts = vec!["present".into(); eval_fxs[0].required_count];
                            if miss > 0 && !rec.facts.is_empty() {
                                rec.facts[0] = "missing".into();
                            }
                            if stop {
                                rec.stop_flags = vec!["cross-patient".into()];
                            }
                            entries[0] = Some(EvalEntry::new(1, rec));
                            let sum = Evaluation::summarize(&eval_fxs, &entries, en);
                            let ic = sum.initial.graded + sum.initial.no_output + sum.initial.unscorable + sum.initial.pending;
                            let cc = sum.confirmed.graded + sum.confirmed.no_output + sum.confirmed.unscorable + sum.confirmed.pending;
                            if ic != 10 || cc != 10 {
                                return Err("Eval conservation violated".into());
                            }
                            if (sum.initial.moderate > 0 || sum.confirmed.moderate > 0) && !sum.stop_required {
                                return Err("CE19 converse violated".into());
                            }
                            eval_rows += 1;
                        }
                    }
                }
            }
        }
    }

    // Framing checks CE32
    let mut b1 = b"POST /api/action HTTP/1.1\r\nHost: 127.0.0.1:18764\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\n{}".to_vec();
    if !matches!(parse_http_frame(&mut b1), Err(400)) {
        return Err("CE32 duplicate Content-Length accepted".into());
    }
    let mut b2 = b"POST /api/action HTTP/1.1\r\nHost: 127.0.0.1:18764\r\nTransfer-Encoding: chunked\r\nContent-Length: 2\r\n\r\n{}".to_vec();
    if !matches!(parse_http_frame(&mut b2), Err(400)) {
        return Err("CE32 TE+CL accepted".into());
    }

    let _ = (frame_response, portal_checks);
    Ok((portal_checks, view_checks, rbac_checks, eval_rows))
}

fn dump_drafting_inputs() -> String {
    let fxs = workflow::fixtures();
    let states = Workflow::initial_state();
    let now_ms = ISO8601::now_ms();
    let mut w = JsonWriter::with_capacity(65536);
    w.raw("{\n");
    for (i, cid) in CaseId::ALL.iter().enumerate() {
        let mut st = states[i].clone();
        if fxs.fixture(*cid).scenario == ScenarioKind::Conflict && !st.resolved {
            st = Workflow::apply(&st, *cid, "resolve", &ActionPayload::default(), true, now_ms)
                .expect("resolve conflict");
        }
        let inp = Workflow::drafting_input(*cid, &st).expect("drafting_input");
        w.raw("  ");
        w.str(&inp.case_id);
        w.raw(": ");
        w.obj(|ow| {
            ow.kv_int("schemaVersion", inp.schema_version, true);
            ow.kv_str("caseId", &inp.case_id, false);
            ow.kv_str("shift", &inp.shift, false);
            ow.kv_str("cutoff", &inp.cutoff, false);
            ow.key("sources", false);
            ow.byte(b'[');
            for (si, s) in inp.sources.iter().enumerate() {
                if si > 0 {
                    ow.byte(b',');
                }
                ow.write_source(s);
            }
            ow.byte(b']');
        });
        if i + 1 < CaseId::ALL.len() {
            w.raw(",\n");
        } else {
            w.byte(b'\n');
        }
    }
    w.raw("}\n");
    String::from_utf8(w.buf).unwrap()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut site_dir = PathBuf::from(".");
    let mut verify_out: Option<String> = None;
    let mut dump = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--site" if i + 1 < args.len() => {
                site_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--verify" if i + 1 < args.len() => {
                verify_out = Some(args[i + 1].clone());
                i += 2;
            }
            "--dump-drafting-inputs" => {
                dump = true;
                i += 1;
            }
            _ => i += 1,
        }
    }
    let _ = std::env::set_var("HANDOFF_SITE_DIR", &site_dir);

    if dump {
        print!("{}", dump_drafting_inputs());
        return;
    }

    if let Some(out_path) = verify_out {
        let timer_cnt = verify_timer_256().expect("timer 256");
        let isbar_cnt = verify_isbar_96().expect("isbar 96");
        let (bfs_states, bfs_edges, ce10_rej) = verify_bfs_and_gates().expect("bfs");
        let (p_cnt, v_cnt, r_cnt, eval_cnt) = verify_matrices_and_eval(&site_dir).expect("matrices");
        let mut map = BTreeMap::new();
        map.insert("timerTuples", timer_cnt);
        map.insert("isbarCombos", isbar_cnt);
        map.insert("bfsStates", bfs_states);
        map.insert("bfsEdges", bfs_edges);
        map.insert("ce10Rejected", ce10_rej);
        map.insert("portalLoginMatrix", p_cnt);
        map.insert("viewProjectionMatrix", v_cnt);
        map.insert("rbacActionMatrix", r_cnt);
        map.insert("evalTruthTableRows", eval_cnt);
        let json = format!(
            "{{\n  \"verified\": true,\n  \"timerTuples\": {},\n  \"isbarCombos\": {},\n  \"bfsStates\": {},\n  \"bfsEdges\": {},\n  \"ce10Rejected\": {},\n  \"portalLoginMatrix\": {},\n  \"viewProjectionMatrix\": {},\n  \"rbacActionMatrix\": {},\n  \"evalTruthTableRows\": {},\n  \"ce32FramingChecks\": 2\n}}\n",
            map["timerTuples"], map["isbarCombos"], map["bfsStates"], map["bfsEdges"],
            map["ce10Rejected"], map["portalLoginMatrix"], map["viewProjectionMatrix"],
            map["rbacActionMatrix"], map["evalTruthTableRows"]
        );
        if out_path == "-" {
            print!("{}", json);
        } else {
            if let Some(par) = Path::new(&out_path).parent() {
                let _ = std::fs::create_dir_all(par);
            }
            std::fs::write(&out_path, &json).expect("write verify output");
            print!("{}", json);
        }
        return;
    }

    let out = run_benchmarks(&site_dir);
    println!("{}", out);
}
