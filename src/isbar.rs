use crate::{ISO8601, SourceRecord};
use std::{borrow::Cow, cell::RefCell, collections::{HashMap, HashSet}, sync::Arc};

pub struct SectionSpec { pub key: &'static str, pub code: &'static str, pub name: &'static str, pub prompt: &'static str, pub rows: u8 }
pub const SECTIONS: [SectionSpec; 5] = [
    SectionSpec { key: "I", code: "I", name: "病人識別", prompt: "案例識別、床號、年齡與性別、科別、住院天數［來源代碼］", rows: 2 },
    SectionSpec { key: "S", code: "S", name: "目前狀況", prompt: "本班住院或急診主要變化、剛發生或待追蹤問題［來源代碼］", rows: 3 },
    SectionSpec { key: "B", code: "B", name: "過去病史", prompt: "相關既往病史、用藥變動、已知過敏及相關治療經過［來源代碼］", rows: 3 },
    SectionSpec { key: "A", code: "A", name: "護理評估", prompt: "最新生命徵象、管路與傷口、護理評估摘要及異常趨勢［來源代碼］", rows: 3 },
    SectionSpec { key: "R", code: "R", name: "接班追蹤", prompt: "下一班要完成的追蹤、待回報檢查、待聯繫或衛教重點［來源代碼］", rows: 4 },
];
pub const HEADINGS: [&str; 5] = ["I｜病人識別", "S｜目前狀況", "B｜過去病史", "A｜護理評估", "R｜接班追蹤"];

#[inline] pub fn normalize_eol(text: &str) -> Cow<'_, str> {
    let b = text.as_bytes(); if !b.contains(&b'\r') { return Cow::Borrowed(text); }
    let (mut out, mut i) = (String::with_capacity(b.len()), 0);
    while i < b.len() {
        if b[i] == b'\r' { out.push('\n'); if b.get(i + 1) == Some(&b'\n') { i += 1; } i += 1; }
        else { let st = i; while i < b.len() && b[i] != b'\r' { i += 1; } out.push_str(&text[st..i]); }
    }
    Cow::Owned(out)
}
#[inline] fn line_eq_heading(line: &str) -> bool {
    if !matches!(line.as_bytes().first(), Some(b'I' | b'S' | b'B' | b'A' | b'R' | b'\\')) { return false; }
    let mut s = line.as_bytes(); while s.first() == Some(&b'\\') { s = &s[1..]; }
    HEADINGS.iter().any(|&h| s == h.as_bytes())
}
pub fn protect_line(line: &str) -> Cow<'_, str> { if line_eq_heading(line) { Cow::Owned(format!("\\{}", line)) } else { Cow::Borrowed(line) } }
pub fn unprotect_line(line: &str) -> &str { if line.starts_with('\\') && line_eq_heading(line) { &line[1..] } else { line } }
#[inline] fn write_protected_bytes(src: &str, out: &mut String) {
    let b = src.as_bytes();
    if !b.contains(&b'\n') && !b.contains(&b'\r') { if line_eq_heading(src) { out.push('\\'); } out.push_str(src); return; }
    let (mut i, mut ls) = (0usize, 0usize);
    while i <= b.len() {
        if i == b.len() || b[i] == b'\n' || b[i] == b'\r' {
            let line = &src[ls..i]; if line_eq_heading(line) { out.push('\\'); } out.push_str(line);
            if i < b.len() { out.push('\n'); if b[i] == b'\r' && b.get(i + 1) == Some(&b'\n') { i += 1; } }
            i += 1; ls = i;
        } else { i += 1; }
    }
}
pub fn serialize(values: &[&str]) -> String {
    let vc = values.len().min(5); if !values[..vc].iter().any(|v| ISO8601::has_non_blank(v)) { return String::new(); }
    let mut out = String::with_capacity(96 + values[..vc].iter().map(|v| v.len() + 8).sum::<usize>());
    for (i, h) in HEADINGS.iter().enumerate() { if i > 0 { out.push_str("\n\n"); } out.push_str(h); out.push('\n'); if i < vc && !values[i].is_empty() { write_protected_bytes(values[i], &mut out); } }
    out
}
pub fn serialize_owned(values: &[String]) -> String { let r: Vec<&str> = values.iter().map(String::as_str).collect(); serialize(&r) }
pub fn parse(text: &str) -> Option<[String; 5]> {
    let normalized=normalize_eol(text);
    let text = if normalized.contains("\n\nB｜重要背景\n") && !normalized.contains("\n\nB｜過去病史\n") {
        Cow::Owned(normalized.replacen("\n\nB｜重要背景\n","\n\nB｜過去病史\n",1))
    } else { normalized };
    let (input, mut pos, mut out): (Cow<'_, str>, usize, [String; 5]) = (text, 0, Default::default());
    for i in 0..5 {
        let h = HEADINGS[i]; if !input[pos..].starts_with(h) || input.as_bytes().get(pos + h.len()) != Some(&b'\n') { return None; }
        pos += h.len() + 1;
        let end = if i < 4 { let (nh, mut sr) = (HEADINGS[i + 1], pos); loop { let c = sr + input[sr..].find("\n\n")?; let a = c + 2; if input[a..].starts_with(nh) && input.as_bytes().get(a + nh.len()) == Some(&b'\n') { break c; } sr = c + 1; } } else { input.len() };
        let sl = &input[pos..end];
        if sl.as_bytes().contains(&b'\\') { let mut d = String::with_capacity(sl.len()); for (li, l) in sl.split('\n').enumerate() { if li > 0 { d.push('\n'); } d.push_str(unprotect_line(l)); } out[i] = d; } else { out[i] = sl.to_owned(); }
        pos = if i < 4 { end + 2 } else { end };
    }
    Some(out)
}
/// 還沒寫任何內容，包含清空後留下的五個空欄。
pub fn blank(text: &str) -> bool { !ISO8601::has_non_blank(text) || parse(text).is_some_and(|v| !v.iter().any(|s| ISO8601::has_non_blank(s))) }
#[inline] pub fn ready(text: &str) -> bool { ISO8601::has_non_blank(text) && parse(text).map_or(true, |v| v.iter().all(|s| ISO8601::has_non_blank(s))) }
pub fn escape_html_into(text: &str, out: &mut String) {
    let mut ls = 0;
    for (i, &c) in text.as_bytes().iter().enumerate() {
        let esc = match c { b'&' => "&amp;", b'<' => "&lt;", b'>' => "&gt;", b'"' => "&quot;", b'\'' => "&#39;", _ => continue };
        out.push_str(&text[ls..i]); out.push_str(esc); ls = i + 1;
    }
    out.push_str(&text[ls..]);
}
pub fn escape_html(text: &str) -> String { let mut o = String::with_capacity(text.len()); escape_html_into(text, &mut o); o }
#[inline] fn is_valid_cite(tok: &str) -> bool {
    let Some(in_s) = tok.strip_prefix('［').and_then(|s| s.strip_suffix('］')) else { return false; };
    if !in_s.starts_with("DEMO-") && !in_s.starts_with("EVAL-") { return false; }
    let b = in_s[5..].as_bytes(); if b.len() < 7 || !b[0].is_ascii_digit() || !b[1].is_ascii_digit() || b[2] != b'-' || !b[3].is_ascii_uppercase() || !b[4].is_ascii_digit() { return false; }
    let mut i = 5; while i < b.len() && b[i].is_ascii_digit() { i += 1; }
    let r = &in_s[5 + i..]; r.starts_with('・') && r.len() > '・'.len_utf8() && !r.contains('\n') && !r.contains('［')
}

struct CiteEntry { inline: String, chip: String }
#[derive(Default)] struct SlotCache { key: String, val: Option<Arc<str>>, map: HashMap<String, Arc<str>> }
struct Bucket { hash: u64, ptr_triples: Vec<[usize; 3]>, srcs: Vec<(String, String, String)>, index: HashMap<String, CiteEntry>, slots: [SlotCache; 3] }
#[derive(Default)] struct CacheState { last: usize, last_ptr: usize, last_len: usize, buckets: Vec<Bucket> }
thread_local! { static CACHE: RefCell<CacheState> = RefCell::new(CacheState::default()); }

#[inline] fn triple(r: &SourceRecord) -> [usize; 3] { [r.id.as_ptr() as usize, r.version.as_ptr() as usize, r.title.as_ptr() as usize] }
fn bucket_idx(sources: &[SourceRecord], st: &mut CacheState) -> usize {
    let sp = sources.as_ptr() as usize;
    if !st.buckets.is_empty() && st.last_ptr == sp && st.last_len == sources.len() {
        let pt = &st.buckets[st.last].ptr_triples; if pt.len() == sources.len() && pt.iter().zip(sources).all(|(p, r)| *p == triple(r)) { return st.last; }
    }
    let same = |a: &[(String, String, String)]| a.len() == sources.len() && a.iter().zip(sources).all(|((i, v, t), r)| i == &*r.id && v == &*r.version && t == &*r.title);
    if !st.buckets.is_empty() && same(&st.buckets[st.last].srcs) { st.last_ptr = sp; st.last_len = sources.len(); return st.last; }
    let mut h: u64 = 14695981039346656037;
    let mut mix = |bs: &[u8]| { for &b in bs { h = (h ^ b as u64).wrapping_mul(1099511628211); } h = h.wrapping_mul(1099511628211); };
    mix(&[(sources.len() & 0xFF) as u8]); for s in sources { mix(s.id.as_bytes()); mix(s.version.as_bytes()); mix(s.title.as_bytes()); }
    if let Some(pos) = st.buckets.iter().position(|b| b.hash == h && same(&b.srcs)) { st.last = pos; st.last_ptr = sp; st.last_len = sources.len(); return pos; }
    if st.buckets.len() >= 64 { st.buckets.clear(); }
    let mut index = HashMap::with_capacity(sources.len());
    for s in sources {
        let (tok, suf) = (format!("［{}・{}］", s.id, s.version), s.id.rsplit('-').next().unwrap_or(""));
        let base = format!("<button type=\"button\" class=\"isbar-ref\" data-cite-id=\"{}\" data-cite-version=\"{}\" aria-label=\"{}\">", escape_html(&s.id), escape_html(&s.version), escape_html(&format!("查看來源 {} {} {}", s.id, s.version, s.title)));
        index.insert(tok.clone(), CiteEntry { inline: format!("{}{}</button>", base, escape_html(suf)), chip: format!("{}{}</button>", base, escape_html(&format!("{} · {}", suf, s.title))) });
    }
    st.buckets.push(Bucket { hash: h, ptr_triples: sources.iter().map(triple).collect(), srcs: sources.iter().map(|s| (s.id.to_string(), s.version.to_string(), s.title.to_string())).collect(), index, slots: Default::default() });
    st.last = st.buckets.len() - 1; st.last_ptr = sp; st.last_len = sources.len(); st.last
}
fn cite_buttons(text: &str, index: &HashMap<String, CiteEntry>, inline: bool) -> String {
    if !text.contains('［') || index.is_empty() { return if inline { escape_html(text) } else { String::new() }; }
    let (mut out, mut seen, mut cursor, mut scan) = (String::with_capacity(text.len()), if inline { None } else { Some(HashSet::new()) }, 0, 0);
    while let Some(or) = text[scan..].find('［') {
        let ao = scan + or + '［'.len_utf8(); let Some(cr) = text[ao..].find('］') else { break; }; let end = ao + cr + '］'.len_utf8(); let tok = &text[scan + or..end];
        if is_valid_cite(tok) { if let Some(entry) = index.get(tok) { if seen.as_ref().is_none_or(|s| !s.contains(tok)) {
            if inline { escape_html_into(&text[cursor..scan + or], &mut out); out.push_str(&entry.inline); cursor = end; }
            else { out.push_str(&entry.chip); if let Some(s) = seen.as_mut() { s.insert(tok.to_owned()); } }
        } } }
        scan = end;
    }
    if inline { escape_html_into(&text[cursor..], &mut out); } out
}
pub fn field_references(text: &str, sources: &[SourceRecord]) -> String {
    CACHE.with(|c| { let mut st = c.borrow_mut(); let bi = bucket_idx(sources, &mut st); let ch = cite_buttons(text, &st.buckets[bi].index, false); if ch.is_empty() { String::new() } else { format!("<span>核對來源</span>{}", ch) } })
}
fn cached_slot(text: &str, sources: &[SourceRecord], slot_idx: usize, build: impl FnOnce(&HashMap<String, CiteEntry>) -> String) -> Arc<str> {
    CACHE.with(|c| {
        let mut st = c.borrow_mut(); let bi = bucket_idx(sources, &mut st); let b = &mut st.buckets[bi];
        { let sc = &mut b.slots[slot_idx]; if sc.key == text { if let Some(ref v) = sc.val { return Arc::clone(v); } } if let Some(v) = sc.map.get(text).cloned() { sc.key.clear(); sc.key.push_str(text); sc.val = Some(Arc::clone(&v)); return v; } }
        let arc: Arc<str> = Arc::from(build(&b.index)); let sc = &mut b.slots[slot_idx]; if sc.map.len() >= 256 { sc.map.clear(); }
        sc.map.insert(text.to_owned(), Arc::clone(&arc)); sc.key.clear(); sc.key.push_str(text); sc.val = Some(Arc::clone(&arc)); arc
    })
}
/// 讀稿的人要看得出哪一行是交班者自己補的，哪一行改過來源的字。
fn noted(value: &str, sources: &[SourceRecord], index: &HashMap<String, CiteEntry>) -> String {
    let marks = crate::clinical::marks(value, sources);
    let row = |(line, mark): (&str, Option<&str>)| {
        let text = cite_buttons(line, index, true);
        mark.map_or(text.clone(), |mark| format!("<span class=\"unsourced\">{text}<small>{mark}</small></span>"))
    };
    value.lines().zip(marks).map(row).collect::<Vec<_>>().join("\n")
}
pub fn paper(text: &str, sources: &[SourceRecord]) -> Arc<str> {
    cached_slot(text, sources, 0, |idx| match parse(text) {
        Some(vals) => { let mut out = String::from("<dl class=\"nd-paper isbar-paper\" aria-label=\"ISBAR 交班稿\">"); for (sec, val) in SECTIONS.iter().zip(&vals) { out.push_str(&format!("<div><dt><span class=\"isbar-letter\">{}</span>{}</dt><dd>{}</dd></div>", sec.code, sec.name, noted(val, sources, idx))); } out.push_str("</dl>"); out }
        None => format!("<div class=\"nd-paper\">{}</div>", cite_buttons(text, idx, true)),
    })
}
pub fn editor(text: &str, manual: bool, sources: &[SourceRecord]) -> Arc<str> {
    cached_slot(text, sources, if manual { 2 } else { 1 }, |idx| {
        let refs = |t: &str| { let r = cite_buttons(t, idx, false); if r.is_empty() { String::new() } else { format!("<span>核對來源</span>{}", r) } };
        match if !ISO8601::has_non_blank(text) { Some(Default::default()) } else { parse(text) } {
            Some(vs) => {
                let mut out = format!("<fieldset class=\"isbar-editor\"><legend>ISBAR 交班稿</legend><p class=\"isbar-hint\">{}</p>", if manual { "依本床來源逐欄填寫，列出紀錄代碼。來源沒有記載的，另起一行寫「待確認」和缺什麼，不寫數值，發布時再寫由誰查證。人員請寫職稱，不寫姓名。" } else { "逐欄比對本床來源後可直接修訂，保留原文和紀錄代碼。來源沒有記載的，另起一行寫「待確認」和缺什麼，不寫數值，發布時再寫由誰查證。人員請寫職稱，不寫姓名。" });
                for (s, v) in SECTIONS.iter().zip(&vs) { out.push_str(&format!("<div class=\"isbar-field\"><label class=\"nd-field isbar-edit-row\"><span class=\"isbar-label\"><b class=\"isbar-letter\">{}</b><strong>{}</strong></span><textarea data-isbar-field=\"{}\" name=\"sec_{}\" rows=\"{}\" placeholder=\"{}\">\n{}</textarea></label><div class=\"isbar-refs\">{}</div></div>", s.code, s.name, s.code, s.code, s.rows, s.prompt, escape_html(v), refs(v))); }
                out.push_str("</fieldset>"); out
            }
            None => {
                let mut fields = [""; 5];
                fields[1] = text;
                let converted = serialize(&fields);
                let parsed = parse(&converted).unwrap_or_default();
                let mut html = String::from("<p class=\"nd-notice\">原始文字已放入 S 欄。請分配到正確欄位並核對來源，儲存後才會更新。</p><fieldset class=\"isbar-editor\"><legend>整理舊稿</legend>");
                for (spec, value) in SECTIONS.iter().zip(parsed) {
                    html.push_str(&format!(r#"<div class="isbar-field"><label class="nd-field">{}<textarea data-isbar-field="{}" name="sec_{}" rows="4">{}</textarea></label><div class="isbar-refs">{}</div></div>"#,spec.name,spec.code,spec.code,escape_html(&value),refs(&value)));
                }
                html.push_str("</fieldset>");
                html
            },
        }
    })
}
