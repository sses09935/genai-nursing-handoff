use crate::{ActorInfo, ActorRef, AppError, AuditEvent, CaseId, CaseState, EventList, GenerationInfo, HandoffTimerState, InitialGeneratedDraft, Phase, QuestionItem, ReviewKey, Role, RosterInfo, SourceField, SourceRecord, Stamp, StoreDoc, Str, TaskItem, TimerTiming, VersionSnapshot, VitalItem};
use std::{borrow::Cow, sync::Arc};

#[derive(Clone, Debug, PartialEq)] pub enum Json { Null, Bool(bool), Int(i64), Float(f64), Str(String), Arr(Vec<Json>), Obj(Vec<(String, Json)>) }
impl Json {
    #[inline] pub fn as_str(&self) -> Option<&str> { if let Self::Str(s) = self { Some(s) } else { None } }
    #[inline] pub fn as_bool(&self) -> Option<bool> { if let Self::Bool(b) = self { Some(*b) } else { None } }
    #[inline] pub fn as_f64(&self) -> Option<f64> { match self { Self::Int(i) => Some(*i as f64), Self::Float(d) => Some(*d), _ => None } }
    #[inline] pub fn as_i64(&self) -> Option<i64> { match self { Self::Int(i) => Some(*i), Self::Float(d) if d.is_finite() && d.fract() == 0.0 && d.abs() <= 9_007_199_254_740_991.0 => Some(*d as i64), _ => None } }
    #[inline] pub fn as_arr(&self) -> Option<&[Json]> { if let Self::Arr(a) = self { Some(a) } else { None } }
    #[inline] pub fn as_obj(&self) -> Option<&[(String, Json)]> { if let Self::Obj(o) = self { Some(o) } else { None } }
    #[inline] pub fn get(&self, key: &str) -> Option<&Json> { self.as_obj()?.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v) }
    #[inline] pub fn jstr(&self, key: &str) -> Option<&str> { self.get(key)?.as_str() }
    #[inline] pub fn ji64(&self, key: &str) -> Option<i64> { self.get(key)?.as_i64() }
    pub fn parse(bytes: &[u8]) -> Result<Self, AppError> { let mut p = Parser { b: bytes, i: 0 }; let v = p.val(0)?; p.ws(); if p.i != p.b.len() { return Err(p.err()); } Ok(v) }
}

pub struct FastAction<'a> { pub id: CaseId, pub is_edit: bool, pub rev: i64, pub raw_text: Option<&'a [u8]> }
struct Parser<'a> { b: &'a [u8], i: usize }
impl<'a> Parser<'a> {
    #[inline] fn err(&self) -> AppError { AppError::new(400, "INVALID_JSON", "無法讀取傳入的資料。") }
    #[inline] fn ws(&mut self) { while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') { self.i += 1; } }
    #[inline] fn eat(&mut self, lit: &[u8]) -> bool { if self.b[self.i..].starts_with(lit) { self.i += lit.len(); true } else { false } }
    fn digits(&mut self) -> Result<(), AppError> { if !self.b.get(self.i).is_some_and(u8::is_ascii_digit) { return Err(self.err()); } while self.b.get(self.i).is_some_and(u8::is_ascii_digit) { self.i += 1; } Ok(()) }
    fn val(&mut self, depth: u8) -> Result<Json, AppError> {
        if depth > 64 { return Err(self.err()); } self.ws();
        match *self.b.get(self.i).ok_or_else(|| self.err())? {
            b'n' if self.eat(b"null") => Ok(Json::Null), b't' if self.eat(b"true") => Ok(Json::Bool(true)), b'f' if self.eat(b"false") => Ok(Json::Bool(false)),
            b'"' => Ok(Json::Str(self.string()?.into_owned())),
            b'[' => { self.i += 1; self.ws(); let mut a = Vec::new(); if self.b.get(self.i) == Some(&b']') { self.i += 1; return Ok(Json::Arr(a)); } loop { a.push(self.val(depth + 1)?); self.ws(); match self.b.get(self.i).copied() { Some(b',') => self.i += 1, Some(b']') => { self.i += 1; return Ok(Json::Arr(a)); } _ => return Err(self.err()) } } }
            b'{' => { self.i += 1; self.ws(); let mut o = Vec::new(); if self.b.get(self.i) == Some(&b'}') { self.i += 1; return Ok(Json::Obj(o)); } loop { self.ws(); let k = self.string()?.into_owned(); if !self.colon() { return Err(self.err()); } o.push((k, self.val(depth + 1)?)); self.ws(); match self.b.get(self.i).copied() { Some(b',') => self.i += 1, Some(b'}') => { self.i += 1; return Ok(Json::Obj(o)); } _ => return Err(self.err()) } } }
            b'-' | b'0'..=b'9' => self.number(), _ => Err(self.err()),
        }
    }
    fn scan_raw(&mut self) -> Result<(&'a [u8], bool), AppError> {
        if self.b.get(self.i) != Some(&b'"') { return Err(self.err()); } self.i += 1; let (st, mut esc) = (self.i, false);
        while self.i < self.b.len() { let c = self.b[self.i]; if c == b'"' { let r = &self.b[st..self.i]; self.i += 1; return Ok((r, esc)); } if c < 0x20 { return Err(self.err()); } if c == b'\\' { esc = true; self.i += 2; } else { self.i += 1; } } Err(self.err())
    }
    fn string(&mut self) -> Result<Cow<'a, str>, AppError> { let (r, esc) = self.scan_raw()?; if !esc { Ok(Cow::Borrowed(std::str::from_utf8(r).map_err(|_| self.err())?)) } else { Ok(Cow::Owned(decode_esc(r).ok_or_else(|| self.err())?)) } }
    fn number(&mut self) -> Result<Json, AppError> {
        let (st, neg, mut is_f) = (self.i, self.b[self.i] == b'-', false); if neg { self.i += 1; }
        match self.b.get(self.i).copied() { Some(b'0') => self.i += 1, Some(b'1'..=b'9') => self.digits()?, _ => return Err(self.err()) }
        if self.b.get(self.i) == Some(&b'.') { is_f = true; self.i += 1; self.digits()?; }
        if self.b.get(self.i).is_some_and(|&c| c == b'e' || c == b'E') { is_f = true; self.i += 1; if self.b.get(self.i).is_some_and(|&c| c == b'+' || c == b'-') { self.i += 1; } self.digits()?; }
        let s = std::str::from_utf8(&self.b[st..self.i]).map_err(|_| self.err())?;
        if !is_f { if neg && s == "-0" { return Ok(Json::Float(-0.0)); } if let Ok(v) = s.parse::<i64>() { return Ok(Json::Int(v)); } }
        let f: f64 = s.parse().map_err(|_| self.err())?; if f.is_finite() { Ok(Json::Float(f)) } else { Err(self.err()) }
    }
    #[inline] fn key_bytes(&mut self) -> Option<&'a [u8]> { self.ws(); let (raw, esc) = self.scan_raw().ok()?; (!esc).then_some(raw) }
    #[inline] fn colon(&mut self) -> bool { self.ws(); if self.b.get(self.i) == Some(&b':') { self.i += 1; self.ws(); true } else { false } }
}

fn hex4(s: &[u8]) -> Option<u16> { if s.len() < 4 { return None; } s[..4].iter().try_fold(0u16, |v, &b| Some((v << 4) | match b { b'0'..=b'9' => b - b'0', b'A'..=b'F' => b - b'A' + 10, b'a'..=b'f' => b - b'a' + 10, _ => return None } as u16)) }
fn decode_esc(raw: &[u8]) -> Option<String> {
    let (mut out, mut i, mut ls) = (Vec::with_capacity(raw.len()), 0, 0);
    while i < raw.len() {
        if raw[i] != b'\\' { i += 1; continue; } out.extend_from_slice(&raw[ls..i]); i += 1;
        match *raw.get(i)? {
            e @ (b'"' | b'\\' | b'/') => out.push(e), b'b' => out.push(0x08), b'f' => out.push(0x0C), b'n' => out.push(b'\n'), b'r' => out.push(b'\r'), b't' => out.push(b'\t'),
            b'u' => {
                let u1 = hex4(&raw[i + 1..])?; i += 4;
                let cp = if (0xD800..=0xDBFF).contains(&u1) { if raw.get(i + 1..i + 3) != Some(b"\\u") { return None; } let u2 = hex4(&raw[i + 3..])?; if !(0xDC00..=0xDFFF).contains(&u2) { return None; } i += 6; 0x10000 + (((u1 as u32 - 0xD800) << 10) | (u2 as u32 - 0xDC00)) } else { u1 as u32 };
                out.extend_from_slice(char::from_u32(cp)?.encode_utf8(&mut [0u8; 4]).as_bytes());
            }
            _ => return None,
        }
        i += 1; ls = i;
    }
    out.extend_from_slice(&raw[ls..]); String::from_utf8(out).ok()
}
pub fn decode_raw_str(raw: &[u8]) -> Result<String, AppError> {
    let err = || AppError::new(400, "INVALID_JSON", "無法讀取傳入的資料。");
    if !raw.contains(&b'\\') { Ok(std::str::from_utf8(raw).map_err(|_| err())?.to_owned()) } else { decode_esc(raw).ok_or_else(err) }
}
#[inline] pub fn raw_str_eq(raw: &[u8], plain: &str) -> bool {
    let p = plain.as_bytes(); if !raw.contains(&b'\\') { return raw == p; } let (mut ri, mut pi) = (0usize, 0usize);
    while ri < raw.len() {
        if raw[ri] != b'\\' { let st = ri; while ri < raw.len() && raw[ri] != b'\\' { ri += 1; } let n = ri - st; if pi + n > p.len() || &p[pi..pi + n] != &raw[st..ri] { return false; } pi += n; continue; }
        ri += 1; let Some(&esc) = raw.get(ri) else { return false };
        let b = match esc { b'"' | b'\\' | b'/' => esc, b'b' => 0x08, b'f' => 0x0C, b'n' => b'\n', b'r' => b'\r', b't' => b'\t', b'u' => return decode_raw_str(raw).is_ok_and(|d| d == plain), _ => return false };
        if p.get(pi) != Some(&b) { return false; } pi += 1; ri += 1;
    }
    pi == p.len()
}
pub fn parse_action_fast(bytes: &[u8]) -> Option<FastAction<'_>> {
    let mut p = Parser { b: bytes, i: 0 }; p.ws(); if p.b.get(p.i) != Some(&b'{') { return None; } p.i += 1; p.ws(); if p.b.get(p.i) == Some(&b'}') { return None; }
    let (mut seen, mut cid, mut is_edit, mut rev, mut raw_text) = (0u8, None, false, 0i64, None);
    loop {
        let k = p.key_bytes()?; if !p.colon() { return None; }
        match k {
            b"id" if (seen & 1) == 0 => { seen |= 1; cid = Some(CaseId::parse(std::str::from_utf8(p.key_bytes()?).ok()?)?); }
            b"action" if (seen & 2) == 0 => { seen |= 2; match p.key_bytes()? { b"edit" => is_edit = true, b"read" => is_edit = false, _ => return None } }
            b"revision" if (seen & 4) == 0 && p.i < p.b.len() => {
                seen |= 4; let st = p.i;
                if p.b[p.i] == b'0' { p.i += 1; if p.b.get(p.i).is_some_and(u8::is_ascii_digit) { return None; } } else if (b'1'..=b'9').contains(&p.b[p.i]) { while p.b.get(p.i).is_some_and(u8::is_ascii_digit) { p.i += 1; } } else { return None; }
                if p.b.get(p.i).is_some_and(|&c| matches!(c, b'.' | b'e' | b'E')) || p.i - st > 18 { return None; }
                rev = p.b[st..p.i].iter().fold(0i64, |v, &d| v * 10 + (d - b'0') as i64);
            }
            b"payload" if (seen & 8) == 0 && p.b.get(p.i) == Some(&b'{') => {
                seen |= 8; p.i += 1; p.ws();
                if p.b.get(p.i) == Some(&b'}') { p.i += 1; raw_text = None; } else {
                    if p.key_bytes()? != b"text" || !p.colon() || p.b.get(p.i) != Some(&b'"') { return None; }
                    let (raw, has_esc) = p.scan_raw().ok()?; if !has_esc && std::str::from_utf8(raw).is_err() { return None; }
                    raw_text = Some(raw); p.ws(); if p.b.get(p.i) != Some(&b'}') { return None; } p.i += 1;
                }
            }
            _ => return None,
        }
        p.ws(); match p.b.get(p.i).copied() { Some(b',') => p.i += 1, Some(b'}') => { p.i += 1; break; } _ => return None }
    }
    p.ws(); if p.i != p.b.len() || (seen & 7) != 7 { return None; } Some(FastAction { id: cid?, is_edit, rev, raw_text })
}

pub struct JsonWriter { pub buf: Vec<u8> }
impl JsonWriter {
    #[inline] pub fn with_capacity(cap: usize) -> Self { Self { buf: Vec::with_capacity(cap) } }
    #[inline] pub fn raw(&mut self, s: &str) { self.buf.extend_from_slice(s.as_bytes()); }
    #[inline] pub fn raw_bytes(&mut self, b: &[u8]) { self.buf.extend_from_slice(b); }
    #[inline] pub fn byte(&mut self, b: u8) { self.buf.push(b); }
    #[inline] pub fn bool_val(&mut self, v: bool) { self.raw(if v { "true" } else { "false" }); }
    #[inline] pub fn int(&mut self, v: i64) {
        if v >= 0 { let (mut t, mut i, mut x) = ([0u8; 24], 24, v as u64); loop { i -= 1; t[i] = b'0' + (x % 10) as u8; x /= 10; if x == 0 { break; } } self.buf.extend_from_slice(&t[i..]); }
        else { use std::io::Write; let _ = write!(&mut self.buf, "{}", v); }
    }
    #[inline] pub fn float(&mut self, v: f64) { if v == 0.0 { self.byte(b'0'); } else if v.fract() == 0.0 && v.abs() < 1e15 { self.int(v as i64); } else { use std::io::Write; let _ = write!(&mut self.buf, "{}", v); } }
    #[inline] pub fn str(&mut self, s: &str) {
        const H: &[u8; 16] = b"0123456789abcdef"; self.byte(b'"'); let (b, mut ls) = (s.as_bytes(), 0);
        for (i, &c) in b.iter().enumerate() {
            if c >= 0x20 && c != b'"' && c != b'\\' { continue; } if i > ls { self.buf.extend_from_slice(&b[ls..i]); }
            match c { b'"' => self.raw("\\\""), b'\\' => self.raw("\\\\"), 0x08 => self.raw("\\b"), 0x0C => self.raw("\\f"), b'\n' => self.raw("\\n"), b'\r' => self.raw("\\r"), b'\t' => self.raw("\\t"), _ => self.buf.extend_from_slice(&[b'\\', b'u', b'0', b'0', H[(c >> 4) as usize], H[(c & 0xF) as usize]]) }
            ls = i + 1;
        }
        if b.len() > ls { self.buf.extend_from_slice(&b[ls..]); } self.byte(b'"');
    }
    #[inline] pub fn key(&mut self, k: &str, first: bool) { if !first { self.byte(b','); } self.byte(b'"'); self.raw(k); self.raw("\":"); }
    #[inline] pub fn kv_str(&mut self, k: &str, v: &str, first: bool) { self.key(k, first); self.str(v); }
    #[inline] pub fn kv_bool(&mut self, k: &str, v: bool, first: bool) { self.key(k, first); self.bool_val(v); }
    #[inline] pub fn kv_int(&mut self, k: &str, v: i64, first: bool) { self.key(k, first); self.int(v); }
    #[inline] pub fn kv_opt_str(&mut self, k: &str, v: Option<&str>) { if let Some(s) = v { self.key(k, false); self.str(s); } }
    #[inline] pub fn kv_opt_bool(&mut self, k: &str, v: Option<bool>) { if let Some(b) = v { self.key(k, false); self.bool_val(b); } }
    #[inline] pub fn kv_opt_bool_null(&mut self, k: &str, v: Option<bool>) { self.key(k, false); match v { Some(b) => self.bool_val(b), None => self.raw("null") } }
    #[inline] pub fn kv_opt_float(&mut self, k: &str, v: Option<f64>) { self.key(k, false); match v { Some(d) => self.float(d), None => self.raw("null") } }
    #[inline] pub fn kv_opt_int(&mut self, k: &str, v: Option<i64>) { self.key(k, false); match v { Some(i) => self.int(i), None => self.raw("null") } }
    #[inline] fn opt_actor(&mut self, k: &str, a: &Option<ActorRef>) { if let Some(x) = a { self.key(k, false); self.write_actor(x); } }
    #[inline] pub fn obj(&mut self, f: impl FnOnce(&mut Self)) { self.byte(b'{'); f(self); self.byte(b'}'); }
    pub fn array<T>(&mut self, items: &[T], mut f: impl FnMut(&mut Self, &T)) { self.byte(b'['); for (i, it) in items.iter().enumerate() { if i > 0 { self.byte(b','); } f(self, it); } self.byte(b']'); }
    pub fn write_case_map(&mut self, first: bool, ids: &[CaseId], revs: &[i64; 13], mut f: impl FnMut(&mut Self, CaseId)) {
        self.key("cases", first); self.obj(|w| for (i, &c) in ids.iter().enumerate() { w.key(c.as_str(), i == 0); f(w, c); });
        self.key("revisions", false); self.obj(|w| for (i, &c) in ids.iter().enumerate() { w.kv_int(c.as_str(), revs[c.idx()], i == 0); });
    }
    pub fn write_value(&mut self, v: &Json) {
        match v {
            Json::Null => self.raw("null"), Json::Bool(b) => self.bool_val(*b), Json::Int(i) => self.int(*i), Json::Float(d) => self.float(*d),
            Json::Str(s) => self.str(s), Json::Arr(a) => self.array(a, |w, x| w.write_value(x)),
            Json::Obj(o) => self.obj(|w| { for (i, (k, x)) in o.iter().enumerate() { if i > 0 { w.byte(b','); } w.str(k); w.byte(b':'); w.write_value(x); } }),
        }
    }
    pub fn write_actor(&mut self, a: &ActorInfo) { self.obj(|w| { w.kv_str("role", &a.role, true); w.kv_str("username", &a.username, false); w.kv_str("name", &a.name, false); w.kv_opt_str("staffId", a.staff_id.as_deref()); }); }
    pub fn write_source(&mut self, s: &SourceRecord) {
        self.obj(|w| {
            w.kv_str("caseId", &s.case_id, true); w.kv_str("id", &s.id, false); w.kv_str("version", &s.version, false); w.kv_str("time", &s.time, false); w.kv_str("title", &s.title, false); w.kv_str("text", &s.text, false);
            if let Some(fs) = &s.fields { w.key("fields", false); w.array(fs, |aw, f| aw.obj(|fw| { fw.kv_str("label", &f.label, true); fw.kv_str("text", &f.text, false); })); }
            if let Some(r) = &s.roster { w.key("roster", false); w.obj(|rw| { rw.kv_str("demographics", &r.demographics, true); rw.kv_str("department", &r.department, false); rw.kv_str("stay", &r.stay, false); rw.kv_str("focus", &r.focus, false); }); }
            if let Some(vs) = &s.vitals { w.key("vitals", false); w.array(vs, |aw, v| aw.obj(|vw| { vw.kv_str("label", &v.label, true); vw.kv_opt_str("unit", v.unit.as_deref()); vw.kv_str("value", &v.value, false); })); }
        });
    }
    pub fn write_event(&mut self, e: &AuditEvent, mask: bool) { self.obj(|w| { w.kv_str("at", e.at.as_str(), true); w.kv_str("role", &e.role, false); w.kv_str("label", &e.label, false); w.kv_str("detail", if mask { "" } else { &e.detail }, false); w.opt_actor("actor", &e.actor); }); }
    pub fn write_task(&mut self, t: &TaskItem, sys: bool) { self.obj(|w| { w.kv_str("id", &t.id, true); if !sys { w.kv_str("title", &t.title, false); w.kv_str("owner", &t.owner, false); } w.kv_bool("done", t.done, false); if !sys { w.kv_str("result", &t.result, false); } w.kv_str("at", &t.at, false); w.opt_actor("completedBy", &t.completed_by); }); }
    pub fn write_question(&mut self, q: &QuestionItem) { self.obj(|w| { w.kv_str("id", &q.id, true); w.kv_str("text", &q.text, false); w.kv_str("answer", &q.answer, false); w.kv_int("version", q.version as i64, false); w.opt_actor("askedBy", &q.asked_by); w.opt_actor("answeredBy", &q.answered_by); }); }
    pub fn write_timer(&mut self, t: &HandoffTimerState) { self.obj(|w| { w.kv_int("startedAt", t.started_at, true); w.kv_opt_int("segmentAt", t.segment_at); w.kv_int("activeMs", t.active_ms, false); }); }
    pub fn write_timing(&mut self, t: &TimerTiming) { self.obj(|w| { w.kv_int("startedAt", t.started_at, true); w.kv_int("endedAt", t.ended_at, false); w.kv_int("activeMs", t.active_ms, false); w.kv_int("elapsedMs", t.elapsed_ms, false); }); }
    pub fn write_generation(&mut self, g: &GenerationInfo) { self.obj(|w| { w.kv_str("engine", &g.engine, true); w.kv_opt_str("at", g.at.as_deref()); w.kv_opt_str("reason", g.reason.as_deref()); w.kv_opt_str("executionId", g.execution_id.as_deref()); }); }
    pub fn write_version(&mut self, v: &VersionSnapshot, sys: bool) {
        self.obj(|w| {
            w.kv_int("number", v.number as i64, true); w.kv_str("at", v.at.as_str(), false); if !sys { w.kv_str("text", &v.text, false); } w.kv_str("role", &v.role, false);
            if !sys { w.key("references", false); w.array(&v.references, |aw, r| aw.str(r)); w.key("sources", false); w.array(&v.sources, |aw, s| aw.write_source(s)); w.key("questions", false); w.array(&v.questions, |aw, q| aw.write_question(q)); }
            w.kv_str("cutoff", &v.cutoff, false); w.kv_bool("manual", v.manual, false); w.opt_actor("approvedBy", &v.approved_by); w.opt_actor("acceptedBy", &v.accepted_by); w.kv_opt_str("acceptedAt", v.accepted_at.as_ref().map(Stamp::as_str));
            if !sys { if let Some(g) = &v.generation { w.key("generation", false); w.write_generation(g); } } if let Some(t) = &v.timing { w.key("timing", false); w.write_timing(t); }
        });
    }
    fn write_case_head(&mut self, c: &CaseState, sj: Option<&[u8]>, mask_pub: bool, no_clin: bool, latest: Option<&VersionSnapshot>) {
        self.byte(b'{'); self.kv_str("phase", c.phase.as_str(), true); self.kv_bool("resolved", c.resolved, false);
        self.kv_bool("updated", c.updated, false); self.kv_bool("manual", c.manual, false); self.kv_bool("read", c.read, false); self.key("sources", false);
        if no_clin { self.raw("[]"); } else if let Some(b) = sj.filter(|_| !mask_pub) { self.raw_bytes(b); } else { self.array(if mask_pub { latest.map_or(&[][..], |v| &v.sources) } else { &c.sources }, |aw, s| aw.write_source(s)); }
        self.kv_str("cutoff", if mask_pub { latest.map_or(c.cutoff.as_ref(), |v| v.cutoff.as_ref()) } else { c.cutoff.as_ref() }, false); self.key("draft", false);
    }
    fn write_case_tail(&mut self, c: &CaseState, full: bool, no_clin: bool, mask_pub: bool, ex: bool, sys: bool, latest: Option<&VersionSnapshot>) {
        self.key("checks", false); if full { self.array(&c.checks, |aw, k| aw.str(k.as_str())); } else { self.raw("[]"); }
        self.key("versions", false); if ex { self.raw("[]"); } else { self.array(&c.versions, |aw, v| aw.write_version(v, sys)); }
        self.key("questions", false); if no_clin { self.raw("[]"); } else { self.array(if mask_pub { latest.map_or(&[][..], |v| &v.questions) } else { &c.questions }, |aw, q| aw.write_question(q)); }
        self.key("events", false); self.array(c.events.as_slice(), |aw, e| aw.write_event(e, !full)); self.key("tasks", false); self.array(&c.tasks, |aw, t| aw.write_task(t, sys));
        self.kv_opt_str("resetEpoch", c.reset_epoch.as_deref()); self.kv_opt_str("timerResetEpoch", c.timer_reset_epoch.as_deref());
        if !no_clin { self.kv_opt_bool("profileSupplement", c.profile_supplement); }
        if (full || sys) && c.handoff_timer.is_some() { self.key("handoffTimer", false); self.write_timer(&c.handoff_timer.unwrap()); }
        if full {
            if c.details != crate::clinical::Details::default() {
                self.key("details", false);
                self.raw_bytes(&serde_json::to_vec(&c.details).expect("serializable case details"));
            }
            if let Some(g) = &c.generation { self.key("generation", false); self.write_generation(g); }
            if let Some(ig) = &c.initial_generated_draft { self.key("initialGeneratedDraft", false); self.obj(|iw| { iw.kv_str("text", &ig.text, true); iw.kv_str("cutoff", &ig.cutoff, false); iw.kv_str("engine", &ig.engine, false); iw.kv_opt_str("at", ig.at.as_deref()); iw.kv_opt_str("reason", ig.reason.as_deref()); iw.kv_opt_str("executionId", ig.execution_id.as_deref()); }); }
            self.opt_actor("lastEditedBy", &c.last_edited_by); self.opt_actor("lastReviewedBy", &c.last_reviewed_by);
        }
        self.opt_actor("acceptedBy", &c.accepted_by); self.kv_opt_str("acceptedAt", c.accepted_at.as_ref().map(Stamp::as_str)); self.byte(b'}');
    }
    pub fn write_case(&mut self, c: &CaseState, role: Role, sj: Option<&[u8]>) {
        let (full, no_clin, mask_pub, latest) = (matches!(role, Role::Admin | Role::Outgoing), matches!(role, Role::System | Role::Executor), role == Role::Incoming && matches!(c.phase, Phase::Review | Phase::Prepare), c.versions.last());
        self.write_case_head(c, sj, mask_pub, no_clin, latest); self.str(if full { &c.draft } else { "" }); self.write_case_tail(c, full, no_clin, mask_pub, role == Role::Executor, role == Role::System, latest);
    }
    pub fn make_case_split(c: &CaseState, sj: &[u8]) -> (Vec<u8>, Vec<u8>) { let (mut hp, mut tp) = (Self::with_capacity(sj.len() + 128), Self::with_capacity(512)); hp.write_case_head(c, Some(sj), false, false, None); tp.write_case_tail(c, true, false, false, false, false, None); (hp.buf, tp.buf) }
    pub fn edit_splice(pre: &[u8], draft: &str, post: &[u8]) -> Vec<u8> { let mut w = Self::with_capacity(pre.len() + draft.len() + post.len() + 16); w.raw_bytes(pre); w.str(draft); w.raw_bytes(post); w.buf }
}

fn sr(j: &Json, k: &str) -> Option<String> { j.jstr(k).map(str::to_owned) }
fn cr(j: &Json, k: &str) -> Option<Str> { sr(j, k).map(Cow::Owned) }
fn so(j: &Json, k: &str) -> Option<Option<String>> { match j.get(k) { None | Some(Json::Null) => Some(None), Some(Json::Str(s)) => Some(Some(s.clone())), _ => None } }
fn oo<T>(j: &Json, k: &str, f: impl FnOnce(&Json) -> Option<T>) -> Option<Option<T>> { match j.get(k) { None | Some(Json::Null) => Some(None), Some(x) => f(x).map(Some) } }
fn opt_stamp(j: &Json, k: &str) -> Option<Option<Stamp>> { so(j, k).map(|o| o.map(|s| Stamp::from_str(&s))) }
pub fn decode_actor(j: &Json) -> Option<ActorRef> {
    let (r, u, n, sid) = (j.jstr("role")?, j.jstr("username")?, j.jstr("name")?, so(j, "staffId")?);
    if let Some(role) = Role::parse(r).filter(|role| role.username() == u && role.display_name() == n && role.staff_id() == sid.as_deref()) { return Some(role.actor_ref()); }
    Some(ActorRef::Owned(Box::new(ActorInfo { role: Cow::Owned(r.to_owned()), username: Cow::Owned(u.to_owned()), name: Cow::Owned(n.to_owned()), staff_id: sid.map(Cow::Owned) })))
}
pub fn decode_source(j: &Json) -> Option<SourceRecord> {
    let fields = match j.get("fields") { None | Some(Json::Null) => None, Some(Json::Arr(a)) => Some(a.iter().map(|x| Some(SourceField { label: cr(x, "label")?, text: cr(x, "text")? })).collect::<Option<Vec<_>>>()?), _ => return None };
    let roster = oo(j, "roster", |r| Some(RosterInfo { demographics: cr(r, "demographics")?, department: cr(r, "department")?, stay: cr(r, "stay")?, focus: cr(r, "focus")? }))?;
    let vitals = match j.get("vitals") { None | Some(Json::Null) => None, Some(Json::Arr(a)) => Some(a.iter().map(|x| Some(VitalItem { label: cr(x, "label")?, unit: so(x, "unit")?.map(Cow::Owned), value: cr(x, "value")? })).collect::<Option<Vec<_>>>()?), _ => return None };
    Some(SourceRecord { case_id: cr(j, "caseId")?, id: cr(j, "id")?, version: cr(j, "version")?, time: cr(j, "time")?, title: cr(j, "title")?, text: cr(j, "text")?, fields, roster, vitals })
}
pub fn decode_task(j: &Json) -> Option<TaskItem> { Some(TaskItem { id: cr(j, "id")?, title: cr(j, "title")?, owner: cr(j, "owner")?, done: j.get("done")?.as_bool()?, result: sr(j, "result")?, at: sr(j, "at")?, completed_by: oo(j, "completedBy", decode_actor)? }) }
fn decode_q(j: &Json) -> Option<QuestionItem> { Some(QuestionItem { id: sr(j, "id")?, text: sr(j, "text")?, answer: sr(j, "answer")?, version: j.ji64("version").filter(|&v| v >= 0)? as usize, asked_by: oo(j, "askedBy", decode_actor)?, answered_by: oo(j, "answeredBy", decode_actor)? }) }
fn decode_gen(j: &Json) -> Option<Arc<GenerationInfo>> { Some(Arc::new(GenerationInfo { engine: cr(j, "engine")?, at: so(j, "at")?, reason: so(j, "reason")?, execution_id: so(j, "executionId")? })) }

impl CaseState {
    pub fn from_json(j: &Json) -> Option<Self> {
        let (phase, sources, checks) = (Phase::parse(j.jstr("phase")?)?, j.get("sources")?.as_arr()?.iter().map(decode_source).collect::<Option<_>>()?, j.get("checks")?.as_arr()?.iter().map(|c| ReviewKey::parse(c.as_str()?)).collect::<Option<_>>()?);
        let mut versions = Vec::new();
        for v in j.get("versions")?.as_arr()? {
            let qs = match v.get("questions") { None | Some(Json::Null) => Vec::new(), Some(Json::Arr(a)) => a.iter().map(decode_q).collect::<Option<_>>()?, _ => return None };
            let timing = oo(v, "timing", |tm| Some(TimerTiming { started_at: tm.ji64("startedAt")?, ended_at: tm.ji64("endedAt")?, active_ms: tm.ji64("activeMs")?, elapsed_ms: tm.ji64("elapsedMs")? }))?;
            versions.push(VersionSnapshot { number: v.ji64("number").filter(|&n| n >= 0)? as usize, at: Stamp::from_str(v.jstr("at")?), text: sr(v, "text")?, role: cr(v, "role")?, references: v.get("references")?.as_arr()?.iter().map(|x| x.as_str().map(|s| Cow::Owned(s.to_owned()))).collect::<Option<_>>()?, sources: v.get("sources")?.as_arr()?.iter().map(decode_source).collect::<Option<_>>()?, questions: qs, cutoff: cr(v, "cutoff")?, manual: v.get("manual")?.as_bool()?, approved_by: oo(v, "approvedBy", decode_actor)?, accepted_by: oo(v, "acceptedBy", decode_actor)?, accepted_at: opt_stamp(v, "acceptedAt")?, generation: oo(v, "generation", decode_gen)?, timing });
        }
        let evs = j.get("events")?.as_arr()?; let mut events = if evs.len() > 1 { EventList::Many(Vec::with_capacity(evs.len())) } else { EventList::Empty };
        for e in evs { events.push(AuditEvent { at: Stamp::from_str(e.jstr("at")?), role: cr(e, "role")?, label: cr(e, "label")?, detail: cr(e, "detail")?, actor: oo(e, "actor", decode_actor)? }); }
        let ht = oo(j, "handoffTimer", |t| Some(HandoffTimerState { started_at: t.ji64("startedAt")?, segment_at: match t.get("segmentAt") { None | Some(Json::Null) => None, Some(x) => Some(x.as_i64()?) }, active_ms: t.ji64("activeMs")? }))?;
        let ig = oo(j, "initialGeneratedDraft", |ig| Some(Arc::new(InitialGeneratedDraft { text: sr(ig, "text")?, cutoff: sr(ig, "cutoff")?, engine: cr(ig, "engine")?, at: so(ig, "at")?, reason: so(ig, "reason")?, execution_id: so(ig, "executionId")? })))?;
        let details=if let Some(meta)=j.get("details"){
            let mut w=JsonWriter::with_capacity(1024);
            w.write_value(meta);
            serde_json::from_slice(&w.buf).ok()?
        } else {crate::clinical::Details::default()};
        Some(CaseState { details, phase, resolved: j.get("resolved")?.as_bool()?, updated: j.get("updated")?.as_bool()?, manual: j.get("manual")?.as_bool()?, read: j.get("read")?.as_bool()?, sources: Cow::Owned(sources), cutoff: cr(j, "cutoff")?, draft: sr(j, "draft")?, checks, versions, questions: j.get("questions")?.as_arr()?.iter().map(decode_q).collect::<Option<_>>()?, events, tasks: Cow::Owned(j.get("tasks")?.as_arr()?.iter().map(decode_task).collect::<Option<_>>()?), reset_epoch: so(j, "resetEpoch")?, timer_reset_epoch: so(j, "timerResetEpoch")?, accepted_at: opt_stamp(j, "acceptedAt")?, profile_supplement: j.get("profileSupplement").and_then(Json::as_bool), handoff_timer: ht, generation: oo(j, "generation", decode_gen)?, initial_generated_draft: ig, last_edited_by: oo(j, "lastEditedBy", decode_actor)?, last_reviewed_by: oo(j, "lastReviewedBy", decode_actor)?, accepted_by: oo(j, "acceptedBy", decode_actor)? })
    }
}
impl StoreDoc {
    pub fn from_json(j: &Json) -> Option<Self> {
        let (format, pristine, co, ro) = (j.ji64("format")?, j.get("pristine")?.as_bool()?, j.get("cases")?.as_obj()?, j.get("revisions")?.as_obj()?);
        if co.len() != ro.len() { return None; }
        let (mut cases, mut revisions): ([Option<CaseState>; 13], [Option<i64>; 13]) = (std::array::from_fn(|_| None), [None; 13]);
        for (k, v) in co { cases[CaseId::parse(k)?.idx()] = Some(CaseState::from_json(v)?); }
        for (k, v) in ro { revisions[CaseId::parse(k)?.idx()] = Some(v.as_i64()?); }
        Some(StoreDoc { format, pristine, cases, revisions })
    }
}
