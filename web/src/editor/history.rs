//! Undo history belongs to the active editor in one tab. The stored text must
//! match, and the revision must not be older, before it is reused.
use super::timeline::{Fields, Kind, Timeline, LIMIT};
use super::*;

const SESSION_KEY: &str = "handoff.draft-session.v41";
const HISTORY_PREFIX: &str = "handoff.draft-versions.v41.";
const BUFFER_PREFIX: &str = "handoff.pending.v41.";
const DIALOG: &str = "#draft-history-dialog";
thread_local! {
    static STACK: RefCell<Option<Timeline>> = const { RefCell::new(None) };
    static CONTEXT: RefCell<String> = const { RefCell::new(String::new()) };
    static TAB: RefCell<Option<String>> = const { RefCell::new(None) };
    static MEMORY_ONLY: Cell<bool> = const { Cell::new(false) };
    static COMPOSING: Cell<bool> = const { Cell::new(false) };
    static ORIGIN: RefCell<Option<Element>> = const { RefCell::new(None) };
}

pub(super) fn composing() -> bool {
    COMPOSING.get()
}
pub(super) fn scope() -> String {
    CONTEXT.with(|v| v.borrow().clone())
}
pub(super) fn buffer_key() -> String {
    format!("{BUFFER_PREFIX}{}", data("case"))
}
fn history_key() -> String {
    format!("{HISTORY_PREFIX}{}", data("case"))
}

fn marker() -> Option<String> {
    let st = session()?;
    if let Ok(Some(token)) = st.get_item(SESSION_KEY) {
        if !token.is_empty() {
            return Some(token);
        }
    }
    // A local editing boundary, never an authentication or authorization token.
    let token = format!("{}-{}", now(), js_sys::Math::random());
    st.set_item(SESSION_KEY, &token).ok()?;
    Some(token)
}

pub(super) fn tab_current() -> bool {
    TAB.with(|slot| match slot.borrow().as_ref() {
        Some(token) => {
            session()
                .and_then(|st| st.get_item(SESSION_KEY).ok().flatten())
                .as_ref()
                == Some(token)
        }
        None => true,
    })
}

pub(super) fn persist_allowed() -> bool {
    TAB.with(|slot| slot.borrow().is_some()) && tab_current()
}

/// 刪掉本分頁的草稿版本，空出暫存空間。稿件本身在工作站，不受影響。
pub(super) fn free_space() {
    let Some(st) = session() else { return };
    for i in (0..st.length().unwrap_or(0)).rev() {
        if let Ok(Some(key)) = st.key(i) {
            if key.starts_with(HISTORY_PREFIX) {
                let _ = st.remove_item(&key);
            }
        }
    }
}

/// 換人或登出時清掉編輯版本。還沒存進去的草稿只在交班護理師自己登出時才一起清，
/// 其他時候留在這個分頁，不顯示內容，等他回來處理。
fn purge(unsent: bool) {
    let Some(st) = session() else { return };
    let _ = st.remove_item(SESSION_KEY);
    for i in (0..st.length().unwrap_or(0)).rev() {
        if let Ok(Some(key)) = st.key(i) {
            if key.starts_with(HISTORY_PREFIX) || unsent && key.starts_with(BUFFER_PREFIX) {
                let _ = st.remove_item(&key);
            }
        }
    }
}
/// 還有沒存進去的草稿的床位。
pub(super) fn unsaved() -> Vec<String> {
    let Some(st) = session() else { return Vec::new() };
    let names = (0..st.length().unwrap_or(0)).filter_map(|i| st.key(i).ok().flatten());
    names.filter_map(|name| Some(name.strip_prefix(BUFFER_PREFIX)?.trim_end_matches(".kept").to_owned())).collect()
}
fn scoped(scope: &Value, part: std::ops::Range<usize>) -> Option<Vec<Value>> {
    let whole: Vec<Value> = serde_json::from_str(scope.as_str()?).ok()?;
    Some(whole.get(part)?.to_vec())
}
/// 同一位使用者、同一床的稿。重新登入、發布或退回以後，分頁記號和版次會換，不比那幾項，內容只供比對。
pub(super) fn same_owner(scope: &Value) -> bool {
    scoped(scope, 1..5) == Some(["portal", "role", "user-name", "case"].map(|name| json!(data(name))).to_vec())
}
/// 同一輪的稿。重設教學資料也算換了一輪。
pub(super) fn same_round(scope: &Value) -> bool {
    let round = q("#case-detail").map_or(String::new(), |case| attr(&case, "data-round"));
    scoped(scope, 5..7) == Some(vec![json!(data("reset-epoch")), json!(round)])
}

pub(super) fn on_submit(form: &Element) {
    if data("portal") == "front"
        && (form.has_attribute("data-role-login") || attr(form, "action") == "/logout")
    {
        // 換成別的角色時留著，換回來還拿得到。自己按登出才清。
        purge(data("role") == "outgoing" && super::super::leaves_station(form))
    }
}

fn current_values() -> Option<Fields> {
    let fields = fields();
    if fields.len() != 5
        || !fields
            .iter()
            .zip(["I", "S", "B", "A", "R"])
            .all(|(el, id)| attr(el, "data-isbar-field") == id)
    {
        return None;
    }
    Some(std::array::from_fn(|i| value(&fields[i])))
}

pub(super) fn record(kind: Kind) {
    STACK.with(|slot| {
        let mut journal = slot.borrow_mut();
        if let (Some(t), Some(v)) = (journal.as_mut(), current_values()) {
            t.record(v, now(), kind)
        }
    });
}

/// 工作站整理過的字放回畫面後，目前這一筆跟著換，不另外多一筆。
pub(super) fn amend() {
    STACK.with(|slot| {
        if let (Some(t), Some(v)) = (slot.borrow_mut().as_mut(), current_values()) {
            t.amend(v)
        }
    });
}

pub(super) fn persist() {
    if !persist_allowed() || PENDING.get() {
        return;
    }
    let Some(st) = session() else { return };
    let ok = STACK
        .with(|slot| {
            let borrowed = slot.borrow();
            let t = borrowed.as_ref()?;
            if current_values().as_ref() != Some(t.current()) {
                return None;
            }
            let text = t.encode(&scope(), revision())?;
            st.set_item(&history_key(), &text).ok()
        })
        .is_some();
    if !ok {
        let _ = st.remove_item(&history_key());
    }
    // 剛才說「離開頁面後不保留版本」，現在存下來了就改掉。
    if MEMORY_ONLY.replace(!ok) && ok {
        show_count();
    }
}

fn note(message: &str) {
    let where_kept = if MEMORY_ONLY.get() {
        "離開頁面後不保留版本。"
    } else {
        ""
    };
    text(".draft-tools-note", &format!("{message}{where_kept}"));
}
fn show_count() {
    STACK.with(|slot| {
        if let Some(t) = slot.borrow().as_ref() {
            note(&format!(
                "本分頁第 {}／{} 筆，最多留 {} 筆。",
                t.pos() + 1,
                t.entries().len(),
                LIMIT
            ));
        }
    })
}

pub(super) fn buttons() {
    let busy = BUSY.get() || PENDING.get() || composing() || !tab_current();
    STACK.with(|slot| {
        let b = slot.borrow();
        let Some(t) = b.as_ref() else { return };
        for (name, enabled) in [
            ("undo", t.can_undo()),
            ("redo", t.can_redo()),
            ("clear", t.can_clear()),
            ("versions", t.can_undo() || t.can_redo()),
            ("confirm-clear", t.can_clear()),
        ] {
            if let Some(el) = q(&format!("[data-draft={name}]")) {
                toggle(&el, "disabled", busy || !enabled)
            }
        }
    })
}

fn dialog() -> Option<HtmlDialogElement> {
    q(DIALOG)?.dyn_into::<HtmlDialogElement>().ok()
}

fn close() {
    if let Some(d) = dialog() {
        d.close()
    }
}
fn preview() {
    let selected = field("#draft-version").parse::<usize>().ok();
    let allowed = STACK.with(|slot| {
        let b = slot.borrow();
        let Some(t) = b.as_ref() else { return false };
        let Some(i) = selected else { return false };
        let Some(v) = t.entries().get(i) else {
            return false;
        };
        let Some(body) = q(".draft-history-preview") else {
            return false;
        };
        body.set_text_content(None);
        for (title, content) in HEADERS.iter().zip(&v.fields) {
            let (Ok(section), Ok(h), Ok(p)) = (
                doc().create_element("section"),
                doc().create_element("h4"),
                doc().create_element("p"),
            ) else {
                return false;
            };
            h.set_text_content(Some(title));
            p.set_text_content(Some(if content.trim().is_empty() {
                "（空白）"
            } else {
                content
            }));
            let _ = section.append_child(&h);
            let _ = section.append_child(&p);
            let _ = body.append_child(&section);
        }
        t.can_restore(i)
    });
    if let Some(el) = q("[data-draft=restore]") {
        toggle(&el, "disabled", !allowed)
    }
}
fn populate() {
    let Some(select) = q("#draft-version") else {
        return;
    };
    select.set_text_content(None);
    STACK.with(|slot| {
        let b = slot.borrow();
        let Some(t) = b.as_ref() else { return };
        let mut initial = None;
        for (i, v) in t.entries().iter().enumerate().rev() {
            let Ok(opt) = doc().create_element("option") else {
                return;
            };
            let day = js_sys::Date::new(&JsValue::from_f64(v.at as f64));
            let time = format!(
                "{:02}/{:02} {:02}:{:02}:{:02}",
                day.get_month() + 1,
                day.get_date(),
                day.get_hours(),
                day.get_minutes(),
                day.get_seconds()
            );
            let label = if i == t.pos() {
                "目前稿"
            } else {
                v.kind.label()
            };
            opt.set_text_content(Some(&format!("第 {} 筆 · {time} · {label}", i + 1)));
            set(&opt, "value", &i.to_string());
            let _ = select.append_child(&opt);
            if i < t.pos() && t.can_restore(i) && initial.is_none() {
                initial = Some(i)
            }
        }
        if let Some(i) = initial.or_else(|| (0..t.entries().len()).find(|&i| t.can_restore(i))) {
            assign(&select, &i.to_string());
        }
    });
    preview()
}
fn open(button: &Element, clearing: bool) {
    let Some(d) = dialog() else { return };
    text(
        "#draft-dialog-title",
        if clearing {
            "要清空目前草稿嗎？"
        } else {
            "選回草稿版本"
        },
    );
    show("[data-draft-clear]", clearing);
    show("[data-draft-versions]", !clearing);
    show("[data-draft=confirm-clear]", clearing);
    show("[data-draft=restore]", !clearing);
    if !clearing {
        populate()
    }
    ORIGIN.with(|slot| *slot.borrow_mut() = Some(button.clone()));
    if d.show_modal().is_err() {
        note("無法開啟確認視窗，草稿未變更。");
        return;
    }
    if let Some(start) = q(if clearing {
        "[data-draft=cancel]"
    } else {
        "#draft-version"
    }) {
        focus(&start)
    }
}

fn apply(action: &str) {
    if BUSY.get() || PENDING.get() || composing() {
        return;
    }
    if !tab_current() {
        close();
        note("本次登入已變更，請重新整理後再操作。");
        return;
    }
    let selected = field("#draft-version").parse::<usize>().ok();
    let target = STACK.with(|slot| {
        let mut t = slot.borrow_mut();
        let t = t.as_mut()?;
        if current_values().as_ref() != Some(t.current()) {
            return None;
        }
        t.navigate(action, selected, now())
    });
    let Some(values) = target else { return };
    for (el, v) in fields().iter().zip(&values) {
        replace(el, v, |old, new, _| change_end(old, new))
    }
    if matches!(action, "confirm-clear" | "restore") {
        close()
    }
    // The same path as manual edits resets all checks and the signer's input,
    // updates source chips, and requests a version-checked edit and re-evaluation.
    edit();
    note(match action {
        "confirm-clear" => "已清空五欄。可按「復原」取回文字，請重新覆核。",
        "restore" => "已選回這一筆，請重新覆核。",
        "undo" => "已復原上一步，請重新覆核。",
        _ => "已重做上一步，請重新覆核。",
    });
}

pub(super) fn click(el: &Element) {
    let Some(btn) = near(el, "button[data-draft]") else {
        return;
    };
    let command = attr(&btn, "data-draft");
    if matches!(command.as_str(), "cancel" | "close") {
        close();
        return;
    }
    if btn.has_attribute("disabled") || BUSY.get() || PENDING.get() || composing() || !tab_current()
    {
        return;
    }
    match command.as_str() {
        "clear" | "versions" => open(&btn, command == "clear"),
        "undo" | "redo" => apply(&command),
        "confirm-clear"
            if q("#draft-history-dialog[open] [data-draft-clear]:not([hidden])").is_some() =>
        {
            apply(&command)
        }
        "restore"
            if q("#draft-history-dialog[open] [data-draft-versions]:not([hidden])").is_some() =>
        {
            apply(&command)
        }
        _ => {}
    }
}

pub(super) fn init() {
    if data("portal") != "front" {
        return;
    }
    if data("role") != "outgoing" || data("access") != "session" {
        purge(false);
        super::left_behind();
        return;
    }
    let (Some(tools), Some(values), Some(case), Some(d)) = (
        q(".draft-tools"),
        current_values(),
        q("#case-detail"),
        dialog(),
    ) else {
        return;
    };
    if data("case").is_empty() || q(".isbar-form").is_none() {
        return;
    }
    let tab = marker();
    MEMORY_ONLY.set(tab.is_none());
    let context = json!([
        tab,
        data("portal"),
        data("role"),
        data("user-name"),
        data("case"),
        data("reset-epoch"),
        attr(&case, "data-round"),
        attr(&tools, "data-draft-scope")
    ])
    .to_string();
    TAB.with(|t| *t.borrow_mut() = tab);
    let journal = session()
        .and_then(|st| st.get_item(&history_key()).ok().flatten())
        .and_then(|s| Timeline::restore(&s, &context, revision(), &values))
        .unwrap_or_else(|| Timeline::new(values, now()));
    STACK.with(|s| *s.borrow_mut() = Some(journal));
    CONTEXT.with(|s| *s.borrow_mut() = context);
    persist();
    show(".draft-tools", true);
    show_count();
    if let Some(select) = q("#draft-version") {
        listen(&select, "change", |_| preview())
    }
    listen(&d, "close", |_| {
        ORIGIN.with(|slot| {
            if let Some(el) = slot.take() {
                if !el.has_attribute("disabled") {
                    focus(&el);
                } else if let Some(status) = q(".draft-tools-note") {
                    set(&status, "tabindex", "-1");
                    focus(&status);
                }
            }
        })
    });
    let root = doc();
    // 在說明欄選字時也算，存檔後整理說明欄才不會打斷注音。
    let typing = |event: &Event| target(event).is_some_and(|el| el.matches("[data-isbar-field],[name=reviewNote]").unwrap_or(false));
    listen(&root, "compositionstart", move |event| {
        if typing(&event) {
            COMPOSING.set(true);
            super::buttons();
        }
    });
    listen(&root, "compositionend", move |event| {
        if typing(&event) {
            COMPOSING.set(false);
            super::buttons();
            super::catch_up();
        }
    });
    listen(&root, "focusout", |event| {
        if target(&event).is_some_and(|el| el.has_attribute("data-isbar-field")) {
            STACK.with(|slot| {
                if let Some(t) = slot.borrow_mut().as_mut() {
                    t.end_group()
                }
            })
        }
    });
    listen(&root, "keydown", |event| {
        let Some(key) = event.dyn_ref::<web_sys::KeyboardEvent>() else {
            return;
        };
        if key.alt_key()
            || key.is_composing()
            || composing()
            || !(key.ctrl_key() || key.meta_key())
            || q("dialog[open]").is_some()
            || !target(&event).is_some_and(|el| {
                near(&el, ".isbar-form [data-isbar-field],.draft-tools").is_some()
            })
        {
            return;
        }
        let cmd = match key.key().to_ascii_lowercase().as_str() {
            "z" if !key.shift_key() => "undo",
            "z" | "y" => "redo",
            _ => return,
        };
        event.prevent_default();
        if BUSY.get() || PENDING.get() {
            note("正在儲存，完成後可復原或重做。");
            return;
        }
        apply(cmd);
    });
    listen(&win(), "pageshow", |_| {
        if !tab_current() {
            let _ = win().location().reload();
        }
    });
}

pub(super) fn changed(kind: Kind) {
    record(kind);
    show_count();
}
