//! 明確同意後才可實跑一次。只檢查合成 DEMO-01 的人工回填，絕不簽認。
//! 若模型輸出與預期不同，保留實際結果，不重送、不合成失敗範例。
use crate::{
    driver::{Result, Session},
    live::{self, hash, OptIn},
    report::Report,
    sizes::{matrix, Size},
    station::{epoch, Station},
};
use serde_json::{json, Value as V};
use std::{fs, path::Path};

const ID: &str = "DEMO-01";
const SOURCE: &str = "DEMO-01-P2";
const ACTION: &str = "[data-use-original]";
const SOURCE_TEXT: &str =
    "午間仍咳嗽、有少量白痰，病人表示休息時沒有喘。胸部 X 光已完成，報告尚未回傳。";
const SOURCE_TAG: &str = "［DEMO-01-P2・v1.0］";
const STEPS: [&str; 8] = [
    "written",
    "model-once",
    "manual-and-empty",
    "compare-original",
    "transfer-source",
    "undo",
    "redo",
    "reload",
];
fn check(ok: bool, why: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(format!("單次人工回填驗收未通過：{why}").into())
    }
}
fn allow_unmodified(original: &str, actual: &str) -> bool {
    let Some(text) = actual.strip_suffix(SOURCE_TAG) else {
        return false;
    };
    let Some(line) = text.strip_prefix("本班病況") else {
        return false;
    };
    line.trim() == original && original.contains("白痰") && !actual.contains("白痠")
}
fn guard(case: &V, original: &str, run: &str, filled: bool) -> Result<()> {
    let round = &case["details"]["round"];
    check(
        case["phase"] == "review"
            && case["manual"] == true
            && case["read"] == false
            && case["checks"] == json!([])
            && case["versions"] == json!([])
            && case["acceptedBy"].is_null()
            && case["acceptedAt"].is_null()
            && case["lastReviewedBy"].is_null()
            && case["initialGeneratedDraft"].is_null(),
        "仍需人工覆核，未發布或承接",
    )?;
    check(
        case["generation"]["engine"] == "manual-fallback"
            && round["engine"] == "model"
            && round["prompt"] == "PHI-QUOTE-1.3"
            && round["status"] == "fallback"
            && round["id"] == run
            && round["input_tokens"].as_u64().is_some_and(|n| n > 0)
            && round["output_tokens"].as_u64().is_some_and(|n| n > 0),
        "B 模型執行、版本或回合識別碼不符",
    )?;
    let raw = round["raw"].as_str().ok_or("無模型原始回覆")?;
    check(
        raw.contains("白痠") && !original.contains("白痠"),
        "模型未產生預期的示範錯字，不重送",
    )?;
    let draft = case["draft"].as_str().ok_or("缺少目前草稿")?;
    if filled {
        check(
            draft.contains(original) && draft.contains(SOURCE_TAG) && !draft.contains("白痠"),
            "伺服器未保存預期的來源文字或引文",
        )?;
    } else {
        check(draft.is_empty(), "未回填狀態應保持空稿")?;
    }
    Ok(())
}
fn ui_matches(v: &V, run: &str, original: &str, filled: bool) -> Result<()> {
    check(
        v["id"] == ID
            && v["owner"] == ID
            && v["caseId"] == ID
            && v["run"] == run
            && v["role"] == "outgoing"
            && v["portal"] == "front",
        "畫面、選床、編輯者角色或起草識別不符",
    )?;
    check(
        v["buttonCase"] == ID
            && v["hint"] == "RN-D01"
            && v["hint"] == v["expected"]
            && v["entry"] == ""
            && v["noteBlank"] == true,
        "模擬工作識別與簽認輸入不符",
    )?;
    check(
        v["labels"] == json!(["I", "S", "B", "A", "R"])
            && v["reviewCount"] == 4
            && v["reviewOpen"] == 0
            && v["approveDisabled"] == true,
        "未完成欄位不得勾選覆核或發布",
    )?;
    let values = v["fields"].as_array().ok_or("無欄位")?;
    check(
        values.len() == 5 && values.iter().enumerate().all(|(i, t)| i == 1 || t == ""),
        "其餘四欄不可被填入",
    )?;
    let current = values[1].as_str().ok_or("S 欄不存在")?;
    if filled {
        check(
            allow_unmodified(original, current)
                && v["disabled"] == true
                && v["citations"]
                    .as_array()
                    .is_some_and(|refs| refs.iter().any(|a| a == SOURCE)),
            "既有 S 欄只應含已查證 P2 來源、原句、引文，按鈕不再啟用",
        )
    } else {
        check(
            current.is_empty() && v["disabled"] == false,
            "S 欄空白時才可帶入",
        )
    }
}
fn values(s: &mut Session) -> Result<V> {
    s.evaluate(r#"(()=>{
    const button=document.querySelector('[data-use-original]'), code=document.querySelector('[data-isbar-field=S]'),
      fields=[...document.querySelectorAll('textarea[data-isbar-field]')], boxes=[...document.querySelectorAll('.nd-stage-card input[data-check]')];
    return {id:document.body.dataset.case,role:document.body.dataset.role,portal:document.body.dataset.portal,
     owner:document.querySelector('[data-case-id]')?.dataset.caseId,
     caseId:document.querySelector('.isbar-form')?.getAttribute('action')?.split('/')[2],
     run:document.querySelector('#case-detail')?.dataset.round,
     buttonCase:button?.dataset.originalCase,disabled:button?.disabled,
     hint:document.querySelector('#nd-sign-hint b')?.textContent.trim(),expected:document.querySelector('[data-sign=approve]')?.dataset.staffId,
     entry:document.querySelector('[name=staffId]')?.value,noteBlank:!document.querySelector('[name=reviewNote]')?.value,
     fields:fields.map(e=>e.value),labels:fields.map(e=>e.dataset.isbarField),
     reviewCount:boxes.length,reviewOpen:boxes.filter(e=>e.checked||!e.disabled).length,
     approveDisabled:document.querySelector('[data-act=approve]')?.disabled,
     citations:[...code?.closest('.isbar-field')?.querySelectorAll('[data-cite-id]')??[]].map(el=>el.dataset.citeId)};
  })()"#)
}
fn state(s: &mut Session) -> Result<(String, V)> {
    let mut data=s.evaluate(r#"(async()=>{let r=await fetch('/api/state',{mode:'same-origin',credentials:'same-origin',cache:'no-store',headers:{'X-Handoff-Role':'outgoing'}});return {status:r.status,doc:await r.json()}})()"#)?;
    check(data["status"] == 200, "無法核對隔離的工作站資料")?;
    let doc = &mut data["doc"];
    let cases = doc["cases"].as_object_mut().ok_or("缺少床位資料")?;
    check(cases.len() == 13, "應有全部 13 床")?;
    let case = cases.remove(ID).ok_or("缺少 DEMO-01")?;
    let revs = doc["revisions"].as_object_mut().ok_or("缺少床位修訂號")?;
    check(revs.len() == 13 && revs.remove(ID).is_some(), "修訂號不符")?;
    Ok((hash(&json!([doc["cases"], doc["revisions"]]))?, case))
}
fn signed_id(x: &str) -> bool {
    x.len() == 32 && x.bytes().all(|b| b.is_ascii_hexdigit())
}
fn source(case: &V) -> Result<String> {
    let list = case["sources"].as_array().ok_or("無來源")?;
    let mut found = list
        .iter()
        .filter(|s| s["id"] == SOURCE && s["caseId"] == ID && s["version"] == "v1.0");
    let p = found.next().ok_or("找不到 DEMO-01-P2 v1.0")?;
    check(found.next().is_none(), "P2 有多重版本")?;
    let text = p["fields"]
        .as_array()
        .ok_or("P2 原件缺失")?
        .iter()
        .find(|f| f["label"] == "本班病況")
        .and_then(|f| f["text"].as_str())
        .ok_or("本班病況原文缺失")?;
    check(text == SOURCE_TEXT, "原始文字已變更，不能沿用既有驗收標準")?;
    Ok(text.to_string())
}
pub fn valid_steps(records: &[V]) -> bool {
    records.len() == STEPS.len() && records.iter().zip(STEPS).all(|(r, k)| r["step"] == k)
}
struct Fallback<'a> {
    s: &'a mut Session,
    k: &'a Size,
    r: &'a mut Report,
    station: &'a mut Station,
    permit: &'a OptIn,
    out: &'a Path,
    shots: Vec<V>,
    steps: Vec<V>,
}
impl Fallback<'_> {
    fn step(&mut self, key: &str, obs: V) -> Result<()> {
        check(STEPS.get(self.steps.len()) == Some(&key), "步驟順序錯誤")?;
        self.r.progress_event(
            json!({"step":key,"engine":self.s.engine,"profile":self.k.label,"details":obs}),
        )?;
        self.steps.push(json!({"step":key,"observed":obs}));
        println!("{} {key}", self.s.engine);
        Ok(())
    }
    fn shot(&mut self, name: &str) -> Result<()> {
        let v = self.r.shot(self.s, self.k, name, false, true)?;
        self.shots.push(v);
        Ok(())
    }
    fn save(&mut self) -> Result<()> {
        self.s.wait_for("!document.querySelector('[data-save-draft]').disabled && document.querySelector('.nd-feedback').textContent.includes('已儲存')","完成暫存並驗證")?;
        self.s.settle(110)
    }
    fn assertions(&mut self, run: &str, other: &str, original: &str, filled: bool) -> Result<V> {
        let ui = values(self.s)?;
        ui_matches(&ui, run, original, filled)?;
        let (peer, case) = state(self.s)?;
        check(
            other == peer && source(&case)? == original,
            "其餘 12 床或原始病況有變動",
        )?;
        guard(&case, original, run, filled)?;
        Ok(
            json!({"runId":run,"case":ID,"source":SOURCE,"sText":ui["fields"][1],"originalButtonDisabled":ui["disabled"],"otherBlank":4,
       "checks":case["checks"],"published":case["versions"],"approveDisabled":ui["approveDisabled"],"signatureEmpty":ui["entry"]=="",
       "otherTwelveUnchanged":true,"storageSha256":hash(&case["draft"])?}),
        )
    }

    fn scenario(&mut self) -> Result<()> {
        self.s
            .context(self.k.device(), self.k.dpr, self.k.width, self.k.height)?;
        self.s.observe_touches()?;
        self.s.login(false)?;
        self.s.go("/intake?bed=DEMO-01")?;
        self.s.wait("a[data-intake-written]")?;
        check(
            self.s
                .count("[data-intake-form=start] [name=consent]:not(:checked)")?
                == 1,
            "書面路徑不可預勾錄音同意",
        )?;
        self.s.tap("a[data-intake-written]")?;
        self.s
            .wait("#handoff-check [data-check=h1]:enabled:not(:checked)")?;
        self.s.ready()?;
        self.s.wait_for("location.pathname==='/case/DEMO-01' && location.hash==='#handoff-check' && document.body.dataset.case==='DEMO-01'","書面案例 H1")?;
        let (peer, case) = state(self.s)?;
        let original = source(&case)?;
        check(
            case["phase"] == "prepare"
                && case["versions"] == json!([])
                && case["checks"] == json!([]),
            "操作前必須是新建且未簽認的合成資料",
        )?;
        let meta = json!({"case":ID,"source":SOURCE,"p2":original,"beforeCaseSha256":hash(&case)?,"otherCasesSha256":peer,"created":epoch()});
        fs::write(
            self.out.join("before.json"),
            serde_json::to_vec_pretty(&meta)?,
        )?;
        self.s.center("#handoff-check [data-check=h1]")?;
        self.s.tap("#handoff-check label:has([data-check=h1])")?;
        self.s.wait("#handoff-check [data-act=model]:enabled")?;
        self.s.center("[data-act=model]")?;
        let choice=self.s.evaluate("(()=>{let b=document.querySelector('#handoff-check [data-act=model]');return [b.name,b.value,b.form.getAttribute('action'),b.form.querySelector('[name=confirmed]').checked,b.form.querySelector('[name=unattended]').checked]})()")?;
        check(
            choice == json!(["action", "model", "/case/DEMO-01/action", true, false]),
            "必須是 DEMO-01、已核對 H1、未選其他模式",
        )?;
        self.shot("01-written-h1")?;
        self.step("written", meta)?;
        self.station.verify()?;
        check(self.s.observed_trials().is_empty(), "已送出過一次")?;
        fs::write(
            self.out.join("launch.json"),
            serde_json::to_vec_pretty(
                &json!({"case":ID,"mode":"model","doNotResubmit":true,"timestamp":epoch()}),
            )?,
        )?;
        let start = epoch();
        self.s.one_trial(self.permit, ID)?;
        let end = epoch();
        let (peer_now, case) = state(self.s)?;
        check(
            peer_now == peer && self.s.observed_trials() == [ID],
            "同一場次只可送出一次 DEMO-01",
        )?;
        let round = &case["details"]["round"];
        let run = round["id"].as_str().ok_or("未取得起草回合編號")?;
        check(signed_id(run), "回合識別格式不符")?;
        let result = json!({"case":ID,"prompt":round["prompt"],"model":round["model"],"status":round["status"],"runId":run,
      "modelRaw":round["raw"],"outputTokens":round["output_tokens"],"inputTokens":round["input_tokens"],"serviceMs":round["generation_ms"],
      "elapsedMs":end.saturating_sub(start),"countedInScore":false,"requests":self.s.observed_trials()});
        fs::write(
            self.out.join("response.json"),
            serde_json::to_vec_pretty(&result)?,
        )?;
        self.step("model-once", result)?;
        guard(&case, &original, run, false)?;
        self.s.wait("[data-use-original]")?;
        self.s.wait("[data-use-original]:enabled")?;
        let check_before = self.assertions(run, &peer, &original, false)?;
        self.s.center("#handoff-editor")?;
        self.shot("02-manual-h2")?;
        self.step("manual-and-empty", check_before)?;
        let selector = if self.s.count("#raw-model:has([data-use-original])")? > 0 {
            "#raw-model"
        } else {
            "details:has([data-use-original])"
        };
        check(self.s.count(selector)? == 1, "原句比對應歸屬唯一的 details")?;
        if self.s.count(&format!("{selector}[open]"))? == 0 {
            let summary = format!("{selector} > summary");
            self.s.center(&summary)?;
            self.s.tap(&summary)?;
        }
        self.s
            .wait(&format!("{selector}[open] [data-use-original]"))?;
        let proof=self.s.evaluate(r#"(()=>{
    const button=document.querySelector('[data-use-original]'), panel=button.closest('details');
    return {text:button.innerText,caseId:button.dataset.originalCase,line:button.dataset.useOriginal,open:panel.open,disclosure:panel.dataset.panel,
    original:panel.querySelectorAll('pre')[0]?.textContent,raw:panel.querySelectorAll('pre')[1]?.textContent,
    containsCurrentPrompt:panel.textContent.includes('PHI-QUOTE-1.3')};
   })()"#)?;
        check(
            proof["text"] == "把已核對原文帶入 S 欄"
                && proof["caseId"] == ID
                && proof["open"] == true
                && proof["original"] == original
                && proof["raw"] == round["raw"]
                && proof["containsCurrentPrompt"] == true
                && proof["line"]
                    .as_str()
                    .is_some_and(|line| allow_unmodified(&original, line)),
            "展開的兩份文件、引用或識別碼不符",
        )?;
        self.s.center(&format!("{selector} pre:last-of-type"))?;
        self.shot("03-blocked-vs-original")?;
        self.step("compare-original", proof)?;
        self.s.center(ACTION)?;
        self.s.tap(ACTION)?;
        self.save()?;
        let result = self.assertions(run, &peer, &original, true)?;
        self.s.center("textarea[data-isbar-field=S]")?;
        self.shot("04-original-only-s")?;
        self.s.center(ACTION)?;
        self.shot("05-no-overwrite")?;
        self.step("transfer-source", result)?;
        for (key, filled) in [("undo", false), ("redo", true)] {
            let button = format!("[data-draft={key}]");
            self.s.wait(&format!("{button}:enabled"))?;
            self.s.center(&button)?;
            self.s.tap(&button)?;
            self.save()?;
            let result = self.assertions(run, &peer, &original, filled)?;
            self.s.center("textarea[data-isbar-field=S]")?;
            self.shot(&format!("06-{key}"))?;
            self.step(key, result)?;
        }
        self.s.reload()?;
        self.s
            .wait("#handoff-editor textarea[data-isbar-field=S]")?;
        self.s.settle(145)?;
        let last = self.assertions(run, &peer, &original, true)?;
        self.s.center("textarea[data-isbar-field=S]")?;
        self.shot("07-after-reload")?;
        self.s.center("[data-act=approve]")?;
        self.shot("08-review-still-needed")?;
        self.step("reload", last)?;
        let (other, current) = state(self.s)?;
        check(
            other == peer && self.s.observed_trials() == [ID] && valid_steps(&self.steps),
            "檢查步驟未結束或操作次數不符",
        )?;
        let after = json!({"case":ID,"source":SOURCE,"original":source(&current)?,"otherCasesSha256":other,"runId":run,"requests":self.s.observed_trials(),
       "draftSha256":hash(&current["draft"])?,"published":current["versions"].as_array().map(Vec::len),"accepted":!current["acceptedAt"].is_null(),"reviewCount":current["checks"].as_array().map(Vec::len)});
        fs::write(
            self.out.join("after.json"),
            serde_json::to_vec_pretty(&after)?,
        )?;
        Ok(())
    }
    fn run(&mut self) -> Result<()> {
        let mut errors = vec![];
        if let Err(e) = self.scenario() {
            let label = STEPS.get(self.steps.len()).copied().unwrap_or("readback");
            let reason = format!("{label}: {e}");
            eprintln!("{reason}");
            errors.push(reason);
            if let Ok(pic) = self
                .r
                .shot(self.s, self.k, "fallback-observed", true, false)
            {
                if !pic.is_null() {
                    self.shots.push(pic);
                }
            }
        }
        self.r.push(json!({"engine":self.s.engine,"kind":"fallback1","case":ID,"profile":self.k.label,"width":self.k.width,"height":self.k.height,
       "captures":self.shots,"steps":self.steps,"requests":self.s.observed_trials(),"countedInScore":false,"problems":errors}))?;
        self.r.progress()
    }
}
pub fn run(site: &Path, out: &Path, port: u16, engines: &[&str], approval: &str) -> Result<()> {
    let permit = live::fallback_permission(approval, engines)?;
    let site = site.canonicalize()?;
    check(
        (site.starts_with(std::env::temp_dir().canonicalize()?)
            || site.starts_with("/private/tmp")
            || site.starts_with("/tmp"))
            && !site.join("本機資料").exists(),
        "限無真實資料的臨時工作站複本",
    )?;
    let assets = live::records(&site)?;
    let k = matrix()
        .into_iter()
        .find(|k| k.label == "air11-P")
        .ok_or("找不到平板試驗尺寸")?;
    let mut report = Report::new(
        out,
        "all",
        json!({"mode":"fallback1","engines":engines,"scope":"isolated-synthetic-once","hashes":assets,"countedInScore":false,"limit":1}),
    )?;
    report.expected = 1;
    report.progress()?;
    let attempt = (|| -> Result<()> {
        let mut site_instance = Station::start(&site, port)?;
        check(site_instance.version == "4.2.1", "必須是 4.2.1 獨立實例")?;
        report.version(&site_instance.version)?;
        let mut s = Session::launch(engines[0], port)?;
        Fallback {
            s: &mut s,
            k: &k,
            r: &mut report,
            station: &mut site_instance,
            permit: &permit,
            out,
            steps: vec![],
            shots: vec![],
        }
        .run()?;
        report.trace(s.close()?);
        site_instance.verify()?;
        check(live::records(&site)? == assets, "測試引擎或首次原件有變動")?;
        Ok(())
    })();
    report.finish(attempt.err().map(|e| e.to_string()))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn correct_source_only() {
        let line = format!("本班病況　{SOURCE_TEXT}{SOURCE_TAG}");
        assert!(allow_unmodified(SOURCE_TEXT, &line));
        assert!(!allow_unmodified(
            SOURCE_TEXT,
            &line.replace("白痰", "白痠")
        ));
        assert!(!allow_unmodified(
            SOURCE_TEXT,
            &line.replace(SOURCE_TAG, "")
        ));
        assert!(!allow_unmodified(
            SOURCE_TEXT,
            &line.replace("DEMO-01", "DEMO-02")
        ));
        assert!(!allow_unmodified(SOURCE_TEXT, &format!("{line}　已簽認")));
    }
    #[test]
    fn synthetic_identifiers() {
        assert!(signed_id("abcdef0123456789abcdef0123456789"));
        assert!(!signed_id("DEMO-01"));
        assert!(!signed_id(""));
    }
}
