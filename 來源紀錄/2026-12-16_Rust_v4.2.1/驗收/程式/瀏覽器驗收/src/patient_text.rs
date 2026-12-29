//! 獨立補查病況的文字行框與前景命中，不改字級、縮放、導覽或折疊狀態。
use crate::{
    driver::{Result, Session},
    layout::open_editor,
    report::Report,
    shift,
    sizes::{matrix, Size},
    station::{assets, Station},
};
use serde_json::{json, Value as V};
use std::path::Path;

const NAMES: [&str; 5] = ["title", "summary", "label", "condition", "source"];
const ROUTES: [(&str, &str); 2] = [("prepare", "DEMO-01"), ("editor", "EVAL-05")];
// 只對文字本身建立 Range，分開處理標題、全文與引用。每一片段
// 上中下三列沿水平方向取點，列中相鄰取樣點至多間隔 10 CSS px。
const GEOMETRY: &str = r#"(()=>{
 const root=document.querySelector('.shift-profile'), p=root.querySelector('.shift-observation');
 const nodes=[root.querySelector('.shift-brief strong'),root.querySelector('[data-patient-summary]'),p.querySelector('span'),p,p.querySelector('a')];
 const measurements=nodes.map(e=>{
   const style=getComputedStyle(e), fragments=[], words=[];
   for(const t of e.childNodes){
     if(t.nodeType!==Node.TEXT_NODE||!t.data.trim())continue;
     words.push(t.data.trim());
     const range=document.createRange();
     range.setStart(t,t.data.length-t.data.trimStart().length);range.setEnd(t,t.data.trimEnd().length);
     for(const r of range.getClientRects()){
       if(r.width<=0||r.height<=0)continue;
       const edgeX=Math.min(1.5,r.width/3),edgeY=Math.min(1.5,r.height/3),n=Math.max(2,Math.ceil((r.width-2*edgeX)/10));
       const hits={},examples={};
       for(const y of [r.top+edgeY,(r.top+r.bottom)/2,r.bottom-edgeY]){
         for(let i=0;i<=n;i++){
            const x=r.left+edgeX+(r.width-2*edgeX)*i/n;
            const h=document.elementFromPoint(x,y);
            const name=h===e?'self':!h?'outside':h.closest('.main-nav,.sidebar')?'nav':h.tagName+'.'+String(h.className).slice(0,48);
            hits[name]=(hits[name]??0)+1;
            if(h!==e&&!examples[name]) examples[name]=[x,y];
         }
       }
       fragments.push({box:[r.left,r.top,r.right,r.bottom],hits,examples,samples:(n+1)*3});
     }
   }
   return {text:words.join(''),font:parseFloat(style.fontSize),visibility:style.visibility,opacity:style.opacity,
    folded:!!e.closest('details:not([open]),[hidden]'),fragments};
 });
 return {caseId:root.dataset.caseId,role:document.body.dataset.role,origin:[scrollX,scrollY],viewport:[innerWidth,innerHeight],dpr:devicePixelRatio,
   scale:visualViewport.scale,source:p.querySelector('a').getAttribute('href'),detailsOpen:!!root.querySelector('details[open]'),
   fields:measurements};
})()"#;
fn require(ok: bool, why: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(format!("病況文字量測不符 {why}").into())
    }
}
fn assess(raw: &V, id: &str, size: &Size) -> Result<V> {
    let ix = shift::BEDS
        .iter()
        .position(|t| t.0 == id)
        .ok_or("未知合成床號")?;
    let expected = [
        "病人病況",
        shift::BEDS[ix].2,
        "本班病況",
        shift::CONDITIONS[ix],
    ];
    require(
        raw["caseId"] == id
            && raw["role"] == "outgoing"
            && raw["detailsOpen"] == false
            && raw["source"] == format!("#record-{id}-P2"),
        "床位、登入角色、來源或明細狀態",
    )?;
    require(
        raw["viewport"] == json!([size.width, size.height])
            && raw["dpr"] == size.dpr
            && raw["scale"].as_f64().is_some_and(|x| (x - 1.).abs() < 0.01),
        "尺寸、倍率或縮放",
    )?;
    let fields = raw["fields"].as_array().ok_or("缺少行框")?;
    require(fields.len() == 5, "應分開量測兩個標題、兩個文字區和來源")?;
    let mut results = json!({});
    for (index, (name, item)) in NAMES.into_iter().zip(fields).enumerate() {
        let text = item["text"].as_str().ok_or("無文字")?;
        require(
            if index < 4 {
                text == expected[index]
            } else {
                text.starts_with(&format!("{id}-P2 · "))
            },
            &format!("{name} 原文差異 {text}"),
        )?;
        let rects = item["fragments"].as_array().ok_or("缺少可測量的文字行框")?;
        require(
            item["visibility"] == "visible"
                && item["folded"] == false
                && item["opacity"] != "0"
                && item["font"].as_f64().is_some_and(|v| v > 0.)
                && !rects.is_empty(),
            "文字須保持展開並有行框",
        )?;
        let mut outside = false;
        let mut nav = 0;
        let mut foreign = 0;
        let mut total = 0;
        for frag in rects {
            let r = |j: usize| frag["box"][j].as_f64().unwrap_or(f64::NAN);
            require(r(0) < r(2) && r(1) < r(3), "文字行框無面積")?;
            outside |=
                r(0) < 0. || r(1) < 0. || r(2) > size.width as f64 || r(3) > size.height as f64;
            let hits = frag["hits"].as_object().ok_or("無前景取樣")?;
            let mut checked = 0usize;
            for (which, amount) in hits {
                let n = amount.as_u64().ok_or("取樣次數缺少")? as usize;
                checked += n;
                match which.as_str() {
                    "self" => {}
                    "outside" => outside = true,
                    "nav" => nav += n,
                    _ => foreign += n,
                }
            }
            require(
                checked >= 9 && checked.is_multiple_of(3) && frag["samples"] == checked,
                "前景取樣數不符",
            )?;
            total += checked;
        }
        results[name] = json!({"visible":!outside&&nav==0&&foreign==0,"outside":outside,"navHits":nav,"otherHits":foreign,"rectangles":rects.len(),"pointChecks":total});
    }
    let summary = results["title"]["visible"] == true && results["summary"]["visible"] == true;
    let body = results["label"]["visible"] == true && results["condition"]["visible"] == true;
    let link = results["source"]["visible"] == true;
    Ok(
        json!({"summary":summary,"condition":body,"source":link,"complete":summary&&body&&link,"fields":results}),
    )
}
fn capture(s: &mut Session, r: &mut Report, k: &Size, key: &str, id: &str) -> Result<()> {
    s.resize(k.width, k.height)?;
    s.evaluate("(window.scrollTo({left:0,top:0,behavior:'instant'}),true)")?;
    s.settle(0)?;
    let mark = s.pin_document()?;
    let first = s.evaluate(GEOMETRY)?;
    require(first["origin"] == json!([0, 0]), "首屏須位於文件起點")?;
    let state = assess(&first, id, k)?;
    let mut files = Vec::<V>::new();
    let need = state["complete"] != true;
    let sample = need
        || matches!(
            (k.width, k.height),
            (280, 653)
                | (320, 480)
                | (480, 320)
                | (594, 368)
                | (382, 580)
                | (820, 1180)
                | (1180, 820)
        );
    let begin = r.shot(s, k, &format!("{key}-first"), false, sample)?;
    if !begin.is_null() {
        files.push(begin)
    }
    let mut later = V::Null;
    let mut seen = V::Null;
    let mut problems = Vec::new();
    if need {
        s.center(".shift-profile .shift-observation")?;
        later = s.evaluate(GEOMETRY)?;
        seen = assess(&later, id, k)?;
        let unchanged = s.unchanged_document(&mark)?
            && NAMES.iter().enumerate().all(|(i, _)| {
                first["fields"][i]["text"] == later["fields"][i]["text"]
                    && first["fields"][i]["font"] == later["fields"][i]["font"]
            });
        if !unchanged {
            problems.push("document-or-font-change")
        }
        if state["summary"] != true && seen["summary"] != true {
            problems.push("summary-not-reachable")
        }
        if seen["condition"] != true
            || seen["source"] != true
            || later["origin"][1].as_f64().unwrap_or(0.) <= 0.
        {
            problems.push("condition-or-source-not-reachable")
        }
        let scrolled = r.shot(s, k, &format!("{key}-scroll"), !problems.is_empty(), true)?;
        if !scrolled.is_null() {
            files.push(scrolled)
        }
    }
    r.push(json!({"kind":"patient-text","page":key,"engine":s.engine,"profile":k.label,"width":k.width,"height":k.height,"dpr":k.dpr,"case":id,
        "first":first,"after":later,"initial":state,"afterScroll":seen,"files":files,"problems":problems}))
}
pub fn run(
    site: &Path,
    out: &Path,
    port: u16,
    engines: &[&str],
    choice: &str,
    shots: &str,
) -> Result<()> {
    let all = matrix()
        .into_iter()
        .filter(|k| choice == "all" || choice.split(',').any(|q| q == k.dimensions()))
        .collect::<Vec<_>>();
    require(
        !all.is_empty() && (choice == "all" || choice.split(',').count() == all.len()),
        "尺寸清單錯誤",
    )?;
    let hashes = assets(site)?;
    let mut report = Report::new(
        out,
        shots,
        json!({"mode":"patient-text","engines":engines,"pages":["prepare","editor"],"widthHeightCount":all.len(),
       "hashes":hashes,"source":shift::cross_check(site)?,"shots":shots,"roles":["outgoing"],"fixedTemplate":true,"foregroundStrideCssPx":10,"verticalSamples":3}),
    )?;
    report.expected = all.len() * 2 * engines.len();
    report.progress()?;
    let result = (|| -> Result<()> {
        for e in engines {
            for dpr in [1, 3, 2] {
                let sizes = all.iter().filter(|k| k.dpr == dpr).collect::<Vec<_>>();
                let Some(start) = sizes.first() else { continue };
                let mut station = Station::start(site, port)?;
                report.version(&station.version)?;
                let mut s = Session::launch(e, port)?;
                let measure = (|| -> Result<()> {
                    s.context(start.device(), dpr, 390, 844)?;
                    s.login(false)?;
                    for (key, id) in ROUTES {
                        s.resize(390, 844)?;
                        s.go(&format!("/case/{id}"))?;
                        if key == "editor" {
                            open_editor(&mut s)?;
                        }
                        s.wait(".shift-profile .shift-observation")?;
                        for k in &sizes {
                            capture(&mut s, &mut report, k, key, id)?;
                        }
                        report.progress()?;
                        println!("{e} {key} {dpr}x {} 組病況行框", sizes.len());
                    }
                    Ok(())
                })();
                report.trace(s.close()?);
                measure?;
                station.verify()?;
            }
        }
        require(assets(site)? == hashes, "執行檔或網頁資產變動")
    })();
    report.finish(result.err().map(|v| v.to_string()))
}
#[derive(Default)]
pub(crate) struct Totals {
    pub checks: usize,
    summary: usize,
    condition: usize,
    source: usize,
    all: usize,
    scroll: usize,
    nav: usize,
    outside: usize,
    other: usize,
    reachable: usize,
    samples: u64,
    dimensions: std::collections::BTreeMap<String, V>,
}
impl Totals {
    pub fn verify(&mut self, row: &V) -> Result<()> {
        let k = matrix()
            .into_iter()
            .find(|v| row["width"] == v.width && row["height"] == v.height && row["dpr"] == v.dpr)
            .ok_or("未列入尺寸表")?;
        let key = row["page"].as_str().ok_or("缺頁")?;
        let id = ROUTES.iter().find(|t| t.0 == key).ok_or("頁面不符")?.1;
        let first = &row["first"];
        let state = assess(first, id, &k)?;
        require(
            row["initial"] == state && first["origin"] == json!([0, 0]) && row["case"] == id,
            "首屏比對不合",
        )?;
        self.checks += 1;
        self.summary += usize::from(state["summary"] == true);
        self.condition += usize::from(state["condition"] == true);
        self.source += usize::from(state["source"] == true);
        self.all += usize::from(state["complete"] == true);
        let fields = &state["fields"];
        let any = |key: &str| {
            ["label", "condition"]
                .iter()
                .any(|f| fields[f][key].as_u64().is_some_and(|n| n > 0))
        };
        let outside = ["label", "condition"]
            .iter()
            .any(|f| fields[f]["outside"] == true);
        self.nav += usize::from(any("navHits"));
        self.other += usize::from(any("otherHits"));
        self.outside += usize::from(outside);
        let mut count = |a: &V| {
            for f in NAMES {
                self.samples += a["fields"][f]["pointChecks"].as_u64().unwrap_or_default()
            }
        };
        count(&state);
        if state["complete"] != true {
            self.scroll += 1;
            let later = &row["after"];
            let seen = assess(later, id, &k)?;
            count(&seen);
            require(
                (state["summary"] == true || seen["summary"] == true)
                    && seen["condition"] == true
                    && seen["source"] == true
                    && seen == row["afterScroll"]
                    && later["origin"][1].as_f64().is_some_and(|y| y > 0.),
                "垂直移動後仍有遮擋",
            )?;
            for index in 0..5 {
                require(
                    first["fields"][index]["font"] == later["fields"][index]["font"]
                        && first["fields"][index]["text"] == later["fields"][index]["text"],
                    "捲動後字級或內容改變",
                )?;
            }
            let label = format!(
                "{}-{}-{}",
                row["engine"].as_str().unwrap_or(""),
                key,
                k.dimensions()
            );
            self.dimensions.insert(label,json!({"conditionOnFirst":state["condition"],"sourceOnFirst":state["source"],"navOnCondition":any("navHits"),"conditionOutOfBounds":outside,"scrollY":later["origin"][1],"files":row["files"]}));
        } else {
            require(
                row["after"].is_null() && row["afterScroll"].is_null(),
                "初始已全見，不須補查",
            )?;
        }
        self.reachable += 1;
        Ok(())
    }
    pub fn summary(&self) -> V {
        json!({"unfoldedMatched":self.checks,"firstSummary":self.summary,"firstCondition":self.condition,"firstSource":self.source,"firstComplete":self.all,"scrollChecks":self.scroll,
    "firstConditionWithNavigation":self.nav,"firstConditionOutside":self.outside,"firstConditionOther":self.other,"allReachable":self.reachable,
    "pointChecks":self.samples,"scrolledRows":self.dimensions})
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn obscured_does_not_mean_folded() {
        let k = Size::new(320, 480);
        let mut parts = vec![];
        for text in [
            "病人病況",
            shift::BEDS[0].2,
            "本班病況",
            shift::CONDITIONS[0],
            "DEMO-01-P2 · 14:35",
        ] {
            parts.push(json!({"text":text,"font":16,"visibility":"visible","opacity":"1","folded":false,"fragments":[{"box":[20,60,250,82],"hits":{"self":9},"samples":9}]}));
        }
        let mut raw = json!({"caseId":"DEMO-01","role":"outgoing","detailsOpen":false,"source":"#record-DEMO-01-P2","viewport":[320,480],"dpr":k.dpr,"scale":1,"fields":parts});
        assert_eq!(assess(&raw, "DEMO-01", &k).unwrap()["complete"], true);
        raw["fields"][3]["fragments"][0]["hits"] = json!({"self":7,"nav":2});
        assert_eq!(assess(&raw, "DEMO-01", &k).unwrap()["condition"], false);
        raw["fields"][3]["folded"] = json!(true);
        assert!(assess(&raw, "DEMO-01", &k).is_err());
    }
}
