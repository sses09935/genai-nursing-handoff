use crate::{database, generation};
#[path = "intake/routes.rs"]
mod intake_routes;
#[path = "audio/routes.rs"]
mod audio_routes;
#[path = "golden/http.rs"]
mod golden_routes;
#[path = "office/routes.rs"]
mod office_routes;
pub(crate) use golden_routes::report as teaching_report;
pub use office_routes::Online;
use crate::office::{audit::{self, Event}, config::Config};
use crate::{eval::EvaluationStore, isbar, json::{decode_raw_str, parse_action_fast, raw_str_eq, Json, JsonWriter}, render, workflow::{ActionPayload, Workflow}, AppError, AuditEvent, CaseFixture, CaseId, CaseState, GenerationInfo, ISO8601, InitialGeneratedDraft, Phase, Portal, ReviewKey, Role, ScenarioKind, StoreDoc, Str, TimerLogic};
use std::{borrow::Cow::{self, Borrowed as B, Owned as O}, collections::{HashMap, HashSet}, fs::OpenOptions, io::{Read, Write}, net::{SocketAddr, TcpStream}, path::{Path, PathBuf}, sync::{atomic::{AtomicBool, AtomicU64, Ordering}, Arc, Mutex, MutexGuard}, time::Duration};

#[derive(Clone, Debug, PartialEq, Eq)] pub struct DraftResult { pub draft: String, pub engine: String, pub reason: Option<String>, pub execution_id: Option<String> }
pub trait HttpStreamReader: Send { fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, AppError>; fn cancel(&mut self); fn release(&mut self); }
pub struct HttpStreamResponse { pub status: u16, pub content_length: Option<usize>, pub body: Box<dyn HttpStreamReader> }
pub type OutboundTransport = Arc<dyn Fn(&str, &str, &[(&str, &str)], Option<&[u8]>, f64) -> Result<HttpStreamResponse, AppError> + Send + Sync>;
pub type DraftGenerator = Arc<dyn Fn(&CaseFixture, &CaseState, &AbortToken) -> DraftResult + Send + Sync>;
static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[inline] fn err(st: u16, c: &'static str, m: impl Into<Str>) -> AppError { AppError::new(st, c, m) }
#[inline] fn bad(m: &'static str) -> AppError { err(400, "BAD_INPUT", m) }
#[inline] fn stale(m: &'static str) -> AppError { err(409, "STALE_REVISION", m) }
fn forbid(m: &'static str) -> AppError { audit::refused(); err(403, "FORBIDDEN", m) }
#[inline] fn not_found(m: &'static str) -> AppError { err(404, "NOT_FOUND", m) }
const BAD_TXT: &str = "文字欄位缺漏或過長。";
const FORBID_ACT: &str = "這個角色沒有執行此操作的權限。";
const STALE_ACT: &str = "這筆案例已由其他操作更新，請重新載入後再試。";
const EXTRA_ERR: &str = "操作資料含多餘欄位。";
const N8N_BAD: &str = "n8n 回傳的稿件或來源不符";
const EXP_LBL: &str = "登入逾期，暫停計時"; const RESTART_LBL: &str = "重新啟動時暫停計時";
const CHG_MSG: &str = "登入角色已變更，請重新載入。";
const BAD_LOG: &str = "角色、帳號或密碼不正確。";
const OK_UPD: &str = "已更新交班狀態。";
const ADM_EVAL: Option<&str> = Some("只有教學管理者可儲存評估紀錄。");
const ADM_RST: Option<&str> = Some("只有教學管理者可清除紀錄。");
const ADM_IMP: Option<&str> = Some("只有病房管理員可匯入舊版進度。");

pub struct RuntimeIO;
impl RuntimeIO {
    pub fn port(env_name: &str, fallback: u16) -> Result<u16, AppError> {
        let Ok(raw) = std::env::var(env_name) else { return Ok(fallback) };
        if raw.is_empty() { return Ok(fallback); }
        raw.parse::<u16>().ok().filter(|&n| n >= 1).ok_or_else(|| err(500, "BAD_PORT", format!("{} 必須是 1 至 65535 的整數。", env_name)))
    }
    pub fn atomic_write(path: &Path, data: &[u8]) -> Result<(), AppError> {
        let tmp = path.with_file_name(format!("{}.{}.{}.tmp", path.file_name().and_then(|n| n.to_str()).unwrap_or("store"), std::process::id(), TMP_SEQ.fetch_add(1, Ordering::Relaxed)));
        let ioe = |e: std::io::Error| { let _ = std::fs::remove_file(&tmp); err(500, "IO_ERROR", format!("寫入檔案失敗：{}", e)) };
        let mut opts=OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)] {use std::os::unix::fs::OpenOptionsExt; opts.mode(0o600);}
        let mut f=opts.open(&tmp).map_err(ioe)?;
        f.write_all(data).map_err(ioe)?; drop(f); std::fs::rename(&tmp, path).map_err(ioe)
    }
    pub fn read_local_json(mut response: HttpStreamResponse, max_bytes: usize) -> Result<Json, AppError> {
        struct Rg(Box<dyn HttpStreamReader>); impl Drop for Rg { fn drop(&mut self) { self.0.release(); } }
        let mut g = Rg(std::mem::replace(&mut response.body, Box::new(EmptyReader)));
        if !(200..=299).contains(&response.status) { g.0.cancel(); return Err(err(502, "LOCAL_RESPONSE", "local response")); }
        if response.content_length.is_some_and(|cl| cl > max_bytes) { g.0.cancel(); return Err(err(413, "LOCAL_SIZE", "size")); }
        let mut acc = Vec::new();
        while let Some(ch) = g.0.next_chunk().inspect_err(|_| g.0.cancel())? { if acc.len() + ch.len() > max_bytes { g.0.cancel(); return Err(err(413, "LOCAL_SIZE", "size")); } acc.extend_from_slice(&ch); }
        Json::parse(&acc).inspect_err(|_| g.0.cancel())
    }
    pub fn default_transport() -> OutboundTransport {
        Arc::new(|url, method, headers, body, timeout_sec| {
            let e502 = |c: &'static str, m: String| err(502, c, m);
            let rest = url.strip_prefix("http://").ok_or_else(|| e502("BAD_URL", "unsupported scheme".into()))?;
            let (hp, path) = rest.find('/').map_or((rest, "/"), |i| (&rest[..i], &rest[i..])); let (host, ps) = hp.split_once(':').unwrap_or((hp, "80"));
            let ip: std::net::IpAddr = if host == "localhost" { "127.0.0.1".parse().unwrap() } else { host.parse().map_err(|_| e502("BAD_URL", "bad host".into()))? };
            let dur = Duration::from_secs_f64(timeout_sec.max(0.1)); let mut st = TcpStream::connect_timeout(&SocketAddr::new(ip, ps.parse().map_err(|_| e502("BAD_URL", "bad port".into()))?), dur).map_err(|e| e502("CONNECT", e.to_string()))?;
            let _ = (st.set_read_timeout(Some(dur)), st.set_write_timeout(Some(dur)));
            let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {hp}\r\nConnection: close\r\n"); for (k, v) in headers { req.push_str(&format!("{k}: {v}\r\n")); } if let Some(b) = body { req.push_str(&format!("Content-Length: {}\r\n", b.len())); } req.push_str("\r\n");
            st.write_all(req.as_bytes()).map_err(|e| e502("WRITE", e.to_string()))?; if let Some(b) = body { st.write_all(b).map_err(|e| e502("WRITE", e.to_string()))?; }
            let (mut buf, mut tmp) = (Vec::with_capacity(4096), [0u8; 4096]);
            let hdr_end = loop { if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break p; } if buf.len() > 32768 { return Err(e502("HDR_SIZE", "header too large".into())); } let n = st.read(&mut tmp).map_err(|e| e502("READ", e.to_string()))?; if n == 0 { return Err(e502("EOF", "unexpected EOF".into())); } buf.extend_from_slice(&tmp[..n]); };
            let mut lines = std::str::from_utf8(&buf[..hdr_end]).map_err(|_| e502("HDR_UTF8", "invalid headers".into()))?.split("\r\n");
            let status = lines.next().unwrap_or("").split_whitespace().nth(1).and_then(|s| s.parse().ok()).ok_or_else(|| e502("BAD_STATUS", "invalid HTTP status".into()))?;
            let (mut cl, mut chunked) = (None, false);
            for (k, v) in lines.filter_map(|l| l.split_once(':')) { let (kl, vv) = (k.trim(), v.trim()); if kl.eq_ignore_ascii_case("content-length") { cl = vv.parse().ok(); } else if kl.eq_ignore_ascii_case("transfer-encoding") && vv.to_ascii_lowercase().contains("chunked") { chunked = true; } }
            Ok(HttpStreamResponse { status, content_length: cl, body: Box::new(TcpBodyReader { stream: st, leftover: buf[hdr_end + 4..].to_vec(), chunked, cancelled: false, eof: false }) })
        })
    }
    pub fn scan_section_refs(raw: &str, allowed: &HashSet<String>, case_id: &str) -> bool {
        let (mut refs, mut out, mut cur, mut sc) = (Vec::new(), String::with_capacity(raw.len()), 0, 0);
        while let Some(or) = raw[sc..].find('［') {
            let (open, ao) = (sc + or, sc + or + '［'.len_utf8()); let Some(cr) = raw[ao..].find('］') else { break };
            if !raw[ao..ao + cr].contains('［') { out.push_str(&raw[cur..open]); let end = ao + cr + '］'.len_utf8(); refs.push(&raw[open..end]); cur = end; sc = end; } else { sc = ao; }
        }
        out.push_str(&raw[cur..]); if refs.is_empty() || refs.iter().any(|r| !allowed.contains(*r)) { return false; }
        let b = out.as_bytes();
        !(0..b.len().saturating_sub(6)).any(|i| (b[i..].starts_with(b"DEMO-") || b[i..].starts_with(b"EVAL-")) && b[i + 5].is_ascii_digit() && b[i + 6].is_ascii_digit() && ((i + 9 < b.len() && b[i + 7] == b'-' && b[i + 8].is_ascii_uppercase() && b[i + 9].is_ascii_digit()) || &b[i..i + 7] != case_id.as_bytes()))
    }
    /// Legacy message parser retained for the original offline regression fixtures.
    /// The v4 station does not expose a webhook, status or workflow-file route.
    pub fn generate_draft(fx: &CaseFixture, item: &CaseState, webhook_url: &str, transport: &OutboundTransport) -> DraftResult {
        let fb = |r: String| DraftResult { draft: String::new(), engine: "n8n-fallback".into(), reason: Some(r), execution_id: None };
        let env = match Workflow::drafting_input(fx.id, item) { Ok(v) => v, Err(e) => return fb(e.message.into_owned()) };
        let mut ew = JsonWriter::with_capacity(2048); ew.obj(|w| { w.kv_int("schemaVersion", env.schema_version, true); w.kv_str("caseId", &env.case_id, false); w.kv_str("shift", &env.shift, false); w.kv_str("cutoff", &env.cutoff, false); w.key("sources", false); w.array(&env.sources, |aw, s| aw.write_source(s)); });
        let resp = match transport(webhook_url, "POST", &[("Content-Type", "application/json")], Some(&ew.buf), 60.0) { Ok(r) => r, Err(e) => return fb(if e.message.contains("timed out") || e.message.contains("WouldBlock") { "n8n 等候超過 60 秒" } else { "無法連線至本機 n8n" }.into()) };
        let ok = (200..=299).contains(&resp.status);
        let Ok(out) = Self::read_local_json(resp, 512 * 1024) else { return fb(if ok { N8N_BAD } else { "n8n 工作流程尚未完成" }.into()); };
        let parse_out = || -> Option<(String, String)> {
            if out.ji64("schemaVersion") != Some(1) || out.jstr("caseId") != Some(fx.id.as_str()) || out.jstr("cutoff") != Some(item.cutoff.as_ref()) || out.jstr("method") != Some("template") { return None; }
            let (sec, allowed, mut vals) = (out.get("sections")?, item.sources.iter().map(|s| format!("［{}・{}］", s.id, s.version)).collect::<HashSet<_>>(), Vec::with_capacity(5));
            for k in ["I", "S", "B", "A", "R"] { let raw = sec.jstr(k)?; let t = raw.trim(); if t.is_empty() || raw.chars().count() > 12000 || !Self::scan_section_refs(raw, &allowed, fx.id.as_str()) { return None; } vals.push(t.to_owned()); }
            let eid = out.jstr("executionId")?.to_owned(); (!eid.is_empty() && eid.len() <= 30 && eid.bytes().all(|b| b.is_ascii_digit())).then(|| (isbar::serialize_owned(&vals), eid))
        };
        match parse_out() { Some((draft, eid)) => DraftResult { draft, engine: "n8n-template".into(), reason: None, execution_id: Some(eid) }, None => fb(N8N_BAD.into()) }
    }
}

struct EmptyReader; impl HttpStreamReader for EmptyReader { fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, AppError> { Ok(None) } fn cancel(&mut self) {} fn release(&mut self) {} }
struct TcpBodyReader { stream: TcpStream, leftover: Vec<u8>, chunked: bool, cancelled: bool, eof: bool }
impl HttpStreamReader for TcpBodyReader {
    fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, AppError> {
        if self.cancelled || self.eof { return Ok(None); }
        let pull = |s: &mut TcpStream, b: &mut Vec<u8>| -> Result<usize, AppError> { let mut t = [0u8; 16384]; let n = s.read(&mut t).map_err(|e| err(502, "READ", e.to_string()))?; if n > 0 { b.extend_from_slice(&t[..n]); } Ok(n) };
        if !self.chunked { if !self.leftover.is_empty() || pull(&mut self.stream, &mut self.leftover)? > 0 { return Ok(Some(std::mem::take(&mut self.leftover))); } self.eof = true; return Ok(None); }
        loop {
            if let Some(p) = self.leftover.windows(2).position(|w| w == b"\r\n") {
                let sz = usize::from_str_radix(std::str::from_utf8(&self.leftover[..p]).unwrap_or("").split(';').next().unwrap_or("").trim(), 16).map_err(|_| err(502, "CHUNK", "bad chunk size"))?;
                if sz == 0 { self.eof = true; return Ok(None); } if self.leftover.len() >= p + 4 + sz { let ch = self.leftover[p + 2..p + 2 + sz].to_vec(); self.leftover.drain(..p + 4 + sz); return Ok(Some(ch)); }
            }
            if pull(&mut self.stream, &mut self.leftover)? == 0 { self.eof = true; return Ok(None); }
        }
    }
    fn cancel(&mut self) { self.cancelled = true; } fn release(&mut self) {}
}
pub struct AbortToken { aborted: AtomicBool, handlers: Mutex<Vec<Box<dyn FnOnce() + Send>>> }
impl AbortToken {
    pub fn new() -> Arc<Self> { Arc::new(Self { aborted: AtomicBool::new(false), handlers: Mutex::new(Vec::new()) }) }
    pub fn is_aborted(&self) -> bool { self.aborted.load(Ordering::Acquire) }
    pub fn on_abort(&self, h: Box<dyn FnOnce() + Send>) { let mut g = self.handlers.lock().unwrap(); if self.aborted.load(Ordering::Acquire) { drop(g); h(); } else { g.push(h); } }
    pub fn abort(&self) { if !self.aborted.swap(true, Ordering::AcqRel) { for h in std::mem::take(&mut *self.handlers.lock().unwrap()) { h(); } } }
}

#[derive(Clone, Debug)] pub struct HttpRequest<'a> { pub method: &'a str, pub url: &'a str, pub host: &'a str, pub origin: &'a str, pub cookie: &'a str, pub content_type: &'a str, pub content_length: Option<usize>, pub if_none_match: &'a str, pub x_handoff_role: &'a str, pub body: &'a [u8] }
impl<'a> HttpRequest<'a> { pub fn new(method: &'a str, url: &'a str, host: &'a str) -> Self { Self { method, url, host, origin: "", cookie: "", content_type: "", content_length: None, if_none_match: "", x_handoff_role: "", body: &[] } } }
#[derive(Clone, Debug)] pub struct CachedResponse { pub etag: String, pub headers200: Vec<(&'static str, Str)>, pub headers304: Vec<(&'static str, Str)>, pub body: Vec<u8>, pub http200: Vec<u8>, pub http304: Vec<u8> }
#[derive(Clone, Debug)] pub enum HttpResponse { Cached { status: u16, cached: Arc<CachedResponse>, head_only: bool }, Dynamic { status: u16, headers: Vec<(&'static str, Str)>, body: Vec<u8>, is_sse: bool, sse_token: Option<String> } }
impl HttpResponse {
    pub fn status(&self) -> u16 { match self { Self::Cached { status, .. } | Self::Dynamic { status, .. } => *status } }
    pub fn body(&self) -> &[u8] { match self { Self::Cached { status: 304, .. } | Self::Cached { head_only: true, .. } => &[], Self::Cached { cached, .. } => &cached.body, Self::Dynamic { body, .. } => body } }
    pub fn header(&self, name: &str) -> Option<&str> { let hs = match self { Self::Cached { status: 304, cached, .. } => &cached.headers304, Self::Cached { cached, .. } => &cached.headers200, Self::Dynamic { headers, .. } => headers }; hs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_ref()) }
}

#[derive(Clone)] struct SessionEntry { user: Role, portal: Portal, until_ms: i64, started_ms: i64, last_ms: i64, id: String }
#[derive(Clone)] struct CookieCache { raw: String, tok: String, role: Role }

struct EngineState { stored:Option<Vec<u8>>, timer_owner:Option<String>, timer_left:Option<(i64,&'static str)>,pristine: bool, format: i64, cases: [CaseState; 13], revisions: [i64; 13], case_json: [Vec<u8>; 13], sources_json: [Vec<u8>; 13], incoming_case_json: [Option<Vec<u8>>; 13], state_version: usize, durable: Option<(bool,[CaseState;13],[i64;13])>, initialized: bool, stopped: bool, sessions: HashMap<String, SessionEntry>, generating: HashMap<CaseId, Arc<AbortToken>>, state_cache: [Option<Arc<CachedResponse>>; 5], static_cache: HashMap<String, Arc<CachedResponse>>, eval_list_cache: Option<Arc<CachedResponse>>, noop_cache: [[Option<(i64, Role, Arc<CachedResponse>)>; 2]; 13], last_front_ck: Option<CookieCache>, last_back_ck: Option<CookieCache>, acting: String, config: Config, viewed: HashMap<(String, CaseId), i64>, unhealthy: usize }
pub enum SyncDispatch { Done(HttpResponse), AsyncGen { fx: &'static CaseFixture, draft_base: CaseState, tok: Arc<AbortToken>, user: Role, rev: i64 } }
enum ActionIn<'a> { Json(&'a Json), Pay(ActionPayload) }

const MAX_AGE_MS: i64 = 8 * 3600 * 1000;
const CT_JSON: &str = "application/json; charset=utf-8";
const SEC_HEADERS: [(&str, &str); 3] = [("X-Content-Type-Options", "nosniff"), ("Referrer-Policy", "same-origin"), ("Content-Security-Policy", "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'")];

pub struct ServerEngine { started_ms: i64, pub site_dir: PathBuf, pub data_dir: PathBuf, pub store_path: PathBuf, pub port: u16, pub boot_id: String, h1: String, h2: String, o1: String, o2: String, dgen: DraftGenerator, evals: Mutex<EvaluationStore>, st: Arc<Mutex<EngineState>>, ev_cb: Mutex<Option<Arc<dyn Fn(usize) + Send + Sync>>>, cl_cb: Mutex<Option<Arc<dyn Fn(&str) + Send + Sync>>> }

fn sec_vec(ct: Option<&'static str>, cc: &'static str, extra: Vec<(&'static str, Str)>) -> Vec<(&'static str, Str)> {
    let mut hs: Vec<(&'static str, Str)> = SEC_HEADERS.iter().map(|&(k, v)| (k, B(v))).collect();
    if let Some(c) = ct { hs.push(("Content-Type", B(c))); } hs.push(("Cache-Control", B(cc))); hs.extend(extra); hs
}
fn http_bytes(st: u16, hs: &[(&'static str, Str)], close: bool, body: &[u8]) -> Vec<u8> {
    let txt = match st { 200 => "OK", 303 => "See Other", 304 => "Not Modified", 308 => "Permanent Redirect", 400 => "Bad Request", 401 => "Unauthorized", 403 => "Forbidden", 404 => "Not Found", 405 => "Method Not Allowed", 409 => "Conflict", 413 => "Payload Too Large", 415 => "Unsupported Media Type", 422 => "Unprocessable Entity", 431 => "Request Header Fields Too Large", 503 => "Service Unavailable", _ => "Error" };
    let (mut h, mut out) = (format!("HTTP/1.1 {} {}\r\n", st, txt), Vec::with_capacity(256 + body.len()));
    for (k, v) in hs { h.push_str(k); h.push_str(": "); h.push_str(v); h.push_str("\r\n"); } if close { h.push_str("Connection: close\r\n"); } h.push_str("\r\n");
    out.extend_from_slice(h.as_bytes()); out.extend_from_slice(body); out
}
fn usize_cow(mut x: usize) -> Str { let (mut t, mut i) = ([0u8; 24], 24); loop { i -= 1; t[i] = b'0' + (x % 10) as u8; x /= 10; if x == 0 { break; } } O(String::from_utf8(t[i..].to_vec()).unwrap()) }

impl ServerEngine {
    pub fn new(site_dir: impl Into<PathBuf>, data_dir: impl Into<PathBuf>, port: u16, _readiness_url: Option<String>, draft_generator: Option<DraftGenerator>, _outbound_transport: Option<OutboundTransport>) -> Self {
        let (site_dir, data_dir) = (site_dir.into(), data_dir.into()); let store_path = data_dir.join("交班進度.json");
        let eval_fxs = Workflow::fixtures_init_or_get(&site_dir).cases.iter().filter(|f| f.id.is_eval()).cloned().collect();
        let dgen=draft_generator.unwrap_or_else(|| Arc::new(generation::template));
        let st = Arc::new(Mutex::new(EngineState {
            stored:None,timer_owner:None,timer_left:None,pristine: true, format: 2, cases: Workflow::initial_state(), revisions: [0; 13], case_json: [const { Vec::new() }; 13], sources_json: [const { Vec::new() }; 13],
            incoming_case_json: [const { None }; 13], state_version: 0, durable: None, initialized: false, stopped: false,
            sessions: HashMap::new(), generating: HashMap::new(), state_cache: [const { None }; 5], static_cache: HashMap::new(), eval_list_cache: None,
            noop_cache: [const { [None, None] }; 13], last_front_ck: None, last_back_ck: None,
            acting: String::new(), config: Config::default(), viewed: HashMap::new(), unhealthy: 0,
        }));
        Self { started_ms: ISO8601::now_ms(), evals: Mutex::new(EvaluationStore::new(&data_dir, eval_fxs)), site_dir, data_dir, store_path, port, boot_id: Self::rand_hex(16), h1: format!("127.0.0.1:{}", port), h2: format!("localhost:{}", port), o1: format!("http://127.0.0.1:{}", port), o2: format!("http://localhost:{}", port), dgen, st, ev_cb: Mutex::new(None), cl_cb: Mutex::new(None) }
    }
    #[inline] fn lock(&self) -> MutexGuard<'_, EngineState> { self.st.lock().unwrap() }
    pub fn set_callbacks(&self, on_event: Arc<dyn Fn(usize) + Send + Sync>, on_session_close: Arc<dyn Fn(&str) + Send + Sync>) { *self.ev_cb.lock().unwrap() = Some(on_event); *self.cl_cb.lock().unwrap() = Some(on_session_close); }
    fn emit_ev(&self, ver: usize) { if let Some(cb) = self.ev_cb.lock().unwrap().as_ref().cloned() { cb(ver); } }
    fn emit_cl(&self, toks: &[String]) { if !toks.is_empty() { if let Some(cb) = self.cl_cb.lock().unwrap().as_ref().cloned() { for t in toks { cb(t); } } } }
    fn finish_mut(&self, aborted: Vec<Arc<AbortToken>>, ver: usize) { for t in aborted { t.abort(); } self.emit_ev(ver); }
    pub fn get_state_version(&self) -> usize { self.lock().state_version }
    pub fn get_cases_snapshot(&self) -> (bool, [CaseState; 13], [i64; 13]) { let s = self.lock(); (s.pristine, s.cases.clone(), s.revisions) }
    pub fn view(item: &CaseState, role: Role, sources_json: Option<&[u8]>) -> Vec<u8> { let mut w = JsonWriter::with_capacity(2048); w.write_case(item, role, sources_json); w.buf }
    fn enc_src(sources: &[crate::SourceRecord]) -> Vec<u8> { let mut w = JsonWriter::with_capacity(2048); w.array(sources, |aw, s| aw.write_source(s)); w.buf }
    fn rand_hex(nb: usize) -> String {
        let mut buf = vec![0u8; nb];
        getrandom::fill(&mut buf).expect("operating system random source unavailable");
        const H: &[u8; 16] = b"0123456789abcdef"; let mut s = String::with_capacity(nb * 2); for b in buf { s.push(H[(b >> 4) as usize] as char); s.push(H[(b & 0xF) as usize] as char); } s
    }
    pub fn init_store(&self) -> Result<(), AppError> {
        const INV: &str = "本機進度檔格式、案例或修訂號不完整。已保留原檔，請檢查資料或從備份復原。";
        std::fs::create_dir_all(&self.data_dir).map_err(|e| err(500, "IO_ERROR", format!("無法建立資料目錄：{}", e)))?;
        #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(&self.data_dir, std::fs::Permissions::from_mode(0o700)); }
        database::setup(&self.data_dir)?;
        self.evals.lock().unwrap().ensure_loaded()?;
        let persisted=database::snapshot(&self.data_dir,"station")?;
        let importing=persisted.is_none();
        if importing && !self.store_path.exists() { let ic = Workflow::initial_state(); let ver = { let mut s = self.lock(); s.cases = ic; s.initialized = true; self.commit(&mut s, &CaseId::ALL)? }; self.emit_ev(ver); return self.open_office(); }
        let inv = || err(500, "INVALID_STORE", INV);
        let raw = match persisted {
            Some(bytes)=>bytes,
            None=>std::fs::read(&self.store_path).map_err(|e|err(500,"IO_ERROR",format!("無法讀取舊版進度檔：{e}")))?,
        };
        let doc = StoreDoc::from_json(&Json::parse(&raw).map_err(|_| inv())?).ok_or_else(inv)?;
        if ![1, 2].contains(&doc.format) || CaseId::DEMO.iter().any(|c| doc.cases[c.idx()].is_none()) { return Err(inv()); }
        let (mut lc, mut lr, mut miss_eval) = (Workflow::initial_state(), [0i64; 13], false);
        for cid in CaseId::ALL { match (&doc.cases[cid.idx()], doc.revisions[cid.idx()]) { (Some(item), Some(rev)) if rev >= 0 && Workflow::valid_stored_case(cid, item) => { lc[cid.idx()] = item.clone(); lr[cid.idx()] = rev; } (None, None) if cid.is_eval() => miss_eval = true, _ => return Err(inv()) } }
        if miss_eval && doc.format == 2 { return Err(inv()); } let v1_bak = doc.format == 1 || miss_eval;
        if v1_bak { let bak = self.data_dir.join("交班進度_新增評估案例前_v1.json"); if !bak.exists() { let _ = RuntimeIO::atomic_write(&bak, &raw); } }
        let ev = {
            let mut s = self.lock();
            s.stored=(!importing).then_some(raw); s.format=2; s.pristine=doc.pristine; s.cases=lc; s.revisions=lr; s.initialized=true;
            if v1_bak || importing {
                Some(self.commit(&mut s,&CaseId::ALL)?)
            } else {
                Self::refresh_cases(&mut s,&CaseId::ALL);
                s.durable=Some((s.pristine,s.cases.clone(),s.revisions));
                None
            }
        };
        if let Some(v)=ev {self.emit_ev(v);}
        self.open_office()?;
        if let Some(ver) = { let mut s = self.lock(); { let last = Self::last_record(&s.cases); self.pause_all(&mut s, None, RESTART_LBL, None, Some(last)) } } { self.emit_ev(ver); } Ok(())
    }
    /// 各床最後一筆紀錄或開始計時的時間，取最晚的一個。
    fn last_record(cases: &[CaseState; 13]) -> i64 {
        cases.iter().flat_map(|c| {
            let logged = c.events.last().and_then(|ev| ISO8601::parse_any_ms(ev.at.as_str()));
            logged.into_iter().chain(c.handoff_timer.and_then(|t| t.segment_at))
        }).max().unwrap_or_else(ISO8601::now_ms)
    }
    fn store_bytes(s: &EngineState) -> Vec<u8> {
        let mut w = JsonWriter::with_capacity(32768); w.raw("{\"format\":"); w.int(s.format); w.raw(",\"pristine\":"); w.bool_val(s.pristine);
        w.write_case_map(false, &CaseId::ALL, &s.revisions, |aw, c| aw.raw_bytes(&s.case_json[c.idx()])); w.byte(b'}'); w.buf
    }
    fn refresh_cases(s:&mut EngineState,changed:&[CaseId]){
        s.state_cache=[const {None};5];
        for &id in changed {
            let idx=id.idx();
            s.noop_cache[idx]=[None,None];
            s.incoming_case_json[idx]=None;
            s.sources_json[idx]=Self::enc_src(&s.cases[idx].sources);
            s.case_json[idx]=Self::view(&s.cases[idx],Role::Admin,Some(&s.sources_json[idx]));
        }
    }
    fn commit(&self,s:&mut EngineState,changed:&[CaseId])->Result<usize,AppError>{
        self.commit_change(s,changed,database::recovery::Change::Workflow)
    }
    fn commit_change(&self,s:&mut EngineState,changed:&[CaseId],action:database::recovery::Change<'_>)->Result<usize,AppError>{
        Self::refresh_cases(s,changed);
        let bytes=Self::store_bytes(s);
        if let Err(problem)=database::store_cases(&self.data_dir,&bytes,&s.cases,changed,s.durable.as_ref(),s.stored.as_deref(),action,&s.acting) {
            if let Some((pristine,cases,revisions))=s.durable.clone() {
                s.pristine=pristine; s.cases=cases; s.revisions=revisions;
                Self::refresh_cases(s,&CaseId::ALL);
            }
            return Err(problem);
        }
        s.stored=Some(bytes);
        s.durable=Some((s.pristine,s.cases.clone(),s.revisions));
        s.state_version=s.state_version.wrapping_add(1);
        Ok(s.state_version)
    }
    /// 改草稿和勾選很頻繁，同一次登入同一床十分鐘內只留第一筆紀錄。那一筆和修改一起存，紀錄寫不進去，修改也不生效。
    fn commit_edit(&self, s: &mut EngineState, changed: &[CaseId], id: CaseId, user: Role, now_ms: i64) -> Result<usize, AppError> {
        let key = (format!("{}/{}", s.acting, office_routes::EDITED), id);
        let due = s.viewed.get(&key).is_none_or(|at| now_ms - at >= office_routes::VIEW_GAP);
        if due {
            audit::propose(audit::Waiting { kind: "handoff", action: office_routes::EDITED, actor: Some(user), session: s.acting.clone(), target: id.as_str().into(), detail: String::new() });
        }
        let done = self.commit(s, changed);
        if due {
            audit::detach();
            if done.is_ok() { s.viewed.insert(key, now_ms); }
        }
        done
    }
    // Existing callers can still use the old barriers. SQLite commits are synchronous.
    pub fn flush_persistence(&self) {drop(self.lock());}
    pub fn flush_persistence_sync(&self) {self.flush_persistence();}
    pub fn stop(&self) {
        let (toks, ev): (Vec<Arc<AbortToken>>, _) = { let mut s = self.lock(); if s.stopped { return; } s.stopped = true; (s.generating.drain().map(|(_, v)| v).collect(), if s.initialized && self.settle_left(&mut s).is_ok() { self.pause_all(&mut s, None, "系統停止，暫停計時", None, None) } else { None }) };
        for t in toks { t.abort(); } if let Some(v) = ev { self.emit_ev(v); } self.note_stop(); self.flush_persistence();
    }
    fn expire_sessions(&self, s: &mut EngineState, now_ms: i64) -> (Vec<String>, Option<usize>) {
        let idle = s.config.idle_ms();
        let exp: Vec<String> = s.sessions.iter().filter(|(_, v)| v.over(now_ms, idle)).map(|(k, _)| k.clone()).collect();
        let mut lv = None; for tok in &exp { if let Some(v) = self.close_sess(s, tok, EXP_LBL) { lv = Some(v); } }
        // 登入已經結束，計時卻沒有存成功時，這裡再停一次。
        if let Some(gone) = s.timer_owner.clone().filter(|t| !s.sessions.contains_key(t)) { s.acting = office_routes::short_id(&gone); lv = self.stop_timers(s, EXP_LBL).or(lv); }
        (exp, lv)
    }
    pub fn cleanup_expired_sessions(&self, now_ms: i64) -> Vec<String> {
        let (closed, ev) = { let mut s = self.lock(); self.expire_sessions(&mut s, now_ms) };
        if let Some(v) = ev { self.emit_ev(v); } self.emit_cl(&closed); closed
    }
    fn pause_all(&self, s: &mut EngineState, except: Option<CaseId>, label: &'static str, actor: Option<Role>, until: Option<i64>) -> Option<usize> {
        self.pause_or(s, except, label, actor, until).map_err(|e| eprintln!("{}", e.message)).ok().flatten()
    }
    /// 停下所有計時並存檔。沒存成功時計時照舊，由呼叫的人決定怎麼辦。
    fn pause_or(&self, s: &mut EngineState, except: Option<CaseId>, label: &'static str, actor: Option<Role>, until: Option<i64>) -> Result<Option<usize>, AppError> {
        // `until` 是計時該停在什麼時候，重新啟動和補停時才給。停機和等待補停的時間都不算人工投入。
        let gap = until.is_some();
        let (mut ch, at, now_ms, act, rn) = (Vec::new(), ISO8601::now_stamp(), until.unwrap_or_else(ISO8601::now_ms), actor.map(Role::actor_ref), actor.map_or("教學系統", Role::display_name));
        for cid in CaseId::ALL {
            if Some(cid) == except || !TimerLogic::running(&s.cases[cid.idx()]) { continue; }
            if let Ok(mut p) = TimerLogic::control(&s.cases[cid.idx()], "pause", now_ms) { p.events.push(AuditEvent { at: at.clone(), role: B(rn), label: B(label), detail: B(match gap { true if label == RESTART_LBL => "計時停在關閉前最後一筆紀錄，之後的時間都沒有計入。計時曾中斷，採計前請核對。", true => "計時停在離開的時候，之後的時間都沒有計入。計時曾中斷，採計前請核對。", _ => "" }), actor: act.clone() }); p.details.timer_gap |= gap; s.cases[cid.idx()] = p; s.revisions[cid.idx()] += 1; s.pristine = false; if let Some(tok) = s.generating.remove(&cid) { tok.abort(); } ch.push(cid); }
        }
        // 停計時是順便做的，不能用掉這個請求自己要記的那一筆，例如「清除床位進度」。
        if ch.is_empty() { Ok(None) } else { audit::apart(|| self.commit(s, &ch)).map(Some) }
    }
    fn close_sess(&self, s: &mut EngineState, token: &str, label: &'static str) -> Option<usize> {
        if s.last_front_ck.as_ref().is_some_and(|c| c.tok == token) { s.last_front_ck = None; }
        if s.last_back_ck.as_ref().is_some_and(|c| c.tok == token) { s.last_back_ck = None; }
        let entry=s.sessions.remove(token)?;
        s.viewed.retain(|(id, _), _| !id.starts_with(&entry.id));
        s.acting = entry.id.clone();
        self.note_close(&entry, label);
        if entry.user==Role::Outgoing && s.timer_owner.as_deref()==Some(token) { self.stop_timers(s,label) } else {None}
    }
    /// 計時的人離開了，把計時停好。存不進去時記下離開的時間，下一次清理登入時停在那一刻。
    fn stop_timers(&self, s: &mut EngineState, label: &'static str) -> Option<usize> {
        // 補停時照第一次離開的時間和原因記，不能把管理者登出寫成逾時。
        let (left, label) = s.timer_left.map_or((None, label), |(at, first)| (Some(at), first));
        match self.pause_or(s, None, label, Some(Role::Outgoing), left) {
            Ok(ver) => { (s.timer_owner, s.timer_left) = (None, None); ver }
            Err(problem) => { s.timer_left.get_or_insert((ISO8601::now_ms(), label)); eprintln!("計時沒有停成功，會再試一次：{}", problem.message); None }
        }
    }
    /// 上一個人離開時計時沒停成功，先照那時的時間停好，再做別的。發布、清除或換床以後才停，等待的時間就算進去了。
    /// 再試一次還是存不進去時回報錯誤，會結算或換掉計時的動作都要先停下來。
    fn settle_left(&self, s: &mut EngineState) -> Result<(), AppError> {
        if s.timer_left.is_none() { return Ok(()); }
        let mine = s.acting.clone();
        if let Some(gone) = &s.timer_owner { s.acting = office_routes::short_id(gone); }
        self.stop_timers(s, EXP_LBL);
        s.acting = mine;
        if s.timer_left.is_some() { Err(err(503, "TIMER", "上一次離開時，交班計時沒有存成功。為了不多算工時，這個動作先停下來。請再按一次，一直出現時請告訴教學管理者。")) } else { Ok(()) }
    }
    fn state_data(&self, s: &EngineState, role: Role) -> Vec<u8> {
        let mut w = JsonWriter::with_capacity(16384); w.byte(b'{');
        w.write_case_map(true, &CaseId::ALL, &s.revisions, |aw, cid| if role==Role::Outgoing || (role==Role::Admin && s.cases[cid.idx()].details.intake.is_none()) { aw.raw_bytes(&s.case_json[cid.idx()]); } else { aw.raw_bytes(&Self::limited_view(&s.cases[cid.idx()], role)); });
        w.kv_bool("canImport", role == Role::Admin && s.pristine, false); w.byte(b'}'); w.buf
    }
    fn cached_resp(etag: &str, ct: &'static str, cc: &'static str, vary: Option<&'static str>, body: Vec<u8>) -> Arc<CachedResponse> {
        let mut ex = Vec::with_capacity(2); if !etag.is_empty() { ex.push(("ETag", O(etag.to_owned()))); } if let Some(v) = vary { ex.push(("Vary", B(v))); }
        let h304 = sec_vec(None, cc, ex); let mut h200 = h304.clone(); h200.push(("Content-Type", B(ct))); h200.push(("Content-Length", usize_cow(body.len())));
        let (http200, http304) = (http_bytes(200, &h200, false, &body), if etag.is_empty() { Vec::new() } else { http_bytes(304, &h304, false, &[]) });
        Arc::new(CachedResponse { etag: etag.to_owned(), headers200: h200, headers304: h304, http200, http304, body })
    }
    #[inline] fn etag_hit(hdr: &str, tag: &str) -> bool { !hdr.is_empty() && !tag.is_empty() && (hdr == tag || hdr == "*" || hdr.split(',').any(|p| { let t = p.trim().strip_prefix("W/").unwrap_or_else(|| p.trim()); t == "*" || t == tag })) }
    #[inline] fn tok<'a>(cookie: &'a str, p: Portal) -> Option<&'a str> { cookie.split(';').find_map(|part| part.trim().strip_prefix(if p == Portal::Front { "handoff_clinical=" } else { "handoff_management=" })) }
    fn session(&self, s: &mut EngineState, cookie: &str, portal: Portal, now_ms: i64) -> Option<Role> {
        if cookie.is_empty() { return None; }
        let idle = s.config.idle_ms();
        let slot = if portal == Portal::Front { &s.last_front_ck } else { &s.last_back_ck };
        let hit = slot.as_ref().filter(|c| c.raw == cookie).map(|c| (c.tok.clone(), c.role));
        let known = hit.is_some();
        let tok = match hit { Some((tok, _)) => tok, None => Self::tok(cookie, portal)?.to_owned() };
        let sess = s.sessions.get_mut(&tok).filter(|sess| sess.portal == portal)?;
        if sess.over(now_ms, idle) { let _ = self.close_sess(s, &tok, EXP_LBL); return None; }
        sess.last_ms = now_ms.max(sess.last_ms);
        let (role, id) = (sess.user, sess.id.clone());
        s.acting = id;
        if !known {
            let rec = CookieCache { raw: cookie.to_owned(), tok, role };
            if portal == Portal::Front { s.last_front_ck = Some(rec); } else { s.last_back_ck = Some(rec); }
        }
        Some(role)
    }
    fn req_user(&self, s: &mut EngineState, req: &HttpRequest<'_>, portal: Portal, admin_msg: Option<&'static str>, now_ms: i64) -> Result<Role, AppError> {
        let u = self.session(s, req.cookie, portal, now_ms).ok_or_else(|| err(401, "UNAUTHENTICATED", "請先登入系統。"))?;
        if !req.x_handoff_role.is_empty() && req.x_handoff_role != u.as_str() { return Err(err(409, "SESSION_CHANGED", CHG_MSG)); }
        if let Some(m) = admin_msg { if u != Role::Admin { return Err(forbid(m)); } } Ok(u)
    }
    #[inline] fn auth(&self, s: &mut EngineState, req: &HttpRequest<'_>, portal: Portal, am: Option<&'static str>) -> Result<Role, AppError> { self.req_user(s, req, portal, am, ISO8601::now_ms()) }
    #[inline] fn auth_l(&self, req: &HttpRequest<'_>, portal: Portal, am: Option<&'static str>) -> Result<Role, AppError> { self.auth(&mut *self.lock(), req, portal, am) }
    #[inline] fn done(r: HttpResponse) -> Result<SyncDispatch, AppError> { Ok(SyncDispatch::Done(r)) }
    #[inline] fn dyn_r(st: u16, ct: Option<&'static str>, cc: &'static str, body: Vec<u8>, extra: Vec<(&'static str, Str)>) -> HttpResponse { let mut hs = sec_vec(ct, cc, extra); hs.push(("Content-Length", usize_cow(body.len()))); HttpResponse::Dynamic { status: st, headers: hs, body, is_sse: false, sse_token: None } }
    #[inline] fn jresp(st: u16, body: Vec<u8>, ex: Vec<(&'static str, Str)>) -> HttpResponse { Self::dyn_r(st, Some(CT_JSON), "no-store", body, ex) }
    #[inline] fn j200(body: Vec<u8>) -> Result<SyncDispatch, AppError> { Self::done(Self::jresp(200, body, Vec::new())) }
    #[inline] fn hresp(st: u16, html: String) -> HttpResponse { Self::dyn_r(st, Some("text/html; charset=utf-8"), "private, no-store", html.into_bytes(), Vec::new()) }
    #[inline] fn redir(st: u16, loc: String, ex: Vec<(&'static str, Str)>) -> HttpResponse { let mut v = vec![("Location", O(loc))]; v.extend(ex); Self::dyn_r(st, None, "no-store", Vec::new(), v) }
    #[inline] fn redir_done(st: u16, loc: String, ex: Vec<(&'static str, Str)>) -> Result<SyncDispatch, AppError> { Self::done(Self::redir(st, loc, ex)) }
    #[inline] fn ct_eq(a: &str, b: &str) -> bool { a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0 }
    #[inline] fn is_mime(ct: &str, want: &str) -> bool { ct.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case(want) }
    #[inline] fn send_cached(req: &HttpRequest<'_>, cached: Arc<CachedResponse>) -> HttpResponse { if Self::etag_hit(req.if_none_match, &cached.etag) { HttpResponse::Cached { status: 304, cached, head_only: false } } else { HttpResponse::Cached { status: 200, cached, head_only: req.method == "HEAD" } } }
    fn error_json(e: &AppError) -> HttpResponse { let mut w = JsonWriter::with_capacity(128); w.obj(|ow| { ow.kv_str("error", &e.message, true); ow.kv_str("code", e.code, false); }); Self::jresp(e.status, w.buf, Vec::new()) }
    fn split_url(raw: &str) -> Option<(&str, &str)> {
        let b = raw.as_bytes(); if b.is_empty() || b[0] != b'/' { return None; }
        for (i, &c) in b.iter().enumerate() { if c == b'?' { return Some((&raw[..i], &raw[i..])); } if c == b'\\' || c == 0 || (c == b'.' && b.get(i + 1) == Some(&b'.')) || (c == b'%' && i + 2 < b.len() && b[i + 1] == b'2' && matches!(b[i + 2], b'e' | b'E' | b'f' | b'F')) { return None; } }
        Some((raw, ""))
    }
    pub fn handle_sync(&self, req: &HttpRequest<'_>) -> Option<HttpResponse> { match self.dispatch_sync(req) { SyncDispatch::Done(r) => Some(r), _ => None } }
    pub fn handle(&self, req: &HttpRequest<'_>) -> HttpResponse {
        match self.dispatch_sync(req) {
            SyncDispatch::Done(r) => r,
            SyncDispatch::AsyncGen { fx, draft_base, tok, user, rev } => match self.finish_async_gen(req, fx, draft_base, tok, user, rev) { Ok(j) => Self::jresp(200, j, Vec::new()), Err(e) => Self::error_json(&e) },
        }
    }
    fn finish_async_gen(&self, req: &HttpRequest<'_>, fx: &'static CaseFixture, mut next: CaseState, tok: Arc<AbortToken>, user: Role, rev: i64) -> Result<Vec<u8>, AppError> {
        let cid=fx.id;
        let mut run=next.details.round.clone();
        let start=std::time::Instant::now();
        let gen=if run.engine=="model" {
            generation::model(&self.site_dir,fx,&next,&tok,&mut run)
        } else { (self.dgen)(fx,&next,&tok) };
        // 另一床正在用模型。這一床什麼都還沒做，維持原狀，等一下可以再按一次。
        if gen.reason.as_deref().is_some_and(|why| why.contains("另一床正在起草")) {
            let mut s=self.lock(); if s.generating.get(&cid).is_some_and(|t| Arc::ptr_eq(t,&tok)) { s.generating.remove(&cid); }
            let other = if self.suspended("template") { "A 自行撰寫" } else { "C 固定範本" };
            return Err(err(409, "MODEL_BUSY", format!("本機模型正在處理另一份內容，一次只能做一份。這一床沒有改變，請等約一分鐘再按一次，或改選 {other}。")));
        }
        let draft=Workflow::identified(fx,&next.sources,&gen.draft);
        run.generation_ms=start.elapsed().as_millis() as u64;
        run.generated=ISO8601::now();
        run.status=if gen.reason.is_some() {"fallback"}else{"generated"}.into();
        run.initial=draft.clone();
        if run.raw.is_empty() {run.raw=draft.clone();}
        next.details.round=run;
        if next.details.round.unattended {
            if let Some(timer)=next.handoff_timer.as_mut(){
                if let Some(seg)=timer.segment_at{
                    let elapsed=(ISO8601::now_ms()-seg).max(0);
                    let wait=elapsed.min(next.details.round.generation_ms as i64);
                    timer.segment_at=Some(seg+wait);
                    next.details.round.wait_ms=wait;
                }
            }
        }
        database::review_start(&mut next);
        let (json, ev_ver) = {
            let mut s = self.lock(); if s.generating.get(&cid).is_some_and(|t| Arc::ptr_eq(t, &tok)) { s.generating.remove(&cid); }
            if s.stopped { return Err(err(503, "SHUTTING_DOWN", "系統正在關閉，請重新登入後再產生草稿。")); }
            if self.session(&mut s, req.cookie, Portal::Front, ISO8601::now_ms()) != Some(user) { return Err(err(401, "UNAUTHENTICATED", "這次登入已結束，請重新登入。")); }
            if s.revisions[cid.idx()] != rev { return Err(stale("這筆案例已更新，請重新核對來源後再產生草稿。")); }
            database::allowed(&self.data_dir,&next.details.round)?;
            let gen_at = ISO8601::now(); next.draft = draft;
            next.manual = gen.engine.ends_with("-fallback") || next.draft.is_empty();
            next.generation = Some(Arc::new(GenerationInfo { engine: O(gen.engine.clone()), at: Some(gen_at.clone()), reason: gen.reason.clone(), execution_id: gen.execution_id.clone() }));
            if !next.manual { next.initial_generated_draft = Some(Arc::new(InitialGeneratedDraft { text: next.draft.clone(), cutoff: next.cutoff.to_string(), engine: O(gen.engine), at: Some(gen_at), reason: gen.reason.clone(), execution_id: gen.execution_id.clone() })); }
            if let Some(last)=next.events.last_mut(){
                last.role=B("教學系統");
                last.label=B(if next.manual {"起草失敗，轉人工交班"} else if next.details.round.engine=="model" {"本機模型與固定規則已整理 ISBAR 原稿"} else {"已依固定規則產生範本稿"});
                last.detail=O(gen.reason.unwrap_or_else(||format!("{} · {} · {} ms",next.details.round.model,next.details.round.prompt,next.details.round.generation_ms)));
            }
            if fx.scenario == ScenarioKind::Timeout { next.generation = Some(Arc::new(GenerationInfo { engine: B("demo-timeout"), at: None, reason: None, execution_id: None })); }
            s.cases[cid.idx()] = next; s.revisions[cid.idx()] += 1; s.pristine = false;
            let ver = self.commit(&mut s,&[cid])?; (self.action_json(cid, s.revisions[cid.idx()], user, &[], &mut s), ver)
        };
        self.emit_ev(ev_ver); Ok(json)
    }
    pub fn dispatch_sync(&self, req: &HttpRequest<'_>) -> SyncDispatch {
        let api = req.url.starts_with("/api/") || req.url.starts_with("/admin/api/");
        self.attach(req);
        // 沒登入就開後台網址，或登入過期後點連結，帶去登入頁，不要只給一句錯誤。
        let visit = req.method == "GET" && !api;
        let out = self.dispatch_inner(req).unwrap_or_else(|e| SyncDispatch::Done(if visit && e.status == 401 { Self::redir(303, format!("{}login", if req.url.starts_with("/admin") { "/admin/" } else { "/" }), Vec::new()) } else if api || Self::is_mime(req.content_type, "application/json") { Self::error_json(&e) } else { Self::hresp(e.status, self.error_html(req, &e)) }));
        if let SyncDispatch::Done(reply) = &out { self.trace(req, reply); }
        out
    }
    fn dispatch_inner(&self, req: &HttpRequest<'_>) -> Result<SyncDispatch, AppError> {
        if req.host != self.h1 && req.host != self.h2 { return Err(err(403, "INVALID_HOST", "僅限從本機網址開啟。")); }
        if req.url == "/admin/api/evaluations" && matches!(req.method, "GET" | "HEAD") { return self.get_sync(req, Portal::Back, true, "/api/evaluations", "", Some("")); }
        let (pathname, search) = Self::split_url(req.url).ok_or_else(|| not_found("網址可能打錯了，或這一頁已經換了位置。請從選單重新選。"))?;
        if pathname == "/admin" && matches!(req.method, "GET" | "HEAD") { return Self::redir_done(308, format!("./admin/{}", search), Vec::new()); }
        let is_mgmt = pathname.starts_with(Portal::Back.path()); let (portal, sp) = (if is_mgmt { Portal::Back } else { Portal::Front }, if is_mgmt { &pathname[6..] } else { pathname });
        let eid = (is_mgmt && sp.starts_with("/api/evaluations")).then(|| if sp == "/api/evaluations" { Some("") } else { sp.strip_prefix("/api/evaluations/").filter(|r| !r.is_empty() && !r.contains('/')) }).flatten();
        if matches!(req.method, "GET" | "HEAD") { return self.get_sync(req, portal, is_mgmt, sp, search, eid); }
        if req.method != "POST" { return Err(err(405, "METHOD", "不支援這種操作方式。")); }
        if req.origin != if req.host == self.h1 { &self.o1 } else { &self.o2 } { return Err(err(403, "BAD_ORIGIN", "請從系統頁面操作。")); }
        if !is_mgmt && matches!(sp,"/api/reading"|"/api/check-draft") {
            if req.body.len()>400_000 || !Self::is_mime(req.content_type,"application/json"){return Err(bad("資料格式不符。"))}
            let data=Json::parse(req.body)?;
            let cid=CaseId::parse(data.jstr("id").unwrap_or("")).ok_or_else(||bad("未知床位。"))?;
            let mut s=self.lock();
            let role=self.auth(&mut s,req,portal,None)?;
            if role!=Role::Outgoing{return Err(forbid(FORBID_ACT))}
            let case=&s.cases[cid.idx()];
            if case.phase!=Phase::Review {return Err(stale(STALE_ACT))}
            if sp=="/api/reading" {
                if data.jstr("round")!=Some(case.details.round.id.as_str()){return Err(stale(STALE_ACT))}
                database::record_read(&self.data_dir,&case.details.round.id,data.jstr("kind").unwrap_or(""),data.jstr("event").unwrap_or(""))?;
                return Self::j200(b"{}".to_vec());
            }
            let mut draft=case.clone();
            draft.draft=crate::clinical::received(data.jstr("text").ok_or_else(||bad(BAD_TXT))?,&case.sources);
            let diff=draft.initial_generated_draft.as_ref().map(|v|crate::clinical::compare(&v.text,&draft.draft)).unwrap_or_default();
            return Self::j200(serde_json::to_vec(&serde_json::json!({
                "issues":crate::clinical::blocked(cid,&draft),
                "pending":crate::clinical::pending(cid,&draft),
                "changes":diff,
                "revised":draft.versions.last().map(|v|crate::clinical::compare(&v.text,&draft.draft)),
                // 整理過的五欄，讓畫面和存下來的一致。
                "fields":isbar::parse(&draft.draft),
            })).unwrap());
        }
        if !sp.starts_with("/api/") && eid.is_none() { return self.ssr_post(req, portal, is_mgmt, sp); }
        if !(matches!(sp, "/api/action" | "/api/login" | "/api/logout") || (is_mgmt && matches!(sp, "/api/import" | "/api/reset")) || eid.is_some_and(|e| !e.is_empty())) { return Err(not_found("找不到這個操作。")); }
        let max_b = if sp == "/api/import" { 8_000_000 } else if eid.is_some() { 2_097_152 } else { 400_000 };
        if !Self::is_mime(req.content_type, "application/json") { return Err(err(415, "CONTENT_TYPE", "此操作需要 JSON 格式。")); }
        if req.content_length.is_some_and(|cl| cl > max_b) || req.body.len() > max_b { return Err(err(413, "TOO_LARGE", "傳入資料過大。")); }
        if sp == "/api/action" { if let Some(fast) = parse_action_fast(req.body) { if let Some(res) = self.fast_action(req, portal, &fast)? { return Ok(res); } } }
        let iv = Json::parse(req.body)?; if iv.as_obj().is_none() { return Err(bad("請提供 JSON 物件。")); }
        if sp == "/api/login" { return Self::done(self.login_api(req, portal, &iv)?); }
        if sp == "/api/logout" { return Self::done(self.logout_api(req, portal)?); }
        if sp == "/api/action" {
            let (cid, act) = (iv.jstr("id").and_then(CaseId::parse).ok_or_else(|| bad("案例或操作不正確。"))?, iv.jstr("action").ok_or_else(|| bad("案例或操作不正確。"))?);
            return self.exec_action(req, portal, cid, act, iv.ji64("revision").unwrap_or(-1), ActionIn::Json(&iv), ISO8601::now_ms()).map(|(d, _)| d);
        }
        if let Some(e) = eid.filter(|e| !e.is_empty()) { let out = { let mut s = self.lock(); self.auth(&mut s, req, portal, ADM_EVAL)?; let r = self.evals.lock().unwrap().write(e, &iv)?; s.eval_list_cache = None; r }; return Self::j200(out); }
        let (out, ver, aborted) = {
            let mut s = self.lock();
            if sp == "/api/reset" {
                self.auth(&mut s, req, portal, ADM_RST)?;
                self.settle_left(&mut s)?;
                let (br, bv) = (|| err(400, "BAD_RESET", "清除模式或床位範圍不正確。"), || err(400, "BAD_REVISION", "請提供所選床位的完整修訂號。"));
                let (mode, scope) = (iv.jstr("mode").unwrap_or(""), iv.jstr("scope").unwrap_or(""));
                if !matches!(mode, "timer-only" | "handoff-and-timer") || !matches!(scope, "bed" | "all") { return Err(br()); }
                let sel = if scope == "bed" { vec![iv.jstr("id").and_then(CaseId::parse).ok_or_else(br)?] } else if iv.get("id").is_some_and(|v| !matches!(v, Json::Null)) { return Err(br()); } else { CaseId::ALL.to_vec() };
                let rmap = iv.get("revisions").and_then(Json::as_obj).filter(|m| m.len() == sel.len()).ok_or_else(bv)?;
                for &cid in &sel { if rmap.iter().rev().find(|(k, _)| k == cid.as_str()).and_then(|(_, v)| v.as_i64()).filter(|&r| r >= 0).ok_or_else(bv)? != s.revisions[cid.idx()] { return Err(stale("所選床位已變更，請重新載入並確認。")); } }
                self.reset_exec(&mut s, mode, scope, &sel, iv.jstr("confirm").unwrap_or(""))?
            } else { let u = self.auth(&mut s, req, portal, ADM_IMP)?; self.import_legacy(&mut s, u, &iv)? }
        };
        self.finish_mut(aborted, ver); Self::j200(out)
    }
    fn get_sync(&self, req: &HttpRequest<'_>, portal: Portal, is_mgmt: bool, sp: &str, search: &str, eval_id: Option<&str>) -> Result<SyncDispatch, AppError> {
        if sp=="/api/health" {
            return Self::j200(serde_json::to_vec(&serde_json::json!({"app":"handoff-station","apiVersion":1,"release":env!("CARGO_PKG_VERSION"),"revision":crate::REVISION,"site":database::installation_id(&self.site_dir,&self.data_dir)})).unwrap())
        }
        let now_ms = ISO8601::now_ms();
        if sp == "/api/session" {
            let u = self.session(&mut *self.lock(), req.cookie, portal, now_ms);
            let s_demo = self.lock().config.on("show-demo");
            let mut w = JsonWriter::with_capacity(128); w.obj(|ow| { ow.key("user", true); if let Some(r) = u { ow.write_actor(&r.actor_ref()); } else { ow.raw("null"); if s_demo { ow.kv_str("demoPassword", portal.password(), false); } } });
            return Self::j200(w.buf);
        }
        if sp == "/api/events" {
            let tok = { self.auth_l(req, portal, None)?; Self::tok(req.cookie, portal).map(str::to_owned) };
            let hs = sec_vec(Some("text/event-stream; charset=utf-8"), "private, no-store", vec![("Connection", B("keep-alive"))]);
            // 連上時先送目前版次。斷線期間有更新，畫面才知道要重新載入。
            let now = format!("retry: 2000\n: connected\n\ndata: {}\n\n", self.get_state_version());
            return Self::done(HttpResponse::Dynamic { status: 200, headers: hs, body: now.into_bytes(), is_sse: true, sse_token: tok });
        }
        if let Some(eid) = eval_id {
            let mut s = self.lock(); self.req_user(&mut s, req, portal, Some("只有教學管理者可執行此操作。"), now_ms)?;
            if !eid.is_empty() { return Self::j200(self.evals.lock().unwrap().read_json(eid)?.to_vec()); }
            let c = if let Some(ref hit) = s.eval_list_cache { Arc::clone(hit) } else { let x = Self::cached_resp("", CT_JSON, "no-store", None, self.evals.lock().unwrap().list_json()?.to_vec()); s.eval_list_cache = Some(Arc::clone(&x)); x };
            return Self::done(HttpResponse::Cached { status: 200, cached: c, head_only: req.method == "HEAD" });
        }
        if is_mgmt && sp=="/api/engines" {
            self.auth_l(req,portal,None)?;
            let db=database::open(&self.data_dir)?;
            return Self::j200(serde_json::to_vec(&serde_json::json!({
                "modelReady":generation::ready(&self.site_dir),
                "model":database::status(&db,"model",generation::MODEL,generation::PROMPT)?.1,
                "template":database::status(&db,"template",generation::TEMPLATE,generation::RULES)?.1
            })).unwrap());
        }
        if is_mgmt && matches!(sp,"/metrics.json"|"/backup.json") {
            let mut s=self.lock();
            self.auth(&mut s,req,portal,ADM_EVAL)?;
            let (file,name,bytes)=if sp=="/metrics.json"{
                ("handoff-metrics.json","交班評估_去識別.json",crate::reports::export(&self.data_dir,&self.evals.lock().unwrap())?)
            }else{
                ("handoff-backup.json","交班工作站_本機完整備份.json",crate::backup::export(&self.data_dir)?)
            };
            return Self::done(Self::dyn_r(200,Some(CT_JSON),"private, no-store",bytes,vec![("Content-Disposition",O(format!("attachment; filename={file}; filename*=UTF-8''{}",url_encode(name))))]));
        }
        if sp == "/api/state" {
            let c = { let mut s = self.lock(); let u = self.req_user(&mut s, req, portal, None, now_ms)?; if let Some(ref hit) = s.state_cache[u.idx()] { Arc::clone(hit) } else { let x = Self::cached_resp(&format!("\"{}.{}.{}.{}\"", self.boot_id, s.state_version, portal.cookie_name(), u.as_str()), CT_JSON, "private, no-store", Some("Cookie, X-Handoff-Role"), self.state_data(&s, u)); s.state_cache[u.idx()] = Some(Arc::clone(&x)); x } };
            return Self::done(Self::send_cached(req, c));
        }
        let name = sp.trim_start_matches('/');
        let (is_pub, is_app, is_mf) = (matches!(name, "station.css" | "office.css" | "enhance.js" | "handoff_web.js" | "handoff_web_bg.wasm" | "UIVERSE-LICENSE.txt"), name == "handoff-swimlane.xml", is_mgmt && name == "eval-cases.json");
        if is_pub || is_app || is_mf {
            let cached = { let mut s = self.lock(); let u = if is_app || is_mf { Some(self.req_user(&mut s, req, portal, None, now_ms)?) } else { None }; if u == Some(Role::System) && name == "eval-cases.json" { return Err(forbid("此角色僅可讀取彙整後的系統資料。")); } if let Some(hit) = s.static_cache.get(name) { Arc::clone(hit) } else {
                let dn = match name { "handoff-swimlane.xml" => "GenAI護理交接班系統_泳道流程圖.xml", "eval-cases.json" => "GenAI護理交接班系統_十個合成評估案例.json", _ => name };
                let bytes = std::fs::read(self.site_dir.join(dn)).map_err(|_| not_found("找不到這個檔案。"))?;
                let ct = match name.rsplit('.').next().unwrap_or("") { "css" => "text/css; charset=utf-8", "js" => "application/javascript; charset=utf-8", "wasm"=>"application/wasm", "xml" => "application/xml", "json" => CT_JSON, "txt" => "text/plain; charset=utf-8", _ => "application/octet-stream" };
                let c = Self::cached_resp(&format!("\"{}.{}\"", self.boot_id, name), ct, "no-store", None, bytes); s.static_cache.insert(name.to_owned(), Arc::clone(&c)); c
            } };
            return Self::done(Self::send_cached(req, cached));
        }
        let (qs, user, entry) = (parse_query(search), self.session(&mut *self.lock(), req.cookie, portal, now_ms), matches!(sp, "/" | "/index.html"));
        self.prepare_frame();
        let qg = |k: &str| qs.iter().find(|(pk, _)| pk == k).map(|(_, v)| v.as_str());
        let h_done = |html: String| Self::done(Self::hresp(200, html));
        if sp == "/login" { return h_done(render::login_page(portal, qg("role").and_then(Role::parse).filter(|r| portal.allows_role(*r)), qg("resume").and_then(CaseId::parse), qg("err"))); }
        if let Some(page) = self.office_view(req, portal, sp, &qs, user) { return page; }
        if is_mgmt && crate::safety::path(sp) {
            if user.is_none() { return Self::redir_done(303,"/admin/login".into(),Vec::new()); }
            self.auth_l(req,portal,ADM_EVAL)?;
            if sp=="/safety/batch.json" {
                let data=crate::safety::report(&self.site_dir)?;
                return Self::done(Self::dyn_r(200,Some(CT_JSON),"private, no-store",data,vec![("Content-Disposition",B("attachment; filename=handoff-model-4.3.0.json"))]));
            }
            if sp=="/safety/export.json" {
                let data=crate::safety::export(&self.data_dir)?;
                return Self::done(Self::dyn_r(200,Some(CT_JSON),"private, no-store",data,vec![("Content-Disposition",B("attachment; filename=handoff-safety-4.3.0.json"))]));
            }
            return h_done(crate::safety::page(&self.site_dir,&self.data_dir,sp,&qs,self.get_state_version(),None)?);
        }
        if sp=="/intake" {return self.intake_page(req,portal,&qs)}
        if matches!(sp,"/triage"|"/triage.csv"|"/speech"|"/quality.json") {return self.desk_view(req,portal,sp,&qs)}
        if sp=="/audio-lab" {return self.speech_page(req,portal,None)}
        if sp=="/golden" || sp.starts_with("/golden/") {return self.golden_view(req,portal,sp,&qs)}
        let known = entry || (!is_mgmt && (matches!(sp, "/overview" | "/tasks" | "/samples" | "/history" | "/flow") || sp.strip_prefix("/case/").and_then(CaseId::parse).is_some()))
            || (is_mgmt && (matches!(sp, "/kpi" | "/replay" | "/evidence" | "/governance" | "/history" | "/flow") || sp.strip_prefix("/case/").and_then(CaseId::parse).is_some() || sp.strip_prefix("/kpi/").and_then(CaseId::parse).filter(|c| c.is_eval()).is_some()));
        if !known { return Err(not_found("網址可能打錯了，或這一頁已經換了位置。請從選單重新選。")); }
        let Some(u) = user else { return if entry { h_done(render::login_page(portal, qg("role").and_then(Role::parse).filter(|r| portal.allows_role(*r)), None, None)) } else { Self::redir_done(303, format!("{}login", portal.path()), Vec::new()) }; };
        
        let (cases, revs, sver) = { let s = self.lock(); (s.cases.clone(), s.revisions, s.state_version) };
        let (msg, err_s) = (qg("msg"), qg("err"));
        if !is_mgmt && sp=="/samples" {
            if u==Role::Executor {return Err(forbid(FORBID_ACT))}
            return h_done(render::library::page(u,qg("bed").and_then(CaseId::parse).unwrap_or(CaseId::Demo01),sver)?);
        }
        let html = if sp == "/history" { render::history_page(portal, u, &cases, sver) } else if sp == "/flow" { render::flow_page(portal, u, sver, qg("stage").and_then(|x| x.parse().ok()).unwrap_or(0)) }
            else if !is_mgmt { if entry || sp == "/overview" { render::overview_page(u, &cases, sver, qg("filter"), qg("cohort"), qg("q")) } else if sp == "/tasks" { render::tasks_page(u, &cases, sver, qg("filter")) } else { let cid = CaseId::parse(&sp[6..]).unwrap(); render::case_page_with(portal, u, cid, &cases[cid.idx()], revs[cid.idx()], sver, msg, err_s, ["model","template"].map(|m| self.suspended(m))) } }
            else {
                if u != Role::Admin { return Err(forbid("這項功能只有教學管理者可以用。")); }
                if sp=="/replay"{render::replay::page(u,sver,qg("case").and_then(CaseId::parse))}
                else if sp=="/governance" {render::admin::policy(&self.site_dir,&self.data_dir,u,sver,msg,err_s,qs.iter().find(|(k,_)|k=="at").map_or("",|(_,v)|v.as_str()))?}
                else if sp=="/kpi" || sp.starts_with("/kpi/") || sp=="/evidence" {
                    let mut store=self.evals.lock().unwrap();
                    store.ensure_loaded()?;
                    let batch=crate::assessment::Batch::new(qg("batch").unwrap_or(""),qg("scope").unwrap_or("model"),qg("attempt").unwrap_or("1"))?;
                    if sp=="/evidence"{render::admin::evidence(&self.data_dir,&store,&batch,u,sver)?}
                    else {
                        let mut view=store.batch_view(&batch)?;
                        if sp=="/kpi"{render::kpi_overview_for(u,&cases,&view,sver,&batch)}
                        else {
                            let cid=CaseId::parse(&sp[5..]).ok_or_else(||not_found("未知評估床位。"))?;
                            let (idx,entry)=view.entry(cid.as_str())?;
                            let pubs=database::publications(&self.data_dir,Some(cid.as_str()))?;
                            render::kpi_detail_for(u,&view.fixtures[idx],&entry,&cases[cid.idx()],sver,msg,err_s,&batch,&pubs)
                        }
                    }
                }
                else { let cid = CaseId::parse(&sp[6..]).unwrap(); render::case_page_with(portal, u, cid, &cases[cid.idx()], revs[cid.idx()], sver, msg, err_s, ["model","template"].map(|m| self.suspended(m))) }
            };
        h_done(html)
    }
    fn kpi_form_json(form: &[(String, String)], cid: CaseId, rev: i64) -> Json {
        let fg = |k: &str| form.iter().find(|(fk, _)| fk == k).map(|(_, v)| v.as_str()).unwrap_or("");
        let (jf, pnum) = (|k: &str| Json::Str(fg(k).into()), |k: &str| match fg(k).trim() { "" => Json::Null, s => s.parse::<f64>().map(Json::Float).unwrap_or(Json::Str(s.into())) });
        let rj = |p: &str, wt: bool| { let mut v: Vec<(String, Json)> = ["status", "startedAt", "endedAt", "segments", "reason"].into_iter().map(|f| (f.into(), jf(&format!("{p}.{f}")))).collect(); for f in ["humanMinutes", "waitMinutes", "retries"] { v.push((f.into(), pnum(&format!("{p}.{f}")))); } v.push(("fallback".into(), Json::Bool(form.iter().any(|(fk, _)| fk == &format!("{p}.fallback"))))); if wt { v.push(("text".into(), jf(&format!("{p}.text")))); } Json::Obj(v) };
        let dj = |p: &str| Json::Obj(vec![("text".into(), jf(&format!("{p}.text"))), ("status".into(), jf(&format!("{p}.status"))), ("grade".into(), pnum(&format!("{p}.grade"))), ("reason".into(), jf(&format!("{p}.reason")))]);
        let mut rec: Vec<(String, Json)> = ["testDate", "evaluator", "order", "engine", "sourceVersion", "cutoff", "modelVersion", "promptVersion", "notes"].into_iter().map(|f| (f.into(), jf(f))).collect();
        rec.extend([("a".into(), rj("a", true)), ("b".into(), rj("b", false)), ("initial".into(), dj("initial")), ("confirmed".into(), dj("confirmed")), ("facts".into(), Json::Arr((0..Workflow::fixtures().fixture(cid).required.len()).map(|i| jf(&format!("facts.{i}"))).collect())), ("stopFlags".into(), Json::Arr(form.iter().filter(|(k, _)| k == "stopFlags").map(|(_, v)| Json::Str(v.clone())).collect()))]);
        Json::Obj(vec![("revision".into(), Json::Int(rev)), ("record".into(), Json::Obj(rec))])
    }
    #[inline] fn check_staff_id(raw: &str, u: Role) -> Result<String, AppError> {
        let ent = raw.trim().to_ascii_uppercase(); if ent.is_empty() { return Err(err(422, "STAFF_ID_REQUIRED", "請輸入本人的工作識別碼。")); }
        if u.staff_id() != Some(ent.as_str()) { return Err(err(422, "STAFF_ID_MISMATCH", "工作識別碼與目前登入的角色不符，請重新輸入。同一個瀏覽器一次只能登入一個前台角色，若在別的分頁換過角色，請先重新整理這一頁。")); } Ok(ent)
    }
    fn ssr_post(&self, req: &HttpRequest<'_>, portal: Portal, is_mgmt: bool, sp: &str) -> Result<SyncDispatch, AppError> {
        if !Self::is_mime(req.content_type, "application/x-www-form-urlencoded") { return Err(err(415, "CONTENT_TYPE", "此表單操作不支援的格式。")); }
        if req.body.len() > if is_mgmt && sp == "/import" { 8_000_000 } else { 512_000 } { return Err(err(413, "TOO_LARGE", "傳入資料過大。")); }
        let form = parse_query_bytes(req.body); let fg = |k: &str| form.iter().find(|(fk, _)| fk == k).map(|(_, v)| v.as_str());
        self.prepare_frame();
        if let Some(done) = self.office_post(req, portal, sp, &form) { return done; }
        if is_mgmt && crate::safety::path(sp) {
            self.auth_l(req,portal,ADM_EVAL)?;
            return match crate::safety::change(&self.data_dir,sp,&form) {
                Ok(loc) => Self::redir_done(303,loc,Vec::new()),
                Err(e) if matches!(e.status,409|422) => Self::done(Self::hresp(e.status,crate::safety::page(&self.site_dir,&self.data_dir,sp,&[],self.get_state_version(),Some(&e.message))?)),
                Err(e) => Err(e)
            };
        }
        if sp=="/intake" {return self.intake_post(req,portal,&form)}
        if sp=="/speech" {return self.desk_speech(req,portal,&form)}
        if sp=="/audio-lab" {return self.speech_page(req,portal,Some(&form))}
        if sp=="/golden/run" {return self.golden_trial(req,portal,&form)}
        let rm = |base: &str, ok: bool, txt: &str| SyncDispatch::Done(Self::redir(303, format!("{}?{}={}", base, if ok { "msg" } else { "err" }, url_encode(txt)), Vec::new()));
        let rres = |res: Result<(), AppError>, base: &str, ok_m: &str| match res { Ok(()) => rm(base, true, ok_m), Err(e) => rm(base, false, &e.message) };
        if sp == "/login" {
            let (rs, un, pw, res) = (fg("role").unwrap_or(""), fg("username").unwrap_or("").trim(), fg("password").unwrap_or(""), fg("resume").and_then(CaseId::parse));
            let role = match self.admit(portal, rs, un, pw) { Ok(role) => role, Err(e) => return Self::redir_done(303, format!("{}login?role={}&err={}", portal.path(), url_encode(rs), url_encode(&e.message)), Vec::new()) };
            let hdr = self.login_cookie(req, portal, role);
            return Self::redir_done(303, match (portal, res) { (Portal::Front, Some(c)) => format!("/case/{}", c.as_str()), (Portal::Front, None) => "/overview".into(), _ => "/admin/dashboard".into() }, vec![hdr]);
        }
        if sp == "/logout" {
            let hdr = self.logout_cookie(req, portal);
            let loc = match (fg("nextRole").and_then(Role::parse).filter(|r| portal.allows_role(*r)), fg("resume").and_then(CaseId::parse)) { (Some(r), Some(c)) => format!("{}login?role={}&resume={}", portal.path(), r.as_str(), c.as_str()), (Some(r), None) => format!("{}login?role={}", portal.path(), r.as_str()), _ => format!("{}login", portal.path()) };
            return Self::redir_done(303, loc, vec![hdr]);
        }
        if let Some(cs) = sp.strip_prefix("/case/").and_then(|s| s.strip_suffix("/action")) {
            let cid = CaseId::parse(cs).ok_or_else(|| not_found("找不到案例。"))?;
            let (act, rev, base, now_ms) = (fg("action").unwrap_or(""), fg("revision").and_then(|r| r.parse().ok()).unwrap_or(-1), format!("{}/case/{}", if is_mgmt { "/admin" } else { "" }, cid.as_str()), ISO8601::now_ms());
            let u = self.auth_l(req, portal, None)?;
            if act == "checks" {
                // 四項一起送，也要一起存。存到一半失敗時，畫面上勾的和工作站記的會不一樣。
                let picked: Vec<&str> = ReviewKey::ALL.iter().map(|k| k.as_str()).filter(|k| form.iter().any(|(fk, fv)| fk == "check" && fv == k)).collect();
                let pay = ActionPayload { key: Some(picked.join(" ")), ..Default::default() };
                return Ok(match self.exec_action(req, portal, cid, "checks", rev, ActionIn::Pay(pay), now_ms) { Ok(_) => rm(&base, true, "已更新覆核項目。"), Err(e) => rm(&base, false, &e.message) });
            }
            // 帶入本床原文只用在空稿。頁面開著時可能已經自動存過字，以工作站目前的稿件為準。
            let mut pay=ActionPayload::default();
            // 起草失敗會轉成人工。講清楚有沒有稿，不能兩種都說「已更新」。
            let drafted = || if self.lock().cases[cid.idx()].manual { "注意　這次沒有產生草稿，已轉入人工交班。原因列在下面。" } else { "草稿已產生。請對照來源逐項核對，四項都勾選後再發布。" };
            pay.unattended=fg("unattended")==Some("yes");
            pay.only_empty=act=="edit" && fg("onlyEmpty")==Some("yes");
            if act=="approve" {pay.text=fg("reviewNote").map(|s|s.chars().take(2000).collect());}
            if act=="manual" {pay.text=fg("text").map(str::to_owned);}
            pay.key=fg("key").map(str::to_owned);
            pay.due=fg("due").map(str::to_owned);
            pay.shift=fg("shift").map(str::to_owned);
            pay.due_date=fg("dueDate").map(str::to_owned);
            pay.backup_shift=fg("backupShift").map(str::to_owned);
            match act {
                "edit" => pay.text = Some(fg("draft").map(|s| isbar::normalize_eol(s).into_owned()).unwrap_or_else(|| isbar::serialize(&[fg("sec_I").unwrap_or(""), fg("sec_S").unwrap_or(""), fg("sec_B").unwrap_or(""), fg("sec_A").unwrap_or(""), fg("sec_R").unwrap_or("")]))),
                "generate" | "model" | "manual" | "nextRound" => pay.confirmed = Some(fg("confirmed") == Some("true")),
                "approve" | "accept" => match Self::check_staff_id(fg("staffId").unwrap_or(""), u) { Ok(id) => pay.staff_id = Some(id), Err(e) => return Ok(rm(&base, false, &e.message)) },
                "ask" | "revise" | "recall" => pay.text = Some(fg("text").unwrap_or("").into()),
                "answer" | "questionDecision" | "questionRelease" => { pay.id = Some(fg("qid").unwrap_or("").into()); pay.text = Some(fg("text").unwrap_or("").into()); }
                "complete" | "track" | "receiveTask" => { pay.id = Some(fg("tid").unwrap_or("").into()); pay.result = Some(fg("result").unwrap_or("").into()); }
                _ => {}
            }
            let ok_m = match act { "questionDecision"=>match fg("key") { Some("confirm") => "疑點已確認，還沒承接。請往下輸入工作識別碼簽認。", Some("followup") => "已指定追蹤責任，承接時會建立待辦。還沒承接，請往下輸入工作識別碼簽認。", Some("return") => "已請交班者補充說明，等回覆後再確認。", Some("escalate") => match self.lock().cases[cid.idx()].questions.iter().find(|q| Some(q.id.as_ref()) == fg("qid")).map(|q| q.answer.trim()) {
                Some("") => "已暫停承接。先等交班者回覆，有具體回覆以後由教學管理者查核。",
                Some(a) if !crate::questions::substantive_reply(a) => "已暫停承接。交班者只有簡單回應，請再按「要求補充回覆」，補充後由教學管理者查核。",
                _ => "已暫停承接，等教學管理者查核。",
            }, _ => "已登錄疑點處置。" },"questionRelease"=>"已記錄主管查核結果，等接班者重新閱讀並確認。", "nextRound"=>"已封存前輪並載入相同來源。","track"=>if fg("key")==Some("transfer") {"已送出跨班移交。下一班確認接手前，請原負責人繼續追蹤。"} else {"已更新追蹤進度。"},"receiveTask"=>"已登錄跨班接手。","edit" => "已儲存最新草稿。", "approve" => "交班稿已發布，等待接班者閱讀。", "read" => "已記錄閱讀。", "accept" => "已登錄承接，等待執行者回填。", "complete" => "已保存待辦的執行結果。", "resolve" => "已載入合成查證紀錄。", "manual" => "已切換人工交班。", "revise" => "已交回修訂。", "recall" => "已撤回這一版，請修訂後重新發布。", "timer:start" => "已開始計時。", "timer:pause" => "已暫停計時。", "timer:resume" => "已繼續計時。", "ask" => "已送出疑點，等交班者回覆。內容列在下面的「交接疑點與回覆」。", "updateSource" => "已保留舊版並載入補充來源。", _ => OK_UPD };
            let ticked = act == "edit" && !self.lock().cases[cid.idx()].checks.is_empty();
            return Ok(match self.exec_action(req, portal, cid, act, rev, ActionIn::Pay(pay), now_ms) { Ok((SyncDispatch::Done(_), _)) => {
                // 撤回更正前已結案的待辦會保留，重新承接後不必再填。
                let closed = act == "accept" && self.lock().cases[cid.idx()].phase == Phase::Done;
                // 還有別題沒解決時，不能請人往下簽認。
                let more = if act == "questionDecision" { crate::questions::pending(&self.lock().cases[cid.idx()]) } else { 0 };
                let left = format!("這一題已登錄，還有 {more} 題沒有解決，都處理完才能承接。");
                rm(&base, true, if closed { "已登錄承接。這床的待辦先前已結案，不必再回填。" } else if matches!(act, "generate" | "model") { drafted() } else if act == "answer" { crate::questions::replied(&self.lock().cases[cid.idx()], fg("qid").unwrap_or("")) } else if ticked && self.lock().cases[cid.idx()].checks.is_empty() { "草稿已儲存。內容有修改，原來勾的核對已取消，請重新核對。" } else if more > 0 && matches!(fg("key"), Some("confirm" | "followup")) { &left } else { ok_m })
            }, Ok((SyncDispatch::AsyncGen { fx, draft_base, tok, user, rev }, _)) => rres(self.finish_async_gen(req, fx, draft_base, tok, user, rev).map(|_| ()), &base, drafted()), Err(e) if e.code == "BLOCKED" => rm(&base, false, &format!("這次沒有發布，原因已寫進操作紀錄。{}", e.message)), Err(e) if e.code == "BLOCKED_UNLOGGED" => rm(&base, false, &format!("這次沒有發布，但操作紀錄沒有寫成功，請先記下原因。{}", e.message)), Err(e) => rm(&base, false, &e.message) });
        }
        if is_mgmt && sp=="/governance"{
            let actor=self.auth_l(req,portal,ADM_EVAL)?;
            let result=crate::governance::change(&self.site_dir,&self.data_dir,&form,actor);
            // 和實際變更用同一種讀法，欄位前後的空白不算。
            let mode=fg("engine").map(str::trim).filter(|m|matches!(*m,"model"|"template")).unwrap_or("");
            let name=if mode=="model" {"B 本機模型"} else {"C 固定範本"};
            // 停用、回測、恢復各自說清楚結果和下一步。
            let done=|now:&str| match now {
                "paused" if fg("action").map(str::trim)==Some("pause") => format!("已停用 {name}。前台不能再用它起草。有受影響的稿時，請逐份查核。"),
                "paused" => "注意　回測還沒有全部通過，維持停用。請看下面的回測內容。".into(),
                "tested" => format!("{name}回測通過。受影響的稿都查完後，由另一位覆核人員簽認才能恢復。"),
                _ => format!("{name}已恢復使用，前台可以再用它起草。"),
            };
            let (how,text)=match &result {Ok(now)=>("msg",done(now)),Err(e)=>("err",e.message.to_string())};
            // 回到剛才操作的那一個版本，不必再往下找。
            let to=if mode.is_empty() {String::new()} else {format!("&at={mode}#engine-{mode}")};
            return Self::redir_done(303,format!("/admin/governance?{how}={}{to}",url_encode(&text)),vec![]);
        }
        if is_mgmt && sp.starts_with("/kpi/") {
            let cid=CaseId::parse(&sp[5..]).filter(|c|c.is_eval()).ok_or_else(||not_found("找不到評估案例。"))?;
            let revision=fg("revision").and_then(|r|r.parse::<i64>().ok()).unwrap_or(-1);
            let body=Self::kpi_form_json(&form,cid,revision);
            let batch=crate::assessment::Batch::new(fg("batch").unwrap_or(""),fg("scope").or_else(||fg("engine")).unwrap_or("model"),fg("attempt").unwrap_or("1"))?;
            let refreshed=["refreshed.initial","refreshed.confirmed"].map(|k|fg(k)==Some("yes"));
            let (problem,user,state,sver)={
                let mut s=self.lock();
                let user=self.auth(&mut s,req,portal,ADM_EVAL)?;
                let saved=self.evals.lock().unwrap().write_reviewed_batch(&batch,cid.as_str(),&body,refreshed);
                // 評分可能已經存下、只是後面重讀失敗，所以不論結果都丟掉舊的清單。
                s.eval_list_cache=None;
                match saved {
                    Ok(())=>{
                        // 達 2–3 級或勾選重大事件時會自動停用，要讓評分者知道。
                        let paused=self.suspended(&batch.mode);
                        // 看實際存下的內容。只選級數、狀態留在待判級時不會停用，改過全文或版本時舊的判級會清掉。
                        // 評閱者常以為選了就算數，這兩種都要當場說。
                        let kept=self.evals.lock().unwrap().batch_view(&batch).and_then(|mut view|view.entry(cid.as_str())).ok();
                        let docs=kept.iter().flat_map(|(_,e)|[("initial",&e.record.initial),("confirmed",&e.record.confirmed)]);
                        let (mut undecided,mut cleared)=(false,false);
                        for (name,doc) in docs {
                            undecided|=doc.status.is_empty()&&doc.grade.is_some_and(|g|g>=2);
                            cleared|=doc.status.is_empty()&&fg(&format!("{name}.status")).is_some_and(|v|!v.is_empty());
                        }
                        let done=if cleared {"注意　已儲存，但這次的判級沒有留下。全文、來源或版本和上一次不同時，舊的判級會清掉。請看過現在的內容，重新判級再存一次。"} else if paused {"已儲存本床評估。這個起草版本目前停用，請到版本治理核對原因與受影響稿件。"} else if undecided {"注意　已儲存，但沒有停用這個起草版本。危害選了 2 級以上，判級狀態還是「待判級」。判定完成時請改成「已判級」再存一次，系統才會停用。"} else {"已儲存本床評估。"};
                        return Self::redir_done(303,format!("/admin/kpi/{}?{}&msg={}",cid.as_str(),batch.params(),url_encode(done)),vec![]);
                    }
                    Err(problem)=>(problem,user,s.cases[cid.idx()].clone(),s.state_version),
                }
            };
            // Keep rejected edits out of the URL and out of the stored record.
            // A conflict keeps its submitted revision, so retry cannot overwrite a newer save.
            let fx=Workflow::fixtures().fixture(cid);
            let entry=crate::eval::EvalEntry::new(revision,crate::eval::EvalRecord::blank(fx.required.len()));
            let pubs=database::publications(&self.data_dir,Some(cid.as_str())).unwrap_or_default();
            let html=render::kpi_detail_inputs(user,fx,&entry,&state,sver,None,Some(&problem.message),&batch,&pubs,Some(&form));
            return Self::done(Self::hresp(problem.status,html));
        }
        if is_mgmt && sp=="/restore-reset" {
            let result={
                let mut s=self.lock();
                self.auth(&mut s,req,portal,Some("只有教學管理者可還原清除前進度。"))?;
                self.restore_reset(&mut s,&form)
            };
            return Ok(rres(result.map(|ver|self.emit_ev(ver)), "/admin/data", "已還原清除前進度。原本執行中的計時已暫停，評分與封存原件未變更。"));
        }
        if is_mgmt && matches!(sp, "/reset" | "/import") {
            let res = if sp == "/reset" {
                let (scope, mode, confirm) = (fg("scope").unwrap_or(""), fg("mode").unwrap_or("timer-only"), fg("confirm").unwrap_or("").trim());
                let sel = if scope == "all" { CaseId::ALL.to_vec() } else { CaseId::parse(scope).map(|c| vec![c]).unwrap_or_default() };
                if sel.is_empty() { Err(err(400, "BAD_RESET", "請選擇要清除的床位。")) } else { let mut s = self.lock(); self.auth(&mut s,req,portal,ADM_RST)?; self.settle_left(&mut s)?;
                    if fg("boot")!=Some(self.boot_id.as_str()) || sel.iter().any(|id|fg(&format!("rev.{}",id.as_str())).and_then(|v|v.parse::<i64>().ok())!=Some(s.revisions[id.idx()])) {
                        Err(stale("預覽後床位或工作站已有更新，請重新檢視清除範圍。"))
                    }else{
                        self.reset_exec(&mut s,mode,if scope=="all"{"all"}else{"bed"},&sel,confirm)
                    }
                }
            } else { Json::parse(fg("legacyJson").unwrap_or("").as_bytes()).and_then(|j| { let mut s = self.lock(); let u = self.auth(&mut s, req, portal, ADM_IMP)?; self.import_legacy(&mut s, u, &j.get("cases").cloned().map(|cs| Json::Obj(vec![("cases".into(), cs)])).unwrap_or(j)) }) };
            return Ok(rres(res.map(|(_, v, ab)| self.finish_mut(ab, v)), "/admin/data", if sp == "/reset" && fg("mode").unwrap_or("timer-only") == "timer-only" { "已清除計時，交班稿和進度都還在。操作這些床位前，可在下方「還原清除前進度」復原。" } else if sp == "/reset" { "已完成清除並保存原進度。操作這些床位前，可在下方「還原清除前進度」復原。" } else { "已匯入既有演練紀錄。" }));
        }
        Err(not_found("找不到這個操作。"))
    }
    fn create_session(&self, req: &HttpRequest<'_>, portal: Portal, role: Role) -> (String, Vec<String>, Option<usize>) {
        let (now_ms, mut s) = (ISO8601::now_ms(), self.lock());
        let (mut closed, mut ev_ver) = if s.sessions.len() > 64 { self.expire_sessions(&mut s, now_ms) } else { (Vec::new(), None) };
        if self.session(&mut s, req.cookie, portal, now_ms).is_some() { if let Some(ot) = Self::tok(req.cookie, portal).map(str::to_owned) { if let Some(v) = self.close_sess(&mut s, &ot, "切換帳號，暫停計時") { ev_ver = Some(v); } closed.push(ot); } }
        let token = Self::rand_hex(32); let id = office_routes::short_id(&token);
        s.sessions.insert(token.clone(), SessionEntry { user: role, portal, until_ms: now_ms + MAX_AGE_MS, started_ms: now_ms, last_ms: now_ms, id: id.clone() });
        drop(s); self.note_signin(role, &id); (token, closed, ev_ver)
    }
    fn login_cookie(&self, req: &HttpRequest<'_>, portal: Portal, role: Role) -> (&'static str, Str) { let (tok, closed, ev) = self.create_session(req, portal, role); if let Some(v) = ev { self.emit_ev(v); } self.emit_cl(&closed); ("Set-Cookie", O(format!("{}={}; Path={}; HttpOnly; SameSite=Strict; Max-Age={}", portal.cookie_name(), tok, portal.path(), MAX_AGE_MS / 1000))) }
    fn logout_cookie(&self, req: &HttpRequest<'_>, portal: Portal) -> (&'static str, Str) { let (to, vo) = { let mut s = self.lock(); let t = Self::tok(req.cookie, portal).map(str::to_owned); (t.clone(), t.as_deref().and_then(|tk| self.close_sess(&mut s, tk, "登出時暫停計時"))) }; if let Some(v) = vo { self.emit_ev(v); } if let Some(t) = to { self.emit_cl(&[t]); } ("Set-Cookie", O(format!("{}=; Path={}; HttpOnly; SameSite=Strict; Max-Age=0", portal.cookie_name(), portal.path()))) }
    fn login_api(&self, req: &HttpRequest<'_>, portal: Portal, obj: &Json) -> Result<HttpResponse, AppError> {
        { let mut s = self.lock(); let cur = self.session(&mut s, req.cookie, portal, ISO8601::now_ms()); if !req.x_handoff_role.is_empty() && cur.is_some_and(|c| c.as_str() != req.x_handoff_role) { return Err(err(409, "SESSION_CHANGED", CHG_MSG)); } }
        let role = self.admit(portal, obj.jstr("role").unwrap_or(""), obj.jstr("username").unwrap_or(""), obj.jstr("password").unwrap_or(""))?;
        let hdr = self.login_cookie(req, portal, role); let mut w = JsonWriter::with_capacity(128); w.obj(|ow| { ow.key("user", true); ow.write_actor(&role.actor_ref()); }); Ok(Self::jresp(200, w.buf, vec![hdr]))
    }
    fn logout_api(&self, req: &HttpRequest<'_>, portal: Portal) -> Result<HttpResponse, AppError> { self.auth_l(req, portal, None)?; let hdr = self.logout_cookie(req, portal); Ok(Self::jresp(200, b"{\"ok\":true}".to_vec(), vec![hdr])) }
    fn reset_exec(&self, s: &mut EngineState, mode: &str, scope: &str, sel: &[CaseId], confirm: &str) -> Result<(Vec<u8>, usize, Vec<Arc<AbortToken>>), AppError> {
        if !matches!(mode, "timer-only" | "handoff-and-timer") || !matches!(scope, "bed" | "all") { return Err(err(400, "BAD_RESET", "清除模式或床位範圍不正確。")); }
        if confirm != if scope == "all" { "清除全部13床" } else { sel[0].as_str() } { return Err(err(400, "RESET_CONFIRMATION", "請依床位範圍重新確認清除操作。")); }
        if s.stopped {return Err(err(503,"CLOSED","工作站已關閉。"))}
        let fresh = (mode == "handoff-and-timer").then(Workflow::initial_state);
        let (mut rep, mut tep, mut changes) = (Vec::new(), Vec::new(), Vec::new());
        for &cid in sel {
            let ep = Self::rand_hex(16);
            let item=if let Some(ref fa) = fresh {
                let mut c=fa[cid.idx()].clone();
                c.reset_epoch=Some(ep.clone()); rep.push((cid.as_str(),ep)); c
            } else {
                let mut c=TimerLogic::without_timing(&s.cases[cid.idx()]);
                c.timer_reset_epoch=Some(ep.clone()); tep.push((cid.as_str(),ep)); c
            };
            changes.push((cid,item));
        }
        let point=database::recovery::Point::capture(Self::rand_hex(16),mode,&changes,&s.revisions,&s.case_json)?;
        for (id,item) in changes {s.cases[id.idx()]=item;s.revisions[id.idx()]+=1;}
        s.pristine=false;
        let ver=self.commit_change(s,sel,database::recovery::Change::Clear(&point))?;
        if !s.cases.iter().any(TimerLogic::running) {s.timer_owner=None;}
        let aborted=sel.iter().filter_map(|id|s.generating.remove(id)).collect();
        let mut w = JsonWriter::with_capacity(512);
        w.obj(|ow| { ow.kv_bool("ok", true, true); ow.kv_str("scope", scope, false); ow.kv_str("mode", mode, false); ow.key("ids", false); ow.array(sel, |aw, c| aw.str(c.as_str())); ow.key("revisions", false); ow.obj(|rw| for (i, c) in sel.iter().enumerate() { rw.kv_int(c.as_str(), s.revisions[c.idx()], i == 0); }); ow.key("resetEpochs", false); ow.obj(|ew| for (i, (k, v)) in rep.iter().enumerate() { ew.kv_str(k, v, i == 0); }); ow.key("timerResetEpochs", false); ow.obj(|tw| for (i, (k, v)) in tep.iter().enumerate() { tw.kv_str(k, v, i == 0); }); });
        Ok((w.buf, ver, aborted))
    }
    fn restore_reset(&self,s:&mut EngineState,form:&[(String,String)])->Result<usize,AppError>{
        use database::recovery;
        if s.stopped {return Err(err(503,"CLOSED","工作站已關閉。"))}
        let get=|key:&str|form.iter().find(|(name,_)|name==key).map(|(_,value)|value.as_str());
        if get("boot")!=Some(&self.boot_id) || form.iter().map(|(k,_)|k).collect::<HashSet<_>>().len()!=form.len(){
            return Err(recovery::stale());
        }
        let point=recovery::points(&self.data_dir)?.into_iter()
            .find(|p|get("restoreId")==Some(&p.token)).ok_or_else(recovery::stale)?;
        let ids=point.ids()?;
        if get("scope")!=Some(&point.scope) || get("mode")!=Some(&point.mode)
            || !point.matches(&s.cases,&s.revisions) || form.len()!=5+ids.len()
            || ids.iter().any(|id| get(&format!("rev.{}",id.as_str())).and_then(|v|v.parse::<i64>().ok())!=Some(s.revisions[id.idx()])){
            return Err(recovery::stale());
        }
        if get("confirm").map(str::trim)!=Some(point.confirmation()){
            return Err(err(400,"RESTORE_CONFIRMATION","請依顯示的床位範圍再次輸入還原確認文字。"));
        }
        if ids.iter().any(|id|s.generating.contains_key(id)){
            return Err(stale("這個範圍內的床位正在起草，未還原。請等候處理完成。"));
        }
        let now=ISO8601::now_ms();
        let restored=point.restore_cases(now)?;
        for (id,mut prior) in restored {
            let timer_only=point.mode=="timer-only";
            if timer_only {prior.timer_reset_epoch=Some(Self::rand_hex(16));}
            else {prior.reset_epoch=Some(Self::rand_hex(16));}
            prior.events.push(AuditEvent{
                at:ISO8601::format_stamp(now),role:B(Role::Admin.display_name()),
                label:B("還原清除前進度"),
                detail:B(if timer_only{"已還原交班計時。"}else{"已還原交班紀錄與計時。"}),
                actor:Some(Role::Admin.actor_ref()),
            });
            s.cases[id.idx()]=prior;
            s.revisions[id.idx()]+=1;
        }
        s.pristine=false;
        self.commit_change(s,&ids,recovery::Change::Restore(&point))
    }
    fn import_legacy(&self, s: &mut EngineState, user: Role, obj: &Json) -> Result<(Vec<u8>, usize, Vec<Arc<AbortToken>>), AppError> {
        if !s.pristine { return Err(err(409, "ALREADY_USED", "本機資料已有操作紀錄，無法再匯入舊版進度。")); }
        let data_obj = obj.get("cases").and_then(Json::as_obj).filter(|a| !a.is_empty() && !a.iter().any(|(k, _)| !CaseId::parse(k).is_some_and(CaseId::is_demo))).ok_or_else(|| err(400, "BAD_IMPORT", "舊版案例清單不符。"))?;
        let (actor, at, now_ms, mut imported, mut aborted) = (user.actor_ref(), ISO8601::now_stamp(), ISO8601::now_ms(), Vec::with_capacity(data_obj.len()), Vec::new());
        let mut verified=Vec::with_capacity(data_obj.len());
        for (id_str, val) in data_obj {
            let cid = CaseId::parse(id_str).unwrap(); let raw_keys: HashSet<String> = val.as_obj().map(|o| o.iter().map(|(k, _)| k.clone()).collect()).unwrap_or_default();
            let mut vi = Workflow::validate_legacy(cid, &CaseState::from_json(val).ok_or_else(|| err(400, "BAD_IMPORT", "舊版進度未通過檢查：格式不符。"))?, Some(&raw_keys), now_ms)?;
            vi.events.push(AuditEvent { at: at.clone(), role: B(user.display_name()), label: B(crate::IMPORTED), detail: B("匯入前的紀錄為舊版角色模擬紀錄。"), actor: Some(actor.clone()) });
            if verified.iter().any(|(prev,_)|*prev==cid) {return Err(bad("同床資料重複。"))}
            verified.push((cid,vi));
        }
        for (cid,vi) in verified{
            s.cases[cid.idx()] = vi; s.revisions[cid.idx()] += 1; s.pristine = false; imported.push(cid); if let Some(tok) = s.generating.remove(&cid) { aborted.push(tok); }
        }
        let ver = self.commit(s,&imported)?; let mut out = JsonWriter::with_capacity(8192);
        out.raw("{\"ok\":true,\"imported\":"); out.array(&imported, |aw, c| aw.str(c.as_str())); out.byte(b','); out.raw_bytes(&self.state_data(s, user)[1..]); Ok((out.buf, ver, aborted))
    }
    #[inline] fn cached_noop(&self, s: &mut EngineState, cid: CaseId, rev: i64, user: Role, slot: usize) -> HttpResponse {
        let idx = cid.idx(); if let Some((r, u, ref c)) = s.noop_cache[idx][slot] { if r == rev && u == user { return HttpResponse::Cached { status: 200, cached: Arc::clone(c), head_only: false }; } }
        let c = Self::cached_resp("", CT_JSON, "no-store", None, self.action_json(cid, rev, user, &[], s)); s.noop_cache[idx][slot] = Some((rev, user, Arc::clone(&c))); HttpResponse::Cached { status: 200, cached: c, head_only: false }
    }
    fn fast_action(&self, req: &HttpRequest<'_>, portal: Portal, fast: &crate::json::FastAction<'_>) -> Result<Option<SyncDispatch>, AppError> {
        let (now_ms, idx, mut ab_tok, mut ev_ver) = (ISO8601::now_ms(), fast.id.idx(), None, None);
        let out = { let mut s = self.lock(); let user = self.req_user(&mut s, req, portal, None, now_ms)?; if user != if fast.is_edit { Role::Outgoing } else { Role::Incoming } { return Err(forbid(FORBID_ACT)); } if fast.rev != s.revisions[idx] { return Err(stale(STALE_ACT)); } let fx = Workflow::fixtures().fixture(fast.id); if fast.is_edit {
            let Some(raw) = fast.raw_text else { return Err(bad(BAD_TXT)); }; if s.cases[idx].phase != Phase::Review || !Workflow::has_clinical(&s.cases[idx].sources, Some(fx)) { return Ok(None); }
            if raw_str_eq(raw, &s.cases[idx].draft) { return Ok(Some(SyncDispatch::Done(self.cached_noop(&mut s, fast.id, fast.rev, user, 0)))); }
            let txt = decode_raw_str(raw)?; if txt.len() > 65536 && txt.chars().count() > 65536 { return Err(bad(BAD_TXT)); }
            // 和表單存檔用同一套整理。整理後和目前的稿相同就不算改稿，已勾的核對不會清掉。
            let txt = crate::clinical::received(&txt, &s.cases[idx].sources);
            if txt == s.cases[idx].draft { return Ok(Some(SyncDispatch::Done(self.cached_noop(&mut s, fast.id, fast.rev, user, 0)))); }
            ab_tok = s.generating.remove(&fast.id); s.cases[idx].details.round.edits+=1; s.cases[idx].draft = txt; s.cases[idx].checks.clear(); s.cases[idx].last_edited_by = Some(user.actor_ref()); s.revisions[idx] += 1; s.pristine = false; ev_ver = Some(self.commit_edit(&mut s, &[fast.id], fast.id, user, now_ms)?);
            Some(SyncDispatch::Done(Self::jresp(200, self.action_json(fast.id, s.revisions[idx], user, &[], &mut s), Vec::new())))
        } else { if fast.raw_text.is_some() { return Err(bad(EXTRA_ERR)); } if s.cases[idx].phase != Phase::Receive || !s.cases[idx].read || !Workflow::has_clinical(&s.cases[idx].sources, Some(fx)) { return Ok(None); } Some(SyncDispatch::Done(self.cached_noop(&mut s, fast.id, fast.rev, user, 1))) } };
        if let Some(t) = ab_tok { t.abort(); } if let Some(v) = ev_ver { self.emit_ev(v); } Ok(out)
    }
    fn exec_action(&self, req: &HttpRequest<'_>, portal: Portal, cid: CaseId, action: &str, rev: i64, input: ActionIn<'_>, now_ms: i64) -> Result<(SyncDispatch, i64), AppError> {
        let (disp, aborted, ev_ver, next_rev) = {
            let mut s = self.lock(); let user = self.req_user(&mut s, req, portal, None, now_ms)?;
            if s.stopped {return Err(err(503,"CLOSED","工作站已關閉。"))}
            let settled = self.settle_left(&mut s);
            if !match user { Role::Outgoing => matches!(action, "resolve" | "generate" | "model" | "nextRound" | "manual" | "edit" | "check" | "checks" | "approve" | "recall" | "answer" | "timer:start" | "timer:pause" | "timer:resume"), Role::Incoming => matches!(action, "read" | "ask" | "accept" | "revise" | "receiveTask" | "questionDecision"), Role::Executor => matches!(action,"complete"|"track"), Role::Admin => matches!(action,"updateSource"|"questionRelease"), Role::System => false } { return Err(forbid(FORBID_ACT)); }
            if action.starts_with("timer:") || matches!(action, "approve" | "manual" | "generate" | "model" | "nextRound") { settled?; }
            if rev != s.revisions[cid.idx()] { return Err(stale(STALE_ACT)); }
            if action == "checks" && matches!(&input, ActionIn::Json(_)) { return Err(forbid(FORBID_ACT)); }
            let payload = match input { ActionIn::Pay(p) => p, ActionIn::Json(obj) => { let empty = Json::Obj(Vec::new()); let po = obj.get("payload").unwrap_or(&empty); if po.as_obj().is_none() { return Err(bad("操作資料格式不符。")); } Self::parse_payload(action, user, po)? } };
            if action=="nextRound" {
                if !cid.is_eval() || s.cases[cid.idx()].phase!=Phase::Done || payload.confirmed!=Some(true) {
                    return Err(err(422,"ROUND","僅限已結案且確認封存的評估床位。"));
                }
                let idx=cid.idx();
                let mut fresh=Workflow::initial_state()[idx].clone();
                fresh.reset_epoch=Some(Self::rand_hex(16));
                fresh.events.push(AuditEvent{at:ISO8601::now_stamp(),role:B(user.display_name()),label:B("從相同來源開始下一輪評估"),detail:B("上一輪的交班過程與稿件已封存。"),actor:Some(user.actor_ref())});
                s.cases[idx]=fresh;s.revisions[idx]+=1;
                let v=self.commit(&mut s,&[cid])?;
                let rev=s.revisions[idx];let result=self.action_json(cid,rev,user,&[],&mut s);
                drop(s);self.emit_ev(v);
                return Ok((SyncDispatch::Done(Self::jresp(200,result,vec![])),rev))
            }
            let model=action=="model";
            if model && !s.config.model_open(cid) {
                let other = if self.suspended("template") { "A 自行撰寫" } else { "A 自行撰寫或 C 固定範本" };
                return Err(err(409, "MODEL_CLOSED", format!("這一床目前沒有開放 B 本機模型。請改選 {other}，要調整開放範圍請洽教學管理者。")));
            }
            let action=if model {"generate"} else {action};
            let before = s.cases[cid.idx()].clone();
            // 帶入本床原文只用在空稿。頁面開著時可能已經自動存過字，以工作站目前的稿件為準。
            // 帶入的原文和 C 是同一套規則組成的，C 停用時不能從這裡繞過去。
            if payload.only_empty {
                if matches!(before.details.round.engine.as_str(), "" | "manual") { return Err(err(422, "WORKFLOW", "選 A 自行撰寫的床不能一次帶入原文，以免影響人工計時。請用各欄的「加入來源」。")); }
                if !isbar::blank(&before.draft) { return Err(err(422, "WORKFLOW", "五欄已經有內容，沒有覆蓋。要改帶本床原文，請先按「清空草稿」。")); }
                if self.suspended("template") { return Err(err(409, "SUSPENDED", "固定範本已停用，這裡的原文由同一套規則整理，暫時不能帶入。請對照右側來源自行撰寫。")); }
            }
            if action == "approve" && before.phase == Phase::Review && !before.manual && !before.details.round.engine.is_empty() {
                if let Err(problem) = database::allowed(&self.data_dir,&before.details.round) {
                    // 讀不到資料庫不是停用，照原本的錯誤回報。
                    return Err(if problem.status == 409 { self.refuse(s, cid, user, problem) } else { problem });
                }
            }
            // 帶入的原文和 C 是同一套規則。C 停用後，一個字都沒改的稿不能從人工稿這條路發布。
            if action == "approve" && before.phase == Phase::Review && before.manual && !matches!(before.details.round.engine.as_str(), "" | "manual") && before.details.round.took_source() != Some(false)
                && render::untouched_fill(cid, &before, &before.draft) && self.suspended("template") {
                return Err(self.refuse(s, cid, user, err(409, "SUSPENDED", database::FILL_HELD)));
            }
            if action == "revise" && before.phase != Phase::Receive { return Err(err(422, "WORKFLOW", "接班者只能退回已發布、待承接的稿件。")); }
            let (mut side_ids, mut aborted) = (Vec::new(), Vec::new());
            let mut next = if let Some(sub) = action.strip_prefix("timer:") {
                let (mut n, at) = (TimerLogic::control(&before, sub, now_ms)?, ISO8601::format_stamp(now_ms));
                let lbl = match sub { "start" => "開始交班計時", "pause" => "暫停交班計時", "resume" => "繼續交班計時", _ => "" };
                n.events.push(AuditEvent { at: at.clone(), role: B(user.display_name()), label: B(lbl), detail: B(""), actor: Some(user.actor_ref()) });
                if sub == "start" { n.details.timer_gap = false; }
                if sub != "pause" { for o in CaseId::ALL { if o != cid && TimerLogic::running(&s.cases[o.idx()]) { if let Ok(mut p) = TimerLogic::control(&s.cases[o.idx()], "pause", now_ms) { p.events.push(AuditEvent { at: at.clone(), role: B(user.display_name()), label: B("切換床位，暫停計時"), detail: B(""), actor: Some(user.actor_ref()) }); s.cases[o.idx()] = p; side_ids.push(o); } } } } n
            } else {
                let applied = if action == "checks" {
                    let on = payload.key.as_deref().unwrap_or("");
                    ReviewKey::ALL.iter().try_fold(before.clone(), |case, k| {
                        let one = ActionPayload { key: Some(k.as_str().into()), checked: Some(on.split(' ').any(|name| name == k.as_str())), ..Default::default() };
                        Workflow::apply(&case, cid, "check", &one, true, now_ms)
                    })
                } else {
                    Workflow::apply(&before, cid, action, &payload, true, now_ms)
                };
                if action == "approve" && before.phase == Phase::Review {
                    if let Err(problem) = applied {
                        return Err(if problem.status == 422 { self.refuse(s, cid, user, problem) } else { problem });
                    }
                }
                Self::annotate(&before, TimerLogic::after_workflow(&before, applied?, action)?, action, &payload, user)
            };
            // 記下這份人工稿用過固定範本的規則。範本出錯停用時，這份也要一起查。
            if payload.only_empty && render::untouched_fill(cid, &before, &next.draft) { next.details.round.filled = generation::RULES.into(); }
            if action == "edit" && before.draft == next.draft && before.sources.len() == next.sources.len() && before.phase == next.phase { return Ok((SyncDispatch::Done(self.cached_noop(&mut s, cid, rev, user, 0)), rev)); }
            if action == "read" && before.read && before.sources.len() == next.sources.len() { return Ok((SyncDispatch::Done(self.cached_noop(&mut s, cid, rev, user, 1)), rev)); }
            let fx = Workflow::fixtures().fixture(cid);
            if action=="manual" && before.phase==Phase::Review && !before.details.round.id.is_empty() {
                if !before.manual {next.details.round.status="fallback".into();}
            } else if matches!(action, "manual" | "generate") {
                let mode=if action=="manual" {"manual"} else if model {"model"} else {"template"};
                next.details.round=generation::round(mode);
                next.details.round.unattended=payload.unattended && action=="generate";
                if action=="generate" && next.manual {
                    next.details.round.status="timeout".into();
                } else if action=="manual" {
                    next.details.round.status="manual".into();
                }
            }
            if action == "generate" && !next.manual {
                database::allowed(&self.data_dir,&next.details.round)?;
                if s.generating.contains_key(&cid) { return Err(err(409, "IN_PROGRESS", "這床已有草稿正在產生，完成後會更新畫面。")); } let tok = AbortToken::new(); s.generating.insert(cid, Arc::clone(&tok)); return Ok((SyncDispatch::AsyncGen { fx, draft_base: next, tok, user, rev }, rev)); }
            if action == "manual" || (action == "generate" && fx.scenario == ScenarioKind::Timeout) { next.generation = Some(Arc::new(GenerationInfo { engine: B(if action == "manual" { "manual" } else { "demo-timeout" }), at: None, reason: (action != "manual").then(|| "模擬起草超過 60 秒".into()), execution_id: None })); }
            if action == "approve" { if let (Some(g), Some(lv)) = (&before.generation, next.versions.last_mut()) { lv.generation = Some(Arc::clone(g)); } }
            if let Some(t) = s.generating.remove(&cid) { aborted.push(t); } for &c in &side_ids { s.revisions[c.idx()] += 1; if let Some(t) = s.generating.remove(&c) { aborted.push(t); } }
            s.cases[cid.idx()] = next; s.revisions[cid.idx()] += 1; s.pristine = false; let nr = s.revisions[cid.idx()]; let mut ch = side_ids.clone(); ch.push(cid); let ver = if matches!(action, "edit" | "check" | "checks") { self.commit_edit(&mut s, &ch, cid, user, now_ms)? } else { self.commit(&mut s, &ch)? };
            if matches!(action,"timer:start"|"timer:resume"){s.timer_owner=Self::tok(req.cookie,portal).map(str::to_owned);s.timer_left=None;}
            if !s.cases.iter().any(TimerLogic::running){s.timer_owner=None;}
            (SyncDispatch::Done(Self::jresp(200, self.action_json(cid, nr, user, &side_ids, &mut s), Vec::new())), aborted, Some(ver), nr)
        };
        if let Some(v) = ev_ver { self.finish_mut(aborted, v); } Ok((disp, next_rev))
    }
    /// 這個起草方式是不是由管理者停用了。讀不到資料庫不算停用，後面的動作會照原本的錯誤回報。
    fn suspended(&self, mode: &str) -> bool {
        matches!(database::allowed(&self.data_dir, &generation::round(mode)), Err(problem) if problem.status == 409)
    }
    /// 擋下發布並留紀錄。代號分成有沒有寫成功，畫面才說得準。其他開著的頁面也跟著更新。
    fn refuse(&self, mut s: std::sync::MutexGuard<'_, EngineState>, cid: CaseId, user: Role, mut problem: AppError) -> AppError {
        let logged = self.log_blocked(&mut s, cid, user, &problem.message);
        drop(s);
        problem.code = if logged.is_some() { "BLOCKED" } else { "BLOCKED_UNLOGGED" };
        if let Some(ver) = logged { self.emit_ev(ver); }
        problem
    }
    /// 被擋下的發布也要查得到：時間、床號、操作者、原因，以及改前改後。修訂號不變，使用者可直接改稿重送。
    /// 有寫進資料庫才傳回新的狀態版號，畫面才不會說成已經留下紀錄。
    fn log_blocked(&self, s: &mut EngineState, cid: CaseId, user: Role, reason: &str) -> Option<usize> {
        let case = &s.cases[cid.idx()];
        // 原因只寫代號時，補上每個代號的全文，回查時才知道是哪一筆。
        let listed = crate::clinical::pending(cid, case).into_iter().filter(|item| item.split('　').next().is_some_and(|code| reason.contains(code)));
        let mut detail = std::iter::once(reason.to_owned()).chain(listed).collect::<Vec<_>>().join("\n");
        // 有起草稿就和起草稿比。人工稿改和上一版發布稿比。
        let drafted = case.initial_generated_draft.as_ref().filter(|_| !case.manual).map(|first| first.text.as_str());
        let base = drafted.or_else(|| case.versions.last().map(|v| v.text.as_str()));
        if let Some(base) = base {
            if drafted.is_none() { detail.push_str(&format!("\n和第 {} 版發布稿比較", case.versions.len())); }
            // 只差空行或行尾空白的欄不列。
            let lines = |a: &str| a.lines().map(|l| l.trim_end().to_owned()).filter(|l| !l.is_empty()).collect::<Vec<_>>();
            for (field, old, new) in crate::clinical::compare(base, &case.draft) {
                let (old, new) = (lines(&old), lines(&new));
                if old == new { continue; }
                // 只留有變動的那幾行，回查時一眼看得到改了哪裡。重複貼上或調換順序時看不出差異，就留整欄。
                let only = |a: &[String], b: &[String]| {
                    // 同樣的行一對一抵掉，多出來的那一行才會留下。
                    let mut left: Vec<&String> = b.iter().collect();
                    let kept = a.iter().filter(|line| match left.iter().position(|x| x == line) { Some(at) => { left.swap_remove(at); false } None => true });
                    kept.cloned().collect::<Vec<_>>().join("　")
                };
                let (mut before, mut after) = (only(&old, &new), only(&new, &old));
                if before.is_empty() && after.is_empty() { (before, after) = (old.join("　"), new.join("　")); }
                let shown = |text: String| if text.is_empty() { "（無）".to_owned() } else { text };
                detail.push_str(&format!("\n{field} 欄改前　{}\n{field} 欄改後　{}", shown(before), shown(after)));
            }
        } else if let Some(parts) = isbar::parse(&case.draft) {
            // 第一次人工撰寫沒有基準可比，五欄送出的內容都留。
            detail.push_str("\n人工稿，沒有起草稿可比");
            for (part, spec) in parts.iter().zip(&isbar::SECTIONS).filter(|(part, _)| !part.trim().is_empty()) {
                detail.push_str(&format!("\n{} 欄送出的內容　{}", spec.code, part.lines().collect::<Vec<_>>().join("　")));
            }
        }
        // 姓名和號碼都遮掉，看起來像電話的也算。每一輪都會少掉一些字，所以一定會停。
        loop {
            let masked = crate::clinical::personal_all(&detail).iter().fold(detail.clone(), |text, hit| text.replace(hit.as_str(), "〔已遮蔽〕"));
            if masked == detail { break; }
            detail = masked;
        }
        let entry = AuditEvent { at: ISO8601::now_stamp(), role: B(user.display_name()), label: B(crate::BLOCKED), detail: O(detail), actor: Some(user.actor_ref()) };
        s.cases[cid.idx()].events.push(entry);
        self.commit(s, &[cid]).map_err(|problem| eprintln!("未能留下擋下紀錄：{}", problem.message)).ok()
    }
    fn parse_payload(action: &str, user: Role, p_obj: &Json) -> Result<ActionPayload, AppError> {
        let allowed: &[&str] = match action { "approve" => &["staffId","reviewNote"], "accept"=> &["staffId"], "edit" | "revise" | "recall" => &["text"], "ask" => &["text","key"], "track"|"receiveTask"=> &["id","result","key","due","shift","dueDate","backupShift"], "questionDecision" => &["id","key","text","due","shift","dueDate","backupShift"], "answer"|"questionRelease" => &["id", "text"], "complete" => &["id", "result"], "check" => &["key", "checked"], "generate" | "model" | "manual"|"nextRound" => &["confirmed"], _ => &[] };
        if p_obj.as_obj().unwrap().iter().any(|(k, _)| !allowed.contains(&k.as_str())) { return Err(bad(EXTRA_ERR)); }
        let mut p = ActionPayload::default();
        if matches!(action, "approve" | "accept") { p.staff_id = Some(Self::check_staff_id(p_obj.jstr("staffId").unwrap_or(""), user)?); p.text = p_obj.jstr("reviewNote").map(|s|s.chars().take(2000).collect()); return Ok(p); }
        for &k in allowed {
            if p_obj.get(k).is_none() && (action=="revise" || (action=="ask" && k=="key") || matches!(k,"dueDate"|"backupShift") || (matches!(action,"receiveTask"|"questionDecision") && matches!(k,"due"|"shift"))) {continue}
            if matches!(k, "checked" | "confirmed") { if let Some(v) = p_obj.get(k) { let b = v.as_bool().ok_or_else(|| bad("確認欄位格式不符。"))?; if k == "checked" { p.checked = Some(b); } else { p.confirmed = Some(b); } } }
            else {
                // 說明和結果交給工作流程計算整理後的字數，表單和 API 才會收到相同提示。
                let lim = if action == "edit" { 65536 } else { 12000 };
                let note = action != "edit" && matches!(k, "text" | "result");
                let sv = p_obj.jstr(k).filter(|s| note || s.len() <= lim || s.chars().count() <= lim).ok_or_else(|| bad(BAD_TXT))?;
                match k { "text" => p.text = Some(sv.into()), "key" => p.key = Some(sv.into()), "id" => p.id = Some(sv.into()), "result" => p.result = Some(sv.into()), "dueDate"=>p.due_date=Some(sv.into()),"backupShift"=>p.backup_shift=Some(sv.into()),"due"=>p.due=Some(sv.into()), "shift"=>p.shift=Some(sv.into()), _ => {} }
            }
        }
        Ok(p)
    }
    fn action_json(&self, cid: CaseId, rev: i64, role: Role, side_ids: &[CaseId], state: &mut EngineState) -> Vec<u8> {
        let idx = cid.idx();
        let (main_own, main_ref): (Vec<u8>, &[u8]) = if role==Role::Outgoing || (role==Role::Admin && state.cases[idx].details.intake.is_none()) { (Vec::new(), &state.case_json[idx]) } else if role == Role::Incoming { if state.incoming_case_json[idx].is_none() { state.incoming_case_json[idx] = Some(Self::view(&state.cases[idx], Role::Incoming, None)); } (Vec::new(), state.incoming_case_json[idx].as_ref().unwrap()) } else { (Self::limited_view(&state.cases[idx],role), &[]) };
        let ms = if main_own.is_empty() { main_ref } else { &main_own };
        let mut w = JsonWriter::with_capacity(ms.len() + if side_ids.is_empty() { 48 } else { 512 });
        w.raw("{\"item\":"); w.raw_bytes(ms); w.raw(",\"revision\":"); w.int(rev); w.raw(",\"sideEffects\":{");
        for (i, &sc) in side_ids.iter().enumerate() { if i > 0 { w.byte(b','); } w.str(sc.as_str()); w.raw(":{\"item\":"); if role==Role::Outgoing || (role==Role::Admin && state.cases[sc.idx()].details.intake.is_none()) { w.raw_bytes(&state.case_json[sc.idx()]); } else { w.raw_bytes(&Self::limited_view(&state.cases[sc.idx()],role)); } w.raw(",\"revision\":"); w.int(state.revisions[sc.idx()]); w.byte(b'}'); }
        w.raw("}}"); w.buf
    }
    fn annotate(before: &CaseState, mut next: CaseState, action: &str, payload: &ActionPayload, user: Role) -> CaseState {
        let actor = user.actor_ref();
        for ev in next.events.make_mut_slice().iter_mut().skip(before.events.len()) { ev.actor = Some(actor.clone()); if action == "revise" && ev.label == "退回草稿修訂" { ev.role = B("接班護理師"); } }
        match action {
            "approve" if !next.versions.is_empty() => next.versions.last_mut().unwrap().approved_by = Some(actor), "updateSource" | "revise" => { next.accepted_by = None; next.accepted_at = None; }
            "accept" if !next.versions.is_empty() => { let at = next.events.last().map(|e| e.at.clone()).unwrap_or_else(ISO8601::now_stamp); let lv = next.versions.last_mut().unwrap(); lv.accepted_by = Some(actor.clone()); lv.accepted_at = Some(at.clone()); next.accepted_by = Some(actor); next.accepted_at = Some(at); }
            "complete" => for t in next.tasks.to_mut().iter_mut() { if Some(t.id.as_ref()) == payload.id.as_deref() { t.completed_by = Some(actor.clone()); } },
            "ask" if !next.questions.is_empty() => next.questions.last_mut().unwrap().asked_by = Some(actor), "answer" => for q in &mut next.questions { if Some(q.id.as_str()) == payload.id.as_deref() { q.answered_by = Some(actor.clone()); } },
            "edit" if before.draft != next.draft => next.last_edited_by = Some(actor), "check" | "checks" => next.last_reviewed_by = Some(actor), _ => {}
        }
        next
    }
}


fn parse_query(search: &str) -> Vec<(String, String)> { parse_query_bytes(search.strip_prefix('?').unwrap_or(search).as_bytes()) }
fn parse_query_bytes(bytes: &[u8]) -> Vec<(String, String)> { bytes.split(|&b| b == b'&').filter(|p| !p.is_empty()).map(|pair| { let mut it = pair.splitn(2, |&b| b == b'='); (percent_decode(it.next().unwrap_or(&[])), percent_decode(it.next().unwrap_or(&[]))) }).collect() }
fn percent_decode(b: &[u8]) -> String {
    let hex = |c: u8| match c { b'0'..=b'9' => Some(c - b'0'), b'A'..=b'F' => Some(c - b'A' + 10), b'a'..=b'f' => Some(c - b'a' + 10), _ => None };
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() { if b[i] == b'+' { out.push(b' '); i += 1; } else if b[i] == b'%' && i + 2 < b.len() { if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) { out.push((h << 4) | l); i += 3; continue; } out.push(b[i]); i += 1; } else { out.push(b[i]); i += 1; } } String::from_utf8_lossy(&out).into_owned()
}
pub struct ParsedHttpFrame { pub method: String, pub url: String, pub host: String, pub origin: String, pub cookie: String, pub content_type: String, pub content_length: Option<usize>, pub if_none_match: String, pub x_handoff_role: String, pub body: Vec<u8>, pub keep_alive: bool }
impl ParsedHttpFrame { pub fn as_request(&self) -> HttpRequest<'_> { HttpRequest { method: &self.method, url: &self.url, host: &self.host, origin: &self.origin, cookie: &self.cookie, content_type: &self.content_type, content_length: self.content_length, if_none_match: &self.if_none_match, x_handoff_role: &self.x_handoff_role, body: &self.body } } }
pub fn parse_http_frame(buf: &mut Vec<u8>) -> Result<Option<ParsedHttpFrame>, u16> {
    const MAX_HDR: usize = 16 * 1024; const MAX_BODY: usize = 8_000_000;
    let Some(hdr_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { return if buf.len() > MAX_HDR { Err(431) } else { Ok(None) }; };
    if hdr_end > MAX_HDR { return Err(431); } let bs = hdr_end + 4;
    let mut lines = std::str::from_utf8(&buf[..hdr_end]).map_err(|_| 400u16)?.split("\r\n"); let mut parts = lines.next().ok_or(400u16)?.split(' ');
    let (method, url, ver) = (parts.next().filter(|s| !s.is_empty()).ok_or(400u16)?.to_owned(), parts.next().filter(|s| !s.is_empty()).ok_or(400u16)?.to_owned(), parts.next().ok_or(400u16)?);
    if parts.next().is_some() || !ver.starts_with("HTTP/1.") { return Err(400); }
    let (mut host, mut origin, mut cookie, mut ct, mut inm, mut xhr, mut conn) = Default::default(); let (mut cl, mut seen_cl, mut chunked) = (None, false, false);
    for line in lines {
        let (k, v) = line.split_once(':').ok_or(400u16)?; let (kl, vv) = (k.trim(), v.trim()); if kl.is_empty() || kl.bytes().any(|b| b <= b' ') { return Err(400); }
        let eq = |a: &str| kl.eq_ignore_ascii_case(a);
        if eq("host") { host = vv.into(); } else if eq("origin") { origin = vv.into(); } else if eq("cookie") { cookie = vv.into(); } else if eq("content-type") { ct = vv.into(); } else if eq("if-none-match") { inm = vv.into(); } else if eq("x-handoff-role") { xhr = vv.into(); } else if eq("connection") { conn = vv.to_ascii_lowercase(); }
        else if eq("content-length") { if seen_cl || vv.is_empty() || !vv.bytes().all(|b| b.is_ascii_digit()) { return Err(400); } seen_cl = true; let n: usize = vv.parse().map_err(|_| 413u16)?; if n > MAX_BODY { return Err(413); } cl = Some(n); }
        else if eq("transfer-encoding") { if vv.to_ascii_lowercase().contains("chunked") { chunked = true; } else { return Err(400); } }
    }
    if chunked && seen_cl { return Err(400); }
    let keep_alive = if ver == "HTTP/1.0" { conn == "keep-alive" } else { conn != "close" };
    let body = if chunked {
        let (mut pos, mut out) = (bs, Vec::new()); loop {
            let Some(rel) = buf[pos..].windows(2).position(|w| w == b"\r\n") else { return Ok(None) };
            let sh = std::str::from_utf8(&buf[pos..pos + rel]).map_err(|_| 400u16)?.split(';').next().unwrap_or("").trim(); if sh.is_empty() { return Err(400); }
            let sz = usize::from_str_radix(sh, 16).map_err(|_| 400u16)?; pos += rel + 2;
            if sz == 0 { if buf.len() < pos + 2 { return Ok(None); } if &buf[pos..pos + 2] != b"\r\n" { return Err(400); } buf.drain(..pos + 2); break; }
            if out.len().saturating_add(sz) > MAX_BODY { return Err(413); } if buf.len() < pos + sz + 2 { return Ok(None); } if &buf[pos + sz..pos + sz + 2] != b"\r\n" { return Err(400); } out.extend_from_slice(&buf[pos..pos + sz]); pos += sz + 2;
        } out
    } else if let Some(n) = cl.filter(|&n| n > 0) { if buf.len() < bs + n { return Ok(None); } let b = buf[bs..bs + n].to_vec(); buf.drain(..bs + n); b } else { buf.drain(..bs); Vec::new() };
    Ok(Some(ParsedHttpFrame { method, url, host, origin, cookie, content_type: ct, content_length: cl, if_none_match: inm, x_handoff_role: xhr, body, keep_alive }))
}
pub fn frame_response(resp: &HttpResponse, keep_alive: bool) -> Cow<'_, [u8]> {
    match resp {
        HttpResponse::Cached { status: 304, cached, .. } if keep_alive && !cached.http304.is_empty() => B(&cached.http304),
        HttpResponse::Cached { status: 200, cached, head_only: false } if keep_alive => B(&cached.http200),
        _ => { let hs = match resp { HttpResponse::Cached { status: 304, cached, .. } => &cached.headers304, HttpResponse::Cached { cached, .. } => &cached.headers200, HttpResponse::Dynamic { headers, .. } => headers }; O(http_bytes(resp.status(), hs, !keep_alive && !matches!(resp, HttpResponse::Dynamic { is_sse: true, .. }), resp.body())) }
    }
}
pub fn url_encode(s: &str) -> String { const H: &[u8; 16] = b"0123456789ABCDEF"; let mut out = String::with_capacity(s.len()); for &b in s.as_bytes() { if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { out.push(b as char); } else if b == b' ' { out.push('+'); } else { out.extend(['%', H[(b >> 4) as usize] as char, H[(b & 0xF) as usize] as char]); } } out }
