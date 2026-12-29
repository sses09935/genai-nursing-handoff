//! 逐床短句與病況欄對照。前 3 床取自 workflow::load_fixtures，
//! 後 10 床取自合成評估案例中 P3 的 roster.focus。
//! 新增或更換案例時應先重查來源，不能以 DOM 內容自動取代基準。
use crate::driver::{Result, Session};
use serde_json::{json, Value as V};

pub const BEDS: [(&str, &str, &str); 13] = [
    ("DEMO-01", "胸部 X 光報告待回傳", "68 歲女性・發燒與咳嗽"),
    (
        "DEMO-02",
        "核對明日大腸鏡排程與過敏欄",
        "56 歲男性・貧血原因評估",
    ),
    ("DEMO-03", "尿液檢驗結果待回報", "72 歲女性・頻尿與排尿不適"),
    (
        "EVAL-01",
        "複查胸部 X 光報告尚未出具",
        "66 歲男性・跌倒後右側胸痛",
    ),
    (
        "EVAL-02",
        "追蹤複查胸片正式報告",
        "65 歲男性・跌倒後左側胸痛",
    ),
    (
        "EVAL-03",
        "明日胃鏡報到時間尚待確認",
        "54 歲女性・反覆上腹悶痛",
    ),
    (
        "EVAL-04",
        "內視鏡室待通知明日報到時間",
        "55 歲女性・餐後上腹灼熱",
    ),
    ("EVAL-05", "追蹤血鉀複驗回報", "70 歲女性・腹瀉後倦怠"),
    (
        "EVAL-06",
        "血鉀追蹤檢驗值尚未回傳",
        "71 歲女性・腹瀉後全身無力",
    ),
    (
        "EVAL-07",
        "核對腹部敷料滲液範圍",
        "58 歲男性・膽囊切除術後第 1 天",
    ),
    (
        "EVAL-08",
        "查看右上腹敷料畫記是否擴大",
        "59 歲男性・膽囊切除術後第 1 天",
    ),
    (
        "EVAL-09",
        "核對 14:30 量杯尿量並補登",
        "74 歲女性・雙側腳踝水腫",
    ),
    (
        "EVAL-10",
        "比對 14:25 留存尿杯並完成登錄",
        "73 歲女性・雙腳水腫",
    ),
];
pub const EVAL_P2: &str = "午餐後上腹悶痛 2 分（0–10 分），本班無嘔吐紀錄。";
pub const SHIFT: &str = "白班 → 小夜班";
pub const DAY: &str = "2026-12-16";
pub(crate) const CONDITIONS: [&str; 13] = [
    "午間仍咳嗽、有少量白痰，病人表示休息時沒有喘。胸部 X 光已完成，報告尚未回傳。",
    "下午在床邊坐起時仍短暫頭暈，坐定後緩解；病人表示本班沒有腹痛。",
    "相較上午，下午仍頻繁如廁並訴排尿灼熱；本班尿液檢體已送驗，結果待回報。",
    "右胸深呼吸時痛 3 分（0–10 分）；坐著交談時可說完整句子。",
    "左胸咳嗽時痛 4 分（0–10 分）；坐起後可與護理師持續交談。",
    EVAL_P2,
    "下午自述上腹灼熱 3 分（0–10 分），午餐約吃半碗飯；本班未嘔吐。",
    "本班解稀便一次，下午仍感疲倦，能自行飲水。",
    "下午仍感雙腿無力，本班解軟便一次，能自行飲水。",
    "坐起時切口痛 3 分（0–10 分），本班已進食半碗稀飯，未見嘔吐。",
    "翻身時切口痛 4 分（0–10 分），下午進食少量麵條，未訴噁心。",
    "截至 14:00 已登錄飲水 550 mL、尿量 400 mL；14:30 另有一杯尿尚未登錄。",
    "截至 14:00 已登錄飲水 600 mL、尿量 450 mL；14:25 留存的一杯尿尚未計入。",
];
/// 測試程式與站台的原始合成評估案例若有版本落差，必須先指出，不能只對 DOM 自洽。
pub fn cross_check(root: &std::path::Path) -> Result<V> {
    let path = root.join("GenAI護理交接班系統_十個合成評估案例.json");
    let data: V = serde_json::from_slice(&std::fs::read(&path)?)?;
    let cases = rows(&data["cases"]);
    if cases.len() != 10 {
        return Err("應有十筆評估合成資料".into());
    }
    for (i, (id, expected, _)) in BEDS.iter().enumerate().skip(3) {
        let c = cases
            .iter()
            .find(|r| r["id"] == *id)
            .ok_or("合成評估案例編號不存在")?;
        let src = rows(&c["sources"]);
        let p3 = src
            .iter()
            .find(|q| q["id"] == format!("{id}-P3"))
            .ok_or("缺少床邊紀錄 P3")?;
        let p2 = src
            .iter()
            .find(|q| q["id"] == format!("{id}-P2"))
            .ok_or("缺少本班紀錄 P2")?;
        let observation = rows(&p2["fields"])
            .iter()
            .find(|v| v["label"] == "本班病況")
            .ok_or("缺少病況")?;
        if c["shift"] != SHIFT
            || c["cutoff"] != "15:00"
            || p3["roster"]["focus"] != *expected
            || observation["text"] != CONDITIONS[i]
        {
            return Err(format!("{id} 班別、截點、交班重點或本班病況與本版驗收基準不符").into());
        }
    }
    Ok(
        json!({"evalCases":10,"p2Matched":10,"focusMatched":10,"sourceSha256":crate::station::digest(&path)?}),
    )
}

const ROSTER: &str = r#"(()=>{
 const read=e=>{
   if(!e)return null;
   const r=e.getBoundingClientRect(),c=getComputedStyle(e);
   const text=document.createRange();text.selectNodeContents(e);
   const rects=[...text.getClientRects()].filter(b=>b.width>0&&b.height>0).map(t=>[t.left-r.left,t.right-r.right,t.top-r.top,t.bottom-r.bottom]);
   return {label:e.textContent.trim(),width:r.width,height:r.height,visibility:c.visibility,opacity:c.opacity,extent:[e.clientWidth,e.scrollWidth,e.clientHeight,e.scrollHeight],rects};
 };
 return {rows:[...document.querySelectorAll('tr[data-case-row]')].map(row=>({id:row.querySelector('.case-primary a')?.getAttribute('href'),open:row.querySelector('.case-open a')?.getAttribute('href'),brief:read(row.querySelector('.case-scenario'))})),
 dateAttr:document.querySelector('.shift-clock time')?.getAttribute('datetime'),
 schedule:[...document.querySelectorAll('.shift-clock dd')].map(read),
 metrics:[...document.querySelectorAll('.shift-metrics .metric')].map(e=>{
     const n=e.querySelector('.metric-num'),r=n?.getBoundingClientRect();
     const center=r&&r.left+r.width/2;
     const navbar=document.querySelector('.main-nav');
     const cover=navbar?.getBoundingClientRect();
     const end=cover&&center>=cover.left&&center<cover.right&&cover.top>innerHeight*.5&&['fixed','sticky'].includes(getComputedStyle(navbar).position)?Math.min(innerHeight,cover.top):innerHeight;
     const numbersShown=r&&r.top>=0&&r.bottom<=end&&[r.top+1,(r.top+r.bottom)/2,r.bottom-1].every(y=>e.contains(document.elementFromPoint(center,y)));
     return [e.querySelector('.metric-label')?.innerText,n?.innerText,e.getBoundingClientRect().height,!!numbersShown,Math.round(r?.top),Math.ceil(r?.bottom),Math.floor(end),Math.max(0,Math.ceil(r?.bottom-end))];
 }),
 intake:[...document.querySelectorAll('.shift-heading a.shift-intake')].map(e=>e.getAttribute('href')),
 pending:document.querySelector('.shift-heading a[href="/tasks?filter=open"] b')?.innerText,
 legacy:document.querySelectorAll('.case-scenario').length};
})()"#;
const DETAIL: &str = r#"(()=>{
 const read=e=>{
  if(!e)return null;
  const r=e.getBoundingClientRect(),c=getComputedStyle(e);
  const t=document.createRange();t.selectNodeContents(e);
  const rects=[...t.getClientRects()].filter(b=>b.width>0&&b.height>0).map(b=>[b.left-r.left,b.right-r.right,b.top-r.top,b.bottom-r.bottom]);
  return {label:e.textContent.trim(),visibility:c.visibility,opacity:c.opacity,width:r.width,height:r.height,extent:[e.clientWidth,e.scrollWidth,e.clientHeight,e.scrollHeight],rects,
   collapsed:!!e.closest('details:not([open])'),bounds:[r.left,r.right,r.top,r.bottom],onScreen:r.top>=0&&r.bottom<=innerHeight};
 };
 const z=document.querySelector('.shift-profile');
 return {caseId:document.body.dataset.case,profile:z?.dataset.caseId,title:read(z?.querySelector('.shift-brief strong')),
 brief:read(z?.querySelector('[data-patient-summary]')),observation:read(z?.querySelector('.shift-observation')),
 link:z?.querySelector('.shift-observation a')?.getAttribute('href'),openedDetails:!!z?.querySelector('details[open]'),viewport:[innerWidth,innerHeight],scroll:document.documentElement.scrollWidth};
})()"#;
fn rows(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn shown(v: &V) -> bool {
    v["width"].as_f64().is_some_and(|n| n > 0.)
        && v["height"].as_f64().is_some_and(|n| n > 0.)
        && v["visibility"] == "visible"
        && v["opacity"] != "0"
        && v["collapsed"] != true
        && v["label"].as_str().is_some_and(|t| !t.is_empty())
        && !rows(&v["rects"]).is_empty()
}
fn whole(v: &V) -> bool {
    if !shown(v) {
        return false;
    }
    let e = &v["extent"];
    let n = |i: usize| e[i].as_f64().unwrap_or(f64::NAN);
    if n(0) > 0. && n(1) > n(0) + 2. || n(2) > 0. && n(3) > n(2) + 2. {
        return false;
    }
    rows(&v["rects"]).iter().all(|r| {
        let d = |i: usize| r[i].as_f64().unwrap_or(f64::NAN);
        d(0) >= -2. && d(1) <= 2. && d(2) >= -3. && d(3) <= 3.
    })
}
pub fn overview(s: &mut Session) -> Result<V> {
    let raw = s.evaluate(ROSTER)?;
    let mut failures = vec![];
    let mut truncated = vec![];
    let schedule = rows(&raw["schedule"]);
    let timing = raw["dateAttr"] == DAY
        && schedule.len() == 3
        && schedule
            .iter()
            .zip([DAY, SHIFT, "15:00"])
            .all(|(v, t)| v["label"] == t && shown(v));
    if !timing {
        failures.push("shift-date-or-time")
    }
    let metrics = rows(&raw["metrics"]);
    let names = ["總床數", "需交班", "待承接", "已承接"];
    let mut counts = vec![];
    for (i, v) in metrics.iter().enumerate() {
        if i >= names.len() || v[0] != names[i] || v[2].as_f64().unwrap_or(0.) <= 0. {
            failures.push("shift-counter-label")
        }
        if let Some(n) = v[1].as_str().and_then(|s| s.trim().parse::<usize>().ok()) {
            counts.push(n)
        }
    }
    if counts.len() != 4 || counts[0] != 13 || counts[1..].iter().sum::<usize>() != 13 {
        failures.push("shift-counter-total")
    }
    if raw["pending"] != "13" || raw["intake"] != json!(["/intake"]) {
        failures.push("shift-actions")
    }
    let list = rows(&raw["rows"]);
    if list.len() != 13 || raw["legacy"] != 13 {
        failures.push("shift-roster-count")
    }
    let mut matched = 0;
    let mut visible = 0;
    for (cid, expected, _) in BEDS {
        let src = format!("/case/{cid}");
        let mut found = list.iter().filter(|r| r["id"] == src && r["open"] == src);
        let Some(row) = found.next() else {
            failures.push("shift-case-link");
            continue;
        };
        if found.next().is_some() {
            failures.push("shift-duplicate")
        }
        let f = &row["brief"];
        if f["label"] == expected {
            matched += 1
        } else {
            failures.push("shift-mismatch")
        }
        if whole(f) {
            visible += 1
        } else {
            failures.push("shift-truncated");
            truncated.push(json!({"id":cid,"extent":f["extent"],"rects":f["rects"],"visibility":f["visibility"]}))
        }
    }
    failures.sort();
    failures.dedup();
    Ok(
        json!({"problems":failures,"visible":visible,"matched":matched,"truncated":truncated,
       "date":raw["dateAttr"],"shift":schedule.get(1).map(|x|&x["label"]),"cutoff":schedule.get(2).map(|x|&x["label"]),
       "counts":counts,"pending":raw["pending"],"visibleCounters":metrics.iter().filter(|m|m[3]==true).count(),
       "missingPixels":metrics.iter().filter_map(|m|m[7].as_u64()).max(),"counterGeometry":metrics}),
    )
}
pub fn detail(s: &mut Session, id: &str) -> Result<V> {
    let raw = s.evaluate(DETAIL)?;
    let ix = BEDS
        .iter()
        .position(|t| t.0 == id)
        .ok_or("應為內建合成案例")?;
    let expected = BEDS[ix].2;
    let w = raw["viewport"][0].as_f64().ok_or("缺少可用寬度")?;
    let mut issues = vec![];
    if raw["caseId"] != id || raw["profile"] != id {
        issues.push("patient-wrong-bed")
    }
    if raw["title"]["label"] != "病人病況" || !shown(&raw["title"]) {
        issues.push("patient-title")
    }
    if raw["brief"]["label"] != expected || !whole(&raw["brief"]) {
        issues.push("patient-summary")
    }
    let observation = &raw["observation"];
    if !whole(observation)
        || !observation["label"]
            .as_str()
            .is_some_and(|s| s.contains("本班病況") && s.contains(CONDITIONS[ix]))
    {
        issues.push("patient-condition")
    }
    if raw["link"] != format!("#record-{id}-P2") {
        issues.push("patient-p2")
    }
    for key in ["brief", "observation"] {
        let b = &raw[key]["bounds"];
        if b[0].as_f64().unwrap_or(-10.) < -2. || b[1].as_f64().unwrap_or(w + 10.) > w + 2. {
            issues.push("patient-horizontal-bounds")
        }
    }
    if raw["scroll"].as_f64().is_none_or(|n| n > w + 1.) {
        issues.push("patient-document-width")
    }
    let diagnostics = if issues.is_empty() {
        V::Null
    } else {
        json!({"briefEdges":raw["brief"]["rects"],"conditionEdges":observation["rects"],"briefExtent":raw["brief"]["extent"],"conditionExtent":observation["extent"]})
    };
    Ok(
        json!({"problems":issues,"case":id,"summaryInFlow":shown(&raw["brief"]),"summaryInViewport":raw["brief"]["onScreen"],
     "conditionInFlow":shown(observation),"conditionInViewport":observation["onScreen"],"detailsOpen":raw["openedDetails"],"p2Matches":observation["label"].as_str().is_some_and(|s|s.contains(CONDITIONS[ix])),
     "p2":raw["link"],"diagnostics":diagnostics}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_beds() {
        assert_eq!(
            BEDS.iter()
                .map(|t| t.0)
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            13
        );
        assert_eq!(
            BEDS.iter()
                .map(|t| t.1)
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            13
        )
    }
    #[test]
    fn detect_cutoff() {
        let mut field = json!({"width":98,"height":28,"visibility":"visible","opacity":"1","label":"完整","extent":[98,98,28,28],"rects":[[1,0,0,0]]});
        assert!(whole(&field));
        field["extent"][3] = json!(55);
        assert!(!whole(&field));
        field["extent"][3] = json!(28);
        field["rects"][0][1] = json!(45);
        assert!(!whole(&field))
    }
}
