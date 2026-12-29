//! 驗收結果頁只彙整三組獨立的資料，本身不能修改。
mod common;
use common::{login_cookie,mk_form,mk_get,workspace_dir,TempDir};
use handoff_core::{engine::ServerEngine,Portal,Role,render};
use serde_json::Value;

#[test]
fn teaching_panel_is_scoped_to_admin_and_never_discloses_tapes() {
    let tmp=TempDir::new("admin-desk");
    let site=ServerEngine::new(workspace_dir(),tmp.path(),18764,None,None,None);
    site.init_store().unwrap();
    let snapshot=site.get_cases_snapshot().2;
    for role in Role::ALL{
        let ck=login_cookie(&site,role,role.portal());
        let home=site.handle(&mk_get("/admin/class",&ck,""));
        let h=String::from_utf8_lossy(home.body());
        let manager=role==Role::Admin;
        for mark in ["data-admin-desk","data-peer-dashboard","id=\"triage-summary\"","data-quality-overview","/admin/quality.json","/admin/speech","/admin/golden/peer#peer-transfer"]{
            assert_eq!(h.contains(mark),manager,"{role:?} {mark}");
        }
        for s in ["我昨晚沒睡好","我身呼吸","投 you?","data:audio","data-golden-reference"] {
            assert!(!h.contains(s));
        }
        for path in ["/admin/speech","/admin/quality.json","/admin/triage","/admin/triage.csv"] {
            let res=site.handle(&mk_get(path,&ck,""));
            assert_eq!(res.status()==200,manager,"{role:?} {path}");
        }
    }
    assert_eq!(snapshot,site.get_cases_snapshot().2);
}
#[test]
fn consent_is_local_read_only_and_never_triggers_asr() {
    let tmp=TempDir::new("admin-speech");
    let site=ServerEngine::new(workspace_dir(),tmp.path(),18764,None,None,None);
    site.init_store().unwrap();
    let start=site.get_cases_snapshot().2;
    let path="/admin/speech";
    let adm=login_cookie(&site,Role::Admin,Portal::Back);
    let page=site.handle(&mk_get(path,&adm,""));
    assert!(String::from_utf8_lossy(page.body()).contains("data-speech-consent"));
    assert!(!String::from_utf8_lossy(page.body()).contains("data-speech-row"));
    for body in ["", "consent=no","consent=yes&consent=yes","consent=yes&id=T01","consent=yes&action=retry"]{
        let r=site.handle(&mk_form(path,&adm,body.as_bytes()));
        assert_ne!(r.status(),200);
        assert!(!String::from_utf8_lossy(r.body()).contains("我昨晚"));
    }
    let other=login_cookie(&site,Role::System,Portal::Back);
    for c in ["",other.as_str()]{
        assert_ne!(site.handle(&mk_form(path,c,b"consent=yes")).status(),200);
    }
    let mut cross=mk_form(path,&adm,b"consent=yes");cross.origin="http://elsewhere.invalid";
    assert_ne!(site.handle(&cross).status(),200);
    let ok=site.handle(&mk_form(path,&adm,b"consent=yes"));
    assert_eq!(ok.status(),200);
    assert!(ok.header("Cache-Control").unwrap().contains("no-store"));
    let html=String::from_utf8_lossy(ok.body());
    assert_eq!(html.matches("data-speech-row=").count(),6);
    assert!(html.contains("正式報告還沒回來")&&html.contains("正式報告還可以回來"));
    assert!(html.find("data-speech-row=\"T04\"")<html.find("data-speech-row=\"T01\""));
    assert!(!html.contains("data:audio")&&!html.contains("data-audio-retry"));
    assert!(!String::from_utf8_lossy(site.handle(&mk_get(path,&adm,"")).body()).contains("data-speech-row"));
    assert_eq!(start,site.get_cases_snapshot().2);
}
#[test]
fn download_contains_aggregates_without_case_material() {
    let tmp=TempDir::new("admin-download");
    let site=ServerEngine::new(workspace_dir(),tmp.path(),18764,None,None,None);
    site.init_store().unwrap();
    let ck=login_cookie(&site,Role::Admin,Portal::Back);
    let r=site.handle(&mk_get("/admin/quality.json",&ck,""));
    assert_eq!(r.status(),200);
    assert!(r.header("Content-Disposition").unwrap().contains("attachment"));
    assert!(r.header("Cache-Control").unwrap().contains("no-store"));
    let doc:Value=serde_json::from_slice(r.body()).unwrap();
    assert_eq!(doc["application_release"],env!("CARGO_PKG_VERSION"));
    assert_eq!(doc["evidence_release"],"4.2.0");
    assert_eq!(doc["main"]["trials"],36);
    assert_eq!(doc["main"]["passes"],36);
    assert_eq!(doc["main"]["published"],0);
    assert_eq!(doc["salutation_pairs"]["consistent"],3);
    assert_eq!(doc["rule_recheck"]["before_passes"],3);
    assert_eq!(doc["rule_recheck"]["after_passes"],4);
    assert_eq!(doc["transcription"]["clips"],6);
    assert_eq!(doc["transcription"]["matched"],1);
    for s in ["DEMO-","EVAL-","白痰","頭暈","我昨晚","/Users/","operator","fields","username"]{assert!(!doc.to_string().contains(s))}
    for path in ["/admin/speech?consent=yes","/admin/quality.json?case=G01"]{
        assert_ne!(site.handle(&mk_get(path,&ck,"")).status(),200);
    }
    assert!(render::desk::quality_receipt(&Value::Null,&Value::Null).is_none());
}
#[test]
fn historical_release_is_not_silently_relabelled() {
    let mut doc:Value=serde_json::from_str(include_str!("../evidence/week15/report.json")).unwrap();
    assert!(handoff_core::golden::verify_report(&doc).is_ok());
    doc["release"]=serde_json::json!("4.1.9");
    assert!(handoff_core::golden::verify_report(&doc).is_err());
    doc["release"]=serde_json::json!("4.2.0");
    doc["scope"]=serde_json::json!("different data");
    assert!(handoff_core::golden::verify_report(&doc).is_err());
}
