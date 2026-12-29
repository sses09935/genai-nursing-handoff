//! 三個既有試跑版本的呈現、轉人工與來源核對。這裡不會呼叫模型。
use crate::driver::{Result, Session};
use serde_json::{json, Value as V};
pub(crate) const PROMPTS: [&str; 3] = ["PHI-QUOTE-1.3", "PHI-TW-1.1", "PHI-TW-1.0"];
pub(crate) const PANELS: [&str; 3] = [
    ".ward-study > [data-snapshot=audit]",
    "[data-panel=previous-phi] [data-snapshot=audit]",
    "[data-panel=baseline-phi] [data-snapshot=audit]",
];
fn require(ok: bool, key: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(format!("交班試跑紀錄：{key}").into())
    }
}
pub(crate) fn at_entry(s: &mut Session) -> Result<()> {
    let order=s.evaluate(r#"({
  model:document.querySelector('.v4-panel h2')?.textContent,
  menu:document.querySelectorAll('.sample-layout nav a[href*="/admin/replay?case="]').length,
  active:document.querySelector('.ward-study > [data-snapshot=audit] > .eyebrow')?.textContent,
  panels:[...document.querySelectorAll('.ward-study > [data-snapshot=audit],.ward-study > details[data-panel]')].map(e=>e.dataset.panel??'primary'),
  headings:[...document.querySelectorAll('.ward-study [data-snapshot=audit] > .eyebrow')].map(e=>e.textContent.trim().split(' ')[0]),
  collapsed:document.querySelectorAll('.ward-study > details[data-panel]:not([open])').length
 })"#)?;
    require(
        order["model"] == "Microsoft Phi-4-mini-instruct"
            && order["active"]
                .as_str()
                .is_some_and(|s| s.starts_with(PROMPTS[0]))
            && order["menu"] == 10
            && order["panels"] == json!(["primary", "previous-phi", "baseline-phi"])
            && order["headings"] == json!(PROMPTS)
            && order["collapsed"] == 2,
        "本版須置頂且前版、早期版能分別展開",
    )
}
pub(crate) fn open_and_measure(s: &mut Session, id: &str) -> Result<V> {
    require(matches!(id, "EVAL-04" | "EVAL-05"), "僅核對第 14、15 床")?;
    at_entry(s)?;
    let mut checks = Vec::new();
    for (i, (panel, prompt)) in PANELS.iter().zip(PROMPTS).enumerate() {
        if i > 0 {
            let name = if i == 1 {
                "previous-phi"
            } else {
                "baseline-phi"
            };
            let selector = format!("[data-panel={name}] > summary");
            s.center(&selector)?;
            s.tap(&selector)?;
            s.wait(&format!("[data-panel={name}][open]"))?;
            s.settle(80)?;
        }
        let data=s.evaluate(&format!(r#"(()=>{{
      const p=document.querySelector({});
      if(!p)return null;
      const paper=p.querySelector(':scope > .isbar-paper');
      return {{context:p.dataset.sourceCtx,heading:p.querySelector('.eyebrow')?.textContent,shown:!!p.getClientRects().length,
       manualTemplate:p.querySelectorAll(':scope > details[data-panel=rule-version] .isbar-paper dd').length,
       fields:paper?.querySelectorAll('dd').length??0,text:paper?.innerText??'',
       allergyLinks:paper?.querySelectorAll('[data-cite-id=EVAL-04-S2]').length??0,
       alerts:[...p.querySelectorAll('.nd-alert')].map(e=>e.innerText),
       texts:[...p.querySelectorAll('pre.v4-pre')].map(e=>e.innerText)}};
    }})()"#,json!(panel)))?;
        require(
            data["context"] == format!("{id} · {prompt}")
                && data["heading"]
                    .as_str()
                    .is_some_and(|v| v.starts_with(prompt))
                && data["shown"] == true,
            "版本與當床來源識別不符",
        )?;
        let fallback = id == "EVAL-05" && i > 0;
        let disabled = data["alerts"].as_array().is_some_and(|arr| {
            arr.iter().any(|e| {
                e.as_str()
                    .is_some_and(|v| v.contains("轉人工，未組成交班稿"))
            })
        });
        let texts = data["texts"].as_array().ok_or("缺少原始紀錄或回覆")?;
        require(
            texts.len() >= 2 && texts[0].is_string() && texts[1].is_string(),
            "未顯示原文與模型回覆",
        )?;
        require(
            data["fields"] == if fallback { 0 } else { 5 } && disabled == fallback && data["manualTemplate"] == 5,
            &format!("{id} {prompt} 需各自保留轉人工或模型五欄稿及獨立的固定範本，模型稿 {} 欄、範本 {} 欄、轉人工標記 {disabled}",data["fields"],data["manualTemplate"]),
        )?;
        if id == "EVAL-04" {
            require(
                data["text"]
                    .as_str()
                    .is_some_and(|t| t.contains("盤尼西林過敏"))
                    && data["allergyLinks"].as_u64().is_some_and(|n| n > 0),
                "過敏提醒或引用消失",
            )?;
        } else {
            require(
                texts[0].as_str().is_some_and(|t| t.contains("稀便"))
                    && texts[1]
                        .as_str()
                        .is_some_and(|t| t.contains("稀便") != fallback),
                "原始回覆未對應當版試跑的用詞",
            )?;
            if !fallback {
                require(
                    data["text"].as_str().is_some_and(|t| t.contains("稀便")),
                    "本版未保留「稀便」",
                )?;
            }
        }
        checks.push(json!({"prompt":prompt,"fields":data["fields"],"templateFields":data["manualTemplate"],"fallback":fallback,"allergyLinks":data["allergyLinks"],"sourceAndRaw":texts.len()}))
    }
    Ok(json!({"case":id,"versions":checks}))
}
