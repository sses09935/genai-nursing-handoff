//! 起草使用情形，以及模型與檢查規則的說明。
use super::*;
use crate::office::usage::{Usage, ENGINES};
use crate::{generation, golden};

const SPANS: [(&str, &str); 3] = [("7", "最近 7 天"), ("30", "最近 30 天"), ("0", "全部")];

pub(super) fn seconds(ms: Option<u64>) -> String {
    ms.map_or("沒有紀錄".into(), |ms| if ms < 1000 { "不到 1 秒".into() } else { format!("{:.1} 秒", ms as f64 / 1000.0) })
}
/// 分子、分母和百分比一起寫。份數太少時不寫百分比，免得被當成比例解讀。
fn share(n: usize, of: usize) -> String {
    if of == 0 {
        "沒有資料".into()
    } else if of < 10 {
        format!("{n}／{of}")
    } else {
        format!("{n}／{of}<small>{:.0} %</small>", n as f64 * 100.0 / of as f64)
    }
}

pub(crate) fn usage_page(user: Role, u: &Usage, days: &str, sver: usize) -> String {
    let tabs: String = SPANS
        .iter()
        .map(|(k, name)| format!(r#"<li><a href="/admin/usage?days={k}"{}>{name}</a></li>"#, if *k == days { r#" aria-current="page""# } else { "" }))
        .collect();
    let rows: Vec<_> = ENGINES
        .iter()
        .map(|(key, name)| {
            let l = u.lines.get(*key).cloned().unwrap_or_default();
            let own = *key == "manual";
            let none = || "不適用".to_owned();
            vec![
                (*name).to_owned(),
                l.runs.to_string(),
                if own { none() } else { share(l.failed, l.runs) },
                l.published.to_string(),
                if own { none() } else { share(l.edited, l.edited + l.kept) },
                if own { none() } else { share(l.abandoned, l.published) },
                share(l.recalled, l.published),
                if own { none() } else { seconds(l.average_ms()) },
                if own { none() } else { seconds(l.slowest_ms()) },
            ]
        })
        .collect();
    let list = table(
        "三種起草方式",
        &[("起草方式", ""), ("起草次數", "n"), ("失敗或逾時", "n"), ("已發布份數", "n"), ("發布前改過", "n"), ("放棄草稿重寫", "n"), ("發布後撤回", "n"), ("平均時間", "n"), ("最長時間", "n")],
        &rows,
        "",
    );
    let most = u.days.values().map(|d| d.iter().sum::<usize>()).max().unwrap_or(0).max(1);
    let daily: Vec<_> = u
        .days
        .iter()
        .rev()
        .take(14)
        .map(|(day, n)| {
            let all: usize = n.iter().sum();
            let bar = format!(r#"<span class="o-bar"><i style="width:{:.0}%" aria-hidden="true"></i><span>{all}</span></span>"#, all as f64 * 100.0 / most as f64);
            vec![day.clone(), n[0].to_string(), n[1].to_string(), n[2].to_string(), bar]
        })
        .collect();
    let daily = if daily.is_empty() {
        empty("這段期間沒有起草紀錄", "前台選 A、B 或 C 之後，次數會列在這裡。")
    } else {
        table("每天起草次數", &[("日期", "t"), ("A", "n"), ("B", "n"), ("C", "n"), ("合計", "")], &daily, "")
    };
    let top = u.causes.first().map_or(1, |(_, n)| *n).max(1);
    let causes: Vec<_> = u
        .causes
        .iter()
        .map(|(name, n)| vec![e(name), format!(r#"<span class="o-bar"><i style="width:{:.0}%" aria-hidden="true"></i><span>{n}</span></span>"#, *n as f64 * 100.0 / top as f64)])
        .collect();
    let causes = if causes.is_empty() {
        empty("這段期間沒有擋下過發布", "")
    } else {
        table("擋下的原因", &[("原因", ""), ("次數", "")], &causes, "")
    };
    let html = format!(
        "{}<ul class=\"o-tabs\">{tabs}</ul>{}<div class=\"o-pair\">{}{}</div>{}",
        head("使用情形", "三種起草方式用了多少次、花多久、發布前改了多少，以及發布為什麼被擋下。", ""),
        panel("engines", "三種起草方式", "同一份起草重發好幾版只算一份。份數少於 10 時只列份數，不寫百分比。", r#"<a href="/admin/governance">版本治理</a>"#, &list),
        panel("causes", "發布被擋下的原因", &format!("共擋下 {} 次。一次可能有兩種以上的原因。", u.blocked), r#"<a href="/admin/audit?view=blocked">逐筆查看</a>"#, &causes),
        panel("daily", "每天起草次數", "最多列 14 天。", "", &daily),
        panel(
            "reading",
            "這些數字怎麼看",
            "",
            "",
            &body("<p>「發布前改過」變多，可能是草稿變差，也可能是護理師補了現場觀察。先抽幾份看改了什麼，再決定要不要停用。</p><p>這裡的時間是程式起草的時間，不是護理師投入的時間。工時比較在<a href=\"/admin/evidence\">批次與成效</a>，要有同一床的人工對照才算。</p>")
        )
    );
    super::super::shell(Portal::Back, Some(user), "usage", "使用情形", "", sver, None, &html)
}

/// 發布前的檢查。`直接擋下` 寫理由也不能發布，`要寫依據` 逐項寫了才能發布。
/// tests/office_pages.rs 會用真的稿件逐條核對這張表。
pub const RULES: [(&str, &str, &str, &str); 12] = [
    ("數值與單位", "直接擋下", "稿件的數字、單位或小數點和來源不同", "97 % 寫成 92 %"),
    ("時間", "直接擋下", "紀錄時間或交辦時限和來源不同", "20:00 前寫成 21:00 前"),
    ("否定", "直接擋下", "來源說沒有的事，稿件寫成有，或反過來", "「未嘔吐」寫成「嘔吐」"),
    ("左右與部位", "直接擋下", "左右對調，或部位不同", "「右側胸痛」寫成「左側胸痛」"),
    ("過敏", "直接擋下", "過敏警示漏掉、改掉，或沒有寫在 B 欄", "「膠帶過敏」整句不見"),
    ("檢查與交辦的狀態", "直接擋下", "來源說還沒有結果，稿件寫成已經有了", "「尚未回傳」寫成「已回傳」"),
    ("別床的內容", "直接擋下", "引用別床的來源代碼，或出現別床的案例代號", "11 床的稿附了 12 床的代碼"),
    ("個人資料", "直接擋下", "電話、證號和長串號碼", "0912 開頭的電話"),
    ("漏掉必要內容", "要寫依據", "預先列出的必要事實，稿件沒有照原文寫", "代號 F"),
    ("改寫過的句子", "要寫依據", "意思可能相同，但不是照原文", "代號 W"),
    ("來源沒有的句子", "要寫依據", "護理師補上的觀察，或寫了來源沒有的事", "代號 N"),
    ("姓名與含糊說法", "要寫依據", "姓氏加稱謂，或「老樣子，注意一下」這類說法", "代號 P、V"),
];

/// 系統裡每一個會產生或檢查文字的東西各一列。衛福部的指引要求清冊至少寫用途、資料流向、版本、負責人和重新評估日期。
fn inventory(facts: &Facts<'_>) -> String {
    use crate::office::health::State;
    let now = |key: &str| {
        facts.checks.iter().find(|c| c.key == key).map_or_else(String::new, |c| {
            chip(match c.state { State::Ok => "ok", State::Warn => "warn", State::Down => "down", State::Off => "off" }, &e(&c.value))
        })
    };
    let print = |sha: &str| format!("<code>{}…</code><small>SHA-256 前 12 碼</small>", &sha[..12]);
    let tested = match (facts.retested, facts.due) {
        (Some(at), Some(due)) => format!("{}<small>{}{}</small>", when_ms(at), if due < facts.now { "已到期，下次應在 " } else { "下次 " }, when_ms(due)),
        _ => chip("warn", "還沒登錄過"),
    };
    // 停用後做過隔離回測的，以比較新的那一次為準。
    let latest = |passed: Option<i64>| match passed {
        Some(at) if facts.retested.is_none_or(|other| at > other) => format!("{}<small>停用後隔離回測通過</small>", when_ms(at)),
        _ => tested.clone(),
    };
    let [model, template] = facts.passed.map(latest);
    let built = || "<small>寫在程式裡，隨系統版本更換</small>".to_owned();
    let rows = vec![
        vec![
            "B 本機模型<small>Phi-4-mini-instruct，Q4_K_M。全名在下面</small>".into(),
            "起草時整理一句「本班病況」的標點".into(),
            "一句不含身分的病況，留在這台電腦".into(),
            "會改錯字。改了任何一個字就不採用，轉由人工撰寫".into(),
            now("model"),
            print(crate::install::MODEL_SHA),
            model.clone(),
        ],
        vec![
            format!("給模型的提示<small><code>{}</code></small>", generation::PROMPT),
            "告訴模型只能加標點".into(),
            "不含病人資料".into(),
            "提示改了，結果可能不同，要重測".into(),
            now("model"),
            built(),
            model,
        ],
        vec![
            format!("C 固定範本<small><code>{} / {}</code></small>", generation::TEMPLATE, generation::RULES),
            "把來源的句子排進五欄，也用在「帶入本床原文」".into(),
            "那一床的來源紀錄，留在這台電腦".into(),
            "來源寫錯時會照抄".into(),
            now("template"),
            built(),
            template,
        ],
        vec![
            format!("發布前的檢查規則<small><code>{}</code></small>", golden::POLICY),
            "比對稿件和來源，擋下不同的地方".into(),
            "稿件和那一床的來源".into(),
            "看不懂臨床意義，也可能誤擋".into(),
            chip("ok", "一直開著"),
            built(),
            tested,
        ],
        vec![
            "語音辨識<small><code>OpenAI Whisper-base</code></small>".into(),
            "只用在語音核對頁，不會寫進交班稿".into(),
            "合成語音，留在這台電腦".into(),
            "會聽錯字，要人工校對".into(),
            now("speech"),
            print(crate::voice_install::MODEL_SHA),
            "隨語音核對頁驗收".into(),
        ],
    ];
    table("AI 清冊", &[("項目與版本", ""), ("用在哪一步", ""), ("會用到的資料", ""), ("可能出什麼錯", ""), ("現在", ""), ("檔案指紋", ""), ("上次重測", "")], &rows, "")
}

pub(crate) fn rules_page(user: Role, facts: &Facts<'_>, sver: usize) -> String {
    let rules: Vec<_> = RULES
        .iter()
        .map(|(name, act, what, sample)| vec![(*name).to_owned(), chip(if *act == "直接擋下" { "down" } else { "warn" }, act), (*what).to_owned(), (*sample).to_owned()])
        .collect();
    let kv = |items: &[(&str, String)]| -> String {
        let rows: String = items.iter().map(|(k, v)| format!("<dt>{k}</dt><dd>{v}</dd>")).collect();
        body(&format!(r#"<dl class="o-kv">{rows}</dl>"#))
    };
    let model = kv(&[
        ("名稱與版本", format!("Microsoft Phi-4-mini-instruct，Q4_K_M<small><code>{}</code></small>", generation::MODEL)),
        ("提示版本", format!("{}<small>內容在<a href=\"/admin/governance\">版本治理</a></small>", generation::PROMPT)),
        ("用在哪裡", "只整理一句「本班病況」的標點。生命徵象、用藥、過敏、檢查和交辦都由固定規則帶入，不經過模型。".into()),
        ("收到什麼", "一句不含身分的病況。床號、姓名、帳號和工作識別碼都不送進模型。".into()),
        ("會產生什麼", "同一句話加上標點。改了任何一個字就不採用，轉由人工撰寫。".into()),
        ("在哪裡執行", "這台電腦，不連網，也不拿使用者的內容訓練。".into()),
        ("不能用在", "真實病人、診斷、用藥建議，以及加護、急診、急救和轉院交班。".into()),
        ("已知限制", "會抄錯字，連常用字也會，例如把「白痰」寫成「白痠」。工作站逐字比對，抄錯就不採用。補標點也看不出好處，實測 29 個句中標點只補回 1 個。".into()),
        ("最近一次驗收", facts.trial.clone()),
        ("誰負責", "開發者是 Microsoft，這套系統的停用與恢復由教學管理者決定。".into()),
    ]);
    let template = kv(&[
        ("名稱與版本", format!("固定範本<small><code>{} / {}</code></small>", generation::TEMPLATE, generation::RULES)),
        ("怎麼產生", "依五欄格式，把來源的句子照原文排好，附上來源代碼。同樣的來源每次結果都相同，沒有用到 AI。".into()),
        ("已知限制", "只會搬原文，不會濃縮，也看不出哪一件事比較急。".into()),
    ]);
    let html = format!(
        "{}{}{}<div class=\"o-pair\">{}{}</div>{}",
        head("模型與檢查規則", "起草用的模型和範本各是什麼、能做到哪裡，以及發布前會檢查哪些事。", ""),
        panel("inventory", "AI 清冊", "停用與恢復都由教學管理者決定，在版本治理操作。重測做完後，到定期檢查登錄。", r#"<span><a href="/admin/governance">版本治理</a>　<a href="/admin/routine">定期檢查</a></span>"#, &inventory(facts)),
        panel("rules", "發布前的檢查", "「直接擋下」要改回來源的寫法，寫理由也不能發布。「要寫依據」逐項寫了才能發布，接班者看得到依據。", r#"<a href="/admin/usage#causes">最近擋下了什麼</a>"#, &table("發布前的檢查", &[("檢查", ""), ("處理方式", ""), ("什麼情況", ""), ("例子或代號", "")], &rules, "")),
        panel("model", "B 本機模型", "", "", &model),
        panel("template", "C 固定範本", "", "", &template),
        panel(
            "limits",
            "檢查不到的事",
            "",
            "",
            &body(&format!("<p>規則只比對文字，看不懂臨床意義。來源本身寫錯時，稿件照抄也會通過。沒有稱謂的姓名、清單以外的含糊說法，仍要靠交班者和接班者留意。</p><p>核對規則的版本是 {}。改規則或換模型時，要先用固定題重測，再用沒看過的新題驗證。題目和結果在<a href=\"/admin/golden\">黃金測試集</a>與<a href=\"/admin/safety/checks\">例外驗證</a>。</p>", golden::POLICY))
        )
    );
    super::super::shell(Portal::Back, Some(user), "rules", "模型與檢查規則", "", sver, None, &html)
}
/// 從驗收原件讀出來的數字，畫面上不另外抄一份。
pub(crate) struct Facts<'a> {
    pub trial: String,
    /// 模型、範本和語音現在能不能用。
    pub checks: &'a [crate::office::health::Check],
    /// 上次登錄「重測模型與規則」的時間，和下次該做的時間。
    pub retested: Option<i64>,
    pub due: Option<i64>,
    /// B 和 C 上次停用後隔離回測通過的時間。
    pub passed: [Option<i64>; 2],
    pub now: i64,
}
