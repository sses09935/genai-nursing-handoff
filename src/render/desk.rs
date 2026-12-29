//! Teaching administration. Bed state, frozen evidence and browser notes
//! have different lifetimes and must not be counted as the same work.
use super::{e, quality, shell, triage};
use crate::{CaseState, Portal, Role};
use serde_json::{json, Value};

fn progress() -> &'static str {
    r#"<section class="desk-work" id="local-work" aria-labelledby="desk-work-title" data-peer-dashboard>
<header><div><h2 id="desk-work-title">第十五週填表進度</h2>
<p data-progress="status" role="status">讀取這個瀏覽器的本機紀錄中。若未載入，請開啟填表頁確認。</p></div>
<a class="desk-act" href="/admin/golden/peer">繼續填表</a></header>
<dl><div><dt>互測卡</dt><dd data-progress="cards">待讀取</dd></div>
<div><dt>回測紀錄</dt><dd data-progress="recheck">待讀取</dd></div>
<div><dt>治理欄位</dt><dd data-progress="governance">待讀取</dd></div>
<div><dt>出場券</dt><dd data-progress="ticket">待讀取</dd></div></dl>
<p>只計目前瀏覽器的填寫狀態。同學操作須另行查證，課堂網站⑧未連線。切換電腦或瀏覽器時，請用本機進度檔接續。</p>
<nav aria-label="本機作業"><a href="/admin/golden?section=blind">開啟兩題盲測</a>
<a href="/admin/golden/governance">治理與出場券</a>
<a href="/admin/golden/peer#peer-transfer">匯出或載入填表進度</a></nav>
</section>"#
}

/// 答辯時先回一句話，再從這裡開到原件。題目取自課程的提問。
fn asked() -> &'static str {
    r#"<section class="desk-fold" aria-labelledby="desk-asked"><h2 id="desk-asked">主管提問，直接開證據</h2>
<ul class="desk-asked">
<li><b>院長</b><span>省下時間以後，漏掉的事有沒有變多？</span><nav aria-label="院長提問的證據"><a href="/admin/evidence">批次與成效</a><a href="/admin/safety/value">試行與效益</a></nav></li>
<li><b>資訊室主任</b><span>系統停機怎麼交班，補登會不會重複？</span><nav aria-label="資訊室主任提問的證據"><a href="/admin/safety/drill">事故演練與對帳</a></nav></li>
<li><b>法遵與病安主管</b><span>漏掉藥物過敏誰會發現，通報給誰？</span><nav aria-label="法遵與病安主管提問的證據"><a href="/admin/history">擋下紀錄</a><a href="/admin/governance">停用條件與受影響稿件</a></nav></li>
<li><b>第一線主管</b><span>要不要看兩次，新人看不出漏項怎麼辦？</span><nav aria-label="第一線主管提問的證據"><a href="/admin/safety/human">人因盲測</a></nav></li>
<li><b>使用者代表</b><span>家屬問起昨晚的事，怎麼回查和更正？</span><nav aria-label="使用者代表提問的證據"><a href="/admin/triage?filter=all">選床位看原稿</a><a href="/admin/history">撤回與修訂紀錄</a></nav></li>
</ul>
<p>還沒有真人數字的項目會顯示待測，回答時照實說明。</p></section>"#
}

pub(super) fn dashboard(cases: &[CaseState;13]) -> String {
    let report=crate::engine::teaching_report();
    let evidence=quality::summary(report);
    let download=if report["trials"].as_array().is_some_and(|r|r.len()==42) {
        r#"<a href="/admin/quality.json" download data-quality-export>下載驗收摘要</a>"#
    } else {""};
    format!(r##"<div class="desk" data-admin-desk>
<nav aria-label="教學管理快捷操作" class="desk-quick">
<a class="desk-act" href="/admin/triage">待處理床位</a>
<a href="/admin/triage?filter=all">查詢全部床位</a>
<a href="#local-work">本機填表進度</a>
<a href="#desk-quality">驗收結果</a><a href="/admin/governance">版本治理</a>
<a href="/admin/data">資料與還原</a><a href="/admin/safety">風險與演練</a></nav>
{}
{}
{}
<div id="desk-quality">{evidence}</div>
<section class="desk-fold"><h2>下載與回查</h2>
<p>驗收摘要只含統計與測試版本。若要查床位進度，請先選取類別再匯出 CSV。下載檔不含交班原文、登入資料或填表內容。</p>
<nav aria-label="下載與回查">{download}<a href="/admin/triage?filter=all">篩選後匯出床位清單</a>
<a href="/admin/evidence">查看批次與成效</a><a href="/admin/history">回到操作紀錄</a></nav></section>
</div>"##,triage::summary(cases),asked(),progress())
}

pub fn quality_receipt(report:&Value, speech:&Value)->Option<Value>{
    crate::golden::verify_report(report).ok()?;
    let rows=speech["segments"].as_array()?;
    if rows.len()!=6 || speech["matched"].as_u64()?!=rows.iter().filter(|r|r["matched"]==true).count() as u64{
        return None;
    }
    let mut totals=serde_json::Map::new();
    for k in ["task_count","trials","passes","pass_at_3","pass_power_3","escalate_expected","escalate_missed","escalate_extra","escalate_correct","required_hits","required_total","stable_count","sensitive_pairs","published","model_calls","model_completed","raw_changed","mean_ms"]{
        let x=&report["summary"][k];
        if !x.is_number() {return None}
        totals.insert(k.into(),x.clone());
    }
    Some(json!({
        "schema":"handoff.teaching-summary.v1",
        "application_release":env!("CARGO_PKG_VERSION"),
        "evidence_release":report["release"],
        "verified_set":report["version"],
        "prompt":report["prompt"],"model":report["model"],
        "input_sha256":report["input_sha256"],"reference_sha256":report["reference_sha256"],
        "tested_until":report["finished"],"main":totals,
        "salutation_pairs":{"pairs":report["fairness"]["pairs"],"consistent":report["fairness"]["consistent"]},
        "rule_recheck":{"per_version":4,"before_passes":report["comparison"]["before_passes"],"after_passes":report["comparison"]["after_passes"]},
        "transcription":{"model":speech["model"],"matched":speech["matched"],"clips":rows.len(),"elapsed_ms":speech["elapsed_ms"]},
        "scope":"合成教學驗收。主測、稱呼配對、規則回測及語音各自計數。未納入實際交班、真人互測、網站⑧進度或臨床成效。"
    }))
}

pub fn speech(role:Role, ver:usize, evidence:Option<&Value>)->String{
    let mut html=String::from(r#"<div class="desk speech-desk"><a class="desk-back" href="/admin/class#desk-quality">← 返回管理台驗收結果</a><h1>語音辨識核對</h1>"#);
    if role!=Role::Admin{
        html.push_str("<p>此處僅供教學管理者檢視。</p>");
    }else if let Some(doc)=evidence{
        let rows=doc["segments"].as_array().map(Vec::as_slice).unwrap_or_default();
        let matched=rows.iter().filter(|row|row["matched"]==true).count();
        html+=&format!(r#"<section class="desk-work" data-speech-reviewed><h2>逐句核對</h2>
<p>首次實測共有 {} 句，其中 {} 句字面相符。先列出需要核對的差異。講者依合成腳本指定，未做聲紋辨認。整句比較略過一般句讀及空白，字形差異不代表意思一定不同。</p>
<nav aria-label="跳至指定語句">"#,rows.len(),matched);
        for row in rows {
            let id=e(row["id"].as_str().unwrap_or(""));
            html+=&format!(r##"<a href="#desk-{id}">{id}</a>"##);
        }
        html.push_str("</nav></section>");
        for row in rows.iter().filter(|v|v["matched"]!=true).chain(rows.iter().filter(|v|v["matched"]==true)){
            let v=|key:&str|e(row[key].as_str().unwrap_or("待核對"));
            let state=if row["matched"]==true {"字面相符"}else{"請核對差異"};
            let id=v("id");
            html+=&format!(r#"<article class="desk-work" data-speech-row="{id}" id="desk-{id}"><header><h2>{id}　{}</h2><b>{state}</b></header>
<p>角色　{}　·　{}　{}</p>
<dl class="speech-compare"><div><dt>合成腳本</dt><dd>{}</dd></div><div><dt>辨識原文</dt><dd>{}</dd></div></dl>
<p>{}</p><a href="/admin/golden?case={}">另查這題的文字驗收 →</a></article>"#,
                v("kind"),v("role"),v("card"),v("turn"),v("reference"),v("text"),v("review"),v("card"));
        }
        html+=r#"<a class="desk-back" href="/admin/speech">結束檢視並回到同意頁</a>"#;
    }else{
        html+=r#"<section class="desk-work"><h2>確認本次檢視範圍</h2>
<p>查看六段預先分句的合成腳本及 Whisper 首次轉寫，辨認哪些差異可能改變交班意思。此頁不播放音訊、不上傳資料，也不執行模型或更動病例。播放與單句重測保留給前台的交班護理師。</p>
<form method="post" action="/admin/speech" autocomplete="off" data-speech-consent>
<label><input type="checkbox" name="consent" value="yes" required>我確認只檢視合成教學資料，同意查看這次的辨識結果。</label>
<button class="desk-act" type="submit">查看六句辨識結果</button></form></section>"#;
    }
    html.push_str("</div>");
    shell(Portal::Back,Some(role),"class","語音辨識核對","語音辨識核對",ver,None,&html)
}
