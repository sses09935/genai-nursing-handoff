//! 核對單一離線靜態圖冊，不啟用頁面腳本或外部連線。
use crate::{
    driver::{Result, Session},
    report::Report,
    sizes::Size,
    station::digest,
};
use serde_json::{json, Value as V};
use std::{fs, path::Path};
const VIEWS: [(u32, u32); 5] = [(1366, 840), (375, 667), (844, 390), (820, 1180), (320, 568)];
fn encode(s: &str) -> String {
    let mut t = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            t.push(char::from(b))
        } else {
            t.push_str(&format!("%{b:02X}"))
        }
    }
    t
}
fn walk(root: &Path, path: &Path, out: &mut Vec<String>) -> Result<()> {
    for entry in fs::read_dir(path)? {
        let e = entry?;
        let p = e.path();
        if e.file_type()?.is_symlink() {
            return Err("圖冊含符號連結，請先核實範圍".into());
        }
        if e.file_type()?.is_dir() {
            walk(root, &p, out)?;
            continue;
        }
        if !e.file_type()?.is_file() {
            continue;
        }
        let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
        if matches!(ext, "css" | "html" | "htm") {
            let content = fs::read_to_string(&p)?.to_ascii_lowercase();
            if content.contains("<script")
                || content.contains("<iframe")
                || content.contains("<object ")
                || content.contains("<embed")
                || content.contains("http-equiv=\"refresh\"")
                || content.contains("<base ")
            {
                return Err("圖冊僅允許靜態 HTML 與 CSS".into());
            }
            if ext != "css" {
                out.push(
                    p.strip_prefix(root)?
                        .to_str()
                        .ok_or("圖冊檔名需 UTF-8")?
                        .to_string(),
                );
            }
        }
    }
    Ok(())
}
const DOM: &str = r#"(async()=>{
 const imgs=Array.from(document.images);
 const check=await Promise.all(imgs.map(async i=>{
    i.loading='eager';
    try{await i.decode();return [i.complete,i.naturalWidth,i.naturalHeight,i.currentSrc]}catch{return [false,0,0,i.currentSrc]}
 }));
 const targets=Array.from(document.querySelectorAll('main,aside,footer,main a,main button,main summary,main figure,main img,main h1,main h2,main p,main section,main .score,aside nav a,header a,footer a')).filter(x=>x.getClientRects().length);
 return {uri:location.href,title:document.querySelector('h1')?.textContent?.trim(),size:[innerWidth,innerHeight,document.documentElement.scrollWidth],
   styles:Array.from(document.querySelectorAll('link[rel=stylesheet]'),e=>[!!e.sheet,e.href]),images:check,
   elements:targets.map(e=>{const b=e.getBoundingClientRect();return [e.tagName,e.className,b.left,b.right,b.width,b.height,e.clientWidth,e.scrollWidth]})}
})()"#;
fn file_check(s: &mut Session, r: &mut Report, base: &str, pages: &[String]) -> Result<()> {
    s.local_files(base)?;
    for (w, h) in VIEWS {
        s.resize(w, h)?;
        for (i, path) in pages.iter().enumerate() {
            let encoded = encode(path);
            s.visit_file(&encoded)?;
            let raw = s
                .evaluate(DOM)
                .map_err(|e| format!("{path} 圖檔讀取失敗 {e}"))?;
            let mut reasons = vec![];
            let mut bounds = vec![];
            if raw["uri"] != format!("{base}/{encoded}")
                || raw["title"].as_str().is_none_or(|t| t.is_empty())
            {
                reasons.push("wrong-page")
            }
            if raw["size"][0] != w
                || raw["size"][1] != h
                || raw["size"][2].as_f64().is_none_or(|x| x > w as f64 + 1.)
            {
                reasons.push("overscroll")
            }
            let styles = raw["styles"].as_array().ok_or("無法取得樣式表")?;
            let allowed = |uri: &V| {
                uri.as_str().is_some_and(|x| {
                    x.starts_with(&format!("{base}/")) || x.starts_with("data:image/")
                })
            };
            if styles.iter().any(|a| a[0] != true || !allowed(&a[1])) {
                reasons.push("stylesheet")
            }
            let imgs = raw["images"].as_array().ok_or("無法取得影像")?;
            for a in imgs {
                if a[0] != true || a[1] == 0 || a[2] == 0 || !allowed(&a[3]) {
                    reasons.push("image-decode");
                }
            }
            let els = raw["elements"].as_array().ok_or("無法取得可見控制項")?;
            let mut actions = 0;
            for a in els {
                if a[4].as_f64().is_none_or(|x| x < 1.) || a[5].as_f64().is_none_or(|x| x < 1.) {
                    continue;
                }
                let button = matches!(a[0].as_str(), Some("BUTTON" | "A" | "SUMMARY"));
                actions += usize::from(button);
                let clipped = button
                    && a[6]
                        .as_f64()
                        .is_some_and(|x| x > 0. && x + 3. < a[7].as_f64().unwrap_or(0.));
                if a[2].as_f64().is_none_or(|x| x < -1.)
                    || a[3].as_f64().is_none_or(|x| x > w as f64 + 1.)
                    || clipped
                {
                    bounds.push(a);
                }
            }
            if !bounds.is_empty() {
                reasons.push("element-bounds")
            }
            if actions == 0 || els.is_empty() {
                reasons.push("no-controls")
            }
            reasons.sort_unstable();
            reasons.dedup();
            bounds.truncate(6);
            let mut sz = Size::new(w, h);
            sz.label = format!("{w}x{h}-page-{:03}", i + 1);
            let file = r.shot(
                s,
                &sz,
                "gallery",
                !reasons.is_empty(),
                i <= 1
                    || matches!(
                        path.as_str(),
                        "61/index.html" | "63/index.html" | "64/index.html" | "method.html"
                    ),
            )?;
            r.push(json!({"kind":"gallery","engine":s.engine,"width":w,"height":h,"page":path,"title":raw["title"],"styles":styles.len(),"images":imgs.len(),"visible":els.len(),"actions":actions,"size":raw["size"],"bounds":bounds,"problems":reasons,"file":file}))?;
        }
        r.progress()?;
        println!("{} {w}x{h} {} pages", s.engine, pages.len())
    }
    Ok(())
}
pub fn run(root: &Path, out: &Path, engines: &[&str], shots: &str) -> Result<()> {
    let root = root.canonicalize()?;
    if !root.join("index.html").is_file() {
        return Err("找不到圖冊首頁".into());
    }
    let mut pages = vec![];
    walk(&root, &root, &mut pages)?;
    pages.sort_by_key(|n| (n != "index.html", n.clone()));
    let base = format!("file://{}", encode(root.to_str().ok_or("非 UTF-8 資料夾")?));
    let mut r = Report::new(
        out,
        shots,
        json!({"mode":"gallery","viewports":VIEWS,"engines":engines,"pages":pages.len(),"indexSha256":digest(&root.join("index.html"))?,"scope":"file-root-only","pageScripts":false,"shots":shots}),
    )?;
    r.expected = pages.len() * engines.len() * VIEWS.len();
    r.progress()?;
    let result = (|| -> Result<()> {
        for engine in engines {
            let mut s = Session::launch(engine, 19857)?;
            let result = file_check(&mut s, &mut r, &base, &pages);
            let trace = s.close();
            if let Ok(ref v) = trace {
                r.trace(v.clone())
            }
            result?;
            trace?;
        }
        Ok(())
    })();
    if let Err(e) = &result {
        eprintln!("{e}")
    }
    r.finish(result.err().map(|e| e.to_string()))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safe_paths() {
        assert_eq!(encode("a b/套#x?.html"), "a%20b/%E5%A5%97%23x%3F.html")
    }
}
