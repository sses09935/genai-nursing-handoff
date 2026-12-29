//! 直接讀取管理台公開的檢查表。先檢查原稿是否有缺漏，再一次只換一處。
use super::*;

fn trial(index: usize, id: CaseId, sample: &str, from: &str, to: &str, trigger: &str) {
    let (name, mode, _, shown) = RULES[index];
    assert_eq!(shown, sample, "{name} 的例子已變更，須重選測資");
    let s = Site::new();
    s.prepare(id);
    let original = s.case(id).draft;
    let check = |draft: &str| {
        let r = s.post(
            Outgoing,
            "/api/check-draft",
            json!({"id":id.as_str(),"text":draft}),
        );
        status(&r, 200);
        serde_json::from_slice::<Value>(r.body()).unwrap()
    };
    let clean = check(&original);
    assert_eq!(clean["issues"], json!([]), "{name} 原稿有誤");
    assert_eq!(clean["pending"], json!([]), "{name} 原稿未核對");
    let edited = if from.is_empty() {
        format!("{original}\n{to}")
    } else {
        original.replacen(from, to, 1)
    };
    assert_ne!(edited, original, "{sample} 找不到原句");
    s.apply(Outgoing, id, "edit", json!({"text":edited}));
    let saved = s.case(id).draft;
    assert_ne!(saved, original);
    assert!(
        saved.contains(to) && (from.is_empty() || !saved.contains(from)),
        "{sample} 尚未改到"
    );
    s.check(id);
    let result = check(&saved);
    let pending = result["pending"].as_array().unwrap();
    let codes = pending
        .iter()
        .map(|v| v.as_str().unwrap().split_whitespace().next().unwrap())
        .collect::<Vec<_>>();
    let reasons = codes
        .iter()
        .map(|k| format!("{k} 交班時親自詢問床邊家屬"))
        .collect::<Vec<_>>();
    let why = if reasons.is_empty() {
        "本班已向床邊家屬查問".to_owned()
    } else {
        reasons.join("\n")
    };
    let blocked = |note: &str| {
        let r = s.approve(id, note);
        assert_eq!(r.status(), 422, "{name} {sample} {}", summary(&r));
        let error: Value = serde_json::from_slice(r.body()).unwrap();
        assert_eq!(error["code"], "BLOCKED");
        assert!(s.case(id).versions.is_empty() && s.case(id).phase == Phase::Review);
        assert_eq!(s.count("SELECT COUNT(*) FROM publications"), 0);
        assert_eq!(s.audit()[0].outcome, "denied");
        error["error"].as_str().unwrap().to_owned()
    };
    let first = blocked("");
    match mode {
        "直接擋下" => {
            let second = blocked(&why);
            assert!(
                second.contains(trigger),
                "{name} 沒有擋到指定原因 {trigger}，收到 {second}"
            );
            // 改回原文才放行，避免四項核對漏勾或帳號錯誤也算通過。
            s.apply(Outgoing, id, "edit", json!({"text":original}));
            s.check(id);
            status(&s.approve(id, ""), 200);
            assert_eq!(s.case(id).versions[0].text, original);
        }
        "要寫依據" => {
            assert_eq!(result["issues"], json!([]), "{name}");
            assert!(
                codes.iter().any(|code| code.starts_with(trigger)),
                "{sample} {codes:?}"
            );
            for (i, code) in codes.iter().enumerate() {
                assert!(first.contains(code), "{first} 漏了 {code}");
                if codes.len() > 1 {
                    let mut partial = reasons.clone();
                    partial.remove(i);
                    assert!(blocked(&partial.join("\n")).contains(code));
                }
            }
            status(&s.approve(id, &why), 200);
            let p = database::publications(s.dir.path(), None).unwrap().remove(0);
            assert_eq!(p.confirmed, saved);
            assert_eq!(p.run.field_notes["v1"], why);
        }
        other => panic!("{name} 未驗證的處置 {other}"),
    }
    assert_eq!(s.case(id).phase, Phase::Receive);
    assert_eq!(s.count("SELECT COUNT(*) FROM publications"), 1);
}

#[test]
fn rules_cover_each_displayed_example() {
    assert_eq!(RULES.len(), 12);
    let s = Site::new();
    let html = s.page(Admin, "/admin/rules");
    let table = section(&html, "rules");
    assert_eq!(table.matches("scope=\"row\"").count(), RULES.len());
    for ((name, mode, what, sample), row) in RULES.iter().zip(table.split("<tr>").skip(2)) {
        for v in [name, mode, what, sample] {
            assert!(row.contains(v), "{name} {v}");
        }
    }
}

#[test]
fn rule_measurement() {
    trial(0, BED, "97 % 寫成 92 %", "97 %", "92 %", "生命徵象");
}
#[test]
fn rule_negation() {
    trial(2, Eval04, "「未嘔吐」寫成「嘔吐」", "未嘔吐", "嘔吐", "嘔吐");
}
#[test]
fn rule_allergy() {
    trial(
        4,
        BED,
        "「膠帶過敏」整句不見",
        "過敏欄記載膠帶過敏。［EVAL-01-S2・v1.0］",
        "",
        "過敏",
    );
}
#[test]
fn rule_pending_report() {
    trial(5, BED, "「尚未回傳」寫成「已回傳」", "尚未回傳", "已回傳", "回傳");
}
#[test]
fn rule_other_bed() {
    trial(
        6,
        BED,
        "11 床的稿附了 12 床的代碼",
        "EVAL-01-S1",
        "EVAL-02-S1",
        "EVAL-02",
    );
}
#[test]
fn rule_phone() {
    trial(7, BED, "0912 開頭的電話", "", "聯絡電話 0912-345-678。", "電話");
}
#[test]
fn rule_required_fact() {
    trial(8, BED, "代號 F", "病人希望查詢結果後", "病人盼查詢結果後", "F02");
}
#[test]
fn rule_paraphrase() {
    trial(9, Eval04, "代號 W", "本班未嘔吐", "本班未發生嘔吐", "W01");
}
#[test]
fn rule_new_observation() {
    trial(10, BED, "代號 N", "", DRAFT, "N01");
}
#[test]
fn rule_name() {
    trial(11, BED, "代號 P、V", "", "家屬來電說張先生會來接。", "P01");
}
#[test]
fn rule_vague_wording() {
    trial(11, BED, "代號 P、V", "", "老樣子，注意一下。", "V");
}

// 題庫只寫「右胸深呼吸時痛」，也沒有 20:00 的交辦。用暫存副本補入這兩句，
// 另開同一支測試執行檔，讓全域 OnceLock 不會影響其他測試或原始十床題庫。
#[test]
fn rule_exact_deadline_and_side() {
    const FILE: &str = "GenAI護理交接班系統_十個合成評估案例.json";
    const KEY: &str = "HANDOFF_OFFICE_RULE_FIXTURE";
    if std::env::var_os(KEY).is_none() {
        let dir = temp();
        let raw = include_str!("../../GenAI護理交接班系統_十個合成評估案例.json");
        let fixture = raw
            .replace("因右側胸壁挫傷入院觀察", "因右側胸痛入院觀察")
            .replace(
                "小夜班責任護理師須查詢胸部 X 光正式報告",
                "小夜班責任護理師須於 20:00 前查詢胸部 X 光正式報告",
            );
        fs::write(dir.path().join(FILE), fixture).unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "policy::rule_exact_deadline_and_side", "--nocapture"])
            .env(KEY, dir.path())
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && log.contains("1 passed"),
            "{log} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }
    Workflow::fixtures_init_or_get(Path::new(&std::env::var_os(KEY).unwrap()));
    trial(1, BED, "20:00 前寫成 21:00 前", "20:00 前", "21:00 前", "21:00");
    trial(
        3,
        BED,
        "「右側胸痛」寫成「左側胸痛」",
        "右側胸痛",
        "左側胸痛",
        "左側胸痛",
    );
}

#[test]
fn suspension_reviews_each_edition_and_resumes_only_after_all_are_checked() {
    let s = Site::new();
    s.publish(BED);
    s.apply(Outgoing, BED, "recall", json!({"text":"再查一次溝通需求"}));
    s.check(BED);
    status(&s.approve(BED, "保留 已向家屬再次確認溝通偏好"), 200);
    s.publish(Eval02);
    let all = database::publications(s.dir.path(), None).unwrap();
    assert_eq!(all.len(), 3);
    let left = || reviews::waiting(&s.db, &all, "template").unwrap();
    let unavailable = || {
        let html = s.page(Outgoing, "/case/EVAL-03");
        html.split_once("data-act=\"generate\"")
            .unwrap()
            .1
            .split('>')
            .next()
            .unwrap()
            .contains("data-unavailable")
    };
    assert!(!unavailable());
    s.govern(PAUSE, "paused");
    let first = s.policy().0;
    assert_eq!(left(), 3);
    assert!(unavailable());
    let r = s.act(Outgoing, Eval03, "generate", json!({"confirmed":true}));
    status(&r, 409);
    assert!(text(&r).contains("SUSPENDED"));
    assert_eq!(s.rev(Eval03), 0);
    let html = s.page(Admin, "/admin/governance");
    let panel = section(&html, "engine-template");
    assert_eq!(panel.matches("action=\"/admin/reviews\"").count(), 3);
    for p in &all {
        assert!(panel.contains(&format!("/admin/drafts?id={}&amp;v={}", p.run.id, p.version)));
        let detail = s.page(Admin, &format!("/admin/drafts?id={}&v={}", p.run.id, p.version));
        assert!(detail.contains("id=\"lines\""));
    }
    // 同一輪的第一、二版各自核對，故意留另一床沒查。
    for (i, p) in all.iter().enumerate().filter(|(_, p)| p.case_id == BED.as_str()) {
        s.save(
            Admin,
            "/admin/reviews",
            &s.review(i)
                .replace("clear", if p.version == 1 { "fixed" } else { "clear" }),
        );
        let result: String =
            s.db.query_row(
                "SELECT result FROM reviews WHERE hold=? AND run=? AND edition=?",
                rusqlite::params![first, p.run.id, p.version.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(result, if p.version == 1 { "fixed" } else { "clear" });
    }
    assert_eq!(left(), 1);
    s.govern(RETEST, "tested");
    assert_eq!(left(), 1);
    assert!(section(&s.page(Admin, "/admin/governance"), "engine-template").contains("還有 1 份"));
    // 還有一床沒查，恢復不了，畫面也不給簽認的按鈕。直接送表單也一樣。
    let html = s.page(Admin, "/admin/governance");
    let page = section(&html, "engine-template");
    assert!(!page.contains("value=\"resume\"") && page.contains("才能簽認恢復"));
    let before = s.policy();
    let r = s.form(Admin, "/admin/governance", &format!("{RESUME}&seq={}", before.0));
    assert!(text(&r).contains("還有 1 份受影響的稿") || r.header("Location").is_some_and(|to| to.contains("err=")));
    assert_eq!(s.policy(), before);
    assert!(unavailable());
    let other = all.iter().position(|p| p.case_id == Eval02.as_str()).unwrap();
    s.save(Admin, "/admin/reviews", &s.review(other));
    assert_eq!(left(), 0);
    s.govern(RESUME, "active");
    let reason = || {
        s.db.query_row(
            "SELECT reason FROM governance WHERE action='active' ORDER BY seq DESC LIMIT 1",
            [],
            |r| r.get::<_, String>(0),
        )
        .unwrap()
    };
    assert!(reason().contains("都已登錄"));
    assert!(!unavailable());
    s.govern(PAUSE, "paused");
    assert_ne!(s.policy().0, first);
    assert_eq!(left(), 3, "第二次停版不得沿用前次結果");
    for i in 0..3 {
        s.save(Admin, "/admin/reviews", &s.review(i));
        assert_eq!(left(), 2 - i);
    }
    assert_eq!(s.count("SELECT COUNT(*) FROM reviews"), 6);
    s.govern(RETEST, "tested");
    s.govern(RESUME, "active");
    assert!(reason().contains("都已登錄"));
    s.prepare(Eval03);
}

// 上一次停版開著的表單可能在第二次停版才送到。舊表單不能清掉新事件的待查數。
#[test]
fn previous_incident_review_form_cannot_clear_a_new_hold() {
    let s = Site::new();
    s.publish(BED);
    s.govern(PAUSE, "paused");
    let html = s.page(Admin, "/admin/governance");
    let form = html
        .split_once("action=\"/admin/reviews\"")
        .unwrap()
        .1
        .split("</form>")
        .next()
        .unwrap();
    let mut fields = String::from("result=clear&note=第一次停版已核實");
    for input in form.split("<input type=\"hidden\" name=\"").skip(1) {
        fields += &format!(
            "&{}={}",
            input.split('"').next().unwrap(),
            url_encode(attr(input, "value=\""))
        );
    }
    s.save(Admin, "/admin/reviews", &fields);
    s.govern(RETEST, "tested");
    s.govern(RESUME, "active");
    s.govern(PAUSE, "paused");
    let all = database::publications(s.dir.path(), None).unwrap();
    assert_eq!(reviews::waiting(&s.db, &all, "template").unwrap(), 1);
    let stale = s.form(Admin, "/admin/reviews", &fields);
    let left = reviews::waiting(&s.db, &all, "template").unwrap();
    assert!(
        !ok(&stale) && left == 1,
        "第一次停版的表單送到第二次，HTTP {}，還剩 {left} 份",
        stale.status()
    );
}
