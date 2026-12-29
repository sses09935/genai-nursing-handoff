//! Classroom notes live only in the current browser. Never POST them to the
//! station, write them to clinical state, or treat them as verified peer work.
use super::*;
#[path = "../../src/render/peer/form.rs"]
mod form;
use form::{Field, Kind, IDS, SET};
use std::collections::BTreeMap;
use web_sys::{Blob, BlobPropertyBag, Url};

type Book = BTreeMap<String, String>;
type Checked<T> = Result<T, &'static str>;
const FORMAT: &str = "handoff.local-peer.v1";
const RELEASE: &str = env!("CARGO_PKG_VERSION");
// A patch release keeps the local workbook in its original per-site slot.
// A different station or browser can only restore a hand-picked JSON file.
const STORAGE_RELEASE: &str = "4.2.0";
const LIMIT: usize = 512 * 1024;
const LOCKED: &str = "無法寫入此瀏覽器，原紀錄未變。請先下載目前內容，再離開此頁。";
const CONFLICT: &str = "其他分頁已更新，這次未覆蓋。請先下載目前內容，再重新整理比對。";
const NO_LOAD: &str = "本機現有進度無法核對，未更動原檔。此頁只供暫存，請先下載再離開。";

fn empty() -> Book {
    form::fields()
        .map(|f| (f.id.to_owned(), String::new()))
        .collect()
}
fn valid(f: Field, v: &str) -> bool {
    v.encode_utf16().count() <= f.limit()
        && !v
            .chars()
            .any(|c| c.is_control() && (!matches!(f.kind, Kind::Note) || !matches!(c, '\n' | '\t')))
        && match f.kind {
            Kind::Pick(items) => v.is_empty() || items.contains(&v),
            _ => true,
        }
}
fn checked(book: &Book) -> Checked<()> {
    if book.len() != form::fields().count()
        || !form::fields().all(|f| book.get(f.id).is_some_and(|v| valid(f, v)))
    {
        return Err("欄位缺漏、名稱不同、字數超限或選項不合。未變更原紀錄。");
    }
    Ok(())
}
fn payload(book: &Book, saved: i64) -> Checked<String> {
    checked(book)?;
    if !(0..=253_402_300_799_999).contains(&saved) {
        return Err("時間超出本機可用範圍。");
    }
    serde_json::to_string_pretty(&json!({"format":FORMAT,"release":RELEASE,"set":SET,
        "week":15,"group":5,"partner":6,"recheck":IDS,"status":"self-report-unverified","savedMs":saved,"fields":book}))
        .map_err(|_|"無法產生本機進度 JSON。")
}
// In this two-level schema every value below fields is a string. Once the
// object shape has been validated, surplus property separators mean duplicate
// keys even when the original spellings use escaped Unicode.
fn separators(input: &str) -> usize {
    let mut escaped = false;
    let mut quoted = false;
    let mut count = 0;
    for b in input.bytes() {
        if escaped {
            escaped = false;
            continue;
        }
        match b {
            b'\\' if quoted => escaped = true,
            b'"' => quoted = !quoted,
            b':' if !quoted => count += 1,
            _ => {}
        }
    }
    count
}
fn decode(raw: &str) -> Checked<(Book, &'static str)> {
    if raw.len() > LIMIT {
        return Err("檔案超過 512 KiB。請貼上本機進度檔，不要貼試跑原件。");
    }
    let value = serde_json::from_str::<Value>(raw.trim().trim_start_matches('\u{FEFF}'))
        .map_err(|_| "無法讀取 JSON。請貼上完整內容，原紀錄未變。")?;
    let root = value
        .as_object()
        .ok_or("請使用本機工作站的第 15 週進度檔。")?;
    if root.len() != 10
        || value["format"] != FORMAT
        || value["week"] != 15
        || value["group"] != 5
        || value["partner"] != 6
        || value["set"] != SET
        || value["recheck"] != json!(IDS)
        || (value["release"] != RELEASE && value["release"] != STORAGE_RELEASE && value["release"] != "4.2.1")
        || value["status"] != "self-report-unverified"
        || !value["savedMs"]
            .as_i64()
            .is_some_and(|v| (0..=253_402_300_799_999).contains(&v))
    {
        return Err("本機格式、版號、題庫、週次或組別不符。請勿貼上正式網站進度或系統自測檔。");
    }
    let fields = value["fields"].as_object().ok_or("找不到本機進度欄位。")?;
    if separators(raw) != root.len() + fields.len() {
        return Err("欄位鍵重複，未變更原紀錄。");
    }
    let mut book = Book::new();
    for (key, text) in fields {
        book.insert(
            key.to_string(),
            text.as_str()
                .ok_or("填表內容應為文字，未變更原紀錄。")?
                .to_string(),
        );
    }
    checked(&book)?;
    Ok((
        book,
        if value["release"] == "4.2.1" { "4.2.1" } else if value["release"] == RELEASE {
            RELEASE
        } else {
            STORAGE_RELEASE
        },
    ))
}
fn parse(raw: &str) -> Checked<Book> {
    decode(raw).map(|(b, _)| b)
}
fn file_source(bytes: &[u8]) -> Checked<&str> {
    if bytes.is_empty() || bytes.len() > LIMIT {
        return Err("請選擇有內容且未超過 512 KiB 的本機進度檔，原紀錄未變。");
    }
    std::str::from_utf8(bytes).map_err(|_| "檔案無法讀成 UTF-8 文字，原紀錄未變。")
}
fn answered(book: &Book, k: &str) -> bool {
    book.get(k).is_some_and(|s| !s.trim().is_empty())
}
fn filled(book: &Book, set: &[Field]) -> bool {
    set.iter().all(|f| answered(book, f.id))
}
fn counters(b: &Book) -> [usize; 3] {
    [
        form::CARDS.iter().filter(|r| filled(b, *r)).count(),
        form::RECHECK.iter().filter(|r| filled(b, *r)).count(),
        [
            answered(b, "worst"),
            answered(b, "kind") && answered(b, "resolution"),
            answered(b, "approval"),
        ]
        .iter()
        .filter(|ok| **ok)
        .count(),
    ]
}
fn governance_fields(book: &Book) -> usize {
    form::GOVERNANCE
        .iter()
        .filter(|f| answered(book, f.id))
        .count()
}
fn progress(book: Option<&Book>) -> [String; 5] {
    let Some(b) = book else {
        return [
            "—".into(),
            "—".into(),
            "—".into(),
            "—".into(),
            "無法判讀本機進度及活動來源。同學實測與正式網站進度均未核對。".into(),
        ];
    };
    let [cards, recheck, ticket] = counters(b);
    let activity = match b.get("activity").map(String::as_str) {
        Some("第 5 組自行演練") => "已選第 5 組自行演練，未計為同學實測。",
        Some("第 6 組互測（自行登錄）") => {
            "已選第 6 組互測，僅為自行登錄，同學實測待核對。"
        }
        _ => "尚未選擇活動來源，同學實測待核對。",
    };
    [
        format!("{cards}／2"),
        format!("{recheck}／4"),
        format!("{}／{}", governance_fields(b), form::GOVERNANCE.len()),
        format!("{ticket}／3"),
        format!("{activity}正式網站進度未核對。"),
    ]
}
fn totals(b: &Book, phase: usize) -> String {
    let mut count = 0;
    let mut passed = 0;
    for row in &form::RECHECK {
        match b[row[phase].id].as_str() {
            "通過" => {
                passed += 1;
                count += 1
            }
            "未通過" => count += 1,
            _ => {}
        }
    }
    if count == 0 {
        return "尚無可判定結果".into();
    }
    format!(
        "通過 {passed}／{count} 題，另有 {} 題待判",
        IDS.len() - count
    )
}

#[derive(Default)]
struct Workbook {
    store_key: Option<String>,
    last_saved: Option<String>,
    fields: Book,
    previous: Option<Book>,
    candidate: Option<Operation>,
    locked: Option<&'static str>,
}
enum Operation {
    Replace(Book, &'static str),
    Clear,
    Undo,
}
thread_local! {
    static DATA:RefCell<Workbook>=RefCell::new(Workbook::default());
    static READ_ID:Cell<u32>=const {Cell::new(0)};
}
fn new_read_id() -> u32 {
    READ_ID.set(READ_ID.get().wrapping_add(1));
    READ_ID.get()
}
fn local() -> Checked<web_sys::Storage> {
    win().local_storage().ok().flatten().ok_or(LOCKED)
}
fn load(k: &str) -> Checked<Option<String>> {
    local()?.get_item(k).map_err(|_| LOCKED)
}
fn admin_session() -> bool {
    data("access") == "session" && data("portal") == "back" && data("role") == "admin"
}
fn storage_key(health: &Value) -> Option<String> {
    if health["app"] != "handoff-station" || health["release"] != RELEASE {
        return None;
    }
    let site = health["site"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))?;
    Some(format!(
        "{FORMAT}.{STORAGE_RELEASE}.{SET}.{}.{site}",
        IDS.join("-")
    ))
}
async fn station_key() -> Option<String> {
    storage_key(&fetch("/admin/api/health", None).await.ok()?)
}
fn show_progress(root: &Element, key: Option<&str>) {
    if !admin_session() {
        return;
    }
    // Empty storage means zero entries. Unavailable or invalid data must not
    // be rendered as a real zero. Only fixed labels and counts leave here.
    let book = key.and_then(|k| match load(k) {
        Ok(Some(raw)) => parse(&raw).ok(),
        Ok(None) => Some(empty()),
        Err(_) => None,
    });
    let labels = ["cards", "recheck", "governance", "ticket", "status"];
    for (name, content) in labels.into_iter().zip(progress(book.as_ref())) {
        if let Some(el) = inside(root, &format!("[data-progress={name}]")) {
            el.set_text_content(Some(&content));
        }
    }
}
pub(super) fn dashboard() {
    let Some(root) = q("[data-peer-dashboard]").filter(|_| admin_session()) else {
        return;
    };
    spawn_local(async move {
        let key = station_key().await;
        show_progress(&root, key.as_deref());
        for event in ["storage", "pageshow", "focus"] {
            let root = root.clone();
            let key = key.clone();
            listen(&win(), event, move |_| show_progress(&root, key.as_deref()));
        }
    });
}

impl Workbook {
    fn read_current(&mut self) -> Checked<()> {
        let key = self.store_key.as_deref().ok_or(LOCKED)?;
        let saved = load(key)?;
        let fields = match &saved {
            Some(v) => parse(v).map_err(|_| NO_LOAD)?,
            None => empty(),
        };
        self.last_saved = saved;
        self.fields = fields;
        self.previous = None;
        self.locked = None;
        Ok(())
    }
    fn write(&mut self, next: &Book, remove: bool) -> Checked<()> {
        if let Some(e) = self.locked {
            return Err(e);
        }
        let key = self.store_key.as_deref().ok_or(LOCKED)?;
        let store = local()?;
        if load(key)? != self.last_saved {
            return Err(CONFLICT);
        }
        let saved = if remove {
            store.remove_item(key).map_err(|_| LOCKED)?;
            None
        } else {
            let raw = payload(next, now())?;
            store.set_item(key, &raw).map_err(|_| LOCKED)?;
            Some(raw)
        };
        if load(key)? != saved {
            return Err(CONFLICT);
        }
        self.last_saved = saved;
        Ok(())
    }
}
fn status(text_value: &str, ok: bool) {
    text("#peer-state", text_value);
    if let Some(el) = q("#peer-state") {
        toggle(&el, "data-peer-warning", !ok)
    }
}
fn feedback(value: &str) {
    text("#peer-message", value);
    if let Some(el) = q("#peer-message") {
        focus(&el);
    }
}
fn replace_form(b: &Book) {
    for el in all("[data-peer-field]") {
        if let Some(v) = b.get(&attr(&el, "data-peer-field")) {
            assign(&el, v)
        }
    }
}
fn update(b: &Book) {
    new_read_id();
    let [cards, recheck, ticket] = counters(b);
    text("#peer-filled", &format!("{cards}／2"));
    text("#peer-rechecked", &format!("{recheck}／4"));
    text("#peer-answered", &format!("{ticket}／3"));
    text(
        "#peer-activity",
        match b["activity"].as_str() {
            "第 5 組自行演練" => "第 5 組自行演練。未計為第 6 組實測或審閱。",
            "第 6 組互測（自行登錄）" if cards == 2 && filled(b, &form::PEOPLE) => {
                "第 6 組互測已自填，仍須核對原件及人員。此頁不代替人工簽核。"
            }
            "第 6 組互測（自行登錄）" => "第 6 組互測資料尚未填齊。填寫不等於簽核。",
            _ => "尚無可核對的第 6 組互測紀錄。填寫不等於人工簽核。",
        },
    );
    let reveal = answered(b, "g01_actual") && answered(b, "g09_actual");
    for el in all("[data-peer-reveal]") {
        toggle(&el, "hidden", !reveal)
    }
    show("#peer-blind-hint", !reveal);
    text(
        "#peer-counts",
        &format!("自填紀錄　改前{}。改後{}。", totals(b, 0), totals(b, 1)),
    );
    if let Some(btn) = q("[data-peer-act=undo]") {
        toggle(
            &btn,
            "disabled",
            DATA.with(|s| s.borrow().previous.is_none()),
        )
    }
    if let Some(btn) = q("[data-peer-act=clear]") {
        toggle(&btn, "disabled", !b.values().any(|s| !s.is_empty()));
    }
    fill("#peer-export", "");
    show("#peer-copybox", false);
}
fn edit(book: &mut Book, spec: Field, input: String) -> Option<&'static str> {
    book.insert(spec.id.into(), input);
    // Only clear the judgment for the changed original. Keep the reviewer’s
    // notes so they can be checked against both versions.
    let row = form::CARDS
        .iter()
        .find(|r| r[0].id == spec.id && answered(book, r[2].id))?;
    book.insert(row[2].id.into(), String::new());
    Some(row[2].id)
}
fn changed(el: &Element) {
    let key = attr(el, "data-peer-field");
    let Some(spec) = form::fields().find(|f| f.id == key) else {
        return;
    };
    let input = value(el);
    let change = DATA.with(|s| {
        let mut data = s.borrow_mut();
        if data.fields.get(spec.id) == Some(&input) {
            return None;
        }
        let mut next = data.fields.clone();
        let invalidate = edit(&mut next, spec, input);
        let result = checked(&next).and_then(|_| data.write(&next, false));
        // Never hide unsaved edits by replacing a failing write with stored data.
        data.fields = next.clone();
        data.candidate = None;
        data.previous = None;
        Some((next, result, invalidate))
    });
    let Some((b, result, invalidate)) = change else {
        return;
    };
    // On a stacked layout, opening card A's review moves the answer field
    // on card B. Measure only while crossing the disclosure boundary. The
    // new rectangle already includes any native browser scroll anchoring.
    let will_open = answered(&b, "g01_actual") && answered(&b, "g09_actual");
    let anchor = (matches!(spec.id, "g01_actual" | "g09_actual")
        && doc().active_element().as_ref() == Some(el)
        && q("[data-peer-reveal]").is_some_and(|panel| panel.has_attribute("hidden") == will_open))
        .then(|| el.get_bounding_client_rect().top());
    if let Some(verdict) = invalidate {
        fill(&format!("#peer-{verdict}"), "");
    }
    update(&b);
    text("#peer-message", "");
    DIRTY.set(result.is_err());
    match result {
        Ok(()) if invalidate.is_some() => status("實際輸出已變更，這張卡請重新核對判定。", true),
        Ok(()) => status("已自動保存本機進度。資料只在此工作站和瀏覽器使用。", true),
        Err(e) => status(&format!("「{}」尚未儲存。{e}", spec.label), false),
    }
    if let Some(top) = anchor {
        if doc().active_element().as_ref() == Some(el) {
            let movement = el.get_bounding_client_rect().top() - top;
            if movement.is_finite() && movement.abs() > 0.5 {
                let position = win().scroll_y().unwrap_or_default() + movement;
                win().scroll_to_with_x_and_y(0., position.max(0.));
            }
        }
    }
}
fn export() -> Checked<String> {
    DATA.with(|s| payload(&s.borrow().fields, now()))
}
fn manual(raw: &str) {
    fill("#peer-export", raw);
    show("#peer-copybox", true);
    if let Some(el) = q("#peer-export") {
        focus(&el);
        if let Some(area) = el.dyn_ref::<HtmlTextAreaElement>() {
            area.select();
        }
    }
}
fn copy(raw: String) {
    manual(&raw);
    text("#peer-message", "若無法自動複製，請使用已選取的文字。");
    let nav = win().navigator();
    let Some(cb) = js_sys::Reflect::get(&nav, &JsValue::from_str("clipboard"))
        .ok()
        .and_then(|v| v.dyn_into::<web_sys::Clipboard>().ok())
    else {
        return;
    };
    let future = cb.write_text(&raw);
    spawn_local(async move {
        let ok = JsFuture::from(future).await.is_ok();
        if field("#peer-export") == raw {
            text(
                "#peer-message",
                if ok {
                    "已複製本機進度 JSON。"
                } else {
                    "無法存取剪貼簿。請手動複製已選取的文字。"
                },
            );
        }
    })
}
fn download(raw: &str) -> Result<(), JsValue> {
    let chunks = js_sys::Array::new();
    chunks.push(&JsValue::from_str(raw));
    let options = BlobPropertyBag::new();
    options.set_type("application/json;charset=utf-8");
    let blob = Blob::new_with_str_sequence_and_options(&chunks, &options)?;
    let a = doc()
        .create_element("a")?
        .dyn_into::<web_sys::HtmlAnchorElement>()?;
    let url = Url::create_object_url_with_blob(&blob)?;
    a.set_href(&url);
    a.set_download("護理交接班_第15週_本機填表進度.json");
    let attachment = doc()
        .body()
        .ok_or(JsValue::NULL)
        .and_then(|body| body.append_child(&a).map(|_| ()));
    if attachment.is_ok() {
        a.click();
        a.remove();
    }
    once_after(5500, move || {
        let _ = Url::revoke_object_url(&url);
    });
    attachment
}
fn confirm_dialog() -> Option<HtmlDialogElement> {
    q("#peer-confirm")?.dyn_into().ok()
}
fn prompt(op: Operation) {
    new_read_id();
    let Some(d) = confirm_dialog() else { return };
    let preview = match &op {
        Operation::Replace(b, source) => {
            let [cards, recheck, ticket] = counters(b);
            let governance = governance_fields(b);
            let filled = b.values().filter(|v| !v.trim().is_empty()).count();
            let previous = DATA.with(|s| {
                s.borrow()
                    .fields
                    .values()
                    .filter(|v| !v.trim().is_empty())
                    .count()
            });
            format!("來源版本 {source} · 題庫 {SET}\n互測卡 {cards}／2，回測 {recheck}／4\n治理 {governance}／7 欄，出場券 {ticket}／3\n將以檔案中的 {filled} 欄取代目前兩頁已填的 {previous} 欄。未填欄位會清空。交班資料與系統試跑會保留。")
        }
        Operation::Clear => {
            "即將清除此瀏覽器保存的互測、回測、治理和出場券。交班稿與系統試跑會保留。".into()
        }
        Operation::Undo => {
            "即將還原本頁上一次取代前的內容。若離開這一頁或再次編輯便不能回復。".into()
        }
    };
    text("#peer-preview", &preview);
    text(
        "[data-peer-act=confirm]",
        match &op {
            Operation::Replace(..) => "確認取代兩頁",
            Operation::Clear => "確認清除兩頁",
            Operation::Undo => "確認復原",
        },
    );
    if d.show_modal().is_err() {
        feedback("無法顯示確認視窗，原紀錄未變。");
        return;
    }
    DATA.with(|s| s.borrow_mut().candidate = Some(op));
    if let Some(btn) = q("[data-peer-act=cancel]") {
        focus(&btn)
    }
}
fn apply() {
    let Some(d) = confirm_dialog().filter(|dlg| dlg.open()) else {
        return;
    };
    let result = DATA.with(|s| -> Checked<(Book, &'static str)> {
        let mut data = s.borrow_mut();
        let (book, clear, undo, note) = match data
            .candidate
            .take()
            .ok_or("待核對內容已改變，請重新預覽。")?
        {
            Operation::Replace(b, _) => (
                b,
                false,
                false,
                "已匯入兩頁本機進度。內容為自行登錄，尚待核對。",
            ),
            Operation::Clear => (
                empty(),
                true,
                false,
                "已清除本機填表紀錄。要復原請在離開頁面或繼續輸入前按「復原上次取代」。",
            ),
            Operation::Undo => (
                data.previous.clone().ok_or("沒有可復原的內容。")?,
                false,
                true,
                "已復原上一份本機進度。",
            ),
        };
        data.write(&book, clear)?;
        let previous = std::mem::replace(&mut data.fields, book.clone());
        data.previous = (!undo).then_some(previous);
        Ok((book, note))
    });
    d.close();
    match result {
        Ok((book, note)) => {
            replace_form(&book);
            update(&book);
            fill("#peer-import", "");
            if let Some(el) = q("#peer-import-panel") {
                toggle(&el, "open", false)
            }
            DIRTY.set(false);
            status("本機進度已更新。", true);
            feedback(note)
        }
        Err(e) => {
            status(e, false);
            feedback("未取代兩頁原有紀錄。請確認資料與本機儲存狀態。")
        }
    }
}
fn preview(raw: &str) {
    match decode(raw) {
        Ok((book, source)) => {
            text("#peer-message", "");
            prompt(Operation::Replace(book, source));
        }
        Err(e) => feedback(e),
    }
}
fn pick_file(input: HtmlInputElement) {
    let id = new_read_id();
    let Some(file) = input.files().and_then(|files| files.get(0)) else {
        return;
    };
    // Clear the native selection immediately so choosing the same file twice
    // still fires a change event. No file name or contents go to the server.
    input.set_value("");
    if !(1.0..=LIMIT as f64).contains(&file.size()) {
        feedback("請選擇有內容且未超過 512 KiB 的本機進度檔，原紀錄未變。");
        return;
    }
    text("#peer-message", "正在瀏覽器檢查本機進度檔。");
    spawn_local(async move {
        let bytes = JsFuture::from(file.array_buffer()).await;
        if READ_ID.get() != id || !admin_session() {
            return;
        }
        let Ok(bytes) = bytes else {
            feedback("讀取檔案失敗，原紀錄未變。可重新選取，或改用貼上。");
            return;
        };
        let bytes = js_sys::Uint8Array::new(&bytes).to_vec();
        match file_source(&bytes) {
            Ok(s) => preview(s),
            Err(e) => feedback(e),
        }
    });
}
fn action(el: &Element) {
    let Some(btn) = near(el, "button[data-peer-act]") else {
        return;
    };
    if btn.has_attribute("disabled") {
        return;
    }
    new_read_id();
    let cmd = attr(&btn, "data-peer-act");
    match cmd.as_str() {
        "download" | "show" | "copy" => match export() {
            Ok(raw) => match cmd.as_str() {
                "download" => {
                    if download(&raw).is_ok() {
                        feedback("已送出進度檔下載要求，請在瀏覽器確認檔案。")
                    } else {
                        manual(&raw);
                        text("#peer-message", "下載受限，請手動複製已選取的文字。")
                    }
                }
                "copy" => copy(raw),
                _ => {
                    manual(&raw);
                    text("#peer-message", "已選取兩頁的本機進度 JSON。")
                }
            },
            Err(e) => feedback(e),
        },
        "inspect" => preview(&field("#peer-import")),
        "clear" => prompt(Operation::Clear),
        "undo" => prompt(Operation::Undo),
        "cancel" => {
            if let Some(d) = confirm_dialog() {
                DATA.with(|s| s.borrow_mut().candidate = None);
                d.close()
            }
        }
        "confirm" => apply(),
        _ => {}
    }
}
fn external_update() {
    if DIRTY.get() || q("#peer-confirm[open]").is_some() {
        return;
    }
    let result = DATA.with(|s| -> Checked<Option<Book>> {
        let mut d = s.borrow_mut();
        if d.locked.is_some() {
            return Ok(None);
        }
        let Some(k) = d.store_key.as_ref() else {
            return Ok(None);
        };
        if load(k)? == d.last_saved {
            return Ok(None);
        }
        // A concurrent save never replaces the field in which someone is typing.
        if q("[data-peer-field]:focus").is_some() {
            return Err(CONFLICT);
        }
        d.read_current()?;
        Ok(Some(d.fields.clone()))
    });
    match result {
        Ok(Some(book)) => {
            replace_form(&book);
            update(&book);
            status("已讀取另一分頁的新進度。", true);
        }
        Err(CONFLICT) => status(CONFLICT, false),
        Err(_) => status("其他分頁有變化，無法核對新檔。請先下載目前內容。", false),
        _ => {}
    }
}
pub(super) fn init() {
    let Some(root) = q("[data-peer-page]") else {
        return;
    };
    if !admin_session() {
        return;
    }
    if attr(&root, "data-peer-set") != SET
        || attr(&root, "data-peer-total") != form::fields().count().to_string()
    {
        status("表單與程式版本不符，請關閉並重新開啟工作站。", false);
        return;
    }
    spawn_local(async move {
        let mut data = Workbook {
            store_key: station_key().await,
            fields: empty(),
            ..Workbook::default()
        };
        if let Err(e) = data.read_current() {
            data.locked = Some(e);
            status(e, false)
        } else {
            status("填寫後自動保存於此瀏覽器。可下載進度檔跨裝置帶回。", true);
        }
        let b = data.fields.clone();
        DATA.with(|s| *s.borrow_mut() = data);
        replace_form(&b);
        update(&b);
        if let Some(picker) = inside(&root, "#peer-file") {
            listen(&picker, "change", |ev| {
                if let Some(file) =
                    target(&ev).and_then(|el| el.dyn_into::<HtmlInputElement>().ok())
                {
                    pick_file(file);
                }
            });
        }
        if let Some(paste) = inside(&root, "#peer-import") {
            listen(&paste, "input", |_| {
                new_read_id();
                text("#peer-message", "");
            });
        }
        for event in ["input", "change"] {
            listen(&root, event, |ev| {
                if let Some(el) = target(&ev).filter(|el| el.has_attribute("data-peer-field")) {
                    changed(&el)
                }
            });
        }
        listen(&root, "click", |ev| {
            if let Some(el) = target(&ev) {
                action(&el)
            }
        });
        listen(&win(), "storage", |_| external_update());
        listen(&win(), "pageshow", |_| external_update());
        show("#peer-state", true);
        if let Some(body) = q("#peer-edit") {
            toggle(&body, "disabled", false)
        }
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dashboard_reports_counts_and_source_but_no_free_text() {
        let mut book = empty();
        let initial = progress(Some(&book));
        assert_eq!(&initial[..4], ["0／2", "0／4", "0／7", "0／3"]);
        assert!(initial[4].contains("尚未選擇活動來源"));
        let unknown = progress(None);
        assert_eq!(&unknown[..4], ["—", "—", "—", "—"]);
        assert!(unknown[4].contains("無法判讀"));
        for f in form::fields() {
            let sample = match f.kind {
                Kind::Pick(items) => items[0],
                _ => "只在表單可見的驗收代碼",
            };
            book.insert(f.id.into(), sample.to_owned());
        }
        checked(&book).unwrap();
        let full = progress(Some(&book));
        assert_eq!(&full[..4], ["2／2", "4／4", "7／7", "3／3"]);
        assert!(full[4].contains("第 6 組") && full[4].contains("同學實測待核對"));
        assert!(full.iter().all(|s| !s.contains("驗收代碼")));
        book.insert("activity".into(), "第 5 組自行演練".into());
        book.insert("event".into(), "    ".into());
        book.insert("resolution".into(), String::new());
        let practice = progress(Some(&book));
        assert_eq!(&practice[..4], ["2／2", "4／4", "6／7", "2／3"]);
        assert!(practice[4].contains("未計為同學實測"));
        for row in [initial, unknown, full, practice] {
            assert!(row[4].contains("正式網站"));
        }
    }
    #[test]
    fn local_file_supports_prior_patch_but_not_another_scope() {
        let mut book = empty();
        book.insert("event".into(), "合成演練，等待查核".to_owned());
        let mut doc: Value = serde_json::from_str(&payload(&book, 10).unwrap()).unwrap();
        assert_eq!(doc["release"], RELEASE);
        for version in ["4.2.0", "4.2.1", RELEASE] {
            doc["release"] = json!(version);
            let bytes = serde_json::to_vec(&doc).unwrap();
            let (got, shown_version) = decode(file_source(&bytes).unwrap()).unwrap();
            assert_eq!(got, book);
            assert_eq!(shown_version, version);
        }
        for (key, value) in [
            ("release", json!("4.1.0")),
            ("release", json!("4.9.9")),
            ("release", json!(null)),
            ("group", json!(1)),
            ("partner", json!("6")),
            ("week", json!(16)),
            ("status", json!("approved")),
            ("recheck", json!(["G01", "G09", "G02", "G04"])),
        ] {
            let mut bad = doc.clone();
            bad["release"] = json!("4.2.0");
            bad[key] = value;
            let bytes = serde_json::to_vec(&bad).unwrap();
            assert!(decode(file_source(&bytes).unwrap()).is_err());
        }
        assert!(file_source(&[0xff, 0xfe]).is_err());
        assert!(file_source(&[]).is_err());
        assert!(file_source(&vec![b' '; LIMIT + 1]).is_err());
        assert!(decode(file_source(br#"{"fields":"#.as_slice()).unwrap()).is_err());
    }
    #[test]
    fn dashboard_uses_same_site_slot_as_the_original_workbook() {
        let site = "d".repeat(64);
        let mut v = json!({"app":"handoff-station", "release": RELEASE, "site":site});
        let key = storage_key(&v).unwrap();
        assert_eq!(
            key,
            format!("handoff.local-peer.v1.4.2.0.TW-G15-1.0.G01-G09-G03-G06.{site}")
        );
        v["site"] = json!("e".repeat(64));
        assert_ne!(storage_key(&v).unwrap(), key);
        v["site"] = json!("z".repeat(64));
        assert!(storage_key(&v).is_none());
        v["site"] = json!(site);
        v["release"] = json!("4.1.0");
        assert!(storage_key(&v).is_none());
    }
    #[test]
    fn roundtrip_all_fields_keeps_literal_user_input() {
        let mut b = empty();
        b.insert(
            "g01_actual".into(),
            "原件：<script>測試</script>\n引號 \"a:b\" 和反斜線 \\:".into(),
        );
        b.insert("event".into(), "品管回測".into());
        b.insert("kind".into(), "語意模糊".into());
        let raw = payload(&b, 1234).unwrap();
        assert_eq!(parse(&raw).unwrap(), b);
        assert_eq!(counters(&b), [0; 3]);
        assert_eq!(parse(&format!("\u{FEFF}{raw}")).unwrap(), b);
    }
    #[test]
    fn wrong_scope_revision_and_duplicate_keys_are_rejected() {
        let raw = payload(&empty(), 555).unwrap();
        for (k, val) in [
            ("week", json!(16)),
            ("partner", json!(7)),
            ("release", json!("0.0")),
            ("status", json!("approved")),
            ("set", json!("OTHER")),
            ("recheck", json!(["G01", "G09", "G02", "G04"])),
            ("recheck", json!(["G01", "G09", "G06", "G03"])),
            ("format", json!("other")),
            ("savedMs", json!(-3)),
        ] {
            let mut d: Value = serde_json::from_str(&raw).unwrap();
            d[k] = val;
            assert!(parse(&d.to_string()).is_err(), "accepted wrong {k}");
        }
        assert!(parse(&raw.replacen('{', r#"{"group":5,"#, 1)).is_err());
        assert!(parse(&raw.replacen('{', r#"{"g\u0072oup":5,"#, 1)).is_err());
        assert!(
            parse(&raw.replacen(r#""fields": {"#, r#""fields": {"g01_actual":"first","#, 1))
                .is_err()
        );
        assert!(parse("{}").is_err());
        assert!(parse(&"X".repeat(LIMIT + 1)).is_err());
    }
    #[test]
    fn missing_unknown_out_of_range_and_long_fields_are_rejected() {
        for (key, t) in [
            ("__proto__", json!("x")),
            ("g01_actual", json!(true)),
            ("g09_verdict", json!("approved")),
            ("observer", json!("x".repeat(101))),
            ("memo_case", json!("a\nb")),
            ("change", json!("🌏".repeat(1001))),
        ] {
            let mut d: Value = serde_json::from_str(&payload(&empty(), 0).unwrap()).unwrap();
            d["fields"][key] = t;
            assert!(parse(&d.to_string()).is_err(), "accepted invalid {key}");
        }
        let mut d: Value = serde_json::from_str(&payload(&empty(), 1).unwrap()).unwrap();
        d["fields"].as_object_mut().unwrap().remove("reviewer");
        assert!(parse(&d.to_string()).is_err());
    }
    #[test]
    fn editing_the_original_invalidates_only_its_own_verdict() {
        let mut b = empty();
        for [original, proof, decision, note] in form::CARDS {
            for (f, value) in [
                (original, "原件"),
                (proof, "代號"),
                (decision, "通過"),
                (note, "記錄"),
            ] {
                assert_eq!(edit(&mut b, f, value.into()), None);
            }
        }
        assert_eq!(counters(&b), [2, 0, 0]);
        assert_eq!(
            edit(&mut b, form::CARDS[0][0], "新原件".into()),
            Some("g01_verdict")
        );
        assert_eq!(b["g01_verdict"], "");
        assert_eq!(b["g01_reason"], "記錄");
        assert_eq!(b["g09_verdict"], "通過");
        assert_eq!(counters(&b), [1, 0, 0]);
        let encoded = payload(&b, 100).unwrap();
        assert_eq!(parse(&encoded).unwrap(), b);
    }
    #[test]
    fn count_only_completed_entries_and_known_results() {
        let mut b = empty();
        for field in form::CARDS[0] {
            b.insert(field.id.into(), "有紀錄".into());
        }
        b.insert("g01_verdict".into(), "未通過".into());
        assert_eq!(counters(&b), [1, 0, 0]);
        b.insert("worst".into(), "  ".into());
        b.insert("kind".into(), "版本衝突".into());
        assert_eq!(counters(&b), [1, 0, 0]);
        b.insert("resolution".into(), "待查".into());
        b.insert("g01_before".into(), "無法判定".into());
        b.insert("g09_before".into(), "通過".into());
        b.insert("g03_before".into(), "未通過".into());
        assert_eq!(counters(&b), [1, 0, 1]);
        assert_eq!(totals(&b, 0), "通過 1／2 題，另有 2 題待判");
        assert!(checked(&b).is_ok());
    }
}
