pub mod install;
pub mod voice_install;
pub mod audio;
pub mod backup;
pub mod reports;
pub mod governance;
pub mod assessment;
pub mod questions;
pub mod office;
pub mod safety;
pub mod database;
pub mod generation;
pub mod clinical;
pub mod engine;
pub mod eval;
pub mod isbar;
pub mod json;
pub mod render;
pub mod intake;
pub mod golden;
pub mod workflow;

use std::{borrow::Cow, cmp::Ordering, fmt, ops::Deref, sync::{Arc, Mutex}, time::{SystemTime, UNIX_EPOCH}};

pub type Str = Cow<'static, str>;

#[derive(Clone, Debug)] pub struct Stamp(StampInner);
#[derive(Clone, Debug)] enum StampInner { Inline { len: u8, buf: [u8; 30] }, Static(&'static str), Heap(Box<str>) }
impl Stamp {
    pub const fn from_static(s: &'static str) -> Self { Self(StampInner::Static(s)) }
    pub fn from_str(s: &str) -> Self {
        let b = s.as_bytes();
        if b.len() <= 30 { let mut buf = [0u8; 30]; buf[..b.len()].copy_from_slice(b); Self(StampInner::Inline { len: b.len() as u8, buf }) } else { Self(StampInner::Heap(s.into())) }
    }
    pub fn as_str(&self) -> &str { match &self.0 { StampInner::Inline { len, buf } => std::str::from_utf8(&buf[..*len as usize]).unwrap_or(""), StampInner::Static(s) => s, StampInner::Heap(s) => s } }
}
impl Deref for Stamp { type Target = str; fn deref(&self) -> &str { self.as_str() } }
impl AsRef<str> for Stamp { fn as_ref(&self) -> &str { self.as_str() } }
impl PartialEq for Stamp { fn eq(&self, o: &Self) -> bool { self.as_str() == o.as_str() } }
impl Eq for Stamp {}
impl PartialEq<str> for Stamp { fn eq(&self, o: &str) -> bool { self.as_str() == o } }
impl fmt::Display for Stamp { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.as_str()) } }
impl From<&str> for Stamp { fn from(s: &str) -> Self { Self::from_str(s) } }
impl From<String> for Stamp { fn from(s: String) -> Self { Self::from_str(&s) } }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)] #[repr(u8)]
pub enum CaseId { Demo01 = 0, Demo02, Demo03, Eval01, Eval02, Eval03, Eval04, Eval05, Eval06, Eval07, Eval08, Eval09, Eval10 }
impl CaseId {
    pub const ALL: [CaseId; 13] = [Self::Demo01, Self::Demo02, Self::Demo03, Self::Eval01, Self::Eval02, Self::Eval03, Self::Eval04, Self::Eval05, Self::Eval06, Self::Eval07, Self::Eval08, Self::Eval09, Self::Eval10];
    pub const DEMO: [CaseId; 3] = [Self::Demo01, Self::Demo02, Self::Demo03];
    pub const EVAL: [CaseId; 10] = [Self::Eval01, Self::Eval02, Self::Eval03, Self::Eval04, Self::Eval05, Self::Eval06, Self::Eval07, Self::Eval08, Self::Eval09, Self::Eval10];
    const NAMES: [&'static str; 13] = ["DEMO-01", "DEMO-02", "DEMO-03", "EVAL-01", "EVAL-02", "EVAL-03", "EVAL-04", "EVAL-05", "EVAL-06", "EVAL-07", "EVAL-08", "EVAL-09", "EVAL-10"];
    #[inline] pub const fn idx(self) -> usize { self as usize }
    #[inline] pub const fn as_str(self) -> &'static str { Self::NAMES[self as usize] }
    #[inline] pub const fn is_demo(self) -> bool { (self as usize) < 3 }
    #[inline] pub const fn is_eval(self) -> bool { (self as usize) >= 3 }
    #[inline] pub fn parse(s: &str) -> Option<Self> {
        let b = s.as_bytes(); if b.len() != 7 || b[4] != b'-' || !b[5].is_ascii_digit() || !b[6].is_ascii_digit() { return None; }
        let n = (b[5] - b'0') as usize * 10 + (b[6] - b'0') as usize;
        if &b[..4] == b"DEMO" && (1..=3).contains(&n) { Some(Self::ALL[n - 1]) } else if &b[..4] == b"EVAL" && (1..=10).contains(&n) { Some(Self::ALL[n + 2]) } else { None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] #[repr(u8)] pub enum Phase { Prepare = 0, Review, Receive, Tasks, Done }
impl Phase {
    pub const ALL: [Phase; 5] = [Self::Prepare, Self::Review, Self::Receive, Self::Tasks, Self::Done];
    #[inline] pub const fn as_str(self) -> &'static str { ["prepare", "review", "receive", "tasks", "done"][self as usize] }
    #[inline] pub fn parse(s: &str) -> Option<Self> { Self::ALL.into_iter().find(|p| p.as_str() == s) }
    #[inline] pub const fn is_published(self) -> bool { matches!(self, Self::Receive | Self::Tasks | Self::Done) }
    #[inline] pub const fn is_measurable(self) -> bool { matches!(self, Self::Prepare | Self::Review) }
    #[inline] pub const fn stage(self) -> u8 { [1, 2, 3, 4, 4][self as usize] }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] #[repr(u8)] pub enum Role { Outgoing = 0, Incoming, Executor, Admin, System }
static ROLE_ACTORS: [ActorInfo; 5] = [
    ActorInfo::new_static("outgoing", "nurse.day", "白班交班護理師", Some("RN-D01")), ActorInfo::new_static("incoming", "nurse.evening", "小夜班接班護理師", Some("RN-E01")),
    ActorInfo::new_static("executor", "nurse.task", "待辦執行護理師", None), ActorInfo::new_static("admin", "ward.admin", "病房管理員", None), ActorInfo::new_static("system", "ward.audit", "系統監看員", None),
];
impl Role {
    pub const ALL: [Role; 5] = [Self::Outgoing, Self::Incoming, Self::Executor, Self::Admin, Self::System];
    #[inline] pub const fn idx(self) -> usize { self as usize }
    #[inline] pub const fn as_str(self) -> &'static str { if let Cow::Borrowed(s) = ROLE_ACTORS[self as usize].role { s } else { "" } }
    #[inline] pub const fn portal(self) -> Portal { if (self as u8) < 3 { Portal::Front } else { Portal::Back } }
    #[inline] pub const fn username(self) -> &'static str { if let Cow::Borrowed(s) = ROLE_ACTORS[self as usize].username { s } else { "" } }
    #[inline] pub const fn display_name(self) -> &'static str { if let Cow::Borrowed(s) = ROLE_ACTORS[self as usize].name { s } else { "" } }
    #[inline] pub const fn staff_id(self) -> Option<&'static str> { match self { Self::Outgoing => Some("RN-D01"), Self::Incoming => Some("RN-E01"), _ => None } }
    #[inline] pub fn actor_ref(self) -> ActorRef { ActorRef::Static(&ROLE_ACTORS[self as usize]) }
    #[inline] pub fn parse(s: &str) -> Option<Self> { Self::ALL.into_iter().find(|r| r.as_str() == s) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] #[repr(u8)] pub enum Portal { Front = 0, Back }
impl Portal {
    pub const ALL: [Portal; 2] = [Self::Front, Self::Back];
    #[inline] pub const fn cookie_name(self) -> &'static str { if matches!(self, Self::Front) { "handoff_clinical" } else { "handoff_management" } }
    #[inline] pub const fn path(self) -> &'static str { if matches!(self, Self::Front) { "/" } else { "/admin/" } }
    #[inline] pub const fn password(self) -> &'static str { if matches!(self, Self::Front) { "WardDemo26!" } else { "WardOffice26!" } }
    #[inline] pub const fn allows_role(self, r: Role) -> bool { ((r as u8) < 3) == matches!(self, Self::Front) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] #[repr(u8)] pub enum ReviewKey { Medication = 0, Allergy, Pending, Followup }
impl ReviewKey {
    pub const ALL: [ReviewKey; 4] = [Self::Medication, Self::Allergy, Self::Pending, Self::Followup];
    #[inline] pub const fn as_str(self) -> &'static str { ["medication", "allergy", "pending", "followup"][self as usize] }
    #[inline] pub const fn label(self) -> &'static str { ["用藥變動", "過敏紀錄", "待回報結果", "追蹤安排"][self as usize] }
    #[inline] pub fn parse(s: &str) -> Option<Self> { Self::ALL.into_iter().find(|k| k.as_str() == s) }
}
/// 操作紀錄的固定標題。交班者撤回，與發布時被檢查規則擋下。
pub const RECALLED: &str = "撤回已發布稿";
/// 這一筆以前的歷程來自匯入的檔案。
pub const IMPORTED: &str = "管理員匯入舊版進度";
pub const BLOCKED: &str = "發布未通過檢查";
/// 版號留在 4.3.0，模型驗收原件才對得上。畫面修訂改用日期分辨。
pub const REVISION: &str = "2026-12-29";

#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum ScenarioKind { Standard, Conflict, Timeout }
impl ScenarioKind { pub const fn as_str(self) -> &'static str { match self { Self::Standard => "standard", Self::Conflict => "conflict", Self::Timeout => "timeout" } } }
#[derive(Clone, Debug, PartialEq, Eq)] pub struct AppError { pub status: u16, pub code: &'static str, pub message: Str }
impl AppError { pub fn new(status: u16, code: &'static str, message: impl Into<Str>) -> Self { Self { status, code, message: message.into() } } }
impl fmt::Display for AppError { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "[{} {}] {}", self.status, self.code, self.message) } }
impl std::error::Error for AppError {}

#[derive(Clone, Debug, PartialEq, Eq)] pub struct SourceField { pub label: Str, pub text: Str }
#[derive(Clone, Debug, PartialEq, Eq)] pub struct RosterInfo { pub demographics: Str, pub department: Str, pub stay: Str, pub focus: Str }
#[derive(Clone, Debug, PartialEq, Eq)] pub struct VitalItem { pub label: Str, pub unit: Option<Str>, pub value: Str }
#[derive(Clone, Debug, PartialEq, Eq)] pub struct SourceRecord { pub case_id: Str, pub id: Str, pub version: Str, pub time: Str, pub title: Str, pub text: Str, pub fields: Option<Vec<SourceField>>, pub roster: Option<RosterInfo>, pub vitals: Option<Vec<VitalItem>> }
#[derive(Clone, Debug, PartialEq, Eq)] pub struct ActorInfo { pub role: Str, pub username: Str, pub name: Str, pub staff_id: Option<Str> }
impl ActorInfo { const fn new_static(role: &'static str, username: &'static str, name: &'static str, sid: Option<&'static str>) -> Self { Self { role: Cow::Borrowed(role), username: Cow::Borrowed(username), name: Cow::Borrowed(name), staff_id: match sid { Some(s) => Some(Cow::Borrowed(s)), None => None } } } }
#[derive(Clone, Debug)] pub enum ActorRef { Static(&'static ActorInfo), Owned(Box<ActorInfo>) }
impl Deref for ActorRef { type Target = ActorInfo; fn deref(&self) -> &ActorInfo { match self { Self::Static(r) => r, Self::Owned(b) => b } } }
impl PartialEq for ActorRef { fn eq(&self, o: &Self) -> bool { **self == **o } }
impl Eq for ActorRef {}

#[derive(Clone, Debug, PartialEq, Eq)] pub struct AuditEvent { pub at: Stamp, pub role: Str, pub label: Str, pub detail: Str, pub actor: Option<ActorRef> }
#[derive(Clone, Debug, PartialEq, Eq)] pub enum EventList { Empty, One(AuditEvent), Many(Vec<AuditEvent>) }
impl EventList {
    pub fn as_slice(&self) -> &[AuditEvent] { match self { Self::Empty => &[], Self::One(e) => std::slice::from_ref(e), Self::Many(v) => v } }
    pub fn len(&self) -> usize { self.as_slice().len() }
    pub fn is_empty(&self) -> bool { matches!(self, Self::Empty) }
    pub fn iter(&self) -> std::slice::Iter<'_, AuditEvent> { self.as_slice().iter() }
    pub fn last(&self) -> Option<&AuditEvent> { self.as_slice().last() }
    pub fn push(&mut self, ev: AuditEvent) { match std::mem::replace(self, Self::Empty) { Self::Empty => *self = Self::One(ev), Self::One(p) => *self = Self::Many(vec![p, ev]), Self::Many(mut v) => { v.push(ev); *self = Self::Many(v); } } }
    pub fn last_mut(&mut self) -> Option<&mut AuditEvent> { self.make_mut_slice().last_mut() }
    pub fn retain<F: FnMut(&AuditEvent) -> bool>(&mut self, mut f: F) { match self { Self::Empty => {}, Self::One(e) => if !f(e) { *self = Self::Empty; }, Self::Many(v) => { v.retain(f); if v.is_empty() { *self = Self::Empty; } else if v.len() == 1 { *self = Self::One(v.pop().unwrap()); } } } }
    pub fn make_mut_slice(&mut self) -> &mut [AuditEvent] { match self { Self::Empty => &mut [], Self::One(e) => std::slice::from_mut(e), Self::Many(v) => v.as_mut_slice() } }
}

#[derive(Clone, Debug, PartialEq, Eq)] pub struct TaskItem { pub id: Str, pub title: Str, pub owner: Str, pub done: bool, pub result: String, pub at: String, pub completed_by: Option<ActorRef> }
#[derive(Clone, Debug, PartialEq, Eq)] pub struct QuestionItem { pub id: String, pub text: String, pub answer: String, pub version: usize, pub asked_by: Option<ActorRef>, pub answered_by: Option<ActorRef> }
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub struct HandoffTimerState { pub started_at: i64, pub segment_at: Option<i64>, pub active_ms: i64 }
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub struct TimerTiming { pub started_at: i64, pub ended_at: i64, pub active_ms: i64, pub elapsed_ms: i64 }
#[derive(Clone, Debug, PartialEq, Eq)] pub struct GenerationInfo { pub engine: Str, pub at: Option<String>, pub reason: Option<String>, pub execution_id: Option<String> }
#[derive(Clone, Debug, PartialEq, Eq)] pub struct InitialGeneratedDraft { pub text: String, pub cutoff: String, pub engine: Str, pub at: Option<String>, pub reason: Option<String>, pub execution_id: Option<String> }
#[derive(Clone, Debug, PartialEq, Eq)] pub struct VersionSnapshot { pub number: usize, pub at: Stamp, pub text: String, pub role: Str, pub references: Vec<Str>, pub sources: Vec<SourceRecord>, pub questions: Vec<QuestionItem>, pub cutoff: Str, pub manual: bool, pub approved_by: Option<ActorRef>, pub accepted_by: Option<ActorRef>, pub accepted_at: Option<Stamp>, pub generation: Option<Arc<GenerationInfo>>, pub timing: Option<TimerTiming> }
#[derive(Clone, Debug, PartialEq, Eq)] pub struct CaseState { pub details: clinical::Details, pub phase: Phase, pub resolved: bool, pub updated: bool, pub manual: bool, pub read: bool, pub sources: Cow<'static, [SourceRecord]>, pub cutoff: Str, pub draft: String, pub checks: Vec<ReviewKey>, pub versions: Vec<VersionSnapshot>, pub questions: Vec<QuestionItem>, pub events: EventList, pub tasks: Cow<'static, [TaskItem]>, pub reset_epoch: Option<String>, pub timer_reset_epoch: Option<String>, pub accepted_at: Option<Stamp>, pub profile_supplement: Option<bool>, pub handoff_timer: Option<HandoffTimerState>, pub generation: Option<Arc<GenerationInfo>>, pub initial_generated_draft: Option<Arc<InitialGeneratedDraft>>, pub last_edited_by: Option<ActorRef>, pub last_reviewed_by: Option<ActorRef>, pub accepted_by: Option<ActorRef> }
#[derive(Clone, Debug, PartialEq, Eq)] pub struct StoreDoc { pub format: i64, pub pristine: bool, pub cases: [Option<CaseState>; 13], pub revisions: [Option<i64>; 13] }
#[derive(Clone, Debug, PartialEq, Eq)] pub struct RequiredFact { pub source_id: Str, pub fact: Str }
#[derive(Clone, Debug)] pub struct CaseFixture { pub id: CaseId, pub bed: Str, pub summary: Str, pub alias: Str, pub pair: Option<usize>, pub group: Option<Str>, pub is_general: bool, pub required_count: usize, pub required: Vec<RequiredFact>, pub shift: Str, pub cutoff: Str, pub scenario: ScenarioKind, pub title: Str, pub diagnosis: Str, pub sources: &'static [SourceRecord], pub tasks: &'static [TaskItem] }

static NOW_CACHE: Mutex<(i64, [u8; 24])> = Mutex::new((-1, [0; 24]));
pub struct ISO8601;
impl ISO8601 {
    #[inline] pub fn has_non_blank(s: &str) -> bool { if s.is_ascii() { s.as_bytes().iter().any(|&c| c > 0x20) } else { s.chars().any(|c| !c.is_whitespace()) } }
    #[inline] pub fn trimmed_eq(a: &str, b: &str) -> bool { a == b || a.trim() == b.trim() }
    #[inline] pub fn now_ms() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0) }
    #[inline] pub fn format_buf(ms: i64) -> [u8; 24] {
        let (sec, rem) = (ms.div_euclid(1000), ms.rem_euclid(1000) as usize); let (z, sod) = (sec.div_euclid(86_400) + 719_468, sec.rem_euclid(86_400) as usize);
        let era = z.div_euclid(146_097); let doe = z - era * 146_097; let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); let mp = (5 * doy + 2) / 153; let d = (doy - (153 * mp + 2) / 5 + 1) as usize;
        let m = (mp + if mp < 10 { 3 } else { -9 }) as usize; let yr = (yoe + era * 400 + if m <= 2 { 1 } else { 0 }).clamp(0, 9999) as usize;
        let mut buf = [0u8; 24]; let d2 = |b: &mut [u8; 24], i: usize, v: usize| { b[i] = b'0' + (v / 10) as u8; b[i + 1] = b'0' + (v % 10) as u8; };
        d2(&mut buf, 0, yr / 100); d2(&mut buf, 2, yr % 100); buf[4] = b'-'; d2(&mut buf, 5, m); buf[7] = b'-'; d2(&mut buf, 8, d); buf[10] = b'T';
        d2(&mut buf, 11, sod / 3600); buf[13] = b':'; d2(&mut buf, 14, (sod % 3600) / 60); buf[16] = b':'; d2(&mut buf, 17, sod % 60); buf[19] = b'.';
        buf[20] = b'0' + (rem / 100) as u8; d2(&mut buf, 21, rem % 100); buf[23] = b'Z'; buf
    }
    #[inline] pub fn format_ms(ms: i64) -> String { String::from_utf8(Self::format_buf(ms).to_vec()).unwrap_or_default() }
    #[inline] pub fn format_stamp(ms: i64) -> Stamp { let mut big = [0u8; 30]; big[..24].copy_from_slice(&Self::format_buf(ms)); Stamp(StampInner::Inline { len: 24, buf: big }) }
    pub fn now_stamp() -> Stamp {
        let ms = Self::now_ms(); let mut g = NOW_CACHE.lock().unwrap_or_else(|p| p.into_inner());
        let buf = if g.0 == ms { g.1 } else { let b = Self::format_buf(ms); *g = (ms, b); b };
        let mut big = [0u8; 30]; big[..24].copy_from_slice(&buf); Stamp(StampInner::Inline { len: 24, buf: big })
    }
    pub fn now() -> String { Self::now_stamp().as_str().to_owned() }
    fn civil_ms(y: i64, mo: i64, d: i64, h: i64, mi: i64, se: i64, ms: i64, tz_ms: i64) -> Option<i64> {
        let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
        if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 59 || d > match mo { 2 => if leap { 29 } else { 28 }, 4 | 6 | 9 | 11 => 30, _ => 31 } { return None; }
        let yy = if mo <= 2 { y - 1 } else { y }; let era = yy.div_euclid(400); let yoe = yy - era * 400; let doy = (153 * (mo + if mo > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
        Some((era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468) * 86_400_000 + h * 3_600_000 + mi * 60_000 + se * 1000 + ms - tz_ms)
    }
    fn dig(s: &[u8]) -> Option<i64> { s.iter().try_fold(0i64, |v, &c| c.is_ascii_digit().then(|| v * 10 + (c - b'0') as i64)) }
    #[inline] pub fn parse_strict_ms(s: &str) -> Option<i64> {
        let b = s.as_bytes(); if b.len() != 24 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' || b[19] != b'.' || b[23] != b'Z' { return None; }
        Self::civil_ms(Self::dig(&b[0..4])?, Self::dig(&b[5..7])?, Self::dig(&b[8..10])?, Self::dig(&b[11..13])?, Self::dig(&b[14..16])?, Self::dig(&b[17..19])?, Self::dig(&b[20..23])?, 0)
    }
    #[inline] pub fn is_valid_strict(s: &str) -> bool { Self::parse_strict_ms(s).is_some() }
    pub fn parse_any_ms(s: &str) -> Option<i64> {
        if let Some(ms) = Self::parse_strict_ms(s) { return Some(ms); }
        let b = s.as_bytes(); if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't') || b[13] != b':' || b[16] != b':' { return None; }
        let (mut idx, mut frac_ms) = (19usize, 0i64);
        if b.get(idx) == Some(&b'.') {
            idx += 1; let st = idx; while b.get(idx).is_some_and(u8::is_ascii_digit) { idx += 1; } if idx == st { return None; }
            let f = &b[st..idx]; frac_ms = (f[0] - b'0') as i64 * 100 + f.get(1).map_or(0, |c| (c - b'0') as i64) * 10 + f.get(2).map_or(0, |c| (c - b'0') as i64) + i64::from(f.get(3).is_some_and(|&c| c >= b'5'));
        }
        let tz_ms = match b.get(idx).copied() {
            Some(b'Z' | b'z') => { idx += 1; 0 }
            Some(sg @ (b'+' | b'-')) => { idx += 1; if idx + 5 != b.len() || b[idx + 2] != b':' { return None; } let (th, tm) = (Self::dig(&b[idx..idx + 2])?, Self::dig(&b[idx + 3..idx + 5])?); if th > 23 || tm > 59 { return None; } idx += 5; (if sg == b'+' { 1 } else { -1 }) * (th * 3_600_000 + tm * 60_000) }
            _ => return None,
        };
        if idx != b.len() { return None; }
        Self::civil_ms(Self::dig(&b[0..4])?, Self::dig(&b[5..7])?, Self::dig(&b[8..10])?, Self::dig(&b[11..13])?, Self::dig(&b[14..16])?, Self::dig(&b[17..19])?, frac_ms, tz_ms)
    }
    #[inline] pub fn is_clock(s: &str) -> bool { let b = s.as_bytes(); b.len() == 5 && b[2] == b':' && b[0].is_ascii_digit() && b[1].is_ascii_digit() && (b'0'..=b'5').contains(&b[3]) && b[4].is_ascii_digit() && ((b[0] - b'0') * 10 + (b[1] - b'0')) < 24 }
}

pub struct TimerLogic;
impl TimerLogic {
    pub const EVENT_LABELS: [&'static str; 11] = ["管理者結束登入，暫停計時", "開始交班計時", "暫停交班計時", "繼續交班計時", "切換床位，暫停計時", "切換帳號，暫停計時", "登出時暫停計時", "登入逾期，暫停計時", "重新啟動時暫停計時", "系統停止，暫停計時", "工作站停止，暫停計時"];
    #[inline] pub fn is_timer_event(l: &str) -> bool { Self::EVENT_LABELS.contains(&l) }
    #[inline] pub fn valid_round(r: Option<HandoffTimerState>) -> Option<HandoffTimerState> { r.filter(|x| x.started_at >= 0 && x.active_ms >= 0 && x.segment_at.is_none_or(|s| s >= 0)) }
    #[inline] pub fn running(item: &CaseState) -> bool { item.phase.is_measurable() && Self::valid_round(item.handoff_timer).is_some_and(|r| r.segment_at.is_some()) }
    #[inline] pub fn totals(r: HandoffTimerState, now_ms: i64) -> (i64, i64) { let t = r.segment_at.map_or(now_ms, |s| now_ms.max(s)); let act = r.active_ms + r.segment_at.map_or(0, |s| t - s); (act, act.max(t - r.started_at)) }
    pub fn control(item: &CaseState, action: &str, now_ms: i64) -> Result<CaseState, AppError> {
        if !item.phase.is_measurable() { return Err(AppError::new(422, "WORKFLOW", "這版交班稿已發布，計時已結束。")); }
        if now_ms < 0 { return Err(AppError::new(422, "WORKFLOW", "無法取得本機時間。")); }
        let next_t = match (action, Self::valid_round(item.handoff_timer)) {
            ("start", None) => HandoffTimerState { started_at: now_ms, segment_at: Some(now_ms), active_ms: 0 },
            ("pause", Some(r)) if r.segment_at.is_some() => HandoffTimerState { started_at: r.started_at, segment_at: None, active_ms: Self::totals(r, now_ms).0 },
            ("resume", Some(r)) if r.segment_at.is_none() => HandoffTimerState { started_at: r.started_at, segment_at: Some(now_ms.max(r.started_at + r.active_ms)), active_ms: r.active_ms },
            _ => return Err(AppError::new(422, "WORKFLOW", "目前狀態無法執行這項計時操作。")),
        };
        let mut next = item.clone(); next.handoff_timer = Some(next_t); Ok(next)
    }
    pub fn after_workflow(prev: &CaseState, mut next: CaseState, action: &str) -> Result<CaseState, AppError> {
        if action != "approve" || next.versions.len() != prev.versions.len() + 1 { return Ok(next); }
        next.handoff_timer = None; let Some(r) = Self::valid_round(prev.handoff_timer) else { return Ok(next); };
        let Some(lv) = next.versions.last_mut() else { return Ok(next); };
        let raw_end = ISO8601::parse_any_ms(lv.at.as_str()).filter(|&m| m >= 0).ok_or_else(|| AppError::new(422, "WORKFLOW", "無法讀取交班稿的發布時間。"))?;
        let end = raw_end.max(r.started_at + r.active_ms).max(r.segment_at.unwrap_or(r.started_at));
        let (act, elap) = Self::totals(r, end); lv.timing = Some(TimerTiming { started_at: r.started_at, ended_at: end, active_ms: act, elapsed_ms: elap });
        if end > raw_end { let (old_at, clamped, lbl) = (lv.at.clone(), ISO8601::format_stamp(end), format!("H2 覆核並發布 v{}", lv.number)); lv.at = clamped.clone(); for ev in next.events.make_mut_slice() { if ev.label == lbl && ev.at == old_at { ev.at = clamped.clone(); } } }
        Ok(next)
    }
    pub fn without_timing(item: &CaseState) -> CaseState { let mut n = item.clone(); n.handoff_timer = None; n.events.retain(|e| !Self::is_timer_event(&e.label)); for v in &mut n.versions { v.timing = None; } n }
    pub fn duration(ms: Option<i64>) -> String {
        let Some(ms) = ms.filter(|&v| v >= 0) else { return "未計時".into(); }; let (s, h) = (ms / 1000, (ms / 1000) / 3600);
        if h > 0 { format!("{}:{:02}:{:02}", h, (s / 60) % 60, s % 60) } else { format!("{:02}:{:02}", (s / 60) % 60, s % 60) }
    }
}
pub fn only_timer_reset(prev: &CaseState, next: &CaseState) -> bool {
    if prev.reset_epoch != next.reset_epoch { return false; }
    let Some(ref nte) = next.timer_reset_epoch else { return false; }; if prev.timer_reset_epoch.as_ref() == Some(nte) { return false; }
    let (mut b, mut a) = (TimerLogic::without_timing(prev), TimerLogic::without_timing(next)); b.timer_reset_epoch = None; a.timer_reset_epoch = None; b == a
}
#[inline] pub fn cmp_ev(a: (&AuditEvent, usize), b: (&AuditEvent, usize)) -> Ordering { b.0.at.as_str().cmp(a.0.at.as_str()).then_with(|| b.1.cmp(&a.1)) }
