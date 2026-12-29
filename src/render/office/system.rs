//! 系統狀態、系統設定、來源與主檔，以及課堂驗收的入口。
use super::*;
use crate::office::{config::{Config, SHOWN, SPECS}, health::Check};
use crate::{isbar, workflow::Workflow, CaseState, ReviewKey};

pub(crate) struct About<'a> {
    pub checks: &'a [Check],
    pub tables: &'a [(&'static str, Option<i64>)],
    pub started_ms: i64,
    pub port: u16,
    pub busy: usize,
    pub online: usize,
    pub site: &'a str,
}
pub(crate) fn status_page(user: Role, a: &About<'_>, sver: usize) -> String {
    let rows: Vec<_> = a
        .checks
        .iter()
        .map(|c| {
            let link = if c.href.is_empty() || user != Role::Admin && c.href != "/admin/audit" { String::new() } else { format!(r#"<a class="o-btn" data-size="s" href="{}">查看</a>"#, c.href) };
            vec![c.name.to_owned(), service(c.state), e(&c.value), e(&c.note), link]
        })
        .collect();
    let bad = a.checks.iter().filter(|c| matches!(c.state, State::Down | State::Warn)).count();
    let sum = if bad == 0 { chip("ok", "全部正常") } else { chip("warn", &format!("{bad} 項要留意")) };
    let counts: Vec<_> = a.tables.iter().map(|(name, n)| {
        let text = n.map_or_else(|| "暫時讀不到".to_owned(), |count| count.to_string());
        vec![(*name).to_owned(), text]
    }).collect();
    let info = [
        ("程式版本", format!("{}，{} 修訂", env!("CARGO_PKG_VERSION"), crate::REVISION)),
        ("啟動時間", when_ms(a.started_ms)),
        ("網址", format!("<code>127.0.0.1:{}</code><small>只有這台電腦連得到</small>", a.port)),
        ("作業系統", format!("{} · {}", std::env::consts::OS, std::env::consts::ARCH)),
        ("登入中", format!("{} 個", a.online)),
        ("正在起草", format!("{} 床<small>本機模型一次只處理一床</small>", a.busy)),
        ("安裝識別", format!("<code>{}</code><small>分辨是不是同一個資料夾</small>", &a.site[..16.min(a.site.len())])),
    ];
    let info: String = info.iter().map(|(k, v)| format!("<dt>{k}</dt><dd>{v}</dd>")).collect();
    let html = format!(
        "{}{}<div class=\"o-pair\">{}{}</div>",
        head("系統狀態", "每次打開這一頁都會重新檢查。", r#"<a class="o-btn" href="/admin/system">重新檢查</a>"#),
        panel("checks", "服務檢查", "", &sum, &table("服務檢查", &[("項目", ""), ("狀態", ""), ("結果", ""), ("說明", ""), ("", "act")], &rows, "")),
        panel("about", "工作站", "", "", &body(&format!(r#"<dl class="o-kv">{info}</dl>"#))),
        panel("tables", "已存的紀錄", "", "", &table("已存的紀錄", &[("種類", ""), ("筆數", "n")], &counts, "keep")),
    );
    super::super::shell(Portal::Back, Some(user), "system", "系統狀態", "", sver, None, &html)
}

pub(crate) fn settings_page(user: Role, cfg: &Config, sver: usize, msg: Option<&str>, err: Option<&str>, kept: &[(String, String)]) -> String {
    let mut groups: Vec<&str> = Vec::new();
    for s in &SPECS {
        if !groups.contains(&s.group) {
            groups.push(s.group);
        }
    }
    let sets: String = groups
        .iter()
        .map(|group| {
            let rows: String = SPECS
                .iter()
                .filter(|s| s.group == *group)
                .map(|s| {
                    let now = cfg.get(s.key);
                    // 沒存成功時，只保留這個人真的改過的項目。沒動過的要換成目前的值，
                    // 否則再按一次儲存，就會把別人剛改好的設定改回去。
                    let sent = |key: &str| kept.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
                    let was = sent(&format!("{SHOWN}{}", s.key));
                    let pick = sent(s.key).filter(|v| was.is_some_and(|w| w != *v)).unwrap_or(now);
                    let usual = s.choices.iter().find(|(k, _)| *k == s.default).map_or("", |(_, v)| v);
                    let other = if now == s.default { String::new() } else { format!("　預設是{usual}。") };
                    format!(
                        r#"<div class="o-set" id="{0}"><label for="set-{0}">{1}</label><p id="help-{0}">{2}{other}</p><select id="set-{0}" name="{0}" aria-describedby="help-{0}">{3}</select><input type="hidden" name="{SHOWN}{0}" value="{now}"></div>"#,
                        s.key,
                        s.label,
                        s.help,
                        options(s.choices, pick)
                    )
                })
                .collect();
            format!(r#"<fieldset class="o-group"><legend>{group}</legend>{rows}</fieldset>"#)
        })
        .collect();
    let form = format!(r#"<form method="POST" action="/admin/settings" class="o-form policy-form wide"><div class="o-body">{sets}</div><div class="o-savebar"><button class="o-btn" data-kind="main" type="submit">儲存設定</button><span class="o-note">只有改過的項目會寫入，改前改後都記在稽核紀錄。</span></div></form>"#);
    let html = format!(
        "{}{}{}{}",
        head("系統設定", "存檔後馬上生效，不必重新啟動。", ""),
        flash(msg, err),
        panel("settings", "設定", "", r#"<a href="/admin/audit?kind=config">變更紀錄</a>"#, &form),
        panel(
            "fixed",
            "不能在這裡改的",
            "",
            "",
            &body(r#"<p>模型、提示、固定範本的用語、核對規則、固定題庫和十床評估案例都寫在程式裡。改了其中一項，之前的驗收就不能沿用，要重新測試後才發行新版。</p><p>角色權限由程式檢查，內容見<a href="/admin/accounts?tab=roles">角色權限</a>。</p>"#)
        )
    );
    super::super::shell(Portal::Back, Some(user), "settings", "系統設定", "", sver, None, &html)
}

pub(crate) fn catalog_page(user: Role, cases: &[CaseState; 13], sver: usize) -> String {
    let beds: Vec<_> = Workflow::fixtures()
        .cases
        .iter()
        .map(|fx| {
            let state = &cases[fx.id.idx()];
            let versions: std::collections::BTreeSet<_> = state.sources.iter().map(|s| s.version.as_ref()).collect();
            let kind = match (fx.group.as_deref(), fx.scenario) {
                (Some(group), _) => format!("評估<small>配對 {}　{}</small>", fx.pair.unwrap_or(0), e(group)),
                (None, crate::ScenarioKind::Conflict) => "練習<small>來源互相矛盾</small>".into(),
                (None, crate::ScenarioKind::Timeout) => "練習<small>起草逾時</small>".into(),
                _ => "練習<small>一般流程</small>".into(),
            };
            vec![
                bed(fx.id),
                e(&fx.title),
                kind,
                e(&fx.shift),
                format!("{}<small>資料到 {}</small>", state.sources.len(), e(&state.cutoff)),
                versions.into_iter().map(e).collect::<Vec<_>>().join("、"),
                fx.required.len().to_string(),
                format!(r#"<a class="o-btn" data-size="s" href="/admin/case/{}">查看</a>"#, fx.id.as_str()),
            ]
        })
        .collect();
    let fields: Vec<_> = isbar::SECTIONS.iter().map(|s| vec![s.code.to_owned(), e(s.name), e(s.prompt)]).collect();
    let keys: String = ReviewKey::ALL.iter().map(|k| format!("<li>{}</li>", k.label())).collect();
    let html = format!(
        "{}{}<div class=\"o-pair\">{}{}</div>",
        head("來源與主檔", "床位、班別、來源和交班欄位的設定。全部是合成資料。", r#"<a class="o-btn" href="/admin/eval-cases.json" download="GenAI護理交接班系統_十個合成評估案例.json">下載十個評估案例</a>"#),
        panel(
            "beds",
            "床位與來源",
            "成人一般病房，白班交小夜班。11 到 20 床是固定的評估案例，改了就不能和之前的驗收比較，所以這裡只能查看。",
            "",
            &table("床位與來源", &[("床位", ""), ("案例", ""), ("用途", ""), ("班別", ""), ("來源筆數", "n"), ("來源版本", ""), ("必要事實", "n"), ("", "act")], &beds, "")
        ),
        panel("fields", "交班五欄", "", "", &table("交班五欄", &[("欄位", ""), ("名稱", ""), ("寫什麼", "")], &fields, "")),
        panel("keys", "發布前四項核對", "", "", &body(&format!("<ul>{keys}</ul><p class=\"o-note\">四項都勾選，並輸入工作識別碼，才能發布。</p>")))
    );
    super::super::shell(Portal::Back, Some(user), "catalog", "來源與主檔", "", sver, None, &html)
}

pub(crate) fn routine_page(user: Role, jobs: &[(&'static crate::office::routine::Job, crate::office::routine::Status)], sver: usize, msg: Option<&str>, err: Option<&str>, kept: &[(String, String)]) -> String {
    let was = |key: &str| kept.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v.as_str());
    let now = ISO8601::now_ms();
    let every = |days: i64| match days { 1 => "每天".to_owned(), 30 => "每月".into(), 90 => "每三個月".into(), 180 => "每半年".into(), n => format!("每 {n} 天") };
    let rows: Vec<_> = jobs
        .iter()
        .map(|(job, st)| {
            let (state, due) = match st.due_ms(job) {
                None => (chip("warn", "還沒做過"), "現在".to_owned()),
                Some(due) if now > due => (chip("down", "過期了"), when_ms(due)),
                Some(due) if job.days > 1 && due - now < 7 * 86_400_000 => (chip("warn", "快到期"), when_ms(due)),
                Some(due) => (chip("ok", "正常"), when_ms(due)),
            };
            let last = st.at_ms.map_or("—".into(), |at| {
                let who = if st.actor.is_empty() { String::new() } else { format!("　{}", account_name(&st.actor)) };
                format!("{}<small>{}{who}</small>", when_ms(at), e(&st.note))
            });
            let log = if job.done_by.is_empty() {
                let (open, text) = if was("job") == job.key { (" open", e(was("note"))) } else { ("", Default::default()) };
                format!(r#"<details class="o-pop"{open}><summary class="o-btn" data-size="s">登錄完成…</summary><form class="o-form policy-form" method="POST" action="/admin/routine"><input type="hidden" name="job" value="{}"><label class="o-field">檢查結果<textarea name="note" rows="2" minlength="4" maxlength="300" required placeholder="看了什麼、有沒有發現問題、怎麼處理">{text}</textarea></label><div class="end"><button class="o-btn" data-kind="main" type="submit">登錄</button></div></form></details>"#, job.key)
            } else {
                String::new()
            };
            vec![
                format!("{}<small>{}</small>", job.name, job.what),
                every(job.days),
                state,
                last,
                due,
                format!(r#"<div class="o-inline"><a class="o-btn" data-size="s" href="{}">{}</a>{log}</div>"#, job.href, job.act),
            ]
        })
        .collect();
    let html = format!(
        "{}{}{}",
        head("定期檢查", "平常沒有人會想到、出事時才發現沒做的事。到期會列在總覽。", r#"<a class="o-btn" href="/admin/audit?q=%E5%AE%8C%E6%88%90%E5%AE%9A%E6%9C%9F%E6%AA%A2%E6%9F%A5">歷次紀錄</a>"#),
        flash(msg, err),
        panel("jobs", "檢查項目", "試還原和下載停機交班包做完會自動登錄，其他項目做完請自己登錄結果。週期是教學用的建議，正式使用時由機構訂定。", "", &table("定期檢查", &[("項目", ""), ("多久一次", ""), ("狀態", ""), ("上次完成", "t"), ("下次到期", "t"), ("", "act")], &rows, ""))
    );
    super::super::shell(Portal::Back, Some(user), "routine", "定期檢查", "", sver, None, &html)
}

/// 課堂作業用的頁面集中在這裡，不放在總覽。
pub(crate) fn class_page(cases: &[CaseState; 13], sver: usize) -> String {
    let links = |items: &[(&str, &str, &str)]| -> String {
        let rows: String = items.iter().map(|(href, name, text)| format!(r#"<li><a href="{href}"><b>{name}</b><span>{text}</span></a></li>"#)).collect();
        format!(r#"<ul class="o-links">{rows}</ul>"#)
    };
    let html = format!(
        "{}{}<h2 class=\"o-sub\">第 15 週　黃金測試與互測</h2>{}<h2 class=\"o-sub\">第 16 週　風險與試行</h2>{}<h2 class=\"o-sub\">教材與歷次試跑</h2>{}",
        head("驗收結果", "課堂作業和答辯用的頁面。這裡的紀錄和目前的交班進度分開計算。", ""),
        super::super::desk::dashboard(cases),
        links(&[
            ("/admin/golden", "黃金測試集", "12 題主測、稱呼對照和修正前後的逐題結果"),
            ("/admin/golden?section=blind", "兩題盲測", "請同學先作答，再看參考答案"),
            ("/admin/golden/peer", "同學互測", "填寫兩張互測卡和回測紀錄"),
            ("/admin/golden/governance", "治理備忘錄與出場券", "填寫治理欄位和課後三題"),
            ("/admin/speech", "語音辨識核對", "六句合成語音的原句與辨識結果"),
        ]),
        links(&[
            ("/admin/safety", "風險登錄", "13 項風險的處置、負責人和期限"),
            ("/admin/safety/checks", "例外驗證", "本版模型試跑，以及 25 題規則檢查"),
            ("/admin/safety/human", "人因盲測", "六題判讀，交卷後才揭示答案"),
            ("/admin/safety/drill", "事故演練", "停機、通知、補登到核准恢復的八個步驟"),
            ("/admin/safety/value", "試行與效益", "同床比較、三種情境和試行決議"),
        ]),
        links(&[
            ("/admin/replay", "十例模型試跑", "三個提示版本在同一床的輸出"),
            ("/admin/flow", "流程與職責", "五個步驟、負責角色，以及每個動作由誰決定"),
            ("/admin/kpi", "評分登錄", "十床評估案例的三項指標"),
        ])
    );
    super::super::shell(Portal::Back, Some(Role::Admin), "class", "驗收結果", "", sver, None, &html)
}
