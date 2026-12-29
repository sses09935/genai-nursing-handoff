use super::*;
use crate::reports::Faster;

const LEVELS: [&str; 3] = ["保守", "一般", "樂觀"];
const STAGES: [&str; 3] = [
    "第 1–30 天 · 模擬病房",
    "第 31–60 天 · 限量試行",
    "第 61–90 天 · 擴大評估",
];
const CONTEXT: [&str; 3] = [
    "第 1 週先跑十二題固定題，有漏轉就先不開始，修好後重跑，沒有漏轉才開始。再用十筆沒有標點的原句測模型，至少九筆通過才加入比較。第 2 週起，十床每種做法各做一次。",
    "另取十床逐筆覆核，請接班者說出待辦、時間和負責人。沿用第一階段的條件，另加十床的接班者都說對。發生漏轉或沒有核准就發布，由當班主管停用。",
    "另取兩批各十床，加入跨日交班與中斷，對照兩組漏項和成本。先完成前兩階段審議及成本複算。仍有資料放錯床、重複錯誤或無人承接時，由當班主管停用，維持人工。",
];

/// 第 30 天的結果。只看固定範本，由上往下，先符合哪一列就照那一列結案。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Day30 {
    Harm,
    Unfinished,
    Missing,
    Slower,
    Ready,
}
const TABLE: [(Day30, &str, &str); 5] = [
    (
        Day30::Harm,
        "固定範本裁定後有 2、3 級危害或重大事件，或固定題最後一次重跑仍有漏轉，或有稿沒核准就發布",
        "兩種輔助做法都停，不進下一階段。照樣回報經過、原因和補救",
    ),
    (
        Day30::Unfinished,
        "有一床以上沒有完整配對，或固定範本停用後還沒核准恢復",
        "回報完成的床數、原因與耗時，不進下一階段。要補做就另外請示人時",
    ),
    (Day30::Missing, "固定範本在任何一組有漏項", "暫緩，找出漏了什麼，修正後整批重測"),
    (Day30::Slower, "沒有比人工省時", "維持人工交班，先找出時間花在哪一步"),
    (Day30::Ready, "以上都沒有", "固定範本和逐句核對送院務決策會議，審議是否進入第二階段"),
];
/// 有任何一筆不是目前的版本，就不能拿來決定這一版。
fn outdated(view: &EvaluationStore, model: &str, prompt: &str) -> bool {
    view.cached_records.iter().any(|e| {
        e.revision > 0 && (e.record.model_version != model || e.record.prompt_version != prompt)
    })
}
pub(super) fn day30(r: &Review) -> Day30 {
    let c = r.c.cached_practice;
    if c.stop_required {
        Day30::Harm
    } else if !c.complete || !r.active[1] || outdated(&r.c, generation::TEMPLATE, generation::RULES) {
        Day30::Unfinished
    } else if c.general.missing + c.extra.missing > 0 {
        Day30::Missing
    } else if !Faster::than_manual(&r.c).holds() {
        Day30::Slower
    } else {
        Day30::Ready
    }
}
/// 模型輔助還差什麼，不能跟固定範本一起送審。這些缺口不影響固定範本。
pub(super) fn model_gaps(r: &Review) -> Vec<&'static str> {
    let b = r.b.cached_summary;
    let mut out = Vec::new();
    if b.stop_required || !r.active[0] {
        out.push("模型輔助有停版事件，或停用後還沒核准恢復");
    }
    if !b.complete || r.abc.rows.len() != CaseId::EVAL.len() {
        out.push("模型輔助還沒有十床完整配對，或評分查不到版本");
    }
    if outdated(&r.b, generation::MODEL, generation::PROMPT) {
        out.push("模型輔助有舊版紀錄，請另開本版批次");
    }
    if b.general.missing + b.extra.missing > 0 {
        out.push("模型輔助有漏項");
    }
    if !Faster::of(r.abc.rows.iter().map(|x| (x.3, x.2))).holds() {
        out.push("模型輔助沒有比固定範本省時");
    }
    out
}

#[derive(Serialize, Deserialize)]
pub(super) struct Costs {
    basis: String,
    setup: u64,
    fixed: u64,
    wage: u64,
    reference: String,
    scenarios: [Scenario; 3],
}
#[derive(Default, Serialize, Deserialize)]
struct Scenario {
    cases: u64,
    // Fixed-point inputs keep payback ceilings exact at the boundary.
    saved_centimin: i64,
    fee_cents: u64,
}
struct ResultRow {
    cost: f64,
    benefit: f64,
    net: f64,
    roi: Option<f64>,
    breakeven: Option<i128>,
}

fn whole(form: &Fields, k: &str, min: u64, max: u64) -> Result<u64> {
    get(form, k)?
        .parse::<u64>()
        .ok()
        .filter(|v| (min..=max).contains(v))
        .ok_or_else(|| format!("請填 {min} 到 {max} 之間的整數。"))
}
fn hundredths(form: &Fields, k: &str, min: f64, max: f64) -> Result<i64> {
    let n = number(form, k, min, max)? * 100.;
    if (n.round() - n).abs() > 0.000001 {
        return Err("時間及每份成本請填到小數第二位。".into());
    }
    Ok(n.round() as i64)
}

impl Costs {
    pub(super) fn parse(form: &Fields) -> Result<Self> {
        let basis = get(form, "basis")?;
        if !matches!(basis, "A" | "C") {
            return Err("請選擇比較基準。".into());
        }
        let mut scenarios: [Scenario; 3] = Default::default();
        for (i, s) in scenarios.iter_mut().enumerate() {
            s.cases = whole(form, &format!("volume{i}"), 0, 1_000_000)?;
            s.saved_centimin = hundredths(form, &format!("saved{i}"), -1440., 1440.)?;
            s.fee_cents = hundredths(form, &format!("variable{i}"), 0., 1_000_000.)? as u64;
        }
        Ok(Self {
            basis: basis.into(),
            setup: whole(form, "setup", 0, 1_000_000_000)?,
            fixed: whole(form, "monthly", 0, 1_000_000_000)?,
            wage: whole(form, "hour", 1, 1_000_000)?,
            reference: code(form, "cost_ref")?,
            scenarios,
        })
    }
    fn calc(&self, s: &Scenario) -> ResultRow {
        // Units are 1/6000 NT$ per case (hundredths of a minute x hourly wage).
        let fixed = i128::from(self.setup) + 12 * i128::from(self.fixed);
        let price = 60 * i128::from(s.fee_cents);
        let benefit_unit = i128::from(s.saved_centimin) * i128::from(self.wage);
        let unit = benefit_unit - price;
        let volume = 12 * i128::from(s.cases);
        let cost = fixed * 6000 + price * volume;
        let benefit = benefit_unit * volume;
        let divisor = 12 * unit;
        ResultRow {
            cost: cost as f64 / 6000.,
            benefit: benefit as f64 / 6000.,
            net: (benefit - cost) as f64 / 6000.,
            roi: (cost > 0).then(|| (benefit - cost) as f64 * 100. / cost as f64),
            breakeven: (divisor > 0).then(|| (fixed * 6000 + divisor - 1) / divisor),
        }
    }
}
fn projection(t: &Trial, rev: i64, ident: &str) -> String {
    let base = t.assumptions.as_ref();
    let mut h = String::from(
        r#"<section class="s430-panel"><h2>首年投資報酬率（ROI）</h2>
<p class="s430-note">假設試算，金額為新臺幣。節省的工時以時薪估值，能否實際減少開支需另查排班。請填 B 相對於選定基準多出的設備、訓練、維護及使用成本。</p>"#,
    );
    if let Some(c) = base {
        let _ = write!(
            h,
            r#"<p>基準 {} 減 B · 假設來源 {}</p><div class="s430-table" role="region" aria-label="首年成本試算" tabindex="0"><table><thead><tr><th>情境</th><th>成本（元）</th><th>工時價值（元）</th><th>淨值（元）</th><th>ROI</th><th>打平所需月均份數</th></tr></thead><tbody>"#,
            e(&c.basis),
            e(&c.reference)
        );
        let mut net = Vec::new();
        for (s, label) in c.scenarios.iter().zip(LEVELS) {
            let x = c.calc(s);
            net.push(x.net);
            let roi = x
                .roi
                .map_or_else(|| "成本為零，無法計算".into(), |p| format!("{p:.1}%"));
            let breakeven = x
                .breakeven
                .map_or_else(|| "每份淨值非正，增量無助".into(), |v| format!("{v} 份"));
            let _ = write!(
                h,
                r#"<tr><th scope="row">{label}</th><td>{:.2}</td><td>{:.2}</td><td>{:.2}</td><td>{roi}</td><td>{breakeven}</td></tr>"#,
                x.cost, x.benefit, x.net
            );
        }
        h += "</tbody></table></div>";
        if !net.is_sorted() {
            h+="<p class=\"s430-note\">首年淨值沒有依保守、一般、樂觀排序，請重新核對情境假設。</p>"
        }
    }
    let open = if base.is_none() { " open" } else { "" };
    let _ = write!(
        h,
        r#"<details{open}><summary>填寫或修正三種假設</summary>{}{ident}<div class="s430-grid">"#,
        start(rev, "cost")
    );
    h += &choose(
        "basis",
        "B 的比較基準",
        &[("A", "A 全人工"), ("C", "C 固定範本")],
        base.map_or("", |v| &v.basis),
    );
    h += &numeric(
        "setup",
        "一次性建置與訓練（元）",
        0.,
        1e9,
        "1",
        base.map(|v| v.setup as f64),
    );
    h += &numeric(
        "monthly",
        "固定維護費（元／月）",
        0.,
        1e9,
        "1",
        base.map(|v| v.fixed as f64),
    );
    h += &numeric(
        "hour",
        "人工成本（元／小時）",
        1.,
        1e6,
        "1",
        base.map(|v| v.wage as f64),
    );
    h += &reference(
        "cost_ref",
        "假設來源代碼",
        base.map_or("", |v| &v.reference),
    );
    h+="</div><p>每份淨省分鐘包含覆核、重試與補做。若反而多花時間，填負值。未量測的假設請留下試算依據。</p>";
    for (i, label) in LEVELS.iter().enumerate() {
        let prior = base.map(|v| &v.scenarios[i]);
        let _ = write!(h, r#"<h3>{label}</h3><div class="s430-grid">"#);
        h += &numeric(
            &format!("volume{i}"),
            &format!("{label}月均份數"),
            0.,
            1e6,
            "1",
            prior.map(|s| s.cases as f64),
        );
        h += &numeric(
            &format!("saved{i}"),
            &format!("{label}每份淨省分鐘"),
            -1440.,
            1440.,
            "0.01",
            prior.map(|s| s.saved_centimin as f64 / 100.),
        );
        h += &numeric(
            &format!("variable{i}"),
            &format!("{label}每份使用費（元）"),
            0.,
            1e6,
            "0.01",
            prior.map(|s| s.fee_cents as f64 / 100.),
        );
        h += "</div>";
    }
    h += &submit("儲存假設並試算");
    h+="</details><p>首年成本＝建置費＋12 個月固定維護費＋全年使用費。工時價值＝全年份數 × 每份淨省分鐘 × 時薪 ÷ 60。ROI＝（工時價值－首年成本）÷ 首年成本。打平月量以每份工時價值扣除使用費後，攤回首年固定支出，向上取整。</p></section>";
    h
}

#[derive(Serialize, Deserialize)]
pub(super) struct Decision {
    stage: usize,
    decision: String,
    snapshot: String,
    owner: String,
    report: String,
    sample: u64,
    recorded: String,
    /// 送審範圍。舊紀錄沒有這一欄，當時規定兩種輔助做法一起審。
    #[serde(default)]
    scope: String,
}
impl Decision {
    fn both(&self) -> bool {
        self.scope != "template"
    }
}
fn snapshot(r: &Review, t: &Trial, stage: usize, both: bool) -> String {
    let mut hash = Sha256::new();
    hash.update(if both { &r.token } else { &r.template });
    if stage >= 1 {
        hash.update(serde_json::to_vec(&t.checks).expect("finite readings"));
    }
    if stage >= 2 {
        hash.update(serde_json::to_vec(&t.assumptions).expect("fixed-point costs"));
    }
    format!("{:x}", hash.finalize())
}

/// 這一階段還缺什麼。`both` 是連同模型輔助一起送審。
fn concerns(r: &Review, t: &Trial, stage: usize, both: bool) -> Vec<&'static str> {
    let mut reasons = Vec::new();
    let now = day30(r);
    if now != Day30::Ready {
        reasons.push(TABLE.iter().find(|x| x.0 == now).expect("listed").1);
    }
    if both {
        reasons.extend(model_gaps(r));
    }
    let understood = |id: &str| {
        r.current(t, id).is_some_and(|p| {
            (0..3).filter(|i| *i != 1 || both).all(|i| p.has(i) && p.understood[i])
        })
    };
    if stage >= 1 && !CaseId::EVAL.iter().all(|id| understood(id.as_str())) {
        reasons.push("尚有未核對或未正確複述的案例");
    }
    if stage == 2 && t.assumptions.is_none() {
        reasons.push("尚待三情境成本評估");
    }
    if stage > 0 {
        let prior = t
            .decisions
            .iter()
            .rev()
            .find(|d| d.stage < stage || d.decision == "stop");
        let same = |d: &Decision| d.snapshot == snapshot(r, t, stage - 1, d.both());
        if !prior.is_some_and(|d| d.stage == stage - 1 && d.decision == "next" && same(d)) {
            reasons.push("前一階段需先完成同版審議");
        } else if both && prior.is_some_and(|d| !d.both()) {
            reasons.push("前一階段沒有把模型輔助送審");
        }
    }
    reasons
}

pub(super) fn decide(r: &Review, t: &mut Trial, form: &Fields) -> Result<()> {
    let stage = whole(form, "stage", 0, 2)? as usize;
    let decision = get(form, "decision")?;
    if !matches!(decision, "hold" | "stop" | "next") {
        return Err("請選擇試行決議。".into());
    }
    let scope = get(form, "scope")?;
    if !matches!(scope, "template" | "both") {
        return Err("請選擇送審範圍。".into());
    }
    let both = scope == "both";
    let sample = whole(form, "sample", 0, 1_000_000)?;
    if decision == "next" {
        let reasons = concerns(r, t, stage, both);
        if !reasons.is_empty() {
            return Err(reasons.join("。"));
        }
        let ticked = |k: &str| get(form, k).is_ok_and(|v| v == "yes");
        if sample == 0 || !ticked("checked") {
            return Err("請補樣本量並核對本階段回測、事故與風險接受紀錄。".into());
        }
        if !ticked("clean") {
            return Err("固定題最後一次重跑仍有漏轉，或有稿沒核准就發布時，兩種輔助做法都要停，不能送審。兩件都沒有，請勾選確認。".into());
        }
        if both && !ticked("week1") {
            return Err("連同模型輔助送審，要先確認第 1 週十筆沒有標點的原句至少九筆通過。".into());
        }
        // 第二階段另取十床，第三階段另取兩批各十床，不能拿前一階段的床數來抵。
        let need = [10, 10, 20][stage];
        if sample < need {
            return Err(format!("這一階段要另外完成 {need} 床再提審，目前填的是 {sample} 件。"));
        }
    }
    let owner = code(form, "owner")?;
    let report = code(form, "report")?;
    t.decisions.push(Decision {
        stage,
        decision: decision.into(),
        snapshot: snapshot(r, t, stage, both),
        owner,
        report,
        sample,
        recorded: crate::ISO8601::now(),
        scope: scope.into(),
    });
    Ok(())
}
/// 第 30 天的決定表，標出目前符合哪一列。
fn verdict(r: &Review) -> String {
    let now = day30(r);
    let done = r.c.cached_practice;
    let mut h = String::from(
        r#"<h3 id="day30">第 30 天怎麼決定</h3><p>先看固定範本，由上往下，先符合哪一列就照那一列結案。固定範本可以送審時，才接著看模型輔助。</p><div class="s430-table" role="region" aria-label="第 30 天的決定" tabindex="0"><table><thead><tr><th>固定範本測到的結果</th><th>提案人的建議</th><th>目前</th></tr></thead><tbody>"#,
    );
    for (row, found, advice) in TABLE {
        let here = row == now;
        let _ = write!(
            h,
            r#"<tr{}><th scope="row">{found}</th><td>{advice}</td><td>{}</td></tr>"#,
            if here { r#" data-now="yes""# } else { "" },
            if here { "<b>符合這一列</b>" } else { "" }
        );
    }
    let _ = write!(
        h,
        "</tbody></table></div><p>固定範本已有 {}／{} 床的紀錄齊全，固定題重跑後還有沒有漏轉、有沒有稿沒核准就發布，要由當班主管確認，系統無法自己判斷。省時的意思是平均較少，而且十床至少九床較快。</p>",
        done.traceable, done.planned
    );
    let gaps = model_gaps(r);
    h += &if now != Day30::Ready {
        "<p><b>模型輔助：</b>固定範本可以送審時才看。</p>".to_owned()
    } else if gaps.is_empty() {
        "<p><b>模型輔助：</b>第 1 週的測試也通過時，可以連同模型一起送審。</p>".to_owned()
    } else {
        format!("<p><b>模型輔助：</b>拿掉模型這一步，不影響固定範本送審。{}。</p>", gaps.join("。"))
    };
    h
}
pub(super) fn render(r: &Review, t: &Trial, rev: i64, ident: &str) -> String {
    let mut h = projection(t, rev, ident);
    h += r#"<section class="s430-panel"><h2>30／60／90 天放行評估</h2>
<p>以下為教學決策練習，不會開放臨床使用。三個階段都只用合成資料。實際停用請到<a href="/admin/governance">版本治理</a>。</p>"#;
    h += &verdict(r);
    for (i, stage) in STAGES.iter().enumerate() {
        let blockers = concerns(r, t, i, false);
        let msg = if blockers.is_empty() {
            "固定範本的資料可以送審，仍待權責人查核。".into()
        } else {
            format!("還缺：{}。", blockers.join("。"))
        };
        let _ = write!(
            h,
            "<h3>{stage}</h3><p>{}</p><p class=\"s430-note\">{}</p>",
            CONTEXT[i], msg
        );
    }
    if !t.decisions.is_empty() {
        h += r#"<div class="s430-table" role="region" aria-label="試行歷次決議" tabindex="0"><table><thead><tr><th>節點</th><th>決議</th><th>送審範圍</th><th>樣本</th><th>主管代碼</th><th>原件</th><th>紀錄時間</th></tr></thead><tbody>"#;
        for d in t.decisions.iter().rev() {
            let result = match d.decision.as_str() {
                "next" => "建議進階",
                "stop" => "停止",
                _ => "暫緩",
            };
            let old = if snapshot(r, t, d.stage.min(2), d.both()) == d.snapshot {
                ""
            } else {
                "（資料已變）"
            };
            let scope = if d.both() { "固定範本和模型輔助" } else { "固定範本" };
            let _=write!(h,"<tr><th>{}</th><td>{result}{old}</td><td>{scope}</td><td>{} 件</td><td>{}</td><td>{}</td><td>{}</td></tr>",STAGES.get(d.stage).unwrap_or(&"舊紀錄"),d.sample,e(&d.owner),e(&d.report),crate::render::fmt_time(&d.recorded));
        }
        h += "</tbody></table></div>";
    }
    h += &start(rev, "review");
    h += ident;
    h += r#"<div class="s430-grid">"#;
    h += &choose(
        "stage",
        "完成的試行階段",
        &[("0", STAGES[0]), ("1", STAGES[1]), ("2", STAGES[2])],
        "",
    );
    h += &choose(
        "scope",
        "送審範圍",
        &[("template", "固定範本和逐句核對"), ("both", "連同模型輔助")],
        "",
    );
    h += &choose(
        "decision",
        "本階段決議",
        &[
            ("hold", "暫緩並補證"),
            ("stop", "停止試行"),
            ("next", "建議進階審議"),
        ],
        "",
    );
    h += &numeric("sample", "實際檢查件數", 0., 1e6, "1", None);
    h += &reference("owner", "權責主管代碼", "");
    h += &reference("report", "本階段結果與依據代碼", "");
    h += r#"</div><p>建議進階審議時，要逐項確認：</p>
<label><input type="checkbox" name="checked" value="yes"> 已核對本階段的回測、事故處理和殘餘風險接受依據</label>
<label><input type="checkbox" name="clean" value="yes"> 固定題最後一次重跑沒有漏轉，也沒有稿沒核准就發布</label>
<label><input type="checkbox" name="week1" value="yes"> 第 1 週十筆沒有標點的原句，至少九筆通過（連同模型輔助送審時才要勾）</label>"#;
    h += &submit("記錄模擬決議");
    h + "</section>"
}
