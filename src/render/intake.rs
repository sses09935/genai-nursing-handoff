//! Server-rendered review of the built-in teaching script. The engine owns every transition.
use super::{e, fb_div, fmt_time, hidden, shell, svg, Workflow};
use crate::intake::{can_start, Record, Turn};
use crate::{clinical::source_token, CaseFixture, CaseState, Phase, Portal, Role};

fn header(fx: &CaseFixture) -> String {
    let mut beds = String::new();
    for other in &Workflow::fixtures().cases {
        w!(
            beds,
            r#"<option value="{}"{}>{} · {}</option>"#,
            other.id.as_str(),
            if fx.id == other.id { " selected" } else { "" },
            e(&other.bed),
            other.id.as_str()
        );
    }
    format!(
        r#"<header class="ia-head">
<div><p class="ia-kicker">交班護理師 · 合成案例</p><h1>從對話開始</h1>
<p class="ia-meta"><time datetime="2026-12-16">2026-12-16</time><span>{}</span><span>截點 {}</span></p></div>
<form class="ia-switch" method="GET" action="/intake">
<label for="intake-bed">合成床位</label><div><select id="intake-bed" name="bed">{beds}</select><button type="submit" class="ia-secondary">切換床位</button></div></form>
</header>"#,
        e(&fx.shift),
        e(&fx.cutoff)
    )
}

fn guard(id: &str, revision: i64, boot: &str, action: &str, record: Option<&Record>) -> String {
    format!(
        "{}{}{}{}{}",
        hidden("bed", id),
        hidden("revision", &revision.to_string()),
        hidden("boot", &e(boot)),
        hidden("action", action),
        record.map_or_else(String::new, |r| hidden("token", &e(&r.token)))
    )
}

fn start(id: &str, revision: i64, boot: &str) -> String {
    let special = if id == "EVAL-07" {
        "<p class=\"ia-alert\">這床以溝通板指認表達。請保留「指認」的方式，勿改寫為病人口述。</p>"
    } else {
        ""
    };
    let clip = match id {
        "EVAL-01" => "G01",
        "EVAL-10" => "G10",
        _ => "",
    };
    let clip = if clip.is_empty() {
        String::new()
    } else {
        format!(
            r#"<p><a class="ia-link" href="/audio-lab">另有同情境的合成語音題 {clip}，可看語音轉文字錯在哪裡</a>　句子和這裡的對話不同。</p>"#
        )
    };
    format!(
        r##"<section class="ia-panel" aria-labelledby="intake-source"><h2 id="intake-source">這次用哪種來源？</h2>
<p class="ia-note">可用模擬對話練習核對，也可以直接使用既有的書面紀錄。</p>
<div class="ia-start">
<form method="POST" action="/intake" data-intake-form="start" autocomplete="off">{}
<h3>合成對話</h3><p>對話依當床的合成紀錄編寫，講者和時間為教學設定。這裡不會開啟麥克風。目前只測過華語，臺語、客語、原住民族語和外語請走口譯與書面來源。</p>{clip}{special}
<fieldset class="ia-modes"><legend>選擇待校稿</legend>
<label><input type="radio" name="mode" value="clean" required><span><b>原句對照版</b><small>核對講者、問答關係與書面資料。</small></span></label>
<label><input type="radio" name="mode" value="noisy" required><span><b>含錯誤版</b><small>比對講者錯置、數字或語意差異。</small></span></label>
</fieldset>
<p id="intake-privacy" class="ia-note">本機去識別只遮蔽內建的模擬姓名及識別碼標記。不接收真人錄音或上傳檔。工作站不對外傳送資料，但資料夾若放在雲端硬碟裡，仍會跟著同步。</p>
<label class="ia-check"><input type="checkbox" name="consent" value="yes" required aria-describedby="intake-privacy"><span>我已確認取得錄音同意（模擬演練）</span></label>
<button type="submit" class="ia-primary">開始逐句核對 {}</button></form>
<div class="ia-written"><h3>書面來源</h3><p>沿用原有的交班紀錄，直接前往 H1 核對來源。無須勾選錄音同意。</p>
<a class="ia-secondary" href="/case/{id}#handoff-check" data-intake-written>使用書面來源</a>
<h3>資料會送到哪裡？</h3>
<p class="ia-note">合成對話只在本機核對，不提供外部模型訓練。核對後，系統會帶入對應的本班病況，無須重新謄寫整段對話。</p>
<details class="ia-model" data-model-boundary open><summary>為什麼選這兩個模型？</summary>
<p>語音示範使用 OpenAI Whisper-base。它可在本機 CPU 轉寫短句，用來檢查字詞與否定語氣。講者依腳本指定，沒有用聲紋辨認身分。</p>
<p>選 B 起草時，Microsoft Phi-4-mini-instruct 的量化版可在本機 CPU 執行，無須雲端金鑰。它只整理一筆本班病況的標點和空白，寫法變動須重核。其他欄位由固定規則從來源帶入。12 月 16 日先試過 Qwen2.5-1.5B 寫完整五欄，同十床對上 82／90 項，14 床漏掉盤尼西林過敏，所以縮到只整理一句。縮小後先是 8 床成稿、對上 69／72 項，再改一次是 9 床、77／81 項。Phi-4-mini 現行提示 10 床成稿，對上 90／90 項。兩批的提示和檢查規則不同，只能說明設計為什麼改，不能當成模型優劣。日後換模型，用同一份 12 題各跑三次再比。</p>
<p>安裝時才需要連線下載缺少的模型檔。演練不會上傳原文或更新模型權重。只遮蔽預設的模擬標記，請勿輸入真人資料。</p>
</details></div>
</div></section>"##,
        guard(id, revision, boot, "start", None),
        svg("right", "ico")
    )
}

fn kind(r: &Record, t: &Turn) -> &'static str {
    if t.role == "書面紀錄" {
        "書面原件"
    } else if r.bed == "EVAL-07" && t.role == "病人" {
        "溝通板指認"
    } else {
        "合成對話"
    }
}

fn metrics(r: &Record) -> String {
    // The denominators describe the synthetic script, never a measured ASR score.
    let speech: Vec<_> = r
        .turns
        .iter()
        .filter(|t| kind(r, t) == "合成對話")
        .collect();
    let total = speech.len();
    let words = speech.iter().filter(|t| t.text == t.heard).count();
    let speakers = speech.iter().filter(|t| t.role == t.heard_role).count();
    let missing = speech.iter().filter(|t| t.heard.trim().is_empty()).count();
    let edition = if r.mode == "noisy" {
        "含錯誤版"
    } else {
        "原句對照版"
    };
    let mut status = format!("已確認模擬錄音同意 · {}", fmt_time(&r.consented_at));
    if r.is_confirmed() {
        w!(status, " · 已完成逐句核對 · {}", fmt_time(&r.confirmed_at));
    }
    format!(
        r#"<section class="ia-panel" aria-labelledby="intake-input"><div class="ia-panel-title"><h2 id="intake-input" tabindex="-1">輸入可靠度</h2><span class="ia-tag">{edition}</span></div>
<p class="ia-note" data-consent-record>{status}</p>
<dl class="ia-metrics"><div><dt>原句文字相符</dt><dd>{words} / {total} 句</dd></div>
<div><dt>講者標示相符</dt><dd>{speakers} / {total} 句</dd></div>
<div><dt>本機遮蔽的模擬標記</dt><dd>{} 處</dd></div></dl>
<p class="ia-note">待校稿漏掉 {missing} 句。文字與講者標記分開比對，漏句仍可能留有講者標記。只計合成口述，排除書面原件與溝通板指認。這些是教學設定，不能當成語音辨識準確率。</p>
</section>"#,
        r.masked_count
    )
}

fn script(r: &Record) -> String {
    let mut html = String::from(
        r##"<details class="ia-script"><summary>連續閱讀合成對話與書面原件</summary><ol>"##,
    );
    for t in &r.turns {
        w!(
            html,
            r##"<li><a href="#turn-{}" aria-label="跳至第 {} 句比對">句 {:02}</a><div><p><b>{}</b> 對 {} · {} · {}</p><p>{}</p></div></li>"##,
            t.n,
            t.n,
            t.n,
            e(&t.role),
            e(&t.to),
            e(&t.at),
            e(&t.kind),
            e(&t.text)
        );
    }
    html.push_str("</ol></details>");
    html
}

const DECISIONS: [(&str, &str); 3] = [
    ("accept", "採用對照內容"),
    ("correct", "依原句修正"),
    ("exclude", "排除，不採入"),
];

fn turn(r: &Record, t: &Turn, retry: bool) -> String {
    let n = t.n;
    let issue = if t.issue.is_empty() {
        String::new()
    } else {
        format!(r#"<span class="ia-alert">{}</span>"#, e(&t.issue))
    };
    let flagged = if t.issue.is_empty() { "" } else { " data-intake-issue" };
    let category = kind(r, t);
    let right = if category == "合成對話" {
        "待校轉錄"
    } else {
        "待校標記"
    };
    let mut html = format!(
        r##"<li id="turn-{n}" class="ia-turn" data-intake-turn="{n}"{flagged} tabindex="-1">
<header><h3><span class="ia-number">句 {n:02}</span> {}</h3><span class="ia-note">腳本時間 {}</span>{issue}</header>
<div class="ia-pair"><div><p class="ia-attribution">{category} · <strong>{}</strong> 對 {}</p><p data-intake-original>{}</p></div>
<div><p class="ia-attribution">{right} · <strong>{}</strong></p><p data-intake-transcript>{}</p></div></div>
<p class="ia-provenance">書面比對依據 <b>{}</b> · {} · 原件時間 {}</p>"##,
        e(&t.kind),
        e(&t.at),
        e(&t.role),
        e(&t.to),
        e(&t.text),
        e(&t.heard_role),
        if t.heard.trim().is_empty() {
            String::from(r#"<span data-intake-missing>這句沒有轉錄文字。</span>"#)
        } else {
            e(&t.heard)
        },
        e(&t.source),
        e(&t.version),
        e(&t.source_time)
    );
    if r.is_confirmed() {
        let disposition = DECISIONS
            .iter()
            .find(|d| d.0 == t.selected)
            .map_or("未完成核對", |d| d.1);
        w!(
            html,
            r#"<p class="ia-outcome"><strong>核對結果</strong>　{disposition}</p>"#
        );
        if t.adopted() {
            w!(
                html,
                r##"<p class="ia-fact"><a href="#intake-p2">採入 P2</a><span>{}</span></p>"##,
                e(&t.fact)
            );
        } else {
            html.push_str(r#"<p class="ia-note">僅供核對，不列為這床的病況。</p>"#);
        }
    } else {
        if t.fact.is_empty() {
            html.push_str(r#"<p class="ia-note">這句僅供核對，不能當作病況。</p>"#);
        }
        w!(
            html,
            r#"<fieldset class="ia-options"><legend>第 {n} 句如何處理？</legend><div>"#
        );
        for (val, caption) in DECISIONS {
            let selected = if t.selected == val { " checked" } else { "" };
            w!(
                html,
                r#"<label><input type="radio" name="row.{n}" value="{val}" required{selected}><span>{caption}</span></label>"#
            );
        }
        html.push_str("</div></fieldset>");
        if retry && t.selected != t.choice {
            html.push_str(r#"<p class="ia-error">請再核對這句的來源、講者和內容。</p>"#);
        }
    }
    html.push_str("</li>");
    html
}

fn compare(r: &Record, revision: i64, boot: &str, retry: bool) -> String {
    let mut html = String::from(
        r#"<section class="ia-review" aria-labelledby="intake-review"><h2 id="intake-review">逐句對照</h2>"#,
    );
    html.push_str(
        "<p>核對誰對誰說話、數值、否定詞及問答關係。問句不代表答案，未獲答覆的提問應排除。</p>",
    );
    if !r.is_confirmed() {
        html.push_str("<p>相符時選「採用對照內容」。有誤時選「依原句修正」，系統會沿用合成原句及原講者，不必重打病況。</p>");
        html.push_str(r#"<p class="ia-bulk" data-intake-bulk hidden><button type="button" class="ia-secondary" data-intake-accept>沒有差異的句子一次選「採用」</button> 標示差異、漏句或未獲答覆的句子仍要逐句處理，選好的也可以改。</p>"#);
    }
    if retry && !r.is_confirmed() {
        if let Some(turn) = r.turns.iter().find(|t| t.selected != t.choice) {
            w!(
                html,
                r##"<a class="ia-link" href="#turn-{}">跳到尚需核對的第 {} 句</a>"##,
                turn.n,
                turn.n
            );
        }
    }
    html.push_str(&script(r));
    if !r.is_confirmed() {
        w!(
            html,
            r#"<form method="POST" action="/intake" data-intake-form="confirm" autocomplete="off">{}"#,
            guard(&r.bed, revision, boot, "confirm", Some(r))
        );
    }
    html.push_str(r#"<ol class="ia-turns">"#);
    for t in &r.turns {
        html.push_str(&turn(r, t, retry));
    }
    html.push_str("</ol>");
    if !r.is_confirmed() {
        html.push_str(r#"<div class="ia-panel ia-submit"><h3>確認這份紀錄</h3><p>只將核對後可採用的內容連到本床 P2。進入 H1 後仍需核對本班來源，再選擇起草方式。</p>
<label class="ia-check"><input type="checkbox" name="verified" value="yes" required><span>我已逐句核對講者與內容，未把未回答的問題當成肯定事實。</span></label>
<button type="submit" class="ia-primary">確認紀錄，前往 H1 核對來源</button></div></form>"#);
        w!(
            html,
            r#"<details class="ia-script"><summary>改用書面來源</summary>
<form method="POST" action="/intake" data-intake-form="written" autocomplete="off">{}
<label class="ia-check"><input type="checkbox" name="verified" value="yes" required><span>我確認放棄本次待校稿，改用原有書面紀錄。</span></label>
<button type="submit" class="ia-secondary">改用書面來源，前往 H1</button></form></details>"#,
            guard(&r.bed, revision, boot, "written", Some(r))
        );
    }
    html.push_str("</section>");
    html
}

fn next_step(state: &CaseState, id: &str) -> String {
    let (anchor, title) = match state.phase {
        Phase::Prepare => ("#handoff-check", "前往 H1 核對來源"),
        Phase::Review => ("#handoff-editor", "回到 H2 覆核交班稿"),
        _ => ("", "回到本床交班紀錄"),
    };
    format!(
        r#"<a class="ia-primary" data-intake-next href="/case/{id}{anchor}">{title} {}</a>"#,
        svg("right", "ico")
    )
}

fn provenance(state: &CaseState, r: &Record) -> String {
    let id = &r.bed; // validated against the fixture before rendering
    let picked: Vec<_> = r.turns.iter().filter(|t| t.adopted()).collect();
    let mut html = String::from(
        r#"<section id="intake-p2" class="ia-panel" aria-labelledby="intake-trace"><h2 id="intake-trace">原句 → P2 → 交班稿</h2>"#,
    );
    html.push_str(r#"<nav class="ia-links" aria-label="回查已採用的原句">"#);
    for t in &picked {
        w!(html, r##"<a href="#turn-{}">回查第 {} 句</a>"##, t.n, t.n);
    }
    html.push_str("</nav>");
    w!(
        html,
        r#"<p class="ia-provenance">已核對的 P2 · <b>{}</b> · {} · 原件時間 {}</p><p class="ia-text" data-p2-text>{}</p>"#,
        e(&r.p2_id),
        e(&r.p2_version),
        e(&r.p2_time),
        e(&r.p2_text)
    );
    w!(
        html,
        r#"<a class="ia-link" href="/case/{id}#record-{id}-P2">查看本床 P2 原件</a><h3>摘要品質核對</h3>"#
    );
    if state.draft.is_empty() {
        html.push_str("<p>尚無交班稿。起草後請確認病況、否定語意及待追蹤事項和原句一致。</p>");
    } else if let Some(src) = state
        .sources
        .iter()
        .find(|s| s.id.as_ref() == r.p2_id && s.version.as_ref() == r.p2_version)
    {
        let token = source_token(src);
        let lines: Vec<_> = state.draft.lines().filter(|l| l.contains(&token)).collect();
        if lines.is_empty() {
            html.push_str(
                r#"<p class="ia-alert">目前草稿未找到此版 P2 的引用，請回到交班稿核對。</p>"#,
            );
        } else {
            let literal = picked
                .iter()
                .filter(|t| lines.iter().any(|l| l.contains(&t.fact)))
                .count();
            w!(html,"<p>引用這版 P2 的草稿中，逐字相符的採入片段為 {literal} / {}。改寫或標點差異都會影響計數，內容是否正確仍須人工覆核。</p>",picked.len());
            for line in lines {
                w!(
                    html,
                    r#"<p class="ia-text" data-intake-cited>{}</p>"#,
                    e(line)
                );
            }
        }
    } else {
        html.push_str(
            r#"<p class="ia-alert">本床目前的來源與核對時的 P2 版本不同，請先回查原件。</p>"#,
        );
    }
    html.push_str(&next_step(state, id));
    html.push_str("</section>");
    html
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn page(
    user: Role,
    fx: &CaseFixture,
    state: &CaseState,
    record: Option<&Record>,
    revision: i64,
    sver: usize,
    boot: &str,
    msg: Option<&str>,
    error: Option<&str>,
) -> String {
    if user != Role::Outgoing {
        return super::error_page(&crate::AppError::new(
            403,
            "ROLE",
            "此頁僅供交班護理師使用。",
        ));
    }
    let id = fx.id.as_str();
    let mut html = format!(
        r#"<div class="ia-work" data-intake-bed="{id}">{}{}"#,
        header(fx),
        fb_div("ia-status", msg, error, false)
    );
    match record {
        Some(r) if r.bed != id => {
            html.push_str(
                r#"<p class="ia-error" role="alert">來源與床位不符，請回到交班總覽重新選床。</p>"#,
            );
        }
        Some(r) => {
            html.push_str(&metrics(r));
            if r.is_confirmed() {
                html.push_str(&provenance(state, r));
            } else {
                html.push_str(r#"<p class="ia-note">摘要品質待核對。完成以下比對後，再進入 H1 核對來源與 H2 覆核交班稿。</p>"#);
            }
            html.push_str(&compare(r, revision, boot, error.is_some()));
        }
        None if can_start(state) => html.push_str(&start(id, revision, boot)),
        None => {
            html.push_str(r#"<section class="ia-panel"><h2>沿用本床既有來源</h2><p>這床已進入交班流程，或目前的來源不適用合成對話。請回原有紀錄繼續處理。</p>"#);
            html.push_str(&next_step(state, id));
            html.push_str("</section>");
        }
    }
    html.push_str(r#"<footer class="ia-end"><p>先看輸入與講者是否可靠，再核對摘要有無遺漏，最後才比較處理時間。</p><a class="ia-link" href="/audio-lab">合成語音辨識實測</a></footer></div>"#);
    shell(
        Portal::Front,
        Some(user),
        "overview",
        "從對話開始",
        "從對話開始",
        sver,
        None,
        &html,
    )
}
