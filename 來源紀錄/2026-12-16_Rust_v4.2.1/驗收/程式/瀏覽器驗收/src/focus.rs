//! 實際觸控與捲動。螢幕鍵盤與瀏覽器列實際位置留給 Apple 原生測試。
use crate::{
    driver::{Result, Session},
    layout::open_editor,
    report::Report,
    sizes::Size,
};
use serde_json::{json, Value as V};
pub fn locate(s: &mut Session, sel: &str) -> Result<V> {
    let raw=s.evaluate(&format!(r#"(()=>{{
   let e=document.querySelector({});if(!e)return null;
   let rect=e.getBoundingClientRect(),cx=rect.x+rect.width/2,cy=rect.y+rect.height/2;
   let hit=document.elementFromPoint(cx,cy);
   return {{rect:[rect.x,rect.y,rect.width,rect.height].map(Math.round),bounds:[rect.left,rect.top,rect.right,rect.bottom],viewport:[innerWidth,innerHeight],
      hit:!!hit&&e.contains(hit),blocker:hit&&!e.contains(hit)?hit.tagName+'.'+String(hit.className).slice(0,38):'',
      points:[rect.top+4,rect.bottom-4].map(y=>e.contains(document.elementFromPoint(cx,y))),
      focused:document.activeElement===e}}
 }})()"#,json!(sel)))?;
    if raw.is_null() {
        return Err(format!("無法定位 {sel}").into());
    }
    let n = |i: usize| raw["bounds"][i].as_f64().unwrap_or(f64::NAN);
    let inside = n(0) >= -1.
        && n(1) >= -1.
        && n(2) <= raw["viewport"][0].as_f64().unwrap_or(0.) + 1.
        && n(3) <= raw["viewport"][1].as_f64().unwrap_or(0.) + 1.;
    let mut state = raw;
    state["fullyInside"] = json!(inside);
    state["unobstructed"] = json!(state["points"] == json!([true, true]));
    Ok(state)
}
pub fn run(s: &mut Session, r: &mut Report, sizes: &[Size]) -> Result<()> {
    s.context("iPhone 13", 3, 382, 580)?;
    s.login(false)?;
    s.go("/case/EVAL-03")?;
    open_editor(s)?;
    for k in sizes {
        let mut defects = vec![];
        s.resize(k.width, k.height)?;
        s.go("/case/EVAL-04")?;
        s.wait("[data-check=h1]")?;
        s.settle(115)?;
        let initial = locate(s, ".nd-stages li:last-child")?;
        s.center(".nd-stages")?;
        let mut stages = vec![];
        for i in 1..=4 {
            let state = locate(s, &format!(".nd-stages li:nth-child({i})"))?;
            if state["hit"] != true || state["fullyInside"] != true || state["unobstructed"] != true
            {
                defects.push(format!("stage-{i}"))
            }
            stages.push(state)
        }
        let capture = matches!(
            k.label.as_str(),
            "closed-svh-P" | "side-svh-L" | "split-svh-P" | "compact-P" | "compact-L"
        );
        let steps = r.shot(s, k, "steps", !defects.is_empty(), capture)?;
        s.center("label:has([data-check=h1])")?;
        let start = locate(s, "label:has([data-check=h1])")?;
        if start["hit"] != true {
            defects.push("h1-center".into())
        }
        s.go("/case/EVAL-03")?;
        s.wait("textarea[data-isbar-field=I]")?;
        s.settle(115)?;
        let mut fields = vec![];
        let mut shot = V::Null;
        for id in ["I", "S", "B", "A", "R"] {
            let sel = format!("textarea[data-isbar-field={id}]");
            s.center(&sel)?;
            let before = locate(s, &sel)?;
            if before["hit"] != true {
                defects.push(format!("{id}-before"));
            }
            s.tap(&sel)?;
            s.settle(95)?;
            let after = locate(s, &sel)?;
            let nav=s.evaluate("(()=>{const m=getComputedStyle(document.querySelector('.main-nav'));return [m.visibility,m.position]})()")?;
            if after["focused"] != true
                || after["hit"] != true
                || nav[1] == "fixed" && k.width <= 500 && nav[0] != "hidden"
            {
                defects.push(format!("{id}-focused"))
            }
            fields.push(json!({"id":id,"nav":nav,"before":before,"after":after}));
            if id == "R" {
                shot = r.shot(s, k, "focus", !defects.is_empty(), capture)?;
            }
            s.evaluate("(document.activeElement.blur(), true)")?;
            s.settle(90)?;
        }
        r.push(json!({"kind":"focus","engine":s.engine,"width":k.width,"height":k.height,"profile":k.label,"steps":stages,"initialLast":initial,"start":start,"fields":fields,"problems":defects,"files":[steps,shot]}))?;
        r.progress()?;
        println!("{} focus {} flags={:?}", s.engine, k.label, defects)
    }
    Ok(())
}
