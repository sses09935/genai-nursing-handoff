mod common;
use common::*;
use handoff_core::{
    assessment::Batch, database, engine::ServerEngine, eval::EvaluationStore, generation,
    workflow::Workflow, Portal, Role,
};
const POST: &str = "/admin/kpi/EVAL-01";
fn store(dir: &TempDir) -> EvaluationStore {
    let mut s = EvaluationStore::new(dir.path(), Workflow::fixtures().cases[3..].to_vec());
    s.ensure_loaded().unwrap();
    s
}
fn setup(dir: &TempDir) -> (ServerEngine, String) {
    let e = new_engine(dir, None, None);
    let c = login_cookie(&e, Role::Admin, Portal::Back);
    (e, c)
}
fn kpi_form(rev: i64, initial: &str, grade: i64, mode: &str) -> String {
    let (m, p) = if mode == "template" {
        (generation::TEMPLATE, generation::RULES)
    } else {
        (generation::MODEL, generation::PROMPT)
    };
    let mut s=format!("batch=Trial&attempt=2&scope={mode}&engine={mode}&modelVersion={m}&promptVersion={p}&revision={rev}&initial.text={initial}&initial.status=graded&initial.grade={grade}&initial.reason=reason{grade}&confirmed.text=Final&confirmed.status=graded&confirmed.grade=0&confirmed.reason=reviewed&evaluator=QA");
    for i in 0..9 {
        s.push_str(&format!("&facts.{i}=present"))
    }
    s
}
fn save(e: &ServerEngine, c: &str, body: &str) {
    let res = e.handle(&mk_form(POST, c, body.as_bytes()));
    assert_eq!(res.status(), 303, "{}", String::from_utf8_lossy(res.body()));
    assert!(res.header("Location").unwrap().contains("msg="));
}
fn read(e: &ServerEngine, c: &str, path: &str) -> String {
    let response = e.handle(&mk_get(path, c, ""));
    assert_eq!(response.status(), 200);
    String::from_utf8_lossy(response.body()).into_owned()
}
#[test]
fn changed_draft_with_fresh_review_keeps_its_grade_and_suspends_only_its_model() {
    let dir = TempDir::new("fidelity");
    let (e, c) = setup(&dir);
    let b = Batch::new("Trial", "model", "2").unwrap();
    save(&e, &c, &kpi_form(0, "First", 0, "model"));
    let page = read(
        &e,
        &c,
        "/admin/kpi/EVAL-01?batch=Trial&attempt=2&scope=model",
    );
    assert!(
        page.contains("name=\"refreshed.initial\" value=\"\"")
            && page.contains("name=\"refreshed.confirmed\" value=\"\"")
    );
    let revised = kpi_form(1, "Revised", 3, "model").replace("facts.2=present", "facts.2=missing")
        + "&refreshed.initial=yes";
    save(&e, &c, &revised);
    let v = store(&dir).batch_view(&b).unwrap();
    let r = &v.cached_records[0].record;
    assert_eq!(r.initial.text, "Revised");
    assert_eq!(r.initial.grade, Some(3));
    assert_eq!(r.initial.reason, "reason3");
    assert_eq!(r.confirmed.grade, Some(0));
    assert_eq!(v.cached_summary.general.required, 9);
    assert_eq!(v.cached_summary.general.missing, 1);
    assert_eq!(v.cached_summary.initial.moderate, 1);
    assert!(v.cached_summary.stop_required);
    assert!(database::allowed(dir.path(), &generation::round("model")).is_err());
    assert!(database::allowed(dir.path(), &generation::round("template")).is_ok());
    // 停用後先看得到要回查哪些稿，事故床位不預選。
    let page = read(&e, &c, "/admin/governance");
    assert_eq!(page.matches("用這個版本起草、後來發布的稿 <span>0 份</span>").count(), 2);
    assert!(page.contains("這個版本停用時，已發布的稿會列在這裡"));
    assert!(page.contains(r#"<option value="">請選實際出錯的床</option>"#));
    let page = read(&e, &c, "/admin/evidence");
    let at = |text: &str| page.find(text).unwrap_or_else(|| panic!("{text}"));
    assert!(at("歷次評估") < at("逐床工時比較"));
    e.stop();
}
#[test]
fn prior_review_does_not_follow_changed_text_or_an_unreviewed_final() {
    let dir = TempDir::new("fidelity");
    let (e, c) = setup(&dir);
    let b = Batch::new("Trial", "model", "2").unwrap();
    save(&e, &c, &kpi_form(0, "First", 0, "model"));
    let revised = kpi_form(1, "Revised", 0, "model")
        .replace("confirmed.text=Final", "confirmed.text=NewFinal")
        .replace("confirmed.grade=0", "confirmed.grade=2")
        + "&refreshed.confirmed=yes";
    save(&e, &c, &revised);
    let v = store(&dir).batch_view(&b).unwrap();
    let r = &v.cached_records[0].record;
    assert_eq!(r.initial.grade, None);
    assert!(r.facts.iter().all(String::is_empty));
    assert_eq!(r.confirmed.grade, Some(2));
    assert_eq!(v.cached_summary.confirmed.moderate, 1);
    assert!(v.cached_summary.stop_required);
    e.stop();
}
#[test]
fn template_labels_do_not_mutate_original_text() {
    let dir = TempDir::new("fidelity");
    let (e, c) = setup(&dir);
    let b = Batch::new("Trial", "template", "2").unwrap();
    let body = kpi_form(0, "A／B", 0, "template") + "&notes=Check_A／B_先 A 後 B_B · AI 首次原稿";
    save(&e, &c, &body);
    let v = store(&dir).batch_view(&b).unwrap();
    let html = read(
        &e,
        &c,
        "/admin/kpi/EVAL-01?batch=Trial&attempt=2&scope=template",
    );
    assert_eq!(v.cached_records[0].record.initial.text, "A／B");
    assert!(
        html.contains("\nA／B</textarea>")
            && html.contains("Check_A／B_先 A 後 B_B · AI 首次原稿</textarea>")
    );
    assert!(
        html.contains("C · 固定範本首次原稿")
            && html.contains("A／C 執行次序")
            && html.contains("先 A 後 C")
    );
    let overview = read(&e, &c, "/admin/kpi?batch=Trial&attempt=2&scope=template");
    assert!(
        overview.contains("有效 A／C 配對")
            && overview.contains("A 減 C")
            && overview.contains("A 人工／C 覆核")
    );
    assert!(!overview.contains("有效 A／B 配對"));
    let model = read(&e, &c, "/admin/kpi?batch=Trial&attempt=2&scope=model");
    assert!(
        model.contains("有效 A／B 配對")
            && model.contains("A 減 B")
            && model.contains("A 人工／B 覆核")
    );
    e.stop();
}
#[test]
fn rejected_form_renders_in_place_and_can_be_corrected_without_losing_review() {
    let dir = TempDir::new("fidelity");
    let (e, c) = setup(&dir);
    let b = Batch::new("Trial", "model", "2").unwrap();
    save(&e, &c, &kpi_form(0, "First", 0, "model"));
    let body=kpi_form(1,"RevisedFromDraft",3,"model")+"&refreshed.initial=yes&a.startedAt=2026-12-10T12:00&a.endedAt=2026-12-10T12:01&a.humanMinutes=2&notes=SaveMyEdits%26More&stopFlags=missed-warning&b.fallback=on";
    let res = e.handle(&mk_form(POST, &c, body.as_bytes()));
    assert_eq!(res.status(), 422);
    assert!(res.header("Location").is_none());
    let html = String::from_utf8_lossy(res.body());
    for field in [
        "SaveMyEdits&amp;More",
        "RevisedFromDraft",
        "name=\"revision\" value=\"1\"",
        "name=\"refreshed.initial\" value=\"yes\"",
        "name=\"batch\" value=\"Trial\"",
        "name=\"attempt\" value=\"2\"",
        "name=\"scope\" value=\"model\"",
        "name=\"b.fallback\" checked",
        "value=\"missed-warning\" checked",
        "value=\"3\" selected",
        "data-retained",
    ] {
        assert!(html.contains(field), "lost {field}");
    }
    assert_eq!(
        store(&dir).batch_view(&b).unwrap().cached_records[0].revision,
        1
    );
    assert!(database::allowed(dir.path(), &generation::round("model")).is_ok());
    save(&e, &c, &body.replace("humanMinutes=2", "humanMinutes=1"));
    let v = store(&dir).batch_view(&b).unwrap();
    assert_eq!(v.cached_records[0].record.initial.grade, Some(3));
    assert_eq!(v.cached_records[0].record.notes, "SaveMyEdits&More");
    assert_eq!(
        store(&dir)
            .batch_view(&b.opposite())
            .unwrap()
            .cached_records[0]
            .revision,
        0
    );
    e.stop();
}
#[test]
fn simultaneous_edits_get_a_private_conflict_page_with_the_original_revision() {
    let dir = TempDir::new("fidelity");
    let (e, c) = setup(&dir);
    let b = Batch::new("Trial", "template", "2").unwrap();
    save(&e, &c, &kpi_form(0, "Stored", 0, "template"));
    let body = kpi_form(0, "MyUnsavedDraft", 0, "template") + "&notes=ConflictingEdits";
    let res = e.handle(&mk_form(POST, &c, body.as_bytes()));
    assert_eq!(res.status(), 409);
    assert!(res.header("Location").is_none());
    assert!(res.header("Cache-Control").unwrap().contains("no-store"));
    let html = String::from_utf8_lossy(res.body());
    for value in [
        "MyUnsavedDraft",
        "ConflictingEdits",
        "name=\"revision\" value=\"0\"",
        "name=\"scope\" value=\"template\"",
        "name=\"attempt\" value=\"2\"",
        "另開最新紀錄",
    ] {
        assert!(html.contains(value), "lost {value}");
    }
    let v = store(&dir).batch_view(&b).unwrap();
    assert_eq!(v.cached_records[0].record.initial.text, "Stored");
    assert_eq!(v.cached_records[0].revision, 1);
    e.stop();
}
