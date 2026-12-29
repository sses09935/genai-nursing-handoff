#![allow(dead_code)]

use handoff_core::engine::{
    DraftGenerator, DraftResult, HttpRequest, HttpResponse, HttpStreamReader, HttpStreamResponse,
    OutboundTransport, ServerEngine,
};
use handoff_core::json::Json;
use handoff_core::workflow::{self, Workflow};
use handoff_core::{AppError, CaseId, CaseState, Phase, Portal, ReviewKey, Role};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub fn workspace_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub struct TempDir(pub PathBuf);
impl TempDir {
    pub fn new(prefix: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        static SEQ: AtomicUsize = AtomicUsize::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "{}-{}-{}-{}",
            prefix,
            std::process::id(),
            id,
            nanos
        ));
        let _ = std::fs::create_dir_all(&dir);
        Self(dir)
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed ^ 0x9E37_79B9_7F4A_7C15)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn usize_range(&mut self, lo: usize, hi_incl: usize) -> usize {
        if lo >= hi_incl {
            return lo;
        }
        lo + (self.next_u64() as usize) % (hi_incl - lo + 1)
    }
    pub fn i64_range(&mut self, lo: i64, hi_incl: i64) -> i64 {
        if lo >= hi_incl {
            return lo;
        }
        let span = (hi_incl as i128 - lo as i128 + 1) as u64;
        (lo as i128 + (self.next_u64() % span) as i128) as i64
    }
    pub fn bool(&mut self) -> bool {
        (self.next_u64() & 1) == 1
    }
    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.usize_range(0, items.len() - 1)]
    }
    pub fn gen_str(&mut self, alphabet: &[char], min_len: usize, max_len: usize) -> String {
        let len = self.usize_range(min_len, max_len);
        (0..len).map(|_| *self.pick(alphabet)).collect()
    }
}

pub fn shrink_string(s: &str, pred: impl Fn(&str) -> bool) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.is_empty() {
        return String::new();
    }
    let mut cur = chars;
    let mut step = cur.len() / 2;
    while step > 0 {
        let mut shrunk = false;
        let mut i = 0;
        while i + step <= cur.len() && cur.len() > step {
            let mut next = cur.clone();
            next.drain(i..i + step);
            let st: String = next.iter().collect();
            if pred(&st) {
                cur = next;
                shrunk = true;
                break;
            }
            i += 1;
        }
        if !shrunk {
            step /= 2;
        }
    }
    cur.into_iter().collect()
}

pub fn for_all<T, G, P>(name: &str, seed: u64, rounds: usize, mut gen: G, mut prop: P)
where
    T: std::fmt::Debug,
    G: FnMut(&mut Rng, usize) -> T,
    P: FnMut(usize, &T) -> Result<(), String>,
{
    let mut rng = Rng::new(seed);
    for round in 0..rounds {
        let val = gen(&mut rng, round);
        if let Err(msg) = prop(round, &val) {
            panic!(
                "[PBT {}] failed at round {} with {:?}: {}",
                name, round, val, msg
            );
        }
    }
}

pub fn instant_draft_gen() -> DraftGenerator {
    Arc::new(|fx, _, _| DraftResult {
        draft: Workflow::compile_draft(fx, fx.sources).unwrap_or_default(),
        engine: "n8n-template".into(),
        reason: None,
        execution_id: Some("pbt-exec".into()),
    })
}

pub fn controllable_draft_gen(delay: Duration, aborted_hits: Arc<AtomicUsize>) -> DraftGenerator {
    Arc::new(move |fx, _, tok| {
        let flag = Arc::new(AtomicBool::new(false));
        let f2 = Arc::clone(&flag);
        let hits = Arc::clone(&aborted_hits);
        tok.on_abort(Box::new(move || {
            f2.store(true, Ordering::Release);
            hits.fetch_add(1, Ordering::Relaxed);
        }));
        let deadline = Instant::now() + delay;
        while Instant::now() < deadline {
            if flag.load(Ordering::Acquire) || tok.is_aborted() {
                return DraftResult {
                    draft: String::new(),
                    engine: "n8n-fallback".into(),
                    reason: Some("aborted".into()),
                    execution_id: None,
                };
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        DraftResult {
            draft: Workflow::compile_draft(fx, fx.sources).unwrap_or_default(),
            engine: "n8n-template".into(),
            reason: None,
            execution_id: Some("ctrl-exec".into()),
        }
    })
}

struct MockReader {
    chunks: std::collections::VecDeque<Vec<u8>>,
    cancelled: Arc<AtomicBool>,
    released: Arc<AtomicBool>,
}
impl HttpStreamReader for MockReader {
    fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, AppError> {
        Ok(self.chunks.pop_front())
    }
    fn cancel(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
    fn release(&mut self) {
        self.released.store(true, Ordering::Release);
    }
}

pub fn mock_transport(
    status: u16,
    chunks: Vec<Vec<u8>>,
    cancelled: Arc<AtomicBool>,
    released: Arc<AtomicBool>,
) -> OutboundTransport {
    Arc::new(move |_, _, _, _, _| {
        Ok(HttpStreamResponse {
            status,
            content_length: None,
            body: Box::new(MockReader {
                chunks: chunks.clone().into(),
                cancelled: Arc::clone(&cancelled),
                released: Arc::clone(&released),
            }),
        })
    })
}

pub fn new_engine(
    tmp: &TempDir,
    gen: Option<DraftGenerator>,
    tr: Option<OutboundTransport>,
) -> ServerEngine {
    let eng = ServerEngine::new(
        workspace_dir(),
        tmp.path(),
        18764,
        None,
        gen.or_else(|| Some(instant_draft_gen())),
        tr,
    );
    eng.init_store().expect("init_store");
    eng
}

pub fn mk_get<'a>(url: &'a str, cookie: &'a str, inm: &'a str) -> HttpRequest<'a> {
    let mut r = HttpRequest::new("GET", url, "127.0.0.1:18764");
    r.cookie = cookie;
    r.if_none_match = inm;
    r
}

pub fn mk_post<'a>(url: &'a str, cookie: &'a str, body: &'a [u8]) -> HttpRequest<'a> {
    let mut r = HttpRequest::new("POST", url, "127.0.0.1:18764");
    r.origin = "http://127.0.0.1:18764";
    r.cookie = cookie;
    r.content_type = "application/json";
    r.body = body;
    r
}

pub fn mk_form<'a>(url: &'a str, cookie: &'a str, body: &'a [u8]) -> HttpRequest<'a> {
    let mut r = HttpRequest::new("POST", url, "127.0.0.1:18764");
    r.origin = "http://127.0.0.1:18764";
    r.cookie = cookie;
    r.content_type = "application/x-www-form-urlencoded";
    r.body = body;
    r
}

pub fn login_cookie(eng: &ServerEngine, role: Role, portal: Portal) -> String {
    let path = if portal == Portal::Back {
        "/admin/api/login"
    } else {
        "/api/login"
    };
    let body = format!(
        "{{\"role\":\"{}\",\"username\":\"{}\",\"password\":\"{}\"}}",
        role.as_str(),
        role.username(),
        portal.password()
    );
    let resp = eng.handle(&mk_post(path, "", body.as_bytes()));
    assert_eq!(resp.status(), 200, "login failed for {:?}", role);
    resp.header("Set-Cookie")
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_owned()
}

pub fn post_action(
    eng: &ServerEngine,
    ck: &str,
    cid: CaseId,
    action: &str,
    payload_json: &str,
) -> HttpResponse {
    let rev = eng.get_cases_snapshot().2[cid.idx()];
    let body = format!(
        "{{\"id\":\"{}\",\"action\":\"{}\",\"revision\":{},\"payload\":{}}}",
        cid.as_str(),
        action,
        rev,
        payload_json
    );
    eng.handle(&mk_post("/api/action", ck, body.as_bytes()))
}

pub fn drive_to_phase(
    eng: &ServerEngine,
    cid: CaseId,
    target: Phase,
    out_ck: &str,
    in_ck: &str,
    ex_ck: &str,
) {
    let _ = workflow::fixtures();
    let fx = Workflow::fixtures().fixture(cid);
    if matches!(fx.scenario, handoff_core::ScenarioKind::Conflict) {
        let cur = eng.get_cases_snapshot().1[cid.idx()].clone();
        if cur.phase == Phase::Prepare && !cur.resolved {
            assert_eq!(post_action(eng, out_ck, cid, "resolve", "{}").status(), 200);
        }
    }
    if target == Phase::Prepare {
        return;
    }
    let cur = eng.get_cases_snapshot().1[cid.idx()].clone();
    if cur.phase == Phase::Prepare {
        assert_eq!(
            post_action(eng, out_ck, cid, "manual", "{\"confirmed\":true}").status(),
            200
        );
        let d = Workflow::compile_draft(fx, fx.sources).unwrap();
        let dj = Json::parse(b"\"\"").unwrap();
        let _ = dj;
        let escaped = {
            let mut w = handoff_core::json::JsonWriter::with_capacity(d.len() + 64);
            w.str(&d);
            String::from_utf8(w.buf).unwrap()
        };
        assert_eq!(
            post_action(
                eng,
                out_ck,
                cid,
                "edit",
                &format!("{{\"text\":{}}}", escaped)
            )
            .status(),
            200
        );
    }
    if target == Phase::Review {
        return;
    }
    for k in ReviewKey::ALL {
        let cur = eng.get_cases_snapshot().1[cid.idx()].clone();
        if !cur.checks.contains(&k) {
            assert_eq!(
                post_action(
                    eng,
                    out_ck,
                    cid,
                    "check",
                    &format!("{{\"key\":\"{}\",\"checked\":true}}", k.as_str())
                )
                .status(),
                200
            );
        }
    }
    assert_eq!(
        post_action(eng, out_ck, cid, "approve", "{\"staffId\":\"RN-D01\"}").status(),
        200
    );
    if target == Phase::Receive {
        return;
    }
    assert_eq!(post_action(eng, in_ck, cid, "read", "{}").status(), 200);
    assert_eq!(
        post_action(eng, in_ck, cid, "accept", "{\"staffId\":\"RN-E01\"}").status(),
        200
    );
    if target == Phase::Tasks {
        return;
    }
    let tasks = eng.get_cases_snapshot().1[cid.idx()].tasks.clone();
    for t in tasks.iter() {
        if !t.done {
            assert_eq!(
                post_action(
                    eng,
                    ex_ck,
                    cid,
                    "complete",
                    &format!("{{\"id\":\"{}\",\"result\":\"Completed\"}}", t.id)
                )
                .status(),
                200
            );
        }
    }
}

pub fn case_snapshot(eng: &ServerEngine, cid: CaseId) -> CaseState {
    eng.get_cases_snapshot().1[cid.idx()].clone()
}
