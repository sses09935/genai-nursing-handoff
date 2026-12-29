use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use wasm_bindgen::{prelude::*, JsCast};
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{
    Document, Element, Event, HtmlDialogElement, HtmlElement, HtmlInputElement, HtmlSelectElement,
    HtmlTextAreaElement, Window,
};

mod assessment;
mod editor;
mod history;
mod peer;
mod reader;
thread_local! {
    static DIRTY:Cell<bool>=const {Cell::new(false)};
    static POSTING:Cell<bool>=const {Cell::new(false)};
    static WARNED: Cell<bool> = const { Cell::new(false) };
    /// 「還有一段字沒有送出」已經說過的那一則。
    static REMINDED: RefCell<String> = const { RefCell::new(String::new()) };
    static STATE:Cell<usize>=const {Cell::new(0)};
    static BUSY:Cell<bool>=const {Cell::new(false)};
}
fn win() -> Window {
    web_sys::window().unwrap()
}
fn doc() -> Document {
    win().document().unwrap()
}
fn q(sel: &str) -> Option<Element> {
    doc().query_selector(sel).ok().flatten()
}
fn inside(el: &Element, sel: &str) -> Option<Element> {
    el.query_selector(sel).ok().flatten()
}
fn list(root: Option<&Element>, sel: &str) -> Vec<Element> {
    let els = match root {
        Some(el) => el.query_selector_all(sel),
        None => doc().query_selector_all(sel),
    };
    let Ok(nodes) = els else { return vec![] };
    (0..nodes.length())
        .filter_map(|i| nodes.item(i)?.dyn_into().ok())
        .collect()
}
fn all(sel: &str) -> Vec<Element> {
    list(None, sel)
}
fn near(el: &Element, sel: &str) -> Option<Element> {
    el.closest(sel).ok().flatten()
}
fn attr(el: &Element, name: &str) -> String {
    el.get_attribute(name).unwrap_or_default()
}
fn data(name: &str) -> String {
    attr(&doc().body().unwrap(), &format!("data-{name}"))
}
fn set(el: &Element, key: &str, value: &str) {
    let _ = el.set_attribute(key, value);
}
fn toggle(el: &Element, prop: &str, on: bool) {
    let _ = el.toggle_attribute_with_force(prop, on);
}
fn show(sel: &str, visible: bool) {
    if let Some(el) = q(sel) {
        toggle(&el, "hidden", !visible)
    }
}
fn text(sel: &str, value: &str) {
    if let Some(el) = q(sel) {
        el.set_text_content(Some(value))
    }
}
fn value(el: &Element) -> String {
    if let Some(input) = el.dyn_ref::<HtmlInputElement>() {
        input.value()
    } else if let Some(area) = el.dyn_ref::<HtmlTextAreaElement>() {
        area.value()
    } else if let Some(select) = el.dyn_ref::<HtmlSelectElement>() {
        select.value()
    } else {
        String::new()
    }
}
fn field(sel: &str) -> String {
    q(sel).as_ref().map(value).unwrap_or_default()
}
fn assign(el: &Element, v: &str) {
    if let Some(x) = el.dyn_ref::<HtmlInputElement>() {
        x.set_value(v)
    }
    if let Some(x) = el.dyn_ref::<HtmlTextAreaElement>() {
        x.set_value(v)
    }
    if let Some(x) = el.dyn_ref::<HtmlSelectElement>() {
        x.set_value(v)
    }
}
fn fill(sel: &str, v: &str) {
    if let Some(el) = q(sel) {
        assign(&el, v)
    }
}
fn focus(el: &Element) {
    if let Some(el) = el.dyn_ref::<HtmlElement>() {
        let _ = el.focus();
    }
}
fn target(event: &Event) -> Option<Element> {
    event.target()?.dyn_into::<Element>().ok()
}
/// 訊息顯示的位置。床位頁和總覽頁不同。
const FEEDBACK: &str = ".nd-feedback,.ke-feedback,#save-note";
fn msg(message: &str, error: bool) {
    if let Some(el) = q(FEEDBACK) {
        el.set_text_content(Some(message));
        let _ = el.class_list().toggle_with_force("nd-error", error);
    }
    // 往下改稿時看不到頁首，失敗訊息另外固定在畫面下方。成功後收起。
    if let Some(note) = q("#save-note") {
        if error || note.has_attribute("data-error") {
            note.set_text_content(Some(if error { message } else { "" }));
            toggle(&note, "data-error", error);
        }
    }
}
/// 接在原本的訊息後面。原本若是「沒有送出」，不能被蓋掉。
fn also(told: &str, error: bool) {
    let (now, failed) = q(FEEDBACK).map_or((String::new(), false), |el| {
        (el.text_content().unwrap_or_default(), el.class_list().contains("nd-error"))
    });
    if !now.contains(told) {
        msg(&format!("{}{told}", now.trim()), failed || error);
    }
}
fn listen(t: &web_sys::EventTarget, event: &str, f: impl FnMut(Event) + 'static) {
    let callback = Closure::<dyn FnMut(Event)>::new(f);
    t.add_event_listener_with_callback(event, callback.as_ref().unchecked_ref())
        .unwrap();
    callback.forget();
}
fn once_after(ms: i32, f: impl FnOnce() + 'static) {
    let cb = Closure::once_into_js(f);
    let _ = win().set_timeout_with_callback_and_timeout_and_arguments_0(cb.unchecked_ref(), ms);
}
fn session() -> Option<web_sys::Storage> {
    win().session_storage().ok().flatten()
}
fn now() -> i64 {
    js_sys::Date::now() as i64
}

async fn fetch(url: &str, payload: Option<Value>) -> Result<Value, String> {
    let error = |_: JsValue| "連線中斷，請保留輸入並重新連線。".to_string();
    let init = web_sys::RequestInit::new();
    if let Some(obj) = payload {
        init.set_method("POST");
        init.set_body(&JsValue::from_str(&obj.to_string()));
    }
    let req = web_sys::Request::new_with_str_and_init(url, &init).map_err(error)?;
    req.headers()
        .set("Content-Type", "application/json")
        .map_err(error)?;
    req.headers()
        .set("X-Handoff-Role", &data("role"))
        .map_err(error)?;
    let res = JsFuture::from(win().fetch_with_request(&req))
        .await
        .map_err(error)?
        .dyn_into::<web_sys::Response>()
        .map_err(error)?;
    let raw = JsFuture::from(res.text().map_err(error)?)
        .await
        .map_err(error)?
        .as_string()
        .ok_or("回傳資料不完整。")?;
    let val: Value = serde_json::from_str(&raw).map_err(|_| "回傳格式不正確。")?;
    if !res.ok() {
        return Err(val["error"].as_str().unwrap_or("操作失敗。").into());
    }
    Ok(val)
}

fn duration(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}
fn clock() {
    let Some(el) = q("handoff-clock[data-started]") else {
        return;
    };
    let millis = |k: &str| attr(&el, k).parse::<i64>().ok();
    let active = millis("data-accumulated").unwrap_or(0)
        + millis("data-segment").map_or(0, |s| (now() - s).max(0));
    let elapsed = (now() - millis("data-started").unwrap_or(now())).max(active);
    text("[data-reading=activeMs]", &duration(active));
    text("[data-reading=elapsedMs]", &duration(elapsed));
    if !doc().hidden() {
        once_after(500, clock);
    }
}
fn page_url() -> web_sys::Url {
    web_sys::Url::new(&win().location().href().unwrap()).unwrap()
}

// The system keyboard can cover part of the layout viewport after rotation.
// The visible region is expressed in the same CSS coordinates as the input.
fn covered_search(layout: f64, offset: f64, visible: f64, top: f64, bottom: f64) -> bool {
    [layout, offset, visible, top, bottom]
        .iter()
        .all(|n| n.is_finite())
        && bottom > top
        && visible > bottom - top + 24.
        && layout - visible > 100.
        && (top < offset + 8. || bottom > offset + visible - 12.)
}

fn keep_roster_search_visible() {
    let Some(field) = doc().active_element().filter(|el| el.id() == "case-search") else {
        return;
    };
    let Some(view) = win().visual_viewport() else {
        return;
    };
    let Some(root) = doc().document_element() else {
        return;
    };
    let bounds = field.get_bounding_client_rect();
    if (view.scale() - 1.).abs() > 0.02
        || !covered_search(
            f64::from(root.client_height()),
            view.offset_top(),
            view.height(),
            bounds.top(),
            bounds.bottom(),
        )
    {
        return;
    }
    let options = web_sys::ScrollIntoViewOptions::new();
    options.set_block(web_sys::ScrollLogicalPosition::Center);
    options.set_inline(web_sys::ScrollLogicalPosition::Nearest);
    options.set_behavior(web_sys::ScrollBehavior::Instant);
    field.scroll_into_view_with_scroll_into_view_options(&options);
}

fn watch_roster_keyboard() {
    let Some(field) = q("#case-search") else {
        return;
    };
    let Some(view) = win().visual_viewport() else {
        return;
    };
    // Only react to focus and changes in viewport size, never to manual scrolling.
    let queue = |_: Event| {
        thread_local! { static CHANGES: Cell<u32> = const { Cell::new(0) }; }
        let change = CHANGES.get().wrapping_add(1);
        CHANGES.set(change);
        if doc()
            .active_element()
            .is_some_and(|el| el.id() == "case-search")
        {
            once_after(150, move || {
                if change == CHANGES.get() {
                    keep_roster_search_visible();
                }
            });
        }
    };
    listen(&field, "focus", queue);
    listen(&view, "resize", queue);
    listen(&win(), "resize", queue);
}

#[cfg(test)]
mod search_tests {
    use super::covered_search;

    #[test]
    fn moves_only_when_keyboard_covers_the_search() {
        assert!(covered_search(740., 0., 331., 485., 523.));
        assert!(covered_search(740., 230., 331., 198., 231.));
        assert!(!covered_search(740., 230., 331., 485., 523.));
        assert!(!covered_search(740., 0., 740., 700., 738.));
        assert!(!covered_search(740., 0., 686., 660., 701.));
    }

    #[test]
    fn ignores_transient_or_missing_geometry() {
        assert!(!covered_search(740., 0., 0., 420., 461.));
        assert!(!covered_search(740., 0., 350., 0., 0.));
        assert!(!covered_search(740., f64::NAN, 350., 420., 461.));
    }
}

fn roster() {
    let search = field("#case-search");
    let needle = search.trim().to_lowercase();
    let cohort = field("#roster-cohort");
    let mut count = 0;
    for row in all("[data-case-row]") {
        let visible = (cohort == "all" || attr(&row, "data-cohort") == cohort)
            && attr(&row, "data-search").to_lowercase().contains(&needle);
        toggle(&row, "hidden", !visible);
        if visible {
            count += 1
        }
    }
    show("#empty-filter", count == 0);
    text("#case-list .count-tag", &count.to_string());
    fill("#case-list [name=cohort]", &cohort);
    let url = page_url();
    let update = |u: &web_sys::Url| {
        let params = u.search_params();
        if search.is_empty() {
            params.delete("q")
        } else {
            params.set("q", &search)
        }
        if cohort == "all" {
            params.delete("cohort")
        } else {
            params.set("cohort", &cohort)
        }
    };
    update(&url);
    if let Ok(history) = win().history() {
        let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&url.href()));
    }
    for a in all("#case-list .filter-tabs a") {
        if let Ok(link) = web_sys::Url::new_with_base(&attr(&a, "href"), &url.href()) {
            update(&link);
            set(&a, "href", &format!("{}{}", link.pathname(), link.search()));
        }
    }
}
fn remember_list(anchor: &Element) {
    if q("#case-search").is_none() && q(".task-table").is_none() {
        return;
    }
    let url = page_url();
    let state = json!({"path":format!("{}{}",url.pathname(),url.search()),"y":win().scroll_y().unwrap_or_default(),"case":attr(anchor,"href")});
    if let Some(st) = session() {
        let _ = st.set_item(&format!("list.{}", data("role")), &state.to_string());
    }
}
fn restore_list() {
    let Some(st) = session() else { return };
    let key = format!("list.{}", data("role"));
    let Some(raw) = st.get_item(&key).ok().flatten() else {
        return;
    };
    let Ok(v) = serde_json::from_str::<Value>(&raw) else {
        return;
    };
    let (Some(path), Some(case)) = (v["path"].as_str(), v["case"].as_str()) else {
        return;
    };
    let url = page_url();
    if !matches!(path.split('?').next(), Some("/overview" | "/tasks" | "/")) {
        return;
    }
    if case == url.pathname() {
        if let Some(link) = q(".back-link") {
            set(&link, "href", path);
            if path.starts_with("/tasks") {
                link.set_text_content(Some("← 待辦追蹤"));
            }
        }
    } else if path == format!("{}{}", url.pathname(), url.search()) {
        let _ = st.remove_item(&key);
        let y = v["y"].as_f64().unwrap_or_default();
        let anchor = all(".case-link")
            .into_iter()
            .find(|a| attr(a, "href") == case);
        once_after(15, move || {
            if let Some(a) = anchor {
                focus(&a)
            }
            win().scroll_to_with_x_and_y(0., y)
        });
    }
}
fn live() {
    if data("access") != "session" {
        return;
    }
    STATE.set(data("state-ver").parse().unwrap_or_default());
    let path = if data("portal") == "back" {
        "/admin/api/events"
    } else {
        "/api/events"
    };
    let Ok(es) = web_sys::EventSource::new(path) else {
        return;
    };
    listen(&es, "message", move |ev| {
        let Some(s) = ev
            .dyn_ref::<web_sys::MessageEvent>()
            .and_then(|m| m.data().as_string())
        else {
            return;
        };
        let Ok(version) = s.parse::<usize>() else {
            return;
        };
        if version <= STATE.get() {
            return;
        }
        // 「沒有送出」和退回原因還在畫面上時，不能自動重新載入，那可能是使用者的字唯一的一份。
        let told = q(FEEDBACK).filter(|el| el.class_list().contains("nd-error")).and_then(|el| el.text_content()).is_some_and(|t| !t.trim().is_empty());
        if told {
            also("另有更新，看完這則訊息請重新整理。", true);
        } else if POSTING.get()
            || BUSY.get()
            || DIRTY.get()
            || editor::FORM_DIRTY.get()
            || unsent(None).is_some()
            || editor::PENDING.get()
            || q("dialog[open],textarea:focus,input:focus,select:focus").is_some()
        {
            if !BUSY.get() {
                text("#save-note", "另有更新，請完成目前作業再重新整理。")
            }
        } else {
            let _ = win().location().reload();
        }
    });
    listen(&win(), "pagehide", move |_| es.close());
}

fn click(ev: Event) {
    let Some(el) = target(&ev) else { return };
    // 固定在下方的訊息點一下就收起，頁首那一則還在。
    if near(&el, "#save-note").is_some() {
        text("#save-note", "");
        return;
    }
    history::click(&el);
    if near(&el, "[data-drop-notes]").is_some() {
        drop_lost();
        return;
    }
    if let Some(btn) = near(&el, "[data-fill-demo]") {
        fill("[name=username]", &attr(&btn, "data-demo-user"));
        fill("[name=password]", &attr(&btn, "data-demo-pass"));
        if let Some(el) = q("[data-role-login] button") {
            focus(&el)
        }
    } else if let Some(a) = near(&el, ".case-link,.hero-act,.shift-bed") {
        remember_list(&a)
    } else if near(&el, "[data-help]").is_some() {
        if let Some(g) = q("#guide") {
            let _ = g.unchecked_into::<HtmlDialogElement>().show_modal();
        }
    } else if near(&el, "#close-guide").is_some() {
        if let Some(g) = q("#guide") {
            g.unchecked_into::<HtmlDialogElement>().close();
        }
    } else if near(&el, "[data-intake-accept]").is_some() {
        // 只選沒有差異又還沒選的句子，再帶到第一句還要處理的。
        for turn in all("[data-intake-turn]:not([data-intake-issue])") {
            if inside(&turn, "input:checked").is_none() {
                if let Some(input) = inside(&turn, "input[value=accept]") {
                    input.unchecked_into::<HtmlInputElement>().set_checked(true)
                }
            }
        }
        editor::FORM_DIRTY.set(true);
        let rest = |turn: &Element| inside(turn, "input:checked").is_none();
        if let Some(turn) = all("[data-intake-turn]").into_iter().find(rest) {
            focus(&turn);
            turn.scroll_into_view();
        }
    } else if near(&el, "[data-print]").is_some() {
        let _ = win().print();
    } else if near(&el, "[data-engine-check]").is_some() {
        text(".engine-result", "檢查中…");
        spawn_local(async {
            let label = |v: &Value| match v.as_str() {
                Some("active") => "可使用",
                Some("tested") => "待簽認",
                _ => "已停用",
            };
            match fetch("/admin/api/engines", None).await {
                Ok(v) => text(
                    ".engine-result",
                    &format!(
                        "Rust 範本{}。本機模型{}。",
                        label(&v["template"]),
                        if v["modelReady"] == true {
                            label(&v["model"])
                        } else {
                            "缺少推論程式或權重"
                        }
                    ),
                ),
                Err(e) => text(".engine-result", &e),
            }
        });
    }
    reader::click(&el);
    editor::click(&el);
    assessment::click(&el);
}
fn input(ev: Event) {
    let Some(el) = target(&ev) else { return };
    if el.has_attribute("aria-invalid") && near(&el, "[data-sign]").is_some() {
        let _ = el.remove_attribute("aria-invalid");
        text(".nd-sign-error", "");
    }
    if el.id() == "case-search" {
        roster();
    }
    if el.has_attribute("data-reset-token") {
        if let Some(btn) = q("[data-reset-submit]") {
            toggle(
                &btn,
                "disabled",
                value(&el).trim() != attr(&el, "data-reset-expected"),
            )
        }
    }
    if el.has_attribute("data-isbar-field")
        && !ev
            .dyn_ref::<web_sys::InputEvent>()
            .is_some_and(|i| i.is_composing())
    {
        editor::edit()
    }
    if near(&el, ".ke-form").is_some() {
        assessment::invalidate(&el);
        assessment::dirty()
    }
    if near(&el, "#cost-form").is_some() {
        assessment::cost()
    }
    if near(
        &el,
        ".nd-mini-form,[data-sign],.policy-form,[data-intake-form]",
    )
    .is_some()
    {
        editor::FORM_DIRTY.set(true);
    }
    if attr(&el, "name") == "reviewNote" {
        editor::remind();
    }
}
fn change(ev: Event) {
    let Some(el) = target(&ev) else { return };
    if el.id() == "roster-cohort" {
        roster()
    }
    if el.has_attribute("data-check") {
        editor::change(&el)
    }
    if el.has_attribute("data-time-filter") {
        let chosen = value(&el);
        for li in all("[data-time-kind]") {
            let k = attr(&li, "data-time-kind");
            let ok = match chosen.as_str() {
                "change" => matches!(k.as_str(), "補充" | "修訂"),
                "open" => matches!(k.as_str(), "未結" | "追蹤"),
                _ => true,
            };
            toggle(&li, "hidden", !ok);
        }
    }
}
const NOTE: &str = "handoff-note";
/// 上一頁送出的表單記在哪一份裡。
const SENT_FROM: &str = "@sent";
/// 誰、在哪一頁、第幾輪寫的。換成別的角色時不會看到，換回來還在。
fn note_page() -> (String, String) {
    let page = format!("{}|{}|", data("role"), win().location().pathname().unwrap_or_default());
    let round = q("#case-detail").map_or(String::new(), |case| attr(&case, "data-round"));
    (format!("{page}{round}"), page)
}
/// 寫到一半的字，每一頁各存一份。去看別床再回來，字還在。
fn notes(store: &web_sys::Storage) -> serde_json::Map<String, Value> {
    let raw = store.get_item(NOTE).ok().flatten();
    raw.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}
fn put_notes(store: &web_sys::Storage, notes: &serde_json::Map<String, Value>) -> bool {
    if notes.is_empty() {
        return store.remove_item(NOTE).is_ok();
    }
    store.set_item(NOTE, &json!(notes).to_string()).is_ok()
}
/// 同一題有「已查明」「重大疑慮」等好幾張表單，要連隱藏的 key 一起認，文字才會回到原來那一張。
fn note_key(form: &Element) -> String {
    ["action", "qid", "tid", "key", "version"]
        .map(|name| {
            inside(form, &format!("input[type=hidden][name={name}]"))
                .map_or(String::new(), |x| value(&x))
        })
        .join("|")
}
/// 這張表單裡自己打的字。伺服器帶出來、沒有改過的不算。
fn written(form: &Element) -> Option<String> {
    list(Some(form), "textarea[name]").iter().find_map(|x| {
        let text = value(x).trim().to_owned();
        let given = x.dyn_ref::<HtmlTextAreaElement>().and_then(|x| x.default_value().ok()).unwrap_or_default();
        (!text.is_empty() && text != given.trim()).then_some(text)
    })
}
/// 同一頁寫到一半、還沒送出的表單。`sent` 是正要送出的那一張，不算。
fn unsent(sent: Option<&Element>) -> Option<(Element, String)> {
    let other = |form: &Element| !sent.is_some_and(|sent| form.is_same_node(Some(sent)));
    all(".nd-mini-form,[data-sign]").into_iter().filter(other).find_map(|form| written(&form).map(|text| (form, text)))
}
/// 承接、交回、發布、撤回、結案、登出和換角色後，這一頁的其他表單就不在了。還有寫到一半的字時先說一次，再按才送出。
fn leaves_words(form: &Element) -> Option<String> {
    let act = inside(form, "input[type=hidden][name=action]").map_or(String::new(), |x| value(&x));
    let stays = !matches!(act.as_str(), "accept" | "revise" | "approve" | "recall" | "complete" | "nextRound");
    if stays && !attr(form, "action").ends_with("/logout") {
        return None;
    }
    let button = |form: &Element| inside(form, "button[type=submit]").and_then(|b| b.text_content()).unwrap_or_default().trim().to_owned();
    let mut told = String::new();
    if DIRTY.get() && q(".isbar-form").is_some() {
        told.push_str("交班稿還有字沒有存進去，請先按「儲存草稿」。");
    }
    if let Some((other, text)) = unsent(Some(form)) {
        let short: String = text.chars().take(20).collect();
        let more = if short.len() < text.len() { "…" } else { "" };
        told.push_str(&format!("還有一段字沒有送出：「{short}{more}」。要送出，請先按「{}」。", button(&other)));
    }
    if !attr(form, "action").ends_with("/logout") && q("#draft-recovery:not([hidden])").is_some() {
        told.push_str("稿件上方還有一份沒存進去的草稿，還沒有處理。");
    }
    let beds = if leaves_station(form) { beds_left() } else { Vec::new() };
    if !beds.is_empty() {
        told.push_str(&format!("{}還有寫到一半的字或沒存進去的草稿，登出會清掉。", beds.join("、")));
    }
    if told.is_empty() {
        return None;
    }
    let last = if leaves_station(form) { "不留的話" } else { "不送的話" };
    Some(format!("{told}{last}，再按一次「{}」。", button(form)))
}
fn note_fields(form: &Element) -> Vec<Element> {
    list(Some(form), "textarea[name],select[name],input[type=date],input[type=time]")
}
/// 送出任何一張表單，頁面都會重新載入。同一頁寫到一半的說明先留在本分頁，載入後放回去。
/// 送出的那一張只在被退回時放回，重新整理時沒有這一張。識別碼不留。傳回 false 表示有填文字卻存不下來。
/// `dropped` 是使用者看過提醒、選了不送其他的字。送出成功後就不再列出來。
fn keep_notes(sent: Option<&Element>, dropped: bool) -> bool {
    let own = |form: &Element| sent.is_some_and(|sent| form.is_same_node(Some(sent)));
    let forms: Vec<Element> = all(".nd-mini-form,[data-sign]").into_iter().filter(|f| own(f) || written(f).is_some()).collect();
    let any = forms.iter().any(|f| written(f).is_some());
    let own_form = forms.iter().any(own);
    let Some(store) = session() else { return !any };
    let rows: Vec<Value> = forms
        .iter()
        .map(|form| {
            let fields: Vec<_> = note_fields(form).iter().map(|x| json!([attr(x, "name"), value(x), x.tag_name() == "TEXTAREA"])).collect();
            json!([note_key(form), fields, own(form) || dropped && own_form])
        })
        .collect();
    let ((page, _), mut kept) = (note_page(), notes(&store));
    if own_form {
        kept.insert(SENT_FROM.into(), json!(page));
    }
    if any || own_form || editor::has_reasons() {
        kept.insert(page, json!([rows, editor::reasons()]));
    } else {
        kept.remove(&page);
    }
    let put = || put_notes(&store, &kept);
    // 空間用完時先讓出草稿版本的位置。網站資料整個被封鎖時，登入用的 cookie 也進不來，走不到這裡。
    put() || {
        editor::free_space();
        put()
    } || !any
}
/// 上一頁送出的那張表單，工作站收了沒有。沒有錯誤、角色也沒換，才算收了，字才能清掉。
fn settle_sent(kept: &mut serde_json::Map<String, Value>, rejected: bool) {
    let Some(name) = kept.remove(SENT_FROM).and_then(|v| v.as_str().map(str::to_owned)) else { return };
    let role = name.split('|').next().unwrap_or_default().to_owned();
    let same = data("access") == "session" && data("role") == role;
    let Some(entry) = kept.get_mut(&name) else { return };
    let published = entry[0].as_array().into_iter().flatten().any(|row| row[2] == true && row[0].as_str().is_some_and(|key| key.starts_with("approve|")));
    if same && !rejected && published {
        // 稿已經發布，收起來的依據用不到了。
        entry[1] = Value::Null;
    }
    let Some(rows) = entry[0].as_array_mut() else { return };
    if same && !rejected {
        rows.retain(|row| row[2] != true);
        return;
    }
    let written = rows.iter().any(|row| row[2] == true && row[1].as_array().into_iter().flatten().any(|x| x[2] == true && x[1] != ""));
    for row in rows {
        row[2] = json!(false);
    }
    let owner = match role.as_str() {
        "outgoing" => "交班護理師",
        "incoming" => "接班護理師",
        "executor" => "待辦執行者",
        _ => return,
    };
    if !same && written && data("access") == "session" {
        // 工作站的訊息會叫人重新整理，換掉，只說一種做法。
        msg(&format!("這個瀏覽器已經換成別的角色登入，剛才那張表單沒有送出，字還留著。請用{owner}登入，回到這一床再送一次。"), true);
    }
}
/// 按的是「登出」，不是換成別的角色接著做。
fn leaves_station(form: &Element) -> bool {
    attr(form, "action").ends_with("/logout") && inside(form, "[name=nextRole]").is_none()
}
/// 這個角色在別床寫到一半、還沒送出的字，和沒存進去的草稿，各在哪一床。
fn beds_left() -> Vec<String> {
    let Some(store) = session() else { return Vec::new() };
    let (own, (here, _)) = (format!("{}|", data("role")), note_page());
    let typed = |entry: &Value| {
        let rows = entry[0].as_array().into_iter().flatten().flat_map(|row| row[1].as_array().into_iter().flatten());
        rows.into_iter().any(|x| x[2] == true && x[1] != "") || entry[1][2].as_array().is_some_and(|aside| !aside.is_empty())
    };
    let mut cases: Vec<String> = notes(&store)
        .iter()
        .filter(|(name, entry)| name.starts_with(&own) && **name != here && typed(entry))
        .filter_map(|(name, _)| name.split('|').nth(1)?.rsplit('/').next().map(str::to_owned))
        .collect();
    if data("role") == "outgoing" {
        cases.extend(editor::unsaved());
    }
    // 收在說明欄下方的依據，在這一床登出也會清掉。
    if editor::has_reasons() {
        cases.push(data("case"));
    }
    let mut beds: Vec<String> = cases.iter().filter_map(|case| {
        let (kind, number) = case.split_once('-')?;
        let number: usize = number.parse().ok()?;
        Some(format!("{:02} 床", if kind == "EVAL" { number + 10 } else { number }))
    }).collect();
    beds.sort();
    beds.dedup();
    beds
}
/// 自己登出時，這個角色寫到一半的字不留。
fn forget_notes() {
    let Some(store) = session() else { return };
    let (mut kept, own) = (notes(&store), format!("{}|", data("role")));
    kept.retain(|page, _| !page.starts_with(&own));
    put_notes(&store, &kept);
}
/// 原來的表單已經不在，字沒有地方放回去。列在頁面上方，重新整理也還在，使用者按「捨棄」才清掉。
fn lost_panel(entry: Option<&Value>) {
    let round = note_page().0;
    let rows: Vec<&Value> = entry.and_then(|x| x[0].as_array()).into_iter().flatten().collect();
    let texts = |now: bool| -> Vec<&str> { rows.iter().filter(|row| (row[3] == round.as_str()) == now).filter_map(|row| row[1][0][1].as_str()).collect() };
    let groups = [
        (texts(true), "這一床的狀態已經改變，原來的表單不在了。還用得到的字請先複製，再按「捨棄這段字」。"),
        (texts(false), "這是上一輪寫的，只供查看，不要補進這一輪。看完請按「捨棄這段字」。"),
    ];
    let (Some(near), Ok(panel)) = (q(".nd-feedback,.ke-feedback").filter(|_| !rows.is_empty()), doc().create_element("section")) else { return };
    panel.set_id("lost-notes");
    panel.set_class_name("nd-notice");
    panel.set_inner_html("<strong>寫好的字沒有送出</strong><div class=\"v4-actions\"><button type=\"button\" data-drop-notes>捨棄這段字</button></div>");
    let Some(end) = inside(&panel, ".v4-actions") else { return };
    for (texts, why) in groups.iter().filter(|(texts, _)| !texts.is_empty()) {
        if let (Ok(line), Ok(pre)) = (doc().create_element("p"), doc().create_element("pre")) {
            line.set_text_content(Some(why));
            pre.set_class_name("v4-pre");
            pre.set_text_content(Some(&texts.join("\n\n")));
            let _ = end.before_with_node_2(&line, &pre);
        }
    }
    let _ = near.after_with_node_1(&panel);
}
fn lost_name() -> String {
    format!("{}@lost", note_page().1)
}
fn drop_lost() {
    if let Some(store) = session() {
        let mut kept = notes(&store);
        kept.remove(&lost_name());
        put_notes(&store, &kept);
    }
    if let Some(panel) = q("#lost-notes") {
        panel.remove();
    }
}
/// 把還沒送出的字放回原來那張表單。已經換一輪時，原來的表單不在了，文字列出來給使用者看。
fn restore_notes() {
    let Some(store) = session() else { return };
    let rejected = win().location().search().is_ok_and(|s| s.contains("err="));
    let mut kept = notes(&store);
    settle_sent(&mut kept, rejected);
    put_notes(&store, &kept);
    if data("access") != "session" {
        return;
    }
    let ((round, page), left) = (note_page(), lost_name());
    let mut kept = notes(&store);
    let name = kept.keys().find(|name| name.starts_with(&page) && **name != left).cloned();
    let saved = name.as_ref().and_then(|name| kept.remove(name)).unwrap_or_default();
    // 已經換了一輪，上一輪的字不能放進這一輪的欄位，只列出來。
    let written = name.clone().unwrap_or_default();
    let again = name.is_some_and(|name| name == round);
    let rows = saved[0].as_array().into_iter().flatten();
    let mut texts: Vec<String> = rows.filter_map(|row| restore_note(row, again)).collect();
    // 說明欄已經不在，收在下方的依據也一起列出來。
    if !again || q("textarea[name=reviewNote]").is_none() {
        texts.extend(editor::aside_lines(&saved[1]));
    }
    let lost: Vec<Value> = texts.into_iter().map(|text| json!(["", [["text", text, true]], false, written])).collect();
    if !lost.is_empty() {
        if rejected {
            // 工作站的訊息會叫人重新載入。這一頁已經是最新的，換掉，只說一種做法。
            msg(if again {
                "這一床剛才有別的更新，你寫的字沒有送出，列在下面。請看過最新狀態再填。"
            } else {
                "這一床已經換到下一輪，上一輪寫的字沒有送出，列在下面供你查看。"
            }, true);
        }
        let mut rows = kept.get(&left).and_then(|x| x[0].as_array().cloned()).unwrap_or_default();
        rows.extend(lost.into_iter().filter(|row| !rows.contains(row)).collect::<Vec<_>>());
        kept.insert(left.clone(), json!([rows, null]));
    }
    put_notes(&store, &kept);
    lost_panel(kept.get(&left));
    if again {
        editor::reasons_back(&saved[1]);
    }
}
/// 放回原來那張表單。表單已經不在時，例如別人先處理了，把文字傳回來給使用者看。
fn restore_note(row: &Value, again: bool) -> Option<String> {
    let fields = || row[1].as_array().into_iter().flatten();
    let Some(form) = all(".nd-mini-form,[data-sign]")
        .into_iter()
        .find(|f| again && Some(note_key(f).as_str()) == row[0].as_str())
    else {
        let typed = fields().filter(|x| matches!(x[0].as_str(), Some("text" | "result" | "reviewNote")));
        let lost: Vec<_> = typed.filter_map(|x| x[1].as_str().map(str::trim).filter(|t| !t.is_empty())).collect();
        return (!lost.is_empty()).then(|| lost.join("　"));
    };
    for field in note_fields(&form) {
        let name = attr(&field, "name");
        let kept = fields().find(|x| x[0] == name.as_str());
        if let Some(text) = kept.and_then(|x| x[1].as_str()).filter(|text| *text != value(&field)) {
            assign(&field, text);
            editor::FORM_DIRTY.set(true);
        }
    }
    let mut panel = near(&form, "details");
    while let Some(open) = panel {
        toggle(&open, "open", true);
        panel = open.parent_element().and_then(|up| near(&up, "details"));
    }
    None
}
/// 訊息只說一次。留在網址上，重新載入時會把已經改好的錯誤再說一遍。
fn forget_message() {
    let url = page_url();
    let params = url.search_params();
    if ["err", "msg"].iter().all(|k| params.get(k).is_none()) {
        return;
    }
    params.delete("err");
    params.delete("msg");
    if let Ok(history) = win().history() {
        let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&url.href()));
    }
}
fn submit(ev: Event) {
    let Some(form) = target(&ev) else { return };
    let teaching_run =
        form.has_attribute("data-golden-run") || form.has_attribute("data-audio-retry");
    if teaching_run && POSTING.get() {
        ev.prevent_default();
        msg("已開始本次實測，請稍候。", false);
        return;
    }
    if BUSY.get() || editor::PENDING.get() {
        ev.prevent_default();
        msg("正在儲存，請稍後再操作。", false);
        return;
    }
    if form.has_attribute("data-sign") {
        let Some(input) = inside(&form, "[name=staffId]") else {
            return;
        };
        if value(&input).trim().to_uppercase() != attr(&form, "data-staff-id") {
            ev.prevent_default();
            set(&input, "aria-invalid", "true");
            text(".nd-sign-error", "請核對模擬工作識別碼。");
            focus(&input);
            return;
        }
    }
    if let Some(told) = leaves_words(&form).filter(|told| REMINDED.with_borrow(|last| last != told)) {
        ev.prevent_default();
        msg(&told, true);
        REMINDED.set(told);
        // 手機上訊息固定在下方，按鈕移到中間才按得到。
        if let Some(button) = inside(&form, "button[type=submit]") {
            let options = web_sys::ScrollIntoViewOptions::new();
            options.set_block(web_sys::ScrollLogicalPosition::Center);
            button.scroll_into_view_with_scroll_into_view_options(&options);
        }
        return;
    }
    let dropped = leaves_words(&form).is_some();
    if !keep_notes(Some(&form), dropped) && !WARNED.replace(true) {
        ev.prevent_default();
        msg("這個瀏覽器不能暫存文字。送出後若被退回就要重填，請先複製一份，再按一次送出。", true);
        return;
    }
    let action = if teaching_run {
        inside(&form, "button[type=submit]")
    } else {
        doc()
            .active_element()
            .filter(|b| attr(b, "data-act") == "model" || attr(b, "value") == "retest")
    };
    if let Some(button) = action {
        if teaching_run {
            set(
                &button,
                "data-wait-label",
                &button.text_content().unwrap_or_default(),
            );
        }
        set(&button, "aria-busy", "true");
        button.set_text_content(Some("本機處理中…"));
        msg("正在本機執行，模型等候上限為 60 秒。", false);
    }
    editor::on_submit(&form);
    if leaves_station(&form) {
        forget_notes();
    }
    history::on_submit(&form);
    POSTING.set(true);
    DIRTY.set(false);
    editor::FORM_DIRTY.set(false);
}

#[wasm_bindgen(start)]
pub fn start() {
    let d = doc();
    listen(&d, "click", click);
    show("[data-intake-bulk]", true);
    listen(&win(), "resize", |_| once_after(50, editor::resize));
    listen(&d, "input", input);
    listen(&d, "change", change);
    listen(&d, "submit", submit);
    listen(&d, "compositionend", |e| {
        if target(&e).is_some_and(|x| x.has_attribute("data-isbar-field")) {
            editor::edit()
        }
    });
    listen(&d, "reset", |_| once_after(0, assessment::cost));
    listen(&d, "visibilitychange", |_| {
        if !doc().hidden() {
            clock()
        }
    });
    listen(&win(), "beforeunload", |e| {
        if !POSTING.get()
            && (DIRTY.get() || BUSY.get() || editor::FORM_DIRTY.get() || editor::PENDING.get() || unsent(None).is_some())
        {
            e.prevent_default();
            if let Some(ev) = e.dyn_ref::<web_sys::BeforeUnloadEvent>() {
                ev.set_return_value("");
            }
        }
    });
    listen(&win(), "pagehide", |_| {
        // 收起來的依據也要留，所以每次都存。
        if !POSTING.get() {
            keep_notes(None, false);
        }
    });
    listen(&win(), "pageshow", |ev| {
        // 按「上一頁」回到送出前的畫面。那是舊的，重新載入，已經送過的字不能再留著。
        if js_sys::Reflect::get(&ev, &"persisted".into()).is_ok_and(|v| v.is_truthy()) {
            POSTING.set(true);
            let _ = win().location().reload();
            return;
        }
        POSTING.set(false);
        for b in all("[data-wait-label]") {
            b.set_text_content(Some(&attr(&b, "data-wait-label")));
            let _ = b.remove_attribute("aria-busy");
            let _ = b.remove_attribute("data-wait-label");
        }
    });
    reader::init();
    editor::init();
    restore_notes();
    assessment::init();
    watch_roster_keyboard();
    restore_list();
    history::init();
    peer::init();
    peer::dashboard();
    clock();
    live();
    for link in all(".sample-list [aria-current=true],.main-nav [aria-current=page]") {
        if let Some(parent) = link.parent_element() {
            let left =
                link.get_bounding_client_rect().left() - parent.get_bounding_client_rect().left();
            if parent.scroll_width() > parent.client_width() {
                parent.set_scroll_left((left - 10.) as i32);
            }
        }
    }
    forget_message();
    set(&d.body().unwrap(), "data-ui", "ready");
}
