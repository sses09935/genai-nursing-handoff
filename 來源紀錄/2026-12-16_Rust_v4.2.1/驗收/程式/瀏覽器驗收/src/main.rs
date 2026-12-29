mod admin;
mod audio;
mod driver;
mod fallback;
mod focus;
mod gallery;
mod handoff;
mod intake;
mod layout;
mod live;
mod patient_text;
mod peer;
mod replay;
mod report;
mod shift;
mod sizes;
mod station;
mod verify;
mod workflow;

use driver::{Result, Session};
use report::Report;
use serde_json::json;
use sizes::Size;
use station::{assets, Station};
use std::{env, path::PathBuf};

const HELP:&str="handoff-webcheck --site <測試站副本> --out <新資料夾> [--port 19857] [--engine both|webkit|chrome] [--mode layout|focus|all|workflow|handoff|intake|peer|audio|patient-text] [--sizes all|recent|duo|382x580,951x585] [--pages all|legacy|new|extras|history,admin-history] [--shots sample|all|failed|none] [--device both|phone|pad|landscape|four|narrow] [--part all|draft|history|admin]。--mode gallery --gallery <靜態圖冊目錄> --out <新資料夾> 測離線圖冊。--fixtures <站台目錄> 核對案例基準。--probe <站台目錄> 比對靜態資產完整性。另有 governance-demo 合成進度示例及需分別明確同意的 live3、fallback1 模式，詳見 README。--verify <結果目錄> 交叉檢查結果與圖檔。--list 單獨列出可測尺寸。";
fn run_browser(
    s: &mut Session,
    r: &mut Report,
    mode: &str,
    profiles: &[Size],
    focuses: &[Size],
    pages: &[&str],
) -> Result<()> {
    if matches!(mode, "layout" | "all") {
        layout::run(s, r, profiles, pages)?;
    }
    if matches!(mode, "focus" | "all") {
        focus::run(s, r, focuses)?;
    }
    Ok(())
}
fn main() -> Result<()> {
    let mut a = env::args().skip(1);
    let mut site = PathBuf::new();
    let mut out = PathBuf::new();
    let mut mode = String::from("layout");
    let mut engine = String::from("both");
    let mut choice = String::from("all");
    let mut pages = String::from("all");
    let mut shots = String::from("sample");
    let mut port = 19857u16;
    let mut device = String::from("both");
    let mut part = String::from("all");
    let mut gallery_root = PathBuf::new();
    let mut approval = String::new();
    while let Some(k) = a.next() {
        if k == "--fixtures" {
            let root = PathBuf::from(a.next().ok_or("--fixtures 需指定資料目錄")?);
            println!(
                "{}",
                serde_json::to_string_pretty(&shift::cross_check(&root)?)?
            );
            return Ok(());
        }
        if k == "--verify" {
            let p = PathBuf::from(a.next().ok_or("--verify 需指定驗收結果目錄")?);
            println!("{}", serde_json::to_string_pretty(&verify::run(&p)?)?);
            return Ok(());
        }
        if k == "--probe" {
            let p = PathBuf::from(a.next().ok_or("--probe 需指定站台位置")?);
            let mut svc = Station::start(&p, 19858)?;
            let probe = svc.probe(&p)?;
            println!("{}", serde_json::to_string_pretty(&probe)?);
            if probe["checks"].as_array().is_none_or(|cases| {
                cases.len() != 6
                    || cases.iter().any(|row| {
                        row["identical"] != true
                            || row["header"] != row["expected"]
                            || row["status"] != "HTTP/1.1 200 OK"
                    })
            }) {
                return Err("站台傳輸與來源檔不一致".into());
            }
            return Ok(());
        }
        if k == "--list" {
            for p in sizes::matrix() {
                println!("{}\t{}\t{}\t{}", p.dimensions(), p.label, p.dpr, p.source)
            }
            return Ok(());
        }
        if k == "--help" || k == "-h" {
            println!("{HELP}");
            return Ok(());
        }
        let v = a.next().ok_or(HELP)?;
        if k == "--gallery" {
            gallery_root = PathBuf::from(v);
            continue;
        }
        match k.as_str() {
            "--site" => site = v.into(),
            "--out" => out = v.into(),
            "--mode" => mode = v,
            "--engine" => engine = v,
            "--sizes" => choice = v,
            "--pages" => pages = v,
            "--shots" => shots = v,
            "--port" => port = v.parse()?,
            "--device" => device = v,
            "--part" => part = v,
            "--allow-live" => approval = v,
            _ => return Err(HELP.into()),
        }
    }
    if (site.as_os_str().is_empty() && mode != "gallery")
        || out.as_os_str().is_empty()
        || !matches!(
            mode.as_str(),
            "layout"
                | "focus"
                | "all"
                | "workflow"
                | "gallery"
                | "handoff"
                | "intake"
                | "peer"
                | "patient-text"
                | "audio"
                | "live3"
                | "fallback1"
                | "governance-demo"
        )
        || !matches!(shots.as_str(), "sample" | "all" | "failed" | "none")
        || !matches!(part.as_str(), "all" | "draft" | "history" | "admin")
    {
        return Err(HELP.into());
    }
    let engines = match engine.as_str() {
        "both" => vec!["webkit", "chrome"],
        "chrome" | "webkit" => vec![engine.as_str()],
        _ => return Err(HELP.into()),
    };
    if matches!(mode.as_str(), "live3" | "fallback1") {
        if choice != "all"
            || part != "all"
            || pages != "all"
            || device != "both"
            || shots != "sample"
        {
            return Err("單次專用驗收固定以單一情境進行，請勿指定其他試跑參數".into());
        }
        if mode == "fallback1" {
            return fallback::run(&site, &out, port, &engines, &approval);
        }
        return live::run(&site, &out, port, &engines, &approval);
    }
    if !approval.is_empty() {
        return Err("其他測試模式不得附加模型實測參數".into());
    }
    if mode == "governance-demo" {
        return peer::demo::export(&site, &out, port);
    }
    if mode == "patient-text" {
        return patient_text::run(&site, &out, port, &engines, &choice, &shots);
    }
    if mode == "gallery" {
        if gallery_root.as_os_str().is_empty() {
            return Err("請用 --gallery 指定離線圖冊".into());
        }
        return gallery::run(&gallery_root, &out, &engines, &shots);
    }
    if mode == "handoff" {
        return handoff::run(&site, &out, port, &engines, &choice, &shots);
    }
    if mode == "intake" {
        return intake::run(&site, &out, port, &engines, &device, &shots);
    }
    if mode == "peer" {
        return peer::run(&site, &out, port, &engines, &device, &shots);
    }
    if mode == "audio" {
        return audio::run(&site, &out, port, &engines, &device, &shots);
    }
    if mode == "workflow" {
        let devices = workflow::devices(&device)?;
        let hashes = assets(&site)?;
        let mut report = Report::new(
            &out,
            &shots,
            json!({"mode":mode,"device":device,"part":part,"engines":engines,"hashes":hashes,"shots":shots,"visibilityAudit":1}),
        )?;
        report.expected = engines.len() * devices.len();
        report.progress()?;
        let result = (|| -> Result<()> {
            for e in &engines {
                for profile in &devices {
                    let mut station = Station::start(&site, port)?;
                    report.version(&station.version)?;
                    let mut s = Session::launch(e, port)?;
                    workflow::Scenario {
                        s: &mut s,
                        r: &mut report,
                        k: profile,
                        station: &mut station,
                        stage: String::new(),
                        steps: vec![],
                        shots: vec![],
                    }
                    .run(&part)?;
                    report.trace(s.close()?);
                    station.verify()?;
                }
            }
            if assets(&site)? != hashes {
                return Err("測試期間站台檔案已變更".into());
            }
            Ok(())
        })();
        if let Err(ref e) = result {
            eprintln!("{e}")
        }
        return report.finish(result.err().map(|x| x.to_string()));
    }
    let routes = layout::PAGES
        .iter()
        .chain(admin::PAGES.iter())
        .map(|x| x.0)
        .filter(|n| match pages.as_str() {
            "all" => !admin::extra(n),
            "legacy" => !layout::new_page(n) && !admin::extra(n),
            "new" => layout::new_page(n),
            "extras" => admin::extra(n),
            _ => pages.split(',').any(|p| p == *n),
        })
        .collect::<Vec<_>>();
    if routes.is_empty()
        || !matches!(pages.as_str(), "all" | "legacy" | "new" | "extras")
            && routes.len() != pages.split(',').count()
    {
        return Err("頁面名稱錯誤或重複".into());
    }
    let matches = |p: &Size| match choice.as_str() {
        "all" => true,
        "recent" => p.recent(),
        "duo" => p.duo(),
        _ => choice
            .split(',')
            .any(|x| x == p.dimensions() || x == p.label),
    };
    let mut profiles = sizes::matrix()
        .into_iter()
        .filter(&matches)
        .collect::<Vec<_>>();
    // 額外核對使用者指名的反向寬高，與原有 319 組分開統計。
    if mode == "layout" && !matches!(choice.as_str(), "all" | "recent" | "duo") {
        for k in choice.split(',') {
            if profiles.iter().any(|p| p.dimensions() == k || p.label == k) {
                continue;
            }
            let Some((a, b)) = k.split_once('x') else {
                continue;
            };
            let (w, h) = (a.parse::<u32>()?, b.parse::<u32>()?);
            if let Some(matched) = sizes::matrix()
                .into_iter()
                .find(|s| s.width == h && s.height == w)
            {
                profiles.push(Size {
                    dpr: matched.dpr,
                    source: "transpose-only",
                    ..Size::new(w, h)
                })
            }
        }
    }
    let mut focuses = sizes::focus_sizes()
        .into_iter()
        .filter(matches)
        .collect::<Vec<_>>();
    if mode == "focus" && !matches!(choice.as_str(), "all" | "recent" | "duo") {
        for p in &profiles {
            if !focuses
                .iter()
                .any(|q| (q.width, q.height) == (p.width, p.height))
            {
                focuses.push(Size {
                    dpr: 3,
                    source: "focus-additional",
                    ..p.clone()
                });
            }
        }
    }
    if mode == "focus" && focuses.is_empty() || mode != "focus" && profiles.is_empty() {
        return Err("未選取合適測試尺寸".into());
    }
    if !matches!(choice.as_str(), "all" | "recent" | "duo")
        && choice.split(',').count()
            != if mode == "focus" {
                focuses.len()
            } else {
                profiles.len()
            }
    {
        return Err("指定的寬高不在驗收表或重複".into());
    }
    let count = engines.len()
        * (if mode == "focus" {
            0
        } else {
            routes.len() * profiles.len()
        } + if mode == "layout" { 0 } else { focuses.len() });
    let assets_before = assets(&site)?;
    let fixture_check = shift::cross_check(&site)?;
    let mut r = Report::new(
        &out,
        &shots,
        json!({"mode":mode,"engines":engines,"sizes":choice,"widthHeightCount":profiles.len(),"focusProfileCount":focuses.len(),"pages":routes,"shots":shots,"hashes":assets_before,"source":fixture_check}),
    )?;
    r.expected = count;
    r.progress()?;
    let test = (|| -> Result<()> {
        // 表單會變更 EVAL-03。每種倍率使用不同的合成工作站，讓首次同意
        // 與未回覆提問的測試不會讀到上一次的核對或起草進度。
        for name in engines {
            let mut batches = Vec::new();
            if matches!(mode.as_str(), "layout" | "all") {
                for dpr in [1, 3, 2] {
                    let group = profiles
                        .iter()
                        .filter(|x| x.dpr == dpr)
                        .cloned()
                        .collect::<Vec<_>>();
                    if !group.is_empty() {
                        batches.push(("layout", group));
                    }
                }
            }
            if matches!(mode.as_str(), "focus" | "all") && !focuses.is_empty() {
                batches.push(("focus", focuses.clone()));
            }
            for (kind, group) in batches {
                let mut station = Station::start(&site, port)?;
                r.version(&station.version)?;
                let mut session = Session::launch(name, port)?;
                println!(
                    "{} {} · 版本 {} · {kind} {} 組",
                    name,
                    session.version,
                    station.version,
                    group.len()
                );
                let result = run_browser(&mut session, &mut r, kind, &group, &group, &routes);
                let log = session.close();
                if let Ok(stats) = &log {
                    r.trace(stats.clone())
                }
                result?;
                log?;
                station.verify()?;
            }
        }
        if assets(&site)? != assets_before || shift::cross_check(&site)? != fixture_check {
            return Err("測試期間站台檔案已變更".into());
        }
        Ok(())
    })();
    if let Err(ref e) = test {
        eprintln!("{e}")
    }
    r.finish(test.err().map(|e| e.to_string()))
}
