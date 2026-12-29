use super::*;
fn selector(k: &str) -> String {
    format!(".ke-form [name=\"{k}\"]")
}
fn put(k: &str, v: &str) {
    fill(&selector(k), v)
}
fn clear_review(doc: &str) {
    for suffix in ["status", "grade", "reason"] {
        put(&format!("{doc}.{suffix}"), "")
    }
    if doc == "initial" {
        for item in all(".ke-facts select") {
            assign(&item, "")
        }
    }
    // Any grades entered after this reset belong to the new version.
    put(&format!("refreshed.{doc}"), "yes");
}
pub(super) fn invalidate(el: &Element) {
    let name = attr(el, "name");
    let basis = matches!(
        name.as_str(),
        "modelVersion" | "promptVersion" | "sourceVersion" | "cutoff"
    );
    if basis || name == "initial.text" {
        clear_review("initial")
    }
    if basis || name == "confirmed.text" {
        clear_review("confirmed")
    }
}
pub(super) fn dirty() {
    DIRTY.set(true);
    text("[data-dirty]", "有尚未儲存的修改");
    let critical = ["initial", "confirmed"].iter().any(|prefix| {
        field(&selector(&format!("{prefix}.status"))) == "graded"
            && field(&selector(&format!("{prefix}.grade")))
                .parse::<u32>()
                .unwrap_or(0)
                >= 2
    });
    show(
        "[data-local-risk]",
        critical || q(".ke-form [name=stopFlags]:checked").is_some(),
    );
}
fn import(v: &Value) {
    let get = |k: &str| v[k].as_str().unwrap_or("");
    let target = get("target");
    if !matches!(target, "a" | "b") {
        return;
    }
    if target == "b" && field(&selector("scope")) != get("engine") {
        msg("請先切換到對應的模型或範本批次。", true);
        return;
    }
    let source = field(&selector("sourceVersion"));
    let cutoff = field(&selector("cutoff"));
    if (!source.is_empty() && source != get("sourceVersion"))
        || (!cutoff.is_empty() && cutoff != get("cutoff"))
    {
        msg("本次的來源版本或截點不同，請另開一輪評估。", true);
        return;
    }
    let basis_changed = source != get("sourceVersion")
        || cutoff != get("cutoff")
        || (target == "b"
            && (field(&selector("modelVersion")) != get("modelVersion")
                || field(&selector("promptVersion")) != get("promptVersion")));
    let new_initial = target == "b" && field(&selector("initial.text")) != get("initial");
    if basis_changed || new_initial {
        clear_review("initial")
    }
    if basis_changed
        || new_initial
        || (target == "b" && field(&selector("confirmed.text")) != get("confirmed"))
    {
        clear_review("confirmed");
    }
    if target == "a" {
        put("a.text", get("confirmed"))
    } else {
        for (name, k) in [
            ("initial.text", "initial"),
            ("confirmed.text", "confirmed"),
            ("modelVersion", "modelVersion"),
            ("promptVersion", "promptVersion"),
        ] {
            put(name, get(k));
        }
        if let Some(fallback) = q(&selector("b.fallback")) {
            fallback
                .unchecked_into::<HtmlInputElement>()
                .set_checked(v["fallback"] == true)
        }
        if v["fallback"] == true && get("initial").is_empty() {
            put("initial.status", "no-output")
        }
    }
    for key in ["startedAt", "endedAt", "humanMinutes", "waitMinutes"] {
        put(&format!("{target}.{key}"), get(key));
    }
    put(
        &format!("{target}.status"),
        if get("humanMinutes").is_empty() {
            "incomplete"
        } else {
            "complete"
        },
    );
    put("sourceVersion", get("sourceVersion"));
    put("cutoff", get("cutoff"));
    if let Some(date) = get("startedAt").get(..10) {
        put("testDate", date)
    }
    let (a, b) = (
        field(&selector("a.startedAt")),
        field(&selector("b.startedAt")),
    );
    if !a.is_empty() && !b.is_empty() && a != b {
        put("order", if a < b { "AB" } else { "BA" })
    }
    let reference = format!(
        "封存 {} · v{} · {} ms · {} tokens",
        get("id"),
        v["version"],
        v["duration"],
        v["tokens"]
    );
    put(&format!("{target}.segments"), &reference);
    msg("已帶入封存紀錄，請核對計時與起草方式後儲存。", false);
    dirty();
}
pub(super) fn click(el: &Element) {
    if let Some(btn) = near(el, "[data-run]") {
        if let Ok(v) = serde_json::from_str(&attr(&btn, "data-run")) {
            import(&v)
        }
    }
    if let Some(btn) = near(el, "[data-import]") {
        let name = attr(&btn, "data-import");
        let scope = field(&selector("scope"));
        let engine = attr(&btn, "data-engine");
        if !engine.is_empty() && (engine == "rust-model") != (scope == "model") {
            msg("起草方式與本批不同，請切換批次。", true);
            return;
        }
        if matches!(name.as_str(), "initial" | "confirmed") {
            let target = selector(&format!("{name}.text"));
            fill(&target, &attr(&btn, "data-text"));
            clear_review(&name);
            if let Some(f) = q(&target) {
                focus(&f)
            }
            dirty();
        }
    }
    if near(el, "[data-use-legacy]").is_some() {
        if let Some(form) = q("textarea[name=legacyJson]").and_then(|t| near(&t, "form")) {
            let _ = form
                .unchecked_into::<web_sys::HtmlFormElement>()
                .request_submit();
        }
    }
}
pub(super) fn cost() {
    let Some(form) = q("#cost-form") else { return };
    let valid = |k: &str| {
        let el = inside(&form, &format!("[name={k}]"))?;
        let input = el.dyn_into::<HtmlInputElement>().ok()?;
        if !input.check_validity() {
            return None;
        }
        value(input.as_ref())
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite() && x.abs() < 1e12)
    };
    let (Some(n), Some(minutes), Some(hour), Some(fixed), Some(extra)) = (
        valid("volume"),
        valid("saved"),
        valid("wage"),
        valid("fixed"),
        valid("variable"),
    ) else {
        text("#cost-result", "請填入有效的件量、分鐘及成本假設。");
        return;
    };
    let benefit = minutes * hour / 60.;
    let cost = fixed + extra * n * 12.;
    let net = n * 12. * benefit - cost;
    let roi = if cost > 0. {
        format!("{:.1}%", net / cost * 100.)
    } else {
        "成本為零，無法計算".into()
    };
    let be = if benefit > extra {
        format!("每月 {:.0} 件", (fixed / ((benefit - extra) * 12.)).ceil())
    } else if benefit == extra && fixed == 0. {
        "收支相抵".to_string()
    } else {
        "每件效益不足以回收成本".into()
    };
    text(
        "#cost-result",
        &format!("首年淨值 {net:.0} 元　／　ROI {roi}　／　損益平衡 {be}"),
    );
}
pub(super) fn init() {
    if q(".ke-form[data-retained]").is_some() {
        dirty()
    }
    let Some(box_el) = q("[data-legacy-box]") else {
        return;
    };
    let Some(store) = win().local_storage().ok().flatten() else {
        return;
    };
    let mut cases = serde_json::Map::new();
    for id in ["DEMO-01", "DEMO-02", "DEMO-03"] {
        if let Some(raw) = store
            .get_item(&format!("nursing-handoff.station.v1.{id}"))
            .ok()
            .flatten()
        {
            if let Ok(v) = serde_json::from_str(&raw) {
                cases.insert(id.into(), v);
            }
        }
    }
    if cases.is_empty() {
        return;
    }
    let payload = json!({"format":"nursing-handoff.station.backup.v1","exportedAt":String::from(js_sys::Date::new_0().to_iso_string()),"cases":cases});
    let encoded = js_sys::encode_uri_component(&payload.to_string());
    let link = doc().create_element("a").unwrap();
    set(
        &link,
        "href",
        &format!("data:application/json;charset=utf-8,{encoded}"),
    );
    set(&link, "download", "舊版演練進度.json");
    link.set_text_content(Some("下載本機舊版紀錄"));
    let _ = box_el.append_child(&link);
    if attr(&box_el, "data-can-import") == "true" {
        let b = doc().create_element("button").unwrap();
        set(&b, "type", "button");
        set(&b, "data-use-legacy", "");
        b.set_text_content(Some("選用此瀏覽器進度"));
        let _ = box_el.append_child(&b);
        fill("textarea[name=legacyJson]", &payload.to_string());
    }
}
