//! 本機合成對話的觸控比例、來源校對與 P2 → ISBAR 對照。絕不採集錄音。
use crate::{
    driver::{Result, Session},
    layout::open_editor,
    report::Report,
    shift::{self, BEDS, DAY, EVAL_P2, SHIFT},
    sizes::Size,
    station::{assets, Station},
};
use serde_json::{json, Value as V};
use std::path::Path;
const START: &str = "[data-intake-form=start]";
const CONFIRM: &str = "[data-intake-form=confirm]";
const BED: &str = "EVAL-03";
const SHORT: &str = "/intake?bed=EVAL-03";
const TRACE: &str = "/intake?bed=EVAL-03#intake-p2";
const DECISIONS: [&str; 7] = [
    "correct", "correct", "correct", "accept", "accept", "accept", "exclude",
];
const UNANSWERED: &str = "明天到底幾點到內視鏡室報到？";
const EXPECTED_STEPS: [&str; 17] = [
    "shift-and-13-briefs",
    "13-visible-profiles",
    "13-intake-beds",
    "written-without-consent",
    "consent-gate",
    "compare-seven-turns",
    "reject-unanswered",
    "intake-holds-h1",
    "correct-and-verify",
    "h1-manual-gate",
    "adopted-p2-before-draft",
    "h2-manual-template",
    "h2-backtrace",
    "p2-after-draft",
    "intake-next-h2",
    "reload-trace",
    "intake-boundary",
];
fn require(ok: bool, label: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(format!("對話驗收未符合條件：{label}").into())
    }
}
fn pane(s: &mut Session, sel: &str) -> Result<()> {
    s.center(sel)?;
    s.tap(sel)
}
fn verify_view(s: &mut Session, path: &str, fragment: &str) -> Result<()> {
    s.wait_for(
        &format!(
            "location.pathname==={}&&location.hash==={}&&document.body.dataset.ui==='ready'",
            json!(path),
            json!(fragment)
        ),
        "網址、段落與互動就緒",
    )
}
fn start(s: &mut Session) -> Result<()> {
    s.wait(&format!("{START} [name=mode][value=noisy]"))?;
    require(
        s.count(&format!("{START} [name=consent][required]:not(:checked)"))? == 1,
        "首次進入不可已有同意勾選",
    )?;
    pane(s, &format!("{START} label:has([name=mode][value=noisy])"))?;
    require(
        s.count(&format!("{START} [name=mode][value=noisy]:checked"))? == 1,
        "應選中含錯誤版",
    )?;
    require(
        s.evaluate("!document.querySelector('[data-intake-form=start]').checkValidity()")? == true,
        "未勾錄音同意不應通過表單",
    )?;
    let attempt = s.pin_document()?;
    pane(s, &format!("{START} button[type=submit]"))?;
    s.settle(180)?;
    require(
        s.unchanged_document(&attempt)? && s.count("[data-consent-record]")? == 0,
        "未同意不得啟動逐句核對",
    )?;
    pane(s, &format!("{START} label:has([name=consent])"))?;
    require(
        s.count(&format!("{START} [name=consent]:checked"))? == 1,
        "需主動確認當床錄音同意",
    )?;
    pane(s, &format!("{START} button[type=submit]"))?;
    s.wait("[data-intake-bed=EVAL-03] [data-consent-record]")?;
    s.wait("[data-intake-form=confirm] #turn-7")?;
    s.ready()?;
    verify_view(s, "/intake", "#intake-input")?;
    s.settle(100)
}
fn read_choices(s: &mut Session) -> Result<V> {
    s.evaluate("Array.from(document.querySelectorAll('[data-intake-form=confirm] [data-intake-turn]'),t=>t.querySelector('input[type=radio]:checked')?.value??'')")
}
fn compare(s: &mut Session) -> Result<V> {
    let info=s.evaluate(r#"(()=>{
 const get=(e,q)=>e.querySelector(q)?.textContent.trim();
 return {bed:document.querySelector('[data-intake-bed]')?.dataset.intakeBed,consent:get(document,'[data-consent-record]'),edition:get(document,'.ia-tag'),
  metrics:[...document.querySelectorAll('.ia-metrics dd')].map(x=>x.innerText),
  turns:[...document.querySelectorAll('[data-intake-turn]')].map(e=>({n:e.getAttribute('data-intake-turn'),id:e.id,
  original:get(e,'[data-intake-original]'),transcript:get(e,'[data-intake-transcript]'),
  speakers:[...e.querySelectorAll('.ia-attribution strong')].map(q=>q.textContent.trim()),
  choices:[...e.querySelectorAll('input[type=radio]')].map(q=>[q.name,q.value,q.required]),
  source:get(e,'.ia-provenance b'),missing:!!e.querySelector('[data-intake-missing]')})),
 verifiedDefault:document.querySelector('[data-intake-form=confirm] [name=verified]')?.checked};
})()"#)?;
    let list = info["turns"].as_array().ok_or("缺少校對句列")?;
    require(
        info["bed"] == BED
            && info["consent"]
                .as_str()
                .unwrap_or("")
                .contains("已確認模擬錄音同意")
            && info["edition"] == "含錯誤版"
            && list.len() == 7,
        "同意記錄、含錯誤版、七句",
    )?;
    for (i, row) in list.iter().enumerate() {
        let n = i + 1;
        require(
            row["id"] == format!("turn-{n}")
                && row["n"].as_str().and_then(|v| v.parse::<usize>().ok()) == Some(n)
                && row["source"]
                    .as_str()
                    .is_some_and(|src| src.starts_with("EVAL-03-")),
            "句序或來源與當床不符",
        )?;
        require(
            row["original"].as_str().is_some_and(|t| !t.is_empty())
                && row["transcript"].as_str().is_some_and(|t| !t.is_empty()),
            "需能逐句檢視原句及轉錄或漏句提示",
        )?;
        require(
            row["choices"]
                == json!([
                    [format!("row.{n}"), "accept", true],
                    [format!("row.{n}"), "correct", true],
                    [format!("row.{n}"), "exclude", true]
                ]),
            "三種校對選項需呈現在對應句",
        )?;
    }
    require(
        list[0]["speakers"] == json!(["護理師", "醫師"]),
        "第一句錯置講者仍可對照",
    )?;
    require(
        list[1]["original"]
            .as_str()
            .is_some_and(|t| t.contains("2 分"))
            && list[1]["transcript"]
                .as_str()
                .is_some_and(|t| t.contains("8 分")),
        "第二句數值 2 與 8 分差異",
    )?;
    require(
        list[2]["missing"] == true
            && list[2]["original"]
                .as_str()
                .is_some_and(|t| t.contains("沒有查到嘔吐")),
        "第三句漏掉否定紀錄",
    )?;
    require(
        list[6]["original"] == UNANSWERED && info["verifiedDefault"] == false,
        "未答問題、核對預設狀態",
    )?;
    let metrics = info["metrics"].as_array().ok_or("輸入核對指標")?;
    require(
        metrics.len() == 3 && metrics[2].as_str().is_some_and(|t| t.contains("2 處")),
        "遮蔽兩個示範標記",
    )?;
    Ok(
        json!({"case":BED,"turns":list.len(),"metrics":metrics,"mislabeledSpeaker":1,"changedNumber":2,"missingNegation":3,"unanswered":7,"consent":true}),
    )
}
fn decisions(s: &mut Session, wrong: bool) -> Result<()> {
    let mut expected = DECISIONS;
    if wrong {
        expected[6] = "accept"
    }
    for (i, opt) in expected.iter().enumerate() {
        let n = i + 1;
        let input = format!("#turn-{n} input[name='row.{n}'][value={opt}]");
        if s.count(&format!("{input}:checked"))? == 0 {
            pane(
                s,
                &format!("#turn-{n} label:has(input[name='row.{n}'][value={opt}])"),
            )?;
        }
    }
    require(read_choices(s)? == json!(expected), "七句選擇未如實反映")?;
    require(
        s.count(&format!(
            "{CONFIRM} [name=verified][required]:not(:checked)"
        ))? == 1,
        "送出前需重新主動確認",
    )?;
    pane(s, &format!("{CONFIRM} label:has([name=verified])"))?;
    pane(s, &format!("{CONFIRM} button[type=submit]"))?;
    if wrong {
        s.wait("#turn-7 .ia-error")?;
        s.ready()?;
        s.settle(100)?;
        require(
            read_choices(s)? == json!(expected),
            "選錯未答問題後應保留七句選擇",
        )?;
        require(
            s.count(&format!("{CONFIRM} [name=verified]:not(:checked)"))? == 1
                && s.count("[data-p2-text]")? == 0,
            "錯答後應取消確認，且不得產生已核對 P2",
        )?;
    } else {
        s.wait("#handoff-check .shift-verified")?;
        s.ready()?;
        verify_view(s, "/case/EVAL-03", "#handoff-check")?;
        require(
            s.count("#handoff-check [data-check=h1]:enabled:not(:checked)")? == 1
                && s.count("#handoff-check [data-act=generate]:disabled")? == 1,
            "成功核對對話仍不得自動勾選 H1",
        )?;
    }
    Ok(())
}
fn adopted(s: &mut Session, after: bool) -> Result<V> {
    s.wait("#intake-p2 [data-p2-text]")?;
    s.ready()?;
    verify_view(s, "/intake", "#intake-p2")?;
    let body = s.evaluate(
        r#"(()=>{
 const links=s=>[...document.querySelectorAll(s)].map(e=>e.getAttribute('href'));
 return {p2:document.querySelector('[data-p2-text]')?.textContent.trim(),
  links:links('#intake-p2 nav a'),next:links('a[data-intake-next]'),
  adopted:[...document.querySelectorAll('.ia-turn:has(.ia-fact)')].map(e=>e.id),
  cited:[...document.querySelectorAll('[data-intake-cited]')].map(e=>e.innerText),
  decisions:[...document.querySelectorAll('.ia-turn .ia-outcome')].map(e=>e.innerText.trim())};
})()"#,
    )?;
    require(
        body["p2"] == EVAL_P2
            && body["links"] == json!(["#turn-2", "#turn-3"])
            && body["adopted"] == json!(["turn-2", "turn-3"]),
        "P2 僅應採用已修正的第二、第三句",
    )?;
    let v = body["decisions"].as_array().ok_or("句子決策缺漏")?;
    require(
        v.len() == 7 && v[6].as_str().is_some_and(|t| t.contains("排除")),
        "未答問題應標為排除",
    )?;
    let text = body["cited"]
        .as_array()
        .ok_or("引用紀錄缺漏")?
        .iter()
        .filter_map(V::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    if after {
        require(
            text.contains("EVAL-03-P2")
                && text.contains(EVAL_P2)
                && !text.contains("8 分")
                && !text.contains(UNANSWERED)
                && body["next"] == json!(["/case/EVAL-03#handoff-editor"]),
            "H2 與引用來源、否定詞及回跳位置",
        )?;
    } else {
        require(
            text.is_empty() && body["next"] == json!(["/case/EVAL-03#handoff-check"]),
            "首次核對前不得假設已有交班稿",
        )?;
    }
    Ok(
        json!({"adopted":body["adopted"],"p2":body["p2"],"excluded":7,"hasDraft":after,"next":body["next"]}),
    )
}
fn check_h2(s: &mut Session) -> Result<V> {
    s.wait("#handoff-editor textarea[data-isbar-field=S]")?;
    let v=s.evaluate(r#"(()=>{
 const f=[...document.querySelectorAll('#handoff-editor textarea[data-isbar-field]')];
 return {values:f.map(e=>e.value),ids:f.map(e=>e.dataset.isbarField),links:[...document.querySelectorAll('#record-EVAL-03-P2 .shift-script li a')].map(e=>e.getAttribute('href')),confirmed:!!document.querySelector('#handoff-editor .shift-verified')};
})()"#)?;
    let fields = v["values"].as_array().ok_or("沒有 H2 欄位")?;
    require(
        v["ids"] == json!(["I", "S", "B", "A", "R"])
            && v["confirmed"] == true
            && v["links"] == json!(["/intake?bed=EVAL-03#turn-2", "/intake?bed=EVAL-03#turn-3"]),
        "H2 五欄、原句與來源採用關係",
    )?;
    let current = fields[1].as_str().ok_or("沒有 S 本班狀況")?;
    require(
        current.contains(EVAL_P2)
            && current.contains("EVAL-03-P2")
            && !current.contains("8 分")
            && !fields
                .iter()
                .any(|x| x.as_str().is_some_and(|t| t.contains(UNANSWERED))),
        "不得把誤答或未答提問寫進交班稿",
    )?;
    Ok(
        json!({"fields":5,"retainedP2":true,"retainedNegation":true,"erroneousNumberAbsent":true,"unansweredExcluded":true,"sourceLinks":2}),
    )
}

pub fn layout_prepare(s: &mut Session, key: &str) -> Result<()> {
    s.go(SHORT)?;
    if key == "intake" {
        s.wait("[data-intake-form=start]")?;
        return Ok(());
    }
    if s.count(START)? > 0 {
        start(s)?;
    }
    if key == "intake-review" {
        compare(s)?;
        s.center("#turn-2")?;
        return Ok(());
    }
    if key == "intake-retry" {
        decisions(s, true)?;
        s.center("#turn-7")?;
        return Ok(());
    }
    if s.count(CONFIRM)? > 0 {
        decisions(s, false)?;
    }
    if key == "intake-cited" {
        s.go("/case/EVAL-03")?;
        open_editor(s)?;
        check_h2(s)?;
    }
    s.go(TRACE)?;
    adopted(s, key == "intake-cited")?;
    s.center("#intake-p2")?;
    Ok(())
}

pub fn validate_steps(steps: &[V]) -> bool {
    steps.len() == EXPECTED_STEPS.len()
        && steps
            .iter()
            .zip(EXPECTED_STEPS)
            .all(|(s, expected)| s["step"] == expected)
}
struct Flow<'a> {
    s: &'a mut Session,
    k: &'a Size,
    r: &'a mut Report,
    steps: Vec<V>,
    pics: Vec<V>,
}
impl Flow<'_> {
    fn shot(&mut self, name: &str) -> Result<()> {
        let f = self.r.shot(self.s, self.k, name, false, true)?;
        if !f.is_null() {
            self.pics.push(f)
        }
        Ok(())
    }
    fn pass(&mut self, key: &str, observed: V) -> Result<()> {
        require(
            EXPECTED_STEPS.get(self.steps.len()) == Some(&key),
            "步驟次序錯誤",
        )?;
        self.steps.push(json!({"step":key,"observed":observed}));
        self.r.progress_event(
            json!({"engine":self.s.engine,"profile":self.k.label,"step":key,"details":observed}),
        )?;
        println!("{} {} {key}", self.s.engine, self.k.label);
        Ok(())
    }
    fn scenario(&mut self) -> Result<()> {
        self.s
            .context(self.k.device(), self.k.dpr, self.k.width, self.k.height)?;
        self.s.observe_touches()?;
        self.s.login(false)?;
        self.s.wait(".shift-clock")?;
        let status = shift::overview(self.s)?;
        require(
            status["problems"] == json!([]),
            &format!("全班時段、床數及短句 {status}"),
        )?;
        self.shot("overview")?;
        self.s.center(".shift-metrics")?;
        let scrolled = shift::overview(self.s)?;
        require(scrolled["visibleCounters"] == 4, "捲動後須看清所有全班計數")?;
        self.shot("overview-counts")?;
        self.pass("shift-and-13-briefs", status)?;
        let mut summaries = vec![];
        for (cid, _, _) in BEDS {
            self.s.go(&format!("/case/{cid}"))?;
            self.s.wait(".shift-profile [data-patient-summary]")?;
            let data = shift::detail(self.s, cid)?;
            require(
                data["problems"] == json!([]),
                &format!("進入 {cid} 應可直接看到病人病況 {data}"),
            )?;
            summaries.push(data);
            if cid == BED {
                self.shot("patient-default")?;
            }
        }
        self.pass("13-visible-profiles", json!({"observed":summaries}))?;
        self.s.go("/overview")?;
        pane(self.s, ".shift-heading a.shift-intake")?;
        self.s.wait("#intake-bed")?;
        self.s.ready()?;
        require(self.s.count("#intake-bed option")? == 13, "應可切換 13 床")?;
        let mut visited = vec![];
        for (cid, _, _) in BEDS
            .into_iter()
            .filter(|row| row.0 != BED)
            .chain(BEDS.into_iter().filter(|row| row.0 == BED))
        {
            self.s.choose("#intake-bed", cid)?;
            pane(self.s, ".ia-switch button")?;
            self.s
                .wait(&format!("[data-intake-bed={cid}] #intake-bed"))?;
            self.s.ready()?;
            let state=self.s.evaluate(r#"({bed:document.querySelector('#intake-bed').value,day:document.querySelector('.ia-meta time')?.dateTime,
       shift:document.querySelector('.ia-meta span')?.textContent,consent:document.querySelector('[data-intake-form=start] [name=consent]')?.checked,
       written:document.querySelector('a[data-intake-written]')?.getAttribute('href'),live:document.querySelectorAll('input[type=file]').length})"#)?;
            require(
                state["bed"] == cid
                    && state["shift"] == SHIFT
                    && state["day"] == DAY
                    && state["consent"] == false
                    && state["written"] == format!("/case/{cid}#handoff-check")
                    && state["live"] == 0,
                &format!("床位 {cid} 與同意起始狀態不符 {state}"),
            )?;
            if cid == "EVAL-07" {
                require(
                    self.s.evaluate(
                        "document.querySelector('.ia-alert')?.innerText.includes('指認')",
                    )? == true,
                    "EVAL-07 指認案例提示",
                )?;
                self.shot("communication-board")?;
            }
            visited.push(cid);
        }
        self.pass(
            "13-intake-beds",
            json!({"beds":visited,"recordingConsentDefault":false,"fileInputs":0}),
        )?;
        self.shot("intake-start")?;
        pane(self.s, "a[data-intake-written]")?;
        self.s.wait("#handoff-check [data-check=h1]")?;
        self.s.ready()?;
        verify_view(self.s, "/case/EVAL-03", "#handoff-check")?;
        require(
            self.s
                .count("#handoff-check [data-check=h1]:enabled:not(:checked)")?
                == 1
                && self.s.count(".shift-verified")? == 0,
            "書面路徑不可自動勾選 H1 或出現對話確認",
        )?;
        self.shot("written-h1")?;
        self.pass("written-without-consent", json!({"manualReview":true}))?;
        pane(self.s, ".shift-bed-links a.shift-intake")?;
        self.s.wait("[data-intake-form=start]")?;
        self.s.ready()?;
        start(self.s)?;
        self.pass(
            "consent-gate",
            json!({"stayedUntilConsent":true,"simulated":true}),
        )?;
        let comparison = compare(self.s)?;
        self.shot("intake-consent")?;
        self.s.center("#turn-2")?;
        self.shot("noisy-number")?;
        self.s.center("#turn-3")?;
        self.shot("missing-negation")?;
        self.pass("compare-seven-turns", comparison)?;
        decisions(self.s, true)?;
        self.s.center("#turn-7")?;
        self.shot("wrong-retained")?;
        self.s.center("#turn-7 .ia-error")?;
        self.shot("wrong-feedback")?;
        self.pass(
            "reject-unanswered",
            json!({"turn":7,"heldSelections":7,"verified":false,"blocked":true}),
        )?;
        // Document the pending state without reusing browser history from a POST.
        self.s.go("/case/EVAL-03")?;
        self.s.wait("#handoff-check [data-check=h1]")?;
        let blocked = self
            .s
            .count("#handoff-check [disabled][data-unavailable]")?;
        require(
            self.s.count("#handoff-check [data-check=h1]:disabled")? == 1
                && blocked == 3
                && self.s.count(".shift-script")? == 0,
            "對話尚待核對，各種起草方式均不得提交",
        )?;
        self.s.center("#handoff-check")?;
        self.shot("pending-gate")?;
        self.pass(
            "intake-holds-h1",
            json!({"blockedDraftActions":blocked,"h1Disabled":true}),
        )?;
        pane(self.s, ".shift-bed-links .shift-intake")?;
        self.s.wait(CONFIRM)?;
        self.s.ready()?;
        decisions(self.s, false)?;
        self.pass(
            "correct-and-verify",
            json!({"decisions":DECISIONS,"case":BED}),
        )?;
        self.shot("confirmed-h1")?;
        self.pass(
            "h1-manual-gate",
            json!({"h1Checked":false,"generateDisabled":true}),
        )?;
        pane(self.s, ".shift-bed-links a.shift-intake")?;
        self.s.wait("#intake-p2 [data-p2-text]")?;
        let before = adopted(self.s, false)?;
        self.shot("accepted-p2")?;
        self.pass("adopted-p2-before-draft", before)?;
        pane(self.s, "a[data-intake-next]")?;
        self.s.wait("#handoff-check [data-check=h1]")?;
        self.s.ready()?;
        verify_view(self.s, "/case/EVAL-03", "#handoff-check")?;
        require(
            self.s
                .count("#handoff-check [data-check=h1]:enabled:not(:checked)")?
                == 1,
            "回查原件後仍需簽核 H1",
        )?;
        open_editor(self.s)?;
        let observed = check_h2(self.s)?;
        self.s.center("textarea[data-isbar-field=S]")?;
        self.shot("h2-draft")?;
        self.pass("h2-manual-template", observed)?;
        self.s.center("#record-EVAL-03-P2 .shift-script")?;
        self.shot("h2-script")?;
        pane(
            self.s,
            "#record-EVAL-03-P2 .shift-script li a[href$='#turn-2']",
        )?;
        self.s.wait("#turn-2 .ia-outcome")?;
        self.s.ready()?;
        verify_view(self.s, "/intake", "#turn-2")?;
        require(self.s.evaluate("document.querySelector('#turn-2 [data-intake-original]')?.innerText.includes('2 分')")?==true,"草稿原句需指向正確句序")?;
        self.pass("h2-backtrace", json!({"case":BED,"turn":2,"original":true}))?;
        pane(self.s, "#turn-2 a[href='#intake-p2']")?;
        let after = adopted(self.s, true)?;
        self.s.center("#intake-p2 [data-intake-cited]")?;
        self.shot("cited-p2")?;
        self.s.center("a[data-intake-next]")?;
        self.shot("next-to-h2")?;
        self.pass("p2-after-draft", after)?;
        pane(self.s, "a[data-intake-next]")?;
        self.s.wait("#handoff-editor")?;
        self.s.ready()?;
        verify_view(self.s, "/case/EVAL-03", "#handoff-editor")?;
        let back = check_h2(self.s)?;
        self.pass("intake-next-h2", back)?;
        self.s.reload()?;
        self.s.ready()?;
        let again = check_h2(self.s)?;
        self.pass("reload-trace", again)?;
        self.s.go("/intake?bed=EVAL-04")?;
        require(
            self.s
                .count("[data-intake-form=start] [name=consent]:not(:checked)")?
                == 1
                && self.s.count("[data-consent-record],[data-p2-text]")? == 0,
            "鄰床不得沿用已採用紀錄或同意狀態",
        )?;
        let events = self
            .s
            .evaluate("Number(sessionStorage.getItem('qaTouches')||0)")?;
        require(events.as_u64().is_some_and(|n| n > 0), "未收到觸控事件")?;
        self.pass(
            "intake-boundary",
            json!({"otherBed":"EVAL-04","consentTransferred":false,"touchStarts":events}),
        )?;
        require(validate_steps(&self.steps), "對話流程步驟不完整")
    }
    fn run(&mut self) -> Result<()> {
        let mut problems = vec![];
        if let Err(e) = self.scenario() {
            let key = EXPECTED_STEPS
                .get(self.steps.len())
                .copied()
                .unwrap_or("unexpected");
            let msg = format!("{} {} {key}: {e}", self.s.engine, self.k.label);
            eprintln!("{msg}");
            problems.push(msg);
            if let Ok(img) = self.r.shot(self.s, self.k, "blocked", true, false) {
                if !img.is_null() {
                    self.pics.push(img)
                }
            }
        }
        self.r.push(json!({"kind":"intake","engine":self.s.engine,"profile":self.k.label,"width":self.k.width,"height":self.k.height,"steps":self.steps,"captures":self.pics,"problems":problems}))?;
        self.r.progress()
    }
}
pub fn run(
    site: &Path,
    out: &Path,
    port: u16,
    engines: &[&str],
    device: &str,
    shots: &str,
) -> Result<()> {
    let profiles = crate::workflow::devices(device)?;
    let hashes = assets(site)?;
    let fixtures = shift::cross_check(site)?;
    let mut report = Report::new(
        out,
        shots,
        json!({"mode":"intake","device":device,"engines":engines,"hashes":hashes,"shots":shots,"stepsPerProfile":EXPECTED_STEPS.len(),"expectedChoices":DECISIONS,"source":fixtures}),
    )?;
    report.expected = engines.len() * profiles.len();
    report.progress()?;
    let result = (|| -> Result<()> {
        for e in engines {
            for k in &profiles {
                let mut station = Station::start(site, port)?;
                report.version(&station.version)?;
                let mut s = Session::launch(e, port)?;
                Flow {
                    s: &mut s,
                    k,
                    r: &mut report,
                    steps: vec![],
                    pics: vec![],
                }
                .run()?;
                report.trace(s.close()?);
                station.verify()?;
            }
        }
        require(shift::cross_check(site)? == fixtures, "評估來源已變動")?;
        verify_assets(site, &hashes)
    })();
    if let Err(ref e) = result {
        eprintln!("{e}")
    }
    report.finish(result.err().map(|x| x.to_string()))
}
fn verify_assets(site: &Path, hashes: &V) -> Result<()> {
    require(assets(site)? == *hashes, "網站版本在驗收期間變更")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn intake_states() {
        let mut steps = EXPECTED_STEPS.map(|k| json!({"step":k}));
        assert!(validate_steps(&steps));
        steps.swap(3, 4);
        assert!(!validate_steps(&steps));
        assert_eq!(DECISIONS.iter().filter(|v| **v == "correct").count(), 3);
        assert_eq!(DECISIONS[6], "exclude");
    }
}
