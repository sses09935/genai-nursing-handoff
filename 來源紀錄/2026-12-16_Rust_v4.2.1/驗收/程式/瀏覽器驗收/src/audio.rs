//! 只檢查內建合成教材。經勾選後送出 action=show 瀏覽先前結果。
//! 不建立媒體來源、不執行模型、不上傳檔案，也不播放有聲音的內容。
use crate::{
    driver::{decode64, Result, Session},
    report::Report,
    sizes::Size,
    station::{assets, Station},
};
use serde_json::{json, Value as V};
use sha2::{Digest, Sha256};
use std::path::Path;

const REPORT: &str = "[data-audio-lab=report]";
fn require(yes: bool, what: &str) -> Result<()> {
    if yes {
        Ok(())
    } else {
        Err(format!("語音展示核對失敗：{what}").into())
    }
}
pub fn entry(s: &mut Session) -> Result<()> {
    s.wait("[data-audio-lab=consent] [data-audio-show]")?;
    require(s.count("[data-audio-row],[data-audio-result],[data-audio-player],audio,[data-audio-retry],[data-audio-live],input[type=file]")?==0,"未同意前不得呈現報表或播放器")?;
    require(
        s.count("[data-audio-show] [name=consent]:required:not(:checked)")? == 1
            && s.count("[data-audio-show] [name=action][value=show]")? == 1,
        "同意狀態及檢視動作",
    )?;
    Ok(())
}
pub fn reveal(s: &mut Session) -> Result<()> {
    entry(s)?;
    s.tap("[data-audio-show] label:has([name=consent])")?;
    require(
        s.count("[data-audio-show] input[name=consent]:checked")? == 1,
        "未成功勾選示範同意",
    )?;
    s.tap("[data-audio-show] button[type=submit]")?;
    s.wait(REPORT)?;
    s.ready()?;
    s.settle(120)?;
    require(s.count("[data-audio-live],[data-audio-live-result],input[type=file],[data-audio-retry] input[name=consent]:checked")?==0,"查看報表不應觸發重測或啟用上傳")?;
    Ok(())
}
fn check_wav(data: &[u8]) -> bool {
    data.len() >= 44
        && data.get(..4) == Some(b"RIFF")
        && data.get(8..12) == Some(b"WAVE")
        && data.windows(4).any(|w| w == b"fmt ")
        && data.windows(4).any(|w| w == b"data")
}
pub fn state(s: &mut Session, decode: bool) -> Result<V> {
    let sample=s.evaluate(r#"(()=>{
 const rows=[...document.querySelectorAll('[data-audio-row]')];
 const str=(e,sel)=>e.querySelector(sel)?.textContent.trim();
 return {matched:str(document,'[data-audio-matched]'),models:str(document,'#al-models')??'',
  available:[...document.querySelectorAll('[data-audio-player]')].length,
  retry:document.querySelectorAll('[data-audio-retry]').length,
  rows:rows.map(e=>({
    id:e.dataset.audioRow,reference:str(e,'[data-audio-reference]'),result:str(e,'[data-audio-result]'),
    match:e.querySelector('[data-audio-match]')?.dataset.audioMatch,
    sha:str(e,'[data-audio-proof] code'),review:!!e.querySelector('[data-audio-review]'),diff:!!e.querySelector('[data-audio-diff]'),
    player:e.querySelector('[data-audio-player]')?.dataset.audioPlayer,
    inline:e.querySelector('[data-audio-player]')?.getAttribute('src')?.startsWith('data:audio/wav;base64,')??false,
    intake:e.querySelector('a[href^="/intake?bed="]')?.getAttribute('href')
  }))};
})()"#)?;
    let rows = sample["rows"].as_array().ok_or("缺少逐句結果")?;
    require(
        rows.len() == 6 && sample["available"].as_u64().is_some_and(|n| n <= 6),
        "應有六句合成腳本報表",
    )?;
    let mut observed = vec![];
    let mut matched = 0;
    for (i, row) in rows.iter().enumerate() {
        let key = format!("T{:02}", i + 1);
        require(
            row["id"] == key
                && row["reference"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s != "未提供腳本")
                && row["result"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s != "尚無轉寫結果")
                && row["review"] == true
                && row["diff"] == true
                && matches!(row["match"].as_str(), Some("true" | "false")),
            "腳本、轉寫、判定與逐句提示",
        )?;
        let hash = row["sha"].as_str().unwrap_or("");
        require(
            hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()),
            "音檔紀錄需完整 SHA-256",
        )?;
        if row["match"] == "true" {
            matched += 1
        }
        if row["player"].is_null() {
            continue;
        }
        require(
            row["player"] == key && row["inline"] == true,
            "只可讀取內嵌的合成音訊資料",
        )?;
        if !decode {
            continue;
        }
        let sel = format!("audio[data-audio-player={key}]");
        let src = s.evaluate(&format!(
            "document.querySelector({})?.getAttribute('src')",
            json!(sel)
        ))?;
        let data = decode64(
            src.as_str()
                .and_then(|u| u.strip_prefix("data:audio/wav;base64,"))
                .ok_or("非 WAV")?,
        )?;
        require(
            check_wav(&data) && format!("{:x}", Sha256::digest(&data)).eq_ignore_ascii_case(hash),
            "播放器 WAV 與公開雜湊不相符",
        )?;
        let props=s.evaluate(&format!(r#"(async()=>{{
       const m=document.querySelector({});
       m.muted=true;
       if(m.readyState<2){{
         await new Promise(resolve=>{{
           const done=()=>{{clearTimeout(stop);resolve(true)}};
           const stop=setTimeout(done,9000);
           m.addEventListener('loadeddata',done,{{once:true}});
           m.addEventListener('error',done,{{once:true}});
           m.preload='auto';m.load();
         }});
       }}
       return {{ready:m.readyState,duration:m.duration,error:m.error?.code??0,muted:m.muted,paused:m.paused}};
   }})()"#,json!(sel)))?;
        require(
            props["ready"].as_u64().is_some_and(|n| n >= 2)
                && props["duration"].as_f64().is_some_and(|x| x > 0.)
                && props["error"] == 0
                && props["paused"] == true
                && props["muted"] == true,
            &format!("靜音載入 {key} 失敗 {props}"),
        )?;
        observed.push(json!({"id":key,"bytes":data.len(),"sha256":hash,"media":props}));
    }
    require(
        sample["matched"] == format!("{matched}／6 句"),
        "呈現的相符數和逐句狀態不同步",
    )?;
    Ok(
        json!({"segments":6,"matched":matched,"playable":sample["available"],"hashAndDecodeChecks":observed,"offeredRetry":sample["retry"],"liveRetry":false,"microphone":false}),
    )
}
pub fn effects(s: &mut Session) -> Result<V> {
    if s.count("[data-audio-effects]")? == 0 {
        return Ok(json!({"available":false}));
    }
    if s.count("[data-audio-effects][open]")? == 0 {
        s.center("[data-audio-effects] summary")?;
        s.tap("[data-audio-effects] summary")?;
        s.wait("[data-audio-effects][open]")?;
        s.settle(100)?;
    }
    let effects=s.evaluate(r##"Array.from(document.querySelectorAll('[data-audio-effect]'),e=>({id:e.dataset.audioEffect,
       known:e.querySelector('[data-audio-known]')?.innerText?.trim().length,
       corrected:e.querySelector('[data-audio-corrected]')?.innerText?.trim().length,
       links:[...e.querySelectorAll('a[href^="#al-T"]')].map(a=>[a.hash,!!document.getElementById(a.hash.slice(1))])}))"##)?;
    let items = effects.as_array().ok_or("影響列格式不符")?;
    if !items.is_empty() {
        require(items.len() == 3, "語音實測影響列不完整")?;
        for (id, item) in ["G01", "G09", "G10"].iter().zip(items) {
            require(
                item["id"] == *id
                    && item["known"].as_u64().is_some_and(|n| n > 0)
                    && item["corrected"].as_u64().is_some_and(|n| n > 0)
                    && item["links"]
                        .as_array()
                        .is_some_and(|ls| !ls.is_empty() && ls.iter().all(|a| a[1] == true)),
                "交班前後摘要與句碼連結需逐一對應",
            )?;
        }
    }
    Ok(json!({"available":!items.is_empty(),"effects":effects}))
}
fn exercise(s: &mut Session, r: &mut Report, k: &Size, pics: &mut Vec<V>) -> Result<V> {
    s.context(k.device(), k.dpr, k.width, k.height)?;
    s.observe_touches()?;
    s.login(false)?;
    s.go("/audio-lab")?;
    entry(s)?;
    pics.push(r.shot(s, k, "audio-consent", false, true)?);
    let before = s.pin_document()?;
    s.tap("[data-audio-show] button[type=submit]")?;
    s.settle(100)?;
    require(s.unchanged_document(&before)?, "未勾選便跳到結果頁")?;
    reveal(s)?;
    let mut info = state(s, true)?;
    pics.push(r.shot(s, k, "audio-report", false, true)?);
    info["impact"] = effects(s)?;
    if info["impact"]["available"] == true {
        s.center("[data-audio-effect=G09]")?;
        pics.push(r.shot(s, k, "audio-impact", false, true)?);
    }
    s.center("[data-audio-row=T01] [data-audio-review]")?;
    pics.push(r.shot(s, k, "audio-segment", false, true)?);
    let diff = "details[data-audio-diff] summary";
    if s.count(diff)? > 0 {
        s.center(diff)?;
        s.tap(diff)?;
        s.wait("details[data-audio-diff][open]")?;
        pics.push(r.shot(s, k, "audio-difference", false, true)?);
        info["differenceOpened"] = json!(true);
    }
    s.center("[data-audio-proof] summary")?;
    s.tap("[data-audio-proof] summary")?;
    s.wait("[data-audio-proof][open]")?;
    pics.push(r.shot(s, k, "audio-proof", false, true)?);
    s.tap(".al-back")?;
    s.wait("[data-audio-lab=consent]")?;
    s.ready()?;
    entry(s)?;
    info["returnToConsent"] = json!(true);
    info["touchStarts"] = s.evaluate("Number(sessionStorage.getItem('qaTouches')||0)")?;
    require(
        info["touchStarts"].as_u64().is_some_and(|n| n > 0),
        "未收到觸控輸入",
    )?;
    Ok(info)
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
    let mut report = Report::new(
        out,
        shots,
        json!({"mode":"audio","device":device,"engines":engines,"hashes":hashes,"shots":shots,"input":"built-in synthetic only","allowedAction":"show"}),
    )?;
    report.expected = engines.len() * profiles.len();
    report.progress()?;
    let sessions = (|| -> Result<()> {
        for name in engines {
            for k in &profiles {
                let mut station = Station::start(site, port)?;
                report.version(&station.version)?;
                let mut s = Session::launch(name, port)?;
                let mut pics = vec![];
                let mut errors = vec![];
                let obs = match exercise(&mut s, &mut report, k, &mut pics) {
                    Ok(v) => v,
                    Err(e) => {
                        let msg = format!("{name} {} {e}", k.label);
                        eprintln!("{msg}");
                        errors.push(msg);
                        if let Ok(image) = report.shot(&mut s, k, "audio-failed", true, false) {
                            pics.push(image)
                        }
                        V::Null
                    }
                };
                pics.retain(|v| v.is_string());
                report.push(json!({"kind":"audio","engine":name,"profile":k.label,"width":k.width,"height":k.height,"details":obs,"captures":pics,"problems":errors}))?;
                report.trace(s.close()?);
                report.progress()?;
                station.verify()?;
            }
        }
        require(assets(site)? == hashes, "測試期間站台變更")
    })();
    report.finish(sessions.err().map(|e| e.to_string()))
}
