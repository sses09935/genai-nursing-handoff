//! 測試資料只在本次隔離瀏覽器。所有文字均為驗收標記，不署名、不執行重跑、不送交互測。
pub(crate) mod demo;
pub(crate) mod patch;
use crate::{
    driver::{Result, Session},
    focus::locate,
    report::Report,
    sizes::Size,
    station::{assets, Station},
};
use serde_json::{json, Value as V};
use std::path::Path;
const WORK: &str = "/admin/golden/peer";
const GOV: &str = "/admin/golden/governance";
const FIRST: &str = "合成驗收甲：練習第一張題卡的輸入欄。";
const SECOND: &str = "合成驗收乙：練習第二張題卡的輸入欄。";
const CHANGED: &str = "合成驗收丙：替代進度，僅供還原測試。";
const INITIAL_EVENT: &str = "模擬紀錄甲，檢查兩頁是否使用同一份內容。";
const NEXT_EVENT: &str = "模擬紀錄乙，供兩頁讀回比較。";
const STEPS: [&str; 18] = [
    "golden-14",
    "inspect-g01-g09",
    "blind-two-unscored",
    "peer-default",
    "only-one-answered",
    "both-answered",
    "governance-input",
    "export-two-pages",
    "cross-page-persist",
    "invalid-json-refused",
    "second-book",
    "import-cancel",
    "import-confirm",
    "undo-import",
    "clear-cancel",
    "clear-confirm",
    "undo-clear",
    "two-pages-after-reload",
];
fn check(ok: bool, caption: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(format!("互測核對未符：{caption}").into())
    }
}
fn tap(s: &mut Session, selector: &str) -> Result<()> {
    s.center(selector)?;
    s.tap(selector)
}
fn val(s: &mut Session, sel: &str) -> Result<String> {
    Ok(
        s.evaluate(&format!("document.querySelector({})?.value", json!(sel)))?
            .as_str()
            .ok_or("找不到本機自填欄位")?
            .to_owned(),
    )
}
fn write(s: &mut Session, field: &str, text: &str) -> Result<()> {
    let key = format!("[data-peer-field={field}]");
    s.center(&key)?;
    s.fill(&key, text)?;
    s.wait_for(
        "document.getElementById('peer-state').textContent.includes('已自動保存')",
        "確認本機保存",
    )?;
    check(val(s, &key)? == text, "填入值應保留")
}

const TOGGLES: [(&str, &str, bool); 5] = [
    ("g09_actual", SECOND, true),
    ("g09_actual", "", false),
    ("g09_actual", SECOND, true),
    ("g01_actual", " ", false),
    ("g01_actual", FIRST, true),
];
fn usable_field(data: &V) -> bool {
    let n = |s: &str, i: usize| data[s][i].as_f64().unwrap_or(f64::NAN);
    data["focused"] == true
        && data["fullyInside"] == true
        && data["hit"] == true
        && data["unobstructed"] == true
        && data["points"] == json!([true, true])
        && n("bounds", 0) >= -1.
        && n("bounds", 1) >= -1.
        && n("bounds", 2) <= n("viewport", 0) + 1.
        && n("bounds", 3) <= n("viewport", 1) + 1.
        && n("bounds", 0) < n("bounds", 2)
        && n("bounds", 1) < n("bounds", 3)
}
pub(crate) fn verify_visibility(steps: &V) -> bool {
    steps.as_array().is_some_and(|all| {
        all.len() == TOGGLES.len()
            && all.iter().zip(TOGGLES).all(|(item, (name, _, shown))| {
                item["field"] == name
                    && item["revealed"] == if shown { 6 } else { 0 }
                    && usable_field(&item["before"])
                    && usable_field(&item["after"])
                    && item["before"]["viewport"] == item["after"]["viewport"]
                    && item["sameDocument"] == true
                    && item["retained"] == true
                    && item["deltaY"].as_f64().is_some_and(|dy| {
                        (item["after"]["bounds"][1].as_f64().unwrap_or(f64::NAN)
                            - item["before"]["bounds"][1].as_f64().unwrap_or(f64::NAN)
                            - dy)
                            .abs()
                            < 0.01
                    })
            })
    })
}
fn transition(s: &mut Session, field: &str, content: &str, show: bool) -> Result<V> {
    let sel = format!("[data-peer-field={field}]");
    s.center(&sel)?;
    s.tap(&sel)?;
    s.settle(120)?;
    let before = locate(s, &sel)?;
    check(
        usable_field(&before),
        &format!("切換前須能完整操作 {field} {before}"),
    )?;
    let document = s.pin_document()?;
    // 輸入後不移動視窗，保留網站及引擎原本的捲動效果。
    s.fill(&sel, content)?;
    s.wait_for(
        "document.querySelector('#peer-state').textContent.includes('已自動保存')",
        "揭示及收合後應保存本機紀錄",
    )?;
    let n = reveal(s, show)?;
    s.settle(185)?;
    let after = locate(s, &sel)?;
    let dy = after["bounds"][1].as_f64().ok_or("無切換後座標")?
        - before["bounds"][1].as_f64().ok_or("無切換前座標")?;
    let same = s.unchanged_document(&document)?;
    let retained = val(s, &sel)? == content;
    check(
        usable_field(&after) && same && retained,
        &format!(
            "切換對照後輸入框 {field} 可見性異常，顯示={show}，位移={dy}，前 {before} 後 {after}"
        ),
    )?;
    Ok(
        json!({"field":field,"revealed":n,"before":before,"after":after,"deltaY":dy,"retained":retained,"sameDocument":same}),
    )
}
fn path(s: &mut Session, url: &str) -> Result<()> {
    s.go(url)?;
    let section = if url == WORK { "peer" } else { "governance" };
    s.wait(&format!(
        "[data-peer-page={section}] #peer-edit:not([disabled])"
    ))?;
    s.settle(95)
}
fn show(s: &mut Session) -> Result<V> {
    tap(s, "[data-peer-act=show]")?;
    s.wait("#peer-copybox:not([hidden]) #peer-export")?;
    let raw = val(s, "#peer-export")?;
    let result: V = serde_json::from_str(&raw)?;
    let declared =
        s.evaluate("Number(document.querySelector('[data-peer-total]').dataset.peerTotal)")?;
    check(
        result["format"] == "handoff.local-peer.v1"
            && result["set"] == "TW-G15-1.0"
            && result["recheck"] == json!(["G01", "G09", "G03", "G06"])
            && result["status"] == "self-report-unverified"
            && result["week"] == 15
            && result["group"] == 5
            && result["partner"] == 6
            && result["release"] == "4.2.1",
        "自填進度版本、狀態與核對條件",
    )?;
    check(
        result["fields"]
            .as_object()
            .is_some_and(|m| declared == m.len() && m.values().all(V::is_string)),
        "宣告欄位應與完整匯出一致",
    )?;
    for code in ["g01", "g09", "g03", "g06"] {
        for kind in ["before", "after", "repeat"] {
            check(
                result["fields"][format!("{code}_{kind}")].is_string(),
                "四題回測題碼或欄位不符",
            )?;
        }
    }
    Ok(result)
}
fn verify_book(s: &mut Session, expected: &V) -> Result<()> {
    let b = show(s)?;
    check(
        b["fields"] == expected["fields"],
        "兩頁全欄位應與原紀錄逐一相同",
    )
}
fn import(s: &mut Session, raw: &str) -> Result<()> {
    if s.count("#peer-import-panel[open]")? == 0 {
        tap(s, "#peer-import-panel summary")?;
    }
    s.wait("#peer-import-panel[open] #peer-import")?;
    s.fill("#peer-import", raw)?;
    tap(s, "[data-peer-act=inspect]")?;
    s.settle(120)
}
fn confirm(s: &mut Session, accept: bool) -> Result<()> {
    s.wait("#peer-confirm[open]")?;
    let pos = locate(s, "#peer-confirm[open]")?;
    check(pos["fullyInside"] == true, "預覽對話框不應超出螢幕")?;
    check(
        s.evaluate("document.activeElement.dataset.peerAct")? == "cancel",
        "預覽預設焦點應在取消",
    )?;
    let act = if accept { "confirm" } else { "cancel" };
    s.tap(&format!("#peer-confirm[open] [data-peer-act={act}]"))?;
    s.wait_for(
        "!document.querySelector('#peer-confirm[open]')",
        "預覽已關閉",
    )?;
    s.settle(90)
}
fn reveal(s: &mut Session, show: bool) -> Result<usize> {
    let all = s.count("[data-peer-reveal]")?;
    let open = s.count("[data-peer-reveal]:not([hidden])")?;
    let visible = s.count("[data-peer-reveal]:visible")?;
    check(
        all > 0 && open == if show { all } else { 0 } && visible == open,
        "須同時填完兩題後才能見到核對入口",
    )?;
    Ok(visible as usize)
}
pub fn blind(s: &mut Session) -> Result<V> {
    let state=s.evaluate(r#"(()=>{
  const area=document.querySelector('[data-golden-page=blind]');
  if(!area)return null;
  return {cards:[...area.querySelectorAll('[data-golden-run]')].map(el=>el.getAttribute('data-golden-run')),
    headings:[...area.querySelectorAll('.g15-blind h2')].map(el=>el.textContent.trim()),
    disclosures:document.querySelectorAll('[data-golden-reference],[data-golden-grade],[data-golden-marks],[data-golden-trial],[data-golden-raw],[data-golden-current],[data-golden-output],.g15-ref,.g15-grade,[data-golden-evidence]').length,
    includesExpected:['參考答案','預期處理','必要片段與來源','漏項數','轉人次數','需轉人處理','送交班者覆核'].filter(label=>area.textContent.includes(label))};
})()"#)?;
    check(
        state["cards"] == json!(["G01", "G09"])
            && state["headings"] == json!(["題卡 A", "題卡 B"])
            && state["disclosures"] == 0
            && state["includesExpected"] == json!([]),
        "盲測只可提供兩題輸入及作答入口",
    )?;
    Ok(state)
}
pub fn valid_steps(steps: &[V]) -> bool {
    steps.len() == STEPS.len() && steps.iter().zip(STEPS).all(|(s, k)| s["step"] == k)
}
struct Peer<'a> {
    s: &'a mut Session,
    r: &'a mut Report,
    k: &'a Size,
    steps: Vec<V>,
    images: Vec<V>,
    exports: Vec<V>,
    download_issues: Vec<String>,
    report_ready: bool,
}
impl Peer<'_> {
    fn shot(&mut self, key: &str) -> Result<()> {
        let f = self.r.shot(self.s, self.k, key, false, true)?;
        if !f.is_null() {
            self.images.push(f)
        }
        Ok(())
    }
    fn pass(&mut self, step: &str, data: V) -> Result<()> {
        check(STEPS.get(self.steps.len()) == Some(&step), "步驟次序")?;
        self.steps.push(json!({"step":step,"observed":data}));
        self.r.progress_event(
            json!({"engine":self.s.engine,"profile":self.k.label,"step":step,"details":data}),
        )?;
        println!("{} {} {step}", self.s.engine, self.k.label);
        Ok(())
    }
    fn download_links(&mut self, page: &str) -> Result<()> {
        let sel = "a[href='/admin/golden/export.json']";
        let count = self.s.count(sel)?;
        let visible = self.s.count(&format!("{sel}:visible"))?;
        let wrong = !self.report_ready && count > 0
            || self.report_ready && page == "overview" && visible == 0;
        if wrong {
            self.download_issues
                .push(format!("{page} 試跑原件下載入口與 HTTP 可用狀態不一致"));
        }
        self.exports.push(json!({"page":page,"hrefCount":count,"visible":visible,"available":self.report_ready,"consistent":!wrong}));
        if visible > 0 {
            self.s.center(sel)?;
            self.shot(&format!("{page}-export-link"))?;
        } else if matches!(page, "peer" | "governance") {
            self.s.center("#peer-transfer h2")?;
            self.shot(&format!("{page}-export-unavailable"))?;
        }
        Ok(())
    }
    fn test(&mut self) -> Result<()> {
        self.s
            .context(self.k.device(), self.k.dpr, self.k.width, self.k.height)?;
        self.s.observe_touches()?;
        self.s.login(true)?;
        let initial = patch::dashboard(self.s, 0, false)?;
        self.s.go("/admin/golden")?;
        self.s.wait("[data-golden-page=overview]")?;
        let cards = self.s.evaluate(
            "Array.from(document.querySelectorAll('[data-golden-card]'),e=>e.dataset.goldenCard)",
        )?;
        let expected = (1..=12)
            .map(|i| format!("G{i:02}"))
            .chain(["FA".to_owned(), "FB".to_owned()])
            .collect::<Vec<_>>();
        check(cards == json!(expected), "12 張正題與 2 張配對題")?;
        self.shot("golden-overview")?;
        let response=self.s.evaluate(r#"(async()=>{
             const response=await fetch('/admin/golden/export.json',{method:'GET',credentials:'same-origin',mode:'same-origin',cache:'no-store'});
             const doc=await response.json().catch(()=>null);
             return {status:response.status,trials:doc?.trials?.length??0,denominator:doc?.summary?.trials??0,release:doc?.release??'',attachment:response.headers.get('Content-Disposition')?.includes('attachment')??false};
        })()"#)?;
        self.report_ready = response["status"] == 200
            && response["trials"] == 42
            && response["denominator"] == 36
            && response["release"] == "4.2.0"
            && response["attachment"] == true;
        let disabled =
            response["status"] == 503 && response["trials"] == 0 && response["attachment"] == false;
        check(
            self.report_ready || disabled,
            "未產生完整批次時應拒絕下載，已有完整批次時應回傳 42 筆",
        )?;
        self.download_links("overview")?;
        self.pass(
            "golden-14",
            json!({"cards":cards,"reportResponse":response,"emptyDashboard":initial}),
        )?;
        let mut references = vec![];
        for id in ["G01", "G09"] {
            self.s.go(&format!("/admin/golden?case={id}"))?;
            self.s
                .wait(&format!("[data-golden-case={id}] [data-golden-reference]"))?;
            check(
                self.s.count("[data-golden-trial]")? == 3
                    && self.s.count("[data-golden-run]")? == 1,
                "題卡應有三次比較區與單題執行入口",
            )?;
            let reference=self.s.evaluate("document.querySelector('[data-golden-reference] .g15-ref')?.textContent?.trim()??''")?;
            check(
                reference.as_str().is_some_and(|t| t.chars().count() >= 6),
                "對照稿缺漏",
            )?;
            references.push(reference);
            if id == "G09" {
                self.s.center("[data-golden-reference]")?;
                self.shot("golden-detail")?;
            }
        }
        self.pass(
            "inspect-g01-g09",
            json!({"templateCount":references.len(),"attemptSections":6,"reruns":0}),
        )?;
        self.s.go("/admin/golden?section=blind")?;
        self.s.wait("[data-golden-page=blind]")?;
        let state = blind(self.s)?;
        let doc = self.s.evaluate("document.documentElement.textContent")?;
        let doc = doc.as_str().ok_or("缺少盲測頁文字")?;
        for v in references {
            check(!doc.contains(v.as_str().unwrap()), "盲測不得包含完整對照稿")?;
        }
        self.shot("blind")?;
        self.pass("blind-two-unscored", state)?;
        path(self.s, WORK)?;
        self.download_links("peer")?;
        let visible = reveal(self.s, false)?;
        check(
            val(self.s, "[data-peer-field=g01_actual]")?.is_empty()
                && val(self.s, "[data-peer-field=g09_actual]")?.is_empty(),
            "空白本機工作簿",
        )?;
        self.s
            .choose("[data-peer-field=activity]", "第 5 組自行演練")?;
        check(
            self.s.evaluate(
                "document.querySelector('#peer-activity').textContent.includes('第 5 組自行演練')",
            )? == true,
            "不可當作同學互測",
        )?;
        self.pass("peer-default", json!({"revealed":visible,"synthetic":true}))?;
        write(self.s, "g01_actual", FIRST)?;
        let visible = reveal(self.s, false)?;
        self.shot("single-entry")?;
        self.pass("only-one-answered", json!({"revealed":visible}))?;
        let mut checks = vec![];
        for (i, (name, value, shown)) in TOGGLES.into_iter().enumerate() {
            checks.push(transition(self.s, name, value, shown)?);
            if i == 0 {
                self.shot("both-entered")?;
            }
        }
        let visible = reveal(self.s, true)?;
        let checks = json!(checks);
        check(
            verify_visibility(&checks),
            "展開、清空、重開及反向輸入焦點核對不完整",
        )?;
        self.pass(
            "both-answered",
            json!({"revealed":visible,"visibility":checks}),
        )?;
        tap(self.s, ".p15-nav a[href='/admin/golden/governance']")?;
        self.s
            .wait("[data-peer-page=governance] #peer-edit:not([disabled])")?;
        self.s.ready()?;
        write(self.s, "event", INITIAL_EVENT)?;
        self.shot("governance")?;
        self.download_links("governance")?;
        self.pass(
            "governance-input",
            json!({"field":"event","synthetic":true}),
        )?;
        let first = show(self.s)?;
        check(
            first["fields"]["g01_actual"] == FIRST
                && first["fields"]["g09_actual"] == SECOND
                && first["fields"]["event"] == INITIAL_EVENT,
            "治理頁匯出須含兩頁輸入",
        )?;
        let backup = serde_json::to_string_pretty(&first)?;
        self.shot("book-export")?;
        self.pass("export-two-pages",json!({"fields":first["fields"].as_object().unwrap().len(),"status":first["status"],"group":first["group"],"partner":first["partner"]}))?;
        path(self.s, WORK)?;
        reveal(self.s, true)?;
        verify_book(self.s, &first)?;
        self.pass("cross-page-persist", json!({"sameBook":true}))?;
        import(self.s, "{")?;
        check(
            self.s.count("#peer-confirm[open]")? == 0
                && self.s.evaluate(
                    "document.getElementById('peer-message').textContent.includes('無法讀取 JSON')",
                )? == true,
            "不完整 JSON 應拒絕取代",
        )?;
        let mut wrong = first.clone();
        wrong["set"] = json!("OTHER-SET");
        import(self.s, &serde_json::to_string(&wrong)?)?;
        check(
            self.s.count("#peer-confirm[open]")? == 0
                && self.s.evaluate(
                    "document.getElementById('peer-message').textContent.includes('不符')",
                )? == true,
            "題庫不符時不可匯入",
        )?;
        let mut previous = first.clone();
        previous["recheck"] = json!(["G01", "G09", "G02", "G04"]);
        import(self.s, &serde_json::to_string(&previous)?)?;
        check(
            self.s.count("#peer-confirm[open]")? == 0,
            "舊題碼進度不得取代目前紀錄",
        )?;
        self.shot("book-rejected")?;
        self.s.reload()?;
        self.s.wait("#peer-edit:not([disabled])")?;
        verify_book(self.s, &first)?;
        self.pass(
            "invalid-json-refused",
            json!({"invalidJson":true,"incorrectSet":true,"afterReloadIdentical":true}),
        )?;
        write(self.s, "g01_actual", CHANGED)?;
        path(self.s, GOV)?;
        write(self.s, "event", NEXT_EVENT)?;
        let changed = show(self.s)?;
        check(
            changed["fields"]["g01_actual"] == CHANGED
                && changed["fields"]["g09_actual"] == SECOND
                && changed["fields"]["event"] == NEXT_EVENT,
            "第二份本機自填內容不應等同第一份",
        )?;
        self.pass("second-book", json!({"changedFields":2}))?;
        import(self.s, &backup)?;
        self.s.wait("#peer-confirm[open]")?;
        self.shot("book-preview")?;
        confirm(self.s, false)?;
        verify_book(self.s, &changed)?;
        self.pass(
            "import-cancel",
            json!({"retained":"second","focus":"cancel"}),
        )?;
        import(self.s, &backup)?;
        confirm(self.s, true)?;
        verify_book(self.s, &first)?;
        self.pass(
            "import-confirm",
            json!({"restored":"first","allFieldsCompared":true}),
        )?;
        tap(self.s, "[data-peer-act=undo]")?;
        confirm(self.s, false)?;
        verify_book(self.s, &first)?;
        tap(self.s, "[data-peer-act=undo]")?;
        confirm(self.s, true)?;
        verify_book(self.s, &changed)?;
        check(
            self.s.count("[data-peer-act=undo]:disabled")? == 1,
            "復原限一次",
        )?;
        self.pass(
            "undo-import",
            json!({"cancelKeptFirst":true,"restored":"second","usedOnce":true}),
        )?;
        path(self.s, WORK)?;
        verify_book(self.s, &changed)?;
        tap(self.s, "[data-peer-act=clear]")?;
        self.s.wait("#peer-confirm[open]")?;
        self.shot("clear-preview")?;
        confirm(self.s, false)?;
        verify_book(self.s, &changed)?;
        self.pass("clear-cancel", json!({"retained":"second"}))?;
        tap(self.s, "[data-peer-act=clear]")?;
        confirm(self.s, true)?;
        let empty = show(self.s)?;
        check(
            empty["fields"]
                .as_object()
                .is_some_and(|v| !v.is_empty() && v.values().all(|x| x == "")),
            "兩頁內容應全清空",
        )?;
        reveal(self.s, false)?;
        check(
            self.s.count("[data-peer-act=undo]:enabled")? == 1,
            "需能復原上次清除",
        )?;
        self.shot("clear-local")?;
        self.pass("clear-confirm",json!({"clearedFields":empty["fields"].as_object().unwrap().len(),"bothPagesBlank":true}))?;
        tap(self.s, "[data-peer-act=undo]")?;
        confirm(self.s, false)?;
        verify_book(self.s, &empty)?;
        tap(self.s, "[data-peer-act=undo]")?;
        confirm(self.s, true)?;
        reveal(self.s, true)?;
        verify_book(self.s, &changed)?;
        self.shot("book-undo")?;
        self.pass(
            "undo-clear",
            json!({"cancelKeptEmpty":true,"restored":"second"}),
        )?;
        let files = self.r.peer_files(&self.s.engine, self.k)?;
        let native = patch::native_roundtrip(self.s, &files, &changed)?;
        path(self.s, GOV)?;
        self.s.reload()?;
        self.s.wait("#peer-edit:not([disabled])")?;
        check(
            val(self.s, "[data-peer-field=event]")? == NEXT_EVENT,
            "治理欄位重載",
        )?;
        verify_book(self.s, &changed)?;
        path(self.s, WORK)?;
        self.s.reload()?;
        self.s.wait("#peer-edit:not([disabled])")?;
        check(
            val(self.s, "[data-peer-field=g01_actual]")? == CHANGED
                && val(self.s, "[data-peer-field=g09_actual]")? == SECOND,
            "兩題互測欄位重載",
        )?;
        verify_book(self.s, &changed)?;
        let events = self
            .s
            .evaluate("Number(sessionStorage.getItem('qaTouches')||0)")?;
        check(events.as_u64().is_some_and(|n| n > 0), "無觸控事件")?;
        self.pass("two-pages-after-reload",json!({"peerAndGovernance":true,"touchStarts":events,"actualPeerReview":false,"liveReruns":0,"nativeFiles":native}))?;
        check(valid_steps(&self.steps), "互測流程未完成")
    }
    fn run(&mut self) -> Result<()> {
        let mut problems = vec![];
        if let Err(e) = self.test() {
            let key = STEPS.get(self.steps.len()).copied().unwrap_or("unexpected");
            let msg = format!("{} {} {key}: {e}", self.s.engine, self.k.label);
            eprintln!("{msg}");
            problems.push(msg);
            if let Ok(file) = self.r.shot(self.s, self.k, "blocked", true, false) {
                if !file.is_null() {
                    self.images.push(file)
                }
            }
        }
        problems.append(&mut self.download_issues);
        self.r.push(json!({"kind":"peer","engine":self.s.engine,"width":self.k.width,"height":self.k.height,"profile":self.k.label,"exportChecks":self.exports,
   "steps":self.steps,"captures":self.images,"problems":problems}))?;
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
    let devices = crate::workflow::devices(device)?;
    let hashes = assets(site)?;
    let mut report = Report::new(
        out,
        shots,
        json!({"mode":"peer","device":device,"engines":engines,"stepsPerProfile":STEPS.len(),"shots":shots,"hashes":hashes,"syntheticOnly":true,"visibilityAudit":1}),
    )?;
    report.expected = devices.len() * engines.len();
    report.progress()?;
    let result = (|| -> Result<()> {
        for engine in engines {
            for profile in &devices {
                let mut station = Station::start(site, port)?;
                report.version(&station.version)?;
                let mut s = Session::launch(engine, port)?;
                Peer {
                    s: &mut s,
                    k: profile,
                    r: &mut report,
                    steps: vec![],
                    images: vec![],
                    exports: vec![],
                    download_issues: vec![],
                    report_ready: false,
                }
                .run()?;
                report.trace(s.close()?);
                station.verify()?;
            }
        }
        check(assets(site)? == hashes, "驗收期間站台資產變動")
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
    fn reveal_must_keep_active_text_visible() {
        let field = json!({"focused":true,"fullyInside":true,"hit":true,"unobstructed":true,
          "points":[true,true],"bounds":[110,100,530,200],"viewport":[594,368]});
        let mut entries = json!(TOGGLES.map(
            |(key, _, show)| json!({"field":key,"revealed":if show{6}else{0},
          "before":field,"after":field,"deltaY":0,"sameDocument":true,"retained":true})
        ));
        assert!(verify_visibility(&entries));
        entries[0]["after"]["bounds"] = json!([110, 370, 530, 470]);
        entries[0]["deltaY"] = json!(270);
        assert!(!verify_visibility(&entries));
        entries[0]["after"] = field;
        entries[0]["deltaY"] = json!(0);
        entries[4]["after"]["focused"] = json!(false);
        assert!(!verify_visibility(&entries));
    }
    #[test]
    fn peer_sequence() {
        let mut list = STEPS.map(|key| json!({"step":key}));
        assert!(valid_steps(&list));
        list.swap(3, 4);
        assert!(!valid_steps(&list));
        assert!(!valid_steps(&list[..7]));
    }
}
