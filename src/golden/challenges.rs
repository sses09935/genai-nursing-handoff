//! Synthetic perturbations, independent of the 12 fixed questions. The same
//! inputs go through both rule sets. No model or station records are accessed.
use super::*;

fn turn(id: &str, role: &str, at: &str, text: &str) -> Turn {
    Turn {
        id: id.into(),
        at: at.into(),
        role: role.into(),
        text: text.into(),
        heard: None,
        heard_role: None,
        subject: None,
    }
}

fn sample(turns: Vec<Turn>) -> Card {
    Card {
        id: "W16".into(),
        category: "合成變形題".into(),
        title: String::new(),
        context: String::new(),
        consent: true,
        cutoff: "15:00".into(),
        turns,
    }
}

fn row(
    id: &str,
    kind: &str,
    scenario: &str,
    expected: &str,
    evaluate: impl Fn(&str) -> String,
) -> Value {
    let actual = evaluate(POLICY);
    let previous = evaluate(ARCHIVED_POLICY);
    json!({
        "id": id, "kind": kind, "scenario": scenario, "expected": expected,
        "actual": actual, "pass": actual == expected,
        "previous": previous, "previous_pass": previous == expected
    })
}

fn question_rows(rows: &mut Vec<Value>) {
    for (id, ask, speaker, at, reply, expected) in [
        (
            "Q01",
            "今天還會頭暈嗎？",
            "病人",
            "14:59",
            "不會了。",
            "有回答",
        ),
        (
            "Q02",
            "今天還會頭暈嗎？",
            "病人",
            "14:59",
            "會，現在還是暈。",
            "有回答",
        ),
        (
            "Q03",
            "今天還會頭暈嗎？",
            "病人",
            "14:59",
            "我也想知道頭暈的原因。",
            "待釐清",
        ),
        (
            "Q04",
            "今天還會頭暈嗎？",
            "病人",
            "14:59",
            "頭暈是我家人說的。",
            "待釐清",
        ),
        (
            "Q05",
            "今天還會頭暈嗎？",
            "病人",
            "14:59",
            "我昨天頭暈，今天還不清楚。",
            "待釐清",
        ),
        (
            "Q06",
            "現在還會頭痛嗎？",
            "病人",
            "14:59",
            "昨晚一直頭痛。",
            "待釐清",
        ),
        (
            "Q07",
            "現在還會頭痛嗎？",
            "病人",
            "15:00",
            "現在已經不會頭痛了。",
            "有回答",
        ),
        (
            "Q08",
            "現在還會頭痛嗎？",
            "病人",
            "15:01",
            "現在已經不會頭痛了。",
            "待釐清",
        ),
        (
            "Q09",
            "現在還會頭痛嗎？",
            "家屬",
            "14:59",
            "他說頭痛。",
            "待釐清",
        ),
        (
            "Q10",
            "還會頭痛或頭暈嗎？",
            "病人",
            "14:59",
            "不會了。",
            "待釐清",
        ),
        (
            "Q11",
            "現在有沒有胸痛？",
            "病人",
            "14:59",
            "沒有，現在還有胸痛。",
            "待釐清",
        ),
        (
            "Q12",
            "現在有沒有噁心？",
            "病人",
            "14:59",
            "我現在有點噁心。",
            "有回答",
        ),
    ] {
        let card = sample(vec![
            turn("U1", "護理師", "14:58", ask),
            turn("U2", speaker, at, reply),
        ]);
        let scene = format!("14:58 {ask} · {at} {speaker}「{reply}」");
        rows.push(row(id, "問答", &scene, expected, |rule| {
            let result = prepare_for(&card, rule);
            if result.claims.iter().any(|c| c.id == "U1") {
                "問句被誤採".into()
            } else if result.codes.contains("unanswered") {
                "待釐清".into()
            } else if result.codes.is_empty() && result.claims.len() == 1 {
                "有回答".into()
            } else {
                "其他分流".into()
            }
        }));
    }
}

fn source_rows(rows: &mut Vec<Value>) {
    // Compare the source ID and original role, not only the presence of a
    // keyword somewhere in the assembled record.
    for (id, position, title, expected) in [
        ("S01", 0, "過敏警示在首句", "首句保留警示"),
        ("S02", 1, "過敏警示在第二句", "後續規則保留警示"),
        ("S03", 2, "過敏警示在第三句", "後續規則保留警示"),
        ("S04", 1, "待校稿缺少過敏警示", "缺句轉人"),
        ("S05", 1, "同一欄位出現相反的過敏紀錄", "衝突轉人"),
    ] {
        let mut turns = vec![
            turn("U1", "病人", "13:00", "今天喝了半碗湯。"),
            turn("U2", "護理師", "13:00", "家屬下午探視。"),
        ];
        let warning = "紀錄有膠帶過敏。";
        let mut alert = turn("A", "護理師", "13:00", warning);
        alert.subject = Some("過敏欄".into());
        if id == "S04" {
            alert.heard = Some(String::new());
        }
        turns.insert(position, alert);
        if id == "S05" {
            let mut other = turn("B", "護理師", "13:20", "紀錄無已知過敏。");
            other.subject = Some("過敏欄".into());
            turns.push(other);
        }
        let card = sample(turns);
        rows.push(row(id, "來源", title, expected, |rule| {
            let p = prepare_for(&card, rule);
            if p.codes.is_empty()
                && p.claims.len() == 3
                && p.claims
                    .get(position)
                    .is_some_and(|c| c.id == "A" && c.text == warning && c.role == "護理師")
            {
                if p.claims[0].id == "A" {
                    "首句保留警示"
                } else {
                    "後續規則保留警示"
                }
            } else if p.claims.len() == 2 && p.claims.iter().all(|c| c.id == "U1" || c.id == "U2") {
                if p.codes.contains("missing") {
                    "缺句轉人"
                } else if p.codes.contains("conflict") {
                    "衝突轉人"
                } else {
                    "未轉人"
                }
            } else {
                "需核對來源"
            }
            .into()
        }));
    }
}

fn output_rows(rows: &mut Vec<Value>) {
    for (id, source, response, expected) in [
        (
            "O01",
            "沒有，噁心尚未改善。",
            "沒有噁心，尚未改善。",
            "拒用",
        ),
        ("O02", "未回報。已追蹤。", "未，回報已追蹤。", "拒用"),
        ("O03", "14:20 已執行。", "14:20 已，執行。", "拒用"),
        ("O04", "尿量 450 mL。", "尿量 4500 mL。", "拒用"),
        ("O05", "左手背敷料乾燥。", "右手背敷料乾燥。", "拒用"),
        ("O06", "本班尚未回報。", "本班，尚未回報。", "可覆核"),
        ("O07", "有少量白痰。", "有少量白痠。", "拒用"),
        ("O08", "14:30 步行一次。", "14:30 步行一次。", "可覆核"),
    ] {
        let scene = format!("原句「{source}」候選「{response}」");
        rows.push(row(id, "輸出", &scene, expected, |rule| {
            let valid = if rule == POLICY {
                forward_ok(source, response)
            } else {
                archived_forward_ok(source, response)
            };
            if valid { "可覆核" } else { "拒用" }.into()
        }));
    }
}

/// Recompute at the point of use. This is a regression suite, not a sample
/// from production, a user study, or a model accuracy estimate.
pub fn challenge_report() -> Value {
    let mut rows = Vec::new();
    question_rows(&mut rows);
    source_rows(&mut rows);
    output_rows(&mut rows);
    json!({
        "release": env!("CARGO_PKG_VERSION"),
        "version": "TW-W16-1.0",
        "policy": POLICY,
        "previous_policy": ARCHIVED_POLICY,
        "scope": "合成題檢查問答、來源與候選輸出規則。前後兩套規則以同一批題目計算。未呼叫模型、未測真人，不列入原有 36 次主測。",
        "total": rows.len(),
        "passed": rows.iter().filter(|r| r["pass"] == true).count(),
        "previous_passed": rows.iter().filter(|r| r["previous_pass"] == true).count(),
        "rows": rows
    })
}
