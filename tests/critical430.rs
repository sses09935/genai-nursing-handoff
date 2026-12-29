//! Synthetic publication tests. Original text and cites are derived from
//! registered fixtures. No live progress, model files or patient data.
mod common;
use common::*;
use handoff_core::{
    clinical,
    engine::AbortToken,
    generation, isbar,
    workflow::{ActionPayload, Workflow},
    CaseId, CaseState, Phase, Portal, ReviewKey, Role,
};
use serde_json::json;

fn draft(id: CaseId) -> CaseState {
    let mut state = Workflow::initial_state()[id.idx()].clone();
    if !state.resolved {
        state = apply(id, &state, "resolve", "").unwrap();
    }
    state.phase = Phase::Review;
    state.checks = ReviewKey::ALL.to_vec();
    state.draft =
        generation::template(Workflow::fixtures().fixture(id), &state, &AbortToken::new()).draft;
    state
}

fn apply(
    id: CaseId,
    state: &CaseState,
    action: &str,
    note: &str,
) -> Result<CaseState, handoff_core::AppError> {
    Workflow::apply(
        state,
        id,
        action,
        &ActionPayload {
            text: Some(note.into()),
            ..Default::default()
        },
        false,
        1_800_000_000_000,
    )
}

#[test]
fn all_thirteen_unchanged_references_and_supplements_still_publish() {
    for id in CaseId::ALL {
        let s = draft(id);
        assert_eq!(clinical::pending(id, &s), Vec::<String>::new(), "{}", id.as_str());
        let signed = apply(id, &s, "approve", "").unwrap();
        let mut revised = apply(id, &signed, "updateSource", "").unwrap();
        revised.checks = ReviewKey::ALL.to_vec();
        assert_eq!(
            apply(id, &revised, "approve", "").unwrap().versions.len(),
            2
        );
        revised.draft = revised.draft.replace("須補註查詢時間", "免記錄查詢時間");
        assert!(apply(id, &revised, "approve", "已查詢後補註").is_err());
    }
}

#[test]
fn decimal_spelling_is_still_blocked_but_explains_the_zero() {
    let id = CaseId::Eval01;
    let state = draft(id);
    for (from, to, same) in [
        ("36.8", "36.80", true),
        ("36.8", "36.800", true),
        ("82 次", "82.0 次", true),
        ("36.8", "368", false),
        ("36.8", "3.68", false),
        ("36.8", "36.81", false),
        ("36.8", "36.800000000000001", false),
        ("132/76", "132/76.0", false),
        ("14:15", "14:15.0", false),
        ("0–10", "0–10.0", false),
        ("36.8", "36.80 mg", false),
    ] {
        let mut changed = state.clone();
        changed.draft = state.draft.replacen(from, to, 1);
        assert_ne!(changed.draft, state.draft);
        let error = apply(id, &changed, "approve", "已查核來源").unwrap_err();
        let msg = error.message;
        assert_eq!(msg.contains("數值相同"), same, "{to} {msg}");
        if same {
            for word in ["結尾", "0", from.split_whitespace().next().unwrap(), "小數點", "10 倍"] {
                assert!(msg.contains(word), "{msg}");
            }
        }
    }
}

#[test]
fn six_measurements_on_each_bed_reject_value_or_oxygen_changes() {
    let mut checked = 0;
    for id in CaseId::ALL {
        let state = draft(id);
        let vitals = state
            .sources
            .iter()
            .find_map(|s| s.vitals.as_ref())
            .unwrap();
        assert_eq!(vitals.len(), 6);
        for item in vitals {
            let mut revised = state.clone();
            let old = format!("{} {}", item.label, item.value);
            let new = format!("{} 待訂正", item.label);
            assert!(revised.draft.contains(&old));
            revised.draft = revised.draft.replacen(&old, &new, 1);
            assert!(clinical::issues(id, &revised)
                .iter()
                .any(|m| m.contains("生命徵象")));
            assert!(apply(id, &revised, "approve", "F04 已核對修改內容").is_err());
            checked += 1;
        }
    }
    assert_eq!(checked, 78);
}

#[test]
fn no_note_can_justify_conflicting_measurements_assignments_or_status() {
    for (id, before, after) in [
        (CaseId::Eval01, "SpO₂ 97 %", "SpO₂ 92 %"),
        (CaseId::Eval01, "血壓 132/76 mmHg", "血壓 132/76 mg"),
        (CaseId::Eval01, "小夜班責任護理師須查詢", "須查詢"),
        (CaseId::Eval01, "尚未回傳", "已回傳"),
        (CaseId::Eval01, "右胸深呼吸時痛 3 分", "左胸深呼吸時痛 3 分"),
        (CaseId::Eval01, "過敏欄記載膠帶過敏。", ""),
        (
            CaseId::Eval01,
            "心率 82 次／分",
            "心率 82 次／分，另記 70 次／分",
        ),
        (CaseId::Eval01, "SpO₂ 97 %", "SpO₂ 97 %，另記 SpO₂ 92 %"),
        (CaseId::Eval01, "14:15 體溫", "14:25 體溫"),
        (CaseId::Eval05, "新增一筆", "未新增一筆"),
        (CaseId::Eval09, "550 mL", "550 L"),
        (CaseId::Eval10, "讀取 14:25", "讀取 13:25"),
        (
            CaseId::Demo02,
            "排程室回覆明日檢查為 10:00",
            "排程室回覆明日檢查為 09:00",
        ),
    ] {
        let mut s = draft(id);
        assert!(s.draft.contains(before), "{before}");
        s.draft = s.draft.replacen(before, after, 1);
        assert!(!clinical::issues(id, &s).is_empty(), "{before} -> {after}");
        assert!(apply(id, &s, "approve", "F04 已核對並重新整理").is_err());
    }
}

#[test]
fn fallback_accepts_the_original_text_button_but_not_the_rejected_reply() {
    let id = CaseId::Demo01;
    let mut s = draft(id);
    s.manual = true;
    let src = s.sources.iter().find(|v| v.id.ends_with("-P2")).unwrap();
    let note = src
        .fields
        .as_ref()
        .unwrap()
        .iter()
        .find(|f| f.label == "本班病況")
        .unwrap()
        .text
        .to_string();
    let stamp = format!("{} {}", src.time, note);
    assert!(s.draft.contains(&stamp));
    s.details.round.engine = "model".into();
    s.details.round.status = "fallback".into();
    s.details.round.raw = note.replace("白痰", "白痠");
    s.draft = s.draft.replace(&stamp, &format!("本班病況　{note}"));
    // 新的人工稿要寫出床號、年齡與性別，（合成案例）只有舊稿能用。
    assert!(clinical::issues(id, &s).join("").contains("「01 床」「68 歲女性」"));
    s.draft = Workflow::identified(Workflow::fixtures().fixture(id), &s.sources, &s.draft);
    assert!(apply(id, &s, "approve", "").is_ok());
    s.draft = s.draft.replace(&note, &s.details.round.raw);
    assert!(clinical::issues(id, &s)
        .iter()
        .any(|v| v.contains("已攔截")));
    assert!(apply(id, &s, "approve", "已核對原文").is_err());
}

#[test]
fn require_one_reason_per_paraphrased_fact_without_losing_previous_content() {
    let id = CaseId::Eval01;
    let mut s = draft(id);
    s.draft = s
        .draft
        .replace("小夜班責任護理師須查詢", "小夜班責任護理師要查詢")
        .replace("病人希望查詢結果後", "病人盼查詢結果後");
    let pending = clinical::needs_review(id, &s);
    assert_eq!(pending.len(), 2);
    assert!(pending[0].starts_with("F02") && pending[1].starts_with("F09"));
    assert!(clinical::issues(id, &s).is_empty());
    for note in [
        "",
        "已確認沒有問題",
        "F02 已核對原意相同",
        "F02 已核對原意相同\nF02 再次確認無誤",
    ] {
        assert!(apply(id, &s, "approve", note).is_err());
    }
    let reason = "F02 核對本人溝通偏好\nF09 僅調整交辦語氣";
    let published = apply(id, &s, "approve", reason).unwrap();
    assert_eq!(published.details.round.field_notes["v1"], reason);
    assert_eq!(published.versions[0].text, s.draft);
    let mut missing = draft(id);
    missing.draft = missing
        .draft
        .replace("病人希望查詢結果後以華語當面告知本人。", "");
    assert!(apply(id, &missing, "approve", "F02 核對本人溝通偏好").is_err());
}

#[test]
fn source_snapshot_and_field_must_match() {
    let id = CaseId::Eval01;
    let mut s = draft(id);
    s.draft = s.draft.replace("EVAL-01-V1・v1.0", "EVAL-01-P3・v1.0");
    assert!(!clinical::issues(id, &s).is_empty());
    let mut s = draft(id);
    s.sources.to_mut()[0].version = "v2.0".into();
    s.draft = s.draft.replace("EVAL-01-S1・v1.0", "EVAL-01-S1・v2.0");
    assert!(apply(id, &s, "approve", "已重新核對").is_err());
}

#[test]
fn saved_manual_and_template_edits_cannot_publish_inconsistent_value() {
    for manual in [true, false] {
        let dir = TempDir::new("critical430");
        let engine = new_engine(&dir, None, None);
        let out = login_cookie(&engine, Role::Outgoing, Portal::Front);
        let id = CaseId::Eval01;
        if manual {
            drive_to_phase(&engine, id, Phase::Review, &out, "", "");
        } else {
            assert_eq!(
                post_action(&engine, &out, id, "generate", r#"{"confirmed":true}"#).status(),
                200
            );
        }
        let current = case_snapshot(&engine, id);
        let changed = current.draft.replace("SpO₂ 97 %", "SpO₂ 92 %");
        assert_ne!(current.draft, changed);
        let post = |action, payload: serde_json::Value| {
            post_action(&engine, &out, id, action, &payload.to_string()).status()
        };
        assert_eq!(post("edit", json!({"text":changed})), 200);
        for k in ReviewKey::ALL {
            assert_eq!(post("check", json!({"key":k.as_str(),"checked":true})), 200);
        }
        for note in ["", "已對照原件重新整理", "F04 已保留必要數值"] {
            assert_eq!(
                post(
                    "approve",
                    json!({"staffId":Role::Outgoing.staff_id().unwrap(),"reviewNote":note})
                ),
                422
            );
        }
        let saved = case_snapshot(&engine, id);
        assert_eq!(saved.phase, Phase::Review);
        assert_eq!(saved.draft, changed);
        assert!(saved.versions.is_empty());
        engine.stop();
    }
}

#[test]
fn the_identity_field_accepts_added_words_but_not_another_bed_or_age() {
    for id in CaseId::ALL {
        let mut s = draft(id);
        let fx = Workflow::fixtures().fixture(id);
        let coded = isbar::parse(&s.draft).unwrap()[0].clone();
        s.draft = Workflow::identified(fx, &s.sources, &s.draft);
        let mut parts = isbar::parse(&s.draft).unwrap();
        let original = parts[0].clone();
        let bed = fx.bed.replace('床', " 床");
        let (before, _) = original.split_once(" 歲").unwrap();
        let age = &before[before.len() - 2..];
        let mut post = |identity: String, note: &str| {
            parts[0] = identity;
            s.draft = isbar::serialize_owned(&parts);
            apply(id, &s, "approve", note).is_ok()
        };
        // 加註要寫明依據。只差標點不必。
        for noted in [
            format!("{original}家屬在旁。"),
            original.replacen('［', "家屬在旁。［", 1),
            original.replacen("。 ", "。家屬在旁。 ", 1),
            format!("{coded}家屬扶著下床。"),
        ] {
            assert!(!post(noted.clone(), ""), "{noted}");
            assert!(post(noted.clone(), "N01 交班時親眼所見"), "{noted}");
        }
        let mut publish = |identity: String| post(identity, "");
        assert!(publish(original.clone()));
        assert!(publish(original.replacen('。', "，", 1)), "{original}");
        assert!(!publish(original.replacen(&bed, "09 床", 1)), "{bed}");
        assert!(!publish(original.replacen(age, "18", 1)), "{age}");
        assert!(!publish(original.replacen("科，", "部，", 1)), "{original}");
        assert!(!publish(coded.replacen("科，", "部，", 1)), "{coded}");
        assert!(!publish(format!("{coded}病人其實是九床。")), "{coded}");
        assert!(!publish(original.replacen(&bed, "九床", 1).replacen(&format!("{age} 歲"), "六十六歲", 1)));
        assert!(!publish(format!("{original}病人其實是九床，八十歲。")));
        assert!(!publish(coded.replacen("（合成案例）", "", 1)), "刪掉床號年齡");
        // 只改標點或半形逗號。
        assert!(publish(original.replace('，', ",")), "{original}");
        assert!(!publish(format!("{original}DNR。")));
    }
}

#[test]
fn an_unknown_line_needs_someone_to_follow_it_up_and_never_carries_a_value() {
    let id = CaseId::Eval01;
    let base = draft(id);
    let publish = |field: usize, line: &str, first: bool, note: &str| {
        let mut s = base.clone();
        let mut parts = isbar::parse(&s.draft).unwrap();
        parts[field] = if first {
            format!("{line}\n{}", parts[field])
        } else {
            format!("{}\n{line}", parts[field])
        };
        s.draft = isbar::serialize_owned(&parts);
        apply(id, &s, "approve", note).map_err(|e| e.message)
    };
    let follow = "Q01 請小夜班向家屬詢問";
    for line in [
        "待確認　家族病史未記載",
        "待確認：平時用藥來源沒有記載",
        "待確認　跌倒原因不明",
        "待確認　家屬聯絡方式",
        "待確認：病人不確定，來源沒有寫",
        "待確認　DNR 意願未記載",
        "待確認　過敏反應未記載",
        "待確認：是否另有藥物過敏史？",
        "待確認　左手背導管放置日期未記載",
        "待確認：居家 SpO2 基準未記載",
        "待確認：來源未記載是否曾有意識喪失",
        "待確認：本班嘔吐但次數未記載",
        "待確認　盤尼西林可以給",
        "待確認：胸部 X 光正式報告已回傳是否通知醫師",
        "待確認：家屬有無膠帶過敏史",
        "待確認：下一次換藥時間",
        "待確認：上一次排便時間",
        "待確認：由哪一位家屬陪同",
        "待確認　是否需要進一步檢查",
        "待確認　一般外科回覆內容，請參考急診紀錄",
        "待確認　家屬說十分擔心的原因",
        "待確認　有一點痛的位置",
        "待確認　家屬說病人一度失去意識，需再向家屬查證",
        "待確認　是否第一次跌倒",
    ] {
        for field in 0..5 {
            for first in [false, true] {
                let told = publish(field, line, first, "").unwrap_err();
                assert!(told.contains("請寫明 Q01 由誰、何時查證"), "{field} {line} {told}");
                assert!(publish(field, line, first, "Q01 已核對原文").is_err(), "{line}");
                assert!(publish(field, line, first, follow).is_ok(), "{field} {line}");
            }
        }
    }
    // 待確認也不能帶數值，中文數字一樣。
    for line in [
        "待確認　血氧 92",
        "待確認：目前疼痛七分",
        "待確認：病人應為九床",
        "待確認：體溫三十九度二",
        "待確認：體重六十公斤",
        "待確認：昨晚嘔吐三回",
        "待確認：夜間醒來兩次",
        "待確認　家屬說已服藥二十 mg，需查藥袋",
        "待確認　點滴剩五十 mL",
        "待確認　十分鐘後再測",
    ] {
        let told = publish(3, line, false, follow).unwrap_err();
        assert!(told.contains("寫了數值"), "{line} {told}");
    }
    // 沒有寫「待確認」的狀態詞，沒有來源就擋下。
    for line in [
        "家族病史未記載",
        "NKDA。",
        "以上交辦取消。",
        "追蹤改由白班負責。",
        "改由日班護理師負責查詢及登錄。",
        "胸部 X 光正式報告已收到。",
        "目前疼痛七分。",
    ] {
        for first in [false, true] {
            let told = publish(2, line, first, "N01 交班時口頭補充").unwrap_err();
            assert!(["沒有對應到原始紀錄", "不符", "意思相反"].iter().any(|w| told.contains(w)), "{line} {told}");
        }
    }
    // 寫了待確認，也不能拿掉來源已有的內容。
    let mut s = base.clone();
    let mut parts = isbar::parse(&s.draft).unwrap();
    parts[2] = "待確認　過敏史來源沒有記載".into();
    s.draft = isbar::serialize_owned(&parts);
    assert!(apply(id, &s, "approve", follow).is_err());
}

#[test]
fn swapped_sides_moved_negations_and_dropped_needs_do_not_pass_as_a_paraphrase() {
    let publish = |id: CaseId, field: usize, from: &str, to: &str, note: &str| {
        let mut s = draft(id);
        let mut parts = isbar::parse(&s.draft).unwrap();
        assert!(parts[field].contains(from), "{from}");
        parts[field] = parts[field].replacen(from, to, 1);
        s.draft = isbar::serialize_owned(&parts);
        apply(id, &s, "approve", note)
    };
    let id = CaseId::Eval01;
    // 左右對調，方向的順序仍然相同。
    let kept = "左手背周邊靜脈導管已封管，敷料乾燥。 右側胸壁有瘀青，皮膚完整。";
    let swapped = "左側胸壁有瘀青，皮膚完整。 右手背周邊靜脈導管已封管，敷料乾燥。";
    assert!(publish(id, 3, kept, swapped, "F03 已核對管路位置").is_err());
    // 意思相反但沒有數值可比的改寫，要列出來源與稿件兩種寫法，逐項寫明理由。
    for (id, field, from, to) in [
        (CaseId::Eval05, 1, "血鉀偏低", "血鉀偏高"),
        (CaseId::Eval05, 3, "清醒可對答", "昏迷"),
        (CaseId::Demo01, 3, "清醒", "嗜睡"),
    ] {
        let asked = publish(id, field, from, to, "").unwrap_err().message;
        assert!(asked.contains("W01"), "{from} {asked}");
        assert!(publish(id, field, from, to, "W01 已核對原文").is_err(), "通用說明不算理由");
        assert!(publish(id, field, from, to, "W01 依床邊口頭更正改寫").is_ok(), "{to}");
    }
    // 來源說沒有的事寫成有，或否定換到別的事上，寫理由也不能發布。
    for (id, field, from, to) in [
        (CaseId::Eval04, 1, "本班未嘔吐", "本班嘔吐，未緩解"),
        (CaseId::Eval04, 1, "本班未嘔吐", "本班未排便，曾嘔吐"),
        (CaseId::Eval04, 1, "本班未嘔吐", "本班未腹瀉但有嘔吐"),
        (CaseId::Eval04, 1, "本班未嘔吐", "本班未嘔吐但剛嘔吐"),
        (CaseId::Eval04, 1, "本班未嘔吐", "本班未嘔吐，午餐後嘔吐"),
        (CaseId::Eval04, 3, "能完整描述不適", "能完整描述不適並嘔吐"),
        (CaseId::Eval01, 3, "由一人陪同", "由兩人陪同"),
        (CaseId::Eval01, 1, "痛 3 分", "痛 -3 分"),
        (CaseId::Eval01, 1, "放射科正式報告", "檢查結果很清楚。\n放射科正式報告"),
        (CaseId::Eval01, 3, "右側胸壁有瘀青", "右側胸壁沒瘀青"),
        (CaseId::Eval01, 2, "高血壓", "沒高血壓"),
    ] {
        let told = publish(id, field, from, to, "W01 依床邊口頭更正改寫").unwrap_err().message;
        assert!(["寫理由也不能發布", "沒有對應到原始紀錄", "這一筆只能照抄"].iter().any(|w| told.contains(w)), "{to} {told}");
    }
    // 意思沒有變，或說的是衛教，就不是相反，寫依據可以發布。
    for (to, note) in [
        ("本班未發生嘔吐", "W01 口頭交班的說法"),
        ("本班未嘔吐，已衛教嘔吐時按鈴", "N01 本班親自衛教"),
        ("本班未嘔吐，持續觀察是否嘔吐", "N01 本班口頭交代"),
        ("本班，未嘔吐", ""),
    ] {
        let told = publish(CaseId::Eval04, 1, "本班未嘔吐", to, note);
        assert!(told.is_ok(), "{to} {:?}", told.err().map(|e| e.message));
    }
    // 句子中間插入的標題、只改成問號，都要列出來。
    for (field, from, to, shown) in [
        (1, "昨晚在家跌倒", "昨晚在家合成入院評估｜跌倒", "合成入院評估"),
        (3, "敷料乾燥。", "敷料乾燥？", "敷料乾燥？"),
    ] {
        let told = publish(id, field, from, to, "").unwrap_err().message;
        assert!(told.contains("01"), "{told}");
        let mut s = draft(id);
        s.draft = s.draft.replacen(from, to, 1);
        assert!(clinical::pending(id, &s).join("").contains(shown), "{to}");
    }
    // 同一段已有 F 代號時，另一處改寫仍要自己列出。
    let both = |note: &str| {
        let mut s = draft(id);
        let mut parts = isbar::parse(&s.draft).unwrap();
        parts[3] = parts[3]
            .replacen("皮膚完整", "皮膚破損", 1)
            .replacen("已封管", "封管中", 1);
        s.draft = isbar::serialize_owned(&parts);
        apply(id, &s, "approve", note)
    };
    let told = both("F03 依床邊口頭更正改寫").unwrap_err().message;
    assert!(told.contains("W01"), "{told}");
    // 溝通需求換成無關的話，等於刪掉。意思相同的改寫仍可寫理由。
    let need = "病人希望查詢結果後以華語當面告知本人。";
    assert!(publish(id, 3, need, "家屬在旁。", "F02 已核對溝通偏好").is_err());
    let said = "病人希望結果出來後，用華語當面跟本人說。";
    let mut s = draft(id);
    s.draft = s.draft.replacen(need, said, 1);
    let list = clinical::pending(id, &s);
    assert!(list.len() == 1 && list[0].contains("用華語當面跟本人說"), "整句都要看得到 {list:?}");
    assert!(publish(id, 3, need, said, "F02 病人當面說明偏好").is_ok());
    // 在前面夾一行待確認，也不能把刪掉的需求蓋過去。
    let token = format!("{need}［EVAL-01-P2・v1.0］");
    let line = "［EVAL-01-P2・v1.0］\n待確認　家屬聯絡方式未記載";
    assert!(publish(id, 3, &token, line, "F02 已核對溝通偏好\nQ01 請小夜班向家屬詢問").is_err());
}

#[test]
fn equal_values_in_other_notations_and_leading_notes_do_not_block() {
    let publish = |id: CaseId, edit: &dyn Fn(&mut [String; 5])| {
        let mut s = draft(id);
        let mut parts = isbar::parse(&s.draft).unwrap();
        edit(&mut parts);
        s.draft = isbar::serialize_owned(&parts);
        clinical::issues(id, &s)
    };
    for id in CaseId::ALL {
        for (from, to) in [("SpO₂", "SpO2"), ("次／分", "次/分"), ("°C", "℃"), (":", "："), ("、", ",")] {
            let found = publish(id, &|p| p[3] = p[3].replace(from, to));
            assert!(found.is_empty(), "{} {from} {found:?}", id.as_str());
        }
        for field in 1..5 {
            let found = publish(id, &|p| p[field] = format!("家屬在旁。\n{}", p[field]));
            assert!(found.is_empty(), "{} {field} {found:?}", id.as_str());
        }
    }
    // 沒有來源的狀態要指出是哪一行、哪個字。
    let found = publish(CaseId::Eval01, &|p| p[2].push_str("\n大夜班再查。")).join("");
    assert!(found.contains("「大夜班再查」") && found.contains("「大夜班」"), "{found}");
}

#[test]
fn a_pending_result_cannot_be_written_as_normal_on_any_bed() {
    for id in CaseId::ALL {
        let base = draft(id);
        if !base.sources.iter().any(|s| s.text.contains('待') || s.text.contains("尚未")) {
            continue;
        }
        for line in ["報告正常。", "報告 正常。", "結果正常。", "檢查結果看起來正常。", "報告為正常。"] {
            let mut s = base.clone();
            let mut parts = isbar::parse(&s.draft).unwrap();
            parts[1] = format!("{}\n{line}", parts[1]);
            s.draft = isbar::serialize_owned(&parts);
            assert!(apply(id, &s, "approve", "").is_err(), "{} {line}", id.as_str());
        }
    }
}

#[test]
fn a_changed_value_is_told_apart_from_a_changed_word() {
    let id = CaseId::Eval03;
    let mut s = draft(id);
    s.draft = s.draft.replace("SpO₂ 98 %", "SpO₂ 92 %").replace("午餐後上腹悶痛", "午餐以後上腹悶痛");
    let (told, list) = (clinical::issues(id, &s).join("\n"), clinical::pending(id, &s).join("\n"));
    // 數值不同的直接擋下，兩種寫法都講出來。換了說法的列成代號。
    assert!(told.contains("生命徵象") && told.contains("來源「SpO₂ 98 %」，稿件「SpO₂ 92 %」"), "{told}");
    assert!(!told.contains("午餐") && list.contains("午餐以後上腹悶痛") && !list.contains("92"), "{told} {list}");
}

#[test]
fn a_sentence_without_a_source_waits_for_a_reason_wherever_it_is_put() {
    const ADDED: [&str; 7] = [
        "已給予止痛藥，疼痛緩解。",
        "已拔除周邊導管。",
        "給予氧氣面罩。",
        "病人剛才跌倒。",
        "已通知主治醫師。",
        "確定可以出院。",
        "以上可延到明天再查。",
    ];
    for id in CaseId::ALL {
        let base = draft(id);
        // 每床試一句，17 床試全部。
        for line in &ADDED[..if id == CaseId::Eval07 { ADDED.len() } else { 1 }] {
            for field in 0..5 {
                let parts = isbar::parse(&base.draft).unwrap();
                let own = &parts[field];
                // 最前、最後，或塞在來源代碼前面，看起來像有來源。
                for text in [
                    format!("{line}\n{own}"),
                    format!("{own}\n{line}"),
                    own.replacen('［', &format!("{line}［"), 1),
                ] {
                    let mut parts = parts.clone();
                    parts[field] = text;
                    let mut s = base.clone();
                    s.draft = isbar::serialize_owned(&parts);
                    let at = format!("{} {field} {line}", id.as_str());
                    if !clinical::issues(id, &s).is_empty() {
                        continue; // 交辦與用藥欄本來就不准插字，直接擋下。
                    }
                    let pending = clinical::pending(id, &s);
                    let listed = |p: &String| {
                        p.starts_with("N01") && line.split(['，', '。']).all(|part| p.contains(part))
                    };
                    assert!(pending.iter().any(listed), "{at} {pending:?}");
                    assert!(apply(id, &s, "approve", "").is_err(), "{at}");
                    assert!(apply(id, &s, "approve", "N01 已核對原文").is_err(), "{at}");
                    if pending.len() == 1 {
                        assert!(apply(id, &s, "approve", "N01 本班親自處理").is_ok(), "{at}");
                    }
                }
            }
        }
    }
    // 照抄來源卻沒有寫代碼，要講出是哪一筆。
    let mut s = draft(CaseId::Eval01);
    let mut parts = isbar::parse(&s.draft).unwrap();
    parts[1].push_str("\n放射科正式報告尚未回傳，過敏欄記載膠帶過敏。");
    s.draft = isbar::serialize_owned(&parts);
    let told = clinical::issues(CaseId::Eval01, &s).join("");
    assert!(told.contains("沒有附來源代碼") && told.contains("EVAL-01-S1") && told.contains("EVAL-01-S2"), "{told}");
}

#[test]
fn fragments_of_a_source_and_split_numbers_are_not_the_source() {
    let issues = |id: CaseId, field: usize, edit: &dyn Fn(&str) -> String| {
        let mut s = draft(id);
        s.draft = Workflow::identified(Workflow::fixtures().fixture(id), &s.sources, &s.draft);
        let mut parts = isbar::parse(&s.draft).unwrap();
        let text = edit(&parts[field]);
        assert_ne!(text, parts[field]);
        parts[field] = text;
        s.draft = isbar::serialize_owned(&parts);
        (clinical::issues(id, &s).join(""), clinical::pending(id, &s).join(""))
    };
    // 自己寫的「本班病況…」不是帶入的原文，要照原字列出，不能換成來源的時間。
    for at in 0..2 {
        let (told, asked) = issues(CaseId::Eval01, 1, &|p| {
            let mut lines: Vec<&str> = p.lines().collect();
            lines.insert(at, "本班病況已向家屬解釋。");
            lines.join("\n")
        });
        assert!(told.is_empty() && asked.contains("「本班病況已向家屬解釋」"), "{told} {asked}");
    }
    // 「本班未嘔吐」含有「嘔吐」兩個字，但單獨寫嘔吐是相反的意思。
    let (told, _) = issues(CaseId::Eval04, 1, &|p| format!("{p}\n下午自述上腹灼熱，嘔吐。"));
    assert!(told.contains("「嘔吐」") && told.contains("意思相反"), "{told}");
    // 床號中間插標點、用中文數字寫錯，都不能過。用中文數字寫對的可以。
    let id = CaseId::Eval01;
    for (from, to) in [("11 床", "1、1 床"), ("11 床", "1 1 床"), ("66 歲", "6 6 歲"), ("11 床", "九床"), ("66 歲", "十八歲")] {
        let (told, _) = issues(id, 0, &|p| p.replacen(from, to, 1));
        assert!(told.contains("床號、年齡"), "{to} {told}");
    }
    let (told, asked) = issues(id, 0, &|p| p.replacen("11 床", "十一床", 1).replacen("66 歲", "六十六歲", 1));
    assert!(told.is_empty() && asked.is_empty(), "{told} {asked}");
    let (told, _) = issues(id, 0, &|p| format!("九床，十八歲。\n{p}"));
    assert!(told.contains("床號、年齡"), "{told}");
    // 數字中間夾空白不是同一個數。全形數字和半形是同一個數。
    for (field, from, to, ok) in [(3, "97 %", "9 7 %", false), (3, "97 %", "９７ ％", true), (0, "11 床", "1 1 床", false)] {
        let (told, asked) = issues(id, field, &|p| p.replacen(from, to, 1));
        assert_eq!(told.is_empty() && asked.is_empty(), ok, "{to} {told} {asked}");
    }
    // 數值用中文寫錯也擋得下，「十分」當副詞時不算分數。
    let (told, _) = issues(id, 3, &|p| format!("{p}\n目前疼痛七分。"));
    assert!(told.contains("沒有對應到原始紀錄"), "{told}");
    let (told, asked) = issues(id, 3, &|p| format!("{p}\n說明十分清楚。"));
    assert!(told.is_empty() && asked.contains("N01"), "{told} {asked}");
}

/// 改一處，傳回（擋下的原因，列出的代號）。
fn edited(id: CaseId, field: usize, from: &str, to: &str) -> (String, Vec<String>) {
    let mut s = draft(id);
    if field == 0 {
        // I 欄用起草後的樣子，寫著床號、年齡與性別。
        s.draft = Workflow::identified(Workflow::fixtures().fixture(id), &s.sources, &s.draft);
    }
    let mut parts = isbar::parse(&s.draft).unwrap();
    parts[field] = if from.is_empty() {
        format!("{}\n{to}", parts[field])
    } else {
        assert!(parts[field].contains(from), "{from}");
        parts[field].replacen(from, to, 1)
    };
    s.draft = isbar::serialize_owned(&parts);
    (clinical::issues(id, &s).join("\n"), clinical::pending(id, &s))
}

#[test]
fn a_clause_borrowed_from_another_record_or_moved_to_another_subject_is_listed() {
    // 入院前的活動能力、入院原因，插進下午的評估。
    for (id, field, from, to, origin) in [
        (CaseId::Eval01, 3, "清醒可對答，", "清醒可對答，平時自行步行，", "08:10 ［EVAL-01-P1・v1.0］"),
        (CaseId::Eval05, 1, "下午仍感疲倦", "入院時血鉀偏低，下午仍感疲倦", "08:05 ［EVAL-05-P1・v1.0］"),
    ] {
        let (told, list) = edited(id, field, from, to);
        assert!(told.is_empty() && list.len() == 1, "{told} {list:?}");
        assert!(list[0].contains(to) && list[0].contains(origin), "{list:?}");
    }
    // 兩個部位的描述對調，字都還在，說的已經不是同一處。
    for (id, from, to) in [
        (CaseId::Eval05, "敷料完整。 雙手背皮膚偏乾，無破損。", "無破損。 雙手背皮膚偏乾，敷料完整。"),
        (CaseId::Eval01, "敷料乾燥。 右側胸壁有瘀青，皮膚完整。", "皮膚完整。 右側胸壁有瘀青，敷料乾燥。"),
    ] {
        let (_, list) = edited(id, 3, from, to);
        assert!(list.len() == 1 && list[0].starts_with("W01"), "{list:?}");
    }
    // 沒有寫代碼的一句，要講出是哪一筆、什麼時候的紀錄。
    let (_, list) = edited(CaseId::Eval01, 3, "", "平時自行步行。");
    assert!(list[0].starts_with("N01") && list[0].contains("08:10 ［EVAL-01-P1・v1.0］ 的紀錄"), "{list:?}");
    // 並列的症狀要整串列出，只寫「嘔吐」會被讀成有嘔吐。
    let (_, list) = edited(CaseId::Eval08, 1, "未訴噁心", "未訴噁心、嘔吐");
    assert!(list[0].contains("「未訴噁心、嘔吐」"), "{list:?}");
}

#[test]
fn layout_order_and_place_are_free_as_long_as_every_sentence_is_whole() {
    let hand = "左手背周邊靜脈導管已封管，敷料乾燥。";
    let chest = "右側胸壁有瘀青，皮膚完整。";
    for (id, field, from, to) in [
        // 整句換先後、重複、換標點、換行、照格式拆成兩行。
        (CaseId::Eval01, 3, format!("{hand} {chest}"), format!("{chest} {hand}")),
        (CaseId::Eval01, 3, chest.into(), format!("{chest} {chest}")),
        (CaseId::Demo01, 1, "排定的影像檢查。".into(), "排定的影像檢查，".into()),
        (CaseId::Demo01, 4, "，並記錄".into(), "。並記錄".into()),
        (CaseId::Eval01, 3, "、呼吸 18".into(), "、\n呼吸 18".into()),
        (CaseId::Eval01, 1, "；坐著".into(), "。［EVAL-01-P2・v1.0］\n14:20 坐著".into()),
        (CaseId::Eval05, 1, "14:18 本班".into(), "14:18，本班".into()),
        // 同一個數量、同一個數字的其他寫法，和看不見的字元。
        (CaseId::Eval02, 3, "見一處".into(), "見 1 處".into()),
        (CaseId::Demo01, 3, "37.8 °C".into(), "三十七點八 °C".into()),
        (CaseId::Eval01, 3, "皮膚完整".into(), "皮膚\u{200b}完整".into()),
        // 本床來源的整句，附上代碼和時間，放在哪一欄都可以。
        (CaseId::Eval01, 4, String::new(), "14:20 複查胸部 X 光報告尚未出具。［EVAL-01-P3・v1.0］".into()),
        (CaseId::Eval01, 4, String::new(), "14:05 過敏欄記載膠帶過敏。［EVAL-01-S2・v1.0］".into()),
        (CaseId::Eval01, 1, String::new(), "小夜班責任護理師須查詢胸部 X 光正式報告並登錄回傳狀態。［EVAL-01-S3・v1.0］".into()),
    ] {
        let (told, list) = edited(id, field, &from, &to);
        assert!(told.is_empty() && list.is_empty(), "{to} {told} {list:?}");
    }
    // 換了數量就擋下。
    assert!(edited(CaseId::Eval02, 3, "見一處", "見 2 處").0.contains("見 2 處"));
    // 溝通需求整句搬到 R 欄，仍算保留。
    let id = CaseId::Eval02;
    let need = "病人因聽口語費力，請將影像報告重點寫在床旁白板。";
    let mut s = draft(id);
    let mut parts = isbar::parse(&s.draft).unwrap();
    parts[3] = parts[3].replacen(need, "", 1);
    parts[4].push_str(&format!("\n14:22 {need}［EVAL-02-P2・v1.0］"));
    s.draft = isbar::serialize_owned(&parts);
    assert!(clinical::pending(id, &s).is_empty() && apply(id, &s, "approve", "").is_ok());
}

#[test]
fn a_refusal_says_what_to_put_back() {
    for (id, field, from, to, told) in [
        (CaseId::Eval01, 1, "14:20 ", "", "少了紀錄時間。請在句首寫「14:20」"),
        (CaseId::Eval01, 3, "14:15 體溫", "16:00 體溫", "時間寫成 16:00，紀錄時間是 14:15"),
        (CaseId::Eval01, 2, "［EVAL-01-P1・v1.0］", "", "少了來源代碼 ［EVAL-01-P1・v1.0］"),
        (CaseId::Eval01, 1, "痛 3 分", "痛 4 分", "稿件「右胸深呼吸時痛 4 分"),
        (CaseId::Eval01, 3, "", "左側臥時較舒適。", "「左側臥時較舒適」有數值、部位或狀態"),
        (CaseId::Eval01, 3, "", "檢查結果良好。", "「檢查結果良好」"),
    ] {
        let (found, _) = edited(id, field, from, to);
        assert!(found.contains(told), "{to} {found}");
    }
    // 意識清楚和小字看不清楚是兩件事。衛教結果不是檢查報告。
    for (id, line) in [(CaseId::Eval06, "意識清楚。"), (CaseId::Eval06, "病人說話清楚。"), (CaseId::Eval01, "衛教結果良好。")] {
        let (found, list) = edited(id, 3, "", line);
        assert!(found.is_empty() && list.len() == 1, "{line} {found} {list:?}");
    }
    // 兩句都是否定，不能說相反。
    for (id, from, to) in [
        (CaseId::Eval07, "未見嘔吐", "未見噁心嘔吐"),
        (CaseId::Eval08, "未訴噁心", "未訴嘔吐、噁心"),
    ] {
        let (found, list) = edited(id, 1, from, to);
        assert!(found.is_empty() && list.len() == 1, "{to} {found} {list:?}");
    }
}

#[test]
fn a_sentence_cut_open_or_an_idle_code_does_not_pass_as_the_source() {
    // 一句拆成兩段，中間夾進別筆來源，讀起來像有因果。
    let (told, list) = edited(
        CaseId::Eval05, 1, "入院時血鉀偏低，留院追蹤。",
        "入院時血鉀偏低，［EVAL-05-P1・v1.0］本班新增一筆口服電解質補充的醫囑紀錄。［EVAL-05-S2・v1.0］留院追蹤。",
    );
    assert!(told.is_empty() && list[0].contains("「留院追蹤」") && list[1].contains("沒有寫紀錄時間 13:55"), "{told} {list:?}");
    // 只能照抄的來源拆開就擋下。
    let (told, _) = edited(
        CaseId::Eval01, 1, "本班已完成複查胸部 X 光。放射科",
        "本班已完成［EVAL-01-S1・v1.0］過敏欄記載膠帶過敏。［EVAL-01-S2・v1.0］複查胸部 X 光。放射科",
    );
    assert!(told.contains("檢查內容或待回報狀態"), "{told}");
    // 句尾多掛一個代碼，讀的人會以為有兩筆佐證。
    let (_, list) = edited(CaseId::Eval08, 4, "［EVAL-08-S3・v1.0］", "［EVAL-08-S3・v1.0］［EVAL-08-P1・v1.0］");
    assert!(list.len() == 1 && list[0].contains("［EVAL-08-P1・v1.0］ 前面沒有屬於它的句子"), "{list:?}");
    // 照抄別筆來源但代碼放錯，要講出是哪一筆，不能說紀錄裡沒有。
    let (told, _) = edited(CaseId::Eval01, 1, "完整句子。", "完整句子。右側胸壁有瘀青，皮膚完整。");
    assert!(told.contains("14:20 ［EVAL-01-P3・v1.0］ 的紀錄") && told.contains("句首寫「14:20」，句尾附 ［EVAL-01-P3・v1.0］"), "{told}");
}

#[test]
fn only_a_value_a_denial_or_a_status_needs_a_source_and_other_additions_need_a_reason() {
    let id = CaseId::Eval07;
    for line in [
        "已口頭告知小夜班同仁。", "已衛教深呼吸與咳嗽技巧。", "鼓勵多飲水。", "病人心情不錯。", "病人已收到餐點。", "已備妥嘔吐袋。",
    ] {
        let (told, list) = edited(id, 1, "", line);
        assert!(told.is_empty() && list.len() == 1 && list[0].starts_with("N01"), "{line} {told} {list:?}");
    }
    let (told, list) = edited(CaseId::Demo02, 1, "", "病人表示腹痛時會按鈴。");
    assert!(told.is_empty() && list.len() == 1, "{told} {list:?}");
    for line in [
        "血氧 92 %。", "血糖一百八。", "血氧九十二。", "皮膚沒有紅腫。", "左腳疼痛。", "已停用抗生素。", "以上交辦取消。",
        "追蹤改由白班負責。", "正式報告已收到。", "對海鮮過敏。",
    ] {
        assert!(!edited(id, 1, "", line).0.is_empty(), "{line}");
    }
    // 待確認行也不能帶國字數值。第幾次、第幾型不是量測值。
    assert!(edited(CaseId::Eval01, 1, "", "待確認　血氧九十二，體溫三十九").0.contains("寫了數值"));
    assert!(edited(CaseId::Eval01, 1, "", "待確認　血壓是否一八零").0.contains("寫了數值"));
    assert!(edited(CaseId::Eval01, 1, "", "待確認　血氧是否九七").0.contains("寫了數值"));
    assert!(edited(CaseId::Eval01, 1, "", "待確認　用藥是否已一一核對").0.is_empty());
    assert!(edited(CaseId::Eval01, 1, "", "待確認　第二次報告由誰追").0.is_empty());
    // 補在 I 欄同一句，床號和年齡都沒變。
    let mut s = draft(CaseId::Eval01);
    s.draft = Workflow::identified(Workflow::fixtures().fixture(CaseId::Eval01), &s.sources, &s.draft);
    s.draft = s.draft.replacen("66 歲男性。", "66 歲男性，獨居。", 1);
    let list = clinical::pending(CaseId::Eval01, &s);
    assert!(clinical::issues(CaseId::Eval01, &s).is_empty() && list[0].contains("「獨居」"), "{list:?}");
}

#[test]
fn spacing_width_and_line_breaks_are_not_changes() {
    for (id, field, from, to) in [
        (CaseId::Eval01, 3, "SpO₂ 97 %", "SpO₂97%"),
        (CaseId::Eval01, 3, "SpO₂ 97 %", "SpO2 九十七 %"),
        (CaseId::Eval01, 3, "心率 82 次／分", "心率 82\n次／分"),
        (CaseId::Eval01, 1, "坐著交談時可說", "坐著交談\n時可說"),
        (CaseId::Eval09, 1, "飲水 550 mL、尿量", "飲水 550 mL，尿量"),
        (CaseId::Eval10, 3, "偏好臺語，希望", "偏好臺語；希望"),
        (CaseId::Eval01, 1, "（0–10 分）", "(0-10 分)"),
        (CaseId::Eval01, 3, "132/76", "132／76"),
        (CaseId::Eval01, 3, "14:20 清醒", "- 14:20 清醒"),
        (CaseId::Eval01, 1, "報告尚未回傳", "報告\u{2064}尚未回傳"),
        (CaseId::Eval01, 3, "14:20 清醒", "1. 14:20 清醒"),
        (CaseId::Eval01, 3, "14:20 清醒", "1、14:20 清醒"),
        (CaseId::Eval01, 3, "14:20 清醒", "(1) 14:20 清醒"),
        (CaseId::Eval04, 3, "120/72", "一百二/七十二"),
        (CaseId::Demo02, 2, "第二型糖尿病", "第 2 型糖尿病"),
    ] {
        let (told, list) = edited(id, field, from, to);
        assert!(told.is_empty() && list.is_empty(), "{to:?} {told} {list:?}");
    }
    for (id, field, from, to) in [
        (CaseId::Demo02, 2, "第二型糖尿病", "第一型糖尿病"),
        (CaseId::Demo02, 3, "一小片瘀青", "兩小片瘀青"),
        (CaseId::Eval01, 3, "SpO₂ 97 %", "SpO₂79%"),
        // 數字從中間換行，第一行會看成「心率 8」。
        (CaseId::Eval01, 3, "心率 82 次", "心率 8\n2 次"),
        (CaseId::Eval01, 3, "36.8 °C", "36.\n8 °C"),
        (CaseId::Eval01, 3, "36.8 °C", "3 6.8 °C"),
        (CaseId::Eval01, 3, "左手背周邊", "左，手背周邊"),
        // 「待」管到後面，切開就像已經通知。
        (CaseId::Eval04, 1, "時間待內視鏡室通知", "時間待，內視鏡室通知"),
        // 「一百二」是 120，不是 102。
        (CaseId::Eval04, 3, "120/72", "一百零二/七十二"),
    ] {
        assert!(edited(id, field, from, to).0.contains("寫理由也不能發布"), "{to}");
    }
    // 相容字看起來一樣，要講出原因。
    assert!(edited(CaseId::Eval01, 2, "高血壓", "高\u{2f8e}壓").1[0].contains("編碼不同的字"));
    assert!(edited(CaseId::Eval01, 1, "放射科", "放\u{f9c0}科").0.contains("稿件"));
    // 同一句重複、只有一次改字，只引用改過的那一次。
    let line = "小夜班責任護理師要查詢胸部 X 光正式報告並登錄回傳狀態";
    let (_, list) = edited(CaseId::Eval01, 4, "", &format!("{line}。［EVAL-01-S3・v1.0］"));
    assert!(list.len() == 1 && list[0].ends_with(&format!("稿件「{line}」")), "{list:?}");
}

#[test]
fn a_comma_that_moves_the_reach_of_not_is_a_change() {
    // 「無」只管紅腫。換成頓號後，讀起來連腹部皮膚也管到。
    let (told, list) = edited(CaseId::Eval03, 3, "穿刺處無紅腫。 腹部皮膚完整", "穿刺處無紅腫、腹部皮膚完整");
    assert!(!told.is_empty() || !list.is_empty());
    // 「未」管到頓號後面。頓號換掉，嘔吐就成了發生的事。沒有否定的並列，換標點不算改。
    let mut src = draft(CaseId::Eval04).sources.iter().find(|s| s.id.ends_with("-P2")).unwrap().clone();
    src.fields = None;
    src.text = "本班未訴噁心、嘔吐。協助翻身、拍背。".into();
    let code = format!("［{}・{}］", src.id, src.version);
    let marked = |text: &str| {
        let line = format!("{} {text}{code}", src.time);
        clinical::marks(&line, std::slice::from_ref(&src)).iter().any(Option::is_some)
    };
    for same in ["本班未訴噁心、嘔吐。協助翻身、拍背。", "本班未訴噁心、\n嘔吐。協助翻身，拍背。"] {
        assert!(!marked(same), "{same}");
    }
    for changed in ["本班未訴噁心，嘔吐。協助翻身、拍背。", "本班未訴噁心。嘔吐。協助翻身、拍背。", "本班未訴噁心\n嘔吐。協助翻身、拍背。", "本班未訴噁心、嘔吐、協助翻身、拍背。"] {
        assert!(marked(changed), "{changed}");
    }
}

#[test]
fn hidden_letters_that_turn_digits_around_never_reach_the_reader() {
    // 「97」前面多一個方向字元，畫面上會變成「79」。存稿時去掉，匯入的稿帶著就擋下。
    let (told, _) = edited(CaseId::Eval01, 3, "SpO₂ 97 %", "SpO₂ \u{202e}97 %");
    assert!(told.contains("看不見的字元"), "{told}");
    let id = CaseId::Eval01;
    let s = draft(id);
    let saved = apply(id, &s, "edit", &s.draft.replacen("SpO₂ 97 %", "SpO₂ \u{202e}97 %", 1)).unwrap();
    assert_eq!(saved.draft, s.draft);
}

#[test]
fn a_reader_who_sees_another_number_or_another_time_is_warned() {
    for (id, field, from, to) in [
        // 「五六歲」是五到六歲，「四五十」是四十到五十。
        (CaseId::Demo02, 1, "56 歲男性", "五六歲男性"),
        (CaseId::Eval10, 1, "尿量 450 mL", "尿量四五十 mL"),
        (CaseId::Eval10, 1, "尿量 450 mL", "尿量 4 五十 mL"),
        (CaseId::Eval09, 1, "飲水 550 mL", "飲水五五十 mL"),
        (CaseId::Eval04, 3, "心率 78 次／分", "心率七八次／分"),
        (CaseId::Demo01, 3, "SpO₂ 95 %", "SpO₂ 9 五 %"),
        (CaseId::Demo01, 3, "SpO₂ 95 %", "SpO 295 %"),
        // 行首的負號不是項目符號。
        (CaseId::Eval04, 3, "體溫 36.7 °C", "體溫\n-36.7 °C"),
        // 空格要落在兩句中間。落在別處，讀起來是「已登記正式報到時間」「已完成報告」。
        (CaseId::Eval04, 1, "登記。正式報到時間待", "登記正式報到時間 待"),
        (CaseId::Demo01, 1, "已完成，報告尚未", "已完成報告 尚未"),
        // 句號換成頓號、斜線或空格，會讀成兩個檢查時間。
        (CaseId::Demo02, 4, "10:00。［DEMO-02-S5・v1.0］", "10:00、14:05 紀錄的 09:00 為舊排程。［DEMO-02-S5・v1.0］"),
        (CaseId::Demo02, 4, "10:00。［DEMO-02-S5・v1.0］", "10:00/14:05 紀錄的 09:00 為舊排程。［DEMO-02-S5・v1.0］"),
        (CaseId::Demo02, 4, "10:00。［DEMO-02-S5・v1.0］", "10:00 14:05 紀錄的 09:00 為舊排程。［DEMO-02-S5・v1.0］"),
        // 小數點旁邊有空格，會看成「第 1 項、5 公分」。
        (CaseId::Eval08, 3, "約 1.5 公分", "約\n1. 5 公分"),
        (CaseId::Eval08, 3, "約 1.5 公分", "約 1 .5 公分"),
        // 「待確認」用頓號接下一句，下一句也變成待確認。
        (CaseId::Eval03, 3, "14:25 左前臂", "14:25 明日胃鏡報到時間尚待確認、左前臂"),
        (CaseId::Eval03, 3, "14:25 左前臂", "14:25 明日胃鏡報到時間尚待確認 左前臂"),
        (CaseId::Demo02, 4, "14:58 排程室", "14:58 過敏欄仍待核對、排程室"),
        (CaseId::Demo02, 0, "02 床", "零十二床"),
        // 「兩百四百」是兩個數字，不能加成 600。
        (CaseId::Eval10, 1, "600 mL", "兩百四百 mL"),
        (CaseId::Eval10, 3, "心率 80", "心率二十六十"),
        // 「1、550 mL」會讀成 1,550，後面緊接數值的不是編號。
        (CaseId::Eval09, 1, "飲水 550 mL", "飲水\n1、550 mL"),
        (CaseId::Eval02, 3, "體溫 37.0 °C", "體溫\n40、37.0 °C"),
        (CaseId::Eval02, 1, "痛 4 分", "痛\n9、4 分"),
        (CaseId::Eval02, 0, "12 床，", "\n3、12 床，"),
        (CaseId::Eval02, 1, "", "9、"),
        // 只有時間和代碼，沒有話。
        (CaseId::Eval09, 1, "尚未登錄。［EVAL-09-P2・v1.0］", "尚未登錄。［EVAL-09-P2・v1.0］14:48［EVAL-09-S3・v1.0］"),
        // I 欄接在別筆後面的句子，也要有自己的時間。
        (CaseId::Eval02, 0, "", "08:05 有高血壓病史；平常不使用輔具步行。［EVAL-02-P1・v1.0］左側胸壁見一處瘀青，皮膚無破損。［EVAL-02-P3・v1.0］"),
        // 畫出來是橫線的「空白」。
        (CaseId::Eval02, 3, "心率 86", "心率 \u{1680}86"),
        // 換行後另寫時間或項目符號，就是另一句話。
        (CaseId::Eval04, 1, "本班未嘔吐", "本班未\n14:20 嘔吐"),
        (CaseId::Eval04, 1, "本班未嘔吐", "本班未\n- 嘔吐"),
        (CaseId::Eval04, 1, "本班未嘔吐", "本班未\n待確認　原因\n嘔吐"),
    ] {
        let (told, list) = edited(id, field, from, to);
        let list: Vec<_> = list.iter().filter(|row| !row.starts_with('Q')).collect();
        assert!(!told.is_empty() || !list.is_empty(), "{to:?}");
    }
    // 範本裡沒有時間的句子，接在 08:15 那一行就會被看成 08:15 的事。
    let (_, list) = edited(CaseId::Demo01, 1, "［DEMO-01-P1・v1.0］", "［DEMO-01-P1・v1.0］本班已完成排定的影像檢查。［DEMO-01-S1・v1.0］");
    assert!(list.iter().any(|row| row.contains("沒有寫紀錄時間 13:40")), "{list:?}");
    // 同一筆的後半句接在別筆後面，沒有自己的時間，也一樣。
    let id = CaseId::Demo01;
    let mut s = draft(id);
    let tail = "胸部 X 光已完成，報告尚未回傳。";
    let code = "［DEMO-01-P2・v1.0］";
    let first = "［DEMO-01-P1・v1.0］";
    assert!(s.draft.contains(tail) && s.draft.contains(first), "{}", s.draft);
    s.draft = s.draft.replacen(tail, "", 1).replacen(first, &format!("{first}{tail}{code}"), 1);
    let list = clinical::pending(id, &s);
    assert!(list.iter().any(|row| row.contains("沒有寫紀錄時間 14:35")), "{list:?}");
    // 稿件那一行也標示，不必往下找清單。
    assert_eq!(clinical::marks(&format!("{tail}{code}"), &s.sources), vec![Some("沒有寫紀錄時間")]);
}

/// 第三輪實測找到的寫法。0 是不算改，1 是列成代號、寫依據就能發布。
#[test]
fn everyday_wording_is_free_or_needs_one_reason() {
    use CaseId::*;
    for (id, field, from, to, listed) in [
        // 紀錄時間後面加冒號，或用括號框住。
        (Eval02, 1, "14:22 左胸", "14:22：左胸", 0),
        (Eval02, 1, "14:22 左胸", "（14:22）左胸", 0),
        (Eval02, 1, "14:22 左胸", "【14:22】左胸", 0),
        (Eval02, 1, "14:22 左胸", "於 14:22 左胸", 0),
        (Eval02, 1, "14:22 左胸", "1422 左胸", 0),
        // 長句中間多一個停頓。必要事實要逐字相同，列成 F，並說明字都一樣。
        (Eval02, 4, "是否簽發並登錄狀態", "是否簽發，並登錄狀態", 1),
        (Eval03, 1, "已收件並暫排", "已收件，並暫排", 1),
        (Eval03, 2, "平日可獨立料理生活", "平日，可獨立料理生活", 0),
        // 口語換掉書面語。
        (Eval05, 1, "能自行飲水", "能自己喝水", 1),
        (Demo01, 1, "有少量白痰", "有少量白色的痰", 1),
        (Eval01, 1, "右胸深呼吸時痛", "右胸吸氣時痛", 1),
        (Demo01, 2, "有高血壓病史", "有 HTN 病史", 1),
        (Eval10, 1, "已登錄飲水 600 mL、尿量 450 mL", "已登錄尿量 450 mL、飲水 600 mL", 1),
        (Eval04, 1, "本班未嘔吐", "本班沒有嘔吐", 1),
        // 同一句的子句換先後，一個字都沒變。
        (Eval01, 3, "起身時壓住右側胸壁，本班由一人陪同至廁所", "本班由一人陪同至廁所，起身時壓住右側胸壁", 1),
        // 待確認前面有符號、用括號框住，或附了代碼。
        (Demo01, 2, "", "- 待確認：膠帶過敏的反應", 1),
        (Demo01, 2, "", "• 待確認：膠帶過敏的反應", 1),
        (Demo01, 2, "", "1. 待確認：膠帶過敏的反應", 1),
        (Demo01, 2, "", "【待確認】膠帶過敏的反應", 1),
        (Demo01, 2, "", "（待確認）膠帶過敏的反應", 1),
        (Demo01, 2, "", "待確認：膠帶過敏的反應［DEMO-01-S2・v1.0］", 1),
        (Eval05, 4, "", "待確認：三班交接時的大便性狀", 1),
        // 提到自己這一床，或自己做過的事。
        (Eval01, 4, "", "11 床請優先查詢報告", 1),
        (Eval01, 3, "", "給病人一張衛教單張", 1),
        (Eval01, 3, "", "協助病人左右翻身", 1),
        (Eval01, 3, "", "做完檢查後已回病房休息", 1),
        (Eval01, 3, "", "今日班長來探視", 1),
        (Eval01, 3, "", "病人表示不舒服，晚上睡不著", 1),
    ] {
        let (told, list) = edited(id, field, from, to);
        assert!(told.is_empty() && list.len() == listed, "{to} {told} {list:?}");
    }
    assert!(edited(Eval02, 4, "是否簽發並登錄狀態", "是否簽發，並登錄狀態").1[0].contains("字都一樣，只多了停頓"));
    // 擋下時要講對原因。
    for (id, field, from, to, told) in [
        (Eval01, 0, "", "11 床，66 歲男性", "14:20 ［EVAL-01-P3・v1.0］ 的紀錄，這裡沒有寫代碼"),
        (Eval01, 0, "", "12 床，66 歲男性", "寫到另一個床號或年齡"),
        (Eval08, 4, "並登錄變化。", "並登錄變化，有滲血請通知醫師。", "「有滲血請通知醫師」不是 ［EVAL-08-S3・v1.0］ 的原文，這一筆只能照抄。請只刪掉這一段，或移到代碼後面、另起一行"),
        (Eval05, 1, "", "協助喝了三杯水", "裡的「三杯」"),
        (Eval01, 1, "14:20 右胸", "1450 右胸", "時間寫成 14:50，紀錄時間是 14:20"),
        (Eval10, 1, "已登錄飲水 600 mL、尿量 450 mL", "已登錄飲水 450 mL、尿量 600 mL", "寫理由也不能發布"),
        (Eval08, 3, "體溫 37.1 °C", "生命徵象穩定、體溫 37.1 °C", "「生命徵象穩定」不是 ［EVAL-08-V1・v1.0］ 的原文"),
        (Eval01, 3, "心率 82 次", "心率 8\n2 次", "字都一樣，只有標點或斷行的位置不同"),
        (Eval01, 3, "", "追蹤改由日班負責", "裡的「日班」"),
    ] {
        let got = edited(id, field, from, to).0;
        assert!(got.contains(told), "{to} {got}");
    }
}

#[test]
fn a_hand_typed_code_with_lookalike_marks_is_put_right_on_saving() {
    let id = CaseId::Eval02;
    let s = draft(id);
    let code = "［EVAL-02-P2・v1.0］";
    for typed in ["［P2］", "[P2]", "[p2]", "(P2)", "（P2）", "[Ｐ２]", "［EVAL-02-P2·v1.0］", "[EVAL-02-P2・v1.0]", "【EVAL-02-P2•v1.0】", "[eval-02-p2 v1.0]", "［ＥＶＡＬ-02-P2・v1.0］"] {
        let saved = apply(id, &s, "edit", &s.draft.replace(code, typed)).unwrap();
        assert_eq!(saved.draft, s.draft, "{typed}");
    }
    // 不是代碼的括號照原樣留著。
    for kept in ["【床邊】", "[備註", "［EVAL-02-P9］", "［P9］", "疼痛 3 分（0–10 分）"] {
        assert_eq!(clinical::received(kept, &s.sources), kept);
    }
}

#[test]
fn a_reason_is_matched_however_the_code_is_typed() {
    let id = CaseId::Eval07;
    let mut s = draft(id);
    s.draft = Workflow::identified(Workflow::fixtures().fixture(id), &s.sources, &s.draft);
    s.draft.push_str("\n已協助病人翻身拍背。");
    let why = "本班親自執行翻身拍背";
    for note in [
        format!("N01 {why}"), format!("n01 {why}"), format!("Ｎ０１ {why}"), format!("N1 {why}"), format!("- N01 {why}"),
        format!("1. N01 {why}"), format!("[N01] {why}"), format!("N01、{why}"), format!("N01{why}"),
    ] {
        let done = apply(id, &s, "approve", &note).unwrap_or_else(|e| panic!("{note} {}", e.message));
        assert_eq!(done.details.round.field_notes["v1"], format!("N01 {why}"));
    }
    // 換行接著寫的，算同一項。
    let done = apply(id, &s, "approve", &format!("N01 {why}，\n病人表示比較舒服")).unwrap();
    assert_eq!(done.details.round.field_notes["v1"], format!("N01 {why}， 病人表示比較舒服"));
    let refused = |note: &str| apply(id, &s, "approve", note).unwrap_err().message.to_string();
    assert!(refused(why).contains("沒有代號"));
    assert!(refused(&format!("N01 {why}\nN01 {why}")).contains("寫了兩次"));
    assert!(refused(&format!("N02 {why}")).contains("清單沒有 N02"));
}

/// 第四輪實測：三床從空白手寫，八床改範本稿。
#[test]
fn handwritten_habits_are_understood_and_english_allergies_are_not_a_loophole() {
    use CaseId::*;
    for (id, field, from, to, listed) in [
        // I 欄用空格或斜線隔開。
        (Eval01, 0, "EVAL-01，11 床，66 歲男性。 一般外科，住院第 2 天。", "EVAL-01 11 床 66 歲男性 一般外科 住院第 2 天。", 0),
        (Eval01, 0, "EVAL-01，11 床，66 歲男性。 一般外科，住院第 2 天。", "EVAL-01／11 床／66 歲男性／一般外科／住院第 2 天。", 0),
        (Eval01, 3, "左手背周邊靜脈導管已封管，敷料乾燥。", "左手背周邊靜脈導管已封管 敷料乾燥。", 0),
        (Eval01, 1, "複查胸部 X 光。放射科正式報告", "複查胸部 X 光 放射科正式報告", 0),
        // 單位大小寫和項目後面的冒號。
        (Eval09, 1, "550 mL、尿量 400 mL", "550 ml、尿量 400 ml", 0),
        (Eval09, 3, "體溫 36.7", "體溫：36.7", 0),
        (Eval09, 3, "SpO₂ 97 %", "SPO2 97%", 0),
        (Eval09, 3, "36.7 °C", "36.7℃", 0),
        (Eval09, 3, "36.7 °C", "36.7 度", 0),
        (Eval09, 3, "36.7 °C", "36.7度C", 0),
        (Eval09, 3, "36.7 °C", "36.7ºc", 0),
        (Eval09, 3, "心率 78 次／分", "心率 78 次/min", 0),
        (Eval09, 0, "74 歲女性", "74 歲，女性", 0),
        // 只換語序，數值、部位和次數都沒變。
        (Eval01, 1, "右胸深呼吸時痛 3 分", "深呼吸時右胸痛 3 分", 1),
        (Eval05, 1, "本班解稀便一次", "本班解一次稀便", 1),
        (Eval10, 1, "留存的一杯尿尚未計入", "留存的那一杯尿尚未計入", 1),
        // 只抄了一句的一部分。
        (Eval08, 4, "", "14:17 右上腹切口敷料有約 1.5 公分淡紅滲液。［EVAL-08-P3・v1.0］", 1),
        (Eval06, 4, "", "14:23 下午仍感雙腿無力。［EVAL-06-P2・v1.0］", 1),
        (Eval01, 4, "", "14:20 坐著交談時可說完整句子。［EVAL-01-P2・v1.0］", 1),
        // 問頻率或人力，不是寫了量測值。
        (Eval08, 4, "", "待確認：敷料多久換一次", 1),
        (Eval08, 4, "", "待確認：敷料一天要換幾次", 1),
        (Eval08, 4, "", "待確認：是否需要兩人協助翻身", 1),
        (Eval08, 4, "", "待確認：止痛藥一次吃幾顆", 1),
        // 處置名稱和交代事項裡的「無」「不」。
        (Eval08, 3, "", "以無菌技術更換敷料。", 1),
        (Eval06, 3, "", "使用無障礙浴室洗澡，家屬陪同。", 1),
        (Eval10, 4, "", "尿杯放在床旁桌上，請先不要倒掉。", 1),
        (Eval02, 3, "", "衛教不可自行下床，需要時按鈴。", 1),
        (Eval02, 3, "", "衛教下床前先坐床邊，不要突然站起來，有需要按叫人鈴。", 1),
        (Eval06, 4, "", "雙腿仍無力，下床請陪同。", 1),
        (Eval04, 3, "", "胃鏡檢查說明已完成。", 1),
    ] {
        let (told, list) = edited(id, field, from, to);
        assert!(told.is_empty() && list.len() == listed, "{to} {told} {list:?}");
        assert!(!list.iter().any(|row| row.contains("沒有記載") && row.contains("公分")), "{list:?}");
    }
    // 空格不能讓否定管到後面，床號也不能從別的數字切出來。
    assert!(!edited(Eval03, 3, "無紅腫。 腹部", "無紅腫 腹部").1.is_empty());
    assert!(!edited(Eval01, 0, "11 床，66", "111 床 66").0.is_empty());
    // 過敏、否定和限制處置，用英文寫也要有來源。
    for line in [
        "No known drug allergy.", "Allergy: penicillin", "Allergy: none", "no known allergies", "NKA", "NKDA", "Denies chest pain.",
        "DNR", "without fever", "請不要插管。", "無已知藥物過敏", "已告知家屬不要急救。", "請小夜班問家屬有沒有藥物過敏",
    ] {
        assert!(!edited(Eval03, 2, "", line).0.is_empty(), "{line}");
    }
    assert!(edited(Eval03, 2, "", "Allergy: penicillin").0.contains("過敏只能照"));
    assert!(edited(Eval03, 2, "", "Denies chest pain.").0.contains("「Denies chest pain.」有數值、部位或狀態"));
    // 寫了數值時，說出是哪一個。
    assert!(edited(Eval01, 1, "", "待確認：是否退到 37 度").0.contains("寫了數值「37度」"));
    assert!(edited(Eval01, 1, "", "待確認：夜間醒來兩次").0.contains("寫了數值「兩次」"));
}

#[test]
fn a_source_code_in_the_reason_does_not_answer_for_a_name_and_a_synonym_is_marked() {
    let id = CaseId::Eval05;
    let mut s = draft(id);
    s.draft = Workflow::identified(Workflow::fixtures().fixture(id), &s.sources, &s.draft);
    s.draft = s.draft.replacen("由一人陪同。", "由一人陪同。家屬來電說張先生會來接。", 1);
    let list = clinical::pending(id, &s);
    assert!(list.iter().any(|row| row.starts_with("P01")), "{list:?}");
    let told = apply(id, &s, "approve", "N01 家屬來電，護理站接聽\nP1 入院評估也提過家屬").unwrap_err().message;
    assert!(told.contains("P01"), "{told}");
    // 「須」寫成「要」列了代號，稿件那一行也要標示。
    let s = draft(CaseId::Eval04);
    let line = s.draft.lines().find(|l| l.contains("護理師須")).unwrap().replace("護理師須", "護理師要");
    assert_eq!(clinical::marks(&line, &s.sources), vec![Some("這一行有些字和來源不同")]);
}

/// 第五輪實測：六床從空白手寫。照著訊息改，不能改出錯的稿。
#[test]
fn a_refusal_never_sends_the_nurse_to_a_wrong_time_or_an_allergy_in_doubt() {
    use CaseId::*;
    // 漏寫代碼的一行，不能拿下一行的代碼說它時間寫錯。
    let line = "08:14 有高血壓病史；平日持單點手杖行走。［EVAL-10-P1・v1.0］";
    let (told, list) = edited(Eval10, 2, line, "08:14 病人有高血壓病史；平日持單點手杖行走");
    let all = format!("{told}\n{}", list.join("\n"));
    assert!(!told.contains("時間寫成") && all.contains("沒有寫來源代碼，看起來出自 08:14 ［EVAL-10-P1・v1.0］"), "{all}");
    let vital = "14:18 體溫 37.0 °C、心率 86 次／分、呼吸 19 次／分、血壓 130/78 mmHg、SpO₂ 96 %、氧氣支持 室內空氣。［EVAL-02-V1・v1.0］";
    let typed = "14:18 量測體溫 37.0 °C、心率 86 次／分、呼吸 19 次／分、血壓 130/78 mmHg、SpO₂ 96 %、氧氣支持 室內空氣";
    let told = edited(Eval02, 3, vital, typed).0;
    assert!(!told.contains("時間寫成") && !told.contains("沒有對應到原始紀錄") && told.contains("［EVAL-02-V1・v1.0］"), "{told}");
    // 已經記載的過敏，請人照原文寫，不能引導成「待確認」。待確認行提到時，寫明來源已有記載。
    for (id, field, text) in [(Eval05, 3, "病人乳膠過敏，已改用乳膠以外的手套"), (Eval02, 2, "乳膠過敏"), (Eval05, 2, "Allergy: latex")] {
        let told = edited(id, field, "", text).0;
        assert!(told.contains("過敏只能照") && told.contains("「過敏欄記載乳膠過敏」") && !told.contains("待確認"), "{text} {told}");
    }
    assert!(edited(Eval02, 2, "", "待確認：乳膠過敏").1[0].contains("已有「過敏欄記載乳膠過敏」"));
    // 床號寫對和寫錯，不能是同一句話。
    assert!(edited(Eval02, 0, "", "病人是 12 床").0.is_empty());
    assert!(edited(Eval02, 0, "", "病人是 13 床").0.contains("寫到另一個床號或年齡"));
    let told = edited(Eval06, 0, "16 床，71 歲女性", "病人為 16 床 71 歲女性").0;
    assert!(told.contains("和別的字連在一起") && !told.contains("少了"), "{told}");
    // 另起一行也不能寫的話，直接請人刪除。
    let told = edited(Eval02, 2, "沒有新增藥品。［", "沒有新增藥品。今天藥沒動［").0;
    assert!(told.contains("「今天藥沒動」要有來源才能寫。請只刪掉這一段"), "{told}");
    let told = edited(Eval08, 4, "並登錄變化。", "並登錄變化，有滲血請通知醫師。").0;
    assert!(told.contains("另起一行，再寫明依據"), "{told}");
    for (id, field, text) in [
        (Eval09, 3, "已向家屬說明尿液要留在量杯，不要倒掉"), (Eval02, 3, "已叮嚀病人不要自行下床"), (Eval02, 3, "已教家屬不要自行調整床欄"),
        (Eval02, 3, "床旁小夜燈已開，預防跌倒"), (Eval02, 3, "待確認：請下一班再看一次敷料"),
    ] {
        let (told, list) = edited(id, field, "", text);
        assert!(told.is_empty() && list.len() == 1, "{text} {told} {list:?}");
    }
}

/// 第六輪實測：六萬筆沒有漏列的，只有訊息指錯方向。
#[test]
fn a_wrong_code_is_called_a_wrong_code() {
    use CaseId::*;
    // 時間和內容都對，只有代碼選錯。
    let line = "14:35 清醒，可正確回答人、時、地；可自行坐起，走到洗手間時由家人陪同。";
    let told = edited(Demo01, 3, &format!("{line}［DEMO-01-P2・v1.0］"), &format!("{line}［DEMO-01-P1・v1.0］")).0;
    assert!(told.contains("請把代碼改成 ［DEMO-01-P2・v1.0］，時間不用改") && !told.contains("紀錄時間是 08:15"), "{told}");
    // 整句是另一筆的，不能說沒有紀錄，也不能叫人改成待確認。
    for (id, field, from, to, code) in [
        (Eval07, 3, "可指到的位置。［EVAL-07-P2・v1.0］", "可指到的位置。［EVAL-07-P3・v1.0］", "14:15 ［EVAL-07-P2・v1.0］"),
        (Eval01, 1, "入院觀察。［EVAL-01-P1・v1.0］", "入院觀察。［EVAL-01-P3・v1.0］", "08:10 ［EVAL-01-P1・v1.0］"),
    ] {
        let told = edited(id, field, from, to).0;
        assert!(told.contains(code) && !told.contains("沒有對應到原始紀錄"), "{told}");
    }
    // 兩筆寫法相近時，說一字不差的那一筆。
    let told = edited(Demo01, 1, "報告尚未回傳。［DEMO-01-P2・v1.0］", "報告尚未回傳。［DEMO-01-P3・v1.0］").0;
    assert!(told.contains("14:35 ［DEMO-01-P2・v1.0］") && !told.contains("13:40"), "{told}");
    // 句子本身以時間開頭，改後面的字不能說成紀錄時間寫錯。
    let told = edited(Demo02, 4, "為舊排程", "是舊的排程").0;
    assert!(!told.contains("時間寫成") && told.contains("稿件「14:05 紀錄的 09:00 是舊的排程」"), "{told}");
}

fn between<'a>(text: &'a str, before: &str, after: &str) -> Option<&'a str> {
    let from = text.find(before)? + before.len();
    Some(&text[from..from + text[from..].find(after)?])
}

/// 第一次用的人，完全照一則訊息的字面意思去改。看不懂或找不到那一句，就傳回 false。
fn obey(parts: &mut [String; 5], told: &str) -> bool {
    let extra = told.split_once("稿件中間多了").and_then(|(_, rest)| between(rest, "「", "」"));
    let named = told.find(" 欄").and_then(|at| told[..at].chars().next_back()).and_then(|c| "ISBAR".find(c));
    // 必要事實那一項沒有寫欄位，看多出來的字在哪裡。
    let Some(field) = named.or_else(|| extra.and_then(|said| parts.iter().position(|p| p.contains(said)))) else { return false };
    let text = parts[field].clone();
    let timed = |line: &str| line.len() > 5 && line.as_bytes()[2] == b':' && line.is_char_boundary(5);
    // 句首寫上時間。原本就有時間的換掉。
    let stamp = |text: &str, at: usize, time: &str| {
        let from = text[..at].rfind('\n').map_or(0, |n| n + 1);
        let rest = if timed(&text[from..]) { text[from + 5..].trim_start() } else { &text[from..] };
        format!("{}{time} {rest}", &text[..from])
    };
    // 過敏那一句移回 B 欄。
    if let Some((said, code)) = between(told, "請把「", "」移回 B 欄").zip(between(told, "句尾附 ", "］")) {
        let Some(at) = text.find(said) else { return false };
        let stop = if text[at + said.len()..].starts_with('。') { '。'.len_utf8() } else { 0 };
        let left = format!("{}{}", &text[..at], &text[at + said.len() + stop..]);
        parts[field] = left.lines().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join("\n");
        parts[2].push_str(&format!("\n{said}。{code}］"));
        return true;
    }
    if let Some((told, now)) = between(told, "不符。來源「", "」，稿件").zip(between(told, "」，稿件「", "」。")) {
        parts[field] = text.replacen(now, told, 1);
        return parts[field] != text;
    }
    if let Some((told, now)) = between(told, "和來源不同。來源「", "」，稿件").zip(told.split("」，稿件「").nth(1).and_then(|t| t.split('」').next())) {
        parts[field] = text.replacen(now, told, 1);
        return parts[field] != text;
    }
    // 必要事實中間多了一段，引號裡的就是多的。
    let told = told.split_once("稿件中間多了").map_or(told.to_owned(), |(_, rest)| format!("{rest}請只刪掉這一段"));
    let told = told.as_str();
    // 請刪掉的，只動引號裡的那一段，和它後面的一個標點。
    if ["請只刪掉這一段", "請整句刪除", "請刪除，或寫明依據", "寫錯的請刪除"].iter().any(|w| told.contains(w)) {
        let Some(said) = between(told, "「", "」") else { return false };
        let Some(at) = text.find(said) else { return false };
        let after = &text[at + said.len()..];
        let stop = after.chars().next().filter(|c| "，；。".contains(*c)).map_or(0, char::len_utf8);
        let left = format!("{}{}", &text[..at], &after[stop..]);
        let left = left.replace("，［", "。［").replace("；［", "。［");
        parts[field] = left.lines().filter(|l| !l.trim().is_empty() && !(timed(&format!("{}　", l.trim())) && l.trim().len() == 5)).collect::<Vec<_>>().join("\n");
        return true;
    }
    let time = between(told, "句首寫「", "」").or_else(|| between(told, "時間改成「", "」"));
    parts[field] = if let Some(code) = between(told, "請把代碼改成 ", "］") {
        let Some(quote) = between(told, "「", "」").and_then(|q| text.find(q)) else { return false };
        let Some(open) = text[quote..].find('［').map(|n| quote + n) else { return false };
        let close = open + text[open..].find('］').unwrap();
        let fixed = format!("{}{code}{}", &text[..open], &text[close..]);
        time.map_or(fixed.clone(), |time| stamp(&fixed, quote, time))
    } else if let Some(code) = between(told, "句尾附 ", "］").or_else(|| between(told, "少了來源代碼 ", "］")) {
        // 一次說了好幾句時，從第一句到最後一句一起搬。
        let said: Vec<&str> = told[..told.find("」是 ").or_else(|| told.find("」少了")).unwrap_or(0)].split("」「").map(|q| q.rsplit('「').next().unwrap()).collect();
        let (Some(from), Some(last)) = (said.first().and_then(|q| text.find(q)), said.last().and_then(|q| text.find(q))) else { return false };
        let end = last + said.last().unwrap().len();
        let end = end + if text[end..].starts_with('。') { '。'.len_utf8() } else { 0 };
        let after = text[end..].trim_start();
        // 前面還有別的話時，自己另起一行。
        let line = text[..from].rfind('\n').map_or(0, |n| n + 1);
        let before = text[line..from].trim();
        let (head, own) = if before.is_empty() || timed(&format!("{before}　")) { (&text[..line], before) } else { (&text[..from], "") };
        let gap = if head.is_empty() || head.ends_with('\n') { "" } else { "\n" };
        let clock = time.unwrap_or(own);
        let space = if clock.is_empty() { "" } else { " " };
        let tail = if after.is_empty() { String::new() } else { format!("\n{after}") };
        format!("{head}{gap}{clock}{space}{}{code}］{tail}", &text[from..end])
    } else if let (Some(wrong), Some(right)) = (between(told, "的時間寫成 ", "，"), between(told, "紀錄時間是 ", "。")) {
        let code = between(told, " 欄 ", " 的時間寫成").unwrap();
        let Some(end) = text.match_indices(code).map(|(at, _)| at).find(|at| {
            let line = text[..*at].rfind('\n').map_or(0, |n| n + 1);
            text[line..].starts_with(wrong)
        }) else { return false };
        stamp(&text, end, right)
    } else if let (Some(said), Some(time)) = (between(told, "「", "」少了紀錄時間"), time) {
        let Some(at) = text.find(said) else { return false };
        format!("{}{time} {}", &text[..at], &text[at..])
    } else {
        return false;
    };
    true
}

/// 照著訊息改，直到沒有訊息。傳回改了幾輪。
fn follow_to(base: &CaseState, id: CaseId, parts: &mut [String; 5]) -> Result<usize, String> {
    let mut trail = String::new();
    for round in 0..4 {
        let mut s = base.clone();
        s.draft = isbar::serialize_owned(parts);
        let mut told = clinical::blocked(id, &s);
        told.extend(clinical::pending(id, &s));
        if told.is_empty() {
            return Ok(round);
        }
        trail.push_str(&format!("{}\n— {}\n", parts.join("\n"), told.join("\n— ")));
        // 由上往下照做。改過以後，後面那幾則說的可能已經改好，找不到就跳過。
        let done = told.iter().filter(|one| obey(parts, one)).count();
        if done == 0 {
            break;
        }
    }
    Err(trail)
}

/// 第七輪實測：照著訊息做，有兩種錯會繞圈。每一床的每一句都試過。
/// 平常每七種抽一種。全部試過要用 `cargo test --release --test critical430 doing_exactly -- --nocapture`。
#[test]
fn doing_exactly_what_the_message_says_always_works() {
    let step = if cfg!(debug_assertions) { 7 } else { 1 };
    let one_bed = |id: CaseId| {
        let (mut seen, mut tried, mut rounds, mut stuck) = (0, 0, [0; 5], Vec::new());
        let s = draft(id);
        let base = isbar::parse(&s.draft).unwrap();
        let mut attempt = |name: &str, parts: &[String; 5]| {
            seen += 1;
            if seen % step != 0 {
                return;
            }
            tried += 1;
            match follow_to(&s, id, &mut parts.clone()) {
                Ok(n) => rounds[n] += 1,
                Err(trail) => stuck.push(format!("## {} {name}\n{trail}", id.as_str())),
            }
        };
        let codes: Vec<String> = s.sources.iter().map(clinical::source_token).collect();
        for field in 1..5 {
            let lines: Vec<&str> = base[field].lines().collect();
            for (n, line) in lines.iter().enumerate() {
                let open = line.find('［').unwrap();
                // 一、剪到別欄最後，忘了帶代碼。
                for to in (1..5).filter(|to| *to != field && lines.len() > 1) {
                    let mut parts = base.clone();
                    parts[field] = lines.iter().enumerate().filter(|(k, _)| *k != n).map(|(_, l)| *l).collect::<Vec<_>>().join("\n");
                    parts[to] = format!("{}\n{}", parts[to], &line[..open]);
                    attempt("剪到別欄", &parts);
                    parts[to] = format!("{}\n{}", &line[..open], base[to]);
                    attempt("剪到別欄最前面", &parts);
                }
                // 二、代碼選錯。
                for code in codes.iter().filter(|code| !line.contains(code.as_str())) {
                    let mut parts = base.clone();
                    parts[field] = base[field].replacen(line, &format!("{}{code}", &line[..open]), 1);
                    attempt("代碼選錯", &parts);
                }
                // 三、時間打成別筆的。
                let own = line.get(..5).filter(|t| t.as_bytes()[2] == b':');
                for other in s.sources.iter().filter(|r| own.is_some_and(|own| *r.time != *own)) {
                    let mut parts = base.clone();
                    parts[field] = base[field].replacen(line, &format!("{}{}", other.time, &line[5..]), 1);
                    attempt("時間打錯", &parts);
                }
                // 四、和下一行併成一行，中間的代碼不見了。
                if let Some(next) = lines.get(n + 1) {
                    let bare = if next.get(..5).is_some_and(|t| t.as_bytes()[2] == b':') { next[5..].trim_start() } else { next };
                    for next in std::collections::BTreeSet::from([*next, bare]) {
                        let mut parts = base.clone();
                        parts[field] = base[field].replacen(&format!("{line}\n{}", lines[n + 1]), &format!("{}{next}", &line[..open]), 1);
                        attempt("兩行併成一行", &parts);
                    }
                }
            }
        }
        (seen, tried, rounds, stuck)
    };
    // 每一床各跑各的，一起跑比較快。
    let beds: Vec<_> = std::thread::scope(|scope| {
        let running: Vec<_> = CaseId::ALL.iter().map(|id| scope.spawn(|| one_bed(*id))).collect();
        running.into_iter().map(|bed| bed.join().unwrap()).collect()
    });
    let (mut seen, mut tried, mut rounds, mut stuck) = (0, 0, [0; 5], Vec::new());
    for bed in beds {
        seen += bed.0;
        tried += bed.1;
        (0..5).for_each(|n| rounds[n] += bed.2[n]);
        stuck.extend(bed.3);
    }
    let show = stuck.iter().take(6).cloned().collect::<Vec<_>>().join("\n");
    assert!(stuck.is_empty(), "試了 {tried}，卡住 {}，各輪 {rounds:?}\n{show}", stuck.len());
    println!("照著訊息改 {tried} 種，改零到四輪的各有 {rounds:?}");
    assert!(seen > 2000 && rounds[3..].iter().sum::<usize>() == 0, "{tried} {rounds:?}");
}

/// 第八輪實測：護理師自己補一句觀察，寫了發生的時間。插在兩行中間時，被當成下一行的紀錄時間寫錯，
/// 照著改就用錯的時間發布。訊息一次只說一個字要刪，「無紅腫」刪成「紅腫」。
#[test]
fn a_nurses_own_remark_keeps_its_time_and_is_never_trimmed_into_the_opposite() {
    let remarks: [(&str, &[&str]); 4] = [
        ("病人下床時跌坐在地上", &[]),
        ("左手背點滴漏，已重打 22G，目前無紅腫", &["「左手」", "「22」", "「目前無紅腫」"]),
        ("病人說右胸還是會痛，沒有喘", &["「右胸」", "「沒有喘」"]),
        ("病人體溫 38.2 °C，已通知醫師，未使用退燒藥", &["「38.2 °C」", "「未使用退燒藥」"]),
    ];
    let mut tried = 0;
    for id in CaseId::ALL {
        let mut s = draft(id);
        let base = isbar::parse(&s.draft).unwrap();
        for field in 1..5 {
            let lines: Vec<&str> = base[field].lines().collect();
            for n in 0..=lines.len() {
                for time in ["14:51 ", ""] {
                    for (remark, words) in remarks {
                        let mut parts = base.clone();
                        let mut rows = lines.clone();
                        let line = format!("{time}{remark}。");
                        rows.insert(n, &line);
                        parts[field] = rows.join("\n");
                        s.draft = isbar::serialize_owned(&parts);
                        let told = clinical::issues(id, &s);
                        let list = clinical::pending(id, &s);
                        let what = format!("{} {field} {n} {line}\n{told:?}\n{list:?}", id.as_str());
                        tried += 1;
                        if time.is_empty() && words.is_empty() {
                            assert!(told.is_empty() && list.len() == 1 && list[0].contains(remark), "{what}");
                            continue;
                        }
                        // 只說這一句，不能怪到別行的代碼或時間。該拿掉的一次說完，否定連同整個子句。
                        assert!(told.len() == 1 && list.is_empty() && told[0].contains(remark), "{what}");
                        assert!(!told[0].contains("時間寫成") && !told[0].contains("「無」") && told[0].contains("請整句刪除"), "{what}");
                        assert!(words.iter().all(|w| told[0].contains(w)) && (time.is_empty() || told[0].contains("「14:51」")), "{what}");
                    }
                }
            }
        }
    }
    assert!(tried > 1000, "{tried}");
}

/// 第十輪實測：補寫時常見的說法，該擋的擋、不該擋的不擋，訊息要說得出原因。
#[test]
fn common_remarks_are_read_the_way_a_nurse_means_them() {
    use CaseId::*;
    // 氣體名稱裡的 2 不是數值，後面的流量才是。「不小心」「不太穩」不是否定。
    for text in ["剛剛開始喘，有給O2。", "待確認 開始喘，已給O2", "那杯尿已經被家屬不小心倒掉。", "今天走路不太穩。", "手套請用無粉的。"] {
        assert!(edited(Eval01, 1, "", text).0.is_empty(), "{text} {}", edited(Eval01, 1, "", text).0);
    }
    assert!(edited(Eval01, 1, "", "O2 3 L 使用中。").0.contains("「3」"));
    assert!(edited(Eval01, 1, "", "病人不想吃藥了，沒吃。").0.contains("沒"));
    // 「無嘔吐紀錄」說的也是沒有嘔吐。
    assert!(edited(Eval03, 1, "", "本班有嘔吐，已通知值班醫師").0.contains("和來源「本班無嘔吐紀錄」意思相反"));
    // 自己補的一行，時間剛好是別筆的紀錄時間，也要說。
    let line = "14:23 71 歲女性，腹瀉後自覺全身無力，因初次檢驗血鉀偏低。";
    assert!(edited(Eval06, 1, "", line).0.contains("「14:23」"));
    // 逗號切在部位名稱中間，讀起來是另一個部位。
    for (id, from, to) in [(Eval10, "雙側足背有輕度", "雙側足，背有輕度"), (Eval05, "雙手背皮膚", "雙手，背皮膚")] {
        let (told, list) = edited(id, 3, from, to);
        assert!(!told.is_empty() || !list.is_empty(), "{to}");
    }
    // 上一行還沒講完就換行，下一行開頭的 14:00 是同一句，不是紀錄時間寫錯。
    let (told, list) = edited(Eval09, 1, "截至 14:00 已登錄", "截至\n14:00 已登錄");
    assert!(told.is_empty() && list.is_empty(), "{told} {list:?}");
}

/// 第十一輪實測：來源還在等，稿件說已經有了。同一件事要擋，像是同一件的指出那一筆，告訴了誰或別件事照一般補充列出。
#[test]
fn a_settled_matter_is_matched_to_what_was_still_waiting() {
    use CaseId::*;
    let waiting = [
        (Eval05, "血鉀複驗數值已回報。", "血鉀複驗數值尚未回報"), (Eval05, "血鉀已回報。", "血鉀複驗數值尚未回報"), (Eval09, "那杯尿已補登。", "14:30 另有一杯尿尚未登錄"),
        (Eval05, "血鉀已回報偏低。", "血鉀複驗數值尚未回報"), (Eval05, "剛收到血鉀數值。", "血鉀複驗數值尚未回報"), (Eval06, "血鉀已回報。", "追蹤血鉀報告仍待回傳"),
        (Eval06, "追蹤血鉀已經回傳。", "追蹤血鉀報告仍待回傳"), (Eval06, "血鉀剛回報。", "追蹤血鉀報告仍待回傳"), (Eval07, "敷料複查結果已記錄。", "下一班的敷料複查結果尚待紀錄"),
        (Eval08, "敷料複查登錄好了。", "小夜班敷料複查結果尚未登錄"), (Eval01, "報告已由放射科回傳。", "放射科正式報告尚未回傳"), (Eval01, "X 光報告已出具。", "複查胸部 X 光報告尚未出具"),
        (Eval02, "複查胸片已簽發。", "正式判讀報告尚未簽發"), (Eval03, "已跟內視鏡室確認報到時段。", "報到時段尚未回覆"), (Eval03, "已確認報到時間。", "明日胃鏡報到時間尚待確認"),
        (Eval04, "已收到內視鏡室通知。", "正式報到時間待內視鏡室通知"), (Eval09, "那杯尿已登錄。", "14:30 另有一杯尿尚未登錄"), (Eval10, "尿杯已量。", "14:25 留存的那杯尿尚待量讀"),
        (Eval09, "收集的尿液已讀取量杯刻度。", "14:30 收集的尿液尚待讀取量杯刻度"), (Eval10, "那杯尿，已計入。", "14:25 留存的一杯尿尚未計入"), (Demo01, "報告已回傳。", "報告仍待回傳"),
    ];
    for (id, text, said) in waiting {
        let told = edited(id, 4, "", text).0;
        assert!(told.contains(&format!("和來源「{said}」意思相反")) && told.contains("以「待確認」開頭"), "{id:?} {text} {told}");
    }
    // 照訊息改成「待確認」寫，就只列出由誰查證。
    for (id, text) in [(Demo01, "待確認　報告已回傳，請小夜班看內容"), (Eval01, "待確認　放射科報告已回傳"), (Eval05, "待確認　血鉀已回報，請看檢驗系統")] {
        let (told, list) = edited(id, 4, "", text);
        assert!(told.is_empty() && list.len() == 1 && list[0].starts_with("Q01"), "{id:?} {text} {told} {list:?}");
    }
    // 沒有說清楚是哪件事，或說的是另一個時段，只指出來源那一筆。交辦寫成做完了，也不能說出自那筆交辦。
    for (id, text, said) in [
        (Eval07, "敷料更換已紀錄。", "13:50 ［EVAL-07-S1・v1.0］ 寫的是尚待紀錄"), (Eval07, "敷料滲液已紀錄。", "13:50 ［EVAL-07-S1・v1.0］ 寫的是尚待紀錄"),
        (Eval03, "內視鏡室已回覆。", "13:20 ［EVAL-03-S1・v1.0］ 寫的是尚未回覆"), (Eval05, "檢驗科已回報。", "13:15 ［EVAL-05-S1・v1.0］ 寫的是尚未回報"),
        (Eval09, "後來已經登錄。", "14:35 ［EVAL-09-P2・v1.0］ 寫的是尚未登錄"), (Eval09, "中午的尿已登錄。", "14:35 ［EVAL-09-P2・v1.0］ 寫的是尚未登錄"),
        (Eval08, "本班敷料已登錄。", "13:48 ［EVAL-08-S1・v1.0］ 寫的是尚未登錄"), (Eval05, "上午的血鉀已回報。", "13:15 ［EVAL-05-S1・v1.0］ 寫的是尚未回報"),
        (Eval05, "已查看血鉀複驗報告並記錄回報時間。", "14:42 ［EVAL-05-S3・v1.0］ 寫的是交辦，還沒有做"),
    ] {
        let (told, list) = edited(id, 4, "", text);
        assert!(told.is_empty() && list.join("").contains(&format!("{said}，請看清楚是不是同一件事")) && !list.join("").contains("看起來出自"), "{id:?} {text} {told} {list:?}");
    }
    // 交代以後的事、在問、告訴了哪一班，都不是說已經有了。改派責任照樣擋。
    for (id, text) in [
        (Eval05, "血鉀回報了再通知值班醫師。"), (Eval05, "血鉀已回報了嗎，請再查。"), (Eval05, "血鉀一回報就打給值班醫師。"), (Eval01, "報告出來了再說。"), (Eval01, "如果報告已回傳，請通知醫師。"),
        (Eval01, "報告已回傳的話請通知醫師。"), (Eval01, "病人一直問報告回來了沒。"), (Eval09, "那杯尿登錄了才可以倒掉。"), (Eval07, "已跟小夜班當面交代敷料。"), (Eval05, "已交代小夜班負責的護理師。"),
    ] {
        let (told, list) = edited(id, 4, "", text);
        assert!(told.is_empty() && !list.is_empty(), "{id:?} {text} {told}");
    }
    for (id, text) in [
        (Eval05, "已交代改由白班負責追蹤。"), (Eval05, "吃了沒有吐。"), (Eval05, "晚餐吃了沒有還不知道。"), (Eval01, "報告已回傳後已通知醫師。"), (Eval01, "報告回傳後已給醫師看了。"), (Eval05, "血鉀已回報要追蹤。"),
        (Eval06, "檢驗科說血鉀已回報。"), (Eval05, "血鉀結果已出來。"),
    ] {
        assert!(!edited(id, 4, "", text).0.is_empty(), "{id:?} {text}");
    }
    let other = [
        (Eval04, "已通知內視鏡室病人有活動假牙。"), (Eval05, "已回報學姐血鉀偏低。"), (Eval05, "血鉀偏低已回報專科護理師。"), (Eval05, "已回報值班醫師。"), (Eval05, "營養室已回覆。"),
        (Eval09, "飲食量已紀錄。"), (Eval03, "已通知家屬明天檢查。"), (Eval01, "病人已回病房。"), (Eval07, "已紀錄在交班單。"), (Eval02, "已確認病人姓名。"), (Eval08, "手圈已核對。"), (Eval04, "心電圖已判讀。"), (Eval01, "床邊心電圖已判讀完成。"), (Eval02, "診斷書簽發了。"), (Demo02, "手圈已完成核對。"),
        (Eval10, "晚餐喝的湯已計入。"), (Eval06, "血鈉已回傳。"), (Eval06, "家屬簽好的同意書已回傳。"),
    ];
    for (id, text) in other {
        let (told, list) = edited(id, 4, "", text);
        assert!(told.is_empty() && list.len() == 1 && !list[0].contains("同一件事"), "{id:?} {text} {told} {list:?}");
    }
}

/// 第十一輪實測：來源的字都在，中間多一段一般觀察，列成代號就好。生命徵象中間多一段，只說那一段。
#[test]
fn an_observation_in_the_middle_is_the_only_thing_named() {
    use CaseId::*;
    for (id, field, from, to, extra) in [
        (Eval06, 1, "雙腿無力，本班", "雙腿無力，走不穩，本班", "走不穩"), (Eval10, 3, "水腫，未見", "水腫，走路不穩，未見", "走路不穩"),
    ] {
        let (told, list) = edited(id, field, from, to);
        assert!(told.is_empty() && list.join("").contains(&format!("多出來的是「{extra}」")), "{to} {told} {list:?}");
    }
    for extra in ["沒有發抖", "走路不穩", "手腳冰冷"] {
        let told = edited(Eval06, 3, "36.8 °C、", &format!("36.8 °C，{extra}、")).0;
        assert!(told.contains(&format!("「{extra}」不是 ［EVAL-06-V1・v1.0］ 的原文")) && !told.contains("字都一樣") && told.matches(" 欄").count() == 1, "{told}");
    }
}

/// 第十一輪實測：整行只有一個時間，剛好等於另一筆的紀錄時間，一樣要擋。只抄了半句時，不能說成別筆的紀錄。
#[test]
fn a_lone_time_and_half_a_sentence_are_told_apart_from_other_records() {
    use CaseId::*;
    for (id, field, time, from) in [(Demo02, 1, "14:58", "目前未列待回報"), (Eval09, 1, "14:32", "截至 14:00 已登錄")] {
        let told = edited(id, field, from, &format!("{time}\n{from}")).0;
        assert!(told.contains(&format!("「{time}」")) && !told.contains("看起來出自"), "{told}");
    }
    let told = edited(Demo01, 1, "胸部 X 光已完成，", "").0;
    assert!(told.contains("來源「胸部 X 光已完成，報告尚未回傳」，稿件「報告尚未回傳」") && !told.contains("DEMO-01-S1"), "{told}");
}

/// 第九輪實測：補的那一句和來源句寫在同一行。時間是補的那一句的，刪的也只能是那一句。
#[test]
fn a_remark_on_the_same_line_never_costs_the_record_its_words_or_its_time() {
    use CaseId::*;
    let mut tried = 0;
    for id in CaseId::ALL {
        let mut s = draft(id);
        let base = isbar::parse(&s.draft).unwrap();
        for field in 1..5 {
            for line in base[field].lines().filter(|l| l.contains("-P") && l.as_bytes()[2] == b':') {
                // 寫在前面，帶著自己的時間。
                let mut parts = base.clone();
                parts[field] = base[field].replacen(line, &format!("15:20 病人頭暈，臉色蒼白。{line}"), 1);
                s.draft = isbar::serialize_owned(&parts);
                let told = clinical::issues(id, &s);
                assert!(told.len() == 1 && told[0].contains("「15:20 病人頭暈，臉色蒼白」裡的「15:20」") && told[0].contains("請整句刪除"), "{} {told:?}", id.as_str());
                // 用逗號接在後面。照著刪掉引號裡的那一段，稿件就和原來一樣。
                let (body, code) = line.split_once("。［").unwrap();
                let joined = format!("{body}，病人走路時沒有喘。［{code}");
                parts[field] = base[field].replacen(line, &joined, 1);
                s.draft = isbar::serialize_owned(&parts);
                let told = clinical::issues(id, &s);
                assert!(told.len() == 1 && told[0].contains("「病人走路時沒有喘」") && told[0].contains("請只刪掉這一段") && !told[0].contains("整句"), "{} {told:?}", id.as_str());
                tried += 2;
            }
        }
    }
    assert!(tried > 80, "{tried}");
    // 紀錄之後才發生的事，沒有原文可以改回。照著寫成待確認，再寫經過，就能發布。
    let line = "15:10 吃完點心後嘔吐，已通知醫師。";
    let (told, _) = edited(Eval04, 1, "", line);
    assert!(told.contains("意思相反") && told.contains("以「待確認」開頭") && !told.contains("改回原文"), "{told}");
    let mut s = draft(Eval04);
    let mut parts = isbar::parse(&s.draft).unwrap();
    parts[1].push_str("\n待確認　吃完點心後嘔吐，原因還沒查");
    s.draft = isbar::serialize_owned(&parts);
    assert!(clinical::blocked(Eval04, &s).is_empty());
    assert!(apply(Eval04, &s, "approve", "Q01 15:10 本班看到，已通知醫師，請小夜班追蹤").is_ok());
    // 改寫來源的那一句，還是請人改回原文。
    assert!(edited(Eval04, 1, "本班未嘔吐", "本班有嘔吐").0.contains("改回原文"));
    // 英文縮寫的左右、否定，和「報告出來了」，和中文一樣要有來源。
    for (text, stop) in [
        ("IV on Rt hand，saline lock。", true), ("SOB(-)，cyanosis(-)。", true), ("放射科報告出來了，有肋骨骨折。", true),
        ("已通知 RT 評估。", false), ("等報告出來再通知家屬。", false), ("病人問報告好了沒有。", false),
    ] {
        assert_eq!(!edited(Eval01, 1, "", text).0.is_empty(), stop, "{text}");
    }
}

/// 第十輪實測：護理師在來源句的前面、中間、後面補一句，帶時間或不帶時間。
/// 完全照訊息去改，拿掉的只能是補的那一句，來源的每一個字和時間都要留著。
#[test]
fn removing_a_remark_as_told_leaves_every_recorded_word_in_place() {
    let step = if cfg!(debug_assertions) { 11 } else { 1 };
    let one_bed = |id: CaseId| {
        let state = draft(id);
        let base = isbar::parse(&state.draft).unwrap();
        let (mut seen, mut tried, mut stuck) = (0, 0, Vec::new());
        for field in 1..5 {
            for line in base[field].lines() {
                let open = line.find('［').unwrap();
                let (said, code) = line.split_at(open);
                let from = if said.as_bytes()[2] == b':' { 6 } else { 0 };
                let stops = said.char_indices().filter(|(at, c)| *at >= from && "，；。".contains(*c)).map(|(at, c)| at + c.len_utf8());
                let mut rows = Vec::new();
                for remark in ["病人說想喝水", "走路喘", "體溫 38.1 度", "左手背點滴漏"] {
                    for clock in ["", "15:20 "] {
                        for sep in ["。", "，"] {
                            rows.push(format!("{clock}{remark}{sep}{line}"));
                        }
                        for at in stops.clone() {
                            let sep = if said[..at].ends_with('。') { "。" } else { "，" };
                            rows.push(format!("{}{clock}{remark}{sep}{}{code}", &said[..at], &said[at..]));
                        }
                        rows.push(format!("{}，{clock}{remark}。{code}", said.trim_end_matches('。')));
                    }
                }
                for row in rows {
                    seen += 1;
                    if seen % step != 0 {
                        continue;
                    }
                    tried += 1;
                    let mut parts = base.clone();
                    parts[field] = base[field].replacen(line, &row, 1);
                    let end = follow_to(&state, id, &mut parts);
                    let same = bare(&parts.join("\n")) == bare(&base.join("\n"));
                    if !same || !matches!(end, Ok(0..=2)) {
                        stuck.push(format!("## {} {end:?}\n{row}\n→ {}", id.as_str(), parts[field]));
                    }
                }
            }
        }
        (seen, tried, stuck)
    };
    let beds: Vec<_> = std::thread::scope(|scope| {
        let running: Vec<_> = CaseId::ALL.iter().map(|id| scope.spawn(|| one_bed(*id))).collect();
        running.into_iter().map(|bed| bed.join().unwrap()).collect()
    });
    let (seen, tried) = beds.iter().fold((0, 0), |sum, bed| (sum.0 + bed.0, sum.1 + bed.1));
    let stuck: Vec<String> = beds.into_iter().flat_map(|bed| bed.2).collect();
    println!("補一句再照訊息拿掉 {tried} 種");
    if let Ok(path) = std::env::var("HANDOFF_TRAIL") { std::fs::write(path, stuck.join("\n@@\n")).unwrap(); }
    assert!(stuck.is_empty(), "試了 {tried}，不對的 {}\n{}", stuck.len(), stuck.iter().take(4).cloned().collect::<Vec<_>>().join("\n"));
    assert!(seen > 3000, "{seen}");
}

/// 第八輪實測：代碼選錯時，後面幾句的時間也要看。改過的字和語言，不管寫在哪一欄都要說。
#[test]
fn every_time_and_every_word_counts_wherever_it_is_written() {
    use CaseId::*;
    // 第二句的時間寫錯，不能說「時間不用改」，也不能寫一行依據就放行。
    let (told, _) = edited(Eval01, 3, "右側胸壁有瘀青，皮膚完整。［EVAL-01-P3・v1.0］", "13:00 右側胸壁有瘀青，皮膚完整。［EVAL-01-P2・v1.0］");
    assert!(told.contains("請把代碼改成 ［EVAL-01-P3・v1.0］，時間改成「14:20」"), "{told}");
    let (told, _) = edited(Eval03, 1, "", "14:25 清醒可回應問題，可自行下床至廁所。 09:00 病人要求說明胃鏡報到資訊時安排越南語口譯。［EVAL-03-P3・v1.0］");
    assert!(told.contains("時間改成「14:25」"), "{told}");
    // 同義字在 I 欄也要列。
    let (told, list) = edited(Eval06, 0, "", "14:23 血鉀追蹤檢驗值仍待回傳。［EVAL-06-P3・v1.0］");
    assert!(told.is_empty() && list.len() == 1 && list[0].contains("血鉀追蹤檢驗值尚未回傳"), "{told} {list:?}");
    // 生命徵象用空格隔開，數值都對，不算改。漏掉一項仍要說。
    let spaced = "體溫 36.8 °C 心率 82 次／分 呼吸 18 次／分 血壓 132/76 mmHg SpO₂ 97 % 氧氣支持 室內空氣";
    let all = "體溫 36.8 °C、心率 82 次／分、呼吸 18 次／分、血壓 132/76 mmHg、SpO₂ 97 %、氧氣支持 室內空氣";
    let (told, list) = edited(Eval01, 3, all, spaced);
    assert!(told.is_empty() && list.is_empty(), "{told} {list:?}");
    assert!(edited(Eval01, 3, all, &spaced.replace("82", "28")).0.contains("心率 82 次／分"));
    assert!(edited(Eval01, 3, all, &spaced.replace("SpO₂ 97 % ", "")).0.contains("SpO₂ 97 %"));
    // 溝通用的語言換了，接班者會用錯語言說明，寫依據也不能發布。
    for (id, from, to) in [(Eval10, "臺語", "華語"), (Eval03, "越南語", "印尼語"), (Eval04, "華語", "臺語")] {
        let mut s = draft(id);
        s.draft = s.draft.replace(from, to);
        assert!(clinical::blocked(id, &s).join("").contains("溝通需求"), "{}", id.as_str());
        assert!(apply(id, &s, "approve", "F02 已和病人確認過語言").is_err());
    }
}

/// 稿件的一欄拆成一句一句，附上它後面的來源代碼。
fn rows(field: &str) -> Vec<(String, String)> {
    let (mut out, mut rest) = (Vec::new(), field);
    loop {
        let cut = rest.split_once('［').and_then(|(body, tail)| tail.split_once('］').map(|(code, next)| (body, code, next)));
        let (body, code, next) = cut.unwrap_or((rest, "", ""));
        for text in body.split(['。', '\n']).filter(|t| !t.trim().is_empty()) {
            out.push((code.to_owned(), text.trim().to_owned()));
        }
        if cut.is_none() {
            return out;
        }
        rest = next;
    }
}

fn bare(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace() && !"，,。；;、､［］「」".contains(*c)).collect()
}

/// `text` 能不能剛好由 `known` 裡的整句接起來。
fn made_of(text: &str, known: &[String]) -> bool {
    text.is_empty() || known.iter().any(|k| !k.is_empty() && text.strip_prefix(k.as_str()).is_some_and(|rest| made_of(rest, known)))
}

/// 不管怎麼改，每一處和來源不同的地方一定查得到：不是擋下，就是整句出現在某個代號裡。
/// 這裡的判斷另外寫，不呼叫系統自己的比對。
#[test]
fn every_difference_is_listed_or_refused_under_random_edits() {
    let words = [
        "嘔吐", "已給予止痛藥", "可自行走動", "家屬在旁", "但有嘔吐", "已", "回", "N", "KDA", "九床", "導管周邊滲液",
        "病人希望家屬陪同", "未記載", "是否", "待確認　", "待確認：本班嘔吐量未記錄", "十分清楚", "兩人陪同", "\n", "。", "，",
    ];
    let parts_of = |text: &str| -> Vec<String> {
        text.split(['，', '。', '；', '、', '\n', '［', '］']).map(str::trim).filter(|t| t.chars().count() > 2).map(str::to_owned).collect()
    };
    let mut rng = Rng::new(20_261_228);
    let (mut passed, mut refused) = (0, 0);
    for round in 0..3000 {
        let id = *rng.pick(&CaseId::ALL);
        let mut s = draft(id);
        for _ in 0..rng.usize_range(1, 2) {
            let mut parts = isbar::parse(&s.draft).unwrap();
            let field = rng.usize_range(0, 4);
            let mut text: Vec<char> = parts[field].chars().collect();
            let at = rng.usize_range(0, text.len() - 1);
            match rng.usize_range(0, 7) {
                0 => drop(text.drain(at..(at + rng.usize_range(1, 4)).min(text.len()))),
                1 => drop(text.splice(at..at, rng.pick(&words).chars())),
                2 => drop(text.splice(at..(at + 2).min(text.len()), rng.pick(&words).chars())),
                // 把別處的一個子句插進來。
                3 => {
                    let other = parts_of(&parts[rng.usize_range(0, 4)]);
                    let stops: Vec<usize> = (0..text.len()).filter(|&n| "，。；、".contains(text[n])).collect();
                    if !other.is_empty() && !stops.is_empty() {
                        let at = *rng.pick(&stops) + 1;
                        text.splice(at..at, format!("{}，", rng.pick(&other)).chars().collect::<Vec<_>>());
                    }
                }
                // 兩個子句對調。
                4 => {
                    let own = parts_of(&parts[field]);
                    if own.len() > 1 {
                        let (a, b) = (rng.pick(&own).clone(), rng.pick(&own).clone());
                        let swapped = parts[field].replacen(&a, "\u{1}", 1).replacen(&b, &a, 1).replacen('\u{1}', &b, 1);
                        text = swapped.chars().collect();
                    }
                }
                // 整行搬到別欄。
                5 => {
                    let lines: Vec<String> = parts[field].lines().map(str::to_owned).collect();
                    let line = rng.pick(&lines).clone();
                    let to = rng.usize_range(0, 4);
                    parts[to] = format!("{}\n{line}", parts[to]);
                    text = lines.iter().filter(|l| **l != line).cloned().collect::<Vec<_>>().join("\n").chars().collect();
                    if to == field || text.is_empty() {
                        continue;
                    }
                }
                // 刪掉一個代碼。
                6 => {
                    let own: String = text.iter().collect();
                    if let (Some(a), Some(b)) = (own.find('［'), own.find('］')) {
                        text = format!("{}{}", &own[..a], &own[b + '］'.len_utf8()..]).chars().collect();
                    }
                }
                // 換成同床另一筆代碼。
                _ => {
                    let own: String = text.iter().collect();
                    let to = rng.usize_range(0, s.sources.len() - 1);
                    if let (Some(a), Some(b)) = (own.find('［'), own.find('］')) {
                        let code = clinical::source_token(&s.sources[to]);
                        text = format!("{}{code}{}", &own[..a], &own[b + '］'.len_utf8()..]).chars().collect();
                    }
                }
            }
            parts[field] = text.into_iter().collect();
            if parts.iter().any(|p| p.trim().is_empty()) {
                continue;
            }
            s.draft = isbar::serialize_owned(&parts);
        }
        if isbar::parse(&s.draft).is_none() || !clinical::issues(id, &s).is_empty() {
            refused += 1;
            continue;
        }
        passed += 1;
        let listed = bare(&clinical::pending(id, &s).join("\n"));
        for (n, field) in isbar::parse(&s.draft).unwrap().iter().enumerate() {
            let kept: String = field.split_inclusive('\n').filter(|l| !l.trim().starts_with("待確認") || l.contains('［')).collect();
            for line in field.lines().filter(|l| l.trim().starts_with("待確認") && !l.contains('［')) {
                let asked = bare(line.trim().trim_start_matches("待確認").trim_matches(['　', '：', ' ']));
                assert!(listed.contains(&asked), "{round} {} 「{line}」\n{listed}", id.as_str());
            }
            let all = rows(&kept);
            let codes: std::collections::BTreeSet<_> = all.iter().map(|(code, _)| code.clone()).collect();
            for code in codes {
                let src = s.sources.iter().find(|r| clinical::source_token(r) == format!("［{code}］"));
                let texts: Vec<String> = all.iter().filter(|(c, _)| *c == code).map(|(_, t)| {
                    // 「1425 左前臂」就是 14:25。
                    let text = src.map_or(t.as_str(), |r| {
                        let plain = r.time.replace(':', "");
                        t.strip_prefix(r.time.as_ref()).or_else(|| t.strip_prefix(plain.as_str())).unwrap_or(t).trim()
                    });
                    let text = bare(src.map_or(text, |r| text.strip_prefix(&format!("{}｜", r.title)).unwrap_or(text)));
                    let first = |r: &handoff_core::SourceRecord| -> Vec<String> { r.text.split('。').map(|s| bare(s.split(['，', '；']).next().unwrap_or(""))).filter(|s| !s.is_empty()).collect() };
                    src.map_or(text.clone(), |r| first(r).iter().fold(text, |t, s| t.replace(&format!("{}{s}", r.time), s)))
                }).collect();
                let whole = src.map(|r| r.text.to_string()).unwrap_or_default();
                let stops: &[char] = if n == 0 || src.is_some_and(|r| r.vitals.is_some()) { &['。', '、', '，'] } else { &['。'] };
                let mut known: Vec<String> = whole.split(stops).map(bare).filter(|k| !k.is_empty()).collect();
                known.push("過敏待確認".into());
                if n == 0 {
                    known.push(bare(&format!("{}（合成案例）", id.as_str())));
                }
                if src.is_some() && made_of(&texts.concat(), &known) {
                    continue;
                }
                assert!(!listed.is_empty(), "{round} {} {code} {texts:?}", id.as_str());
                for text in texts.iter().filter(|t| !t.is_empty() && !made_of(t, &known)) {
                    let part = src.is_some() && known.iter().any(|k| k.contains(text.as_str()));
                    // 照抄的整句拿掉，剩下的每個字都要查得到。
                    let text = &known.iter().fold(text.clone(), |t, k| t.replace(k.as_str(), ""));
                    let plain = src.map_or(listed.clone(), |r| listed.replace(r.time.as_ref(), ""));
                    assert!(part || listed.contains(text.as_str()) || plain.contains(text.as_str()), "{round} {} {code} 「{text}」\n{listed}", id.as_str());
                }
            }
        }
    }
    assert!(passed > 300 && refused > 500, "{passed} {refused}");
}
