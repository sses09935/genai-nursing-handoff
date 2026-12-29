//! 另行選用的三次實際單題驗證。預設的版面、輸入、互測和語音讀回均不會使用本模組。
//! 不修改站台資料，不使用外部模型。任何單次請求出錯均不重送。
use crate::{
    audio,
    driver::{Result, Session},
    peer,
    report::Report,
    sizes::{matrix, Size},
    station::{assets, digest, epoch, Station},
};
use serde_json::{json, Value as V};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

pub(crate) const PLAN: [&str; 3] = ["T01", "G01", "G09"];
pub(crate) struct OptIn(&'static [&'static str]);
impl OptIn {
    pub(crate) fn allowed(&self, id: &str, already: &[String]) -> bool {
        self.0.get(already.len()) == Some(&id)
            && already
                .iter()
                .zip(self.0)
                .all(|(actual, expected)| actual == expected)
    }
}
pub(crate) fn fallback_permission(token: &str, engines: &[&str]) -> Result<OptIn> {
    if token != "DEMO-01-B-ONCE" || engines.len() != 1 || !matches!(engines[0], "chrome" | "webkit")
    {
        return Err(
            "僅在已明確同意時執行一次 DEMO-01 模式 B 的臨時工作站驗收，必須指定單一引擎".into(),
        );
    }
    Ok(OptIn(&["DEMO-01"]))
}
const CONFIRM: &str = "T01-G01-G09-ONCE";
fn require(ok: bool, why: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(format!("三筆專用驗收中止：{why}").into())
    }
}
fn authorize(token: &str, engines: &[&str]) -> Result<OptIn> {
    require(
        token == CONFIRM && engines.len() == 1 && matches!(engines[0], "webkit" | "chrome"),
        "僅可明確授權單一引擎且每筆僅一次",
    )?;
    Ok(OptIn(&PLAN))
}
pub(crate) fn hash(content: &V) -> Result<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(content)?)
    ))
}
pub(crate) fn records(site: &Path) -> Result<V> {
    let mut files = assets(site)?;
    for file in [
        "evidence/week15/audio.json",
        "evidence/week15/report.json",
        "evidence/week15/input.json",
        "evidence/week15/reference.json",
        "runtime/darwin-arm64/handoff-transcribe",
        "runtime/darwin-arm64/handoff-inference",
    ] {
        let f = site.join(file);
        require(
            f.is_file() && f.canonicalize()?.starts_with(site),
            "缺少本機固定題組、首輪原件或模型執行檔",
        )?;
        files[file] = json!(digest(&f)?);
    }
    Ok(files)
}
fn bed_state(s: &mut Session) -> Result<String> {
    let state=s.evaluate(r#"(async()=>{const r=await fetch('/api/state',{mode:'same-origin',credentials:'same-origin',cache:'no-store',headers:{'X-Handoff-Role':'outgoing'}});return {status:r.status,doc:await r.json()};})()"#)?;
    require(
        state["status"] == 200
            && state["doc"]["cases"]
                .as_object()
                .is_some_and(|v| v.len() == 13)
            && state["doc"]["revisions"]
                .as_object()
                .is_some_and(|v| v.len() == 13),
        "無法核對 13 床及其修訂號",
    )?;
    hash(&state["doc"])
}
fn batch(s: &mut Session) -> Result<V> {
    let data=s.evaluate(r#"(async()=>{const r=await fetch('/admin/golden/export.json',{mode:'same-origin',credentials:'same-origin',cache:'no-store'});return {status:r.status,doc:await r.json().catch(()=>null)};})()"#)?;
    let count = data["doc"]["trials"].as_array().map_or(0, |r| r.len());
    require(
        (data["status"] == 200 && count == 42) || (data["status"] == 503 && count == 0),
        "黃金原件數目或狀態異常",
    )?;
    Ok(json!({"status":data["status"],"trials":count,"contentSha256":hash(&data["doc"])?}))
}
fn speech_state(s: &mut Session) -> Result<String> {
    let rows=s.evaluate(r#"Array.from(document.querySelectorAll('[data-audio-row]'),e=>[e.dataset.audioRow,e.querySelector('[data-audio-reference]')?.textContent,e.querySelector('[data-audio-result]')?.textContent,e.querySelector('[data-audio-proof] code')?.textContent,e.querySelector('[data-audio-match]')?.getAttribute('data-audio-match')])"#)?;
    require(
        rows.as_array().is_some_and(|r| r.len() == 6),
        "語音初測原件須包含六筆",
    )?;
    hash(&rows)
}
fn approve(s: &mut Session, sel: &str) -> Result<()> {
    let checkbox = format!("{sel} input[name=consent][value=yes]");
    require(
        s.count(&format!("{checkbox}[required]:not(:checked)"))? == 1,
        "需要未勾選、僅本次的明確確認框",
    )?;
    let action = format!("{sel} label:has(input[name=consent])");
    s.center(&action)?;
    s.tap(&action)?;
    require(
        s.count(&format!("{checkbox}:checked"))? == 1,
        "未取得畫面同意",
    )?;
    s.center(&format!("{sel} button[type=submit]"))
}
fn exercise(
    station: &mut Station,
    s: &mut Session,
    r: &mut Report,
    k: &Size,
    permit: &OptIn,
    out: &Path,
) -> Result<()> {
    s.context(k.device(), k.dpr, k.width, k.height)?;
    s.observe_touches()?;
    s.login(false)?;
    let original = bed_state(s)?;
    s.go("/audio-lab")?;
    audio::reveal(s)?;
    let first = audio::state(s, true)?;
    require(
        first["playable"] == 6
            && first["hashAndDecodeChecks"][0]["id"] == "T01"
            && s.count("[data-audio-retry=T01]")? == 1,
        "T01 的初次語音或執行環境尚未就緒",
    )?;
    let speech = speech_state(s)?;
    s.login(true)?;
    s.go("/admin/golden?section=blind")?;
    peer::blind(s)?;
    let trials = batch(s)?;
    let baseline = json!({"phase":"baseline","recordedAt":epoch(),"caseStateSha256":original,"speechRowsSha256":speech,"batch":trials,"speechMatched":first["matched"],"t01Sha256":first["hashAndDecodeChecks"][0]["sha256"]});
    fs::write(
        out.join("before.json"),
        serde_json::to_vec_pretty(&baseline)?,
    )?;
    let mut problems = vec![];
    for (idx, id) in PLAN.into_iter().enumerate() {
        let audio = id == "T01";
        let sel = if audio {
            s.go("/audio-lab")?;
            audio::reveal(s)?;
            require(speech_state(s)? == speech, "首輪語音在確認前已有變更")?;
            String::from("[data-audio-retry=T01]")
        } else {
            s.go("/admin/golden?section=blind")?;
            peer::blind(s)?;
            format!("[data-golden-run={id}]")
        };
        require(station.verify()? == "4.2.1", "站台版本或資料目錄不符")?;
        require(s.observed_trials().len() == idx, "重測次數已與計畫不同")?;
        approve(s, &sel)?;
        let armed = r.shot(s, k, &format!("live-{id}-confirm"), false, true)?;
        r.progress_event(
            json!({"event":"confirmed-local-form","id":id,"index":idx+1,"atMs":epoch()}),
        )?;
        station.verify()?;
        let start = epoch();
        println!("單次驗收 {id} 送出，禁止自動重送");
        let res = s.one_trial(permit, id);
        if let Err(e) = res {
            r.progress_event(json!({"event":"interrupted","id":id,"submitted":s.observed_trials(),"error":e.to_string(),"atMs":epoch()}))?;
            return Err(e);
        }
        let returned = epoch();
        let (result, valid) = if audio {
            s.center("[data-audio-live]")?;
            let obs=s.evaluate(r#"(()=>{const a=document.querySelector('[data-audio-live]');const b=document.querySelector('[data-audio-row=T01]');return {label:a.querySelector('h2')?.innerText,current:a.querySelector('[data-audio-live-result=T01]')?.innerText,matched:a.querySelector('[data-audio-match]')?.getAttribute('data-audio-match'),sameHashDisplayed:a.innerText.includes('SHA-256'),timing:a.querySelector('.al-line + p')?.innerText,sameReference:a.querySelector('[data-audio-reference=T01]')?.innerText===b.querySelector('[data-audio-reference=T01]')?.innerText,alert:a.querySelector('[role=alert]')?.innerText};})()"#)?;
            let valid = obs["sameReference"] == true
                && obs["sameHashDisplayed"] == true
                && obs["current"].as_str().is_some_and(|x| !x.is_empty())
                && obs["alert"].is_null()
                && speech_state(s)? == speech;
            (obs, valid)
        } else {
            s.center("[data-golden-current]")?;
            let obs=s.evaluate(r#"(()=>{const p=document.querySelector('[data-golden-current]');return {label:p.querySelector('h2')?.innerText,badges:[...p.querySelectorAll('.g15-badge')].map(e=>e.innerText.trim()),timing:p.querySelector('.g15-line .g15-caption')?.innerText,observed:p.querySelector('[data-golden-output] .g15-text')?.innerText,raw:p.querySelector('[data-golden-raw]')?.innerText,registered:[...p.querySelectorAll('.g15-facts dd')].map(e=>e.innerText.trim()).at(-1),answers:document.querySelectorAll('[data-golden-reference],[data-golden-grade],[data-golden-trial]').length};})()"#)?;
            let alias = if id == "G01" { "題卡 A" } else { "題卡 B" };
            let valid = obs["label"].as_str().is_some_and(|t| t.contains(alias))
                && obs["badges"]
                    .as_array()
                    .is_some_and(|v| v.iter().any(|x| x == "模型已回覆"))
                && obs["registered"] == "未登錄"
                && obs["answers"] == 0
                && obs["raw"]
                    .as_str()
                    .is_some_and(|t| !t.trim().is_empty() && !t.contains("未取得原始回覆"))
                && obs["observed"]
                    .as_str()
                    .is_some_and(|t| !t.trim().is_empty());
            (obs, valid)
        };
        let same = bed_state(s)? == original;
        let untouched = batch(s)? == trials;
        let pass = valid && same && untouched && s.observed_trials().len() == idx + 1;
        let issues = if pass {
            vec![]
        } else {
            vec![format!("{id} 回應或原件保持檢查未通過")]
        };
        let picture = r.shot(s, k, &format!("live-{id}-result"), !pass, true)?;
        r.push(json!({"kind":"live3","page":id,"engine":s.engine,"profile":k.label,"width":k.width,"height":k.height,
    "startEpochMs":start,"responseEpochMs":returned,"wallMs":returned.saturating_sub(start),"details":result,"unchangedCaseState":same,"unchangedBatch":untouched,
    "files":[armed,picture],"problems":issues,"countedInScore":false}))?;
        r.progress_event(json!({"event":"response","id":id,"index":idx+1,"observed":s.observed_trials(),"valid":valid,"unchangedCaseState":same,"unchangedBatch":untouched}))?;
        r.progress()?;
        if !pass {
            problems.push(id);
        }
        require(same && untouched, "站台進度或黃金原件變更")?;
    }
    require(s.observed_trials() == PLAN, "實際程式送出次數不符")?;
    s.go("/audio-lab")?;
    audio::reveal(s)?;
    let done = json!({"phase":"after","recordedAt":epoch(),"caseStateSha256":bed_state(s)?,"speechRowsSha256":speech_state(s)?,"batch":batch(s)?,"requests":s.observed_trials()});
    fs::write(out.join("after.json"), serde_json::to_vec_pretty(&done)?)?;
    require(
        done["caseStateSha256"] == original
            && done["speechRowsSha256"] == speech
            && done["batch"] == trials,
        "原件與交班進度應不變",
    )?;
    require(
        problems.is_empty(),
        &format!("下列模型狀態需核對 {problems:?}"),
    )
}
pub fn run(site: &Path, out: &Path, port: u16, engines: &[&str], approval: &str) -> Result<()> {
    let permit = authorize(approval, engines)?;
    let site = site.canonicalize()?;
    let temp = std::env::temp_dir().canonicalize()?;
    require(
        site.starts_with(&temp) || site.starts_with("/private/tmp") || site.starts_with("/tmp"),
        "限專用臨時工作站副本",
    )?;
    require(
        !site.join("本機資料").exists(),
        "不可包含原使用者的工作站進度",
    )?;
    let hashes = records(&site)?;
    let mut r = Report::new(
        out,
        "all",
        json!({"mode":"live3","scope":"isolated-synthetic-once","hashes":hashes,"engines":engines,"requested":PLAN,"countedInScore":false}),
    )?;
    r.expected = 3;
    r.progress()?;
    let attempt = (|| -> Result<()> {
        let mut station = Station::start(&site, port)?;
        require(station.version == "4.2.1", "版本應為 4.2.1")?;
        r.version(&station.version)?;
        let k = matrix()
            .into_iter()
            .find(|k| k.label == "air11-P")
            .ok_or("缺少平板設定")?;
        let mut s = Session::launch(engines[0], port)?;
        let trial = exercise(&mut station, &mut s, &mut r, &k, &permit, out);
        let actual = s.close()?;
        r.trace(actual);
        require(records(&site)? == hashes, "原始檔與離線首測實體資料有變更")?;
        trial
    })();
    r.finish(attempt.err().map(|e| e.to_string()))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opt_in_rejects_implicit_or_multiple() {
        assert!(authorize("", &["chrome"]).is_err());
        assert!(authorize(CONFIRM, &["webkit", "chrome"]).is_err());
        assert!(authorize("all", &["webkit"]).is_err());
        assert!(authorize(CONFIRM, &["webkit"]).is_ok());
    }
}
