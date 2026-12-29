//! 稽核紀錄：誰、什麼時候、對什麼做了什麼、有沒有成功。
//!
//! 只增不改。清除床位、開始下一輪或還原進度時，床位自己的歷程會跟著變，這裡的紀錄都還在。
//! 每一筆帶著前一筆算出來的雜湊，中間被改過或少一筆，核對時就看得出來。
//! 只記床號、版次和動作，不記交班內容、輸入的密碼或打錯的帳號。
use crate::{
    database::{self, Result},
    CaseState, Role, ISO8601,
};
use rusqlite::{params, types::Value as Sql, Connection, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::Path;

/// 事件分類。篩選、顏色和匯出都用這一份。
pub const KINDS: [(&str, &str); 9] = [
    ("signin", "登入與登出"),
    ("handoff", "交班流程"),
    ("view", "查閱床位"),
    ("ai", "起草與版本"),
    ("account", "帳號與權限"),
    ("config", "設定與公告"),
    ("data", "資料與備份"),
    ("quality", "評核與演練"),
    ("system", "系統"),
];
/// 結果。文字和圖示一起出現，不只靠顏色分辨。
pub const OUTCOMES: [(&str, &str); 3] = [("ok", "成功"), ("denied", "擋下"), ("failed", "失敗")];

pub fn kind_name(key: &str) -> &'static str {
    KINDS.iter().find(|(k, _)| *k == key).map_or("其他", |(_, v)| v)
}
pub fn outcome_name(key: &str) -> &'static str {
    OUTCOMES.iter().find(|(k, _)| *k == key).map_or("未知", |(_, v)| v)
}

/// 要寫入的一筆。`session` 是登入工作階段的短代號，同一次登入做的事對得起來。
#[derive(Clone, Copy, Debug, Default)]
pub struct Event<'a> {
    pub kind: &'a str,
    pub action: &'a str,
    pub actor: Option<Role>,
    pub session: &'a str,
    pub target: &'a str,
    pub outcome: &'a str,
    pub detail: &'a str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub seq: i64,
    pub at: String,
    pub kind: String,
    pub action: String,
    pub actor: String,
    pub role: String,
    pub session: String,
    pub target: String,
    pub outcome: String,
    pub detail: String,
    pub hash: String,
}

impl Entry {
    fn digest(&self, prev: &str) -> String {
        let mut h = Sha256::new();
        let seq = self.seq.to_string();
        for part in [
            prev, &seq, &self.at, &self.kind, &self.action, &self.actor, &self.role, &self.session,
            &self.target, &self.outcome, &self.detail,
        ] {
            h.update((part.len() as u64).to_be_bytes());
            h.update(part.as_bytes());
        }
        format!("{:x}", h.finalize())
    }
    fn read(r: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            seq: r.get(0)?,
            at: r.get(1)?,
            kind: r.get(2)?,
            action: r.get(3)?,
            actor: r.get(4)?,
            role: r.get(5)?,
            session: r.get(6)?,
            target: r.get(7)?,
            outcome: r.get(8)?,
            detail: r.get(9)?,
            hash: r.get(10)?,
        })
    }
}

const COLS: &str = "seq,at,kind,action,actor,role,session,target,outcome,detail,hash";
/// 最後一筆的編號和雜湊另外存一份。只看前後相連，刪掉最後幾筆是看不出來的。
const HEAD: &str = "office/audit-head";

/// 下一筆要接在哪一筆後面。另外存的那一份比較後面時，代表最後幾筆被刪掉了，
/// 要照它往下編，缺的號碼才留得住。只看表裡最後一筆，接著寫就會把痕跡蓋掉。
/// 另外存的那一份不見了，或比表裡還舊，也是被動過。跳過一號再接，缺口就一直看得到。
fn head(db: &Connection) -> Result<(i64, String)> {
    let last: (i64, String) = db
        .query_row("SELECT seq,hash FROM audit ORDER BY seq DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .unwrap_or_default();
    let kept = database::setting(db, HEAD)?;
    // 寫法要和自己存的一模一樣。多一個零也算被動過，不能照樣接下去。
    let kept = kept.and_then(|raw| {
        let (n, hash) = raw.split_once(':')?;
        let n = n.parse::<i64>().ok()?;
        (format!("{n}:{hash}") == raw).then(|| (n, hash.to_owned()))
    });
    Ok(match kept {
        Some(kept) if kept.0 >= last.0 => kept,
        _ if last.0 > 0 => (last.0 + 1, last.1),
        _ => last,
    })
}

/// 路由知道是誰做了什麼，寫入資料的函式不知道。先把要記的事掛在這個執行緒，
/// 寫入的交易在提交前用 `settle` 取走，兩件事就一起成功或一起失敗。
#[derive(Clone, Debug, Default)]
pub(crate) struct Waiting {
    pub kind: &'static str,
    pub action: &'static str,
    pub actor: Option<Role>,
    pub session: String,
    pub target: String,
    pub detail: String,
}
impl Waiting {
    pub(crate) fn event<'a>(&'a self, outcome: &'a str) -> Event<'a> {
        Event { kind: self.kind, action: self.action, actor: self.actor, session: &self.session, target: &self.target, outcome, detail: &self.detail }
    }
}
thread_local! {
    static WAITING: std::cell::RefCell<Option<Waiting>> = const { std::cell::RefCell::new(None) };
    /// 這個請求寫了幾筆，以及中途有沒有因為權限不足被拒絕。
    static SEEN: std::cell::Cell<(usize, bool)> = const { std::cell::Cell::new((0, false)) };
    /// 這個請求最後寫下那一筆的編號和雜湊。交易最後沒存成功時，資料庫裡找不到它。
    static SETTLED: std::cell::RefCell<Option<(i64, String)>> = const { std::cell::RefCell::new(None) };
}
/// 每個請求開始時呼叫。掛上一筆，換掉上一個請求留下來的。
pub(crate) fn attach(ev: Option<Waiting>) {
    SEEN.set((0, false));
    SETTLED.with(|slot| *slot.borrow_mut() = None);
    WAITING.with(|slot| *slot.borrow_mut() = ev);
}
/// 最後寫的那一筆真的存進去了沒有。畫面後來出錯不影響已經存下的事，不能再記一次失敗。
pub(crate) fn landed(dir: &Path) -> bool {
    let Some((seq, hash)) = SETTLED.with(|slot| slot.borrow().clone()) else { return false };
    let found = database::open(dir).and_then(|db| Ok(db.query_row("SELECT 1 FROM audit WHERE seq=? AND hash=?", params![seq, hash], |_| Ok(())).optional()?));
    matches!(found, Ok(Some(())))
}
/// 有的表單把「沒有權限」轉回原頁面，回應碼看不出來，所以在產生錯誤的地方先記住。
pub(crate) fn refused() {
    SEEN.set((SEEN.get().0, true));
}
pub(crate) fn so_far() -> (usize, bool) {
    SEEN.get()
}
/// 處理到一半才知道要記什麼時補掛上去。後面沒有寫入資料的話，呼叫的人要自己取回。
pub(crate) fn propose(ev: Waiting) {
    WAITING.with(|slot| *slot.borrow_mut() = Some(ev));
}
/// 先做別的事，例如補停計時。那些事自己會存檔，不能用掉這個請求要記的那一筆。
pub(crate) fn apart<T>(work: impl FnOnce() -> T) -> T {
    let kept = (detach(), SEEN.get(), SETTLED.with(|slot| slot.borrow().clone()));
    let out = work();
    WAITING.with(|slot| *slot.borrow_mut() = kept.0);
    SEEN.set(kept.1);
    SETTLED.with(|slot| *slot.borrow_mut() = kept.2);
    out
}
/// 還沒有任何交易取走的那一筆。
pub(crate) fn detach() -> Option<Waiting> {
    WAITING.with(|slot| slot.borrow_mut().take())
}
/// 在寫入資料的交易裡呼叫。沒有掛著的就什麼都不做。
pub(crate) fn settle(tx: &Connection) -> Result<()> {
    match detach() {
        Some(ev) => append(tx, &ev.event("ok")).map(|_| ()),
        None => Ok(()),
    }
}

/// 寫一筆。和狀態變更放在同一筆交易裡呼叫，紀錄沒寫成功，變更也不會生效。
pub fn append_at(db: &Connection, ev: &Event<'_>, at: &str) -> Result<i64> {
    let (last, prev) = head(db)?;
    let mut row = Entry {
        seq: last + 1,
        at: at.into(),
        kind: ev.kind.into(),
        action: ev.action.into(),
        actor: ev.actor.map_or("", Role::username).into(),
        role: ev.actor.map_or("", Role::as_str).into(),
        session: ev.session.into(),
        target: ev.target.into(),
        outcome: if ev.outcome.is_empty() { "ok" } else { ev.outcome }.into(),
        detail: ev.detail.chars().take(600).collect(),
        hash: String::new(),
    };
    row.hash = row.digest(&prev);
    db.execute(
        &format!("INSERT INTO audit({COLS}) VALUES(?,?,?,?,?,?,?,?,?,?,?)"),
        params![
            row.seq, row.at, row.kind, row.action, row.actor, row.role, row.session, row.target,
            row.outcome, row.detail, row.hash
        ],
    )?;
    database::save_setting(db, HEAD, &format!("{}:{}", row.seq, row.hash))?;
    let (n, no) = SEEN.get();
    SEEN.set((n + 1, no));
    SETTLED.with(|slot| *slot.borrow_mut() = Some((row.seq, row.hash)));
    Ok(row.seq)
}
pub fn append(db: &Connection, ev: &Event<'_>) -> Result<i64> {
    append_at(db, ev, &ISO8601::now())
}

/// 沒有跟著其他寫入的事件，例如登入、查閱和下載。
pub fn record(dir: &Path, ev: &Event<'_>) -> Result<()> {
    let mut db = database::open(dir)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    append(&tx, ev)?;
    tx.commit()?;
    Ok(())
}

/// 床位的一筆歷程算哪一類、有沒有成功。剛發生的和從舊版抄進來的用同一套。
fn class_of(ev: &crate::AuditEvent) -> (&'static str, &'static str) {
    let fell_back = ev.label.contains("起草失敗") || ev.label.contains("逾時");
    let outcome = if ev.label == crate::BLOCKED { "denied" } else if fell_back { "failed" } else { "ok" };
    (if fell_back || drafting(ev) { "ai" } else { "handoff" }, outcome)
}
pub(crate) fn drafting(ev: &crate::AuditEvent) -> bool {
    ["起草", "範本稿", "示範草稿", "ISBAR 原稿"].iter().any(|word| ev.label.contains(word))
}

/// 床位新增的歷程抄一份到稽核紀錄。只抄標題、床號和版次。
/// 清除和還原（`workflow` 是 false）換上的歷程都記過了，那件事由後台的動作自己記一筆。
pub(crate) fn mirror(db: &Connection, id: &str, before: Option<&CaseState>, now: &CaseState, session: &str, workflow: bool) -> Result<()> {
    let old = before.map_or(0, |c| c.events.len());
    let events = now.events.as_slice();
    let same = before.is_none_or(|c| {
        c.reset_epoch == now.reset_epoch && c.timer_reset_epoch == now.timer_reset_epoch && old <= events.len()
    });
    if !same && !workflow {
        return Ok(());
    }
    // 開始下一輪會整批換掉歷程。逐筆和前一輪比，不看時間，電腦時間調過也不會漏。
    let known = |ev: &crate::AuditEvent| !same && before.is_some_and(|c| c.events.as_slice().iter().any(|o| o.at == ev.at && o.label == ev.label));
    let new = |ev: &&crate::AuditEvent| ev.label != "建立來源快照" && !known(ev);
    // 匯入的舊歷程說明是別人檔案裡的字，可能夾著稿件內容，只抄標題。
    // 第一次開啟舊版資料夾時整批是舊檔案的內容，同樣只抄標題。
    let imported = if before.is_none() { events.len() } else { events.iter().skip(old).position(|ev| ev.label == crate::IMPORTED).map_or(0, |n| old + n) };
    for (n, ev) in events.iter().enumerate().skip(if same { old } else { 0 }).filter(|(_, ev)| new(ev)) {
        let actor = ev.actor.as_ref().and_then(|a| Role::parse(&a.role));
        let (kind, outcome) = class_of(ev);
        let detail = if outcome == "denied" {
            causes(&ev.detail).join("、")
        } else if n < imported {
            String::new()
        } else if drafting(ev) && !ev.detail.is_empty() {
            ev.detail.to_string()
        } else if ev.label.starts_with("H2 覆核並發布 v") {
            // 看得出這一版有沒有 AI 參與，簽發的是哪個帳號在同一列。
            let run = &now.details.round;
            match run.engine.as_str() {
                "model" if run.status == "generated" => format!("B 本機模型起草，{}", run.prompt),
                "template" if run.status == "generated" => format!("C 固定範本起草，{}", run.prompt),
                "model" | "template" if run.took_source() == Some(true) => format!("起草沒有採用，帶入本床原文後核對，{}", run.filled),
                "model" | "template" if run.initial.is_empty() => "起草沒有成功，自行撰寫".into(),
                "model" | "template" => "放棄草稿，自行撰寫".into(),
                _ => "自行撰寫".into(),
            }
        } else {
            String::new()
        };
        append_at(
            db,
            &Event {
                kind,
                action: &ev.label,
                actor,
                session: if actor.is_some() { session } else { "" },
                target: id,
                outcome,
                detail: &detail,
            },
            ev.at.as_str(),
        )?;
    }
    Ok(())
}

/// 發布被擋下的原因分成幾類，統計和篩選用。原文留在床位自己的歷程。
/// 名稱用頓號接起來存進稽核紀錄，所以名稱裡不能有頓號。
pub const CAUSES: [&str; 12] = [
    "個人資料", "起草版本停用", "過敏", "數值或時間", "左右或否定", "漏了來源內容",
    "寫了來源沒有的內容", "內容和來源不同", "引用不對", "沒有寫依據", "未完成核對", "其他",
];
/// 一次擋下可能有好幾項，每一項從「某欄」開始。引號裡是來源和稿件的原文，不能從那裡切開。
fn each_issue(reason: &str) -> Vec<&str> {
    let (mut out, mut from, mut depth) = (Vec::new(), 0, 0usize);
    for (at, c) in reason.char_indices() {
        match c {
            '「' => depth += 1,
            '」' => depth = depth.saturating_sub(1),
            ' ' if depth == 0 => {
                let next = &reason[at + 1..];
                if next.starts_with(['I', 'S', 'B', 'A', 'R']) && next[1..].starts_with(" 欄") {
                    out.push(&reason[from..at]);
                    from = at + 1;
                }
            }
            _ => {}
        }
    }
    out.push(&reason[from..]);
    out
}
/// 來源和稿件差在哪裡。先看數字，再看左右和否定。
fn compare(source: &str, draft: &str) -> &'static str {
    let clauses = |text: &str| text.split(['，', '。', '；']).map(|c| c.trim().to_owned()).collect::<Vec<_>>();
    if clauses(source).iter().any(|c| c.contains("過敏") && !draft.contains(c.as_str())) {
        return "過敏";
    }
    // 整句拿掉，只剩時間或前半句。
    let words = |text: &str| text.chars().filter(|c| ('一'..='鿿').contains(c)).count();
    if source.contains(draft.trim()) && words(source) >= words(draft) + 4 {
        return "漏了來源內容";
    }
    let numbers = |text: &str| {
        let mut all: Vec<String> = text
            .split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ':')))
            .map(|n| n.trim_matches(['.', ':']).to_owned())
            .filter(|n| !n.is_empty())
            .collect();
        all.sort();
        all
    };
    let turns = |text: &str| {
        let count = |set: &[char]| text.chars().filter(|c| set.contains(c)).count();
        [count(&['左']), count(&['右']), count(&['未', '無', '沒', '不']), count(&['已'])]
    };
    if numbers(source) != numbers(draft) {
        "數值或時間"
    } else if turns(source) != turns(draft) {
        "左右或否定"
    } else {
        "內容和來源不同"
    }
}
/// 這一項屬於哪一類。先看系統自己的說法，再比對引號裡的來源和稿件。稿件內容和舉例裡的字都不算。
fn cause(issue: &str) -> &'static str {
    let (mut said, mut source, mut draft, mut depth) = (String::new(), String::new(), String::new(), 0usize);
    for c in issue.chars() {
        let closing = c == '」' && depth > 0;
        depth -= usize::from(closing);
        if depth > 0 {
            if said.contains("稿件") { draft.push(c) } else { source.push(c) }
        } else if c != '「' && !closing {
            said.push(c);
        }
        depth += usize::from(c == '「');
    }
    while let Some(at) = said.find("例如") {
        let end = said[at..].find('。').map_or(said.len(), |n| at + n);
        said.replace_range(at..end, "");
    }
    let has = |words: &[&str]| words.iter().any(|w| said.contains(w));
    if has(&["姓名", "電話", "證號", "個資"]) {
        "個人資料"
    } else if has(&["起草版本已停用", "固定範本已停用"]) {
        "起草版本停用"
    } else if has(&["沒有更動", "代號和依據", "沒有代號", "請合成一行", "待回查清單沒有", "核對理由", "看不出查了什麼"]) {
        "沒有寫依據"
    } else if has(&["請逐項核對", "尚未填寫完整", "整理成五欄", "疑點"]) {
        "未完成核對"
    } else if has(&["過敏警示和來源不同", "寫了過敏警示", "過敏敘述"]) {
        "過敏"
    } else if has(&["稿件沒有這句", "請補回", "缺少內容", "補充紀錄"]) {
        if source.contains("過敏") { "過敏" } else { "漏了來源內容" }
    } else if has(&["意思相反", "完成狀態", "等待結果"]) {
        "左右或否定"
    } else if has(&["沒有對應到原始紀錄", "來源沒有記載", "來源沒有的數值", "要有來源才能寫", "的句子中間", "已攔截的模型回覆", "不是這一床", "另一個床號或年齡"]) {
        "寫了來源沒有的內容"
    } else if has(&["的時間寫成", "少了紀錄時間", "數值相同"]) {
        "數值或時間"
    } else if has(&["不符"]) && !source.is_empty() && !draft.is_empty() {
        compare(&source, &draft)
    } else if has(&["代碼", "方括號", "引用", "請補上對應的", "本版來源"]) {
        "引用不對"
    } else if has(&["連在一起"]) {
        "內容和來源不同"
    } else if has(&["過敏"]) {
        "過敏"
    } else if has(&["數值", "數字", "時間", "單位", "劑量"]) {
        "數值或時間"
    } else {
        "其他"
    }
}
pub fn causes(detail: &str) -> Vec<&'static str> {
    // 第一行是擋下的原因，後面附的是待回查清單和稿件改前改後。
    let found: Vec<_> = each_issue(detail.lines().next().unwrap_or_default()).into_iter().map(cause).collect();
    CAUSES.into_iter().filter(|name| found.contains(name)).collect()
}

/// 篩選條件。日期是臺灣時間的那一天。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub kind: String,
    pub outcome: String,
    pub role: String,
    pub target: String,
    pub text: String,
    pub from: String,
    pub to: String,
    /// 依哪一欄排序。空的是時間。
    pub sort: String,
    /// 由小到大。時間預設由新到舊。
    pub up: bool,
    /// 看的人不該看到別人手寫的說明。查詢也不比對那些字，免得用搜尋猜出內容。
    pub masked: bool,
}
/// 說明欄是人自己打的字，可能提到交班內容。系統監看員看得到有這件事，看不到寫了什麼。
/// 「產生示範草稿」只出現在舊版匯入的歷程，說明可能夾著稿件。
pub const HANDWRITTEN: [&str; 4] = ["完成定期檢查", "停用帳號", "恢復帳號", "產生示範草稿"];
/// 可以排序的欄位和對應的資料欄。畫面上的欄名要和這裡一致。
pub const SORTS: [(&str, &str, &str); 5] =
    [("time", "時間", "seq"), ("who", "誰", "actor"), ("what", "做了什麼", "action"), ("target", "對象", "target"), ("result", "結果", "outcome")];
/// 沒有成功的都算，包含擋下和失敗。
pub const NOT_OK: &str = "bad";

impl Filter {
    fn order(&self) -> String {
        let way = if self.up { "ASC" } else { "DESC" };
        match SORTS.iter().find(|(k, ..)| *k == self.sort) {
            Some((_, _, col)) if *col != "seq" => format!("{col} {way},seq DESC"),
            _ => format!("seq {way}"),
        }
    }
    fn sql(&self) -> (String, Vec<Sql>) {
        let (mut clause, mut args) = (Vec::new(), Vec::new());
        for (col, value) in [("kind", &self.kind), ("outcome", &self.outcome), ("role", &self.role), ("target", &self.target)] {
            if col == "outcome" && value == NOT_OK {
                clause.push("outcome<>'ok'".into());
            } else if col == "kind" && value.contains(',') {
                // 一次看兩類，例如帳號和設定。
                let parts: Vec<_> = value.split(',').collect();
                clause.push(format!("kind IN ({})", vec!["?"; parts.len()].join(",")));
                args.extend(parts.into_iter().map(|p| Sql::Text(p.into())));
            } else if col == "target" && crate::CaseId::parse(value).is_some() {
                // 一次清除或還原全部 13 床，也算動過這一床。
                clause.push("(target=? OR target='all')".into());
                args.push(Sql::Text(value.clone()));
            } else if !value.is_empty() {
                clause.push(format!("{col}=?"));
                args.push(Sql::Text(value.clone()));
            }
        }
        for (op, day, add) in [(">=", &self.from, 0), ("<", &self.to, 86_400_000)] {
            if let Some(ms) = ISO8601::parse_any_ms(&format!("{day}T00:00:00+08:00")) {
                clause.push(format!("at{op}?"));
                args.push(Sql::Text(ISO8601::format_ms(ms + add)));
            }
        }
        if !self.text.is_empty() {
            // LIKE 的萬用字元照字面比對。
            let like = format!("%{}%", self.text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
            let hide = if self.masked { format!(" AND action NOT IN ('{}')", HANDWRITTEN.join("','")) } else { String::new() };
            clause.push(format!("(action LIKE ? ESCAPE '\\' OR target LIKE ? ESCAPE '\\' OR (detail LIKE ? ESCAPE '\\'{hide}) OR actor LIKE ? ESCAPE '\\' OR session LIKE ? ESCAPE '\\')"));
            args.extend(std::iter::repeat_n(Sql::Text(like), 5));
        }
        let text = if clause.is_empty() { String::new() } else { format!(" WHERE {}", clause.join(" AND ")) };
        (text, args)
    }
}

/// 符合條件的筆數，和排序後的其中一頁。`limit` 是 -1 時全部列出。
pub fn search(db: &Connection, filter: &Filter, limit: i64, offset: i64) -> Result<(i64, Vec<Entry>)> {
    let (clause, mut args) = filter.sql();
    let total = db.query_row(&format!("SELECT count(*) FROM audit{clause}"), rusqlite::params_from_iter(&args), |r| r.get(0))?;
    args.extend([Sql::Integer(limit), Sql::Integer(offset)]);
    let mut stmt = db.prepare(&format!("SELECT {COLS} FROM audit{clause} ORDER BY {} LIMIT ? OFFSET ?", filter.order()))?;
    let mut rows = stmt.query_map(rusqlite::params_from_iter(&args), Entry::read)?.collect::<rusqlite::Result<Vec<_>>>()?;
    if filter.masked {
        for row in rows.iter_mut().filter(|r| HANDWRITTEN.contains(&r.action.as_str()) && !r.detail.is_empty()) {
            row.detail = "說明只給教學管理者看".into();
        }
    }
    Ok((total, rows))
}

/// 某一刻以後，每一類各幾筆。
pub fn tally(db: &Connection, since: &str) -> Result<Vec<(String, String, i64)>> {
    let mut stmt = db.prepare("SELECT kind,outcome,count(*) FROM audit WHERE at>=? GROUP BY kind,outcome")?;
    let rows = stmt.query_map([since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// 會記下哪些事。畫面照這張表說明，寫入的地方散在各處，由測試核對。
pub const CATALOG: [(&str, &str); 9] = [
    ("signin", "登入成功與失敗、登出、逾時自動登出、換角色、鎖定、停用帳號的嘗試"),
    ("handoff", "核對來源、覆核、發布、擋下、撤回、提問、回覆、承接、待辦追蹤與結案、計時"),
    ("view", "誰看過哪一床，同一次登入十分鐘內只記一次"),
    ("ai", "每次起草的方式、版本和耗時，停用、回測、恢復，停版追查"),
    ("account", "停用、恢復、解除鎖定、由管理者結束登入"),
    ("config", "改了哪一項設定、改前和改後，發布與撤下公告"),
    ("data", "備份、試還原、下載、清除、還原、匯入"),
    ("quality", "評分、風險登錄、演練、黃金測試、問題回報、事故登錄與改善檢視"),
    ("system", "工作站啟動與關閉、定期檢查、查看稽核紀錄"),
];
/// 最早一筆的時間。紀錄不會自動刪除。
pub fn first_at(db: &Connection) -> Result<Option<String>> {
    Ok(db.query_row("SELECT at FROM audit ORDER BY seq LIMIT 1", [], |r| r.get(0)).optional()?)
}
/// 從某一刻到現在，發布、擋下、撤回各幾次。電腦時間調回來以後，時間在未來的紀錄不算。
pub fn counts(db: &Connection, since: &str) -> Result<[i64; 3]> {
    let now = ISO8601::now();
    let one = |like: &str| -> Result<i64> {
        Ok(db.query_row("SELECT count(*) FROM audit WHERE action LIKE ? AND at>=? AND at<=?", [like, since, now.as_str()], |r| r.get(0))?)
    };
    Ok([one("H2 覆核並發布%")?, one(crate::BLOCKED)?, one(crate::RECALLED)?])
}
/// 最近的重要紀錄。查閱、一般登入和床位的例行步驟太多，不放在總覽。
/// 床位的步驟只留發布、撤回和重大疑點，沒有成功的一律留下。
pub fn notable(db: &Connection, limit: i64) -> Result<Vec<Entry>> {
    let mut stmt = db.prepare(&format!(
        "SELECT {COLS} FROM audit WHERE outcome<>'ok' OR NOT (
            kind IN ('view','signin') OR action IN ('工作站啟動','工作站關閉')
            OR (kind IN ('handoff','ai') AND target GLOB '*-[0-9][0-9]'
                AND action NOT LIKE 'H2 覆核並發布%' AND action NOT LIKE '重大疑點%' AND action<>?2)
        ) ORDER BY seq DESC LIMIT ?1"
    ))?;
    let rows = stmt.query_map(params![limit, crate::RECALLED], Entry::read)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// 核對結果。`broken` 是第一筆對不起來的編號。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chain {
    pub total: i64,
    pub broken: Option<i64>,
}
pub fn verify(db: &Connection) -> Result<Chain> {
    let mut stmt = db.prepare(&format!("SELECT {COLS} FROM audit ORDER BY seq"))?;
    let mut rows = stmt.query([])?;
    let (mut prev, mut seq) = (String::new(), 0);
    while let Some(row) = rows.next()? {
        let entry = Entry::read(row)?;
        if entry.seq != seq + 1 || entry.digest(&prev) != entry.hash {
            return Ok(Chain { total: seq, broken: Some(seq + 1) });
        }
        (prev, seq) = (entry.hash, entry.seq);
    }
    let kept = database::setting(db, HEAD)?.unwrap_or_default();
    let expected = if seq == 0 { String::new() } else { format!("{seq}:{prev}") };
    Ok(Chain { total: seq, broken: (kept != expected).then_some(seq + 1) })
}

/// 舊版的資料夾第一次開啟時，把床位歷程和版本停用紀錄抄進來，之前做過的事才查得到。
/// 全部抄完才算數，中途失敗時下次重來。
pub(crate) fn backfill(db: &Connection, cases: &[CaseState; 13]) -> Result<bool> {
    let tx = db.unchecked_transaction()?;
    let done = copy_old(&tx, cases)?;
    tx.commit()?;
    Ok(done)
}
fn copy_old(db: &Connection, cases: &[CaseState; 13]) -> Result<bool> {
    if db.query_row("SELECT count(*) FROM audit", [], |r| r.get::<_, i64>(0))? > 0 {
        return Ok(false);
    }
    let mut old: Vec<(String, usize, Event<'_>, String)> = Vec::new();
    for id in crate::CaseId::ALL {
        for ev in cases[id.idx()].events.iter().filter(|ev| ev.label != "建立來源快照") {
            let (kind, outcome) = class_of(ev);
            let detail = if outcome == "denied" { causes(&ev.detail).join("、") } else { String::new() };
            old.push((
                ev.at.to_string(),
                old.len(),
                Event {
                    kind,
                    action: &ev.label,
                    actor: ev.actor.as_ref().and_then(|a| Role::parse(&a.role)),
                    target: id.as_str(),
                    outcome,
                    ..Default::default()
                },
                detail,
            ));
        }
    }
    let mut stmt = db.prepare("SELECT stamp,engine,action FROM governance ORDER BY seq")?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (at, engine, action) in &rows {
        let action = match action.as_str() { "active" => "恢復起草版本", "tested" => "完成回測", _ => "停用起草版本" };
        old.push((at.clone(), old.len(), Event { kind: "ai", action, target: engine, ..Default::default() }, String::new()));
    }
    if old.is_empty() {
        return Ok(false);
    }
    old.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    for (at, _, ev, detail) in &old {
        append_at(db, &Event { detail, ..*ev }, at)?;
    }
    append(db, &Event { kind: "system", action: "抄入舊版歷程", detail: &format!("共 {} 筆", old.len()), ..Default::default() })?;
    Ok(true)
}
