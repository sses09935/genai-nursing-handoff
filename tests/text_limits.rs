//! 只用暫存工作站，從實際表單及 API 核對寫入、重開和各角色讀到的內容。
mod common;
use common::*;
use handoff_core::{
    backup, database,
    engine::{url_encode, ServerEngine},
    CaseId, Phase, Portal, ReviewKey, Role,
};
use serde_json::{json, Value};

const BED: CaseId = CaseId::Eval01;
const QID: &str = "EVAL-01-Q1";
const PATH: &str = "/case/EVAL-01";

fn login(e: &ServerEngine, role: Role) -> String {
    login_cookie(e, role, role.portal())
}

fn page(e: &ServerEngine, cookie: &str, url: &str) -> String {
    let r = e.handle(&mk_get(url, cookie, ""));
    assert_eq!(r.status(), 200, "{url}");
    String::from_utf8(r.body().to_vec()).unwrap()
}

fn act(e: &ServerEngine, cookie: &str, action: &str, payload: Value) {
    let r = post_action(e, cookie, BED, action, &payload.to_string());
    assert_eq!(r.status(), 200, "{action} {}", String::from_utf8_lossy(r.body()));
}

#[test]
fn hidden_characters_are_removed_before_required_and_length_checks() {
    let tmp = TempDir::new("visible");
    let e = new_engine(&tmp, None, None);
    let (out, inc) = (login(&e, Role::Outgoing), login(&e, Role::Incoming));
    drive_to_phase(&e, BED, Phase::Receive, &out, &inc, "");
    let blank = "\x01\u{200b}\u{202e}\u{feff}\n";
    for (user, action, message) in
        [(&inc, "ask", "請填寫要釐清的問題"), (&inc, "revise", "請寫明退回原因"), (&out, "recall", "請寫明撤回原因")]
    {
        let r = post_action(&e, user, BED, action, &json!({"text":blank}).to_string());
        assert_eq!(r.status(), 422, "{action}");
        assert!(String::from_utf8_lossy(r.body()).contains(message));
    }
    let full = "查".repeat(1199) + "😊";
    act(&e, &inc, "ask", json!({"text":format!("{blank}{full}")}));
    let r = e.handle(&mk_form(
        "/case/EVAL-01/action",
        &out,
        format!("revision={}&action=answer&qid={QID}&text=%01", e.get_cases_snapshot().2[BED.idx()]).as_bytes(),
    ));
    assert!(r.header("Location").unwrap().contains(&url_encode("請填寫釐清結果")));
    act(&e, &out, "answer", json!({"id":QID,"text":"已\x00查\u{2028}結\u{200d}果"}));
    let c = case_snapshot(&e, BED);
    assert_eq!(c.questions[0].text, full);
    assert_eq!(c.questions[0].answer, "已查\n結果");
    assert_eq!(c.events.last().unwrap().detail, "已查\n結果");
}

#[test]
fn api_and_form_reject_long_notes_without_changing_the_bed() {
    let tmp = TempDir::new("limit");
    let e = new_engine(&tmp, None, None);
    let (out, inc, ex) = (login(&e, Role::Outgoing), login(&e, Role::Incoming), login(&e, Role::Executor));
    act(&e, &out, "generate", json!({"confirmed":true}));
    let check = |cookie: &str, action: &str, size: usize| {
        let rev = e.get_cases_snapshot().2[BED.idx()];
        let text = "長".repeat(size - 1) + "😊";
        let (payload, field) = match action {
            "complete" => (json!({"id":"EVAL-01-T1","result":text}), "tid=EVAL-01-T1&result"),
            "answer" => (json!({"id":QID,"text":text}), "qid=EVAL-01-Q1&text"),
            _ => (json!({"text":text}), "text"),
        };
        let r = post_action(&e, cookie, BED, action, &payload.to_string());
        assert_eq!(r.status(), 422, "{action} {size}");
        let error = String::from_utf8_lossy(r.body());
        assert!(error.contains(&size.to_string()) && error.contains("1200"), "{error}");
        let f = format!("revision={rev}&action={action}&{field}={}", url_encode(&text));
        let r = e.handle(&mk_form("/case/EVAL-01/action", cookie, f.as_bytes()));
        let loc = r.header("Location").unwrap();
        assert!(
            loc.starts_with("/case/EVAL-01?err=") && loc.contains(&size.to_string()) && loc.contains("1200"),
            "{loc}"
        );
        assert_eq!(e.get_cases_snapshot().2[BED.idx()], rev);
        let html = page(&e, cookie, PATH);
        let form = html
            .split("<form")
            .find(|f| f.split("</form>").next().unwrap().contains(&format!("name=\"action\" value=\"{action}\"")))
            .unwrap();
        let form = form.split("</form>").next().unwrap();
        assert!(form.contains("nd-mini-form") && form.contains("maxlength=\"1200\""), "{action}");
    };
    drive_to_phase(&e, BED, Phase::Receive, &out, &inc, "");
    check(&inc, "ask", 12001);
    check(&inc, "revise", 1201);
    check(&out, "recall", 1201);
    act(&e, &inc, "ask", json!({"text":"這項結果由誰追蹤"}));
    check(&out, "answer", 1201);
    act(&e, &out, "answer", json!({"id":QID,"text":"已回查檢驗結果"}));
    act(&e, &inc, "read", json!({}));
    act(&e, &inc, "questionDecision", json!({"key":"confirm","id":QID,"text":"已查看檢驗結果"}));
    act(&e, &inc, "accept", json!({"staffId":"RN-E01"}));
    check(&ex, "complete", 1201);
    let result = "已查明結果".to_owned() + &"測".repeat(1194) + "😊";
    act(&e, &ex, "complete", json!({"id":"EVAL-01-T1","result":result}));
    assert_eq!(case_snapshot(&e, BED).tasks[0].result, result);
}

#[test]
fn the_reason_for_dropping_a_draft_is_not_shown_before_publication() {
    let tmp = TempDir::new("manual-reason");
    let e = new_engine(&tmp, None, None);
    let out = login(&e, Role::Outgoing);
    act(&e, &out, "generate", json!({"confirmed":true}));
    let reason = "漏掉必要資訊";
    let form = format!("revision={}&action=manual&text={}", e.get_cases_snapshot().2[BED.idx()], url_encode(reason));
    let r = e.handle(&mk_form("/case/EVAL-01/action", &out, form.as_bytes()));
    assert!(r.header("Location").unwrap().contains("msg="));
    assert!(case_snapshot(&e, BED).events.last().unwrap().detail.contains(reason));
    assert!(!page(&e, &login(&e, Role::Incoming), "/history").contains(reason));
}

#[test]
fn old_control_only_and_long_questions_survive_restore_reopen_and_clear() {
    let tmp = TempDir::new("old-question");
    let e = new_engine(&tmp, None, None);
    let (out, inc) = (login(&e, Role::Outgoing), login(&e, Role::Incoming));
    drive_to_phase(&e, BED, Phase::Receive, &out, &inc, "");
    act(&e, &inc, "ask", json!({"text":"原本的問題"}));
    drop(e);
    // 模擬舊站已經存下來的內容，不透過新版的寫入檢查。
    let mut old: Value = serde_json::from_slice(&database::snapshot(tmp.path(), "station").unwrap().unwrap()).unwrap();
    let q = &mut old["cases"][BED.as_str()]["questions"][0];
    q["text"] = json!("\x01");
    q["answer"] = json!("舊".repeat(12001));
    database::open(tmp.path())
        .unwrap()
        .execute("UPDATE state SET payload=?1 WHERE name='station'", [serde_json::to_vec(&old).unwrap()])
        .unwrap();
    let file = tmp.path().join("backup.json");
    std::fs::write(&file, backup::export(tmp.path()).unwrap()).unwrap();
    let copy = TempDir(tmp.path().join("copy"));
    backup::restore(&file, copy.path()).unwrap();
    let e = new_engine(&copy, None, None);
    let c = case_snapshot(&e, BED);
    assert_eq!(c.questions[0].text, "\x01");
    assert_eq!(c.questions[0].answer.chars().count(), 12001);
    let admin = login(&e, Role::Admin);
    let body = json!({"scope":"bed","id":BED.as_str(),"mode":"handoff-and-timer","confirm":BED.as_str(),
        "revisions":{"EVAL-01":e.get_cases_snapshot().2[BED.idx()]}});
    let r = e.handle(&mk_post("/admin/api/reset", &admin, body.to_string().as_bytes()));
    assert_eq!(r.status(), 200, "{}", String::from_utf8_lossy(r.body()));
    std::fs::write(&file, backup::export(copy.path()).unwrap()).unwrap();
    backup::restore(&file, &tmp.path().join("with-undo")).unwrap();
}

#[test]
fn unpublished_answers_stay_private_until_the_next_publication() {
    let tmp = TempDir::new("private-answer");
    let e = new_engine(&tmp, None, None);
    let (out, inc, ex) = (login(&e, Role::Outgoing), login(&e, Role::Incoming), login(&e, Role::Executor));
    let admin = login(&e, Role::Admin);
    drive_to_phase(&e, BED, Phase::Receive, &out, &inc, "");
    act(&e, &inc, "ask", json!({"text":"第一個疑點"}));
    act(&e, &out, "answer", json!({"id":QID,"text":"先前已讀的答案"}));
    act(&e, &inc, "ask", json!({"text":"還有疑點"}));
    act(&e, &out, "recall", json!({"text":"發現須再核對"}));
    let secret = "尚未發布的回覆";
    act(&e, &out, "answer", json!({"id":"EVAL-01-Q2","text":secret}));
    let original = case_snapshot(&e, BED).draft;
    act(&e, &out, "edit", json!({"text":"尚未發布的草稿"}));
    for cookie in [&inc, &ex] {
        for path in ["/history", PATH, "/tasks?filter=all", "/overview", "/api/state", "/api/events"] {
            let html = page(&e, cookie, path);
            assert!(!html.contains(secret) && !html.contains("尚未發布的草稿"), "{path}");
        }
        for path in ["/admin/backup.json", "/admin/metrics.json", "/admin/safety/export.json", "/admin/triage.csv"] {
            assert_ne!(e.handle(&mk_get(path, cookie, "")).status(), 200, "{path}");
        }
    }
    let history = page(&e, &inc, "/history");
    assert!(history.contains("重新發布後才看得到") && history.contains("先前已讀的答案"));
    assert!(page(&e, &out, "/history").contains(secret));
    assert!(page(&e, &admin, "/admin/history").contains(secret));
    act(&e, &out, "edit", json!({"text":original}));
    for k in ReviewKey::ALL {
        act(&e, &out, "check", json!({"key":k.as_str(),"checked":true}));
    }
    act(&e, &out, "approve", json!({"staffId":"RN-D01","reviewNote":"保留 已回查來源與檢驗結果"}));
    for path in ["/history", PATH, "/api/state"] {
        assert!(page(&e, &inc, path).contains(secret), "{path}");
    }
}

#[test]
fn earlier_followup_does_not_reveal_a_revised_answer_on_the_task_list() {
    let tmp = TempDir::new("task-answer");
    let e = new_engine(&tmp, None, None);
    let (out, inc, ex) = (login(&e, Role::Outgoing), login(&e, Role::Incoming), login(&e, Role::Executor));
    drive_to_phase(&e, BED, Phase::Receive, &out, &inc, "");
    act(&e, &inc, "ask", json!({"text":"影像結果如何"}));
    act(&e, &out, "answer", json!({"id":QID,"text":"先前的回覆"}));
    act(&e, &inc, "read", json!({}));
    act(
        &e,
        &inc,
        "questionDecision",
        json!({"id":QID,"key":"followup","text":"確認影像結果",
        "shift":"小夜班","due":"20:15","dueDate":"2099-03-01","backupShift":"值班護理主管"}),
    );
    act(&e, &inc, "accept", json!({"staffId":"RN-E01"}));
    act(&e, &out, "recall", json!({"text":"承接後再次查證"}));
    for k in ReviewKey::ALL {
        act(&e, &out, "check", json!({"key":k.as_str(),"checked":true}));
    }
    act(&e, &out, "approve", json!({"staffId":"RN-D01","reviewNote":"保留 已回查來源與檢驗結果"}));
    act(&e, &inc, "questionDecision", json!({"key":"return","id":QID,"text":"請再查明結果"}));
    act(&e, &inc, "revise", json!({}));
    act(&e, &out, "answer", json!({"id":QID,"text":"新版補充的回覆"}));
    for cookie in [&inc, &ex] {
        let tasks = page(&e, cookie, "/tasks");
        assert!(!tasks.contains("新版補充的回覆"));
        assert!(tasks.contains("先前的回覆"));
    }
    assert!(page(&e, &out, "/tasks").contains("新版補充的回覆"));
}

#[test]
fn admin_notes_cannot_be_filled_with_invisible_characters() {
    let tmp = TempDir::new("admin-visible");
    let e = new_engine(&tmp, None, None);
    let admin = login_cookie(&e, Role::Admin, Portal::Back);
    let policy = b"seq=0&engine=template&action=pause&case=EVAL-01&reason=%01%01%01%01";
    let r = e.handle(&mk_form("/admin/governance", &admin, policy));
    assert!(r.header("Location").unwrap().contains("err="));
    let risk = format!("revision=0&risk=L01&decision={}&owner=%01&residual=AB", url_encode("降低"));
    assert_eq!(e.handle(&mk_form("/admin/safety", &admin, risk.as_bytes())).status(), 422);
}

#[test]
fn kpi_text_is_cleaned_for_api_and_form_including_nested_fields() {
    let tmp = TempDir::new("kpi-visible");
    let e = new_engine(&tmp, None, None);
    let admin = login(&e, Role::Admin);
    let path = "/admin/api/evaluations/EVAL-01";
    let body = json!({"revision":0,"record":{"engine":"model","notes":"前\x01後","initial":{"reason":"說\u{200b}明"}}});
    let r = e.handle(&mk_post(path, &admin, body.to_string().as_bytes()));
    assert_eq!(r.status(), 200);
    let record = &serde_json::from_slice::<Value>(r.body()).unwrap()["record"];
    assert_eq!(record["notes"], "前後");
    assert_eq!(record["initial"]["reason"], "說明");
    let f = b"revision=1&scope=model&engine=model&evaluator=A%00B&confirmed.reason=C%01D";
    let r = e.handle(&mk_form("/admin/kpi/EVAL-01", &admin, f));
    assert_eq!(r.status(), 303);
    let record = &serde_json::from_str::<Value>(&page(&e, &admin, path)).unwrap()["record"];
    assert_eq!(record["evaluator"], "AB");
    assert_eq!(record["confirmed"]["reason"], "CD");
}
