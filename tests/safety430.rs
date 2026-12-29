//! End-to-end checks for the separate synthetic exercises, storage and export.
mod common;
use common::{login_cookie, mk_form, mk_get, new_engine, TempDir};
use handoff_core::{backup, Portal, Role};
use serde_json::Value;

#[test]
fn admin_pages_never_change_ward_progress_or_grant_front_access() {
    let dir = TempDir::new("safety-pages");
    let site = new_engine(&dir, None, None);
    let prior = site.get_cases_snapshot();
    let admin = login_cookie(&site, Role::Admin, Portal::Back);
    let system = login_cookie(&site, Role::System, Portal::Back);
    for route in [
        "/admin/safety",
        "/admin/safety/checks",
        "/admin/safety?risk=A01",
        "/admin/safety/drill",
        "/admin/safety/drill?paper=1",
        "/admin/safety/human",
        "/admin/safety/value",
        "/admin/safety/export.json",
    ] {
        assert_eq!(site.handle(&mk_get(route, &system, "")).status(), 403);
        assert_eq!(site.handle(&mk_get(route, "", "")).status(), 303);
        let r = site.handle(&mk_get(route, &admin, ""));
        assert_eq!(r.status(), 200, "{route}");
        let s = String::from_utf8_lossy(r.body());
        assert!(!s.contains("role=\"alert\""), "{route}");
        assert!(!s.contains("本機資料/") && !s.contains("登入密碼"));
        if route == "/admin/safety/value" {
            assert!(s.find("有沒有漏掉事情").unwrap() < s.find("哪一種省時").unwrap());
        }
        if route == "/admin/safety/checks" {
            assert!(s.contains("建議的放行標準") && s.contains("這批三項都達到。"));
        }
    }
    assert_eq!(site.handle(&mk_get("/safety", &admin, "")).status(), 404);
    assert_eq!(
        site.handle(&mk_get("/admin/safety/batch.json", &system, ""))
            .status(),
        403
    );
    assert_eq!(
        site.handle(&mk_form("/admin/safety", &system, b"revision=0"))
            .status(),
        403
    );
    assert_eq!(site.get_cases_snapshot(), prior);
    site.stop();
}

#[test]
fn risk_decisions_require_evidence_and_survive_an_isolated_restore() {
    let dir = TempDir::new("risk-ledger");
    let site = new_engine(&dir, None, None);
    let admin = login_cookie(&site, Role::Admin, Portal::Back);
    let post = |v: &str| {
        site.handle(&mk_form("/admin/safety", &admin, v.as_bytes()))
            .status()
    };
    let part = "risk=A01&residual=可能漏列%3Ctest%3E&owner=RN01";
    assert_eq!(post(&format!("revision=0&{part}&decision=接受")), 422);
    assert_eq!(post(&format!("revision=0&{part}&decision=降低")), 303);
    assert_eq!(post(&format!("revision=0&{part}&decision=降低")), 409);
    let proof="&ack=yes&severity=重大&expected=錯誤放行零件&test=原件核對&evidence=SYN-01&result=一題攔截&monitor=按版重測&next=2030-12-30";
    assert_eq!(
        post(&format!(
            "revision=1&{part}&decision=接受{proof}&reviewer=rn01"
        )),
        422
    );
    assert_eq!(
        post(&format!(
            "revision=1&{part}&decision=接受{proof}&reviewer=QA02"
        )),
        303
    );
    let r = site.handle(&mk_get("/admin/safety?risk=A01", &admin, ""));
    let page = String::from_utf8_lossy(r.body());
    assert!(page.contains("&lt;test&gt;") && !page.contains("<test>"));
    let res = site.handle(&mk_get("/admin/safety/export.json", &admin, ""));
    let doc: Value = serde_json::from_slice(res.body()).unwrap();
    assert_eq!(
        doc["sections"]["/safety"]["data"]["A01"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(doc["catalog"].as_array().unwrap().len(), 13);
    assert_eq!(doc["checks"]["total"], doc["checks"]["passed"]);
    site.stop();
    let path = dir.path().join("copy.json");
    std::fs::write(&path, backup::export(dir.path()).unwrap()).unwrap();
    let restored = dir.path().join("restored");
    backup::restore(&path, &restored).unwrap();
    let got: Value = serde_json::from_str(
        &handoff_core::database::setting(
            &handoff_core::database::open(&restored).unwrap(),
            "workshop.v1/safety",
        )
        .unwrap()
        .unwrap(),
    )
    .unwrap();
    assert_eq!(got["data"], doc["sections"]["/safety"]["data"]);
}

#[test]
fn active_deck_stays_private_and_cannot_be_overwritten_by_old_tab() {
    let dir = TempDir::new("safety-human");
    let site = new_engine(&dir, None, None);
    let admin = login_cookie(&site, Role::Admin, Portal::Back);
    let form = b"revision=0&op=start&mode=practice&stage=before&experience=undisclosed&code=";
    for expected in [303, 409] {
        let r = site.handle(&mk_form("/admin/safety/human", &admin, form));
        assert_eq!(
            r.status(),
            expected,
            "{}",
            String::from_utf8_lossy(r.body())
        );
    }
    let export = site.handle(&mk_get("/admin/safety/export.json", &admin, ""));
    let doc: Value = serde_json::from_slice(export.body()).unwrap();
    let human = &doc["sections"]["/safety/human"]["data"];
    assert_eq!(human["active_excluded"], true);
    assert!(!human.to_string().contains("deck"));
    assert_eq!(human["rounds"].as_array().unwrap().len(), 0);
    assert_eq!(doc["sections"]["/safety"]["revision"], 0);
    site.stop();
}
