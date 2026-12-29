//! 4.2.1 的三個附加頁面。另批量測，不和 28 個原狀態混算。
use crate::driver::{Result, Session};
use serde_json::{json, Value as V};
pub const PAGES: [(&str, &str, &str); 3] = [
    ("desk", "管理台", "/admin/dashboard"),
    ("triage", "待處理篩選", "/admin/triage?filter=needs"),
    ("speech", "六句轉寫對照", "/admin/speech"),
];
pub fn extra(key: &str) -> bool {
    PAGES.iter().any(|t| t.0 == key)
}
pub fn prepare(s: &mut Session, key: &str) -> Result<()> {
    match key {
        "desk" => {
            s.wait("[data-admin-desk]")?;
            crate::peer::patch::read_dashboard(s)?;
            let q=s.evaluate(r#"(async()=>{
              const r=await fetch('/admin/quality.json',{method:'GET',mode:'same-origin',credentials:'same-origin',cache:'no-store'});
              const d=await r.json();
              return [r.status,d.schema,d.application_release,d.evidence_release,d.verified_set,d.main?.trials,d.transcription?.clips];
            })()"#)?;
            if q != json!([
                200,
                "handoff.teaching-summary.v1",
                "4.2.1",
                "4.2.0",
                "TW-G15-1.0",
                36,
                6
            ]) {
                return Err(format!("本站版本與已凍結報表的分母或版本不符 {q}").into());
            }
        }
        "triage" => s.wait("#triage-filter")?,
        "speech" => {
            let form = "[data-speech-consent]";
            s.wait(form)?;
            if s.count(
                "[data-speech-row],[data-speech-reviewed],[data-speech-consent] input:checked",
            )? > 0
            {
                return Err("同意前不得載入逐句內容或預先勾選".into());
            }
            s.tap("[data-speech-consent] label")?;
            s.wait("[data-speech-consent] [name=consent]:checked")?;
            s.tap("[data-speech-consent] button[type=submit]")?;
            s.wait("[data-speech-reviewed]")?;
            s.ready()?;
            s.center("[data-speech-row]")?;
        }
        _ => return Err("不支援的管理頁".into()),
    };
    Ok(())
}
pub fn valid(key: &str, v: &V) -> bool {
    match key {
        "desk" => {
            v["counts"] == json!(["0／2", "0／4", "0／7", "0／3"])
                && v["summary"] == 7
                && v["receipt"] == 1
                && v["status"].as_str().is_some_and(|s| {
                    s.contains("尚未選擇活動來源") && s.contains("正式網站進度未核對")
                })
        }
        "triage" => {
            v["category"] == "needs"
                && v["summary"] == 7
                && v["options"] == 10
                && v["export"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("/admin/triage.csv?filter=needs"))
                && v["rows"].as_u64().is_some_and(|n| n <= 13)
                && v["rows"] == v["need"]
                && v["active"] == true
        }
        "speech" => {
            let Some(rows) = v["lines"].as_array() else {
                return false;
            };
            let mut names: Vec<_> = rows.iter().filter_map(|r| r[0].as_str()).collect();
            names.sort_unstable();
            rows.len() == 6
                && names == ["T01", "T02", "T03", "T04", "T05", "T06"]
                && v["reviewed"] == true
                && v["players"] == 0
                && rows.iter().all(|r| r[1] == 2 && r[2] == 2)
                && rows.iter().enumerate().all(|(i, r)| {
                    r[3] == if i == 5 {
                        "字面相符"
                    } else {
                        "請核對差異"
                    }
                })
        }
        _ => false,
    }
}
pub fn measure(s: &mut Session, key: &str, width: f64) -> Result<V> {
    let mut data=s.evaluate(r#"(()=>{
   const q=s=>document.querySelector(s),count=s=>document.querySelectorAll(s).length;
   const geometry=[...document.querySelectorAll('.desk a,.desk h2,.desk h3,.desk dl,.desk p,.desk dd,.desk dt,.tq-page a,.tq-page h2,.tq-page p,.tq-page select,.tq-page input,.tq-page button,.tq-page .tq-info,.tq-page .tq-bed,.tq-page .tq-flags')].filter(e=>e.getClientRects().length).map(e=>{
     const r=e.getBoundingClientRect();
     return [e.id||e.className||e.tagName,r.left,r.right,e.clientWidth,e.scrollWidth];
   });
   return {geometry,summary:count('[data-triage-count]'),counts:['cards','recheck','governance','ticket'].map(k=>q('[data-progress='+k+']')?.textContent),
    status:q('[data-progress=status]')?.textContent,receipt:count('[data-quality-export]'),category:q('#triage-filter')?.value,
    options:count('#triage-filter option'),export:q('#triage-export')?.getAttribute('href'),rows:count('[data-triage-case]'),
    need:Number(q('[data-triage-count=needs]')?.textContent),active:!!q('#triage-summary a[aria-current=page] [data-triage-count=needs]'),
    lines:[...document.querySelectorAll('[data-speech-row]')].map(e=>[e.dataset.speechRow,e.querySelectorAll('.speech-compare dd').length,[...e.querySelectorAll('.speech-compare dd')].filter(d=>d.innerText.trim()).length,e.querySelector('header b')?.innerText]),
    players:count('audio,[data-audio-retry],[data-audio-live]'),reviewed:!!q('[data-speech-reviewed]')};
 })()"#)?;
    let mut issues = vec![];
    if !valid(key, &data) {
        issues.push("admin-state".to_string())
    }
    let geometry = data
        .as_object_mut()
        .ok_or("管理頁缺少資料")?
        .remove("geometry")
        .ok_or("管理頁缺少尺寸")?;
    let geometry = geometry.as_array().ok_or("管理頁尺寸資料無效")?;
    if geometry.is_empty() {
        issues.push("admin-no-controls".to_string())
    }
    for g in geometry {
        let n = |i: usize| g[i].as_f64().unwrap_or(f64::NAN);
        if n(1) < -2. || n(2) > width + 2. || n(3) > 0. && n(4) > n(3) + 3. {
            issues.push(format!(
                "admin-bounds-{}",
                g[0].as_str().unwrap_or("element")
            ));
        }
    }
    issues.sort();
    issues.dedup();
    data["checked"] = json!(geometry.len());
    data["problems"] = json!(issues);
    Ok(data)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate() {
        assert_eq!(PAGES.len() * 319 * 2, 1914);
        assert!(PAGES
            .iter()
            .all(|p| !crate::layout::PAGES.iter().any(|t| p.0 == t.0)));
        assert!(!valid("desk", &V::Null));
        assert!(!valid("triage", &json!({"rows":0,"need":0})));
        assert!(!valid("speech", &json!({"lines":[]})));
    }
}
