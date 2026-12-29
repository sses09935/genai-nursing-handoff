//! No forms accept free text, uploaded audio or caller-selected files.
mod common;
use common::{login_cookie, mk_form, mk_get, workspace_dir, TempDir};
use handoff_core::{audio, engine::ServerEngine, Role};

#[test]
fn consent_is_separate_for_reading_and_every_retry() {
    let tmp = TempDir::new("speech-consent");
    let site = ServerEngine::new(workspace_dir(), tmp.path(), 18764, None, None, None);
    site.init_store().unwrap();
    let before = site.get_cases_snapshot().2;
    let route = "/audio-lab";
    let show = b"action=show&consent=yes";
    assert_ne!(site.handle(&mk_form(route, "", show)).status(), 200);
    for role in Role::ALL {
        let cookie = login_cookie(&site, role, role.portal());
        let initial = site.handle(&mk_get(route, &cookie, ""));
        let allowed = role == Role::Outgoing;
        assert_eq!(initial.status() == 200, allowed);
        let html = String::from_utf8_lossy(initial.body());
        assert_eq!(html.contains("data-audio-show"), allowed);
        assert!(
            !html.contains("data:audio")
                && !html.contains("我昨晚")
                && !html.contains("還可以回來")
        );
        let response = site.handle(&mk_form(route, &cookie, show));
        assert_eq!(response.status() == 200, allowed);
        let html = String::from_utf8_lossy(response.body());
        assert_eq!(html.contains("data-audio-row="), allowed);
        if !allowed {
            continue;
        }
        assert_eq!(html.matches("data-audio-row=").count(), 6);
        assert_eq!(html.matches("data-audio-effect=").count(), 3);
        assert!(html.contains("我昨晚沒睡好") && html.contains("還可以回來"));
        for bed in ["EVAL-01", "EVAL-10"] {
            assert!(html.contains(&format!("/intake?bed={bed}")), "{bed}");
        }
        assert!(response
            .header("Cache-Control")
            .unwrap()
            .contains("no-store"));
        assert!(response
            .header("Content-Security-Policy")
            .unwrap()
            .contains("media-src 'self' data:"));
        assert!(!initial
            .header("Content-Security-Policy")
            .unwrap()
            .contains("media-src 'self' data:"));
        assert!(!html.contains("getUserMedia") && !html.contains("type=\"file\""));
        let recorded = site.handle(&mk_get(route, &cookie, ""));
        assert!(!String::from_utf8_lossy(recorded.body()).contains("data-audio-row="));
    }
    assert_eq!(before, site.get_cases_snapshot().2);
}

#[test]
fn invalid_or_duplicate_fields_and_other_roles_cannot_start_asr() {
    let tmp = TempDir::new("speech-invalid");
    let site = ServerEngine::new(workspace_dir(), tmp.path(), 18764, None, None, None);
    site.init_store().unwrap();
    let outgoing = login_cookie(&site, Role::Outgoing, Role::Outgoing.portal());
    for body in [
        "",
        "action=show",
        "action=show&consent=0",
        "action=show&consent=yes&consent=yes",
        "action=show&consent=yes&id=T01",
        "action=retry&id=T01",
        "action=retry&consent=yes",
        "action=retry&consent=yes&id=T07",
        "action=retry&consent=yes&id=T01.wav",
        "action=retry&consent=yes&id=T01&inline=yes",
        "action=upload&consent=yes&id=T01",
    ] {
        let response = site.handle(&mk_form("/audio-lab", &outgoing, body.as_bytes()));
        assert_ne!(response.status(), 200, "{body}");
        assert!(!String::from_utf8_lossy(response.body()).contains("data-audio-live"));
    }
    let params = b"action=retry&consent=yes&id=T01";
    let incoming = login_cookie(&site, Role::Incoming, Role::Incoming.portal());
    for (u, c) in [("/audio-lab?x=1", &outgoing), ("/audio-lab", &incoming)] {
        assert_ne!(site.handle(&mk_form(u, c, params)).status(), 200)
    }
    let mut cross = mk_form("/audio-lab", &outgoing, params);
    cross.origin = "http://elsewhere.invalid";
    assert_ne!(site.handle(&cross).status(), 200);
    assert!(audio::retry(&workspace_dir(), "T15").is_err());
}

#[test]
fn first_batch_is_blind_and_verifiable_even_without_weights() {
    let raw: serde_json::Value =
        serde_json::from_str(include_str!("../evidence/week15/audio.json")).unwrap();
    let proof = audio::evidence().unwrap();
    for (i, id) in audio::IDS.iter().enumerate() {
        let item = &proof["segments"][i];
        assert_eq!(item["id"], *id);
        assert_eq!(item["needs_review"], true);
        for key in [
            "audio_sha256",
            "text",
            "file",
            "seconds",
            "tokens",
            "elapsed_ms",
            "status",
            "index",
        ] {
            assert_eq!(item[key], raw["segments"][i][key]);
        }
        assert!(raw["segments"][i].get("reference").is_none());
        assert!(item["reference"].is_string());
        assert!(item.get("audio_src").is_none());
    }
    assert_eq!(raw["segments"].as_array().unwrap().len(), 6);
    assert_eq!(proof["effects"][2]["ids"], "T06");
    assert_eq!(proof["segments"][5]["matched"], false);
    assert_eq!(proof["ready"], false);
}
