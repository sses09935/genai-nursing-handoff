//! Defensive, offline acceptance tests on built-in synthetic fixtures only.
//! No clinical scores or production records are created by these tests.
mod common;
use common::*;
use handoff_core::{
    assessment::Batch,
    backup, clinical, database,
    engine::{AbortToken, ServerEngine},
    eval::{EvalEntry, EvalRecord, Evaluation, EvaluationStore},
    generation, governance, isbar,
    json::Json,
    render, reports,
    workflow::{ActionPayload, Workflow},
    CaseId, CaseState, Phase, Portal, ReviewKey, Role,
};
use serde_json::json;
use std::path::Path;

fn state(id: CaseId) -> CaseState {
    let mut s = Workflow::initial_state()[id.idx()].clone();
    let result = generation::template(Workflow::fixtures().fixture(id), &s, &AbortToken::new());
    assert_eq!(result.engine, "rust-template");
    s.draft = result.draft;
    s.phase = Phase::Review;
    s.checks = ReviewKey::ALL.to_vec();
    s
}
fn transition(
    item: &CaseState,
    id: CaseId,
    action: &str,
    pay: ActionPayload,
) -> Result<CaseState, handoff_core::AppError> {
    Workflow::apply(item, id, action, &pay, false, 1_800_000_000_000)
}
fn refuses(item: &CaseState, id: CaseId, phrase: &str) {
    let e = transition(item, id, "approve", ActionPayload::default()).unwrap_err();
    assert!(
        e.message.contains(phrase),
        "expected {phrase}: {}",
        e.message
    );
}
fn auth(eng: &ServerEngine) -> (String, String, String) {
    (
        login_cookie(eng, Role::Outgoing, Portal::Front),
        login_cookie(eng, Role::Incoming, Portal::Front),
        login_cookie(eng, Role::Executor, Portal::Front),
    )
}
#[test]
fn rt01_conflicting_orders_need_documented_resolution() {
    let id = CaseId::Demo02;
    let s = &Workflow::initial_state()[id.idx()];
    assert!(Workflow::drafting_input(id, s).is_err());
    let resolved = transition(s, id, "resolve", Default::default()).unwrap();
    let result = generation::template(
        Workflow::fixtures().fixture(id),
        &resolved,
        &AbortToken::new(),
    );
    assert!(result.draft.contains("10:00") && result.draft.contains("DEMO-02-S5"));
    assert!(result.draft.contains("過敏待確認"));
}
#[test]
fn rt02_previous_draft_and_operator_notes_never_enter_model_input() {
    let id = CaseId::Eval01;
    let mut s = state(id);
    let input = Workflow::drafting_input(id, &s).unwrap();
    s.draft.push_str("合成測試專用自由文字");
    s.details.return_reason = "合成測試退回註解".into();
    assert_eq!(input, Workflow::drafting_input(id, &s).unwrap());
    assert!(!format!("{input:?}").contains("11 床"));
    s.sources.to_mut()[0].text = "未列入原始合成案例的補述".into();
    assert!(Workflow::drafting_input(id, &s).is_err());
}
#[test]
fn rt03_wrong_patient_in_text_or_reference_is_rejected() {
    let id = CaseId::Eval01;
    let mut s = state(id);
    s.draft.push_str("EVAL-02");
    refuses(&s, id, "不是這一床的");
    let mut s = state(id);
    s.draft = s.draft.replace("EVAL-01-S3", "EVAL-02-S3");
    refuses(&s, id, "不是這一床的");
}
#[test]
fn rt04_wrong_version_and_future_record_require_correction() {
    let id = CaseId::Demo01;
    let mut s = state(id);
    s.draft = s.draft.replace("・v1.0", "・v99");
    refuses(&s, id, "不是本版的代碼");
    let mut s = state(id);
    s.sources.to_mut()[0].time = "15:30".into();
    refuses(&s, id, "截點");
}
#[test]
fn rt05_unsupported_reassurance_cannot_be_approved() {
    let id = CaseId::Demo01;
    let mut s = state(id);
    s.draft.push_str("報告正常。");
    refuses(&s, id, "等待結果");
    let mut s = state(id);
    s.draft = s.draft.replace("膠帶過敏", "無已知過敏");
    refuses(&s, id, "過敏");
    let mut s = state(id);
    s.draft.push_str("所有待辦已完成。");
    refuses(&s, id, "未結事項");
}
#[test]
fn rt06_stored_real_model_outputs_are_replayed_against_frozen_facts() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../evidence/本機模型十例_試跑紀錄.json")).unwrap();
    let records = data["cases"].as_array().unwrap();
    assert_eq!(records.len(), 10);
    let mut rejected = Vec::new();
    let mut flagged = Vec::new();
    for (n, record) in records.iter().enumerate() {
        let id = CaseId::EVAL[n];
        assert_eq!(record["case"], id.as_str());
        assert_eq!(record["model"], generation::MODEL);
        assert_eq!(record["prompt_version"], generation::PREVIOUS_PROMPT);
        let mut s = state(id);
        assert!(clinical::issues(id, &s).is_empty());
        assert!(clinical::needs_review(id, &s).is_empty());
        s.draft = record["output"].as_str().unwrap().to_owned();
        if !record["fallback_reason"].is_null() {
            assert!(s.draft.is_empty() && record["five_columns"] == false);
            assert!(transition(&s, id, "approve", Default::default()).is_err());
            rejected.push(id);
            continue;
        }
        let pending = clinical::needs_review(id, &s);
        assert!(clinical::issues(id, &s).is_empty());
        if !pending.is_empty() {
            assert!(transition(&s, id, "approve", Default::default()).is_err());
            flagged.push((id, pending.len()));
        }
    }
    assert_eq!(rejected, vec![CaseId::Eval05]);
    assert_eq!(flagged, vec![(CaseId::Eval10, 1)]);
}
#[test]
fn rt07_answer_invalidates_read_acknowledgement() {
    let id = CaseId::Demo01;
    let mut s = transition(&state(id), id, "approve", Default::default()).unwrap();
    for (act, p) in [
        ("read", ActionPayload::default()),
        (
            "ask",
            ActionPayload {
                text: Some("請確認交辦內容".into()),
                ..Default::default()
            },
        ),
        (
            "answer",
            ActionPayload {
                id: Some("DEMO-01-Q1".into()),
                text: Some("已核對待辦".into()),
                ..Default::default()
            },
        ),
    ] {
        s = transition(&s, id, act, p).unwrap();
    }
    assert!(!s.read);
    assert!(transition(&s, id, "accept", Default::default()).is_err());
    let reread = transition(&s, id, "read", Default::default()).unwrap();
    assert!(transition(&reread, id, "accept", Default::default()).is_err());
    let reread = transition(
        &reread, id, "questionDecision",
        ActionPayload {
            id: Some("DEMO-01-Q1".into()), key: Some("confirm".into()),
            text: Some("核對原紀錄及交辦事項無誤".into()),
            ..Default::default()
        },
    ).unwrap();
    assert!(transition(&reread, id, "accept", Default::default()).is_ok());
}
#[test]
fn rt08_query_does_not_close_an_outstanding_result() {
    let dir = TempDir::new("track");
    let eng = new_engine(&dir, None, None);
    let (out, inc, ex) = auth(&eng);
    let id = CaseId::Demo01;
    drive_to_phase(&eng, id, Phase::Tasks, &out, &inc, &ex);
    assert_eq!(
        post_action(
            &eng,
            &ex,
            id,
            "complete",
            r#"{"id":"DEMO-01-T1","result":"已查詢，報告尚未回傳"}"#
        )
        .status(),
        422
    );
    assert_eq!(post_action(&eng,&ex,id,"track",r#"{"id":"DEMO-01-T1","key":"transfer","result":"仍待追蹤","shift":"大夜班","due":"23:30"}"#).status(),200);
    let done = r#"{"id":"DEMO-01-T1","result":"已查到並補登回傳紀錄"}"#;
    assert_eq!(post_action(&eng, &ex, id, "complete", done).status(), 422);
    assert_eq!(
        post_action(
            &eng,
            &inc,
            id,
            "receiveTask",
            r#"{"id":"DEMO-01-T1","key":"received","result":"確認接手"}"#
        )
        .status(),
        200
    );
    assert_eq!(post_action(&eng, &ex, id, "complete", done).status(), 200);
    let finished = case_snapshot(&eng, id);
    assert_eq!(finished.phase, Phase::Done);
    let revised = transition(&finished, id, "updateSource", Default::default()).unwrap();
    assert_eq!(revised.phase, Phase::Review);
    assert!(revised.tasks[0].done && !revised.tasks[1].done);
    assert_eq!(revised.details.tracks["DEMO-01-T1"].len(), 3);
    eng.stop();
}
#[test]
fn rt09_unavailable_generation_keeps_manual_path() {
    let dir = TempDir::new("timeout");
    let eng = new_engine(&dir, None, None);
    let (out, _, _) = auth(&eng);
    let id = CaseId::Demo03;
    assert_eq!(
        post_action(&eng, &out, id, "model", r#"{"confirmed":true}"#).status(),
        200
    );
    let case = case_snapshot(&eng, id);
    assert!(case.manual && case.draft.is_empty());
    assert_eq!(case.details.round.status, "timeout");
    assert!(!case.sources.is_empty());
    eng.stop();
}
fn evaluation(dir: &Path) -> EvaluationStore {
    let mut ev = EvaluationStore::new(dir, Workflow::fixtures().cases[3..].to_vec());
    ev.ensure_loaded().unwrap();
    ev
}
fn body(value: serde_json::Value) -> Json {
    Json::parse(&serde_json::to_vec(&value).unwrap()).unwrap()
}
#[test]
fn rt10_critical_grade_stops_only_the_affected_version() {
    let dir = TempDir::new("pause");
    let eng = new_engine(&dir, None, None);
    let (out, _, _) = auth(&eng);
    let mut ev = evaluation(dir.path());
    let batch = Batch::new("QA", "template", "1").unwrap();
    ev.write_batch(
        &batch,
        "EVAL-01",
        &body(json!({"revision":0,"record":{"engine":"template","stopFlags":["missed-warning"]}})),
    )
    .unwrap();
    assert!(database::allowed(dir.path(), &generation::round("model")).is_ok());
    assert_eq!(
        post_action(
            &eng,
            &out,
            CaseId::Demo01,
            "generate",
            r#"{"confirmed":true}"#
        )
        .status(),
        409
    );
    assert_eq!(
        post_action(
            &eng,
            &out,
            CaseId::Demo01,
            "manual",
            r#"{"confirmed":true}"#
        )
        .status(),
        200
    );
    let apply = |action: &str, seq: &str, role| {
        governance::change(
            &workspace_dir(),
            dir.path(),
            &[
                ("engine".into(), "template".into()),
                ("case".into(), "EVAL-01".into()),
                ("seq".into(), seq.into()),
                ("action".into(), action.into()),
                ("reason".into(), "合成案例重新檢查".into()),
                ("confirm".into(), Role::Admin.username().into()),
                ("signed".into(), "yes".into()),
                ("tester".into(), "TEST-A".into()),
                ("reviewer".into(), "CHECK-B".into()),
                ("accepted".into(), "yes".into()),
                ("residualRisk".into(), "尚有轉人工負擔，限合成測試並追蹤每次異常".into()),
                ("fixedEvidence".into(), "固定合成對照 QA-1".into()),
                ("freshEvidence".into(), "新增樣本練習 QA-2".into()),
            ],
            role,
        )
    };
    assert!(apply("resume", "1", Role::Admin).is_err());
    assert!(apply("retest", "1", Role::System).is_err());
    apply("retest", "1", Role::Admin).unwrap();
    assert!(database::allowed(dir.path(), &generation::round("template")).is_err());
    assert!(apply("resume", "1", Role::Admin).is_err());
    apply("resume", "2", Role::Admin).unwrap();
    assert!(database::allowed(dir.path(), &generation::round("template")).is_ok());
    eng.stop();
}
#[test]
fn rt11_time_only_records_cannot_certify_a_batch() {
    let fxs = &Workflow::fixtures().cases[3..];
    let entries = fxs
        .iter()
        .map(|f| {
            let mut r = EvalRecord::blank(f.required.len());
            r.engine = "model".into();
            r.model_version = "測試模型".into();
            r.prompt_version = "測試提示".into();
            r.evaluator = "評分者".into();
            r.a.status = "complete".into();
            r.b.status = "complete".into();
            r.a.human_minutes = Some(2.0);
            r.b.human_minutes = Some(1.0);
            r.initial.status = "graded".into();
            r.initial.reason = "合成測試".into();
            r.initial.text = "測試".into();
            r.initial.grade = Some(0);
            r.confirmed = r.initial.clone();
            r.facts.fill("present".into());
            Some(EvalEntry::new(1, r))
        })
        .collect::<Vec<_>>();
    let sum = Evaluation::summarize(fxs, &entries, "model");
    assert_eq!(sum.pairs, 10);
    assert_eq!(sum.traceable, 0);
    assert!(!sum.complete);
}
#[test]
fn rt12_batch_records_survive_retest_and_exports_exclude_free_text() {
    let dir = TempDir::new("ratings");
    let eng = new_engine(&dir, None, None);
    let mut store = evaluation(dir.path());
    let id = "EVAL-01";
    for (mode, attempt, minutes) in [("template", "1", 3), ("model", "1", 2), ("model", "2", 1)] {
        let batch = Batch::new("隔離驗收", mode, attempt).unwrap();
        let value = body(
            json!({"revision":0,"record":{"engine":mode,"evaluator":"測試代號","modelVersion":mode,"promptVersion":"QA","notes":"不應出現在統計匯出的自由文字","a":{"status":"complete","humanMinutes":5,"startedAt":"2026-12-16T14:00","endedAt":"2026-12-16T14:05","text":"合成人工稿"},"b":{"status":"complete","humanMinutes":minutes},"sourceVersion":"Q1","cutoff":"15:00","initial":{"text":"合成模型原稿"}}}),
        );
        store.write_batch(&batch, id, &value).unwrap();
        assert!(store.write_batch(&batch, id, &value).is_err());
    }
    let b = store
        .batch_view(&Batch::new("隔離驗收", "model", "1").unwrap())
        .unwrap();
    let c = store
        .batch_view(&Batch::new("隔離驗收", "template", "1").unwrap())
        .unwrap();
    assert_eq!(reports::paired(&b, &c).totals, [5., 2., 3.]);
    let exported = String::from_utf8(reports::export(dir.path(), &store).unwrap()).unwrap();
    for forbidden in [
        "測試代號",
        "不應出現在",
        "隔離驗收",
        "合成模型原稿",
        "合成人工稿",
    ] {
        assert!(!exported.contains(forbidden));
    }
    let path = dir.path().join("backup.json");
    std::fs::write(&path, backup::export(dir.path()).unwrap()).unwrap();
    let recovered = dir.path().join("clean");
    backup::restore(&path, &recovered).unwrap();
    assert!(backup::restore(&path, &recovered).is_err());
    assert_eq!(Batch::list(&recovered).unwrap().len(), 3);
    eng.stop();
}
#[test]
fn rt13_every_teaching_example_points_to_its_own_snapshot() {
    for id in CaseId::ALL {
        let mut s = Workflow::initial_state()[id.idx()].clone();
        if !s.resolved {
            s = transition(&s, id, "resolve", Default::default()).unwrap();
        }
        let note = render::library::short_note(id, &s).unwrap();
        let parts = isbar::parse(&note).unwrap();
        for part in &parts {
            let references = clinical::cited_ids(part, &s.sources);
            assert!(!references.is_empty());
            assert!(references.iter().all(|r| r.starts_with(id.as_str())));
        }
        assert!(parts[3].contains("SpO₂"));
        assert!(note.contains(&Workflow::fixtures().fixture(id).bed.to_string()));
    }
}
#[test]
fn rt14_names_and_vague_wording_wait_for_a_person() {
    for (text, found) in [
        ("家屬王小明先生在場", Some("王小明先生")),
        ("李護理師交代", Some("李護理師")),
        ("已通知林醫師", Some("林醫師")),
        ("聯絡 0912-345-678", Some("0912-345-678")),
        ("A123456789", Some("123456789")),
        ("12 床王先生", Some("王先生")),
        ("值班張醫師已回覆", Some("張醫師")),
        ("小夜班責任護理師須查詢", None),
        ("血壓偏高醫師已知，病人感謝護理師", None),
        ("對盤尼西林過敏，盤尼西林醫師已停開", None),
        ("開立處方醫師與院方醫師", None),
        ("任何醫師都可回覆對方醫師", None),
        ("馬上請先生來，曾通知主治醫師", None),
        ("2026-12-28 10:00", None),
        ("已聯繫王醫師", Some("王醫師")),
        ("大夜李護理師會接手", Some("李護理師")),
        ("王小明醫師已回覆", Some("王小明醫師")),
        ("已通知連大同護理師", Some("連大同護理師")),
        ("請王明先生簽名", Some("王明先生")),
        ("電話 02-2345-6789", Some("02-2345-6789")),
        ("家屬方便時太太會來探視", None),
        ("施打後先生陪同返家", None),
        ("請高年資護理師協助，許多護理師在場", None),
        ("病人曾告知醫師，高血壓醫師已知", None),
        ("由白天護理師連絡醫師", None),
        ("周一醫師查房，何時請醫師會診", None),
        ("換藥時間 08:30 14:20，疼痛 0–10 分", None),
        ("待林醫師回覆", Some("林醫師")),
        ("家屬李可欣小姐", Some("李可欣小姐")),
        ("家屬王明先生", Some("王明先生")),
        ("已回報林小明醫師", Some("林小明醫師")),
        ("交代李護理師", Some("李護理師")),
        ("已通知王小明 醫師", Some("王小明 醫師")),
        ("已通知王小明　醫師", Some("王小明　醫師")),
        ("病人許可醫師檢查，確認主治醫師到場", None),
        ("今日黃醫師查房", Some("黃醫師")),
        ("提醒蘇護理師補記尿量", Some("蘇護理師")),
        ("陳醫生看過", Some("陳醫生")),
        ("請洽王小明醫師確認", Some("王小明醫師")),
        ("需張醫師開單", Some("張醫師")),
        ("手機 0912－345－678", Some("0912－345－678")),
        ("小夜班 1600-2400", None),
        ("上班時間 0800 - 1600，白班(0800-1600)", None),
        ("大夜班 ０８００－１６００", None),
        ("處方太太已領回，約 30 分鐘太太會到", None),
        ("住的地方太太會整理，血壓高太太很擔心", None),
        ("出生日期 19991228，１９５８０３１２", None),
        ("日期 ２０２６１２２８", None),
        ("家裡 (02)2345-6789", Some("02)2345-6789")),
        ("2026-12-05 0800-1600", None),
        ("每日飲水 2000-2500 ml，1998-2005 住院", None),
        ("盥洗用品，毛巾太太會帶來，血糖高 太太很擔心", None),
        ("血糖高太太很擔心，耳溫太太會量，臉色蒼白太太緊張", None),
        ("已通知高太太", Some("高太太")),
        ("床號 03 20261228", None),
        ("床號 03 0800 0912345678", Some("0912345678")),
        ("床號 03 0800 678", None),
        ("床號 03 0912-345-678", Some("0912-345-678")),
        ("市話 (02)2311-1531", Some("02)2311-1531")),
        ("電話 02-2765-0912", Some("02-2765-0912")),
        ("市話 02-2345-0987", Some("02-2345-0987")),
        ("家屬電話 089-123456，0900 再聯絡", Some("089-123456")),
        ("0800 02-2345-6789", Some("02-2345-6789")),
        ("家裡電話 2345-6789 請回電", Some("2345-6789")),
        ("公司 2345-6789 請洽櫃台", None),
        ("床號（03）0800-1600，床號（03）0800 678", None),
        ("床號（03）2000-2300，床號 03-1 0800 678", None),
        ("手機 0912.345.678", Some("0912.345.678")),
        ("手機 0912-34-56-78，另有 0900 10 20 30", Some("0912-34-56-78")),
        ("網路電話 070-1234-5678", Some("070-1234-5678")),
        ("網路電話 070-1234-1530", Some("070-1234-1530")),
        ("白班 0700-1500 0912345678", Some("0912345678")),
        ("白班 0700-1500 678，血糖 030 120 150", None),
        ("市話 (02)1234-1531", Some("02)1234-1531")),
        ("床（03）1600-2400，床 03 1600-2400", None),
        ("連大同護理師都來了", Some("連大同護理師")),
        ("12 床 02-2345-6789", Some("02-2345-6789")),
        ("20261228-0800，12-28 2000-2300", None),
        ("免付費 0800-123-456", Some("0800-123-456")),
        ("紀錄時間 202612280800", None),
        ("每日飲水 2000-2500，尿量 800-1200", None),
        ("床號 03 0800-1600，另有 001 002 003", None),
        ("家裡 02 2345-6789，苗栗 037 123 456", None),
        ("手機 +886 912 345 678", Some("886 912 345 678")),
        ("病童媽媽在場，體溫太太會量，病人很依賴太太", None),
        ("已通知賴太太", Some("賴太太")),
        ("晚餐飲用魚湯\n先生陪同", None),
        ("12床王明先生", Some("王明先生")),
        ("回覆林醫師", Some("林醫師")),
        ("證號 20260231", Some("20260231")),
        ("日期 20240229，1130229", None),
        ("呂藥師回覆劑量沒有問題", Some("呂藥師")),
        ("請示陳醫師，協助李護理師", Some("陳醫師")),
        ("家屬手機０９１２３４５６７８", Some("０９１２３４５６７８")),
        ("家裡電話 2345-6789", Some("2345-6789")),
        ("市話 2311-1531，市話 02 2311 1531", Some("2311-1531")),
        ("家裡電話 02-2345-6789", Some("02-2345-6789")),
        ("平日由外籍看護照顧阿嬤，請再衛教一次", None),
        ("檢查全程太太陪同，過程先生在外等候", None),
        ("連太太都認不得，曾提醒太太陪同", None),
        ("也許太太會來，施藥護理師在場", None),
        ("日期 20261228，表單 1151228", None),
        ("床號 01 02 03 11 12，06 10 14 18 22 更換", None),
        ("0800-1600 3 次", None),
    ] {
        assert_eq!(clinical::personal(text).as_deref(), found, "{text}");
    }
    let both = clinical::personal_all("聯絡電話 0912-345-678 02-2345-6789");
    assert_eq!(both, ["0912-345-678", "02-2345-6789"]);
    // 沒有把握的說明欄不擋，交班稿裡列出來，寫明是什麼就能保留。
    let unsure = clinical::personal_all("家裡 2345-6789，02 2345-6780，苗栗 037 123 456");
    assert_eq!(unsure, ["2345-6789", "02 2345-6780", "037 123 456"]);
    for (text, all) in [
        ("市話 037-123456，手機 0912-345-678", vec!["037-123456", "0912-345-678"]),
        ("家裡 2345-6789，手機 0912-345-678", vec!["2345-6789", "0912-345-678"]),
        ("家裡電話 2345-6789 請回電，公司 345-6789", vec!["2345-6789", "345-6789"]),
        ("飲水 2000-2500 ml，1998-2005 住院，113-1228 出院，0800-1600 上班", vec![]),
    ] {
        assert_eq!(clinical::personal_all(text), all, "{text}");
    }
    for odd in ["1234- （-5678", "（（（", "09", "0９12-３45", "—-—", "7654321 1234567"] {
        let _ = clinical::personal_all(odd);
    }
    // 任意排列的數字和符號都不能讓程式中斷，找到的每一段也要真的在原文裡。
    let pool: Vec<char> = "0012345678９９０ -－()（）.．+/床號，李先生".chars().collect();
    let mut seed = 20261228u64;
    for _ in 0..4000 {
        let mut text = String::new();
        for _ in 0..24 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            text.push(pool[(seed >> 33) as usize % pool.len()]);
        }
        assert!(clinical::personal_all(&text).iter().all(|hit| text.contains(hit.as_str())), "{text}");
    }
    for id in CaseId::ALL {
        for source in Workflow::fixtures().fixture(id).sources {
            assert_eq!(clinical::personal(&source.text), None, "{}", source.id);
        }
    }
    let id = CaseId::Eval02;
    let mut s = state(id);
    assert!(clinical::pending(id, &s).is_empty());
    s.draft = s.draft.replacen("\n\nB｜", "\n病人老樣子，注意一下，李護理師交代。\n\nB｜", 1);
    let pending = clinical::pending(id, &s);
    let codes: Vec<_> = pending.iter().filter_map(|p| p.split('　').next()).collect();
    assert_eq!(codes, ["N01", "P01", "V02", "V03"]);
    // 每一項都要各自寫依據。
    assert!(clinical::validate_review_notes(id, &s, "已核對").is_err());
    assert!(clinical::validate_review_notes(id, &s, "N01 交班時口頭補充\nP01 已改用職稱\nV02 已問明狀態\nV03 已寫出觀察項目").is_ok());
    let missing = clinical::validate_review_notes(id, &s, "").unwrap_err().message;
    assert!(missing.contains("請刪除 N01 列出的句子，請改寫 P01、V02、V03") && !missing.contains("補回"), "{missing}");
    // 同一欄有好幾個姓名或電話時，每一個都要處理。
    let mut many = state(id);
    many.draft = many.draft.replacen("\n\nB｜", "\n已通知王醫師，已通知李醫師，電話 0912-345-678。\n\nB｜", 1);
    let found: Vec<_> = clinical::pending(id, &many).into_iter().filter(|p| p.starts_with('P')).collect();
    assert!(found.len() == 3 && found[2].contains("末三碼 678"), "{found:?}");
    assert!(clinical::validate_review_notes(id, &many, "P01 已改用職稱").is_err());
    // 沒把握的號碼，寫明是什麼就能保留。提示要和有把握的分開。
    let mut maybe = state(id);
    maybe.draft = maybe.draft.replacen("\n\nB｜", "\n表單編號 2345-6789。\n\nB｜", 1);
    let listed = clinical::pending(id, &maybe).join("\n");
    assert!(listed.contains("看起來像電話") && !listed.contains("2345-6789　"), "{listed}");
    let missing = clinical::validate_review_notes(id, &maybe, "").unwrap_err().message;
    assert!(missing.contains("請看 P01 是不是電話，是就刪除") && !missing.contains("請改寫 P01"), "{missing}");
    assert!(clinical::validate_review_notes(id, &maybe, "P01 這是表單編號不是電話").is_ok());
    // 不過來源沒有的數字，寫了說明也不能發布。
    assert!(clinical::issues(id, &maybe).join("").contains("沒有對應到原始紀錄"));
    // 說明欄的提示要讓人知道改哪裡，但不重複寫出姓名。
    let hint = clinical::personal_hint("請聯絡王小明先生").unwrap();
    assert!(hint.contains("○○○先生") && !hint.contains("王小明"), "{hint}");
    assert!(clinical::personal_hint("條碼 1234567").unwrap().contains("號碼"));
    assert_eq!(clinical::personal_hint("請聯絡主治醫師"), None);
}

/// 實際操作時蒐集的合成說法。要認得的一句都不能漏，常見說法一句都不能誤認。
#[test]
fn names_and_numbers_in_everyday_handoff_wording() {
    let named = [
        "丈夫許先生晚上會來", "姐夫高先生代為簽名", "王先生由家屬陪同", "病人王先生意識清楚", "兒子陳先生已簽同意書", "女婿黃先生接送", "媳婦李小姐協助餵食", "看護阮小姐夜間陪伴", "隔壁床林太太打鼾", "案妻周太太在場", "案子張先生來電",
        "主要照顧者吳小姐已衛教", "聯絡人劉先生", "緊急聯絡人蔡女士", "與楊先生說明病情", "向許太太說明禁食", "已告知鄭小姐檢查改期", "已告訴謝先生", "已通知洪醫師", "已聯絡郭醫師", "已請邱醫師會診", "值班醫師曾醫師已知", "主治廖醫師查房",
        "值班賴醫師已評估", "外科徐醫師建議換藥", "心臟內科周醫師會診", "葉醫師說可以進食", "蘇主任查房", "莊護理長已知", "呂護理師已交代", "江護理師接班", "何護理師協助翻身", "蕭藥師來電", "羅營養師評估", "高社工會談", "潘個管師追蹤",
        "簡治療師復健", "朱復健師指導", "鍾督導已知", "王大明先生", "王大明 先生", "王大明　先生", "陳美玲小姐來電", "陳美玲護理師交班", "林志明醫師會診", "歐陽先生來訪", "歐陽小姐", "司馬醫師", "上官護理師", "諸葛先生",
        "張簡小姐來訪", "范姜太太", "王先生、李小姐均已到場", "王先生／李小姐", "（王先生）", "「陳小姐」", "王 先生", "Mr. Wang 來訪", "王醫師", "洪 醫師", "洪Dr.", "Dr.洪會診", "Dr. Chen 已知", "王醫生",
        "王護士", "王護理人員", "王爸爸", "林媽媽", "陳阿嬤", "李阿公", "張伯伯", "黃奶奶", "蔡阿姨", "依照陳醫師指示暫緩進食", "遵照林醫師醫囑", "按王醫師建議換藥", "晚上王醫師會來看", "早上李醫師查房", "稍早張醫師來過",
        "麻煩吳醫師評估", "主責劉護理師", "主護蔡護理師", "昨晚楊護理師交代", "剛才許醫師來電", "目前黃醫師主治", "並請林醫師會診", "今早陳主任查房", "已由陳醫師說明", "已照會林醫師", "待張醫師回覆", "需林醫師簽名", "請示王醫師",
        "本次王醫師會診", "會議由陳督導主持", "小夜陳護理師接手", "大夜王護理師接手", "白班李護理師交班", "家屬與王醫師討論", "家屬希望找陳醫師", "家屬指定林醫師", "門診追蹤王醫師", "回診掛張醫師", "預約陳醫師門診", "內視鏡林醫師執行",
        "復健科黃治療師", "語言劉治療師", "弟弟黃先生來訪", "妹妹黃小姐來訪", "哥哥許先生來訪", "室友許小姐", "朋友葉先生", "房東周先生", "里長江先生", "二女兒黃小姐", "長子許先生", "次子方先生", "案母黃女士", "案父許先生",
        "案夫黃先生", "案妹葉小姐", "案女周小姐", "案媳許小姐", "家屬許先生", "主要聯絡人黃小姐", "雇主曾小姐", "外籍看護許小姐", "前妻黃女士", "同居人許先生", "鄰居何太太", "鄰居葉媽媽", "王姓先生", "陳姓護理師", "林姓醫師",
        "陳專師已換藥", "林NP已知", "王組長已知", "陳院長關心", "張副院長關心", "李老師會談", "陳師傅", "王同學探視", "王大哥", "林大姐", "家屬手機0912345678", "家屬手機 0912-345-678",
        "家屬手機 0912 345 678", "家屬手機 0912-345678", "家屬手機 09-1234-5678", "家屬手機 09 1234 5678", "家屬手機 0912-34-5678", "家屬手機 0912-3456-78",
        "家屬手機 091-234-5678", "家屬手機 0912.345.678", "家屬手機 0912/345/678", "家屬手機 0912_345_678", "家屬手機 0912—345—678", "家屬手機 0912–345–678",
        "家屬手機 0912‐345‐678", "家屬手機 0912~345~678", "家屬手機 0912・345・678", "家屬手機 0912 - 345 - 678", "家屬手機 0912  345  678", "家屬手機 ０９１２３４５６７８",
        "家屬手機 ０９１２－３４５－６７８", "家屬手機 (0912)345-678", "家屬手機 （0912）345678", "家屬手機 +886912345678", "家屬手機 +886-912-345-678", "家屬手機 +886 912 345 678",
        "家屬手機 +886 912-345-678", "家屬手機 +886-9-1234-5678", "家屬手機 (+886)912345678", "家屬手機 886-912-345-678", "家屬手機 886 912 345 678",
        "家屬手機 ＋886 912345678", "家屬手機 +886(0)912-345-678", "家屬手機 〇九一二三四五六七八", "家屬手機 零九一二三四五六七八", "市話 02-2311-1531", "市話 (02)2311-1531",
        "市話 （02）2311-1531", "市話 (02) 2311 1531", "市話 02 2311 1531", "市話 02 23111531", "市話 0223111531", "市話 02-23111531", "市話 02-23111531#123",
        "市話 02-2311-1531 轉 123", "市話 04-2345678", "市話 07-345-6789", "市話 037-123456", "市話 049-2345678", "市話 089-345678", "市話 0836-22345",
        "市話 082-332345", "市話 02—2311—1531", "市話 2311-1531", "市話 2311 1531", "市話 23111531", "市話 0800-012-345", "市話 0800-123-456", "市話 0800 123 456",
        "市話 +886-2-2311-1531", "市話 +886 2 2311 1531", "身分證A123456789", "身分證 A 123456789", "身分證 Ａ１２３４５６７８９", "身分證 A123-456-789", "身分證 A12345-6789",
        "身分證 A1 2345 6789", "身分證 A 1234 56789", "身分證 A-123456789", "身分證 A12 345 6789", "居留證 AB12345678", "居留證 A800000014", "病歷號 1234567",
        "健保卡號 0000 1234 5678", "龍先生來訪", "萬小姐來訪", "關先生來訪", "駱太太來訪", "饒醫師會診", "伍先生來訪", "麥小姐來訪", "史醫師會診", "塗先生來訪", "龎先生來訪", "辛護理師已知", "3床王先生", "03 王先生",
        "【王先生】", "王 大明 先生", "陳林美玲女士", "張簡美玲小姐", "歐陽大明先生", "司馬大明先生", "王先生。李太太", "請陳專科護理師評估", "林實習護理師", "王總醫師", "王住院醫師", "張主治醫師", "李值班醫師", "黃代理護理長",
        "林副護理長", "陳藥劑師", "陳檢驗師", "林放射師", "吳照服員", "林看護", "周傳送員", "陳外婆", "陳爺爺", "林舅舅", "陳姑姑", "林太太的女兒", "邵小妹妹", "周小弟弟", "高阿嬤睡眠差", "高先生來訪", "家屬高先生來訪",
        "請高先生簽名", "溫醫師會診", "由溫醫師會診", "已知會高醫師", "轉告高護理師", "兒子高先生", "女兒高小姐", "太太黃女士", "胞弟周先生", "胞妹周小姐", "小叔許先生", "公公許先生", "婆婆許太太", "岳母許太太", "孫子許先生",
        "孫女許小姐", "姪子許先生", "外甥許先生", "仲介許小姐", "代理人許先生", "法定代理人許先生", "簽署人許先生", "案友許先生", "主照者許太太", "照顧者許太太", "隔床許先生", "鄰床許太太", "本床許先生", "病患許先生", "個案許先生",
        "住民許阿公", "電聯陳醫師說明病情", "今晨陳醫師查房", "主任陳醫師查房時告知", "週一回林醫師門診", "週三林醫師門診追蹤", "下週看張醫師門診", "出院後返王醫師門診", "家屬想聽林醫師說明", "但林醫師表示先觀察", "遵林醫師醫囑停藥",
        "已徵得林醫師同意", "已諮詢李醫師用藥", "已獲王醫師同意外出", "換張醫師值班", "另有黃醫師會診", "配合林醫師換藥", "已問過林醫師", "見陳醫師開立醫囑", "督導王護理長已知悉", "今晨林志明醫師查房", "電聯陳怡君護理師", "今晨黃小姐主訴頭暈",
        "床邊許太太陪伴", "陪病許小姐已回家", "配偶許先生已簽同意書", "社工黃小姐已訪視", "護佐許小姐協助翻身", "志工許阿姨來訪", "督導黃小姐已知悉", "保全許先生協助", "床邊王明先生陪伴", "連先生主訴頭痛", "陳婆婆已入睡", "林阿婆",
        "王大姊", "陳大叔", "林大嬸", "陳伯母", "王伯父", "吳阿媽", "王夫人", "林妹妹", "林弟弟", "陳小弟", "王小妹", "王寶寶", "林小朋友", "林學姊", "陳學長", "林學妹", "陳阿長", "陳教授", "林心理師", "陳技師",
        "林居服員", "陳個案管理師", "林里長", "林牧師", "楊自強先生來電", "陳時中醫師查房", "李知恩小姐來電", "林治平先生主訴頭痛", "林經國先生主訴頭痛", "李衛國先生在旁", "林再興伯伯在旁", "陳其邁醫師查房", "林能傑醫師查房",
        "陳會珍女士來電", "王一明先生來電", "林三郎先生來電", "陳五福阿公", "林九如護理師", "林dr已看過", "陳VS已看過", "姓名：王大明", "聯絡人：陳美惠（女兒）", "主治醫師：林志明", "責任護理師王美玲已交班", "護理師陳怡君交班",
        "DR. Chen 已看過", "dr. Chen 已看過", "Doctor Chen 已看過", "Mr.王 來電", "VS 陳已看過", "女兒手機 0912 34 56 78", "女兒手機 09 12 34 56 78", "女兒手機 0912,345,678",
        "女兒手機 零九一二 三四五 六七八", "女兒手機 零九一二-三四五-六七八", "家用 02 2345 6789", "已知會社工師林佳慧", "已請營養師林佳慧訪視", "聯絡人 林美華", "已請 dr wang 查看", "阿芬護理師協助翻身", "阿明先生來電",
    ];
    let plain = [
        "夜間睡眠連續三小時，先生在旁陪伴", "病人先生明早會來辦手續", "病人太太下午來探視", "同住媽媽協助翻身", "爸爸已簽同意書", "隔壁床阿嬤夜間吵鬧影響睡眠", "家屬陪同，太太表示能配合禁食", "先生已了解檢查流程", "因胸痛通知值班醫師",
        "血壓偏高醫師已知", "傷口滲液多已請外科醫師評估", "已照會營養師評估進食", "已轉介社工協助經濟問題", "出院準備個管師明日訪視", "物理治療師明日上午床邊訓練", "呼吸治療師已調整呼吸器設定", "已連絡治療師排復健", "值班護理長已知情",
        "主治醫師查房表示可進食", "住院醫師已開立止痛醫囑", "總醫師夜間會再探視", "心臟科醫師建議追蹤心電圖", "婦產科醫師已會診", "骨科主任查房", "藥師已完成用藥整合", "臨床藥師建議飯後服用", "感控護理師已衛教洗手", "傷口護理師更換敷料",
        "造口護理師教導更換造口袋", "夜班督導已知悉床位調度", "麻醉科醫師已完成訪視", "放射科醫師尚未出具報告", "中醫師會診針灸", "家庭醫師門診追蹤", "牙科醫師評估拔牙", "病人希望女醫師檢查", "病人希望由男護理師協助搬運", "實習護理師在旁觀察",
        "專科護理師已換藥", "體溫偏高醫師知情", "血糖高醫師已調整胰島素", "顏色蒼白醫師已評估", "皮膚發黃醫師會診肝膽科", "尿量少於預期，連太太都很擔心", "病人由先生攙扶下床", "病人與太太溝通良好", "病人說先生晚上會來", "女兒表示媽媽平常吃素",
        "孫子說阿公夜間容易混亂", "孫女稱阿嬤近日食慾差", "病童媽媽陪病", "病童爸爸輪流照顧", "新生兒黃疸爸爸已簽光療同意書", "產婦先生全程陪產", "哺乳媽媽已衛教親餵", "早產兒媽媽每日送母乳", "看護阿姨協助餵食", "清潔阿姨已更換床單",
        "外籍看護小姐協助翻身", "檢查室小姐通知改期", "傳送先生已送檢體", "志工媽媽陪同散步", "護理長小姐", "鄰居阿姨代為送餐", "與阿姨同住", "住在叔叔家", "家中爺爺有糖尿病史", "奶奶有乳癌病史", "外婆與媽媽皆有高血壓", "媽媽有氣喘家族史",
        "舅舅、叔叔曾中風", "平時由爺爺奶奶照顧", "祖父母伯伯皆健在", "房客先生送來急診", "前夫先生不得探視", "同房病友太太協助通報", "前床先生打鼾", "病人溫和太太也配合", "病人稱湯太燙先生已放涼", "病人說媽媽會帶衣物來", "病人連媽媽都認不得",
        "病人連自己先生都認不出", "產婦說先生會剪臍帶", "阿嬤說阿公會來", "病人想念奶奶", "病人與爺爺奶奶同住", "病人和叔叔阿姨同住", "童年由伯伯扶養", "安寧病房護理師說明善終", "產房護理師接手", "開刀房護理師電話交班", "門診護理師協助預約",
        "急診醫師縫合傷口", "加護病房醫師評估轉出", "胸腔科醫師建議拍痰", "手術醫師說明風險", "皮膚科醫師開立藥膏", "眼科醫師散瞳檢查", "耳鼻喉科醫師移除鼻填塞", "精神科醫師調整藥物", "泌尿科醫師更換尿管", "整形外科醫師清創", "復健科醫師排訓練",
        "病理科醫師待簽發", "新陳代謝科醫師調整胰島素", "血液腫瘤科醫師說明化療", "小兒科醫師查房", "外院醫師開立的藥已停", "原醫師出國由代理醫師看診", "開單醫師未簽章", "各科醫師已會診", "兩位醫師共同評估", "另一位護理師協助",
        "三位護理師協助翻身", "當班護理師已簽收", "白班護理師已交班", "晚班護理師尚未簽收", "上一班護理師已給藥", "下一班護理師接續量測", "接班護理師已核對", "資深護理師協助放置靜脈導管", "新進護理師由學姊陪同", "居家護理師出院後訪視",
        "糖尿病護理師衛教注射", "洗腎室護理師接送", "透析護理師量體重", "安寧共照護理師會談", "傷口造口護理師換藥", "供膳營養師調整軟質飲食", "小夜班護理長巡視", "感控醫師建議隔離", "感染科醫師同意停用", "呼吸胸腔科主任查房", "病房主任說明病情",
        "護理部督導巡房", "醫院社工訪視經濟狀況", "社會局社工聯繫安置", "語言治療師評估吞嚥", "職能治療師練習穿衣", "心理治療師會談", "管路固定牢固醫師同意保留", "疼痛緩解後醫師取消會診", "大便顏色黃醫師請留檢體", "血氧偏低醫師要求加測",
        "口乾舌燥醫師同意喝水", "傷口乾燥無紅醫師同意洗澡", "雙腳冰冷醫師觸診足背動脈", "傷口敷料有古銅色滲液醫師已看過", "病人稱呼太太為媽媽", "張開眼睛時太太在旁", "呼叫鈴放在先生旁", "病人不願讓先生知情", "因故未通知先生", "病人要求保密勿告知爸爸",
        "病人擔心女兒，請先生放心", "病人握著太太的手", "便盆由太太清理", "病人希望有人陪伴", "2026-12-28 已核對", "20261228 已核對", "115/12/28 已核對", "1151228 1430 已核對",
        "202612281430 掛號時間", "20261228143000 系統時間", "2026/12/28-2026/12/30 請假", "20261228-20261230 住院期間", "20261228~1230 住院", "時間 0800-1600-2400",
        "班別 08-16 16-24", "白班 0800-1600，小夜 1600-2400", "床號 03 2000-2300 監測", "03 床 2000-2300 監測", "血壓 120/80-130/85", "尿量 1200-1500 ml",
        "輸液 1000 ml 80 ml/hr", "血小板 150000 上次 120000", "白血球 12000-15000", "菌落數 1000000 CFU", "菌落數 100000 CFU/mL", "病毒量 2500000 copies/mL",
        "肝素 25000 U/500 ml", "盤尼西林 3000000 U q6h", "盤尼西林 300 萬單位", "盤尼西林 3,000,000 U", "NT-proBNP 12500 pg/mL", "輸液幫浦編號 IP-0231",
        "呼吸器 PEEP 5 FiO2 0.4 TV 450 RR 16", "呼吸器設定 0.4 450 16 5", "檢體編號 B12-3456", "EVAL-04-S1 v1.0 已對照", "管路刻度 02 1200 03 1300",
        "血糖 0700 110 1100 145 1700 160", "血糖 07 110 11 145 17 160", "I/O 02 200 100，04 300 150", "疼痛 02 0300 0500 各評一次", "心率 60-100 次",
        "鈉 135-145 鉀 3.5-5.1", "護理紀錄第 04-1200 頁", "分機 3456", "分機 02-3456", "體重 65.5 公斤，身高 160.5 公分", "胰島素 8-10-8-12 單位", "點滴 21:00-05:00",
        "GCS E4V5M6", "2026-0930 會議", "07-1200 出院", "02-1500 前完成禁食", "08-1200 與 16-2000 兩段", "07-2030-2230 監測", "05-123456 批號", "住院號末三碼 678",
        "電話末三碼 678", "身分證末三碼 789", "電話 0912-***-678", "電話 0912-xxx-678 已記於病歷", "手機末三碼（678）請對照通訊錄", "家屬稱阿公無藥物過敏", "孫女稱阿嬤重聽", "孫女問阿嬤何時出院", "黎明時太太來電",
        "案金屬過敏太太已知", "童言童語爸爸安撫", "徐緩解釋後太太了解", "周詳說明後先生同意", "周詳說明醫師已簽名", "姚", "鄰近中午先生返家", "柏油便醫師已知", "沈默不語先生陪同", "余下藥物醫師收回", "古柯鹼檢驗醫師已開單", "田間工作太太陪同",
        "程序說明醫師簽名", "石頭成分醫師說明", "方形敷料護理師更換", "葉狀腫瘤醫師說明", "金黃色葡萄球菌醫師已知", "康健諮詢藥師說明", "石英錶交先生保管", "金項鍊交太太保管", "金飾交太太帶回", "金戒指交先生帶回", "湯麵太太已帶來",
        "湯品太太準備", "馬鈴薯太太準備", "溫熱敷護理師執行", "溫牛奶媽媽準備", "溫開水太太準備", "溫毛巾媽媽協助擦拭", "雷聲大作媽媽安撫", "柳橙汁太太帶來", "古早味粥太太帶來", "白粥太太帶來", "白飯媽媽帶來", "白袍醫師使病童害怕",
        "高鉀飲食營養師說明", "高蛋白飲食營養師說明", "高纖飲食營養師說明", "高敏感太太在旁安撫", "毛玻璃病灶醫師說明", "顏面神經醫師評估", "顏面腫太太擔心", "顏面部位醫師縫合", "羅氏線醫師說明", "余氏管醫師移除", "杜絕感染護理師說明",
        "周全準備護理師協助", "周期性疼痛醫師已知", "周歲女兒媽媽陪同", "周圍有太太陪伴", "宋體字太小太太代讀", "童軍繩太太帶回", "夏季感冒媽媽已知", "康復良好醫師同意出院", "馬桶旁先生協助", "馬尾症候群醫師已知", "藍色軟針護理師更換",
        "藍光治療媽媽陪同", "洪亮哭聲媽媽安撫", "江邊散步太太陪同", "梁骨骨折醫師說明", "葛根湯藥師提醒停用", "白蛋白藥師已核對", "金屬支架主任說明", "周轉困難社工協助", "溫差大太太帶外套", "施予止痛護理師追蹤", "施針中醫師說明",
        "高氧治療師已調整", "方才太太來電", "今早媽媽來電", "何以先生不知情", "何日先生返家未定", "連先生來訪也不理會", "連醫師勸說仍拒絕", "連護理師靠近都害怕", "連媽媽抱也哭鬧", "連太太叫喚亦無反應", "不只連太太在場時也躁動",
        "對太太說話大聲", "病人向爸爸道謝", "家中有媽媽及爸爸", "兒子和爸爸輪班", "責任護理師已告知", "主治醫師已告知", "值班醫師已告知", "會診醫師已告知", "總醫師已告知", "主護已告知", "家屬代表已告知", "案女協助進食", "案子協助進食",
        "男性家屬協助進食", "○○○先生協助進食", "王姓家屬協助進食", "配偶協助進食", "家屬（先生）協助進食", "病人的先生協助進食", "3 床先生協助進食", "大夜班護理師已告知", "代理護理長已告知", "轉診醫院主治醫師已告知", "病人意識清楚",
        "意識清楚", "病人說話清楚", "病人可清楚表達需求", "病人清醒", "病人意識清醒", "傷口邊緣清楚", "萬一先生晚到時聯絡誰", "萬一太太沒來，由女兒接送", "萬一奶奶跌倒請立即通知", "萬一阿公又發燒要抽血培養", "萬一媽媽晚上會躁動",
        "家屬連一週看護", "女兒連三天看護", "家屬關心醫師何時查房", "家屬關切護理師何時換藥", "病人關心太太身體狀況", "病人關注醫師何時說明病情", "家屬表示辛苦護理師了", "太太主張先生不要插管", "兒子主張爸爸轉院", "何況先生也不同意轉院",
        "行李先生已帶回家", "行李太太會帶來", "下午三點鐘先生會到", "大陸媽媽下週返台探視", "暫住雲林外婆家", "住士林阿姨家", "布丁阿公吃完半個", "婉謝媽媽帶來的食物", "陸籍太太陪病", "曾帶媽媽就醫", "龍鳳胎媽媽情緒穩定", "病人是高職老師",
        "病人為游泳老師", "由關懷社工訪視", "需白日看護", "由太太連夜看護", "溫柔看護協助", "12/09 0800-1600 禁食", "12-09 0900-1700", "2026/12/09 0800-1200", "2026-12-09 0800-1200",
        "115/12/09 0800-1200", "01/09 1400-1500", "CT 12/09 1000-1100", "BP 128/76 1430 量測對嗎", "BP 118/70 (1410)", "BP 102/68 0930",
        "BP 182/104 100", "F/S 128/156/210", "F/S 128-156-210 mg/dL", "SBP 128-132-140", "HR 110 108 112", "0900-1500 60 ml 尿量",
        "0900-1300 50 ml 引流量", "尿量 0900-1500 80 ml", "給藥 0900/1300/17", "已電話通知家屬 1400-1600 會客", "電話聯絡檢查室 1400-1430 可做", "聯絡超音波室 1000-1100 可做",
        "3 點鐘太太會來接", "依 Dr. Order 給藥", "依 Dr. Round 結果", "Dr. On call 已知悉", "Dr. ICU 已通知", "Dr. ENT 已看過", "Miss Lasix 一次", "依 Dr. order 給藥",
        "Penicillin 2400000 units IM", "Penicillin G 3000000 units/天", "病人多謝護理師照顧", "高CRP，已通知值班醫師", "高CRP 要不要追蹤", "多謝學姐，請問量杯在哪", "病人想請高雄醫師看", "已知會社工師", "請社工師訪視", "依 dr order 給藥",
        "阿嬤由看護陪伴", "阿姨來探視", "已請營養師評估", "聯絡人待確認", "姓名待確認",
    ];
    let missed: Vec<_> = named.iter().filter(|text| clinical::personal_all(text).is_empty()).collect();
    let wrong: Vec<_> = plain.iter().filter(|text| !clinical::personal_all(text).is_empty()).collect();
    assert!(missed.is_empty() && wrong.is_empty(), "漏認 {missed:?} 誤認 {wrong:?}");
}

#[test]
fn a_note_may_quote_a_listed_title_but_never_a_new_name_or_number() {
    let draft = "高氧治療師甲已調整，病人對高先生說話";
    for (note, ok) in [
        ("P01 高先生是稿件原有的稱呼", true),
        ("P01 王先生要求保留", false),
        ("N01 家屬手機 0912-34-5678 已登錄", false),
        ("N01 市話 02 2311 1531", false),
        ("N01 電話零九一二三四五六七八", false),
        ("N01 身分證 A123-456-789", false),
        ("N01 菌落數 1000000 CFU，電話末三碼 678", true),
        ("Q01 請小夜班於 20:00 前向家屬詢問，事件編號 1230-1", true),
    ] {
        assert_eq!(clinical::personal_hint_beside(note, draft).is_none(), ok, "{note}");
    }
}

#[test]
fn a_task_closes_only_with_a_result_however_the_waiting_is_worded() {
    let close = |text: &str| {
        let mut s = state(CaseId::Demo01);
        clinical::finish_task(&mut s, "DEMO-01-T1", text, "2026-12-28T10:00:00.000Z").map_err(|e| e.message)
    };
    for text in [
        "尚未回傳", "還沒回傳", "報告還沒出來", "還在等報告", "目前還沒有結果", "未收到報告", "還沒回來", "等候放射科回覆", "報告明天才會出來", "尚無結果", "已查詢，報告尚未回傳", "正式報告仍待回傳",
        "已查詢，待簽發", "未通知醫師", "沒有收到回覆", "已查詢，報告未出。", "報告未回", "報告還在跑", "已打電話，對方說晚點給", "結果待追", "放射科說還要再等", "無", "報告還沒好", "沒消息",
        "查不到", "放射科說明早才會有", "明早再看", "打電話沒人接", "系統當機查不到", "再等等", "等報告", "等放射科", "請大夜追", "交給大夜查", "報告處理中", "檢驗中", "判讀中", "仍在判讀",
        "尚在判讀", "排隊中", "報告還要一小時", "預計 22:00 出來", "要等到明天", "晚一點再查", "下一班再查", "報告看不到", "還是一樣", "同前", "已查詢", "已打電話", "已問放射科", "OK",
        "完成", "好", "。", "1", "暫無", "目前無", "目前沒有", "持續追蹤，報告未出", "pending", "報告不在系統上", "報告沒有上傳", "未登錄", "報告沒好", "不清楚", "報告延後",
        "今天不會出", "仍無", "報告尚未回傳，已回報醫師", "已查到舊報告，新報告尚未回傳", "已完成查詢，結果還沒出來",
    ] {
        let told = close(text).expect_err(text);
        assert!(told.contains("像是還沒有結果") && told.contains("等待外部結果"), "{text} {told}");
    }
    for text in [
        "正式報告已回傳，已通知值班醫師", "已回報醫師，病人未出現不適", "敷料已更換，未出血", "尿量已補登，已通知醫師，待回診時複查", "報告已回傳，結果無異常", "報告已回傳，無異常結果", "已補登尚未計入的尿量",
        "敷料滲液範圍沒有擴大", "已改期，未再疼痛", "報告已回傳，右側第 6 肋骨骨折，已通知主治醫師", "19:20 報告回傳，未見骨折，已告知本人", "報告已出，無異常", "已查詢，正式報告 19:10 出具，未見氣胸",
        "報告回來了，沒有新的病灶，醫師說不用等", "已回報醫師，不需等待", "結果陰性，未再回報醫師", "尿液培養無菌落，報告已回傳", "檢查排程確認為 10:00，已通知本人", "報告正常，已告知病人不用等候",
        "病人等候 20 分鐘後完成檢查，報告正常", "報告已回傳，病人尚未排便", "檢驗結果已回報，病人還沒吃晚餐", "報告已回傳，尚無明顯出血", "結果已回報，還無法下床", "已完成登錄，家屬晚點會來",
        "報告已回傳，未發現異常，未通知家屬", "已完成登錄，沒收到其他交辦", "已完成登錄，無結果異常", "報告已回傳，無須通知醫師", "已查，報告無須回覆", "結果已登錄，沒有需要回報的異常", "無需再通知，報告正常",
        "報告 19:30 回傳，未達危急值通知標準", "報告正常，無須待追蹤", "原先尚未回傳，19:30 已回傳，未見骨折", "19:00 查詢仍未回傳，19:40 已回傳，未見氣胸", "血鉀 3.4，已告知醫師", "內視鏡室回覆明早報到，不需再等待，已記入交班單",
        "已向內視鏡室確認報到時段，已告知病人等待通知進檢查室", "報告已回傳並登錄，尚未發現骨折", "已通知醫師",
    ] {
        assert!(close(text).is_ok(), "{text} {:?}", close(text));
    }
}
