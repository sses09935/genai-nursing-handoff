//! 合成案例的角色交接與裝置寬高變動。每個尺寸分別使用空白工作站。
use crate::{
    driver::{Result, Session},
    layout::open_editor,
    report::Report,
    sizes::{matrix, Size},
    station::{assets, Station},
};
use serde_json::{json, Value as V};
use std::path::Path;

const STARTS: [&str; 17] = [
    "17e-P",
    "17e-L",
    "18pro-P",
    "18pro-L",
    "18max-P",
    "18max-L",
    "air11-P",
    "air11-L",
    "air13-P",
    "air13-L",
    "mini-P",
    "mini-L",
    "closed-svh-P",
    "side-svh-L",
    "open-svh-P",
    "wide-svh-L",
    "split-svh-P",
];
const TRACK: &str = r#"(()=>{const q=document.querySelector('dialog[open]')?.getBoundingClientRect();
return {width:innerWidth,height:innerHeight,scroll:document.documentElement.scrollWidth,documentTime:performance.timeOrigin,
modal:q?[q.left,q.top,q.right,q.bottom]:null,touch:navigator.maxTouchPoints,touchEvents:Number(sessionStorage.getItem('qaTouches')||0),coarse:matchMedia('(pointer:coarse)').matches,landscape:matchMedia('(orientation:landscape)').matches,path:location.pathname}})()"#;
fn verify(ok: bool, why: &str) -> Result<()> {
    if !ok {
        return Err(format!("交接驗收不符：{why}").into());
    }
    Ok(())
}
fn surface(v: &V, k: &Size) -> Result<()> {
    verify(
        v["width"] == k.width
            && v["height"] == k.height
            && v["scroll"]
                .as_u64()
                .is_some_and(|a| a <= k.width as u64 + 1)
            && v["coarse"] == true
            && v["touchEvents"].as_u64().is_some_and(|n| n > 0)
            && v["landscape"] == (k.width > k.height),
        "視窗或觸控事件",
    )?;
    if let Some(m) = v["modal"].as_array() {
        let n = |i: usize| m[i].as_f64().unwrap_or(f64::NAN);
        verify(
            n(0) >= -1.
                && n(1) >= -1.
                && n(2) <= k.width as f64 + 1.
                && n(3) <= k.height as f64 + 1.,
            "來源對話框越界",
        )?;
    }
    Ok(())
}
fn get(key: &str) -> Result<Size> {
    matrix()
        .into_iter()
        .find(|p| p.label == key)
        .ok_or_else(|| format!("無此尺寸 {key}").into())
}
fn opposite(k: &Size) -> Result<Size> {
    if k.duo() {
        let target = match k.label.split('-').next().unwrap_or("") {
            "closed" => "side-svh-L",
            "side" => "closed-svh-P",
            "wide" => "open-svh-P",
            "split" | "open" => "wide-svh-L",
            _ => return Err("無旋轉配對".into()),
        };
        get(target)
    } else {
        matrix()
            .into_iter()
            .find(|p| p.width == k.height && p.height == k.width)
            .ok_or_else(|| "無旋轉尺寸".into())
    }
}
fn text(s: &mut Session, sel: &str) -> Result<String> {
    Ok(s.evaluate(&format!(
        "document.querySelector({})?.innerText",
        json!(sel)
    ))?
    .as_str()
    .ok_or("缺少網頁文字")?
    .to_owned())
}
fn value(s: &mut Session, sel: &str) -> Result<String> {
    Ok(
        s.evaluate(&format!("document.querySelector({})?.value", json!(sel)))?
            .as_str()
            .ok_or("缺少欄位")?
            .to_owned(),
    )
}
fn nav(s: &mut Session, btn: &str, next: &str) -> Result<()> {
    s.tap(btn)?;
    s.wait(next)?;
    s.ready()?;
    s.settle(90)
}
fn login_next(s: &mut Session, next: &str) -> Result<()> {
    nav(s, ".nd-next-role button", "[data-role-login]")?;
    s.tap("[data-fill-demo]")?;
    nav(s, "form[data-role-login] button", next)
}
fn check(s: &mut Session, key: &str) -> Result<()> {
    let sel = format!("input[data-check={key}]");
    if s.count(&format!("{sel}:checked"))? == 0 {
        s.tap(&format!("label:has({sel})"))?;
    }
    s.wait(&format!("{sel}:checked"))?;
    if key == "read" {
        s.wait("[data-act=accept]:enabled")?;
    } else {
        s.wait(&format!("{sel}:checked:enabled"))?;
    }
    Ok(())
}
fn sign(s: &mut Session, act: &str) -> Result<()> {
    let code = text(s, "#nd-sign-hint b")?;
    s.fill("[name=staffId]", &code)?;
    nav(s, &format!("[data-act={act}]"), ".nd-next-role")
}
fn cite(s: &mut Session, sel: &str) -> Result<()> {
    let link = s.evaluate(&format!(
        "document.querySelector({})?.getAttribute('data-cite-id')",
        json!(sel)
    ))?;
    let id = link
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or("無引用編號")?;
    s.tap(sel)?;
    s.wait("dialog[open].source-reader")?;
    s.settle(100)?;
    verify(text(s, ".source-meta")?.contains(id), "引用編號不符")
}
fn close(s: &mut Session) -> Result<()> {
    s.tap("[data-close]")?;
    s.wait_for("!document.querySelector('dialog[open]')", "已返回輸入稿")?;
    s.settle(125)
}
struct Flow<'a> {
    s: &'a mut Session,
    k: &'a Size,
    id: String,
    r: &'a mut Report,
    steps: Vec<String>,
    replay: Vec<V>,
    captures: Vec<V>,
    changes: Vec<V>,
    reload_control: V,
}
impl Flow<'_> {
    fn step(&mut self, name: &str) -> Result<()> {
        self.steps.push(name.to_owned());
        self.r.progress_event(
            json!({"engine":self.s.engine,"profile":self.k.label,"case":self.id,"step":name}),
        )
    }
    fn shot(&mut self, name: &str) -> Result<()> {
        self.s.settle(135)?;
        let mut state = self.s.evaluate(TRACK)?;
        surface(&state, self.k)?;
        state["title"] = json!(name);
        state["file"] = self.r.shot(self.s, self.k, name, false, true)?;
        self.captures.push(state);
        Ok(())
    }
    fn change(&mut self, key: &str, phase: &str, sel: &str, expected: &str) -> Result<()> {
        let target = get(key)?;
        let before = self.s.document_identity()?;
        verify(before["sameObject"] == true, "連續切換中途文件已改變")?;
        let read = |s: &mut Session| {
            if phase == "source" {
                text(s, sel)
            } else {
                value(s, sel)
            }
        };
        let before_value = read(self.s)?;
        verify(before_value == expected, "切換前欄位未載入預期內容")?;
        self.s.resize(target.width, target.height)?;
        self.s.settle(76)?;
        let mut m = self.s.evaluate(TRACK)?;
        surface(&m, &target)?;
        let now = self.s.document_identity()?;
        let same_url = before["href"] == now["href"];
        let same_doc = now["sameObject"] == true;
        verify(
            same_url && same_doc,
            &format!(
                "切換到 {key} 時同一文件={same_doc}, 同一網址={same_url}, timeOrigin {} → {}",
                before["timeOrigin"], now["timeOrigin"]
            ),
        )?;
        if phase == "source" {
            verify(!m["modal"].is_null(), "來源關閉")?;
        }
        let observed = read(self.s)?;
        verify(
            observed == before_value && observed == expected,
            "尺寸切換前後文字不一致",
        )?;
        m["where"] = json!(phase);
        m["target"] = json!(key);
        m["retained"] = json!(true);
        m["sameDocument"] = json!(same_doc);
        m["sameUrl"] = json!(same_url);
        m["originBefore"] = before["timeOrigin"].clone();
        m["originAfter"] = now["timeOrigin"].clone();
        self.changes.push(m);
        Ok(())
    }

    fn test(&mut self) -> Result<()> {
        self.s
            .context(self.k.device(), self.k.dpr, self.k.width, self.k.height)?;
        self.s.observe_touches()?;
        let turn = opposite(self.k)?;
        let id = self.id.as_str().to_owned();
        self.s.login(false)?;
        self.shot("roster")?;
        self.s.fill("#case-search", &id)?;
        self.s.choose("#roster-cohort", "evaluation")?;
        verify(
            self.s.count("[data-case-row]:visible")? == 1,
            "應剩篩選的一床",
        )?;
        self.step("search+cohort")?;
        nav(self.s, ".case-link:visible", "[data-check=h1]")?;
        self.shot("source-check")?;
        nav(self.s, ".back-link", "#case-search")?;
        verify(value(self.s, "#case-search")? == id, "返回後應保留床位搜尋")?;
        self.step("filter+return")?;
        nav(self.s, ".case-link:visible", "[data-check=h1]")?;
        open_editor(self.s)?;
        self.step("native-ISBAR")?;
        cite(self.s, ".isbar-field:has([data-isbar-field=R]) .isbar-ref")?;
        self.shot("citation")?;
        self.s.pin_document()?;
        if self.k.duo() {
            let sel = "dialog[open] .source-meta";
            let c = text(self.s, sel)?;
            for t in [
                turn.label.as_str(),
                "split-svh-P",
                "wide-lvh-L",
                "closed-svh-P",
                self.k.label.as_str(),
            ] {
                self.change(t, "source", sel, &c)?;
            }
        }
        close(self.s)?;
        verify(
            self.s.count("[data-isbar-field=R]:focus")? == 1,
            "原欄應取回焦點",
        )?;
        self.step("citation+return")?;
        let area = "textarea[data-isbar-field=R]";
        let original = value(self.s, area)?;
        let revised = format!("{original}\n已核對本班交辦。");
        self.s.fill(area, &revised)?;
        self.change(&turn.label, "input", area, &revised)?;
        self.s.wait_for(
            "document.querySelector('.nd-feedback').innerText.includes('已儲存')",
            "已儲存改稿",
        )?;
        if self.k.duo() {
            for t in [
                "closed-svh-P",
                "closed-lvh-P",
                "side-svh-L",
                "side-lvh-L",
                "wide-svh-L",
                "wide-lvh-L",
                "open-svh-P",
                "open-lvh-P",
                "split-svh-P",
                "split-lvh-P",
                "closed-svh-P",
            ] {
                self.change(t, "edit", area, &revised)?;
            }
        }
        self.change(&self.k.label, "back", area, &revised)?;
        let previous = self.s.document_identity()?;
        verify(previous["sameObject"] == true, "重載前必須仍為原交班文件")?;
        self.s.reload()?;
        self.s.wait(area)?;
        let next = self.s.document_identity()?;
        self.reload_control = json!({"sameDocument":next["sameObject"],"sameUrl":previous["href"]==next["href"],
            "originBefore":previous["timeOrigin"],"originAfter":next["timeOrigin"],"revisionRetained":value(self.s,area)?==revised});
        verify(
            self.reload_control["sameDocument"] == false && self.reload_control["sameUrl"] == true,
            "同址重載時須辨識為新文件",
        )?;
        verify(
            self.reload_control["revisionRetained"] == true,
            "重載後草稿改動保留",
        )?;
        self.step("edit-save-rotate-back")?;
        self.s.center("[data-isbar-field=S]")?;
        self.shot("review")?;
        for key in ["medication", "allergy", "pending", "followup"] {
            check(self.s, key)?;
        }
        sign(self.s, "approve")?;
        self.step("check+publish")?;
        login_next(self.s, "[data-check=read]")?;
        cite(self.s, ".nd-stage-card [data-cite-id]")?;
        close(self.s)?;
        self.step("recipient citation")?;
        check(self.s, "read")?;
        sign(self.s, "accept")?;
        self.shot("accepted")?;
        self.step("accept")?;
        login_next(self.s, "[name=due]")?;
        self.s.choose("[name=key]", "waiting")?;
        self.s.fill("[name=due]", "19:40")?;
        let sel = "form:has([name=due]) textarea";
        let note = "已查詢，仍在等待，請依紀錄追蹤。";
        self.s.fill(sel, note)?;
        if self.k.duo() {
            self.s.pin_document()?;
            for t in ["wide-svh-L", "split-svh-P", "closed-svh-P", &self.k.label] {
                self.change(t, "follow-up", sel, note)?;
            }
            verify(value(self.s, "[name=due]")? == "19:40", "未送出的時間改變")?;
        }
        nav(self.s, "form:has([name=due]) button", ".trace-list")?;
        self.shot("follow")?;
        self.step("record follow-up")?;
        self.s.login(true)?;
        nav(self.s, "a[data-nav=kpi]", ".ke-workspace")?;
        self.s.go(&format!(
            "/admin/kpi/{id}?batch=Touch&scope=template&attempt=1"
        ))?;
        self.s.tap("[data-panel=local-runs] summary")?;
        self.s.tap("[data-run]")?;
        self.s.fill("[name=evaluator]", "介面演練")?;
        nav(self.s, "button.ke-primary", ".ke-form")?;
        self.s.wait(".ke-feedback:has-text('已儲存')")?;
        verify(
            value(self.s, "[name=evaluator]")? == "介面演練",
            "評估署名回讀",
        )?;
        self.shot("kpi")?;
        self.step("KPI edit+save+readback")?;
        self.s.go("/admin/replay?case=EVAL-04")?;
        self.shot("replay")?;
        let article = text(self.s, "main")?;
        verify(
            article.contains("本版 PHI-QUOTE-1.3")
                && article.contains("前版 PHI-TW-1.1")
                && article.contains("早期對照 PHI-TW-1.0")
                && article.contains("Microsoft Phi-4-mini-instruct"),
            "三個試跑模型版本及順序",
        )?;
        let mut allergy = crate::replay::open_and_measure(self.s, "EVAL-04")?;
        self.step("replay")?;
        let mut citations = vec![];
        for (pane, version) in crate::replay::PANELS.iter().zip(crate::replay::PROMPTS) {
            let button = format!("{pane} .isbar-ref[data-cite-id=EVAL-04-S2]");
            self.s.center(&button)?;
            cite(self.s, &button)?;
            verify(
                text(self.s, "dialog.source-reader[open]")?.contains("盤尼西林過敏"),
                "回查來源應保留盤尼西林過敏",
            )?;
            close(self.s)?;
            citations.push(json!({"version":version,"source":"EVAL-04-S2","allergyVisible":true}));
        }
        allergy["citationChecks"] = json!(citations);
        self.replay.push(allergy);
        self.step("Phi+source")?;
        self.s.go("/admin/replay?case=EVAL-05")?;
        self.replay
            .push(crate::replay::open_and_measure(self.s, "EVAL-05")?);
        self.step("Phi+fallback")?;
        self.s.go("/admin/evidence")?;
        for (name, v) in [
            ("volume", "120"),
            ("wage", "450"),
            ("saved", "4"),
            ("fixed", "30000"),
        ] {
            self.s.fill(&format!("input[name={name}]"), v)?;
        }
        verify(text(self.s, "#cost-result")?.contains("13200"), "成本試算")?;
        self.step("costs")?;
        verify(
            self.steps.len() == 14
                && self.captures.len() == 8
                && self.changes.len() == if self.k.duo() { 22 } else { 2 },
            "步驟、截圖或切換檢查點數目",
        )
    }
    fn execute(&mut self) -> Result<()> {
        let mut issues = vec![];
        if let Err(e) = self.test() {
            eprintln!(
                "{} {} step {} {e}",
                self.s.engine,
                self.k.label,
                self.steps.len() + 1
            );
            issues.push(e.to_string());
            let mut visible = self.k.clone();
            if let Ok(dim) = self.s.evaluate("[innerWidth,innerHeight]") {
                if let (Some(w), Some(h)) = (dim[0].as_u64(), dim[1].as_u64()) {
                    visible.width = w as u32;
                    visible.height = h as u32;
                }
            }
            if let Ok(v) = self.r.shot(self.s, &visible, "failed", true, false) {
                self.captures.push(json!({"title":"failed","file":v}));
            }
        }
        println!(
            "{} {} {} steps, {} checks",
            self.s.engine,
            self.k.label,
            self.steps.len(),
            self.changes.len()
        );
        self.r.push(json!({"kind":"handoff","engine":self.s.engine,"case":self.id,"profile":self.k.label,"width":self.k.width,"height":self.k.height,
    "steps":self.steps,"replay":self.replay,"captures":self.captures,"transitions":self.changes,"reloadControl":self.reload_control,"problems":issues}))?;
        self.r.progress()?;
        if !issues.is_empty() {
            return Err("交接途中出現疑義，暫停後續組別".into());
        }
        Ok(())
    }
}

fn selected(choice: &str) -> Result<Vec<(Size, String)>> {
    let mut cases = vec![];
    for (i, label) in STARTS.iter().enumerate() {
        let p = get(label)?;
        if matches!(choice, "all" | "recent")
            || choice == "duo" && p.duo()
            || choice
                .split(',')
                .any(|q| q == *label || q == p.dimensions())
        {
            cases.push((p, format!("EVAL-{:02}", 1 + i % 9)))
        }
    }
    if cases.is_empty()
        || !matches!(choice, "all" | "recent" | "duo") && cases.len() != choice.split(',').count()
    {
        return Err("無法匹配指定的交班觸控尺寸".into());
    }
    Ok(cases)
}
pub fn run(
    site: &Path,
    out: &Path,
    port: u16,
    engines: &[&str],
    choice: &str,
    shots: &str,
) -> Result<()> {
    let cases = selected(choice)?;
    let hashes = assets(site)?;
    let mut report = Report::new(
        out,
        shots,
        json!({"mode":"handoff","sizes":choice,"engines":engines,"hashes":hashes,"shots":shots,
 "stepsPerProfile":14,"source":"WebKit Safari 27.1 public viewport dimensions and Apple reference screen sizes","expectedTransitions":engines.len()*cases.iter().map(|(p,_)|if p.duo(){22}else{2}).sum::<usize>()}),
    )?;
    report.expected = cases.len() * engines.len();
    report.progress()?;
    let result = (|| -> Result<()> {
        for e in engines {
            for (k, id) in &cases {
                let mut station = Station::start(site, port)?;
                report.version(&station.version)?;
                let mut s = Session::launch(e, port)?;
                let result = Flow {
                    s: &mut s,
                    k,
                    id: id.clone(),
                    r: &mut report,
                    steps: vec![],
                    replay: vec![],
                    captures: vec![],
                    changes: vec![],
                    reload_control: V::Null,
                }
                .execute();
                let trace = s.close()?;
                report.trace(trace);
                result?;
                station.verify()?;
            }
        }
        verify(assets(site)? == hashes, "測試期間站台版本變更")
    })();
    if let Err(ref e) = result {
        eprintln!("{e}")
    }
    report.finish(result.err().map(|x| x.to_string()))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plan() {
        let list = selected("all").unwrap();
        assert_eq!(list.len(), 17);
        assert_eq!(selected("duo").unwrap().len(), 5);
        let mut sum = 0;
        for (s, _) in list {
            let t = opposite(&s).unwrap();
            assert_ne!(t.width > t.height, s.width > s.height);
            sum += if s.duo() { 22 } else { 2 };
        }
        assert_eq!(sum * 2, 268);
        assert!(selected("bad-profile").is_err())
    }
}
