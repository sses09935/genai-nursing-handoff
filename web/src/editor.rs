use super::*;
use std::collections::BTreeMap;
mod history;
mod timeline;
use timeline::{fields_from, Kind};
thread_local! {
    pub static PENDING: Cell<bool>=const {Cell::new(false)};
    pub static FORM_DIRTY: Cell<bool>=const {Cell::new(false)};
    static SEQUENCE:Cell<u32>=const {Cell::new(0)};
    static BLOCKED:Cell<bool>=const {Cell::new(false)};
    /// 這一串修改開始前已勾的核對項目。改完又改回原樣時放回去。
    static TICKED: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
    /// 說明欄的每一項依據屬於哪一句。
    static BOOK: RefCell<Book> = RefCell::new(Book::default());
}
/// 說明欄的每一項依據屬於哪一句。以寫依據當下的那一句為準，打字停頓時存下的半句不算。
#[derive(Default)]
struct Book {
    /// 畫面上目前的待回查清單。
    list: Vec<String>,
    /// 代號、寫依據時的那一項、依據。
    live: BTreeMap<String, (String, String)>,
    /// 那一句不在清單上了，先收起來的。
    aside: Vec<(String, String)>,
}
/// 送出「儲存草稿」時做的記號。下一頁沒有錯誤就是存成功，不必再提醒那份暫存。
const SENT: &str = "handoff.sent-draft";
const HEADERS: [&str; 5] = [
    "I｜病人識別",
    "S｜目前狀況",
    "B｜過去病史",
    "A｜護理評估",
    "R｜接班追蹤",
];
fn fields() -> Vec<Element> {
    all("textarea[data-isbar-field]")
}
fn draft() -> String {
    let values = fields().iter().map(value).collect::<Vec<_>>();
    if values.iter().all(|s| s.trim().is_empty()) {
        return String::new();
    }
    HEADERS
        .iter()
        .zip(&values)
        .map(|(title, s)| {
            let lines = s
                .split('\n')
                .map(|line| {
                    if HEADERS.contains(&line.trim_start_matches('\\')) {
                        format!("\\{line}")
                    } else {
                        line.to_string()
                    }
                })
                .collect::<Vec<_>>();
            format!("{title}\n{}", lines.join("\n"))
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}
fn key() -> String {
    history::buffer_key()
}
/// 還沒處理的暫存稿。開頁時從暫存移到這裡，之後打的字另外存，不會蓋掉它。
fn kept_key() -> String {
    format!("{}.kept", key())
}
fn stored(name: &str) -> Option<Value> {
    serde_json::from_str(&session()?.get_item(name).ok().flatten()?).ok()
}
fn boxes() -> Vec<HtmlInputElement> {
    all(".nd-stage-card input[data-check]").into_iter().filter_map(|el| el.dyn_into().ok()).collect()
}
/// 兩段字開頭相同的長度，和扣掉開頭後結尾相同的長度，以 UTF-16 計，和瀏覽器的游標一致。
fn common(old: &[u16], new: &[u16]) -> (usize, usize) {
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    (head, tail)
}
/// 換掉文字後游標該在哪裡。改動在游標後面就不動，在前面就跟著移。
fn caret(old: &str, new: &str, at: usize) -> usize {
    let (old, new): (Vec<u16>, Vec<u16>) = (old.encode_utf16().collect(), new.encode_utf16().collect());
    let (head, _) = common(&old, &new);
    if at <= head { at } else { new.len().saturating_sub(old.len().saturating_sub(at)) }
}
/// 剛才改動的地方的結尾。復原後游標停在這裡，接著打的字才不會跑到欄尾。
fn change_end(old: &str, new: &str) -> usize {
    let (old, new): (Vec<u16>, Vec<u16>) = (old.encode_utf16().collect(), new.encode_utf16().collect());
    new.len() - common(&old, &new).1
}
/// 換掉欄位內容。正在打字的那一欄把游標放到 `at` 算出的位置。
fn replace(area: &Element, new: &str, at: impl Fn(&str, &str, usize) -> usize) {
    let old = value(area);
    let Some(area) = area.dyn_ref::<HtmlTextAreaElement>().filter(|_| old != new) else { return };
    let here = area.selection_start().ok().flatten().unwrap_or_default() as usize;
    let typing = doc().active_element().is_some_and(|el| el.is_same_node(Some(area)));
    area.set_value(new);
    if typing {
        let at = at(&old, new, here) as u32;
        let _ = area.set_selection_range(at, at);
    }
}
/// 工作站存檔時會整理手打的代碼和看不見的字元。把整理後的字放回畫面，看到的才和存下來的一樣。
fn settle(saved: &Value) {
    let Some(saved) = fields_from(saved).filter(|_| !history::composing()) else { return };
    let areas = fields();
    if areas.iter().map(value).eq(saved.iter().cloned()) {
        return;
    }
    for (area, text) in areas.iter().zip(&saved) {
        replace(area, text, caret);
    }
    history::amend();
    refresh_chips();
}
fn revision() -> i64 {
    field("input[name=revision]").parse().unwrap_or_default()
}
fn stash() {
    if !history::persist_allowed() {
        return;
    }
    if let Some(s) = session() {
        let vals = fields().iter().map(value).collect::<Vec<_>>();
        if s.set_item(
            &key(),
            &json!({"values":vals,"revision":revision(),"scope":history::scope()}).to_string(),
        )
        .is_err()
        {
            // A stale buffer must never look like the latest input.
            let _ = s.remove_item(&key());
        }
    }
}
fn buttons() {
    history::buttons();
    let ready = fields().iter().all(|x| !value(x).trim().is_empty());
    let busy = BUSY.get() || PENDING.get() || history::composing();
    if let Some(button) = q("[data-use-original]") {
        let allowed = !busy
            && history::persist_allowed()
            && attr(&button, "data-original-case") == data("case")
            && q("textarea[data-isbar-field=S]").is_some_and(|s| value(&s).is_empty());
        toggle(&button, "disabled", !allowed);
        show("[data-source-correction]", true);
    }
    // 帶入原文會換掉整份稿件，已經打字就停用。工作站也會再擋一次。
    if let Some(button) = q("[data-source-fill]") {
        let empty = fields().iter().all(|x| value(x).trim().is_empty());
        toggle(&button, "disabled", busy || !empty);
    }
    let boxes = all(".nd-stage-card [data-check]:not([data-check=h1]):not([data-check=read])");
    for el in &boxes {
        toggle(el, "disabled", busy || !ready || DIRTY.get())
    }
    let checked = boxes.len() == 4
        && boxes
            .iter()
            .all(|el| el.unchecked_ref::<HtmlInputElement>().checked());
    if let Some(approve) = q("[data-act=approve]") {
        toggle(
            &approve,
            "disabled",
            busy || !ready || !checked || BLOCKED.get() || DIRTY.get(),
        );
    }
    if let Some(btn) = q("[data-save-draft]") {
        toggle(&btn, "disabled", busy)
    }
}
pub(super) fn resize() {
    for area in fields() {
        let el = area.unchecked_ref::<HtmlElement>();
        let _ = el.style().set_property("height", "auto");
        let height = el.scroll_height() + 4;
        let _ = el.style().set_property("height", &format!("{height}px"));
    }
}
fn refresh_chips() {
    resize();
    let sources = all(".nd-source-card [data-source-record]");
    for f in all(".isbar-field") {
        let Some(area) = inside(&f, "textarea") else {
            continue;
        };
        let Some(links) = inside(&f, ".isbar-refs") else {
            continue;
        };
        let t = value(&area);
        links.set_text_content(None);
        let button = doc().create_element("button").unwrap();
        set(&button, "type", "button");
        set(&button, "data-add-source", "");
        set(&button, "aria-haspopup", "dialog");
        set(
            &button,
            "aria-label",
            &format!("{} 欄加入來源", attr(&area, "data-isbar-field")),
        );
        button.set_class_name("add-citation");
        button.set_text_content(Some("＋ 加入來源"));
        let _ = links.append_child(&button);
        for record in &sources {
            let id = attr(record, "data-id");
            let v = attr(record, "data-version");
            if !t.contains(&format!("［{id}・{v}］")) {
                continue;
            }
            let cite = doc().create_element("button").unwrap();
            set(&cite, "type", "button");
            cite.set_class_name("isbar-ref");
            set(&cite, "data-cite-id", &id);
            set(&cite, "data-cite-version", &v);
            let title = inside(record, "h4")
                .and_then(|h| h.text_content())
                .unwrap_or_default();
            cite.set_text_content(Some(&format!(
                "{} · {}",
                id.rsplit('-').next().unwrap_or(""),
                title
            )));
            let _ = links.append_child(&cite);
        }
    }
}
async fn action(name: &str, payload: Value) -> Result<(), String> {
    let rev = revision();
    let out = fetch(
        "/api/action",
        Some(json!({"id":data("case"),"action":name,"revision":rev,"payload":payload})),
    )
    .await?;
    let next = out["revision"].as_i64().ok_or("缺少新修訂號。")?;
    for input in all("input[name=revision]") {
        assign(&input, &next.to_string());
    }
    if next != rev {
        STATE.set(STATE.get() + 1)
    }
    Ok(())
}
fn code_of(item: &str) -> &str {
    item.split('　').next().unwrap_or_default()
}
/// 這一項說的是哪一句。拿掉代號和欄位，句子搬到別欄也認得。F 的代號固定，直接用代號。
fn subject(item: &str) -> String {
    let code = code_of(item);
    if code.starts_with('F') {
        return code.to_owned();
    }
    let rest = item[code.len()..].trim_start_matches('　');
    match rest.split_once(" 欄　") {
        Some((field, after)) if field.chars().count() == 1 => after.to_owned(),
        _ => rest.to_owned(),
    }
}
/// 哪一欄。F 開頭的沒有欄位。
fn column(item: &str) -> Option<char> {
    let rest = item[code_of(item).len()..].trim_start_matches('　');
    rest.split_once(" 欄　").and_then(|(field, _)| field.chars().next().filter(|_| field.chars().count() == 1))
}
/// 說明欄一行開頭的代號，和代號後面的字。小寫、全形和行首的符號都認得，和工作站一樣。
fn reason_line(line: &str) -> Option<(String, &str)> {
    let half = |c: char| if ('！'..='～').contains(&c) { char::from_u32(c as u32 - 0xFEE0).unwrap_or(c) } else { c };
    let marks = |c: char| !c.is_alphanumeric() || ('①'..='⑳').contains(&c);
    let line = line.trim_start_matches(marks);
    // 「1. N01」的 1 是編號。
    let body = line.trim_start_matches(|c: char| c.is_ascii_digit());
    let line = if body.len() < line.len() { body.trim_start_matches(marks) } else { line };
    let kind = line.chars().next()?;
    let body = &line[kind.len_utf8()..];
    let kind = half(kind).to_ascii_uppercase();
    let size = body.find(|c| !half(c).is_ascii_digit()).unwrap_or(body.len());
    let digits: String = body[..size].chars().map(half).collect();
    let number: usize = digits.parse().ok()?;
    let source = "PV".contains(kind) && digits.len() < 2;
    ("FWNQPV".contains(kind) && !source).then(|| (format!("{kind}{number:02}"), &body[size..]))
}
/// 清單那一項引的句子，只留文字。
fn quoted(item: &str) -> Vec<char> {
    let (start, end) = (item.find('「').unwrap_or(0), item.rfind('」').unwrap_or(item.len()));
    item[start..end.max(start)].chars().filter(|c| c.is_alphanumeric()).collect()
}
/// 兩項引的是不是同一句，只改了幾個字。整句換成別的內容時，原來的依據不能算在新的那一句。
/// `typing` 是正在改的那一句：刪到一半、還沒打完也算。
fn alike(meant: &str, now: &str, typing: bool) -> bool {
    let (meant, now) = (quoted(meant), quoted(now));
    let within = |part: &[char], whole: &[char]| part.len() > 1 && whole.windows(part.len()).any(|w| w == part);
    if meant.len() > 3 && within(&meant, &now) || (typing || now.len() * 2 >= meant.len()) && within(&now, &meant) {
        return true;
    }
    let (size, mut left) = (meant.len().max(now.len()), now);
    let shared = meant.iter().filter(|c| left.iter().position(|x| x == *c).map(|i| left.swap_remove(i)).is_some()).count();
    shared * 3 >= size * 2
}
/// 舊清單的每一項，在新清單是第幾項。先找同欄同句，再找搬到別欄的，最後才是改了幾個字的。
/// `meant` 是寫依據時的那一句，用來判斷是不是還在說同一件事。
fn matching(old: &[String], meant: &[String], new: &[String]) -> Vec<Option<usize>> {
    let kind = |item: &str| code_of(item).chars().next();
    let mut to: Vec<Option<usize>> = vec![None; old.len()];
    for moved in [false, true] {
        for o in 0..old.len() {
            let same = |n: &usize| !to.contains(&Some(*n)) && subject(&old[o]) == subject(&new[*n]) && (moved || column(&old[o]) == column(&new[*n]));
            if to[o].is_none() {
                to[o] = (0..new.len()).find(same);
            }
        }
    }
    for moved in [false, true] {
        let near = |o: usize, n: usize| kind(&old[o]) == kind(&new[n]) && (moved || column(&old[o]) == column(&new[n])) && alike(&meant[o], &new[n], !moved);
        let gone: Vec<usize> = (0..old.len()).filter(|&o| to[o].is_none()).collect();
        let fresh: Vec<usize> = (0..new.len()).filter(|&n| !to.contains(&Some(n))).collect();
        for &o in &gone {
            // 兩邊都只有一句像，才算同一句。分不出來就不猜。
            let mut mine = fresh.iter().filter(|&&n| near(o, n));
            if let (Some(&n), None) = (mine.next(), mine.next()) {
                if gone.iter().filter(|&&other| near(other, n)).count() == 1 {
                    to[o] = Some(n);
                }
            }
        }
    }
    to
}
/// 依據裡提到別項的代號時，一起換成新的。
fn recode(why: &str, codes: &BTreeMap<&str, &str>) -> String {
    let (mut out, mut at) = (String::new(), 0);
    while let Some(c) = why[at..].chars().next() {
        let word = why.get(at..at + 3).filter(|w| w.is_ascii());
        let alone = !why[..at].ends_with(|c: char| c.is_ascii_alphanumeric()) && !why[at..].get(3..).is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_alphanumeric()));
        if let Some(now) = word.filter(|_| alone).and_then(|w| codes.get(w)) {
            out.push_str(now);
            at += 3;
        } else {
            out.push(c);
            at += c.len_utf8();
        }
    }
    out
}
/// 清單重新編號後，說明欄的依據跟著原來那一句。傳回新的說明，和要告訴使用者的話。
fn relabel(note: &str, new: &[String], book: &mut Book) -> Option<(String, String)> {
    let old = std::mem::replace(&mut book.list, new.to_vec());
    let mut rows: Vec<(Option<usize>, String)> = Vec::new();
    for line in note.lines() {
        let entry = reason_line(line);
        // 清單裡沒有的單一位數，當成接著寫的字，和工作站一樣。
        let wrong = entry.as_ref().is_some_and(|(code, _)| line.contains(code.as_str()));
        let known = entry.and_then(|(code, why)| Some((old.iter().position(|i| code_of(i) == code)?, why)));
        match (known, rows.last_mut()) {
            (Some((o, why)), _) => rows.push((Some(o), why.to_owned())),
            (None, Some((Some(_), why))) if !wrong && !line.trim().starts_with("保留") => {
                why.push('\n');
                why.push_str(line);
            }
            _ => rows.push((None, line.to_owned())),
        }
    }
    // 依據的字沒動過，就還是為當初那一句寫的。動過就是剛寫的，以現在這一句為準。
    let meant: Vec<String> = (0..old.len()).map(|o| {
        let why = rows.iter().find(|(row, _)| *row == Some(o)).map(|(_, why)| why.trim());
        let said = book.live.get(code_of(&old[o])).filter(|(_, said)| Some(said.trim()) == why);
        said.map_or_else(|| old[o].clone(), |(item, _)| item.clone())
    }).collect();
    let to = matching(&old, &meant, new);
    let codes: BTreeMap<&str, &str> = (0..old.len()).filter_map(|o| Some((code_of(&old[o]), code_of(&new[to[o]?])))).collect();
    // 搬到別欄以後，記的欄位跟著改。
    let settle = |item: &str, now: &str| match (column(item), column(now)) {
        (Some(from), Some(to)) => item.replacen(&format!("　{from} 欄　"), &format!("　{to} 欄　"), 1),
        _ => item.to_owned(),
    };
    book.live.clear();
    let (mut out, mut moved, mut lost, mut back) = (Vec::new(), false, 0, 0);
    for (o, why) in rows {
        let Some(o) = o else {
            out.push(why);
            continue;
        };
        if let Some(n) = to[o] {
            let (code, text) = (code_of(&new[n]), recode(&why, &codes));
            moved |= code != code_of(&old[o]) || text != why;
            out.push(format!("{code}{text}"));
            book.live.insert(code.to_owned(), (settle(&meant[o], &new[n]), text));
        } else {
            lost += 1;
            book.aside.push((meant[o].clone(), why));
        }
    }
    // 這次新出現，或剛改過字的句子，才去找先前收起來的依據。
    let same = |n: usize| (0..old.len()).any(|o| to[o] == Some(n) && subject(&old[o]) == subject(&new[n]));
    for item in (0..new.len()).filter(|&n| !same(n)).map(|n| &new[n]) {
        if out.iter().any(|line| line.starts_with(code_of(item))) {
            continue;
        }
        let here = |said: &str| column(said) == column(item);
        let near = |said: &str| here(said) && code_of(said).chars().next() == code_of(item).chars().next() && alike(said, item, false);
        // 後收起來的先找。只像不同的，要剛好一項才補。
        let find = |hit: &dyn Fn(&str) -> bool| book.aside.iter().rposition(|(said, _)| hit(said));
        let hit = find(&|said| subject(said) == subject(item) && here(said)).or_else(|| find(&|said| subject(said) == subject(item))).or_else(|| {
            find(&near).filter(|_| book.aside.iter().filter(|(said, _)| near(said)).count() == 1)
        });
        if let Some(hit) = hit {
            let (said, why) = book.aside.remove(hit);
            back += 1;
            out.push(format!("{}{why}", code_of(item)));
            book.live.insert(code_of(item).to_owned(), (settle(&said, item), why));
        }
    }
    if !moved && lost + back == 0 {
        return None;
    }
    let mut told = String::new();
    if moved {
        told.push_str("說明欄的代號已跟著原來的句子更新。");
    }
    if back > 0 {
        told.push_str(&format!("補回 {back} 項先前收起來的依據。"));
    }
    if lost > 0 {
        told.push_str(&format!("{lost} 項依據的句子已不在清單上，依據先收在說明欄下方。"));
    }
    // 最後的空行是使用者剛按的，要留著接下去寫。
    let end = if note.ends_with('\n') && !out.is_empty() { "\n" } else { "" };
    Some((out.join("\n") + end, told))
}
/// 說明欄下方的提醒：哪幾項的句子改過，和收起來的依據。
fn put_by(item: &str, why: &str) -> String {
    let said = if item.starts_with('F') { item } else { item.split_once('「').and_then(|(_, rest)| rest.rsplit_once('」')).map_or(item, |(said, _)| said) };
    format!("「{said}」{}", why.trim_matches(|c: char| c.is_whitespace() || "、，：:．.".contains(c)).replace('\n', " "))
}
/// 暫存裡收起來的依據。說明欄已經不在時，列給使用者看。
pub(super) fn aside_lines(saved: &Value) -> Vec<String> {
    let rows: Vec<(String, String)> = serde_json::from_value(saved[2].clone()).unwrap_or_default();
    rows.iter().map(|(item, why)| put_by(item, why)).collect()
}
fn reminder(note: &str, book: &Book) -> String {
    let mut out = Vec::new();
    let changed: Vec<String> = note.lines().filter_map(reason_line).filter_map(|(code, why)| {
        let (said, own) = book.live.get(&code)?;
        let now = book.list.iter().find(|item| code_of(item) == code)?;
        // 依據寫了好幾行時，只比第一行。
        // F 的代號固定，看的是稿件現在怎麼寫。
        let text = |item: &str| if item.starts_with('F') { item.to_owned() } else { subject(item) };
        (own.trim().lines().next() == why.trim().lines().next() && text(said) != text(now)).then_some(code)
    }).collect();
    if !changed.is_empty() {
        out.push(format!("{} 的句子改過，請再看一次依據對不對。", changed.join("、")));
    }
    if !book.aside.is_empty() {
        let rows: Vec<String> = book.aside.iter().map(|(item, why)| put_by(item, why)).collect();
        out.push(format!("收起來的依據，同一句再列出來會自動補回：\n{}", rows.join("\n")));
    }
    out.join("\n")
}
/// 畫面上的待回查清單。
fn listed() -> Vec<String> {
    all("[data-review-guidance] li").iter().filter_map(|li| li.text_content()).collect()
}
/// 清單換了，說明欄跟著整理。正在用注音打字時先不動，選完字再整理。
fn follow() -> String {
    if history::composing() {
        return String::new();
    }
    let Some(area) = q("textarea[name=reviewNote]") else {
        // 已經發布，或不是覆核這一步，依據都用不到了。
        BOOK.set(Book::default());
        return String::new();
    };
    let done = BOOK.with_borrow_mut(|book| relabel(&value(&area), &listed(), book));
    if let Some((note, _)) = &done {
        replace(&area, note, caret);
    }
    remind();
    done.map_or_else(String::new, |(_, told)| told)
}
/// 更新說明欄下方的提醒。使用者改了依據，那一項就不再提醒。
pub(super) fn remind() {
    let Some(area) = q("textarea[name=reviewNote]") else { return };
    let told = BOOK.with_borrow(|book| reminder(&value(&area), book));
    let Some(line) = q("[data-note-reminder]").or_else(|| {
        let line = doc().create_element("p").ok()?;
        line.set_class_name("note-reminder");
        set(&line, "data-note-reminder", "");
        set(&line, "role", "status");
        near(&area, "label").unwrap_or(area).after_with_node_1(&line).ok()?;
        Some(line)
    }) else {
        return;
    };
    if line.text_content().unwrap_or_default() != told {
        line.set_text_content(Some(&told));
    }
}
/// 接在原本的訊息後面。原本若是「沒有送出」，不能被蓋掉。
pub(super) fn catch_up() {
    let told = follow();
    if !told.is_empty() {
        also(&told, false);
    }
}
/// 頁面重新載入前後，依據對應的是哪一份清單。
pub(super) fn reasons() -> Value {
    BOOK.with_borrow(|book| json!([book.list, book.live, book.aside]))
}
pub(super) fn has_reasons() -> bool {
    BOOK.with_borrow(|book| !book.aside.is_empty())
}
pub(super) fn reasons_back(saved: &Value) {
    let Ok((list, live, aside)) = serde_json::from_value(saved.clone()) else { return };
    BOOK.set(Book { list, live, aside });
    catch_up();
}
/// 「首次原稿與目前稿件」「前版與修訂稿」兩個面板，存檔後都要跟著換。
fn difference(title: &str, changes: &Value) {
    let Some(changes) = changes.as_array() else { return };
    let named = |panel: &Element| {
        inside(panel, "summary").and_then(|h| h.text_content()).is_some_and(|t| t.contains(title))
    };
    let Some(panel) = all("[data-panel=diff]").into_iter().find(named) else { return };
    if let Some(h) = inside(&panel, "summary") {
        h.set_text_content(Some(&format!("{title}　{} 欄變更", changes.len())));
    }
    let Some(body) = inside(&panel, ".nd-extra-body") else { return };
    body.set_text_content(changes.is_empty().then_some("兩份文字相同。"));
    for field in changes {
        let Ok(row) = doc().create_element("section") else { return };
        row.set_class_name("draft-diff");
        row.set_inner_html("<h4></h4><div><div><small>修改前</small><p></p></div><div><small>目前內容</small><p></p></div></div>");
        if let Some(h) = inside(&row, "h4") {
            h.set_text_content(field[0].as_str());
        }
        for (i, p) in list(Some(&row), "p").iter().enumerate() {
            p.set_text_content(field[i + 1].as_str());
        }
        let _ = body.append_child(&row);
    }
}
/// 更新待回查清單，傳回說明欄有沒有跟著改。
fn findings(out: &Value) -> String {
    let lines = |name: &str| {
        out[name]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str().map(str::to_owned))
            .collect::<Vec<_>>()
    };
    let errors = lines("issues");
    let pending = lines("pending");
    // 規則不符時仍可按發布，由工作站擋下並寫進操作紀錄。這裡只在存檔或檢查失敗時停用按鈕。
    BLOCKED.set(false);
    text("[data-findings]", &errors.join("\n"));
    show("[data-findings]", !errors.is_empty());
    if let Some(panel) = q("[data-review-guidance]") {
        toggle(&panel, "hidden", pending.is_empty());
        toggle(&panel, "open", !pending.is_empty());
        text(
            "[data-review-guidance] summary span",
            &pending.len().to_string(),
        );
        if let Some(ul) = inside(&panel, "ul") {
            ul.set_text_content(None);
            for info in pending {
                let li = doc().create_element("li").unwrap();
                li.set_text_content(Some(&info));
                let _ = ul.append_child(&li);
            }
        }
    }
    difference("首次原稿與目前稿件", &out["changes"]);
    difference("前版與修訂稿", &out["revised"]);
    follow()
}
fn schedule(seq: u32) {
    once_after(230, move || {
        if seq != SEQUENCE.get() {
            return;
        }
        if BUSY.get() || history::composing() {
            schedule(seq);
            return;
        }
        if !history::tab_current() {
            PENDING.set(false);
            DIRTY.set(true);
            BLOCKED.set(true);
            buttons();
            msg("登入狀態已變更。請先保留輸入，再重新登入核對。", true);
            return;
        }
        BUSY.set(true);
        let text = draft();
        spawn_local(async move {
            let before = revision();
            let saved = action("edit", json!({"text":text})).await;
            let stored = saved.is_ok();
            if stored && seq == SEQUENCE.get() {
                DIRTY.set(false);
                // 打錯又改回原樣，工作站沒有算改稿，已勾的核對也還在。
                let ticked = TICKED.take().filter(|_| revision() == before);
                for tick in boxes().iter().filter(|_| ticked.is_some()) {
                    tick.set_checked(ticked.iter().flatten().any(|k| *k == attr(tick, "data-check")));
                }
                if let Some(st) = session() {
                    if history::persist_allowed() {
                        let _ = st.remove_item(&key());
                    }
                }
                let review = fetch(
                    "/api/check-draft",
                    Some(json!({"id":data("case"),"text":text})),
                )
                .await;
                if seq == SEQUENCE.get() {
                    match review {
                        Ok(val) => {
                            settle(&val["fields"]);
                            let told = findings(&val);
                            stale(OUTDATED);
                            msg(&format!("最新草稿已儲存。{told}"), false)
                        }
                        Err(err) => {
                            BLOCKED.set(true);
                            msg(&err, true)
                        }
                    }
                }
            } else if let Err(e) = saved {
                BLOCKED.set(true);
                // 在這一頁重新登入會清掉還沒存的字，請使用者另開分頁。
                // 工作站的訊息會說「請重新載入」，照做這一頁的字就看不到了，所以換掉。
                let told = if e.contains("登入") {
                    let why = if e.contains("角色已變更") { "這個瀏覽器已經換成別的角色登入" } else { "登入已失效" };
                    format!("{why}，剛才打的字還沒存進去。請另開新分頁，用交班護理師登入，再回到這一頁按「儲存草稿」。先不要重新整理或離開這一頁。")
                } else {
                    format!("{e} 草稿仍留在此頁，可複製或重試。")
                };
                msg(&told, true);
                DIRTY.set(true);
            } else {
                stash()
            }
            if seq == SEQUENCE.get() {
                PENDING.set(false);
                if stored {
                    history::persist()
                }
            }
            BUSY.set(false);
            buttons();
        });
    });
}
pub(super) fn unsaved() -> Vec<String> {
    history::unsaved()
}
pub(super) fn free_space() {
    history::free_space()
}
pub(super) fn edit() {
    let kind = if q("#evidence-reader[open]").is_some() {
        Kind::Source
    } else {
        Kind::Type
    };
    edit_as(kind);
}
fn edit_as(kind: Kind) {
    if q(".isbar-form").is_none() || fields().len() != 5 {
        return;
    }
    history::changed(kind);
    if !PENDING.get() {
        TICKED.set(Some(boxes().iter().filter(|b| b.checked()).map(|b| attr(b, "data-check")).collect()));
    }
    SEQUENCE.set(SEQUENCE.get().wrapping_add(1));
    PENDING.set(true);
    stash();
    refresh_chips();
    fill("form[data-sign=approve] [name=staffId]", "");
    // 「覆核與修改說明」寫到一半也算，別床有動作時不能自動重新載入。
    if !all(".nd-mini-form textarea,[data-sign] textarea")
        .iter()
        .any(|el| !value(el).is_empty())
    {
        FORM_DIRTY.set(false);
    }
    for tick in boxes() {
        tick.set_checked(false);
    }
    buttons();
    msg("儲存中…", false);
    schedule(SEQUENCE.get());
}
pub(super) fn change(el: &Element) {
    let k = attr(el, "data-check");
    let checked = el.unchecked_ref::<HtmlInputElement>().checked();
    if k == "h1" {
        for b in all(".draft-actions button") {
            toggle(
                &b,
                "disabled",
                !checked || b.has_attribute("data-unavailable"),
            );
        }
        return;
    }
    let checkbox = el.clone().unchecked_into::<HtmlInputElement>();
    if BUSY.get() || PENDING.get() {
        checkbox.set_checked(!checked);
        return;
    }
    BUSY.set(true);
    buttons();
    if k == "read" {
        checkbox.set_disabled(true)
    }
    spawn_local(async move {
        let result = if k == "read" {
            action("read", json!({})).await
        } else {
            action("check", json!({"key":k,"checked":checked})).await
        };
        match result {
            Ok(()) if k == "read" => {
                if let Some(btn) = q("[data-act=accept]") {
                    toggle(&btn, "disabled", attr(&btn, "data-open-q") != "0");
                }
                msg("已記錄閱讀。", false);
            }
            Ok(()) => {
                if PENDING.get() {
                    checkbox.set_checked(false)
                } else {
                    history::persist();
                }
            }
            Err(e) => {
                checkbox.set_checked(!checked);
                checkbox.set_disabled(false);
                msg(&e, true);
            }
        }
        BUSY.set(false);
        buttons();
    })
}
pub(super) fn click(el: &Element) {
    history::click(el);
    if near(el, "[data-discard-buffer]").is_some() {
        drop_kept();
        return;
    }
    if BUSY.get() || PENDING.get() || !history::persist_allowed() {
        return;
    }
    if let Some(button) = near(el, "[data-use-original]") {
        let Some(s) = q("textarea[data-isbar-field=S]") else { return };
        let line = attr(&button, "data-use-original");
        if button.has_attribute("disabled") || history::composing()
            || attr(&button, "data-original-case") != data("case")
            || !value(&s).is_empty() || line.is_empty() || fields().len() != 5 {
            return;
        }
        assign(&s, &line);
        edit_as(Kind::Source);
        focus(&s);
        return;
    }
    if near(el, "[data-recover]").is_some() {
        let kept = stored(&kept_key()).unwrap_or_default();
        let Some(values) = fields_from(&kept[0]["values"]) else { return };
        if !history::same_owner(&kept[0]["scope"]) || !history::same_round(&kept[0]["scope"]) || kept[0]["revision"] != revision() {
            stale(OUTDATED);
            return;
        }
        for (f, s) in fields().iter().zip(&values) {
            assign(f, s)
        }
        drop_kept();
        edit_as(Kind::Buffer);
    }
}
const OUTDATED: &str = "目前版本已有變更，下面列出內容不同的欄位，只供比對。請逐欄補回需要的文字，補完再按「捨棄暫存稿」。";
/// 稿件已經改過，暫存稿只能對照，不能整份蓋上去。
fn stale(why: &str) {
    let Some(panel) = q("#draft-recovery:not([hidden])") else { return };
    if let Some(button) = inside(&panel, "[data-recover]") {
        toggle(&button, "disabled", true);
    }
    if let Some(line) = inside(&panel, "p") {
        line.set_text_content(Some(why));
    }
}
fn drop_kept() {
    if let Some(st) = session() {
        let _ = st.remove_item(&kept_key());
    }
    show("#draft-recovery", false);
}
pub(super) fn on_submit(form: &Element) {
    history::on_submit(form);
    if form.matches(".isbar-form").unwrap_or(false) {
        if let Some(st) = session() {
            let _ = st.set_item(SENT, &key());
        }
    }
}
/// 這個分頁換成別的角色。交班護理師沒存進去的稿還在，只說有這件事，不顯示內容。
fn left_behind() {
    let Some(st) = session() else { return };
    let _ = st.remove_item(SENT);
    let waiting = [key(), kept_key()].iter().any(|name| st.get_item(name).ok().flatten().is_some());
    if data("case").is_empty() || data("access") != "session" || !waiting {
        return;
    }
    let (Some(near), Ok(note)) = (q(".nd-feedback"), doc().create_element("p")) else { return };
    note.set_class_name("nd-notice");
    set(&note, "data-unsent-draft", "");
    set(&note, "role", "status");
    note.set_text_content(Some(
        "這一床有一份還沒存進去的交班草稿，留在這個分頁，內容不顯示給其他角色。請用交班護理師登入，回到這一床處理。關掉分頁就會消失。",
    ));
    let _ = near.after_with_node_1(&note);
}
/// 一行裡來源代碼以外的每一段字。
fn outside_codes(line: &str) -> Vec<&str> {
    let (mut out, mut rest) = (Vec::new(), line);
    while let Some(at) = rest.find(['［', '[']) {
        out.push(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find(['］', ']']) else { break };
        rest = &rest[end + rest[end..].chars().next().map_or(0, char::len_utf8)..];
    }
    out.push(rest);
    out.retain(|text| text.chars().any(char::is_alphanumeric));
    out
}
/// 找出還沒送出的稿，只列和目前稿件不同的欄位。處理完由使用者按捨棄，打字不會讓它消失。
/// 這一床已經不在修訂中時沒有表單，只列出稿上沒有的那幾行。
fn recovery(form: Option<&Element>) {
    let Some(st) = session().filter(|_| form.is_none() || history::persist_allowed()) else { return };
    let sent = st.get_item(SENT).ok().flatten();
    let _ = st.remove_item(SENT);
    // 剛才按「儲存草稿」存成功了，那份暫存就是現在這一份。
    if sent.as_deref() == Some(key().as_str()) && !win().location().search().is_ok_and(|s| s.contains("err=")) {
        let _ = st.remove_item(&key());
    }
    let bare = |text: &str| text.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let mut current: Vec<String> = fields().iter().map(value).collect();
    if form.is_none() {
        current = all(".isbar-paper dd").iter().map(|dd| bare(&dd.text_content().unwrap_or_default())).collect();
        current.resize(5, String::new());
    }
    // 已發布的稿把代碼換成按鈕，比對時不看代碼，代碼前後的字都要看。
    let absent = |own: &str, now: &str| -> String {
        let lines = own.lines().filter(|line| !line.trim().is_empty());
        lines.filter(|line| !outside_codes(line).iter().all(|text| now.contains(&bare(text)))).collect::<Vec<_>>().join("\n")
    };
    let differs = |values: &[String; 5]| -> Vec<String> {
        let rows = HEADERS.iter().zip(values).zip(&current).filter(|((_, own), now)| own != now);
        let rows = rows.map(|((title, own), now)| (title, if form.is_none() { absent(own, now) } else { own.clone() }));
        rows.filter(|(_, own)| form.is_some() || !own.is_empty()).map(|(title, own)| format!("{title}\n{own}")).collect()
    };
    let mut kept = stored(&kept_key()).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    kept.extend(stored(&key()));
    // 已經存進去的不必再提醒。
    kept.retain(|v| history::same_owner(&v["scope"]) && fields_from(&v["values"]).is_some_and(|v| !differs(&v).is_empty()));
    let _ = st.remove_item(&key());
    if kept.is_empty() {
        let _ = st.remove_item(&kept_key());
        return;
    }
    let _ = st.set_item(&kept_key(), &Value::from(kept.clone()).to_string());
    let Ok(warn) = doc().create_element("section") else { return };
    warn.set_id("draft-recovery");
    warn.set_class_name("nd-notice");
    warn.set_inner_html("<strong>這個分頁留有未送出的草稿</strong><p>請先比對目前版本，再選擇是否載入。</p><pre class=\"v4-pre\"></pre><div class=\"v4-actions\"><button type=\"button\" data-recover>載入並儲存暫存稿</button><button type=\"button\" data-discard-buffer>捨棄暫存稿</button></div>");
    let rows: Vec<String> = kept.iter().filter_map(|v| fields_from(&v["values"])).flat_map(|values| differs(&values)).collect();
    if let Some(pre) = inside(&warn, "pre") {
        pre.set_text_content(Some(&rows.join("\n\n")));
    }
    if let Some(button) = inside(&warn, "[data-recover]").filter(|_| form.is_none()) {
        button.remove();
    }
    match (form, q(".nd-feedback")) {
        (Some(form), _) => drop(form.before_with_node_1(&warn)),
        (None, Some(near)) => drop(near.after_with_node_1(&warn)),
        _ => return,
    }
    if kept.iter().any(|v| !history::same_round(&v["scope"])) {
        stale("這是上一輪沒存進去的稿，只供查看，不要補進這一輪。看完請按「捨棄暫存稿」。");
    } else if form.is_none() {
        stale("這一床已經不在修訂中，下面是稿上沒有的字，只供查看。還用得到的請先複製，看完再按「捨棄暫存稿」。");
    } else if kept.len() > 1 || kept[0]["revision"] != revision() {
        stale(OUTDATED);
    }
}
pub(super) fn init() {
    history::init();
    let Some(form) = q(".isbar-form") else {
        if data("role") == "outgoing" && data("access") == "session" && !data("case").is_empty() {
            recovery(None);
        }
        return;
    };
    recovery(Some(&form));
    BOOK.with_borrow_mut(|book| book.list = listed());
    refresh_chips();
    buttons();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_on_both_sides_of_a_code_are_compared() {
        assert_eq!(outside_codes("14:20 清醒。［EVAL-01-P2・v1.0］家屬會來陪"), ["14:20 清醒。", "家屬會來陪"]);
        assert_eq!(outside_codes("[P2] 先寫代碼，再寫字［S1］。"), [" 先寫代碼，再寫字"]);
        assert_eq!(outside_codes("只有字"), ["只有字"]);
        assert_eq!(outside_codes("沒有關起來［EVAL"), ["沒有關起來", "［EVAL"]);
        assert!(outside_codes("［EVAL-01-P2・v1.0］").is_empty());
    }

    fn line(code: &str, field: char, text: &str) -> String {
        match code.as_bytes()[0] {
            b'Q' => format!("{code}　{field} 欄　待確認「{text}」。請寫由誰、何時查證"),
            b'V' => format!("{code}　{field} 欄　「{text}」說得不清楚。請換成具體狀態"),
            _ => format!("{code}　{field} 欄　來源沒有記載「{text}」。請刪除，或寫明依據"),
        }
    }
    /// 換一份清單，傳回說明欄現在的字。沒有變動就是原來的字。
    fn save(note: &str, new: &[String], book: &mut Book) -> String {
        relabel(note, new, book).map_or_else(|| note.to_owned(), |(note, _)| note)
    }

    #[test]
    fn a_reason_follows_its_sentence_when_the_list_is_renumbered() {
        let old = [line("N01", 'A', "家屬在旁陪伴"), line("N02", 'R', "枕頭請放軟的"), line("Q01", 'B', "平常服藥時間"), line("Q02", 'R', "出院交通安排")];
        let mut book = Book { list: old.to_vec(), ..Book::default() };
        let note = "N01 本班看到女兒\nn02、原本的太硬，\n病人說的\nQ01 請小夜班晚餐前問家屬\nQ02 請白班聯絡社工";
        // R 欄兩行搬到 S 欄，代號對調。
        let new = [line("N01", 'S', "枕頭請放軟的"), line("N02", 'A', "家屬在旁陪伴"), line("Q01", 'S', "出院交通安排"), line("Q02", 'B', "平常服藥時間")];
        let (now, told) = relabel(note, &new, &mut book).unwrap();
        assert_eq!(now, "N02 本班看到女兒\nN01、原本的太硬，\n病人說的\nQ02 請小夜班晚餐前問家屬\nQ01 請白班聯絡社工");
        assert_eq!(told, "說明欄的代號已跟著原來的句子更新。");
        // 剪下一句：依據收起來，看得到。貼回來：依據補回。
        let cut = [line("N01", 'A', "家屬在旁陪伴"), new[2].clone(), new[3].clone()];
        let short = save(&now, &cut, &mut book);
        assert_eq!(short, "N01 本班看到女兒\nQ02 請小夜班晚餐前問家屬\nQ01 請白班聯絡社工");
        assert!(reminder(&short, &book).contains("「枕頭請放軟的」原本的太硬， 病人說的"), "{}", reminder(&short, &book));
        let full = save(&short, &new, &mut book);
        assert_eq!(full, "N02 本班看到女兒\nQ02 請小夜班晚餐前問家屬\nQ01 請白班聯絡社工\nN01、原本的太硬，\n病人說的");
        assert_eq!(reminder(&full, &book), "");
        // 清單沒有變，說明欄一個字都不動。
        assert!(relabel(&full, &new, &mut book).is_none());
        // 「保留」和沒有代號的行留在原位。「P1 的紀錄」說的是來源。
        for (typed, code) in [("P1 的紀錄", None), ("1. [Ｎ０３] 依據", Some("N03")), ("① n1、依據", Some("N01")), ("P１ 的紀錄", None)] {
            assert_eq!(reason_line(typed).map(|(code, _)| code).as_deref(), code, "{typed}");
        }
        let mut book = Book { list: old.to_vec(), ..Book::default() };
        // 清單裡沒有的單一位數是接著寫的字。依據裡提到的別項代號一起換。最後的空行留著。
        let note = "保留 已再查過\nN02 太硬，和 N01 同一時間\nq9 是病房代稱\n";
        assert_eq!(save(note, &new, &mut book), "保留 已再查過\nN01 太硬，和 N02 同一時間\nq9 是病房代稱\n");
    }

    /// 第七輪實測：打字停頓時存下的半句，讓依據不見，或跑到別欄開頭相同的句子。
    #[test]
    fn a_half_typed_sentence_never_moves_or_drops_a_reason() {
        let mut book = Book { list: vec![line("N01", 'A', "家屬下午在旁陪伴病人")], ..Book::default() };
        let mut note = "N01 本班巡房時看到女兒".to_owned();
        // 倒退到剩四個字，停一下，再打完。依據一直都在，只提醒再看一次。
        for text in ["家屬下午", "家屬下午都在", "家屬下午都在旁陪伴病人"] {
            note = save(&note, &[line("N01", 'A', text)], &mut book);
        }
        assert_eq!(note, "N01 本班巡房時看到女兒");
        assert_eq!(reminder(&note, &book), "N01 的句子改過，請再看一次依據對不對。");
        // 別欄另寫一句開頭相同的話，沒有依據，要自己寫。
        for text in ["家屬下午", "家屬下午去吃飯"] {
            note = save(&note, &[line("N01", 'S', text), line("N02", 'A', "家屬下午都在旁陪伴病人")], &mut book);
        }
        assert_eq!(note, "N02 本班巡房時看到女兒");
        // 使用者重寫了依據，就以現在這一句為準，不再提醒。
        note = save("N02 女兒三點到五點都在", &[line("N01", 'A', "家屬下午都在旁陪伴病人")], &mut book);
        assert_eq!((note.as_str(), reminder(&note, &book)), ("N01 女兒三點到五點都在", String::new()));
        // 中間暫時寫錯被擋下，那一項從清單消失。改好後依據回來。
        note = save(&note, &[], &mut book);
        assert_eq!(note, "");
        note = save(&note, &[line("N01", 'A', "家屬下午多在旁陪伴病人")], &mut book);
        assert_eq!(note, "N01 女兒三點到五點都在");
        // 整句換成不相干的內容，依據不能留給新的那一句。
        note = save(&note, &[line("N01", 'A', "病人說想喝水")], &mut book);
        assert!(note.is_empty() && reminder(&note, &book).contains("「家屬下午都在旁陪伴病人」女兒三點到五點都在"), "{}", reminder(&note, &book));
        // 含糊說法寫出整句，另一句「再看看」不會拿到它的依據。
        let mut book = Book { list: vec![line("V01", 'A', "右前臂敷料再看看")], ..Book::default() };
        let note = save("V01 換藥護理師說要再換一次", &[line("V01", 'B', "晚餐吃多少再看看")], &mut book);
        assert_eq!(note, "");
    }

    #[test]
    fn the_same_sentence_in_two_fields_keeps_two_reasons() {
        let all = [line("N01", 'S', "家屬在旁陪伴"), line("N02", 'A', "家屬在旁陪伴"), line("N03", 'R', "枕頭請放軟的")];
        let mut book = Book { list: all.to_vec(), ..Book::default() };
        let note = save("N01 上午看到兒子\nN02 下午看到女兒\nN03 病人說太硬", &[line("N01", 'A', "家屬在旁陪伴"), line("N02", 'R', "枕頭請放軟的")], &mut book);
        assert_eq!(note, "N01 下午看到女兒\nN02 病人說太硬");
        assert_eq!(save(&note, &all, &mut book), "N02 下午看到女兒\nN03 病人說太硬\nN01 上午看到兒子");
        // 兩句都像，分不出誰是誰，就不猜，依據收起來給使用者看。
        let mut book = Book { list: vec![line("N01", 'A', "上午家屬在旁陪伴"), line("N02", 'A', "下午家屬在旁陪伴")], ..Book::default() };
        let note = save("N01 看到女兒\nN02 看到兒子", &[line("N01", 'A', "晚上家屬在旁陪伴"), line("N02", 'A', "中午家屬在旁陪伴")], &mut book);
        assert!(note.is_empty() && book.aside.len() == 2, "{note}");
    }

    /// 模擬真的打字：一次一個字、隨時停下來存檔，剪下、貼上、搬欄、插入新句。
    /// 每一項依據都寫明是為哪一句寫的，最後逐項核對。
    #[test]
    fn typing_moving_and_pausing_never_puts_a_reason_on_another_sentence() {
        let words: Vec<char> = "家屬病人在旁陪伴說想喝水枕頭請放軟的希望關燈睡得好吃飯下午上午晚上女兒兒子太硬了".chars().collect();
        let mut seed = 20_261_228_u64;
        let mut roll = move |n: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % n
        };
        let numbered = |rows: &[(char, String)]| -> Vec<String> {
            let mut rows: Vec<_> = rows.iter().filter(|(_, text)| text.chars().count() > 1).collect();
            rows.sort_by_key(|(field, _)| "ISBAR".find(*field));
            rows.iter().enumerate().map(|(n, (field, text))| line(&format!("N{:02}", n + 1), *field, text)).collect()
        };
        let (mut kept, mut shelved) = (0, 0);
        for _ in 0..4000 {
            let sentence = |roll: &mut dyn FnMut(usize) -> usize| (0..4 + roll(6)).map(|_| words[roll(words.len())]).collect::<String>();
            let mut rows: Vec<(char, String)> = (0..2 + roll(3)).map(|_| ("SBAR".as_bytes()[roll(4)] as char, sentence(&mut roll))).collect();
            let mut book = Book { list: numbered(&rows), ..Book::default() };
            let mut note: String = book.list.iter().map(|item| format!("{} 為了{}\n", code_of(item), quoted(item).iter().collect::<String>())).collect();
            let reasons = book.list.len();
            for _ in 0..3 {
                let at = roll(rows.len());
                match roll(5) {
                    // 刪掉句尾幾個字，停幾次，再打別的字。
                    0 | 1 => {
                        let keep = roll(rows[at].1.chars().count());
                        rows[at].1 = rows[at].1.chars().take(keep).collect();
                        note = save(&note, &numbered(&rows), &mut book);
                        for _ in 0..1 + roll(5) {
                            rows[at].1.push(words[roll(words.len())]);
                            if roll(2) == 0 {
                                note = save(&note, &numbered(&rows), &mut book);
                            }
                        }
                    }
                    2 => rows[at].0 = "SBAR".as_bytes()[roll(4)] as char,
                    3 => {
                        let cut = rows.remove(at);
                        note = save(&note, &numbered(&rows), &mut book);
                        rows.push(cut);
                    }
                    _ => {
                        rows.push(("SBAR".as_bytes()[roll(4)] as char, String::new()));
                        for _ in 0..5 {
                            rows.last_mut().unwrap().1.push(words[roll(words.len())]);
                            note = save(&note, &numbered(&rows), &mut book);
                        }
                    }
                }
                note = save(&note, &numbered(&rows), &mut book);
                let mut used = Vec::new();
                for (code, why) in note.lines().filter_map(reason_line) {
                    let now = book.list.iter().find(|item| code_of(item) == code).unwrap_or_else(|| panic!("{code} 不在清單\n{note}"));
                    let meant = why.trim().trim_start_matches("為了");
                    assert!(alike(&line("N01", 'A', meant), now, true), "{meant} 配到 {now}");
                    assert!(!used.contains(&code), "{code} 寫了兩次\n{note}");
                    used.push(code);
                    kept += 1;
                }
                shelved += book.aside.len();
                // 一項都不會無聲不見：不是在說明欄，就是收在下方看得到。
                assert_eq!(used.len() + book.aside.len(), reasons, "{note}\n{:?}", book.aside);
            }
        }
        assert!(kept > 10_000 && shelved > 3000, "{kept} {shelved}");
    }

    #[test]
    fn the_caret_stays_where_the_nurse_was_typing() {
        // 手打的代碼換成標準寫法，游標仍在代碼後面。
        let (old, new) = ("清醒。[P2]\n下一行", "清醒。［EVAL-01-P2・v1.0］\n下一行");
        assert_eq!(caret(old, new, "清醒。[P2]".encode_utf16().count()), "清醒。［EVAL-01-P2・v1.0］".encode_utf16().count());
        // 改動在游標後面，不動。
        assert_eq!(caret(old, new, 2), 2);
        // 復原後停在改動處，不跳到欄尾。
        assert_eq!(change_end("病人精神較佳。錯家屬在場。", "病人精神較佳。家屬在場。"), 7);
        assert_eq!(change_end("甲", "甲𠮷乙"), 4);
        assert_eq!(change_end("", ""), 0);
    }
}
