//! H3 simulation. Only the fixed teaching bed and disposable databases are used.
mod common;
use common::*;
use handoff_core::{
    engine::ServerEngine, questions, workflow::Workflow, CaseId, Phase, Portal, ReviewKey, Role,
};
use serde_json::{json, Value};
const BED: CaseId = CaseId::Demo01;
const QID: &str = "DEMO-01-Q1";

struct Run {
    e: ServerEngine,
    out: String,
    inc: String,
    admin: String,
    _tmp: TempDir,
}

impl Run {
    fn setup(answer: &str) -> Self {
        let tmp = TempDir::new("w430-question");
        let e = new_engine(&tmp, None, None);
        let out = login_cookie(&e, Role::Outgoing, Portal::Front);
        let inc = login_cookie(&e, Role::Incoming, Portal::Front);
        let admin = login_cookie(&e, Role::Admin, Portal::Back);
        drive_to_phase(&e, BED, Phase::Receive, &out, &inc, "");
        let r = Self {
            e,
            out,
            inc,
            admin,
            _tmp: tmp,
        };
        r.read();
        assert_eq!(
            r.incoming(
                "ask",
                json!({"key":"R","text":"報告是否已回傳，由誰追蹤？"})
            ),
            200
        );
        r.answer(answer);
        r
    }
    fn incoming(&self, action: &str, payload: Value) -> u16 {
        post_action(&self.e, &self.inc, BED, action, &payload.to_string()).status()
    }
    fn answer(&self, text: &str) {
        assert_eq!(
            post_action(
                &self.e,
                &self.out,
                BED,
                "answer",
                &json!({"id":QID,"text":text}).to_string()
            )
            .status(),
            200
        );
        assert!(!case_snapshot(&self.e, BED).read);
    }
    fn read(&self) {
        assert_eq!(self.incoming("read", json!({})), 200);
    }
    fn accept(&self) -> u16 {
        self.incoming(
            "accept",
            json!({"staffId":Role::Incoming.staff_id().unwrap()}),
        )
    }
    fn decide(&self, key: &str) -> u16 {
        self.incoming(
            "questionDecision",
            json!({"key":key,"text":"核對交班稿與當版檢查來源","id":QID}),
        )
    }
    fn admin(&self, action: &str, payload: Value) -> u16 {
        let req = json!({"id":BED.as_str(),"revision":self.e.get_cases_snapshot().2[BED.idx()],"action":action,"payload":payload});
        self.e
            .handle(&mk_post(
                "/admin/api/action",
                &self.admin,
                req.to_string().as_bytes(),
            ))
            .status()
    }
    fn html(&self, admin: bool) -> String {
        let (path, ck) = if admin {
            ("/admin/case/DEMO-01", &self.admin)
        } else {
            ("/case/DEMO-01", &self.inc)
        };
        String::from_utf8(self.e.handle(&mk_get(path, ck, "")).body().to_vec()).unwrap()
    }
}

#[test]
fn acknowledgement_does_not_resolve_and_reanswer_keeps_history() {
    let r = Run::setup("收到。");
    r.read();
    assert_eq!(r.accept(), 422);
    assert_eq!(r.decide("confirm"), 422);
    assert!(r.html(false).contains("要求補充回覆"));
    assert_eq!(r.decide("return"), 200);
    assert!(case_snapshot(&r.e, BED).questions[0].answer.is_empty());
    r.answer("報告尚未回傳，請小夜班查詢並記錄。");
    assert_eq!(r.decide("confirm"), 422);
    r.read();
    assert_eq!(r.accept(), 422);
    let rev = r.e.get_cases_snapshot().2[BED.idx()];
    let body = format!(
        "revision={rev}&action=questionDecision&qid={QID}&key=confirm&text=核對目前來源和交班責任"
    );
    let resp =
        r.e.handle(&mk_form("/case/DEMO-01/action", &r.inc, body.as_bytes()));
    assert_eq!(resp.status(), 303);
    assert_eq!(r.accept(), 200);
    let s = case_snapshot(&r.e, BED);
    assert_eq!(
        s.details.question_decisions[QID].prior_replies[0].0,
        "收到。"
    );
    assert!(Workflow::valid_stored_case(BED, &s));
    assert_eq!(s.phase, Phase::Tasks);
    r.e.stop();
}

#[test]
fn major_issue_needs_manager_review_and_reader_confirmation_for_same_version() {
    let r = Run::setup("已查閱待回報清單，仍需核對原始版本。");
    r.read();
    assert_eq!(r.decide("escalate"), 200);
    r.read();
    assert_eq!(r.decide("confirm"), 422);
    assert_eq!(r.decide("followup"), 422);
    assert_eq!(r.accept(), 422);
    let payload = json!({"id":QID,"text":"已核對該床來源，確認追蹤責任"});
    assert_eq!(r.incoming("questionRelease", payload.clone()), 403);
    assert!(r.html(true).contains("管理者查核依據"));
    assert_eq!(r.admin("questionRelease", payload.clone()), 200);
    assert_eq!(r.decide("confirm"), 422);
    r.read();
    assert_eq!(r.decide("confirm"), 200);
    assert_eq!(r.admin("updateSource", json!({})), 200);
    drive_to_phase(&r.e, BED, Phase::Receive, &r.out, &r.inc, "");
    r.read();
    assert_eq!(r.accept(), 422);
    assert_eq!(r.decide("confirm"), 422);
    assert_eq!(r.admin("questionRelease", payload), 200);
    r.read();
    assert_eq!(r.decide("confirm"), 200);
    assert_eq!(r.accept(), 200);
    r.e.stop();
}

#[test]
fn followup_needs_owner_deadline_and_deputy_and_creates_one_real_task() {
    let r = Run::setup("尚未回傳，需持續查詢。");
    r.read();
    let mut plan = json!({"key":"followup","text":"追查影像報告並告知交班者","id":QID,"shift":"小夜班","due":"23:40"});
    assert_eq!(r.incoming("questionDecision", plan.clone()), 422);
    plan["dueDate"] = json!("2099-02-30");
    plan["backupShift"] = json!("值班護理主管");
    assert_eq!(r.incoming("questionDecision", plan.clone()), 422);
    plan["dueDate"] = json!("2099-03-01");
    plan["backupShift"] = json!("小夜班");
    assert_eq!(r.incoming("questionDecision", plan.clone()), 422);
    plan["backupShift"] = json!("值班護理主管");
    assert_eq!(r.incoming("questionDecision", plan.clone()), 200);
    assert_eq!(r.incoming("questionDecision", plan), 422);
    assert_eq!(case_snapshot(&r.e, BED).tasks.len(), 1);
    assert!(r.html(false).contains("2099-03-01"));
    assert_eq!(r.accept(), 200);
    let s = case_snapshot(&r.e, BED);
    assert_eq!(s.tasks.len(), 2);
    assert_eq!(s.tasks[1].owner, "小夜班責任護理師");
    assert_eq!(s.details.tracks["DEMO-01-T2"][0].due, "23:40");
    assert!(!s.tasks[1].done);
    assert!(Workflow::valid_stored_case(BED, &s));
    assert_eq!(r.admin("updateSource", json!({})), 200);
    drive_to_phase(&r.e, BED, Phase::Receive, &r.out, &r.inc, "");
    r.read();
    assert_eq!(r.accept(), 422);
    assert_eq!(r.decide("followup"), 422);
    assert_eq!(r.decide("confirm"), 200);
    assert_eq!(r.accept(), 200);
    let updated = case_snapshot(&r.e, BED);
    assert_eq!(s.tasks, updated.tasks);
    assert_eq!(s.details.tracks, updated.details.tracks);
    r.e.stop();
    let e = new_engine(&r._tmp, None, None);
    assert_eq!(updated, case_snapshot(&e, BED));
    e.stop();
}

/// 第九輪實測：執行者只看到代號，不知道原本問什麼。補一句紀錄，「等待外部結果」就被改回「執行中」。
#[test]
fn the_executor_sees_the_question_and_a_second_note_keeps_the_progress() {
    let r = Run::setup("尚未回傳，需持續查詢。");
    r.read();
    let plan = json!({"key":"followup","text":"等影像報告再決定","id":QID,"shift":"小夜班","due":"23:40","dueDate":"2099-03-01","backupShift":"值班護理主管"});
    assert_eq!(r.incoming("questionDecision", plan), 200);
    assert_eq!(r.accept(), 200);
    let executor = login_cookie(&r.e, Role::Executor, Portal::Front);
    let page = |path: &str| String::from_utf8(r.e.handle(&mk_get(path, &executor, "")).body().to_vec()).unwrap();
    for path in ["/case/DEMO-01", "/tasks"] {
        let html = page(path);
        assert!(html.contains("報告是否已回傳，由誰追蹤？") && html.contains("尚未回傳，需持續查詢。"), "{path}");
    }
    // 沒有疑點的待辦不多寫這兩句。
    assert_eq!(page("/case/DEMO-01").matches("接班者原本問").count(), 1);
    // 每一項待辦各有自己的進度選單，這裡看第二項。
    let chosen = || {
        let html = page("/case/DEMO-01");
        let form = html.split("DEMO-01-T2").nth(1).unwrap().to_owned();
        let menu = form.split("<select name=\"key\">").nth(1).unwrap().split("</select>").next().unwrap().to_owned();
        menu.split(" selected").next().unwrap().rsplit("value=\"").next().unwrap().trim_end_matches('"').to_owned()
    };
    // 疑點轉來的待辦，一開始就是「需再次追蹤」。
    assert_eq!(chosen(), "followup");
    for (state, kept) in [("waiting", "waiting"), ("followup", "followup"), ("working", "working")] {
        let note = json!({"id":"DEMO-01-T2","key":state,"shift":"小夜班","backupShift":"值班護理主管","dueDate":"2099-03-01","due":"23:50","result":"已打電話給放射科"});
        assert_eq!(post_action(&r.e, &executor, BED, "track", &note.to_string()).status(), 200, "{state}");
        assert_eq!(chosen(), kept);
    }
}

#[test]
fn decisions_are_per_question_and_unresolved_escalations_cannot_be_closed() {
    let r = Run::setup("已確認由小夜班追蹤報告。");
    r.read();
    assert_eq!(r.decide("confirm"), 200);
    assert_eq!(r.incoming("ask", json!({"text":"何時回查？"})), 200);
    let second = "DEMO-01-Q2";
    let decision = |key: &str| {
        r.incoming(
            "questionDecision",
            json!({"id":second,"key":key,"text":"需確認實際追蹤時限"}),
        )
    };
    assert_eq!(decision("escalate"), 200);
    assert_eq!(questions::pending(&case_snapshot(&r.e, BED)), 1);
    let reply = json!({"id":second,"text":"已確認由小夜班值班者負責，接班後立即回查。"});
    assert_eq!(r.admin("questionRelease", reply.clone()), 422);
    assert_eq!(
        post_action(&r.e, &r.out, BED, "answer", &reply.to_string()).status(),
        200
    );
    assert_eq!(r.admin("questionRelease", reply), 200);
    r.read();
    assert_eq!(r.accept(), 422);
    assert_eq!(decision("confirm"), 200);
    assert_eq!(questions::pending(&case_snapshot(&r.e, BED)), 0);
    assert_eq!(r.accept(), 200);
    r.e.stop();
}

#[test]
fn unchanged_republication_requires_a_reason_and_a_new_confirmation() {
    let r = Run::setup("已核對原文，報告仍待回傳。");
    r.read();
    assert_eq!(r.decide("confirm"), 200);
    assert_eq!(
        r.incoming("revise", json!({"text":"請再確認查詢時點"})),
        200
    );
    for key in ReviewKey::ALL {
        assert_eq!(
            post_action(
                &r.e,
                &r.out,
                BED,
                "check",
                &json!({"key":key.as_str(),"checked":true}).to_string()
            )
            .status(),
            200
        );
    }
    let approve = |note: &str| {
        post_action(
            &r.e,
            &r.out,
            BED,
            "approve",
            &json!({"staffId":Role::Outgoing.staff_id().unwrap(),"reviewNote":note}).to_string(),
        )
        .status()
    };
    assert_eq!(approve(""), 422);
    assert_eq!(approve("已核對來源及追蹤班別，保留原稿。"), 200);
    assert_eq!(questions::pending(&case_snapshot(&r.e, BED)), 1);
    r.read();
    assert_eq!(r.accept(), 422);
    assert_eq!(r.decide("confirm"), 200);
    assert_eq!(r.accept(), 200);
    r.e.stop();
}
