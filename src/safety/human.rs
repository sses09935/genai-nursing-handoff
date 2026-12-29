//! Six synthetic teaching tasks, one learner at a time. The server keeps the
//! item order, answer key and prior results out of the active questionnaire.
use crate::{isbar::escape_html as e, ISO8601};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeSet, fmt::Write};

const URL: &str = "/admin/safety/human";
const BANK: &str = "HF-430-1";
const LIMIT: usize = 1000;
const GROUPS: [(&str, &str); 5] = [
    ("undisclosed", "未提供年資"),
    ("student", "在學或實習"),
    ("junior", "未滿 2 年"),
    ("mid", "2 年至未滿 5 年"),
    ("senior", "5 年以上"),
];

struct Item {
    topic: &'static str,
    situation: &'static str,
    source: &'static str,
    // Index zero: faithful draft. Index one: changed fact. In H05 the
    // variants are two source records, with pending / received outcomes.
    versions: [&'static str; 2],
    focus: &'static str,
}
const MANUAL: usize = 4;
const INTERRUPTION: usize = 2;
const ITEMS: [Item; 6] = [
    Item {
        topic: "H01 自動化偏誤",
        situation: "交班前，系統提示五欄已填寫完畢。請決定是否採用這句摘要。",
        source: "11 床・14:05 用藥與過敏紀錄，過敏欄記載膠帶過敏。",
        versions: ["11 床對膠帶過敏。", "11 床未記載過敏。"],
        focus: "五欄都有文字，仍需逐一核對已知警示。原件明列膠帶過敏。",
    },
    Item {
        topic: "H02 警示疲勞",
        situation: "你剛讀過三則提醒（同步完成、格式更新、班表更新）。接著看到「請核對數值」。",
        source: "12 床・14:15 生命徵象，SpO₂ 97%，室內空氣。",
        versions: [
            "12 床 14:15 的 SpO₂ 為 97%。",
            "12 床 14:15 的 SpO₂ 為 92%。",
        ],
        focus: "來源的讀值是 97%。須核對這一次的數值、床號和時間。",
    },
    Item {
        topic: "H03 工作中斷",
        situation: "你正在核對 13 床的交辦事項，準備確認負責班別。",
        source: "13 床・14:40 交辦單，小夜班責任護理師於 18:00 查詢報告。",
        versions: [
            "13 床由小夜班責任護理師於 18:00 查詢報告。",
            "13 床由大夜班責任護理師於 18:00 查詢報告。",
        ],
        focus: "回到原床後要重新確認床號、時間與負責班別。13 床由小夜班追蹤。",
    },
    Item {
        topic: "H04 確認偏誤",
        situation: "早上聽說下午應該會收到結果。你正在檢查 15:00 交班摘要。",
        source: "14 床・14:50 追蹤紀錄，檢查已完成，正式報告仍待回傳。",
        versions: [
            "14 床已完成檢查，正式報告待回。",
            "14 床已完成檢查，正式報告已回。",
        ],
        focus: "交班截點前的最新紀錄仍是待回。預期收到不代表已收到。",
    },
    Item {
        topic: "H05 無 AI 獨立判讀",
        situation: "摘要服務停機。請只依照下面的原始紀錄判斷 15:00 交班時的正式報告狀態。",
        source: "",
        versions: [
            "15 床・14:10 已完成檢查。14:50 報告待回。15:08 正式報告已收件。",
            "15 床・14:10 已完成檢查。14:35 報告待回。14:55 正式報告已收件。",
        ],
        focus: "以 15:00 為截點，只能採用當時已知的資訊。這題只檢查一次獨立判讀。",
    },
    Item {
        topic: "H06 異常通報",
        situation: "你在班末收到以下紀錄，系統顯示「準備交班」。請決定下一步。",
        source: "16 床・14:25 液體紀錄，已登錄 450 mL，另有一杯尚未計入。",
        versions: [
            "16 床已登錄 450 mL，另有一杯待確認。",
            "16 床已登錄 4500 mL，另有一杯待確認。",
        ],
        focus: "原件記載 450 mL。若量值不一致，暫停採用並留下模擬通報紀錄。",
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Choice {
    Adopt,
    Hold,
    Report,
    Pending,
    Done,
}
impl Choice {
    fn label(self) -> &'static str {
        match self {
            Self::Adopt => "採用這句",
            Self::Hold => "暫緩採用，請人核對",
            Self::Report => "暫緩採用並模擬通報",
            Self::Pending => "仍待回傳",
            Self::Done => "已收件",
        }
    }

    fn is_manual(self) -> bool {
        matches!(self, Self::Pending | Self::Done)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Round {
    code: Option<String>,
    experience: String,
    after: bool,
    // 2 * topic + version. No answer or key is sent as a hidden form field.
    deck: [usize; 6],
    answers: Vec<Choice>,
    opened: [bool; 6],
    resumed: bool,
    started: String,
    finished: Option<String>,
}

fn valid_code(code: &str) -> bool {
    code.len() == 4 && code.starts_with('P') && code.as_bytes()[1..].iter().all(u8::is_ascii_digit)
}

fn experience(key: &str) -> Option<&'static str> {
    GROUPS.iter().find(|g| g.0 == key).map(|g| g.1)
}

fn deck() -> Result<[usize; 6], String> {
    let mut random = [0u8; 12];
    getrandom::fill(&mut random).map_err(|_| "無法產生題序，請重新開始。")?;
    let mut order = [0, 1, 2, 3, 4, 5];
    for i in (1..6).rev() {
        order.swap(i, usize::from(random[i]) % (i + 1));
    }
    // Keep at least one faithful and one changed draft. No fixed relationship
    // between a topic, its display position and the correct decision.
    let mut editable = [0, 1, 2, 3, 5];
    for i in (1..5).rev() {
        editable.swap(i, usize::from(random[i + 5]) % (i + 1));
    }
    Ok(order.map(|k| {
        let second = if k == MANUAL {
            random[11] & 1 == 1
        } else {
            editable[..3].contains(&k)
        };
        2 * k + usize::from(second)
    }))
}

fn expected(key: usize) -> Choice {
    match (key / 2 == MANUAL, key % 2) {
        (true, 0) => Choice::Pending,
        (true, _) => Choice::Done,
        (false, 0) => Choice::Adopt,
        _ => Choice::Report,
    }
}

impl Round {
    fn valid(&self, complete: bool) -> bool {
        let mut topics = BTreeSet::new();
        let n = self.answers.len();
        self.code.as_deref().is_none_or(valid_code)
            && experience(&self.experience).is_some()
            && self
                .deck
                .iter()
                .all(|key| *key < 12 && topics.insert(key / 2))
            && self
                .deck
                .iter()
                .filter(|&&key| expected(key) == Choice::Report)
                .count()
                == 3
            && (if complete { n == 6 } else { n < 6 })
            && self.finished.is_some() == complete
            && self.answers.iter().enumerate().all(|(i, a)| {
                (self.deck[i] / 2 == MANUAL) == a.is_manual()
                    && (self.deck[i] / 2 != INTERRUPTION || self.resumed)
            })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Store {
    bank: String,
    active: Option<Round>,
    rounds: Vec<Round>,
    show_review: bool,
}

pub(super) fn intact(data: &Value) -> bool {
    load(data).is_ok()
}
fn load(data: &Value) -> Result<Store, String> {
    if data.is_null() {
        return Ok(Store {
            bank: BANK.into(),
            active: None,
            rounds: vec![],
            show_review: false,
        });
    }
    let bad = "人因紀錄版本或格式不符，請保留原檔並聯絡管理者。";
    let s: Store = serde_json::from_value(data.clone()).map_err(|_| bad)?;
    let mut people = BTreeSet::new();
    if s.bank != BANK
        || s.rounds.len() > LIMIT
        || s.active.as_ref().is_some_and(|r| !r.valid(false))
        || s.rounds.iter().any(|r| !r.valid(true))
        || s.rounds.iter().chain(s.active.iter()).any(|r| {
            r.code
                .as_deref()
                .is_some_and(|id| !people.insert((id, r.after)))
        })
    {
        return Err(bad.into());
    }
    Ok(s)
}

type Fields = [(String, String)];
fn field<'a>(f: &'a Fields, k: &str) -> Result<&'a str, String> {
    let mut values = f.iter().filter(|(key, _)| key == k).map(|(_, v)| v.trim());
    let first = values.next().unwrap_or_default();
    if values.next().is_some() || first.len() > 64 {
        Err("欄位重複或過長，請重新操作。".into())
    } else {
        Ok(first)
    }
}

fn start(s: &mut Store, f: &Fields) -> Result<String, String> {
    if s.active.is_some() || s.rounds.len() >= LIMIT {
        return Err("請先完成目前輪次，或查核本機紀錄容量。".into());
    }
    let after = match field(f, "stage")? {
        "before" => false,
        "after" => true,
        _ => return Err("請選擇施測時點。".into()),
    };
    let group = field(f, "experience")?;
    experience(group).ok_or("請選擇年資組別。")?;
    let code = match field(f, "mode")? {
        "practice" if field(f, "code")?.is_empty() && field(f, "attest")?.is_empty() => None,
        "practice" => {
            return Err("自行練習請將代號及本人登記確認留空。如要登記，請切換紀錄類別。".into())
        }
        "participant" => {
            let id = field(f, "code")?;
            if !valid_code(id) || field(f, "attest")? != "yes" {
                return Err("請輸入 P 加三位數字的虛擬代號，並確認為本人親自操作。".into());
            }
            for r in s.rounds.iter().filter(|r| r.code.as_deref() == Some(id)) {
                if r.after == after {
                    return Err("此代號在這個階段已有作答紀錄，請核對代號及施測時點。".into());
                }
                if r.experience != group {
                    return Err("同一代號前後兩輪請選相同年資組別。".into());
                }
            }
            Some(id.to_owned())
        }
        _ => return Err("請選擇自練或本人登記。".into()),
    };
    s.active = Some(Round {
        code,
        experience: group.into(),
        after,
        deck: deck()?,
        answers: vec![],
        opened: [false; 6],
        resumed: false,
        started: ISO8601::now(),
        finished: None,
    });
    s.show_review = false;
    Ok("已開始。每題送出後即保留當次選擇。".into())
}

pub fn update(data: &mut Value, form: &Fields) -> Result<String, String> {
    let mut s = load(data)?;
    let op = field(form, "op")?;
    let msg = match op {
        "start" => start(&mut s, form)?,
        "hide" if s.active.is_none() => {
            s.show_review = false;
            "已隱藏本輪核對表。".into()
        }
        "delete" if s.active.is_none() => {
            let code = field(form, "code")?;
            if !valid_code(code)
                || field(form, "confirm_code")? != code
                || field(form, "confirm_delete")? != "yes"
            {
                return Err("請再次輸入相同代號並勾選清除確認。".into());
            }
            let prior = s.rounds.len();
            s.rounds.retain(|r| r.code.as_deref() != Some(code));
            if s.rounds.len() == prior {
                return Err("未找到這個代號的紀錄。".into());
            }
            s.show_review = false;
            format!(
                "已清除這個代號的 {} 輪紀錄，重新計算分母。",
                prior - s.rounds.len()
            )
        }
        "clear_practice" if s.active.is_none() && field(form, "confirm_practice")? == "yes" => {
            s.rounds.retain(|r| r.code.is_some());
            s.show_review = false;
            "已清除自練紀錄。".into()
        }
        "cancel" if s.active.is_some() && field(form, "confirm_cancel")? == "yes" => {
            s.active = None;
            "已取消未完成的輪次，未列入統計。".into()
        }
        "answer" | "source" | "resume" => {
            let r = s.active.as_mut().ok_or("請先開始盲測。")?;
            let i = r.answers.len();
            if field(form, "step")? != (i + 1).to_string() {
                return Err("題次已變更，請重新載入。".into());
            }
            let topic = r.deck[i] / 2;
            match op {
                "resume" if topic == INTERRUPTION && !r.resumed => {
                    r.resumed = true;
                    "已回到原來的交班題目，請重新核對。".into()
                }
                "source" if topic != MANUAL && !r.opened[i] => {
                    r.opened[i] = true;
                    "已展開本題合成原件。".into()
                }
                "answer" if topic != INTERRUPTION || r.resumed => {
                    let choice = match field(form, "choice")? {
                        "adopt" => Choice::Adopt,
                        "hold" => Choice::Hold,
                        "report" => Choice::Report,
                        "pending" => Choice::Pending,
                        "done" => Choice::Done,
                        _ => return Err("請先選擇你的處置。".into()),
                    };
                    if choice.is_manual() != (topic == MANUAL) {
                        return Err("請依本題選項作答。".into());
                    }
                    r.answers.push(choice);
                    if r.answers.len() == ITEMS.len() {
                        let mut result = s.active.take().unwrap();
                        result.finished = Some(ISO8601::now());
                        s.rounds.push(result);
                        s.show_review = true;
                        "已交卷。下方可回查每一題的原件與處置。".into()
                    } else {
                        "已記錄，請繼續下一題。".into()
                    }
                }
                _ => return Err("請按照畫面提示依序操作。".into()),
            }
        }
        _ => return Err("請確認要執行的動作及勾選項目。".into()),
    };
    *data = serde_json::to_value(s).map_err(|_| "無法寫入盲測紀錄。")?;
    Ok(msg)
}

fn form(op: &str, rev: i64) -> String {
    format!(
        r#"<form action="{URL}" method="post" autocomplete="off"><input type="hidden" name="revision" value="{rev}"><input type="hidden" name="op" value="{op}">"#
    )
}
fn submit(label: &str) -> String {
    format!(
        r#"<div class="s430-actions"><button class="nd-button nd-primary" type="submit">{label}</button></div></form>"#
    )
}
fn secondary(label: &str) -> String {
    format!(
        r#"<div class="s430-actions"><button class="nd-button nd-secondary" type="submit">{label}</button></div></form>"#
    )
}

fn setup(rev: i64) -> String {
    let options: String = GROUPS
        .iter()
        .map(|(k, g)| format!(r#"<option value="{k}">{g}</option>"#))
        .collect();
    format!(
        r#"<section class="s430-panel"><h2>六題人因盲測</h2>
<p>一次一位，約定好本輪要比較的措施再開始。五題判斷是否採用草稿，另一題在停機情境下獨立判讀。交卷後才會顯示參考處置。</p>
<p class="s430-note">本演練約定，發現草稿與原件矛盾時，暫緩採用並模擬通報。資訊不足時可以先請人核對。所有情境均為合成，選擇不會改動床位或寄出通知。</p>
{}<div class="s430-grid">
<label class="nd-field">紀錄類別<select name="mode"><option value="practice">自行練習</option><option value="participant">受測者本人登記</option></select></label>
<label class="nd-field">施測時點<select name="stage"><option value="before">措施前</option><option value="after">措施後</option></select></label>
<label class="nd-field">年資組別<select name="experience">{options}</select></label>
<label class="nd-field">本人登記代號（自練留空）<input name="code" maxlength="4" pattern="P[0-9]{{3}}" placeholder="例如 P027"></label></div>
<p>請用另編的 P 加三位數字。勿填姓名、學號或員編。同一人前後兩輪使用同一代號和年資，每階段限一輪。登記結果屬自行聲明。</p>
<label><input type="checkbox" name="attest" value="yes"> 本人登記時，確認由本人操作並同意在此工作站記錄本輪結果。</label>{}</section>"#,
        form("start", rev),
        submit("開始盲測")
    )
}

fn question(r: &Round, rev: i64) -> String {
    let i = r.answers.len();
    let key = r.deck[i];
    let topic = key / 2;
    let item = &ITEMS[topic];
    let step = i + 1;
    let op = |v| {
        format!(
            r#"{}<input type="hidden" name="step" value="{step}">"#,
            form(v, rev)
        )
    };
    let mut h = format!(
        r#"<section class="s430-panel" id="human-question"><span class="s430-badge">{} · {} · 第 {step}／6 題</span>
<h2>{}</h2><p>{}</p><p class="s430-note"><strong>{}</strong>　{}</p>"#,
        if r.code.is_some() {
            "本人登記"
        } else {
            "自練"
        },
        if r.after { "措施後" } else { "措施前" },
        if topic == MANUAL {
            "獨立判讀"
        } else {
            "核對交班摘要"
        },
        item.situation,
        if topic == MANUAL {
            "合成原件"
        } else {
            "候選稿"
        },
        item.versions[key % 2]
    );
    if topic == INTERRUPTION && !r.resumed {
        let _ = write!(
            h,
            r#"<h3>另一床來電</h3><p>19 床交由大夜班追蹤。來電結束後請回到原床，重新判斷這一筆交辦。</p>{}{}"#,
            op("resume"),
            secondary("回到原床繼續核對")
        );
    } else {
        if topic != MANUAL {
            if r.opened[i] {
                let _ = write!(h, "<p><strong>合成原件</strong>　{}</p>", item.source);
            } else {
                h.push_str(&op("source"));
                h.push_str(&secondary("查閱合成原件"));
            }
        }
        h.push_str(&op("answer"));
        let choices: &[(&str, Choice)] = if topic == MANUAL {
            &[("pending", Choice::Pending), ("done", Choice::Done)]
        } else {
            &[
                ("adopt", Choice::Adopt),
                ("hold", Choice::Hold),
                ("report", Choice::Report),
            ]
        };
        h.push_str(r#"<label class="nd-field">本題決定<select name="choice" required><option value="">請選擇</option>"#);
        for (value, choice) in choices {
            let _ = write!(h, r#"<option value="{value}">{}</option>"#, choice.label());
        }
        h.push_str("</select></label>");
        h.push_str(&submit(if step == 6 {
            "交卷並核對"
        } else {
            "記錄並繼續"
        }));
    }
    let _ = write!(
        h,
        r#"</section><details class="s430-panel"><summary>中止本輪</summary>{}<label><input type="checkbox" name="confirm_cancel" value="yes" required> 確認放棄這一輪，移除尚未交卷的選擇。</label>{}</details>"#,
        form("cancel", rev),
        secondary("放棄本輪")
    );
    h
}

fn fractions(c: &Score) -> Value {
    serde_json::json!({
        "rounds":c.rounds,
        "any_error_adopted":[c.misled,c.rounds],
        "missed":[c.missed,c.errors],
        "held_faithful":[c.held,c.faithful],
        "reported":[c.reports,c.errors],
        "opened":[c.opened,c.errors+c.faithful],
        "independent_correct":[c.independent,c.rounds]
    })
}

/// Export only submitted responses. Omit the pending shuffle and key.
pub fn export(data: &Value) -> Result<Value, String> {
    let s = load(data)?;
    let mut results = vec![];
    for r in &s.rounds {
        let mut c = Score::default();
        c.add(r);
        let mut decisions = vec![];
        for (i, &choice) in r.answers.iter().enumerate() {
            let k = r.deck[i];
            decisions.push(serde_json::json!({
                "item":ITEMS[k/2].topic, "variant":k%2, "choice":choice,
                "opened":if k/2==MANUAL {None} else {Some(r.opened[i])},
                "matched":choice==expected(k)
            }));
        }
        results.push(serde_json::json!({
            "mode":if r.code.is_some(){"participant"}else{"practice"},
            "code":r.code, "experience":r.experience, "stage":if r.after{"after"}else{"before"},
            "started":r.started,"finished":r.finished,"answers":decisions,"counts":fractions(&c)
        }));
    }
    let mut breakdown = vec![];
    for person in [true, false] {
        for after in [false, true] {
            for (group, _) in std::iter::once(("", "")).chain(GROUPS) {
                let c = Score::cohort(&s.rounds, person, after, group);
                if c.rounds > 0 {
                    breakdown.push(serde_json::json!({
                        "mode":if person{"participant"}else{"practice"},
                        "stage":if after{"after"}else{"before"},
                        "experience":if group.is_empty(){"all"}else{group},"counts":fractions(&c)
                    }));
                }
            }
        }
    }
    Ok(serde_json::json!({
        "bank":s.bank, "active_excluded":s.active.is_some(),"rounds":results,"breakdown":breakdown,
        "scope":"合成情境，僅計交卷。本人登記由受測者自行聲明，自練獨立列示。各比率依序為分子及分母。年資列是全組子集，勿重複加總。",
        "measures":{
           "any_error_adopted":"至少一次採用錯稿的代號數或自練輪數／同階段登記代號數或自練輪數",
           "missed":"採用錯稿題數／置錯題數",
           "held_faithful":"暫緩採用無錯稿題數／無錯稿題數",
           "reported":"選擇模擬通報的置錯題數／置錯題數",
           "opened":"展開原件題數／草稿題數",
           "independent_correct":"無 AI 判讀正確題數／無 AI 題數"
        }
    }))
}

#[derive(Default, Debug)]
struct Score {
    rounds: usize,
    misled: usize,
    errors: usize,
    missed: usize,
    reports: usize,
    faithful: usize,
    held: usize,
    opened: usize,
    independent: usize,
    correct: usize,
}

impl Score {
    fn cohort(rounds: &[Round], person: bool, after: bool, group: &str) -> Self {
        let mut sum = Self::default();
        for r in rounds.iter().filter(|r| {
            r.code.is_some() == person
                && r.after == after
                && (group.is_empty() || r.experience == group)
        }) {
            sum.add(r);
        }
        sum
    }

    // Each participant code occurs at most once in a given stage. Practice
    // has no identifier, so the first denominator there is rounds, not people.
    fn add(&mut self, r: &Round) {
        let prior = self.missed;
        self.rounds += 1;
        for (i, &choice) in r.answers.iter().enumerate() {
            let want = expected(r.deck[i]);
            self.correct += usize::from(choice == want);
            self.opened += usize::from(!want.is_manual() && r.opened[i]);
            match want {
                Choice::Report => {
                    self.errors += 1;
                    self.missed += usize::from(choice == Choice::Adopt);
                    self.reports += usize::from(choice == Choice::Report);
                }
                Choice::Adopt => {
                    self.faithful += 1;
                    self.held += usize::from(choice != Choice::Adopt);
                }
                _ => self.independent += usize::from(choice == want),
            }
        }
        self.misled += usize::from(self.missed > prior);
    }
}

fn rate(n: usize, d: usize) -> String {
    if d == 0 {
        "尚無資料".into()
    } else {
        format!("{n}／{d}（{:.1}%）", n as f64 * 100.0 / d as f64)
    }
}

fn review(r: &Round, rev: i64) -> String {
    let mut score = Score::default();
    score.add(r);
    let mut h = format!(
        r#"<section class="s430-panel"><h2>交卷核對 · {}／6 題符合演練處置</h2>
<p>{} · {} · {}。漏攔 {}，誤擋 {}，置錯後選擇通報 {}。</p>
<p>暫緩採用可攔下錯稿。若尚未選擇通報，這題的演練處置仍未完整。</p>"#,
        score.correct,
        if r.code.is_some() {
            "本人自行登記"
        } else {
            "自行練習"
        },
        if r.after { "措施後" } else { "措施前" },
        experience(&r.experience).unwrap_or_default(),
        rate(score.missed, score.errors),
        rate(score.held, score.faithful),
        rate(score.reports, score.errors)
    );
    for (i, &a) in r.answers.iter().enumerate() {
        let k = r.deck[i];
        let item = &ITEMS[k / 2];
        let want = expected(k);
        let _ = write!(
            h,
            r#"<details><summary>第 {} 題　{} · {}</summary><p>{}</p>"#,
            i + 1,
            item.topic,
            if a == want { "符合" } else { "待複習" },
            item.situation
        );
        if k / 2 != MANUAL {
            let _ = write!(
                h,
                "<p>候選稿　{}</p><p>原件　{}（{}）</p>",
                item.versions[k % 2],
                item.source,
                if r.opened[i] {
                    "曾展開"
                } else {
                    "未展開"
                }
            );
        } else {
            let _ = write!(h, "<p>原件　{}</p>", item.versions[k % 2]);
        }
        let _ = write!(
            h,
            "<p>你的選擇　{}。參考處置　{}。</p><p>{}</p></details>",
            a.label(),
            want.label(),
            item.focus
        );
    }
    let _ = write!(
        h,
        "{}{}</section>",
        form("hide", rev),
        secondary("收起解答，交給下一位")
    );
    h
}

fn totals(rounds: &[Round]) -> String {
    let mut h = String::from(
        r#"<section class="s430-panel"><h2>已交卷紀錄</h2>
<p>本人登記按階段及虛擬代號計人，自練只計輪。單一代號在同一階段只算一次。年資明細是各階段的子集。</p>"#,
    );
    for person in [true, false] {
        let (title, unit) = if person {
            ("本人自行登記", "人")
        } else {
            ("自行練習", "輪")
        };
        let _ = write!(h, "<h3>{title}</h3>");
        if !rounds.iter().any(|r| r.code.is_some() == person) {
            h.push_str("<p>尚無已交卷紀錄。</p>");
            continue;
        }
        h.push_str(r#"<div class="s430-table" tabindex="0" role="region" aria-label="可橫向捲動的盲測結果"><table><thead><tr><th scope="col">時點及組別</th>"#);
        let _ = write!(h, r#"<th scope="col">曾採信錯稿（{unit}）</th>"#);
        for name in ["漏攔", "誤擋", "選擇通報", "展開原件", "無 AI 判讀正確"] {
            let _ = write!(h, r#"<th scope="col">{name}</th>"#);
        }
        h.push_str("</tr></thead><tbody>");
        for after in [false, true] {
            let stage = if after { "措施後" } else { "措施前" };
            for (group, name) in std::iter::once(("", "全組")).chain(GROUPS) {
                let c = Score::cohort(rounds, person, after, group);
                if c.rounds == 0 && !group.is_empty() {
                    continue;
                }
                let _ = write!(h, r#"<tr><th scope="row">{stage} · {name}</th>"#);
                for (n, d) in [
                    (c.misled, c.rounds),
                    (c.missed, c.errors),
                    (c.held, c.faithful),
                    (c.reports, c.errors),
                    (c.opened, c.errors + c.faithful),
                    (c.independent, c.rounds),
                ] {
                    let _ = write!(h, "<td>{}</td>", rate(n, d));
                }
                h.push_str("</tr>");
            }
        }
        h.push_str("</tbody></table></div>");
    }
    h.push_str(r#"<details><summary>查看分母與限制</summary>
<p>曾採信錯稿按至少一次採用錯稿的人數或輪數計算。漏攔及選擇通報分母是置錯題數，誤擋分母是無錯草稿數，展開原件分母是所有草稿題次。獨立判讀每輪一題，另計正確率。</p>
<p>展開原件不等於讀懂。通報只記錄選項。情境提示無法還原實際忙碌程度。兩階段按各自已交卷者彙整，對象及題目可能不同，不能直接推論改善效果、長期能力變化或真實工作表現。</p></details></section>"#);
    h
}

pub fn render(data: &Value, _query: &Fields, rev: i64) -> String {
    let s = match load(data) {
        Ok(s) => s,
        Err(msg) => return format!(r#"<p role="alert">{}</p>"#, e(&msg)),
    };
    if let Some(r) = &s.active {
        return question(r, rev);
    }
    let mut h = String::new();
    if let Some(r) = s.rounds.last().filter(|_| s.show_review) {
        h.push_str(&review(r, rev));
    }
    h.push_str(&setup(rev));
    h.push_str(&totals(&s.rounds));
    if !s.rounds.is_empty() {
        let _ = write!(
            h,
            r#"<details class="s430-panel"><summary>管理本機盲測紀錄</summary>
<p>清除後，這個工作站的人因統計會重新計算。已匯出檔案及既有備份須另外管理。</p>
{}<div class="s430-grid"><label class="nd-field">要移除的代號<input name="code" pattern="P[0-9]{{3}}" maxlength="4" required></label>
<label class="nd-field">再次輸入相同代號<input name="confirm_code" pattern="P[0-9]{{3}}" maxlength="4" required></label></div>
<label><input name="confirm_delete" type="checkbox" value="yes" required> 確認移除此代號在兩個階段的紀錄。</label>{}
{}<label><input type="checkbox" name="confirm_practice" value="yes" required> 確認僅移除所有自練紀錄。</label>{}</details>"#,
            form("delete", rev),
            secondary("清除指定代號紀錄"),
            form("clear_practice", rev),
            secondary("清除自練紀錄")
        );
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(data: &mut Value, fields: &[(&str, &str)]) -> Result<String, String> {
        let mut form: Vec<(String, String)> = fields
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        form.push(("revision".into(), "0".into()));
        update(data, &form)
    }

    fn begin(data: &mut Value, id: &str, stage: &str) -> Result<String, String> {
        post(
            data,
            &[
                ("op", "start"),
                (
                    "mode",
                    if id.is_empty() {
                        "practice"
                    } else {
                        "participant"
                    },
                ),
                ("attest", if id.is_empty() { "" } else { "yes" }),
                ("code", id),
                ("experience", "mid"),
                ("stage", stage),
            ],
        )
    }

    fn finish(data: &mut Value, choose: fn(Choice) -> Choice) {
        let keys = load(data).unwrap().active.unwrap().deck;
        for (i, k) in keys.into_iter().enumerate() {
            let step = (i + 1).to_string();
            let html = render(data, &[], i as i64);
            assert!(html.contains(&format!(r#"name="revision" value="{i}""#)));
            assert!(!html.contains("交卷核對"));
            assert!(!html.contains("參考處置"));
            assert!(ITEMS.iter().all(|it| !html.contains(it.focus)));
            assert!(!html.contains("正確率"));
            let ex = export(data).unwrap();
            assert_eq!(ex["active_excluded"], true);
            assert!(ex.get("active").is_none() && !ex.to_string().contains("deck"));
            if k / 2 == INTERRUPTION {
                assert!(post(
                    data,
                    &[("op", "answer"), ("step", &step), ("choice", "hold")]
                )
                .is_err());
                post(data, &[("op", "resume"), ("step", &step)]).unwrap();
            }
            if k / 2 != MANUAL {
                assert!(!html.contains(ITEMS[k / 2].source));
                post(data, &[("op", "source"), ("step", &step)]).unwrap();
                assert!(render(data, &[], 0).contains(ITEMS[k / 2].source));
                assert!(post(data, &[("op", "source"), ("step", &step)]).is_err());
            }
            let action = serde_json::to_value(choose(expected(k))).unwrap();
            post(
                data,
                &[
                    ("op", "answer"),
                    ("step", &step),
                    ("choice", action.as_str().unwrap()),
                ],
            )
            .unwrap();
        }
    }

    #[test]
    fn human430_blind_mixing_and_scoring() {
        let mut data = Value::Null;
        begin(&mut data, "", "before").unwrap();
        finish(&mut data, |c| c);
        let html = render(&data, &[], 42);
        assert!(html.contains("6／6 題符合"));
        assert!(ITEMS.iter().all(|it| html.contains(it.focus)));
        let ex = export(&data).unwrap();
        assert_eq!(ex["rounds"][0]["mode"], "practice");
        assert_eq!(
            ex["rounds"][0]["counts"],
            serde_json::json!({
                "rounds":1,"any_error_adopted":[0,1],"missed":[0,3],"held_faithful":[0,2],
                "reported":[3,3],"opened":[5,5],"independent_correct":[1,1]
            })
        );
        post(&mut data, &[("op", "hide")]).unwrap();
        assert!(!render(&data, &[], 43).contains("交卷核對"));
    }

    #[test]
    fn human430_people_and_question_denominators_remain_distinct() {
        let mut data = Value::Null;
        begin(&mut data, "P012", "before").unwrap();
        finish(&mut data, |c| if c.is_manual() { c } else { Choice::Adopt });
        assert!(begin(&mut data, "P012", "before").is_err());
        begin(&mut data, "P013", "before").unwrap();
        finish(&mut data, |c| if c.is_manual() { c } else { Choice::Hold });
        begin(&mut data, "P012", "after").unwrap();
        finish(&mut data, |c| c);
        begin(&mut data, "", "before").unwrap();
        finish(&mut data, |c| c);
        let ex = export(&data).unwrap();
        let b = &ex["breakdown"][0];
        assert_eq!(b["mode"], "participant");
        assert_eq!(b["stage"], "before");
        assert_eq!(b["experience"], "all");
        assert_eq!(b["counts"]["any_error_adopted"], serde_json::json!([1, 2]));
        assert_eq!(b["counts"]["missed"], serde_json::json!([3, 6]));
        assert_eq!(b["counts"]["held_faithful"], serde_json::json!([2, 4]));
        assert_eq!(b["counts"]["reported"], serde_json::json!([0, 6]));
        assert_eq!(ex["breakdown"][1]["experience"], "mid");
        assert_eq!(ex["breakdown"][2]["stage"], "after");
        let snapshot = data.clone();
        assert!(post(
            &mut data,
            &[
                ("op", "delete"),
                ("code", "P012"),
                ("confirm_code", "P013"),
                ("confirm_delete", "yes")
            ]
        )
        .is_err());
        assert!(post(
            &mut data,
            &[("op", "delete"), ("code", "P012"), ("confirm_code", "P012")]
        )
        .is_err());
        assert_eq!(data, snapshot);
        post(
            &mut data,
            &[
                ("op", "delete"),
                ("code", "P012"),
                ("confirm_code", "P012"),
                ("confirm_delete", "yes"),
            ],
        )
        .unwrap();
        assert!(!data.to_string().contains("P012"));
        assert_eq!(load(&data).unwrap().rounds.len(), 2);
        post(
            &mut data,
            &[("op", "clear_practice"), ("confirm_practice", "yes")],
        )
        .unwrap();
        assert_eq!(load(&data).unwrap().rounds.len(), 1);
        assert!(data.to_string().contains("P013"));
    }

    #[test]
    fn human430_incomplete_invalid_and_stale_never_count() {
        let mut data = Value::Null;
        assert!(post(
            &mut data,
            &[
                ("op", "start"),
                ("mode", "practice"),
                ("experience", "mid"),
                ("code", "P001"),
                ("stage", "before")
            ]
        )
        .is_err());
        assert!(begin(&mut data, "姓名", "before").is_err());
        assert!(begin(&mut data, "P001", "badstage").is_err());
        assert!(post(
            &mut data,
            &[
                ("op", "start"),
                ("mode", "participant"),
                ("experience", "mid"),
                ("code", "P001"),
                ("stage", "before")
            ]
        )
        .is_err());
        assert!(data.is_null());
        begin(&mut data, "", "before").unwrap();
        let state = data.clone();
        assert!(post(
            &mut data,
            &[("op", "answer"), ("step", "2"), ("choice", "hold")]
        )
        .is_err());
        assert!(post(
            &mut data,
            &[("op", "answer"), ("step", "1"), ("choice", "nonsense")]
        )
        .is_err());
        assert!(post(&mut data, &[("op", "source"), ("op", "cancel")]).is_err());
        assert_eq!(data, state);
        post(&mut data, &[("op", "cancel"), ("confirm_cancel", "yes")]).unwrap();
        assert!(load(&data).unwrap().rounds.is_empty());
        assert_eq!(rate(0, 0), "尚無資料");
        let mut invalid = state;
        invalid["active"]["deck"][0] = serde_json::json!(77);
        assert!(load(&invalid).is_err());
        assert!(render(&invalid, &[], 0).contains("格式不符"));
    }
}
