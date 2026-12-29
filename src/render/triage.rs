//! Read-only teaching workflow queue. HTML and CSV share one projection.
use super::{e, office::home::Todo, shell, url_encode, AppError, CaseId, CaseState, Phase, Portal, Role, Workflow};
use crate::{clinical, ISO8601};
use std::fmt::Write;

const FILTERS: [(&str, &str); 11] = [
    ("needs", "進行中"),
    ("conflict", "來源衝突"),
    ("intake", "對話待校對"),
    ("questions", "未解疑問"),
    ("tasks", "承接後未結案"),
    ("review", "待覆核"),
    ("receive", "待承接"),
    ("prepare", "待首次核對"),
    ("done", "已結案"),
    ("overdue", "追蹤逾時"),
    ("all", "全部床位"),
];

struct Row {
    id: CaseId,
    phase: Phase,
    pending: bool,
    conflict: bool,
    questions: usize,
    escalated: bool,
    /// 未解的疑點輪到誰處理。
    turn: crate::questions::Wait,
    tasks: usize,
    overdue: usize,
    transfer: bool,
    returned: bool,
}

impl Row {
    fn from(id: CaseId, state: &CaseState, now_ms: i64) -> Self {
        let active = |t: &&crate::TaskItem| clinical::ongoing(state, t);
        Self {
            id,
            phase: state.phase,
            pending: crate::intake::pending(state),
            conflict: !state.resolved,
            questions: crate::questions::pending(state),
            escalated: state.phase == Phase::Receive
                && state
                    .details
                    .question_decisions
                    .values()
                    .any(|d| d.blocked(state.versions.len())),
            turn: crate::questions::waiting(state),
            tasks: state.tasks.iter().filter(active).count(),
            overdue: state
                .tasks
                .iter()
                .filter(active)
                .filter(|t| clinical::latest(state, t).is_some_and(|p| p.overdue(now_ms)))
                .count(),
            transfer: state
                .tasks
                .iter()
                .filter(active)
                .any(|t| crate::clinical::latest(state, t).is_some_and(|p| p.state == "transfer")),
            returned: !state.details.return_reason.trim().is_empty(),
        }
    }
    fn matches(&self, key: &str) -> bool {
        match key {
            "all" => true,
            "needs" => FILTERS[1..7].iter().any(|(k, _)| self.matches(k)),
            "conflict" => self.conflict,
            "intake" => self.pending,
            "questions" => self.questions > 0,
            "tasks" => self.tasks > 0,
            "overdue" => self.overdue > 0,
            "review" => self.phase == Phase::Review,
            "receive" => self.phase == Phase::Receive,
            "prepare" => self.phase == Phase::Prepare && !self.conflict && !self.pending,
            "done" => self.phase == Phase::Done,
            _ => false,
        }
    }
    fn priority(&self) -> usize {
        FILTERS[1..]
            .iter()
            .position(|(k, _)| self.matches(k))
            .unwrap_or(FILTERS.len())
    }
    fn phase_name(&self) -> &'static str {
        match self.phase {
            Phase::Prepare => "待首次核對",
            Phase::Review => "待覆核",
            Phase::Receive => "待承接",
            Phase::Tasks => "已承接",
            Phase::Done => "已結案",
        }
    }
    fn action(&self) -> &'static str {
        use crate::questions::Wait;
        if self.phase.is_published() && super::office::reviews_unread() {
            "錯稿提醒暫時讀不到，請先向當班主管確認這一版交班稿"
        } else if self.phase.is_published() && super::office::is_flagged(self.id) {
            "複查發現這一版有錯，請交班者撤回，並先告知接班者、待辦執行者和當班主管"
        } else if self.escalated && self.turn == Wait::Admin && self.overdue > 0 {
            "追蹤已逾時，請聯繫責任人及代理人，並由管理者覆核重大疑點"
        } else if self.overdue > 0 {
            "追蹤已逾時，請聯繫原負責人、代理人及值班主管"
        } else if self.conflict {
            "請交班者先釐清來源差異"
        } else if self.pending {
            "請交班者核對講者及原句，或改用書面紀錄"
        } else if self.questions > 0 && self.phase == Phase::Review {
            "請交班者修訂並重新發布，發布後再由接班者確認疑點"
        } else if self.escalated && self.turn == Wait::Admin {
            "重大疑點待管理者覆核，請開啟本床查明"
        } else if self.questions > 0 && self.turn == Wait::Receiver {
            "請接班者讀過回覆，再確認或要求補充"
        } else if self.questions > 0 {
            "請交班者回覆疑問，再由接班者確認"
        } else if self.tasks > 0 && self.phase == Phase::Review {
            "原負責人持續追蹤，請交班者重新覆核"
        } else if self.tasks > 0 && self.phase == Phase::Receive {
            "原負責人持續追蹤，請接班者重新承接"
        } else if self.transfer {
            "請下一班確認接手，並持續追蹤"
        } else if self.tasks > 0 {
            "請執行者確認進度並回填結果"
        } else {
            match self.phase {
                Phase::Prepare => "請交班者核對本班來源",
                Phase::Review if self.returned => "請交班者查看退回原因並重新覆核",
                Phase::Review => "請交班者覆核五欄及引用",
                Phase::Receive => "請接班者閱讀並簽認承接",
                Phase::Tasks | Phase::Done => "可查閱本床歷程",
            }
        }
    }
    fn bed(&self) -> &str {
        &Workflow::fixtures().fixture(self.id).bed
    }
    fn found(&self, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        let plain = query.trim_end_matches('床').trim();
        if !plain.is_empty() && plain.bytes().all(|b| b.is_ascii_digit()) {
            return plain
                .parse::<u16>()
                .is_ok_and(|n| self.bed().trim_end_matches('床').trim().parse::<u16>() == Ok(n));
        }
        let normalized = query.to_ascii_uppercase().replace(['-', ' '], "");
        !normalized.is_empty() && self.id.as_str().replace('-', "").contains(&normalized)
    }
}

fn rows(cases: &[CaseState; 13]) -> Vec<Row> {
    let now = ISO8601::now_ms();
    let mut result: Vec<_> = CaseId::ALL
        .into_iter()
        .map(|id| Row::from(id, &cases[id.idx()], now))
        .collect();
    result.sort_by_key(|r| (r.overdue == 0, !r.escalated, r.priority(), r.id.idx()));
    result
}

/// 哪一床、什麼事、由誰接手。一床有好幾件時各列一筆，逾時和重大疑點排前面。
pub(crate) fn attention(cases: &[CaseState; 13], accept_ms: i64, now: i64, wrong: Option<&[CaseId]>) -> Vec<Todo> {
    let mut out = Vec::new();
    let mut add = |id: CaseId, level, rank, what: String, detail: String| {
        out.push(Todo {
            level,
            rank,
            title: format!("{}　{what}", Workflow::fixtures().fixture(id).bed),
            detail,
            href: format!("/admin/case/{}", id.as_str()),
            act: "查看這床",
        })
    };
    for id in CaseId::ALL {
        let cs = &cases[id.idx()];
        let row = Row::from(id, cs, now);
        for task in cs.tasks.iter().filter(|t| clinical::ongoing(cs, t)) {
            let Some(p) = clinical::latest(cs, task) else { continue };
            if p.overdue(now) {
                add(id, "down", 2, "待辦逾時".into(), format!("{}　{}", task.id, tracking_label(cs, task)));
            } else if p.state == "transfer" {
                add(id, "warn", 6, "待辦交給下一班，還沒有人接手".into(), format!("{}　{}", task.id, tracking_label(cs, task)));
            }
        }
        if row.escalated && row.turn == crate::questions::Wait::Admin {
            add(id, "down", 2, "重大疑點等你查核".into(), "查核後，接班者才能承接".into());
        } else if row.escalated && row.turn == crate::questions::Wait::Receiver {
            add(id, "warn", 4, "有重大疑點，先等接班者要求補充".into(), "交班者只有簡單回應。補充以後由你查核，這段期間不能承接".into());
        } else if row.escalated {
            add(id, "warn", 4, "有重大疑點，先等交班者回覆".into(), "有回覆以後由你查核，這段期間不能承接".into());
        }
        let waited = cs.versions.last().and_then(|v| ISO8601::parse_any_ms(v.at.as_str())).map(|at| now - at);
        if row.phase == Phase::Receive && accept_ms > 0 && waited.is_some_and(|ms| ms >= accept_ms) {
            let since = crate::office::health::lasted("發布", waited.unwrap_or(0));
            // 卡在主管查核時上面已經列了一筆，不能又叫接班者去簽。
            match row.turn {
                crate::questions::Wait::Admin => {}
                // 判錯或讀不到複查結果時，仍要提醒逾時，但不能催簽。
                _ if wrong.is_none_or(|beds| beds.contains(&id)) => add(id, "down", 3, format!("{since}還沒有人承接"), "請暫緩承接，先聯絡交班護理師和當班主管".into()),
                crate::questions::Wait::Giver => add(id, "down", 3, format!("{since}還沒有人承接"), "疑點還沒有回覆，請先聯絡交班護理師".into()),
                crate::questions::Wait::Receiver => add(id, "down", 3, format!("{since}還沒有人承接"), "疑點已有回覆，請聯絡接班護理師閱讀並確認".into()),
                crate::questions::Wait::Nobody => add(id, "down", 3, format!("{since}還沒有人承接"), "請聯絡接班護理師閱讀並簽認".into()),
            }
        }
        if row.phase == Phase::Receive && row.questions > 0 && !row.escalated {
            add(id, "warn", 6, format!("疑點 {} 則還沒解決", row.questions), if row.turn == crate::questions::Wait::Receiver { "等接班者讀過回覆並確認".into() } else { "交班者回覆後，由接班者確認".into() });
        }
        if row.conflict {
            add(id, "warn", 7, "來源互相矛盾".into(), "交班者查清楚後才能起草".into());
        }
    }
    out
}

fn cards(items: &[Row], selected: &str, query: &str) -> String {
    let mut out = String::from(
        r#"<nav class="tq-summary" id="triage-summary" aria-label="全班各類待處理床數">"#,
    );
    let query = url_encode(query);
    for &(key, label) in &FILTERS[..7] {
        let count = items.iter().filter(|x| x.matches(key)).count();
        let active = if selected == key {
            r#" aria-current="page""#
        } else {
            ""
        };
        let _ = write!(
            out,
            r#"<a href="/admin/triage?filter={key}&amp;q={query}"{active}><span>{label}</span><strong data-triage-count="{key}">{count}</strong><small>床</small></a>"#
        );
    }
    out.push_str("</nav>");
    out
}

pub fn summary(cases: &[CaseState; 13]) -> String {
    let items = rows(cases);
    let late = items.iter().filter(|row| row.overdue > 0).count();
    let notice = if late == 0 {
        String::new()
    } else {
        format!(
            r#"<a class="ac-outline" href="/admin/triage?filter=overdue">追蹤逾時 {late} 床，查看當班責任與期限</a>"#
        )
    };
    format!(
        r#"<section class="ac-panel tq-preview" aria-labelledby="triage-summary-title"><div class="tq-heading"><h2 id="triage-summary-title">13 床待處理清單</h2><a href="/admin/triage?filter=all">查看全部 13 床 →</a></div>{}{notice}<p class="tq-hint">同一床可有多種狀態，「進行中」每床只計一次。一般待首次核對床位另列。</p></section>"#,
        cards(&items, "", "")
    )
}

fn bad() -> AppError {
    AppError::new(
        400,
        "TRIAGE_FILTER",
        "請重新選擇清單類別，搜尋欄限 48 個字。",
    )
}

struct View<'a> {
    items: Vec<Row>,
    key: &'a str,
    query: &'a str,
}

impl<'a> View<'a> {
    fn new(cases: &[CaseState; 13], qs: &'a [(String, String)]) -> Result<Self, AppError> {
        let mut key = None;
        let mut query = None;
        for (k, v) in qs {
            match k.as_str() {
                "filter" if key.is_none() => key = Some(v.as_str()),
                "q" if query.is_none() => query = Some(v.as_str()),
                _ => return Err(bad()),
            }
        }
        let key = key.unwrap_or("needs");
        let query = query.unwrap_or("");
        if !FILTERS.iter().any(|(k, _)| *k == key)
            || query.chars().count() > 48
            || query.chars().any(char::is_control)
        {
            return Err(bad());
        }
        Ok(Self {
            items: rows(cases),
            key,
            query: query.trim(),
        })
    }
    fn selected(&self) -> impl Iterator<Item = &Row> {
        self.items
            .iter()
            .filter(|row| row.matches(self.key) && row.found(self.query))
    }
}

pub fn page(
    cases: &[CaseState; 13],
    sver: usize,
    qs: &[(String, String)],
) -> Result<String, AppError> {
    let v = View::new(cases, qs)?;
    let options = FILTERS
        .iter()
        .map(|(key, label)| {
            let selected = if *key == v.key { " selected" } else { "" };
            format!(r#"<option value="{key}"{selected}>{label}</option>"#)
        })
        .collect::<String>();
    let n = v.selected().count();
    let filter = format!(
        r#"<form method="GET" action="/admin/triage" class="o-filter">
<label for="triage-filter">類別<select id="triage-filter" name="filter">{options}</select></label>
<label for="triage-search">床號或案例代碼<input id="triage-search" type="search" name="q" value="{}" placeholder="11 床或 EVAL-01" maxlength="48" autocomplete="off"></label>
<button type="submit" id="triage-submit" class="o-btn" data-kind="main">套用</button><a class="o-btn" href="/admin/triage?filter=all">看全部床位</a></form>"#,
        e(v.query)
    );
    let now = ISO8601::now_ms();
    let rows: Vec<Vec<String>> = v
        .selected()
        .map(|item| {
            let (id, cs) = (item.id.as_str(), &cases[item.id.idx()]);
            let mut flags = String::new();
            if item.escalated {
                flags.push_str(r#"<span data-triage-state="escalated">重大疑點待覆核</span>"#);
            }
            for &(key, label) in &FILTERS[1..10] {
                if !item.matches(key) {
                    continue;
                }
                let detail = match key {
                    "tasks" => format!(" {} 項", item.tasks),
                    "overdue" => format!(" {} 項", item.overdue),
                    "questions" => format!(" {} 則", item.questions),
                    _ => String::new(),
                };
                let _ = write!(flags, r#"<span data-triage-state="{key}">{label}{detail}</span>"#);
            }
            let mut next = item.action().to_owned();
            for task in cs.tasks.iter().filter(|task| clinical::ongoing(cs, task)) {
                let _ = write!(next, "<small><b>{}</b>　{}</small>", e(&task.id), e(&tracking_label(cs, task)));
            }
            // 每一則疑點各列一行。內容不列，要看請開本床。
            if cs.phase == Phase::Receive {
                let asked: Vec<_> = cs.events.iter().filter(|ev| ev.label == "提出交班疑點").map(|ev| ISO8601::parse_any_ms(ev.at.as_str())).collect();
                for (i, q) in cs.questions.iter().enumerate() {
                    use crate::questions::{turn, Wait};
                    let who = match turn(cs, q) { Wait::Nobody => continue, Wait::Giver => "等交班者回覆", Wait::Receiver => "等接班者核對", Wait::Admin => "等你查核" };
                    let field = cs.details.question_fields.get(&q.id).filter(|k| !k.is_empty()).map_or("整份交班稿".to_owned(), |k| format!("{k} 欄"));
                    let since = asked.get(i).copied().flatten().map_or(String::new(), |at| format!("　{}", crate::office::health::lasted("提出後已過", now - at)));
                    let _ = write!(next, "<small data-question=\"{}\"><b>疑點 {}</b>　{}　{who}{since}</small>", e(&q.id), i + 1, e(&field));
                }
            }
            let run = &cs.details.round;
            let how = run.origin(cs.manual, crate::office::reviews::from_rules(item.id, run, cs.versions.last().map_or(&cs.draft, |v| &v.text)));
            let version = cs.versions.last().map_or("—".to_owned(), |v| {
                let waited = ISO8601::parse_any_ms(v.at.as_str()).map(|at| now - at).filter(|_| item.phase == Phase::Receive);
                let wait = waited.map_or(String::new(), |ms| format!("<small>{}</small>", crate::office::health::lasted("已等", ms)));
                format!("第 {} 版{wait}", v.number)
            });
            let last = cs.events.last().filter(|ev| ev.label != "建立來源快照");
            vec![
                format!(r#"<span data-triage-case="{id}">{}</span><small>{id}</small>"#, e(item.bed())),
                format!(r#"<div class="tq-flags">{flags}</div>"#),
                next,
                how.to_owned(),
                version,
                last.map_or("—".into(), |ev| ISO8601::parse_any_ms(ev.at.as_str()).map_or(String::new(), |at| super::office::ago(at, now))),
                format!(r#"<a class="o-btn" data-size="s" href="/admin/case/{id}" aria-label="查看 {id}">查看</a>"#),
            ]
        })
        .collect();
    let list = if n == 0 {
        r#"<p class="o-empty" id="triage-empty"><b>沒有符合條件的床位</b><a href="/admin/triage?filter=all">查看全部 13 床</a></p>"#.to_owned()
    } else {
        super::office::table("床位", &[("床位", ""), ("狀態", ""), ("下一步", ""), ("起草方式", ""), ("版次", ""), ("最後更新", "t"), ("", "act")], &rows, "")
    };
    let export = format!(
        r#"<a class="o-btn" id="triage-export" href="/admin/triage.csv?filter={}&amp;q={}">匯出這次查到的 CSV</a>"#,
        v.key,
        url_encode(v.query)
    );
    let body = format!(
        "{}{}{}",
        super::office::head("床位與待辦", "13 床目前走到哪一步、卡在哪裡、下一步由誰做。逾時和重大疑點排在最前面。", &export),
        cards(&v.items, v.key, v.query),
        super::office::panel(
            "beds",
            "床位",
            "上方的數字是全部床位，不受搜尋影響。同一床可能有好幾種狀態，「進行中」只算一次。沒有寫日期的待辦不會判定逾時。",
            &format!(r#"<span id="triage-count" class="o-chip" data-s="info">{n} 床</span>"#),
            &format!("{filter}{list}")
        )
    );
    Ok(shell(
        Portal::Back,
        Some(Role::Admin),
        "triage",
        "床位與待辦",
        "",
        sver,
        None,
        &body,
    ))
}

/// Present only the task ID, roles and schedule to the teaching dashboard.
/// Keep free-text handoff notes in the role-specific clinical view.
pub(super) fn tracking_label(cs: &CaseState, task: &crate::TaskItem) -> String {
    let owner = clinical::task_owner(cs, task);
    let Some(progress) = clinical::latest(cs, task) else {
        return format!("{owner} · 尚未登錄追蹤期限");
    };
    let handover = if progress.state == "transfer" {
        format!(" · 待{}確認接手", progress.shift)
    } else {
        String::new()
    };
    format!("{owner}{handover} · {}", progress.schedule())
}

/// Strict allow-list: identifiers come from CaseId, text from constant labels,
/// all other fields from numeric quantities. User content is never serialized.
pub fn export(
    cases: &[CaseState; 13],
    sver: usize,
    qs: &[(String, String)],
) -> Result<Vec<u8>, AppError> {
    let v = View::new(cases, qs)?;
    let mut csv=String::from("\u{feff}狀態版號,案例代碼,流程階段,進行中,來源衝突,待校對,未解疑問數,承接後未結案數,待覆核,待承接,下一步\r\n");
    for row in v.selected() {
        let flag = |key| u8::from(row.matches(key));
        let _ = write!(
            csv,
            "{sver},{},{},{},{},{},{},{},{},{},{}\r\n",
            row.id.as_str(),
            row.phase_name(),
            flag("needs"),
            flag("conflict"),
            flag("intake"),
            row.questions,
            row.tasks,
            flag("review"),
            flag("receive"),
            row.action()
        );
    }
    Ok(csv.into_bytes())
}
