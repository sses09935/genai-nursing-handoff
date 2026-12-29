//! 僅從瀏覽器讀取量測值。比較、取樣與是否通過由 Rust 判斷。
use crate::{
    driver::{Result, Session},
    report::Report,
    sizes::Size,
};
use serde_json::{json, Value as V};

pub const PAGES: [(&str, &str, &str); 28] = [
    ("login", "登入", "/login"),
    ("overview", "總覽", "/overview"),
    ("prepare", "核對", "/case/DEMO-01"),
    ("editor", "覆核", "/case/EVAL-05"),
    ("samples", "範例", "/samples?bed=EVAL-07"),
    ("source", "來源", "/samples?bed=EVAL-07"),
    ("tasks", "待辦", "/tasks"),
    ("history", "操作紀錄", "/history"),
    ("intake", "來源選擇", "/intake?bed=EVAL-03"),
    ("intake-review", "逐句對照", "/intake?bed=EVAL-03"),
    ("intake-retry", "誤選未答問題", "/intake?bed=EVAL-03"),
    ("intake-p2", "採用 P2", "/intake?bed=EVAL-03"),
    ("intake-cited", "回查交班稿", "/intake?bed=EVAL-03"),
    ("audio", "合成語音", "/audio-lab"),
    ("audio-report", "首次辨識結果", "/audio-lab"),
    ("cohort", "十床", "/admin/kpi"),
    ("ranking", "評分", "/admin/kpi/EVAL-02"),
    ("evidence", "成效", "/admin/evidence"),
    ("trials", "試跑", "/admin/replay"),
    ("governance", "治理", "/admin/governance"),
    ("trial-source", "補測", "/admin/replay?case=EVAL-04"),
    ("fallback", "備援", "/admin/replay?case=EVAL-05"),
    ("admin-history", "後台操作紀錄", "/admin/history"),
    ("golden", "黃金測試集", "/admin/golden"),
    ("golden-case", "黃金題卡 G09", "/admin/golden?case=G09"),
    ("blind", "兩題盲測", "/admin/golden?section=blind"),
    ("peer", "互測與回測", "/admin/golden/peer"),
    (
        "peer-governance",
        "治理與出場券",
        "/admin/golden/governance",
    ),
];
pub fn new_page(key: &str) -> bool {
    matches!(
        key,
        "intake"
            | "intake-review"
            | "intake-retry"
            | "intake-p2"
            | "intake-cited"
            | "audio"
            | "audio-report"
            | "golden"
            | "golden-case"
            | "blind"
            | "peer"
            | "peer-governance"
    )
}
const READ: &str = r#"(()=>{
 const inspect=(s,f)=>Array.from(document.querySelectorAll(s)).filter(e=>e.getClientRects().length).map(e=>f(e,e.getBoundingClientRect()));
 const doc=document.documentElement;
 return {path:location.pathname,role:document.body.dataset.role,ready:document.body.dataset.ui,access:document.body.dataset.access,
  actual:[innerWidth,innerHeight],visual:[visualViewport.width,visualViewport.height],dpr:devicePixelRatio,coarse:matchMedia('(pointer:coarse)').matches,landscape:matchMedia('(orientation:landscape)').matches,
  scroll:doc.scrollWidth,heading:document.querySelector('h1')?.textContent?.trim().slice(0,48),
  nav:inspect('.main-nav a',(e,r)=>[r.left,r.right,r.width,r.height]),
  controls:inspect('.nd-stage-card button,.nd-source-card button,.source-reader button,.ke-save button,.ke-fields input,.ke-fields select,.track-fields input,.track-fields select,.v4-filters input,.v4-filters select,.nd-stages li,.np-dock summary,.nd-field textarea,.metric-label,.ac-portal input,.ac-role,.ward-shift a,.ke-roster .ke-secondary,.nd-sign-off input,.nd-hero h1,.nd-source-card h3,.nd-sign-off textarea,main button,main select,main [data-record] a,.back-link,.history-sources summary,dialog[open] button,dialog[open] select,.shift-intake,.shift-links a,.shift-brief,.shift-observation,.shift-bed-detail summary,.shift-clock dd,.shift-metrics .metric,.ia-work a,.ia-work label,.ia-work fieldset,.ia-work h2,.ia-work h3,.ia-work [data-intake-original],.ia-work [data-intake-transcript],.ia-work [data-p2-text],.ia-work [data-intake-cited],.g15 a,.g15 h1,.g15 h2,.g15 h3,.g15 p,.g15 dl,.g15 summary,.peer15 a,.peer15 fieldset,.peer15 textarea,.peer15 input,.peer15 h1,.peer15 h2,.peer15 h3,.peer15 summary,main audio,.al-lab summary,.al-lab a,.al-lab label,.al-lab h1,.al-lab h2,.al-lab h3,.al-lab .al-compare,.al-lab .al-totals,.al-lab .al-note',
  (e,r)=>[e.id||e.className||e.name||e.tagName,r.left,r.right,r.width,r.height,!!e.closest('.table-scroll,.main-nav'),e.matches('button,.nd-stages li,.nd-hero h1'),e.scrollWidth,e.clientWidth]),
  links:inspect('.case-link',(e,r)=>r.height),selects:inspect('select',(e,r)=>r.height),
  tables:inspect('table.ward-roster',e=>[e.scrollWidth,(e.closest('.table-scroll')||e.parentElement).clientWidth]),
  dialogs:inspect('dialog[open]',(e,r)=>[r.left,r.right,r.top,r.bottom]),
  source:document.querySelector('dialog[open] .source-meta')?.innerText?.includes('EVAL-07-P3') || false,
  fields:document.querySelectorAll('textarea[data-isbar-field]').length,roster:document.querySelectorAll('tr[data-case-row]').length,
  reference:!!document.querySelector('[data-panel=baseline-phi][open]')&&!!document.querySelector('[data-panel=previous-phi][open]'),
  replayVersion:document.querySelector('.ward-study > [data-snapshot=audit] > .eyebrow')?.textContent?.split(' ')[0],
  historyCount:document.querySelectorAll('#history-list li[data-record]').length,
  intake:document.querySelector('[data-intake-bed]')?.dataset.intakeBed,
  switchBeds:document.querySelectorAll('#intake-bed option').length,
  consent:document.querySelector('[data-intake-form=start] [name=consent]')?.checked,verified:document.querySelector('[data-intake-form=confirm] [name=verified]')?.checked,
  turns:document.querySelectorAll('[data-intake-turn]').length,original:document.querySelectorAll('[data-intake-original]').length,transcript:document.querySelectorAll('[data-intake-transcript]').length,
  errors:document.querySelectorAll('#turn-7 .ia-error').length,selected:document.querySelectorAll('.ia-turn input:checked').length,
  p2:document.querySelector('[data-p2-text]')?.textContent.trim(),
  cited:document.querySelector('[data-intake-cited]')?.innerText, next:document.querySelector('a[data-intake-next]')?.getAttribute('href'),
  goldenPage:document.querySelector('[data-golden-page]')?.dataset.goldenPage, goldenCase:document.querySelector('[data-golden-case]')?.dataset.goldenCase,
  goldenCards:document.querySelectorAll('[data-golden-card]').length,trialSections:document.querySelectorAll('[data-golden-trial]').length,
  blockedAnswer:document.querySelectorAll('[data-golden-reference],[data-golden-output],[data-golden-raw],[data-golden-grade]').length,
  tests:document.querySelectorAll('[data-golden-run]').length,
  peerPage:document.querySelector('[data-peer-page]')?.dataset.peerPage,
  peerReady:!!document.querySelector('#peer-edit:not([disabled])'),peerFields:document.querySelectorAll('[data-peer-field]').length,
  peerRevealed:document.querySelectorAll('[data-peer-reveal]:not([hidden])').length, 
  audioState:document.querySelector('[data-audio-lab]')?.getAttribute('data-audio-lab'),audioConsent:document.querySelector('[data-audio-show] [name=consent]')?.checked,
  audioRows:document.querySelectorAll('[data-audio-row]').length,audioPlayers:document.querySelectorAll('[data-audio-player]').length,
  audioReviewed:document.querySelectorAll('[data-audio-review]').length,audioLive:document.querySelectorAll('[data-audio-live], [data-audio-retry] [name=consent]:checked').length,
  htmlOverflow:inspect('.ia-turn h3,.ia-turn [data-intake-original],.ia-turn [data-intake-transcript],.ia-provenance,.ia-text,.al-lab .al-compare dd,.al-lab p,.al-lab h3,.g15-card,.g15-text,.g15-facts dd,.g15 h2,.peer15 h2,.peer15 .p15-field span,.p15-panel h3',(e,r)=>[e.className||e.tagName,e.clientWidth,e.scrollWidth])
 }
})()"#;
fn n(v: &V) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}
fn array(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
pub fn open_editor(s: &mut Session) -> Result<()> {
    if s.count("input[data-check=h1]")? > 0 {
        s.tap("label:has([data-check=h1])")?;
        s.tap("[data-act=generate]")?;
    }
    s.wait("textarea[data-isbar-field=I]")?;
    s.ready()?;
    s.settle(120)?;
    if s.count("textarea[data-isbar-field]")? != 5 {
        return Err("五欄草稿未就緒".into());
    }
    Ok(())
}
fn setup(s: &mut Session, key: &str, path: &str) -> Result<()> {
    if key.starts_with("intake") {
        return crate::intake::layout_prepare(s, key);
    }
    s.go(path)?;
    match key {
        k if crate::admin::extra(k) => crate::admin::prepare(s, k)?,
        "audio" => crate::audio::entry(s)?,
        "audio-report" => {
            crate::audio::reveal(s)?;
            crate::audio::state(s, false)?;
            crate::audio::effects(s)?;
            s.center("[data-audio-batch]")?;
        }
        "blind" => {
            crate::peer::blind(s)?;
        }
        "golden-case" => {
            if s.count("[data-golden-evidence] summary")? > 0 {
                s.center("[data-golden-evidence] summary")?;
                s.tap("[data-golden-evidence] summary")?;
                s.wait("[data-golden-evidence][open]")?;
                s.center("[data-golden-trial]")?;
            }
        }
        "peer" | "peer-governance" => s.wait("#peer-edit:not([disabled])")?,
        "editor" => open_editor(s)?,
        "trials" => {
            crate::replay::at_entry(s)?;
        }
        "source" => {
            s.tap(".isbar-ref")?;
            s.wait("dialog[open] .source-meta")?;
        }
        "trial-source" | "fallback" => {
            let code = if key == "trial-source" {
                "EVAL-04"
            } else {
                "EVAL-05"
            };
            crate::replay::open_and_measure(s, code)?;
            s.center("[data-panel=previous-phi] summary")?;
        }
        _ => {}
    }
    s.ready()?;
    s.settle(70)
}
fn measure(s: &mut Session, k: &Size, key: &str, tag: &str, path: &str) -> Result<V> {
    s.resize(k.width, k.height)?;
    if key == "editor" {
        s.settle(55)?;
    }
    let raw = s.evaluate(READ)?;
    let mut p: Vec<&str> = vec![];
    let mut elements = Vec::<String>::new();
    let w = k.width as f64;
    let h = k.height as f64;
    if raw["path"] != path.split('?').next().unwrap() || raw["ready"] != "ready" {
        p.push("route")
    }
    let expected = if key == "login" {
        ""
    } else if path.starts_with("/admin/") {
        "admin"
    } else {
        "outgoing"
    };
    if raw["role"] != expected || raw["access"] != if key == "login" { "login" } else { "session" }
    {
        p.push("role")
    }
    if n(&raw["scroll"]) > w + 1. || (n(&raw["actual"][0]) - w).abs() > 1. {
        p.push("viewport")
    }
    if raw["dpr"] != k.dpr
        || raw["coarse"] != true
        || (n(&raw["actual"][1]) - h).abs() > 1.
        || raw["landscape"] != (k.width > k.height)
    {
        p.push("test-surface")
    }
    for a in array(&raw["nav"]) {
        if n(&a[2]) < 38. || n(&a[3]) < 38. {
            p.push("navigation-size")
        }
        if n(&a[0]) < -1. || n(&a[1]) > w + 1. {
            p.push("navigation-x")
        }
    }
    if key != "login" && array(&raw["nav"]).is_empty() {
        p.push("navigation-missing")
    }
    for b in array(&raw["controls"]) {
        if n(&b[3]) < 1. || n(&b[4]) < 1. {
            continue;
        }
        let overflow = (n(&b[1]) < -2. || n(&b[2]) > w + 2.) && b[5] != true;
        let clipped = b[6] == true && n(&b[7]) > n(&b[8]) + 3.;
        if overflow {
            p.push("bounds")
        }
        if clipped {
            p.push("button-text")
        }
        if overflow || clipped {
            elements.push(
                b[0].as_str()
                    .unwrap_or("control")
                    .chars()
                    .take(55)
                    .collect(),
            )
        }
    }
    if array(&raw["links"]).iter().any(|v| n(v) > 52.) {
        p.push("wrapped-action")
    }
    if array(&raw["selects"]).iter().any(|v| n(v) < 42.) {
        p.push("select-height")
    }
    if array(&raw["tables"])
        .iter()
        .any(|v| n(&v[0]) > n(&v[1]) + 2.)
    {
        p.push("roster-scroll")
    }
    if array(&raw["dialogs"])
        .iter()
        .any(|v| n(&v[0]) < -1. || n(&v[1]) > w + 2. || n(&v[2]) < -1. || n(&v[3]) > h + 1.)
    {
        p.push("modal-bounds")
    }
    let extra = match key {
        k if crate::admin::extra(k) => crate::admin::measure(s, k, w)?,
        "overview" => crate::shift::overview(s)?,
        "prepare" => crate::shift::detail(s, "DEMO-01")?,
        "editor" => crate::shift::detail(s, "EVAL-05")?,
        _ => V::Null,
    };
    for f in array(&extra["problems"]) {
        if let Some(t) = f.as_str() {
            p.push(t)
        }
    }
    if key.starts_with("intake") {
        if raw["intake"] != "EVAL-03" || raw["switchBeds"] != 13 {
            p.push("intake-bed")
        }
        if key != "intake" && (raw["turns"] != 7 || raw["original"] != 7 || raw["transcript"] != 7)
        {
            p.push("intake-turn-count")
        }
        match key {
            "intake" if raw["consent"] != false => p.push("intake-consent"),
            "intake-review" if raw["selected"] != 0 || raw["verified"] != false => {
                p.push("intake-initial")
            }
            "intake-retry"
                if raw["selected"] != 7 || raw["verified"] != false || raw["errors"] != 1 =>
            {
                p.push("intake-selection")
            }
            "intake-p2"
                if raw["p2"] != crate::shift::EVAL_P2
                    || !raw["cited"].is_null()
                    || raw["next"] != "/case/EVAL-03#handoff-check" =>
            {
                p.push("p2-initial")
            }
            "intake-cited"
                if raw["p2"] != crate::shift::EVAL_P2
                    || !raw["cited"]
                        .as_str()
                        .is_some_and(|t| t.contains(crate::shift::EVAL_P2))
                    || raw["next"] != "/case/EVAL-03#handoff-editor" =>
            {
                p.push("p2-draft")
            }
            _ => {}
        }
    }
    for line in array(&raw["htmlOverflow"]) {
        if n(&line[1]) > 0. && n(&line[2]) > n(&line[1]) + 3. {
            p.push("content-clipped");
            elements.push(line[0].as_str().unwrap_or("label").to_owned());
        }
    }
    match key {
        "golden" if raw["goldenPage"] != "overview" || raw["goldenCards"] != 14 => {
            p.push("golden-overview")
        }
        "golden-case"
            if raw["goldenPage"] != "case"
                || raw["goldenCase"] != "G09"
                || raw["trialSections"] != 3
                || raw["tests"] != 1 =>
        {
            p.push("golden-details")
        }
        "blind"
            if raw["goldenPage"] != "blind" || raw["blockedAnswer"] != 0 || raw["tests"] != 2 =>
        {
            p.push("golden-blind")
        }
        "peer" | "peer-governance"
            if raw["peerPage"] != (if key == "peer" { "peer" } else { "governance" })
                || raw["peerReady"] != true
                || raw["peerFields"] == 0
                || raw["peerRevealed"] != 0 =>
        {
            p.push("peer-page")
        }
        "audio-report"
            if raw["audioState"] != "report"
                || raw["audioRows"] != 6
                || raw["audioReviewed"] != 6
                || raw["audioLive"] != 0 =>
        {
            p.push("audio-results")
        }
        "audio"
            if raw["audioState"] != "consent"
                || raw["audioRows"] != 0
                || raw["audioConsent"] != false
                || !raw["heading"]
                    .as_str()
                    .is_some_and(|t| t.contains("語音") || t.contains("辨識")) =>
        {
            p.push("audio-heading")
        }
        "source" if raw["source"] != true => p.push("source-reference"),
        "overview" if raw["roster"] != 13 => p.push("roster-count"),
        "editor" if raw["fields"] != 5 => p.push("isbar-count"),
        "trial-source" | "fallback" if raw["reference"] != true => p.push("replay-panel"),
        "trials" | "trial-source" | "fallback"
            if raw["replayVersion"] != crate::replay::PROMPTS[0] =>
        {
            p.push("replay-version")
        }
        "history" | "admin-history" if raw["heading"] != "操作紀錄" => {
            p.push("history-heading")
        }
        _ => {}
    }
    p.sort_unstable();
    p.dedup();
    elements.sort();
    elements.dedup();
    elements.truncate(8);
    Ok(
        json!({"kind":"layout","engine":s.engine,"profile":k.label,"source":k.source,"width":k.width,"height":k.height,"tag":tag,"page":key,
 "path":raw["path"],"heading":raw["heading"],"role":raw["role"],"scroll":raw["scroll"],"actual":raw["actual"],"visual":raw["visual"],"dpr":raw["dpr"],"coarse":raw["coarse"],
 "nav":array(&raw["nav"]).len(),"controls":array(&raw["controls"]).len(),"dialogs":array(&raw["dialogs"]).len(),"historyCount":raw["historyCount"],"fields":raw["fields"],"sourceConfirmed":raw["source"],"reference":raw["reference"],"roster":raw["roster"],
 "replayVersion":raw["replayVersion"],"shift":extra,"intakeBed":raw["intake"],"turns":raw["turns"],"choices":raw["selected"],"p2":raw["p2"],"goldenPage":raw["goldenPage"],
 "audioState":raw["audioState"],"audioRows":raw["audioRows"],"audioPlayers":raw["audioPlayers"],"goldenCards":raw["goldenCards"],"peerPage":raw["peerPage"],"peerFields":raw["peerFields"],"problems":p,"elements":elements}),
    )
}
fn sample(k: &Size, key: &str) -> bool {
    let p = (k.width, k.height);
    if new_page(key) || crate::admin::extra(key) {
        return matches!(
            k.label.as_str(),
            "closed-svh-P"
                | "side-svh-L"
                | "wide-svh-L"
                | "split-svh-P"
                | "mini-P"
                | "mini-L"
                | "air11-P"
                | "air11-L"
                | "18pro-P"
                | "18max-L"
        ) || matches!(
            p,
            (280, 653) | (320, 480) | (568, 320) | (768, 1024) | (1024, 768) | (1440, 900)
        );
    }
    if k.recent() {
        return matches!(
            key,
            "overview" | "source" | "editor" | "history" | "admin-history"
        );
    }
    matches!(
        p,
        (280, 653)
            | (320, 480)
            | (540, 720)
            | (700, 540)
            | (768, 1024)
            | (1024, 768)
            | (390, 844)
            | (844, 390)
            | (1194, 834)
            | (600, 600)
            | (2560, 1080)
    ) && matches!(
        key,
        "overview"
            | "editor"
            | "evidence"
            | "source"
            | "trial-source"
            | "history"
            | "admin-history"
    )
}
pub fn run(s: &mut Session, r: &mut Report, profiles: &[Size], pages: &[&str]) -> Result<()> {
    for group in [1, 3, 2] {
        let set: Vec<&Size> = profiles.iter().filter(|p| p.dpr == group).collect();
        let Some(first) = set.first() else { continue };
        s.context(first.device(), group, 390, 844)?;
        let mut front = false;
        let mut back = false;
        for (key, tag, path) in PAGES.into_iter().chain(crate::admin::PAGES) {
            if !pages.contains(&key) {
                continue;
            }
            if path.starts_with("/admin/") {
                if !back {
                    s.login(true)?;
                    back = true
                }
            } else if key != "login" && !front {
                s.login(false)?;
                front = true
            }
            s.resize(390, 844)?;
            setup(s, key, path)?;
            let mut defects = 0;
            for k in &set {
                let mut row = measure(s, k, key, tag, path)?;
                let failed = row["problems"] != json!([]);
                if failed {
                    defects += 1;
                }
                row["file"] = r.shot(
                    s,
                    k,
                    key,
                    failed && defects <= 3,
                    sample(k, key) || set.len() <= 1,
                )?;
                r.push(row)?;
            }
            if key == "source" {
                s.tap("[data-close]")?;
                s.wait_for("!document.querySelector('dialog[open]')", "關閉來源")?;
            }
            r.progress()?;
            println!(
                "{} {key} {group}x checks={} flags={defects}",
                s.engine,
                set.len()
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pages_are_unique() {
        assert_eq!(
            PAGES
                .iter()
                .map(|x| x.0)
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            PAGES.len()
        );
        assert_eq!(PAGES.iter().filter(|x| !new_page(x.0)).count(), 16);
        assert_eq!(PAGES.len() * 319 * 2, 17864);
        assert!(!PAGES.iter().any(|x| x.2.contains("/run")));
    }
}
