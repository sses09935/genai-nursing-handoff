//! 脫離驅動後，再由檔案中的結果、逐項紀錄及 PNG 檔案交叉核對。
use crate::{driver::Result, station::digest};
use serde_json::{json, Value as V};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
fn check(ok: bool, what: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(what.to_string().into())
    }
}
fn field<'a>(v: &'a V, s: &str) -> Result<&'a str> {
    v[s].as_str().ok_or_else(|| format!("缺少 {s}").into())
}
fn n(v: &V, s: &str) -> Result<u64> {
    v[s].as_u64().ok_or_else(|| format!("無效數值 {s}").into())
}
fn array<'a>(v: &'a V, s: &str) -> Result<&'a [V]> {
    v[s].as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| format!("缺少清單 {s}").into())
}
fn gcd(x: u64, y: u64) -> u64 {
    if y == 0 {
        x
    } else {
        gcd(y, x % y)
    }
}
pub fn run(root: &Path) -> Result<V> {
    let p = root.canonicalize()?;
    let mut report: V = serde_json::from_slice(&fs::read(p.join("results.json"))?)?;
    let rows = report
        .as_object_mut()
        .ok_or("結果格式錯誤")?
        .remove("results")
        .ok_or("沒有逐項量測")?;
    let summary: V = serde_json::from_slice(&fs::read(p.join("summary.json"))?)?;
    check(report == summary, "摘要與總結果不同步")?;
    check(
        summary["passed"] == true && n(&summary, "issues")? == 0 && summary["errors"] == json!([]),
        "摘要沒有通過所有檢查",
    )?;
    let lines = fs::read_to_string(p.join("measurements.jsonl"))?;
    let rows = rows.as_array().ok_or("量測陣列格式錯誤")?;
    check(
        !rows.is_empty()
            && rows.len() == lines.lines().count()
            && rows.len() as u64 == n(&summary, "checks")?
            && n(&summary, "expected")? == rows.len() as u64,
        "標示分母不一致",
    )?;
    let mut shots = BTreeSet::new();
    for pic in array(&summary, "captures")? {
        let f = field(pic, "file")?;
        check(
            Path::new(f).parent() == Some(Path::new("screens"))
                && f.ends_with(".png")
                && shots.insert(f),
            "圖檔重複或不在 screens 下",
        )?;
        let q = p.join(f);
        check(
            q.canonicalize()? == q && digest(&q)? == field(pic, "sha256")?,
            "截圖變動或路徑不符",
        )?;
        let bytes = fs::read(q)?;
        check(
            bytes.len() > 32
                && bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                && u32::from_be_bytes(bytes[16..20].try_into()?) as u64 == n(pic, "width")?
                && u32::from_be_bytes(bytes[20..24].try_into()?) as u64 == n(pic, "height")?,
            "圖檔格式或尺寸不符",
        )?;
    }
    check(
        shots.len() as u64 == n(&summary, "photos")?
            && fs::read_dir(p.join("screens"))?
                .flatten()
                .filter(|f| f.file_name().as_encoded_bytes().ends_with(b".png"))
                .count()
                == shots.len(),
        "PNG 數目不符",
    )?;
    let mut requests = 0u64;
    for item in array(&summary, "sessions")? {
        check(
            n(item, "denied")? == 0
                && item["pageErrors"] == json!([])
                && item["requestFailures"] == json!([]),
            "瀏覽器工作階段含異常",
        )?;
        requests += n(item, "requested")?;
    }
    let mode = field(&summary["plan"], "mode")?;
    if mode != "gallery" {
        check(summary["version"] == "4.2.1", "驗收結果須由 4.2.1 產生")?;
    }
    if !matches!(mode, "live3" | "fallback1" | "gallery") {
        check(
            array(&summary, "sessions")?
                .iter()
                .all(|e| e["modelRequests"] == json!([])),
            "一般驗收不可呼叫模型",
        )?;
    }
    if mode == "live3" {
        let steps = fs::read_to_string(p.join("steps.jsonl"))?;
        let events = steps
            .lines()
            .map(serde_json::from_str::<V>)
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let before: V = serde_json::from_slice(&fs::read(p.join("before.json"))?)?;
        let after: V = serde_json::from_slice(&fs::read(p.join("after.json"))?)?;
        let sessions = array(&summary, "sessions")?;
        check(
            sessions.len() == 1
                && sessions[0]["modelRequests"] == json!(crate::live::PLAN)
                && after["requests"] == json!(crate::live::PLAN)
                && rows.len() == 3
                && events.len() == 6
                && summary["plan"]["countedInScore"] == false,
            "專用單題重跑的次數、順序或辨識不符",
        )?;
        for (i, id) in crate::live::PLAN.iter().enumerate() {
            check(
                rows[i]["page"] == *id
                    && rows[i]["unchangedCaseState"] == true
                    && rows[i]["unchangedBatch"] == true
                    && rows[i]["countedInScore"] == false
                    && events[i * 2]["id"] == *id
                    && events[i * 2]["event"] == "confirmed-local-form"
                    && events[i * 2 + 1]["id"] == *id
                    && events[i * 2 + 1]["valid"] == true,
                "缺少一次性送出及未登錄檢查",
            )?;
        }
        for k in ["caseStateSha256", "speechRowsSha256", "batch"] {
            check(
                !before[k].is_null() && before[k] == after[k],
                "首次原件或床位資料有變更",
            )?;
        }
    } else if mode == "fallback1" {
        let req = json!(["DEMO-01"]);
        let sessions = array(&summary, "sessions")?;
        let before: V = serde_json::from_slice(&fs::read(p.join("before.json"))?)?;
        let after: V = serde_json::from_slice(&fs::read(p.join("after.json"))?)?;
        let result: V = serde_json::from_slice(&fs::read(p.join("response.json"))?)?;
        check(
            sessions.len() == 1
                && sessions[0]["modelRequests"] == req
                && rows.len() == 1
                && rows[0]["requests"] == req
                && after["requests"] == req
                && before["case"] == "DEMO-01"
                && before["p2"] == after["original"]
                && before["otherCasesSha256"] == after["otherCasesSha256"]
                && result["runId"] == after["runId"]
                && result["status"] == "fallback"
                && result["modelRaw"]
                    .as_str()
                    .is_some_and(|s| s.contains("白痠"))
                && after["published"] == 0
                && after["accepted"] == false
                && after["reviewCount"] == 0
                && rows[0]["countedInScore"] == false,
            "單筆轉人工驗收的原件、次數或簽認狀態不符",
        )?;
    } else {
        for session in array(&summary, "sessions")? {
            check(
                session["modelRequests"].is_null() || session["modelRequests"] == json!([]),
                "一般頁面或觸控驗收不應啟動模型",
            )?;
        }
    }
    let mut dims = BTreeSet::new();
    let mut ratios = BTreeSet::new();
    let mut keys = BTreeSet::new();
    let mut linked = BTreeSet::new();
    let mut stats = BTreeMap::<String, usize>::new();
    let mut per_page = BTreeMap::<String, usize>::new();
    let mut roster_rows = 0usize;
    let mut coverage = BTreeMap::<String, V>::new();
    let mut seen = 0usize;
    let mut first_view = 0usize;
    let mut profiles = 0usize;
    let mut summary_at_top = 0usize;
    let mut condition_at_top = 0usize;
    let mut steps = 0;
    let mut changes = 0;
    let mut fields = 0;
    let mut replay_versions = 0usize;
    let mut allergy_citations = 0usize;
    let mut reload_controls = 0usize;
    let mut time_origin_shifts = 0usize;
    let mut visibility_checks = 0usize;
    let mut history_visibility = 0usize;
    let mut minimum_gap: Option<f64> = None;
    let mut max_move = 0_f64;
    let mut patient_text = crate::patient_text::Totals::default();
    let mut decoded = 0;
    let mut audio_decoded = 0;
    let mut script_comparisons = 0;
    let mut step_cursor = 0;
    let details = if matches!(
        mode,
        "workflow" | "handoff" | "intake" | "peer" | "fallback1"
    ) {
        fs::read_to_string(p.join("steps.jsonl"))?
    } else {
        String::new()
    };
    let details = details
        .lines()
        .map(serde_json::from_str::<V>)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for (line, row) in lines.lines().zip(rows) {
        check(
            serde_json::from_str::<V>(line)? == *row,
            "逐項紀錄與結果不一致",
        )?;
        check(row["problems"] == json!([]), "量測有未解決的問題")?;
        let w = n(row, "width")?;
        let h = n(row, "height")?;
        let name = field(row, "engine")?;
        let category = field(row, "kind")?;
        let page = row["page"].as_str().unwrap_or("");
        check(
            w > 0 && h > 0 && keys.insert((w, h, name, category, page)),
            "重複測試鍵或尺寸無效",
        )?;
        *stats.entry(format!("{name}-{category}")).or_default() += 1;
        let g = gcd(w, h);
        dims.insert((w, h));
        ratios.insert((w / g, h / g));
        if let Some(f) = row["file"].as_str() {
            linked.insert(f);
        }
        if let Some(a) = row["files"].as_array() {
            for f in a.iter().filter_map(V::as_str) {
                linked.insert(f);
            }
        }
        if let Some(a) = row["captures"].as_array() {
            for item in a {
                if let Some(f) = item.as_str().or_else(|| item["file"].as_str()) {
                    linked.insert(f);
                }
            }
        }
        match category {
            "live3" => check(
                mode == "live3" && n(row, "wallMs")? > 0 && array(row, "files")?.len() == 2,
                "三筆專用驗收缺少時間或圖檔",
            )?,
            "audio" => {
                script_comparisons += 6;
                let detail = &row["details"];
                check(
                    detail["segments"] == 6
                        && detail["returnToConsent"] == true
                        && detail["liveRetry"] == false
                        && detail["microphone"] == false
                        && array(detail, "hashAndDecodeChecks")?.len()
                            == n(detail, "playable")? as usize,
                    "語音報表或媒體讀回檢查未完成",
                )?;
                for item in array(detail, "hashAndDecodeChecks")? {
                    check(
                        n(&item["media"], "ready")? >= 2
                            && n(&item["media"], "error")? == 0
                            && item["media"]["paused"] == true
                            && field(item, "sha256")?.len() == 64,
                        "內嵌 WAV 的媒體載入值不合",
                    )?;
                    audio_decoded += 1;
                }
            }
            "workflow" | "handoff" | "intake" | "peer" | "fallback1" => {
                let list = array(row, "steps")?;
                if category == "fallback1" {
                    check(crate::fallback::valid_steps(list), "原文回填步驟缺漏")?;
                    for (idx, present) in [(2, false), (4, true), (5, false), (6, true), (7, true)]
                    {
                        let entry = &list[idx]["observed"];
                        let field = entry["sText"].as_str().ok_or("S 欄內容未記錄")?;
                        check(
                            entry["checks"] == json!([])
                                && entry["published"] == json!([])
                                && entry["signatureEmpty"] == true
                                && entry["otherBlank"] == 4
                                && entry["approveDisabled"] == true
                                && entry["originalButtonDisabled"] == present
                                && entry["runId"] == list[1]["observed"]["runId"]
                                && if present {
                                    field.contains("白痰")
                                        && !field.contains("白痠")
                                        && field.contains("［DEMO-01-P2・v1.0］")
                                } else {
                                    field.is_empty()
                                },
                            "S 欄原件、其他欄、回合與發布狀態未逐項吻合",
                        )?;
                    }
                }
                if category == "intake" {
                    check(crate::intake::validate_steps(list), "輸入校對步驟不完整")?;
                    let cases = array(&list[1]["observed"], "observed")?;
                    check(
                        cases.len() == 13
                            && cases
                                .iter()
                                .all(|c| c["p2Matches"] == true && c["problems"] == json!([])),
                        "13 床病況或核對證據不足",
                    )?;
                    check(
                        list[7]["observed"]["blockedDraftActions"] == 3
                            && list[9]["observed"]["h1Checked"] == false
                            && list[10]["observed"]["p2"] == crate::shift::EVAL_P2
                            && list[13]["observed"]["hasDraft"] == true,
                        "核對流程與 P2、H2 引用紀錄不完整",
                    )?;
                }
                if category == "peer" {
                    check(crate::peer::valid_steps(list), "互測與治理步驟不完整")?;
                    crate::peer::patch::verify_files(&p, row, list)?;
                    if summary["plan"]["visibilityAudit"] == 1 {
                        let observed = &list[5]["observed"]["visibility"];
                        check(
                            crate::peer::verify_visibility(observed),
                            "展開前後的焦點或可見性紀錄不合",
                        )?;
                        for point in observed.as_array().unwrap() {
                            visibility_checks += 1;
                            max_move = max_move.max(point["deltaY"].as_f64().unwrap().abs());
                        }
                    }
                }
                let full = summary["plan"]["part"] == "all";
                if full || category == "handoff" {
                    check(
                        list.len() == if category == "workflow" { 26 } else { 14 },
                        "交班步驟數不符",
                    )?
                }
                for s in list {
                    let logged = details.get(step_cursor).ok_or("詳細步驟不足")?;
                    step_cursor += 1;
                    let k = s
                        .as_str()
                        .or_else(|| s["step"].as_str())
                        .ok_or("測試項目名稱缺少")?;
                    check(
                        logged["step"] == k
                            && logged["engine"] == name
                            && logged["profile"] == row["profile"],
                        "步驟識別不同步",
                    )?;
                    if matches!(category, "workflow" | "peer" | "intake" | "fallback1") {
                        check(logged["details"] == s["observed"], "工作流程量測不同步")?
                    }
                    if category == "workflow"
                        && summary["plan"]["visibilityAudit"] == 1
                        && matches!(k, "front-return" | "admin-return")
                    {
                        let g = &s["observed"]["focusSpacing"];
                        let measured = crate::workflow::focus_distances(&g["geometry"])?;
                        check(
                            measured["minimumSeparationPx"] == g["minimumSeparationPx"]
                                && measured["textLines"] == g["textLines"],
                            "連結與相鄰文字的間距重算不合",
                        )?;
                        let gap = g["minimumSeparationPx"]
                            .as_f64()
                            .ok_or("缺少返回時的實測距離")?;
                        check(
                            gap >= 0. && n(g, "textLines")? > 0,
                            "返回連結外框干擾相鄰文字",
                        )?;
                        minimum_gap = Some(minimum_gap.map_or(gap, |v| v.min(gap)));
                        history_visibility += 1;
                    }
                }
                steps += list.len();
                if category == "handoff" {
                    if summary["version"] == "4.2.1" {
                        let cases = array(row, "replay")?;
                        check(
                            cases.len() == 2
                                && cases[0]["case"] == "EVAL-04"
                                && cases[1]["case"] == "EVAL-05",
                            "十床回放的兩個比對案例缺少",
                        )?;
                        for (i, case) in cases.iter().enumerate() {
                            let items = array(case, "versions")?;
                            check(items.len() == 3, "回放應有本版、前版和歷史版本")?;
                            for (j, (r, expected)) in
                                items.iter().zip(crate::replay::PROMPTS).enumerate()
                            {
                                let blocked = i == 1 && j != 0;
                                check(
                                    r["prompt"] == expected
                                        && r["fallback"] == blocked
                                        && r["templateFields"] == 5
                                        && r["fields"] == if blocked { 0 } else { 5 },
                                    "回放版本、警示或五欄不一致",
                                )?;
                                replay_versions += 1;
                            }
                        }
                        let refs = array(&cases[0], "citationChecks")?;
                        check(
                            refs.len() == 3
                                && refs.iter().zip(crate::replay::PROMPTS).all(|(r, p)| {
                                    r["version"] == p
                                        && r["source"] == "EVAL-04-S2"
                                        && r["allergyVisible"] == true
                                }),
                            "回放引用未見過敏標記",
                        )?;
                        allergy_citations += refs.len();
                        let control = &row["reloadControl"];
                        check(
                            control["sameDocument"] == false
                                && control["sameUrl"] == true
                                && control["revisionRetained"] == true
                                && control["originBefore"].is_number()
                                && control["originAfter"].is_number(),
                            "同址重載負對照未能區分新文件或草稿未保留",
                        )?;
                        reload_controls += 1;
                    }
                    for t in array(row, "transitions")? {
                        if summary["version"] == "4.2.1" {
                            check(
                                t["sameUrl"] == true
                                    && t["originBefore"].is_number()
                                    && t["originAfter"].is_number()
                                    && t["documentTime"].is_number(),
                                "網址或時間觀察值不完整",
                            )?;
                            time_origin_shifts += usize::from(
                                t["originBefore"] != t["originAfter"]
                                    || t["originBefore"] != t["documentTime"],
                            );
                        }
                        check(
                            t["retained"] == true
                                && t["sameDocument"] == true
                                && n(t, "touchEvents")? > 0
                                && n(t, "scroll")? <= n(t, "width")? + 1,
                            "交接狀態保留異常",
                        )?;
                        changes += 1;
                    }
                }
            }
            "layout" => {
                check(
                    n(row, "scroll")? <= w + 1
                        && row["actual"] == json!([w, h])
                        && row["coarse"] == true,
                    "可視寬度與配置不合",
                )?;
                *per_page.entry(page.to_owned()).or_default() += 1;
                if summary["version"] == "4.2.1" {
                    let f = &row["shift"];
                    match page {
                        k if crate::admin::extra(k) => check(
                            crate::admin::valid(k, f)
                                && n(f, "checked")? > 0
                                && f["problems"] == json!([]),
                            "管理頁狀態或寬度量測未完成",
                        )?,
                        "overview" => {
                            check(
                                f["visible"] == 13
                                    && f["matched"] == 13
                                    && f["date"] == crate::shift::DAY
                                    && f["shift"] == crate::shift::SHIFT
                                    && f["cutoff"] == "15:00",
                                "13 床短句、日期或班別不符",
                            )?;
                            roster_rows += 13;
                            if let Some(counters) = f["visibleCounters"].as_u64() {
                                let orientation = if w > h {
                                    "landscape"
                                } else if w == h {
                                    "square"
                                } else {
                                    "portrait"
                                };
                                let tag = format!("{name}-{orientation}");
                                let entry = coverage.entry(tag).or_insert_with(
                                    || json!({"inView":0,"tested":0,"maxMissingPixels":0}),
                                );
                                seen += 1;
                                first_view += usize::from(counters == 4);
                                entry["tested"] = json!(n(entry, "tested")? + 1);
                                entry["inView"] =
                                    json!(n(entry, "inView")? + u64::from(counters == 4));
                                entry["maxMissingPixels"] = json!(f["missingPixels"]
                                    .as_u64()
                                    .unwrap_or_default()
                                    .max(n(entry, "maxMissingPixels")?));
                            }
                        }
                        "prepare" | "editor" => {
                            check(
                                f["summaryInFlow"] == true
                                    && f["conditionInFlow"] == true
                                    && f["p2Matches"] == true
                                    && f["problems"] == json!([]),
                                "預設應顯示當床 P2 病況及識別摘要",
                            )?;
                            profiles += 1;
                            summary_at_top += usize::from(f["summaryInViewport"] == true);
                            condition_at_top += usize::from(f["conditionInViewport"] == true);
                        }
                        "intake-review" | "intake-retry" | "intake-p2" | "intake-cited" => check(
                            row["turns"] == 7 && row["intakeBed"] == "EVAL-03",
                            "對話轉錄檢查不完整",
                        )?,
                        _ => {}
                    }
                }
            }
            "focus" => {
                check(
                    array(row, "steps")?.len() == 4 && array(row, "fields")?.len() == 5,
                    "焦點或步驟缺少",
                )?;
                for x in array(row, "fields")? {
                    check(
                        x["before"]["hit"] == true
                            && x["after"]["hit"] == true
                            && x["after"]["focused"] == true,
                        "焦點核對不合",
                    )?;
                    fields += 1;
                }
            }
            "patient-text" => {
                check(mode == "patient-text", "病況獨立檢查不應混入主批")?;
                patient_text.verify(row)?;
                *per_page.entry(page.to_owned()).or_default() += 1;
            }
            "gallery" => decoded += n(row, "images")?,
            _ => return Err("無法識別的檢查類型".into()),
        }
    }
    check(step_cursor == details.len(), "逐步紀錄多出未核對的項目")?;
    check(linked == shots, "逐頁截圖對應不合")?;
    if mode == "handoff" {
        check(
            summary["plan"]["expectedTransitions"] == changes,
            "視窗交接核對次數有誤",
        )?
    }
    if !per_page.is_empty() {
        let plan = &summary["plan"];
        let expected = array(plan, "engines")?.len() * n(plan, "widthHeightCount")? as usize;
        check(
            per_page.len() == array(plan, "pages")?.len()
                && per_page.values().all(|x| *x == expected),
            "各頁完成分母與計畫不一致",
        )?;
    }
    let mut proof = json!({"mode":mode,"version":summary["version"],"checks":rows.len(),"counts":stats,
      "pages":per_page,"uniqueSizes":dims.len(),"orientedRatios":ratios.len(),"steps":steps,
      "transitions":changes,"fieldFocuses":fields,"imagesDecoded":decoded,"audioLoaded":audio_decoded,"audioRows":script_comparisons,"screenshots":shots.len(),"requests":requests,"verified":true,
      "initialCounters":{"allFourInView":first_view,"tested":seen,"byBrowserAndOrientation":coverage},
      "replayVersionChecks":replay_versions,"allergyCitationChecks":allergy_citations,
      "sameUrlReloadControls":reload_controls,"timeOriginShiftsDuringResize":time_origin_shifts,
      "peerFieldVisibilityChecks":visibility_checks,"maximumFieldTravelPx":max_move,
      "returnedFocusChecks":history_visibility,"minimumHistoryFocusGapPx":minimum_gap,
      "overviewBriefs":roster_rows,"conditionChecks":profiles,"summariesInViewport":summary_at_top,"conditionsInViewport":condition_at_top});
    if mode == "patient-text" {
        check(patient_text.checks == rows.len(), "病況總數不符")?;
        proof["patientText"] = patient_text.summary();
    }
    Ok(proof)
}
