mod common;

use common::*;
use handoff_core::{
    database,
    engine::{url_encode, DraftGenerator, DraftResult},
    eval::{EvalEntry, EvalRecord, Evaluation},
    generation, isbar,
    workflow::{ActionPayload, Workflow},
    CaseId, Phase, Portal, ReviewKey, Role,
};

#[test]
fn native_drafts_round_trip_through_the_editor() {
    for id in CaseId::EVAL {
        let initial = Workflow::initial_state();
        let input = Workflow::drafting_input(id, &initial[id.idx()]).unwrap();
        let draft =
            Workflow::compile_draft(Workflow::fixtures().fixture(id), &input.sources).unwrap();
        let parts = isbar::parse(&draft).expect("五個欄位必須均可編輯");
        assert!(parts.iter().all(|part| part.contains('［')));
        assert_eq!(isbar::serialize_owned(&parts), draft);
        assert_eq!(
            isbar::parse(&draft.replace("B｜過去病史", "B｜重要背景")),
            Some(parts)
        );
    }
}

#[test]
fn mixed_long_versions_do_not_merge() {
    let fixtures = &Workflow::fixtures().cases[3..];
    let entries: Vec<_> = fixtures
        .iter()
        .enumerate()
        .map(|(i, fx)| {
            let mut record = EvalRecord::blank(fx.required_count);
            record.engine = "model".into();
            record.model_version = format!("handoff-model-2026-12-{:02}", i + 1);
            record.prompt_version = "prompt-v1".into();
            Some(EvalEntry::new(1, record))
        })
        .collect();
    assert!(Evaluation::summarize(fixtures, &entries, "model").mixed_versions);
}

#[test]
fn unsupported_statements_cannot_be_signed_as_verified() {
    let id = CaseId::Demo01;
    let fx = Workflow::fixtures().fixture(id);
    let draft = Workflow::compile_draft(fx, fx.sources).unwrap();
    let sec = isbar::parse(&draft).unwrap();
    for unsupported in [
        "已安排追蹤。",
        "追蹤。［DEMO-02-S3・v1.0］",
        "追蹤。［DEMO-01-S3・v9.9］",
    ] {
        let mut parts = sec.clone();
        parts[4] = unsupported.into();
        let mut item = Workflow::initial_state()[0].clone();
        item.phase = Phase::Review;
        item.draft = isbar::serialize_owned(&parts);
        item.checks = ReviewKey::ALL.to_vec();
        assert!(Workflow::apply(
            &item,
            id,
            "approve",
            &ActionPayload::default(),
            false,
            1800000000000
        )
        .is_err());
    }
}

#[test]
fn question_can_be_answered_while_revision_is_open() {
    let dir = TempDir::new("return");
    let eng = new_engine(&dir, None, None);
    let (out, inc) = (
        login_cookie(&eng, Role::Outgoing, Portal::Front),
        login_cookie(&eng, Role::Incoming, Portal::Front),
    );
    let id = CaseId::Demo01;
    drive_to_phase(&eng, id, Phase::Receive, &out, &inc, "");
    assert_eq!(post_action(&eng, &inc, id, "read", "{}").status(), 200);
    assert_eq!(
        post_action(&eng, &inc, id, "ask", r#"{"text":"是否待回報？"}"#).status(),
        200
    );
    assert_eq!(post_action(&eng, &inc, id, "revise", "{}").status(), 200);
    let response = eng.handle(&mk_get("/case/DEMO-01", &out, ""));
    assert!(String::from_utf8_lossy(response.body()).contains("是否待回報？"));
    // 交回後等的是重新覆核，不是從頭準備。
    let response = eng.handle(&mk_get("/case/DEMO-01", &inc, ""));
    assert!(String::from_utf8_lossy(response.body()).contains("下一步由交班護理師重新覆核並發布新版"));
    assert_eq!(
        post_action(
            &eng,
            &out,
            id,
            "answer",
            r#"{"id":"DEMO-01-Q1","text":"已標示待回報。"}"#
        )
        .status(),
        200
    );
    assert!(!case_snapshot(&eng, id).read);
    eng.stop();
}

#[test]
fn recalled_version_stops_the_receiver_and_blocked_publications_leave_a_record() {
    let dir = TempDir::new("recall");
    let eng = new_engine(&dir, None, None);
    let (out, inc) = (
        login_cookie(&eng, Role::Outgoing, Portal::Front),
        login_cookie(&eng, Role::Incoming, Portal::Front),
    );
    let id = CaseId::Eval01;
    let page = |cookie: &str, url: &str| {
        String::from_utf8_lossy(eng.handle(&mk_get(url, cookie, "")).body()).into_owned()
    };
    let sign = r#"{"staffId":"RN-D01"}"#;
    let tick = || {
        for key in ReviewKey::ALL {
            let body = format!(r#"{{"key":"{}","checked":true}}"#, key.as_str());
            assert_eq!(post_action(&eng, &out, id, "check", &body).status(), 200);
        }
    };
    drive_to_phase(&eng, id, Phase::Receive, &out, &inc, "");
    assert!(page(&inc, "/case/EVAL-01").contains("起草方式　人工撰寫或帶入來源原文，未採用模型文字"));

    // A receiver who sends the draft back must say why or have asked something.
    let bare = post_action(&eng, &inc, id, "revise", r#"{"text":" "}"#);
    assert_eq!(bare.status(), 422);

    // Only the author may recall, before acceptance and with a reason.
    let why = r#"{"text":"血氧數值與來源不符"}"#;
    assert_eq!(post_action(&eng, &inc, id, "recall", why).status(), 403);
    assert_eq!(post_action(&eng, &out, id, "recall", r#"{"text":"錯"}"#).status(), 422);
    let named = post_action(&eng, &out, id, "recall", r#"{"text":"王小明先生的資料填錯"}"#);
    assert_eq!(named.status(), 422);
    assert_eq!(post_action(&eng, &out, id, "recall", why).status(), 200);
    let state = case_snapshot(&eng, id);
    assert!(state.phase == Phase::Review && state.versions.len() == 1 && state.checks.is_empty());
    assert!(Workflow::valid_stored_case(id, &state));
    assert_ne!(post_action(&eng, &inc, id, "read", "{}").status(), 200);
    let seen = page(&inc, "/case/EVAL-01");
    assert!(seen.contains("交班者已撤回上一版") && seen.contains("血氧數值與來源不符"));
    assert!(seen.contains("第 1 版　已撤回"));

    // An altered reading is refused, kept in the log and hidden from the receiver.
    let wrong = state.draft.replace("SpO₂ 97", "SpO₂ 92");
    assert_ne!(wrong, state.draft);
    let edit = serde_json::json!({ "text": wrong }).to_string();
    assert_eq!(post_action(&eng, &out, id, "edit", &edit).status(), 200);
    tick();
    let revision = eng.get_cases_snapshot().2[id.idx()];
    assert_eq!(post_action(&eng, &out, id, "approve", sign).status(), 422);
    let blocked = case_snapshot(&eng, id);
    let entry = blocked.events.as_slice().last().unwrap();
    assert!(entry.label == handoff_core::BLOCKED && entry.detail.contains("A 欄的生命徵象"));
    // 人工稿沒有起草稿，撤回後改稿就和撤回的那一版比。
    assert!(entry.detail.contains("和第 1 版發布稿比較"));
    assert!(entry.detail.contains("SpO₂ 97") && entry.detail.contains("SpO₂ 92"));
    assert!(entry.actor.is_some() && blocked.versions.len() == 1);
    assert_eq!(eng.get_cases_snapshot().2[id.idx()], revision);
    let log = page(&out, "/history");
    assert!(log.contains("A 欄的生命徵象") && log.matches(" data-stopped").count() == 2);
    assert!(log.contains("（含忘了寫依據）<strong>1</strong> 次") && log.contains("稿 <strong>1</strong> 次"));
    assert!(!page(&inc, "/history").contains("A 欄的生命徵象"));
    assert!(!page(&inc, "/case/EVAL-01").contains("SpO₂ 92"));

    // The corrected text still needs a note, because it equals the recalled version.
    let edit = serde_json::json!({ "text": state.draft }).to_string();
    assert_eq!(post_action(&eng, &out, id, "edit", &edit).status(), 200);
    tick();
    assert_eq!(post_action(&eng, &out, id, "approve", sign).status(), 422);
    let note = r#"{"staffId":"RN-D01","reviewNote":"已逐筆對照 V1 原件，數值相符"}"#;
    assert_eq!(post_action(&eng, &out, id, "approve", note).status(), 200);
    assert!(!page(&inc, "/case/EVAL-01").contains("交班者已撤回上一版"));

    // With a generated draft the log also keeps the changed line, without the name.
    let id = CaseId::Eval02;
    let made = post_action(&eng, &out, id, "generate", r#"{"confirmed":true}"#);
    assert_eq!(made.status(), 200);
    let first = case_snapshot(&eng, id).draft;
    // 多一行空白不是改動。看起來像電話的號碼也不留在紀錄裡。
    let wrong = first.replace("SpO₂ 96 %", "SpO₂ 88 %，王先生陪同，家裡 2345-6789").replacen("\n\nB｜", "\n \n\nB｜", 1);
    assert_ne!(wrong, first);
    let edit = serde_json::json!({ "text": wrong }).to_string();
    assert_eq!(post_action(&eng, &out, id, "edit", &edit).status(), 200);
    for key in ReviewKey::ALL {
        let body = format!(r#"{{"key":"{}","checked":true}}"#, key.as_str());
        assert_eq!(post_action(&eng, &out, id, "check", &body).status(), 200);
    }
    assert_eq!(post_action(&eng, &out, id, "approve", sign).status(), 422);
    let detail = case_snapshot(&eng, id).events.as_slice().last().unwrap().detail.clone();
    assert!(detail.contains("A 欄改前") && detail.contains("SpO₂ 96 %") && detail.contains("SpO₂ 88 %"));
    assert!(detail.contains("〔已遮蔽〕陪同，家裡〔已遮蔽〕") || detail.contains("〔已遮蔽〕陪同，家裡 〔已遮蔽〕"), "{detail}");
    assert!(!detail.contains("王先生") && !detail.contains("2345-6789") && !detail.contains("S 欄改"), "{detail}");
    eng.stop();
}

#[test]
fn a_failed_draft_can_start_from_the_bed_sources_but_a_handwritten_one_cannot() {
    let dir = TempDir::new("source-fill");
    let refuse: DraftGenerator = std::sync::Arc::new(|_, _, _| DraftResult {
        draft: String::new(),
        engine: "n8n-fallback".into(),
        reason: Some("測試停用".into()),
        execution_id: None,
    });
    let eng = new_engine(&dir, Some(refuse), None);
    let out = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let page = |id: CaseId| {
        let url = format!("/case/{}", id.as_str());
        String::from_utf8_lossy(eng.handle(&mk_get(&url, &out, "")).body()).into_owned()
    };
    let begin = r#"{"confirmed":true}"#;
    let button = "帶入本床原文到五欄";

    // A is the hand-written arm. Offering the template there would spoil its timing.
    let by_hand = post_action(&eng, &out, CaseId::Eval02, "manual", begin);
    assert_eq!(by_hand.status(), 200);
    assert!(!page(CaseId::Eval02).contains(button));

    let id = CaseId::Eval01;
    assert!(!page(id).contains(button));
    assert_eq!(post_action(&eng, &out, id, "generate", begin).status(), 200);
    let failed = case_snapshot(&eng, id);
    assert!(failed.manual && failed.draft.is_empty());
    let html = page(id);
    let form = html.split(button).next().unwrap().rsplit("<form").next().unwrap();
    let text = form.split("name=\"draft\" value=\"").nth(1).unwrap().split('"').next().unwrap();
    assert!(text.contains("EVAL-01") && text.contains("SpO₂ 97") && !text.contains("SpO₂ 92"));

    // Autosaved words win over the button that was drawn while the draft was empty.
    let url = format!("/case/{}/action", id.as_str());
    let fill = || {
        let body = format!(
            "revision={}&action=edit&onlyEmpty=yes&draft={}",
            eng.get_cases_snapshot().2[id.idx()],
            url_encode(text)
        );
        let sent = eng.handle(&mk_form(&url, &out, body.as_bytes()));
        assert_eq!(sent.status(), 303);
        sent.header("Location").unwrap().contains("err=")
    };
    let typed = |s: &str| {
        let fields = ["", s, "", "", ""].map(str::to_owned);
        let edit = serde_json::json!({ "text": isbar::serialize_owned(&fields) }).to_string();
        assert_eq!(post_action(&eng, &out, id, "edit", &edit).status(), 200);
    };
    typed("已打的字");
    assert!(fill() && case_snapshot(&eng, id).draft.contains("已打的字"));
    assert!(!page(id).contains(button));
    // Five cleared fields count as empty again.
    typed("");
    assert!(page(id).contains(button) && !fill());

    // The filled text still goes through the four checks and the staff id.
    let sign = r#"{"staffId":"RN-D01"}"#;
    assert_ne!(post_action(&eng, &out, id, "approve", sign).status(), 200);
    for key in ReviewKey::ALL {
        let body = format!(r#"{{"key":"{}","checked":true}}"#, key.as_str());
        assert_eq!(post_action(&eng, &out, id, "check", &body).status(), 200);
    }
    assert!(!page(id).contains(button));
    assert_eq!(post_action(&eng, &out, id, "approve", sign).status(), 200);
    assert!(page(id).contains("起草方式　人工撰寫或帶入來源原文，未採用模型文字"));
    eng.stop();
}

#[test]
fn a_generated_draft_names_the_bed_although_the_drafter_never_sees_it() {
    let dir = TempDir::new("identity");
    // The drafter only knows the case code, as the model and the template do.
    let coded: DraftGenerator = std::sync::Arc::new(|fx, _, _| {
        let full = Workflow::compile_draft(fx, fx.sources).unwrap();
        let mut parts = isbar::parse(&full).unwrap();
        parts[0] = format!("案例 {}。［{0}-P3・v1.0］", fx.id.as_str());
        DraftResult {
            draft: isbar::serialize_owned(&parts),
            engine: "n8n-template".into(),
            reason: None,
            execution_id: None,
        }
    });
    let eng = new_engine(&dir, Some(coded), None);
    let out = login_cookie(&eng, Role::Outgoing, Portal::Front);
    for id in CaseId::EVAL {
        let made = post_action(&eng, &out, id, "generate", r#"{"confirmed":true}"#);
        assert_eq!(made.status(), 200);
        let state = case_snapshot(&eng, id);
        let fx = Workflow::fixtures().fixture(id);
        let expected = Workflow::compile_draft(fx, fx.sources).unwrap();
        assert_eq!(state.draft, expected);
        let bed = fx.bed.replace('床', " 床");
        assert!(isbar::parse(&state.draft).unwrap()[0].contains(&bed), "{bed}");
        assert_eq!(state.details.round.initial, state.draft);
    }
    // Drafts made by the former template service keep an honest label.
    let id = CaseId::Eval01;
    for key in ReviewKey::ALL {
        let body = format!(r#"{{"key":"{}","checked":true}}"#, key.as_str());
        assert_eq!(post_action(&eng, &out, id, "check", &body).status(), 200);
    }
    let signed = post_action(&eng, &out, id, "approve", r#"{"staffId":"RN-D01"}"#);
    assert_eq!(signed.status(), 200);
    let html = eng.handle(&mk_get("/case/EVAL-01", &out, ""));
    assert!(String::from_utf8_lossy(html.body()).contains("起草方式　舊版固定範本"));
    // Text the editor cannot split is left as it came.
    let fx = Workflow::fixtures().fixture(CaseId::Eval01);
    assert_eq!(Workflow::identified(fx, fx.sources, "無法分欄"), "無法分欄");
    eng.stop();
}

#[test]
fn accepted_follow_up_keeps_its_owner_while_the_draft_is_reviewed_again() {
    let dir = TempDir::new("ongoing-owner");
    let eng = new_engine(&dir, None, None);
    let o = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let i = login_cookie(&eng, Role::Incoming, Portal::Front);
    let x = login_cookie(&eng, Role::Executor, Portal::Front);
    let id = CaseId::Eval01;
    let page = |cookie: &str| {
        String::from_utf8_lossy(eng.handle(&mk_get("/case/EVAL-01", cookie, "")).body()).into_owned()
    };
    // Recalled before anyone accepted it. The executor sees the state, not the discussion.
    drive_to_phase(&eng, id, Phase::Receive, &o, &i, &x);
    let why = r#"{"text":"血氧數值與來源不符"}"#;
    assert_eq!(post_action(&eng, &o, id, "recall", why).status(), 200);
    assert!(page(&i).contains("血氧數值與來源不符"));
    let seen = page(&x);
    assert!(seen.contains("交班者已撤回上一版") && !seen.contains("血氧數值與來源不符"));
    assert!(!seen.contains("由原負責人持續追蹤"));

    // Accepted work stays with its owner when a supplement reopens the draft.
    let id = CaseId::Demo01;
    let page = |cookie: &str| {
        String::from_utf8_lossy(eng.handle(&mk_get("/case/DEMO-01", cookie, "")).body()).into_owned()
    };
    drive_to_phase(&eng, id, Phase::Tasks, &o, &i, &x);
    let admin = login_cookie(&eng, Role::Admin, Portal::Back);
    let rev = eng.get_cases_snapshot().2[id.idx()];
    let body = format!("revision={rev}&action=updateSource");
    let sent = eng.handle(&mk_form("/admin/case/DEMO-01/action", &admin, body.as_bytes()));
    assert_eq!(sent.status(), 303);
    assert_eq!(case_snapshot(&eng, id).phase, Phase::Review);
    for cookie in [&i, &x] {
        let seen = page(cookie);
        assert!(seen.contains("第 1 版正在重新核對"));
        assert!(seen.contains("已承接的待辦") && seen.contains("持續追蹤"));
        assert!(!seen.contains("請勿再依該版"));
    }
    assert!(page(&i).contains("第 1 版　重新核對中"));
    eng.stop();
}

#[test]
fn a_blocked_publication_says_so_when_the_log_could_not_be_saved() {
    let dir = TempDir::new("log-failure");
    let eng = new_engine(&dir, None, None);
    let out = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let id = CaseId::Eval01;
    let begin = r#"{"confirmed":true}"#;
    assert_eq!(post_action(&eng, &out, id, "generate", begin).status(), 200);
    let wrong = case_snapshot(&eng, id).draft.replace("SpO₂ 97", "SpO₂ 92");
    let edit = serde_json::json!({ "text": wrong }).to_string();
    assert_eq!(post_action(&eng, &out, id, "edit", &edit).status(), 200);
    for key in ReviewKey::ALL {
        let body = format!(r#"{{"key":"{}","checked":true}}"#, key.as_str());
        assert_eq!(post_action(&eng, &out, id, "check", &body).status(), 200);
    }
    let before = case_snapshot(&eng, id);
    let sign = || {
        let rev = eng.get_cases_snapshot().2[id.idx()];
        let body = format!("revision={rev}&action=approve&staffId=RN-D01");
        let sent = eng.handle(&mk_form("/case/EVAL-01/action", &out, body.as_bytes()));
        sent.header("Location").unwrap().to_owned()
    };
    let db = rusqlite::Connection::open(dir.path().join("handoff-v4.sqlite3")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER hold_state BEFORE UPDATE ON state
         BEGIN SELECT RAISE(ABORT, 'synthetic storage error'); END;",
    )
    .unwrap();
    // 沒有寫成功，就不能說已經留下紀錄。稿件與修訂號維持原樣。
    assert!(sign().contains(&url_encode("但操作紀錄沒有寫成功")));
    assert_eq!(case_snapshot(&eng, id), before);
    db.execute_batch("DROP TRIGGER hold_state;").unwrap();
    assert!(sign().contains(&url_encode("原因已寫進操作紀錄")));
    assert_eq!(case_snapshot(&eng, id).events.as_slice().len(), before.events.as_slice().len() + 1);
    eng.stop();
}

#[test]
fn an_error_found_after_acceptance_is_corrected_and_reread() {
    let dir = TempDir::new("correct");
    let eng = new_engine(&dir, None, None);
    let [out, inc, exe] = [Role::Outgoing, Role::Incoming, Role::Executor]
        .map(|role| login_cookie(&eng, role, Portal::Front));
    let id = CaseId::Eval01;
    let page = |cookie: &str| {
        String::from_utf8_lossy(eng.handle(&mk_get("/case/EVAL-01", cookie, "")).body()).into_owned()
    };
    drive_to_phase(&eng, id, Phase::Tasks, &out, &inc, &exe);
    let accepted = case_snapshot(&eng, id);
    assert!(page(&out).contains("承接後發現錯誤") && !page(&inc).contains("承接後發現錯誤"));
    let why = r#"{"text":"血氧數值與來源不符"}"#;
    for cookie in [&inc, &exe] {
        assert_eq!(post_action(&eng, cookie, id, "recall", why).status(), 403);
    }
    assert_eq!(post_action(&eng, &out, id, "recall", why).status(), 200);
    let open = case_snapshot(&eng, id);
    assert!(open.phase == Phase::Review && open.accepted_by.is_none() && !open.read);
    assert!(Workflow::valid_stored_case(id, &open));
    assert_eq!(open.tasks, accepted.tasks);
    let seen = page(&inc);
    assert!(seen.contains("交班者已撤回上一版") && seen.contains("承接後更正　血氧數值與來源不符"));
    assert!(page(&exe).contains("請勿再依該版交班") && !page(&exe).contains("血氧數值與來源不符"));
    let state = eng.handle(&mk_get("/api/state", &exe, ""));
    assert!(!String::from_utf8_lossy(state.body()).contains("血氧數值與來源不符"));
    // 封存稿留著撤回標記，開始下一輪後也分得出來。
    let kept = database::publications(dir.path(), None).unwrap();
    assert!(kept.len() == 1 && kept[0].recalled);

    for key in ReviewKey::ALL {
        let body = format!(r#"{{"key":"{}","checked":true}}"#, key.as_str());
        assert_eq!(post_action(&eng, &out, id, "check", &body).status(), 200);
    }
    let sign = r#"{"staffId":"RN-D01","reviewNote":"已逐筆對照 V1 原件，數值相符"}"#;
    assert_eq!(post_action(&eng, &out, id, "approve", sign).status(), 200);
    assert_ne!(post_action(&eng, &inc, id, "accept", r#"{"staffId":"RN-E01"}"#).status(), 200);
    assert_eq!(post_action(&eng, &inc, id, "read", "{}").status(), 200);
    assert_eq!(post_action(&eng, &inc, id, "accept", r#"{"staffId":"RN-E01"}"#).status(), 200);
    let again = case_snapshot(&eng, id);
    assert!(again.phase == Phase::Tasks && again.versions.len() == 2 && again.tasks == accepted.tasks);
    let kept = database::publications(dir.path(), None).unwrap();
    let marks: Vec<_> = kept.iter().map(|p| (p.version, p.recalled)).collect();
    assert!(marks.contains(&(1, true)) && marks.contains(&(2, false)), "{marks:?}");
    eng.stop();
}

#[test]
fn downtime_after_a_crash_is_not_counted_as_nursing_time() {
    let dir = TempDir::new("crash-timer");
    let id = CaseId::Eval01;
    let eng = new_engine(&dir, None, None);
    let out = login_cookie(&eng, Role::Outgoing, Portal::Front);
    assert_eq!(post_action(&eng, &out, id, "timer:start", "{}").status(), 200);
    // 不經過正常關閉，等同強制結束。
    std::mem::forget(eng);
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let eng = new_engine(&dir, None, None);
    let state = case_snapshot(&eng, id);
    let timer = state.handoff_timer.unwrap();
    assert!(timer.segment_at.is_none() && timer.active_ms < 1000, "{timer:?}");
    assert!(state.details.timer_gap);
    let last = state.events.as_slice().last().unwrap();
    assert!(last.label == "重新啟動時暫停計時" && last.detail.contains("之後的時間都沒有計入"));
    eng.stop();
}

#[test]
fn a_suspended_template_is_shown_and_closes_the_way_around_it() {
    let dir = TempDir::new("suspended");
    let eng = new_engine(&dir, None, None);
    let out = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let page = |id: CaseId| {
        let url = format!("/case/{}", id.as_str());
        String::from_utf8_lossy(eng.handle(&mk_get(&url, &out, "")).body()).into_owned()
    };
    let begin = r#"{"confirmed":true}"#;
    let drafted = CaseId::Eval01;
    assert_eq!(post_action(&eng, &out, drafted, "generate", begin).status(), 200);
    for key in ReviewKey::ALL {
        let body = format!(r#"{{"key":"{}","checked":true}}"#, key.as_str());
        assert_eq!(post_action(&eng, &out, drafted, "check", &body).status(), 200);
    }
    let abandoned = CaseId::Eval03;
    assert_eq!(post_action(&eng, &out, abandoned, "generate", begin).status(), 200);
    assert_eq!(post_action(&eng, &out, abandoned, "manual", begin).status(), 200);
    assert!(page(abandoned).contains("帶入本床原文到五欄"));

    let db = database::open(dir.path()).unwrap();
    let (model, rules) = (generation::TEMPLATE, generation::RULES);
    database::governance_event(&db, "template", model, rules, "pause", "測試", "admin").unwrap();
    // 已起草的稿一打開就看到停用，不必改完、勾完才知道。
    assert!(page(drafted).contains("起草方式已由管理者停用，不能發布"));
    // 停用前已起草的稿不能發布，操作紀錄查得到這一次。
    let refused = post_action(&eng, &out, drafted, "approve", r#"{"staffId":"RN-D01"}"#);
    assert_eq!(refused.status(), 409);
    let state = case_snapshot(&eng, drafted);
    let last = state.events.as_slice().last().unwrap();
    assert!(state.versions.is_empty() && last.label == handoff_core::BLOCKED);
    assert!(last.detail.contains("此起草版本已停用"));
    // 表單送出時，畫面要說清楚有沒有留下紀錄。
    let body = format!("revision={}&action=approve&staffId=RN-D01", eng.get_cases_snapshot().2[drafted.idx()]);
    let sent = eng.handle(&mk_form("/case/EVAL-01/action", &out, body.as_bytes()));
    assert!(sent.header("Location").unwrap().contains(&url_encode("原因已寫進操作紀錄")));
    // 還沒起草的床直接看到停用，不必按了才知道。
    let html = page(CaseId::Eval02);
    assert!(html.contains("C　固定範本（已停用）") && html.contains("已由管理者停用"));
    assert!(html.contains("B　模型輔助</button>"));
    // 同一套規則整理的原文也一起關掉，畫面和直接送出都一樣。
    let html = page(abandoned);
    assert!(!html.contains("帶入本床原文到五欄") && html.contains("固定範本已停用"));
    let body = format!(
        "revision={}&action=edit&onlyEmpty=yes&draft={}",
        eng.get_cases_snapshot().2[abandoned.idx()],
        url_encode(&state.draft)
    );
    let sent = eng.handle(&mk_form("/case/EVAL-03/action", &out, body.as_bytes()));
    assert!(sent.header("Location").unwrap().contains("err="));
    assert!(isbar::blank(&case_snapshot(&eng, abandoned).draft));
    eng.stop();
}

#[test]
fn the_page_saves_the_same_text_the_check_reads() {
    let dir = TempDir::new("autosave");
    let eng = new_engine(&dir, None, None);
    let out = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let id = CaseId::Eval01;
    assert_eq!(post_action(&eng, &out, id, "generate", r#"{"confirmed":true}"#).status(), 200);
    let draft = case_snapshot(&eng, id).draft;
    // 網頁自動存檔送的是這一條路。手打的代碼和看不見的字元，存進去就要整理好。
    let typed = draft.replacen("［EVAL-01-S3・v1.0］", "[S3]", 1).replacen("SpO₂ 97", "SpO₂ \u{202e}97", 1);
    assert_ne!(typed, draft);
    let save = |text: &str| post_action(&eng, &out, id, "edit", &serde_json::json!({ "text": text }).to_string()).status();
    assert_eq!(save(&typed), 200);
    assert_eq!(case_snapshot(&eng, id).draft, draft);
    // 改過別的字再存一次，也一樣整理。
    assert_eq!(save(&typed.replacen("66 歲", "66  歲", 1)), 200);
    assert_eq!(save(&typed), 200);
    for key in ReviewKey::ALL {
        let body = format!(r#"{{"key":"{}","checked":true}}"#, key.as_str());
        assert_eq!(post_action(&eng, &out, id, "check", &body).status(), 200);
    }
    // 頁面上的字和存好的只差寫法，再存一次不會清掉核對。
    assert_eq!(save(&typed), 200);
    assert_eq!(case_snapshot(&eng, id).checks.len(), ReviewKey::ALL.len());
    assert_eq!(post_action(&eng, &out, id, "approve", r#"{"staffId":"RN-D01"}"#).status(), 200);
    eng.stop();
}

#[test]
fn a_first_handwritten_draft_and_a_repeated_line_are_kept_in_the_log() {
    let dir = TempDir::new("log-content");
    let eng = new_engine(&dir, None, None);
    let out = login_cookie(&eng, Role::Outgoing, Portal::Front);
    let tick = |id: CaseId, skip: Option<ReviewKey>| {
        for key in ReviewKey::ALL.into_iter().filter(|k| Some(*k) != skip) {
            let body = format!(r#"{{"key":"{}","checked":true}}"#, key.as_str());
            assert_eq!(post_action(&eng, &out, id, "check", &body).status(), 200);
        }
    };
    let last = |id: CaseId| case_snapshot(&eng, id).events.as_slice().last().unwrap().detail.clone();
    let sign = r#"{"staffId":"RN-D01"}"#;
    // 第一次人工撰寫、又漏勾核對：原因沒有點名欄位，五欄都要留。
    let id = CaseId::Eval01;
    drive_to_phase(&eng, id, Phase::Review, &out, "", "");
    tick(id, Some(ReviewKey::ALL[0]));
    assert_eq!(post_action(&eng, &out, id, "approve", sign).status(), 422);
    let detail = last(id);
    assert!(detail.contains("人工稿，沒有起草稿可比"));
    assert!(["I", "S", "B", "A", "R"].iter().all(|f| detail.contains(&format!("{f} 欄送出的內容"))), "{detail}");
    // 把原稿的一行重複貼上，多出來的那一行要留下。
    let id = CaseId::Eval02;
    assert_eq!(post_action(&eng, &out, id, "generate", r#"{"confirmed":true}"#).status(), 200);
    let mut parts = isbar::parse(&case_snapshot(&eng, id).draft).unwrap();
    parts[4] = format!("{0}\n{0}", parts[4]);
    let edit = serde_json::json!({ "text": isbar::serialize_owned(&parts) }).to_string();
    assert_eq!(post_action(&eng, &out, id, "edit", &edit).status(), 200);
    tick(id, Some(ReviewKey::ALL[0]));
    assert_eq!(post_action(&eng, &out, id, "approve", sign).status(), 422);
    let detail = last(id);
    assert!(detail.contains("R 欄改前　（無）"), "{detail}");
    assert_eq!(detail.split("R 欄改後").nth(1).unwrap().matches("［EVAL-02-S3").count(), 1, "{detail}");
    eng.stop();
}

#[test]
fn the_receiver_sees_each_difference_with_the_original_and_the_reason() {
    let dir = TempDir::new("differences");
    let eng = new_engine(&dir, None, None);
    let (out, inc) = (
        login_cookie(&eng, Role::Outgoing, Portal::Front),
        login_cookie(&eng, Role::Incoming, Portal::Front),
    );
    let id = CaseId::Eval05;
    assert_eq!(post_action(&eng, &out, id, "generate", r#"{"confirmed":true}"#).status(), 200);
    let mut parts = isbar::parse(&case_snapshot(&eng, id).draft).unwrap();
    assert!(parts[3].contains("清醒可對答"));
    parts[3] = parts[3].replacen("清醒可對答", "嗜睡但叫得醒", 1);
    parts[1].push_str("\n已給予止痛藥。\n待確認　家族病史未記載");
    let edit = serde_json::json!({ "text": isbar::serialize_owned(&parts) }).to_string();
    assert_eq!(post_action(&eng, &out, id, "edit", &edit).status(), 200);
    for key in ReviewKey::ALL {
        let body = format!(r#"{{"key":"{}","checked":true}}"#, key.as_str());
        assert_eq!(post_action(&eng, &out, id, "check", &body).status(), 200);
    }
    let note = "W01 14:50 床邊再評估\\nN01 本班親自給藥\\nQ01 請小夜班向家屬詢問".replace("\\\\", "\\");
    let sign = format!(r#"{{"staffId":"RN-D01","reviewNote":"{note}"}}"#);
    let sent = post_action(&eng, &out, id, "approve", &sign);
    assert_eq!(sent.status(), 200, "{}", String::from_utf8_lossy(sent.body()));
    let page = String::from_utf8_lossy(eng.handle(&mk_get("/case/EVAL-05", &inc, "")).body()).into_owned();
    let shown = page.split("這一版和來源不同的地方").nth(1).expect("差異清單");
    let shown = shown.split("</details>").next().unwrap();
    for text in ["<span>3 處</span>", "清醒可對答", "嗜睡但叫得醒", "依據　14:50 床邊再評估", "已給予止痛藥", "依據　本班親自給藥", "家族病史未記載", "依據　請小夜班向家屬詢問"] {
        assert!(shown.contains(text), "{text}\n{shown}");
    }
    assert!(!shown.contains("請刪除") && !shown.contains("請寫由誰"), "處理提示是寫給交班者的");
    assert!(page.contains("交班者補充，來源沒有記載") && page.contains("來源沒有記載，請先查證"));
    eng.stop();
}

#[test]
fn an_unchanged_draft_sent_back_needs_its_own_line_and_each_altered_line_is_marked() {
    let dir = TempDir::new("kept");
    let eng = new_engine(&dir, None, None);
    let (out, inc) = (
        login_cookie(&eng, Role::Outgoing, Portal::Front),
        login_cookie(&eng, Role::Incoming, Portal::Front),
    );
    let id = CaseId::Eval05;
    assert_eq!(post_action(&eng, &out, id, "generate", r#"{"confirmed":true}"#).status(), 200);
    let mut parts = isbar::parse(&case_snapshot(&eng, id).draft).unwrap();
    parts[1] = parts[1].replacen("能自行飲水", "能自行飲水及進食", 1);
    parts[3].push_str("\n家屬在旁。\n待確認　家族病史未記載");
    let edit = serde_json::json!({ "text": isbar::serialize_owned(&parts) }).to_string();
    assert_eq!(post_action(&eng, &out, id, "edit", &edit).status(), 200);
    let publish = |note: &str| {
        for key in ReviewKey::ALL {
            let body = format!(r#"{{"key":"{}","checked":true}}"#, key.as_str());
            assert_eq!(post_action(&eng, &out, id, "check", &body).status(), 200);
        }
        let body = serde_json::json!({ "staffId": "RN-D01", "reviewNote": note }).to_string();
        let sent = post_action(&eng, &out, id, "approve", &body);
        (sent.status(), String::from_utf8_lossy(sent.body()).into_owned())
    };
    let note = "W01 午餐時在旁看到\nN01 交班時親眼所見\nQ01 請小夜班於 20:00 前向家屬詢問";
    assert_eq!(publish(note).0, 200);
    let page = || String::from_utf8_lossy(eng.handle(&mk_get("/case/EVAL-05", &inc, "")).body()).into_owned();
    // 稿件裡逐行標出，不必往下找清單。
    let shown = page();
    let papers = shown.matches("isbar-paper").count();
    for mark in ["這一行有些字和來源不同", "交班者補充，來源沒有記載", "來源沒有記載，請先查證"] {
        assert_eq!(shown.matches(mark).count(), papers, "{mark}");
    }
    assert_eq!(shown.matches("class=\"unsourced\"").count(), 3 * papers);
    // 交回後一個字都沒改，舊的依據照貼不算回應。
    assert_eq!(post_action(&eng, &inc, id, "revise", r#"{"text":"過敏欄請再查一次"}"#).status(), 200);
    let (status, told) = publish(note);
    assert!(status == 422 && told.contains("另寫一行「保留」"), "{told}");
    assert_eq!(publish(&format!("{note}\n保留 過敏欄已再查過原件")).0, 200);
    assert!(page().contains("交回後沒有改稿，交班者的依據「過敏欄已再查過原件」"));
    eng.stop();
}
