use super::*;

struct Reader {
    records: Vec<Element>,
    position: usize,
    trigger: Element,
    context: String,
    field: Option<Element>,
}
thread_local! {
    static READER:RefCell<Option<Reader>>=const {RefCell::new(None)};
}
fn draw() {
    READER.with_borrow(|state| {
        let Some(reader) = state else { return };
        let rec = &reader.records[reader.position];
        let content = |s: &str| {
            inside(rec, s)
                .and_then(|e| e.text_content())
                .unwrap_or_default()
        };
        text(".source-reader-context", &reader.context);
        text(
            ".source-position",
            &format!("來源 {} / {}", reader.position + 1, reader.records.len()),
        );
        text("#source-reader-heading", &content("h4"));
        text(
            ".source-meta",
            &format!(
                "{} · {} · {}",
                attr(rec, "data-id"),
                attr(rec, "data-version"),
                attr(rec, "data-time")
            ),
        );
        text(".source-original", &content("p"));
        if let Some(prev) = q("[data-prev]") {
            toggle(&prev, "disabled", reader.position == 0);
        }
        if let Some(next) = q("[data-next]") {
            toggle(
                &next,
                "disabled",
                reader.position + 1 == reader.records.len(),
            );
        }
        show("[data-insert-current]", reader.field.is_some());
    })
}
fn observe(kind: &'static str) {
    if data("role") != "outgoing" || q(".isbar-editor").is_none() {
        return;
    }
    let Some(detail) = q("#case-detail") else {
        return;
    };
    let round = attr(&detail, "data-round");
    if round.is_empty() {
        return;
    }
    let event = format!("{}-{}", now(), (js_sys::Math::random() * 1e10) as u64);
    let payload = json!({"id":data("case"),"event":event,"kind":kind,"round":round});
    spawn_local(async move {
        if fetch("/api/reading", Some(payload)).await.is_err() {
            text("#save-note", "本次來源查閱未能計入統計。")
        }
    });
}
fn open(btn: Element) {
    let scope = near(&btn, "[data-snapshot],.nd-version[data-published-sources]")
        .or_else(|| q(".nd-source-card"));
    let Some(container) = scope else {
        msg("找不到這一版的來源清單。", true);
        return;
    };
    let records = list(Some(&container), ".nd-source");
    let id = attr(&btn, "data-cite-id");
    let ver = attr(&btn, "data-cite-version");
    let index = if id.is_empty() {
        Some(0)
    } else {
        records
            .iter()
            .position(|el| attr(el, "data-id") == id && attr(el, "data-version") == ver)
    };
    let Some(position) = index.filter(|v| *v < records.len()) else {
        msg("此引用在當版快照中找不到，請核對紀錄與版本。", true);
        return;
    };
    let field = near(&btn, ".isbar-field").and_then(|el| inside(&el, "textarea"));
    let context = attr(&container, "data-source-ctx");
    READER.set(Some(Reader {
        records,
        position,
        trigger: btn,
        context,
        field,
    }));
    draw();
    if dialog().show_modal().is_ok() {
        observe("open")
    }
}
/// 來源欄固定在稿件旁時，引用直接在欄內標出，稿件停在原位。再點一次取消標示。
/// 單欄版面、首次核對與舊版快照旁沒有本版來源欄，由呼叫端改開逐筆檢視。
fn mark(btn: &Element) -> bool {
    let beside = near(btn, ".nd-main").is_some()
        && near(btn, "[data-snapshot],.nd-version").is_none()
        && q(".nd-columns:not(.shift-first-check)>.nd-side")
            .and_then(|side| win().get_computed_style(&side).ok().flatten())
            .and_then(|css| css.get_property_value("position").ok())
            .is_some_and(|v| v == "sticky");
    if !beside {
        return false;
    }
    let id = attr(btn, "data-cite-id");
    let ver = attr(btn, "data-cite-version");
    let Some(rec) = all(".nd-source-card .nd-source")
        .into_iter()
        .find(|el| attr(el, "data-id") == id && attr(el, "data-version") == ver)
    else {
        return false;
    };
    let repeated = rec.has_attribute("data-cited");
    for el in all(".nd-source[data-cited]") {
        toggle(&el, "data-cited", false);
    }
    if repeated {
        text("[data-cited-note]", "已取消標示。");
        observe("return");
        return true;
    }
    toggle(&rec, "data-cited", true);
    if let Some(list) = near(&rec, ".nd-sources") {
        let offset = rec.get_bounding_client_rect().top() - list.get_bounding_client_rect().top();
        list.set_scroll_top(list.scroll_top() + offset as i32);
    }
    let part = |sel: &str| inside(&rec, sel).and_then(|e| e.text_content()).unwrap_or_default();
    text(
        "[data-cited-note]",
        &format!("來源欄已標出 {id}，{}。{}", part("h4"), part("p")),
    );
    observe("open");
    true
}
fn dialog() -> HtmlDialogElement {
    q("#evidence-reader").unwrap().unchecked_into()
}
pub(super) fn click(el: &Element) {
    if let Some(btn) = near(el, "[data-browse-sources],[data-cite-id],[data-add-source]") {
        if !btn.has_attribute("data-cite-id") || !mark(&btn) {
            open(btn);
        }
        return;
    }
    if near(el, "[data-close]").is_some() {
        dialog().close();
        return;
    }
    if near(el, "[data-prev],[data-next]").is_some() {
        READER.with_borrow_mut(|r| {
            if let Some(s) = r {
                if near(el, "[data-prev]").is_some() {
                    s.position = s.position.saturating_sub(1)
                } else {
                    s.position = (s.position + 1).min(s.records.len() - 1)
                }
            }
        });
        draw();
        observe("open");
        return;
    }
    if near(el, "[data-insert-current]").is_some() {
        READER.with_borrow(|state| {
            let Some(r) = state else { return };
            let Some(field) = r.field.as_ref() else {
                return;
            };
            let rec = &r.records[r.position];
            let token = format!(
                "［{}・{}］",
                attr(rec, "data-id"),
                attr(rec, "data-version")
            );
            let textarea = field.unchecked_ref::<HtmlTextAreaElement>();
            let content = textarea.value();
            let start = textarea
                .selection_start()
                .ok()
                .flatten()
                .unwrap_or(content.encode_utf16().count() as u32);
            let index = if start == 0 {
                content.encode_utf16().count() as u32
            } else {
                start
            };
            let _ = textarea.set_range_text_with_start_and_end(&token, index, index);
            let at = index + token.encode_utf16().count() as u32;
            let _ = textarea.set_selection_range(at, at);
            editor::edit();
        });
        dialog().close();
        return;
    }
    if let Some(src) = near(el, "[data-profile-source]") {
        let id = attr(&src, "data-profile-source");
        if let Some(rec) = all("[data-source-record]")
            .into_iter()
            .find(|r| attr(r, "data-source-record") == id)
        {
            set(&src, "data-cite-id", &id);
            set(&src, "data-cite-version", &attr(&rec, "data-version"));
            open(src);
        }
    }
    if let Some(btn) = near(el, "[data-jump]") {
        let selector = if attr(&btn, "data-jump") == "sources" {
            ".nd-source-card h3"
        } else {
            ".nd-stage-card h3"
        };
        if let Some(h) = q(selector) {
            set(&h, "tabindex", "-1");
            focus(&h);
            h.scroll_into_view();
        }
    }
}
pub(super) fn init() {
    if q(".nd-source").is_some() {
        let d = doc().create_element("dialog").unwrap();
        d.set_id("evidence-reader");
        d.set_class_name("source-reader");
        set(&d, "aria-labelledby", "source-reader-heading");
        d.set_inner_html(r#"<header><span class="source-reader-context"></span><button type="button" class="source-close" data-close autofocus>關閉</button></header><div class="source-sheet" aria-live="polite" aria-atomic="true"><small class="source-position"></small><h2 id="source-reader-heading"></h2><p class="source-meta"></p><p class="source-original"></p></div><footer><button type="button" data-prev>← 上一筆</button><button type="button" data-insert-current>加入此來源</button><button type="button" data-next>下一筆 →</button></footer>"#);
        listen(&d, "close", move |_| {
            if let Some(state) = READER.take() {
                let origin = state.field.as_ref().unwrap_or(&state.trigger);
                focus(origin);
                if doc().active_element().as_ref() == Some(origin) {
                    observe("return")
                }
            }
        });
        let _ = doc().body().unwrap().append_child(&d);
    }
    listen(&doc(), "keydown", move |e| {
        if e.dyn_ref::<web_sys::KeyboardEvent>()
            .is_some_and(|k| k.key() == "Escape")
            && q("dialog[open]").is_none()
        {
            if let Some(panel) = q(".shift-bed-detail[open]") {
                toggle(&panel, "open", false);
                if let Some(summary) = inside(&panel, "summary") {
                    focus(&summary)
                }
            }
        }
    });
    listen(&doc(), "pointerdown", move |e| {
        if let Some(el) = target(&e) {
            // This is now an inline disclosure. Collapsing it on pointerdown
            // would move the following controls out from under a tap.
            if el.tag_name() == "DIALOG" {
                if let Some(m) = e.dyn_ref::<web_sys::MouseEvent>() {
                    let bounds = el.get_bounding_client_rect();
                    let (x, y) = (m.client_x() as f64, m.client_y() as f64);
                    if x < bounds.left()
                        || x > bounds.right()
                        || y < bounds.top()
                        || y > bounds.bottom()
                    {
                        el.unchecked_into::<HtmlDialogElement>().close();
                    }
                }
            }
        }
    });
}
