//! 本分頁的紀錄檢視與返回位置，不會更動工作站歷程。
use super::*;
use std::collections::BTreeSet;
mod state;
use state::{valid_id, Mask};

thread_local! {
    static VIEW:RefCell<Mask>=RefCell::new(Mask::default());
    static TO_HIDE:RefCell<Vec<String>>=const {RefCell::new(Vec::new())};
}

fn slot(name: &str) -> String {
    format!(
        "handoff.v41.records.{}.{}.{}",
        data("portal"),
        data("role"),
        name
    )
}
fn saved(field: &str) -> Option<String> {
    session()?.get_item(&slot(field)).ok().flatten()
}
fn forget(name: &str) {
    if let Some(s) = session() {
        let _ = s.remove_item(&slot(name));
    }
}
fn portal_path() -> &'static str {
    if data("portal") == "back" {
        "/admin/"
    } else {
        "/"
    }
}
fn active_history_path() -> String {
    format!("{}history", portal_path())
}
fn entities() -> Vec<Element> {
    all("#history-list > li[data-record]")
}
fn update(note: &str) {
    let filter = field("#history-bed");
    let (visible, hidden, last) = VIEW.with(|state| {
        let m = state.borrow();
        let mut count = 0;
        for row in entities() {
            let visible = m.visible(&attr(&row, "data-record"), &attr(&row, "data-bed"), &filter);
            toggle(&row, "hidden", !visible);
            count += usize::from(visible);
        }
        (count, m.count(), m.last_size())
    });
    text("#history-count", &format!("{visible} 筆"));
    show("#history-empty", visible == 0);
    text(
        "#history-empty",
        if hidden > 0 {
            "這個範圍目前沒有顯示中的紀錄。可復原清除或切換床位。"
        } else if filter == "all" {
            "目前沒有交接班或計時操作紀錄。"
        } else {
            "這一床目前沒有操作紀錄。"
        },
    );
    if let Some(b) = q("#history-clear") {
        toggle(&b, "disabled", visible == 0)
    }
    if let Some(b) = q("#history-undo") {
        toggle(&b, "disabled", last == 0);
        b.set_text_content(Some(if last == 0 {
            "復原清除"
        } else {
            "復原上一批"
        }));
        set(&b, "title", &format!("復原上一批 {last} 筆紀錄"));
    }
    let batches = if hidden == 0 {
        String::new()
    } else {
        format!("已隱藏 {hidden} 筆，最近一批 {last} 筆。")
    };
    text("#history-status", &format!("{note}{batches}"));
}
fn persist(note: String) {
    let raw = VIEW.with(|s| s.borrow().serialize());
    let stored = if raw == "[]" {
        forget("mask");
        true
    } else {
        raw.len() <= 4 * 1024 * 1024
            && session().is_some_and(|s| s.set_item(&slot("mask"), &raw).is_ok())
    };
    if stored {
        update(&note)
    } else {
        forget("mask");
        update(&format!("{note}此處無法暫存，重新整理後會顯示全部紀錄。"))
    }
    if let Some(e) = q("#history-status") {
        focus(&e)
    }
}
fn dialog() -> Option<HtmlDialogElement> {
    q("#history-clear-dialog")?.dyn_into().ok()
}
fn prepare() {
    let Some(d) = dialog() else { return };
    let selected: Vec<_> = entities()
        .iter()
        .filter(|e| !e.has_attribute("hidden"))
        .map(|e| attr(e, "data-record"))
        .collect();
    if selected.is_empty() {
        return;
    }
    let bed = q("#history-bed option:checked")
        .and_then(|e| e.text_content())
        .unwrap_or_default();
    text(
        "#history-preview",
        &format!("將清除「{bed}」目前顯示的 {} 筆操作紀錄。", selected.len()),
    );
    TO_HIDE.with(|v| *v.borrow_mut() = selected);
    if d.show_modal().is_ok() {
        if let Some(cancel) = q("#history-cancel") {
            focus(&cancel)
        }
    }
}
fn confirm() {
    let Some(d) = dialog().filter(|d| d.open()) else {
        return;
    };
    let batch = TO_HIDE.with(|v| std::mem::take(&mut *v.borrow_mut()));
    d.close();
    let count = VIEW.with(|m| m.borrow_mut().hide(batch));
    persist(format!("已清除畫面上的 {count} 筆。"));
}
fn undo() {
    let count = VIEW.with(|m| m.borrow_mut().undo());
    if count == 0 {
        return;
    }
    // 上一次清除可能來自其他床位，切換到全部讓復原結果可見。
    fill("#history-bed", "all");
    persist(format!("已復原 {count} 筆，顯示全部床位。"));
}
fn remember(link: &Element) {
    let Some(li) = near(link, "li[data-record]") else {
        return;
    };
    let k = attr(&li, "data-record");
    if !valid_id(&k) {
        return;
    }
    let url = page_url();
    let Ok(dest) = web_sys::Url::new_with_base(&attr(link, "href"), &url.href()) else {
        return;
    };
    if dest.origin() != url.origin()
        || dest.pathname() != format!("{}case/{}", portal_path(), attr(&li, "data-bed"))
    {
        return;
    }
    if let Some(st) = session() {
        let info = json!({"case":dest.pathname(),"id":k,"filter":field("#history-bed"),"offset":li.get_bounding_client_rect().top(),"sources":q(".history-sources[open]").is_some()});
        let _ = st.set_item(&slot("back"), &info.to_string());
        let _ = st.remove_item(&format!("list.{}", data("role")));
    }
}
fn position_key() -> Option<Value> {
    serde_json::from_str::<Value>(&saved("back")?).ok()
}
fn recover_position() {
    let url = page_url();
    let prior = position_key();
    let last = prior
        .as_ref()
        .and_then(|m| m["id"].as_str())
        .filter(|id| valid_id(id));
    let hash = url.hash();
    let k = hash
        .strip_prefix("#event-")
        .filter(|k| valid_id(k))
        .or(last);
    let Some(k) = k else {
        update("");
        return;
    };
    let row = q(&format!("#event-{k}"));
    let Some(row) = row else {
        update("原紀錄已更新，目前顯示最新清單。");
        forget("back");
        return;
    };
    let prior = prior.as_ref().filter(|_| last == Some(k));
    if near(&row, ".history-sources").is_some() || prior.is_some_and(|p| p["sources"] == true) {
        if let Some(holder) = q(".history-sources") {
            toggle(&holder, "open", true)
        }
    }
    if let Some(pref) = prior.and_then(|p| p["filter"].as_str()) {
        if pref == "all"
            || all("#history-bed option")
                .iter()
                .any(|v| attr(v, "value") == pref)
        {
            fill("#history-bed", pref)
        }
    }
    let offset = prior.and_then(|p| p["offset"].as_f64()).unwrap_or(88.);
    update("");
    if row.has_attribute("hidden") {
        update("這筆紀錄目前未顯示，請先復原清除或切換床位。");
        return;
    }
    once_after(35, move || {
        if let Some(link) = inside(&row, "a[data-record-link]") {
            focus(&link)
        }
        let vh = win()
            .inner_height()
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(650.);
        let h = row.get_bounding_client_rect();
        let preferred = offset.clamp(8., (vh - h.height() - 82.).max(8.));
        let top = win().scroll_y().unwrap_or_default() + h.top() - preferred;
        win().scroll_to_with_x_and_y(0., top.max(0.));
        set(&row, "data-returned", "true");
    });
    forget("back");
    if let Ok(history) = win().history() {
        let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&active_history_path()));
    }
}
fn bed_back() {
    let url = page_url();
    let expected = format!("{}case/{}", portal_path(), data("case"));
    if data("case").is_empty() || url.pathname() != expected {
        forget("back");
        return;
    }
    let p = url.search_params();
    let explicit = p
        .get("record")
        .filter(|k| p.get("from").as_deref() == Some("history") && valid_id(k));
    let stored = position_key()
        .filter(|v| v["case"] == expected)
        .and_then(|v| v["id"].as_str().map(str::to_owned))
        .filter(|v| valid_id(v));
    if let Some(key) = explicit.or(stored) {
        if let Some(back) = q(".back-link") {
            set(
                &back,
                "href",
                &format!("{}#event-{key}", active_history_path()),
            );
            back.set_text_content(Some("← 返回操作紀錄"));
        }
    } else {
        forget("back");
    }
}
pub(super) fn on_submit(form: &Element) {
    if inside(form, "#log-out").is_some() || form.has_attribute("data-role-login") {
        forget("mask");
        forget("back");
    }
}
pub(super) fn click(el: &Element) {
    if let Some(link) = near(el, "[data-record-link]") {
        remember(&link);
        return;
    }
    if near(el, ".case-link,.hero-act,.shift-bed").is_some() {
        forget("back")
    }
    if q("#history-tools").is_none() {
        return;
    }
    if let Some(button) = near(el, "button") {
        match button.id().as_str() {
            "history-clear" => prepare(),
            "history-cancel" => {
                if let Some(d) = dialog() {
                    d.close()
                }
            }
            "history-confirm" => confirm(),
            "history-undo" => undo(),
            _ => {}
        }
    }
}
pub(super) fn init() {
    if data("access") != "session" {
        if let Some(s) = session() {
            let prefix = format!("handoff.v41.records.{}.", data("portal"));
            for i in (0..s.length().unwrap_or_default()).rev() {
                if let Ok(Some(k)) = s.key(i) {
                    if k.starts_with(&prefix) {
                        let _ = s.remove_item(&k);
                    }
                }
            }
        }
        return;
    }
    if q("#history-tools").is_none() {
        bed_back();
        return;
    }
    let present: BTreeSet<_> = entities()
        .into_iter()
        .map(|e| attr(&e, "data-record"))
        .collect();
    let raw = saved("mask").unwrap_or_default();
    VIEW.with(|v| *v.borrow_mut() = Mask::load(&raw, &present));
    show("#history-tools", true);
    if let Some(select) = q("#history-bed") {
        listen(&select, "change", |_| {
            for row in all("[data-returned]") {
                let _ = row.remove_attribute("data-returned");
            }
            update("");
        });
    }
    recover_position();
    listen(&win(), "pageshow", |_| {
        if saved("back").is_some() {
            recover_position()
        }
    });
}
