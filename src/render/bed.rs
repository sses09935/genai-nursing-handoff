use super::*;
use crate::clinical::{blocked, compare, latest, status_label};
use crate::TaskItem;

/// Only the outgoing role enters the editable Review stage. The controls
/// stay hidden until the Rust/Wasm editor has bound them to five fields.
pub(super) fn draft_tools(cs: &CaseState) -> String {
    format!(
        r#"<section class="draft-tools" aria-label="草稿編輯工具" data-draft-scope="{}-{}-{}-{}" hidden>
<button type="button" data-draft="undo" aria-keyshortcuts="Control+Z Meta+Z" disabled>復原</button>
<button type="button" data-draft="redo" aria-keyshortcuts="Control+Shift+Z Meta+Shift+Z Control+Y" disabled>重做</button>
<button type="button" data-draft="versions" aria-haspopup="dialog" aria-controls="draft-history-dialog" disabled>草稿版本</button>
<button type="button" data-draft="clear" aria-haspopup="dialog" aria-controls="draft-history-dialog" disabled>清空草稿</button>
<p class="draft-tools-note" role="status" aria-live="polite"></p></section>
<dialog class="draft-history-dialog" id="draft-history-dialog" aria-labelledby="draft-dialog-title">
<header><h3 id="draft-dialog-title">草稿版本</h3><button type="button" data-draft="close" aria-label="關閉草稿對話框">關閉</button></header>
<div class="draft-history-body">
<div data-draft-clear hidden><p>將清空這一床的 ISBAR 五欄、覆核勾選和簽認輸入，並自動儲存。原始來源、首次原稿與已發布版本都會保留。</p><p>清空後可在這個分頁按「復原」取回草稿，仍需重新核對。</p></div>
<div data-draft-versions hidden><label for="draft-version">選擇草稿版本</label>
<select id="draft-version" aria-describedby="draft-version-hint"></select>
<p id="draft-version-hint">這裡只列本分頁同一輪的編輯紀錄。選回後會儲存為目前草稿，清除覆核勾選和簽認輸入，請重新核對。</p>
<div class="draft-history-preview"></div></div></div>
<footer class="draft-history-actions"><button type="button" data-draft="cancel" autofocus>取消</button>
<button type="button" data-draft="restore" hidden>選回此版本</button>
<button type="button" data-draft="confirm-clear" hidden>確認清空草稿</button></footer></dialog>"#,
        cs.manual as u8, cs.versions.len(), cs.details.round.rejections, cs.updated as u8,
    )
}

/// 每個疑點現在等誰處理。
pub(super) fn waiting(cs: &CaseState) -> String {
    use crate::questions::{turn, Wait};
    let count = |who| cs.questions.iter().filter(|q| turn(cs, q) == who).count();
    let rows = [(count(Wait::Giver), "交班者回覆"), (count(Wait::Admin), "教學管理者覆核"), (count(Wait::Receiver), "接班者核對")];
    rows.iter().filter(|(n, _)| *n > 0).map(|(n, who)| format!("{n} 題等{who}")).collect::<Vec<_>>().join("，")
}

pub(super) fn questions(cs: &CaseState, role: Role, post: &str, rev: i64) -> String {
    let mut content = String::new();
    if !cs.details.return_reason.is_empty() && cs.phase == Phase::Review {
        w!(
            content,
            "<p class=\"nd-notice nd-alert\"><strong>{}</strong>　{}<br>內容不改也要重發時，在下方「覆核與修改說明」另起一行寫「保留」和原因。</p>",
            if cs.details.return_reason.starts_with("交班者撤回") { "你已撤回，修訂後重新發布" } else { "接班者退回" },
            e(&cs.details.return_reason)
        );
    }
    if cs.details.new_answer && role == Role::Incoming {
        content.push_str("<p class=\"nd-notice\">稿件已改版，或交班者有新的回覆。先前的疑點請讀完後重新確認。</p>");
    }
    for (i, q) in cs.questions.iter().enumerate() {
        if role == Role::Admin && cs.details.question_decisions.get(&q.id)
            .is_none_or(|d| d.escalation.is_empty()) { continue; }
        let field = cs
            .details
            .question_fields
            .get(&q.id)
            .map_or("整份交班稿", String::as_str);
        let asker = actor_label(q.asked_by.as_deref(), "接班者");
        let at = cs
            .events
            .iter()
            .filter(|ev| ev.label == "提出交班疑點")
            .nth(i)
            .map(|v| fmt_time(v.at.as_str()))
            .unwrap_or_default();
        w!(
            content,
            r#"<article class="nd-question"><small>第 {} 版 · {} · {} · {}</small><p><strong>疑點 {}</strong>　{}</p>"#,
            q.version,
            e(field),
            e(&asker),
            at,
            i + 1,
            e(&q.text)
        );
        if !q.answer.is_empty() {
            let name = actor_label(q.answered_by.as_deref(), "交班者");
            w!(
                content,
                "<p class=\"nd-answer\"><b>{} 回覆</b>　{}</p>",
                e(&name),
                e(&q.answer)
            );
        } else if role == Role::Outgoing {
            content.push_str(&mini_form(
                post,
                rev,
                "answer",
                &hidden("qid", &q.id),
                "交班者回覆",
                "text",
                "請寫下查證結果與依據…",
                "儲存回覆",
            ));
        } else {
            content.push_str("<p>等待交班者回覆。</p>");
        }
        content += &decision_controls(cs, role, q, post, rev);
        content.push_str("</article>");
    }
    content
}

fn decision_controls(
    cs: &CaseState,
    role: Role,
    question: &crate::QuestionItem,
    post: &str,
    rev: i64,
) -> String {
    use crate::questions::substantive_reply;
    let version = cs.versions.len();
    let id = hidden("qid", &e(&question.id));
    let decision = cs.details.question_decisions.get(&question.id);
    let blocked = decision.is_some_and(|d| d.blocked(version));
    let replied = substantive_reply(&question.answer);
    let mut html = String::new();
    if let Some(d) = decision {
        if let Some((reply, reason)) = d.prior_replies.last() {
            w!(
                html,
                "<p>上次回覆　{}</p><p>接班者請補充　{}</p>",
                e(reply),
                e(reason)
            );
        }
        if !d.escalation.is_empty() {
            w!(
                html,
                "<p class=\"nd-notice{}\">{}　{}</p>",
                if blocked { " nd-alert" } else { "" },
                if blocked { "重大疑點" } else { "原重大疑點" },
                e(&d.escalation)
            );
            if blocked {
                html += if cs.phase == Phase::Receive && role == Role::Admin {
                    "<p>請對照下方來源和雙方的說法，留下查核依據。資料不足時先不要送出，承接會繼續暫停。</p>"
                } else if cs.phase == Phase::Receive && question.answer.trim().is_empty() {
                    "<p>先等交班者回覆，有具體回覆以後由教學管理者查核。完成前暫停承接。</p>"
                } else if cs.phase == Phase::Receive && !replied {
                    "<p>交班者只有簡單回應。接班者請先按「要求補充回覆」，補充後由教學管理者查核。完成前暫停承接。</p>"
                } else if cs.phase == Phase::Receive {
                    "<p>請教學管理者到後台開啟本床，核對回覆並留下依據。完成前暫停承接。</p>"
                } else {
                    "<p>交班者先回覆並發布新版，發布後再請教學管理者到後台核對。</p>"
                };
            } else {
                w!(html, "<p>管理者已覆核本版　{}</p>", e(&d.release_note));
                if d.confirmed_version != version && cs.phase == Phase::Receive {
                    html += "<p>接下來由接班者重新閱讀，並確認這一題。</p>";
                }
            }
        }
        if !d.task.is_empty() {
            w!(
                html,
                "<p>已建立待辦 {}，請核對目前追蹤進度。</p>",
                e(&d.task)
            );
        }
        if d.confirmed_version == version {
            if let Some(plan) = d.plan.as_ref().filter(|_| d.task.is_empty()) {
                w!(
                    html,
                    "<p class=\"nd-notice\">簽認承接時建立追蹤單　{} · {} · {}</p>",
                    e(&plan.note),
                    e(&plan.owner),
                    e(&plan.schedule())
                );
            } else {
                w!(
                    html,
                    "<p class=\"nd-notice\">接班者已核對本版　{}</p>",
                    e(&d.reason)
                );
            }
        } else if d.confirmed_version > 0 {
            html += "<p>版本已變動，請依新稿重新判斷。</p>";
        }
    }
    if cs.phase != Phase::Receive {
        return html;
    }
    if role == Role::Admin && blocked && replied {
        html += &mini_form(
            post,
            rev,
            "questionRelease",
            &id,
            "管理者查核依據",
            "text",
            "請說明原件、裁決與後續責任…",
            "完成覆核，請接班者再確認",
        );
        return html;
    }
    if role != Role::Incoming {
        return html;
    }
    if !question.answer.is_empty() && !replied {
        html += "<p class=\"nd-notice nd-alert\">目前只有簡單回應，請要求補充實際查核結果。</p>";
    }
    let decided = decision.is_some_and(|d| d.confirmed_version == version);
    if !blocked && replied && !decided {
        html += &mini_form(
            post,
            rev,
            "questionDecision",
            &format!("{id}{}", hidden("key", "confirm")),
            "本版核對依據",
            "text",
            "先勾選已閱讀，再說明查過的原件及結論…",
            "已查明，確認此題",
        );
        if decision.is_none_or(|d| d.task.is_empty() && d.escalation.is_empty()) {
            let fields = format!(
                r#"{id}{}<label class="nd-field">待查事項<textarea name="text" rows="2" minlength="4" maxlength="1200" required placeholder="請說明要追蹤的事項與依據…"></textarea></label>
<div class="track-fields"><label>負責班別<select name="shift" required><option value="">請選擇</option><option>白班</option><option>小夜班</option><option>大夜班</option></select></label>
<label>代理人<select name="backupShift" required><option>值班護理主管</option><option>白班</option><option>小夜班</option><option>大夜班</option></select></label>
<label>日期<input name="dueDate" type="date" value="{}" required></label><label>追蹤時間（臺灣）<input name="due" type="time" required></label></div>"#,
                hidden("key", "followup"),
                crate::clinical::taipei_date(ISO8601::now_ms())
            );
            html += &disc(
                "nd-inline-disclosure",
                "question-followup",
                false,
                "結果尚未取得，指定追蹤責任",
                &post_act(
                    post,
                    rev,
                    "questionDecision",
                    "nd-mini-form",
                    &fields,
                    &sub_btn(false, "", "轉追蹤，待承接時建單"),
                ),
            );
        }
    }
    if !question.answer.trim().is_empty() {
        html += &disc(
            "nd-inline-disclosure",
            "question-return",
            false,
            "回答不完整，請交班者再說明",
            &mini_form(
                post,
                rev,
                "questionDecision",
                &format!("{id}{}", hidden("key", "return")),
                "需補充的內容",
                "text",
                "請說明缺少的資訊…",
                "要求補充回覆",
            ),
        );
    }
    if !blocked {
        html += &disc(
            "nd-inline-disclosure",
            "question-escalation",
            false,
            "有重大疑慮，暫停承接",
            &mini_form(
                post,
                rev,
                "questionDecision",
                &format!("{id}{}", hidden("key", "escalate")),
                "重大疑點與原因",
                "text",
                "請說明需要管理者核對的風險…",
                "升級至教學管理者",
            ),
        );
    }
    html
}

pub(super) fn diff(label: &str, before: &str, after: &str) -> String {
    let changed = compare(before, after);
    let count = changed.len();
    let mut html = String::new();
    for (field, old, new) in changed {
        w!(
            html,
            r#"<section class="draft-diff"><h4>{} 欄</h4><div><div><small>修改前</small><p>{}</p></div><div><small>目前內容</small><p>{}</p></div></div></section>"#,
            e(field),
            e(&old),
            e(&new)
        );
    }
    if count == 0 {
        html.push_str("<p>兩份文字相同。</p>");
    }
    disc(
        "nd-card nd-disclosure",
        "diff",
        false,
        &format!("{}　{} 欄變更", e(label), count),
        &div_c("nd-extra-body", &html),
    )
}

pub(super) fn comparison(cs: &CaseState, user: Role) -> String {
    let mut out = String::new();
    if matches!(user, Role::Outgoing | Role::Admin) {
        if let Some(initial) = &cs.initial_generated_draft {
            let sources = cs
                .sources
                .iter()
                .filter(|r| r.time.as_ref() <= initial.cutoff.as_str())
                .cloned()
                .collect::<Vec<_>>();
            let short = match initial.engine.as_ref() {
                "rust-model" => "本機模型",
                "rust-template" => "固定範本",
                _ => "舊版範本",
            };
            let detail = format!(
                r#"<div class="nd-extra-body" data-snapshot="first" data-source-ctx="首次原稿 · 截點 {}"><p>{} · {}</p>{}<div hidden>{}</div></div>"#,
                e(&initial.cutoff),
                e(&cs.details.round.model),
                e(&cs.details.round.prompt),
                isbar::paper(&initial.text, &sources),
                render_sources_list(&sources, false)
            );
            out += &disc(
                "nd-card nd-disclosure",
                "first-draft",
                false,
                &format!("{short}首次原稿"),
                &detail,
            );
            out += &diff("首次原稿與目前稿件", &initial.text, &cs.draft);
        }
    }
    if cs.phase == Phase::Review && user == Role::Outgoing {
        if let Some(v) = cs.versions.last() {
            out += &diff("前版與修訂稿", &v.text, &cs.draft);
        }
    } else if cs.versions.len() > 1
        && user != Role::Executor
        && user != Role::System
        && cs.phase.is_published()
    {
        let versions = &cs.versions;
        out += &diff(
            "本版與前版差異",
            &versions[versions.len() - 2].text,
            &versions.last().unwrap().text,
        );
    }
    out
}

/// 起草前就能看到模型會收到的全部內容，和實際送出的用同一個函式組成。
pub(super) fn model_prompt(sources: &[SourceRecord]) -> String {
    sources
        .iter()
        .find(|s| s.id.ends_with("-P2"))
        .and_then(|s| s.fields.as_ref()?.iter().find(|f| f.label == "本班病況"))
        .and_then(|f| crate::generation::observation_prompt(f.text.trim(), crate::generation::PROMPT))
        .unwrap_or_default()
}

/// 拿掉模型格式標記，讓人看得懂送進去的指示與那一句病況。
pub(super) fn readable_prompt(input: &str) -> String {
    input
        .replace("<|system|>", "指示　")
        .replace("<|user|>", "\n輸入　")
        .replace("<|assistant|>", "")
        .replace("<|end|>", "")
}

/// Offer only the exact P2 source that was sent to this attempt. Model
/// output, old rounds, unverified dialogues and published text never enter
/// this control. The ordinary manual editor handles saving and re-review.
fn direct_observation(id: CaseId, cs: &CaseState, role: Role) -> Option<String> {
    let run = &cs.details.round;
    if role != Role::Outgoing
        || cs.phase != Phase::Review
        || !cs.manual
        || run.engine != "model"
        || run.status != "fallback"
        || run.raw.trim().is_empty()
        || run.model != crate::generation::MODEL
        || run.prompt != crate::generation::PROMPT
        || run.id.is_empty()
    {
        return None;
    }
    let inputs = Workflow::drafting_input(id, cs).ok()?;
    let key = format!("{}-P2", id.as_str());
    let mut rows = inputs.sources.iter().filter(|s| s.id == key);
    let source = rows.next()?;
    if rows.next().is_some() { return None; }
    let value = source.fields.as_ref()?.iter().find(|f| f.label=="本班病況")?.text.trim();
    if value.is_empty() || crate::generation::observation_prompt(value, &run.prompt)? != run.model_input {
        return None;
    }
    let line = format!("本班病況　{}{}", value, crate::clinical::source_token(source));
    Some(format!(
        r#"<div class="source-correction" data-source-correction hidden>
<p>請先核對上方來源。下方只帶入本班病況原句及來源代碼，不使用已攔下的模型文字。S 欄已有內容時不覆蓋。</p>
<button class="nd-button" type="button" data-use-original="{}" data-original-case="{}" disabled>把已核對原文帶入 S 欄</button></div>"#,
        e(&line), id.as_str()
    ))
}

/// 每個核對項目旁列出來源原句。欄位沿用病況摘要的對應，不另抄一份。
pub(super) fn check_fact(id: CaseId, cs: &CaseState, key: ReviewKey) -> String {
    let labels: &[&str] = match key {
        ReviewKey::Medication => &["用藥變動"],
        ReviewKey::Allergy => &["過敏紀錄"],
        ReviewKey::Pending => &["檢驗／檢查", "檢查排程"],
        ReviewKey::Followup => &["交班追蹤", "追蹤補充"],
    };
    Workflow::patient_profile(id, Some(cs))
        .fields
        .iter()
        .filter(|f| labels.contains(&f.label.as_ref()))
        .filter(|f| {
            cs.sources
                .iter()
                .any(|s| s.id == f.source_id && s.version == f.version)
        })
        .map(|f| {
            format!(
                r#"{} <button type="button" class="isbar-ref" data-cite-id="{}" data-cite-version="{}">{} · {}</button>"#,
                e(&f.text),
                e(&f.source_id),
                e(&f.version),
                e(f.source_id.rsplit('-').next().unwrap_or("")),
                e(&f.time)
            )
        })
        .collect::<Vec<_>>()
        .join("<br>")
}

pub(super) fn review_intro(id: CaseId, cs: &CaseState, role: Role, url: &str, rev: i64) -> String {
    let run = &cs.details.round;
    let mut out = questions(cs, role, url, rev);
    let retired = run.engine == "model"
        && (run.model != crate::generation::MODEL || run.prompt != crate::generation::PROMPT);
    if retired && !cs.manual {
        out.push_str("<p class=\"nd-notice nd-alert\">這是已退役模型或舊提示的草稿，無法直接發布。請從下方切換人工交班並依原始紀錄重寫。</p>");
    } else if run.engine == "model" && run.status == "generated" {
        w!(
            out,
            r#"<p class="nd-notice">本機模型初稿 · {:.1} 秒。模型只整理 S 欄「本班病況」的標點與空白，其他欄位由固定規則帶入。請逐欄核對引用、內容及遺漏。</p>"#,
            run.generation_ms as f64 / 1000.
        );
    }
    if !run.raw.is_empty() && run.engine == "model" {
        let original = cs
            .sources
            .iter()
            .find(|s| s.id.ends_with("-P2"))
            .and_then(|s| s.fields.as_ref())
            .and_then(|fields| fields.iter().find(|f| f.label == "本班病況"))
            .map_or("未取得本班病況", |f| f.text.as_ref());
        let rejected = run.status == "fallback" || retired;
        out += &disc(
            "nd-inline-disclosure",
            "raw-model",
            rejected,
            if rejected {"對照原始紀錄與已攔下的回覆"}else{"查看模型原始回覆與版本"},
            &format!(
                "<p>{} · {}</p><h4>模型實際收到的指示與文字</h4><pre class=\"v4-pre\">{}</pre><h4>本班病況原文</h4><pre class=\"v4-pre\">{}</pre><h4>{}</h4><pre class=\"v4-pre\">{}</pre>{}",
                e(&run.model),
                e(&run.prompt),
                e(&readable_prompt(&run.model_input)),
                e(original),
                if rejected {"模型文字已攔下，請依原文自行撰寫"}else{"模型回覆"},
                e(&run.raw),
                direct_observation(id,cs,role).unwrap_or_default()
            ),
        );
    }
    let checks = if cs.draft.trim().is_empty() {
        vec![]
    } else {
        blocked(id, cs)
    };
    w!(
        out,
        r#"<div class="review-findings" data-findings role="status" aria-live="polite"{}>{}</div>"#,
        if checks.is_empty() { " hidden" } else { "" },
        e(&checks.join("\n"))
    );
    out.push_str(r#"<p class="findings-next">目前不能發布。由交班護理師改好上面列出的地方，再重新核對。對來源有疑問時，先請值班護理主管查證。</p>"#);
    let pending = crate::clinical::pending(id, cs);
    let items = pending
        .iter()
        .map(|p| format!("<li>{}</li>", e(p)))
        .collect::<String>();
    w!(
        out,
        r#"<details class="nd-inline-disclosure review-guidance" data-review-guidance{}><summary>發布前待回查 <span>{}</span></summary><ul>{items}</ul><p>能改就改回原文或刪除。確認要保留時，在下方「覆核與修改說明」每項寫一行，先寫代號，再寫至少四個字的依據，例如「N01 本班親自給藥，已補記用藥單」。「待確認」要寫由誰、何時去查，例如「Q01 請小夜班於 20:00 前向家屬詢問」。接班者會看到這些依據。</p></details>"#,
        if pending.is_empty() {
            " hidden"
        } else {
            " open"
        },
        pending.len()
    );
    out
}

/// 「帶入本床原文」會帶進來的五欄。
fn fill_text(id: CaseId, cs: &CaseState) -> Option<String> {
    fill_from(id, cs, |_| true)
}
fn fill_from(id: CaseId, cs: &CaseState, keep: impl Fn(&crate::SourceRecord) -> bool) -> Option<String> {
    let fx = Workflow::fixtures().fixture(id);
    let mut sources = Workflow::drafting_input(id, cs).ok()?.sources;
    sources.retain(keep);
    let text = Workflow::compile_draft(fx, &sources).ok()?;
    Some(Workflow::identified(fx, &cs.sources, &text))
}

/// 拿掉系統在載入補充來源時自己加上去的那一行，剩下的才是交班者的稿。
pub(crate) fn own_lines(text: &str) -> String {
    text.lines().filter(|line| !line.contains(crate::workflow::SUPPLEMENT)).collect::<Vec<_>>().join("\n")
}
/// 這份稿是不是帶入以後一個字都沒改。
pub(crate) fn untouched_fill(id: CaseId, cs: &CaseState, text: &str) -> bool {
    let own = own_lines(text);
    // 載入補充來源以前帶入的稿，整理時還沒有那一筆。
    let earlier = fill_from(id, cs, |s| !crate::workflow::SUPPLEMENT.starts_with(s.title.as_ref()));
    [fill_text(id, cs), earlier].into_iter().flatten().any(|full| crate::clinical::same_text(&full, &own))
}

/// 模型或範本沒有成稿時，不必從空白開始打。帶入的是已核對來源的原文，仍須逐欄核對。
/// 選 A 自行撰寫的床不提供，以免影響人工計時。
/// 帶入的文字和固定範本出自同一套規則，C 停用時一起停用。
pub(super) fn source_fill(id: CaseId, cs: &CaseState, url: &str, rev: i64, paused: bool) -> String {
    if !cs.manual
        || !crate::isbar::blank(&cs.draft)
        || matches!(cs.details.round.engine.as_str(), "" | "manual")
    {
        return String::new();
    }
    if paused {
        return "<p>固定範本已停用，這裡暫時不能一次帶入原文。請用各欄的「加入來源」逐筆帶入。</p>".into();
    }
    let Some(text) = fill_text(id, cs) else {
        return String::new();
    };
    format!(
        "<p>也可以先帶入本床來源原文，再逐欄核對和修改。</p>{}",
        post_act(
            url,
            rev,
            "edit",
            "",
            &format!("{}{}", hidden("onlyEmpty", "yes"), hidden("draft", &e(&text))),
            &sub_btn(true, " data-source-fill", "帶入本床原文到五欄")
        )
    )
}

/// 接班者也要知道這份稿怎麼來的、模型動過哪一句，以及發布前有沒有人改過。
pub(super) fn drafted_by(v: &crate::VersionSnapshot, cs: &CaseState) -> String {
    let how = match v.generation.as_ref().map(|g| g.engine.as_ref()) {
        _ if v.manual => "人工撰寫或帶入來源原文，未採用模型文字",
        Some("rust-model") => "本機模型只整理 S 欄「本班病況」這一句的標點，其餘由固定規則從來源帶入",
        Some("rust-template") => "固定範本依規則從來源帶入，未使用模型",
        Some("n8n-template") => "舊版固定範本依規則從來源帶入，未使用模型",
        _ => "未記錄起草方式，請向交班者確認",
    };
    let edited = cs
        .initial_generated_draft
        .as_ref()
        .filter(|_| !v.manual)
        .map(|first| crate::clinical::edited_fields(&first.text, &v.text))
        .unwrap_or_default();
    let mut out = how.to_owned();
    if !edited.is_empty() {
        w!(out, "。發布前人工改過 {} 欄", edited.join("、"));
    }
    // 保留改寫的理由要讓讀稿的人看到，不必回頭查操作紀錄。有逐項清單時由 `differences` 顯示。
    let notes = &cs.details.round.field_notes;
    let listed = notes.contains_key(&format!("v{} 差異", v.number));
    if let Some(note) = notes.get(&format!("v{}", v.number)).filter(|_| !listed) {
        let lines: Vec<_> = note.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
        w!(out, "。交班者的覆核說明「{}」", e(&lines.join("；")));
    } else if let Some(why) = notes.get(&format!("v{}", v.number)).and_then(|note| crate::clinical::kept(note)) {
        w!(out, "。交回後沒有改稿，交班者的依據「{}」", e(why));
    }
    out
}

/// 這一版和來源不同的每一處，連同交班者寫的依據。接班者不必自己比對，也知道 W01 說的是哪一句。
pub(super) fn differences(v: &crate::VersionSnapshot, cs: &CaseState) -> String {
    let notes = &cs.details.round.field_notes;
    let Some(items) = notes.get(&format!("v{} 差異", v.number)) else {
        return String::new();
    };
    let note = notes.get(&format!("v{}", v.number)).map_or("", String::as_str);
    let mut rows = String::new();
    for item in items.lines() {
        let code = item.split('　').next().unwrap_or_default();
        let gap = |c: char| c.is_whitespace() || c == '：' || c == ':';
        let own = |line: &'_ str| line.trim().strip_prefix(code).filter(|rest| rest.starts_with(gap)).map(str::to_owned);
        let why = note.lines().find_map(own).unwrap_or_default();
        let why = why.trim_start_matches(gap);
        w!(rows, "<li>{}<p>依據　{}</p></li>", e(item), e(why));
    }
    let title = format!("這一版和來源不同的地方 <span>{} 處</span>", items.lines().count());
    disc("nd-inline-disclosure differences", &format!("differences-{}", v.number), true, &title, &format!("<ul>{rows}</ul>"))
}

/// 最近一次發布之後若已撤回，傳回那筆紀錄。
pub(super) fn recalled(cs: &CaseState) -> Option<&crate::AuditEvent> {
    cs.events
        .as_slice()
        .iter()
        .rev()
        .find(|ev| ev.label == crate::RECALLED || ev.label.starts_with("H2 覆核並發布 v"))
        .filter(|ev| ev.label == crate::RECALLED)
}

/// 發布後才發現錯誤時的更正入口。承接前後走同一條路，承接後多了要先通知誰。
pub(super) fn recall_form(url: &str, rev: i64, version: usize, accepted: bool) -> String {
    let (title, lede) = if accepted {
        (
            "承接後發現錯誤？撤回並更正這一版",
            "請先口頭通知接班者、待辦執行者和當班主管。撤回後這一版標示已撤回，回到覆核。修訂並重新發布後，接班者要重新閱讀和承接，這段期間不能登錄待辦進度。",
        )
    } else {
        (
            "發現錯誤？承接前可撤回這一版",
            "這一版會留在紀錄並標示已撤回，接班者不能再承接，修訂後重新核對與發布。",
        )
    };
    let form = post_act(
        url,
        rev,
        "recall",
        "nd-mini-form",
        // 另一個分頁先撤回重發時，這裡寫的原因不能帶到新的一版。
        &format!(
            r#"{}<label class="nd-field">撤回原因<textarea name="text" required minlength="4" maxlength="1200" rows="2" placeholder="例如血氧數值與來源不符，不寫姓名"></textarea></label>"#,
            hidden("version", &version.to_string())
        ),
        &sub_btn(true, "", "撤回並回到覆核"),
    );
    disc("nd-inline-disclosure", "recall", false, title, &format!("<p>{lede}</p>{form}"))
}

/// 重新核對期間，接班者與執行者看到的提示。已承接的待辦不能因此停下。
pub(super) fn superseded(cs: &CaseState, user: Role) -> String {
    let Some(last) = cs.versions.last().filter(|_| cs.phase == Phase::Review) else {
        return String::new();
    };
    let ongoing = cs.tasks.iter().any(|t| crate::clinical::ongoing(cs, t));
    let (title, detail) = match recalled(cs) {
        // 撤回原因屬於交接討論，待辦執行者只需要知道狀態。
        Some(ev) => (
            "交班者已撤回上一版，請勿再依該版交班".to_owned(),
            if matches!(user, Role::Executor | Role::System) {
                String::new()
            } else {
                format!("{}。{} 撤回。", e(ev.detail.trim_end_matches('。')), fmt_time(ev.at.as_str()))
            },
        ),
        None => (format!("第 {} 版正在重新核對", last.number), String::new()),
    };
    // 只有接班護理師能閱讀和承接，執行者看到的是自己做得到的事。
    let next = match (user, ongoing) {
        (Role::Executor, true) => "已承接的待辦請持續追蹤，等接班護理師承接新版後再登錄進度。",
        (Role::Executor, false) => "接班護理師承接新版後，待辦會再開放登錄。",
        (_, true) => "已承接的待辦由原負責人持續追蹤，進度等新版承接後再登錄。其他內容等新版發布後再閱讀與承接。",
        (_, false) => "新版發布後再閱讀與承接。",
    };
    div_c(
        "nd-notice nd-alert",
        &format!("<strong>{title}</strong><p>{detail}{next}</p>"),
    )
}

pub(super) fn withdrawn(cs: &CaseState, version: usize) -> bool {
    let mark = format!("第 {version} 版　");
    cs.events
        .as_slice()
        .iter()
        .any(|ev| ev.label == crate::RECALLED && ev.detail.starts_with(&mark))
}

pub(super) fn task_progress(
    cs: &CaseState,
    t: &TaskItem,
    role: Role,
    url: &str,
    rev: i64,
) -> String {
    let mut out = String::new();
    let current = latest(cs, t);
    let transfer = current.is_some_and(|p| p.state == "transfer");
    let now = ISO8601::now_ms();
    if !t.done && current.is_some_and(|p| p.overdue(now)) {
        out.push_str(r#"<p class="nd-notice nd-alert" role="status">追蹤已逾時。請聯繫原負責人、代理人及值班主管，核對後補登處理紀錄。</p>"#);
    }
    if !t.done && transfer {
        out += &p_cls("nd-notice", &e(&format!("{}。交接確認前，原負責人須持續追蹤。", triage::tracking_label(cs, t))));
    }
    if let Some(steps) = cs.details.tracks.get(t.id.as_ref()) {
        out.push_str("<ol class=\"trace-list\">");
        for step in steps {
            let due = if step.due.is_empty() {
                String::new()
            } else {
                let who = if step.state == "transfer" {
                    format!("待{}接手", step.shift)
                } else {
                    step.owner.clone()
                };
                format!(" · {} · {}", e(&who), e(&step.schedule()))
            };
            w!(
                out,
                "<li><small>{}　{}{} </small><p>{}</p></li>",
                fmt_time(&step.at),
                status_label(&step.state),
                due,
                e(&step.note)
            );
        }
        out.push_str("</ol>");
    }
    let id = hidden("tid", &e(&t.id));
    if transfer && role == Role::Incoming {
        out += &post_act(
            url,
            rev,
            "receiveTask",
            "nd-mini-form",
            &format!(
                "{id}{}{}",
                hidden("key", "received"),
                hidden("result", "已查閱前班紀錄與期限，確認接手。")
            ),
            &sub_btn(false, "", "確認接手跨班追蹤"),
        );
    } else if transfer {
        out.push_str("<p>等待接班者確認接手，確認後才能回填。</p>");
    } else if t.done {
        if current.is_none() {
            out += &p_cls("nd-task-result", &e(&t.result));
        }
        w!(
            out,
            "<small>執行者　{} · {}</small>",
            e(&actor_label(t.completed_by.as_deref(), &t.owner)),
            fmt_time(&t.at)
        );
    } else if role == Role::Executor {
        let clock = ISO8601::format_ms(now + 8 * 3_600_000);
        let clock = format!("{}/{} {}", clock[5..7].trim_start_matches('0'), clock[8..10].trim_start_matches('0'), &clock[11..16]);
        let chosen = current.map_or("小夜班", |p| p.shift.as_str());
        let shifts = opts_html(
            &[("白班", "白班"), ("小夜班", "小夜班"), ("大夜班", "大夜班")],
            chosen,
        );
        let backup = opts_html(
            &[("值班護理主管", "值班護理主管"), ("白班", "白班責任護理師"), ("小夜班", "小夜班責任護理師"), ("大夜班", "大夜班責任護理師")],
            current.filter(|p| !p.backup_shift.is_empty()).map_or("值班護理主管", |p| &p.backup_shift),
        );
        // 只補一句紀錄時，進度照上次的，不會被改回「執行中」。
        let state = current.map(|p| p.state.as_str()).filter(|s| ["waiting", "followup"].contains(s)).unwrap_or("working");
        let states = opts_html(&[("working", "執行中"), ("waiting", "等待外部結果"), ("followup", "需再次追蹤"), ("transfer", "交由下一班")], state);
        let today = crate::clinical::taipei_date(now);
        // Keep an undated legacy time explicitly undated until the user confirms a date.
        let date = current.map_or(today.as_str(), |p| p.due_date.as_str());
        let form = format!(
            r#"<p class="nd-version-meta">追蹤時間填這台電腦的臺灣時間，現在是 {clock}，不是教材上的日期。跨日請調整日期。移交時請選接手班別及另一位代理人。重新整理可更新逾時提示。</p>
<div class="track-fields"><label>目前進度<select name="key">{states}</select></label><label>負責班別<select name="shift">{shifts}</select></label><label>代理人<select name="backupShift" required>{backup}</select></label></div>
<div class="track-fields"><label>下次追蹤日期<input name="dueDate" type="date" value="{}" required></label><label>下次追蹤時間<input name="due" type="time" value="{}" required></label></div><label class="nd-field">處理紀錄<textarea name="result" rows="2" required maxlength="1200" placeholder="例如已查詢，結果尚待回傳…"></textarea></label>{}"#,
            e(date),
            e(current.map_or("", |p| &p.due)),
            sub_btn(false, "", "儲存追蹤進度")
        );
        out += &post_act(url, rev, "track", "nd-mini-form", &id, &form);
        out += &disc(
            "nd-inline-disclosure",
            "close-task",
            false,
            "結果已確認，登錄結案",
            &mini_form(
                url,
                rev,
                "complete",
                &id,
                "執行結果",
                "result",
                "請確認後續追蹤已完成，再填入結果…",
                "登錄完成結果",
            ),
        );
    } else {
        out.push_str("<p>由待辦執行者登錄處理進度與結果。</p>");
    }
    out
}

/// `own` 為真時才列出被擋下的稿件內容，接班者看不到未發布的文字。
pub(super) fn timeline(cs: &CaseState, srcs: &[SourceRecord], user: Role) -> String {
    let own = matches!(user, Role::Outgoing | Role::Admin);
    let mut sorted = srcs.iter().collect::<Vec<_>>();
    sorted.sort_by_key(|s| &s.time);
    let mut items = String::new();
    for src in sorted {
        let kind = if src.time.as_ref() > "15:00" {
            "補充"
        } else {
            "本班"
        };
        w!(
            items,
            r#"<li data-time-kind="{}"><time>{}</time><div><button type="button" class="timeline-open" data-cite-id="{}" data-cite-version="{}">{} · {}</button><p>{}</p></div></li>"#,
            kind,
            e(&src.time),
            e(&src.id),
            e(&src.version),
            e(&src.title),
            e(&src.version),
            e(&src.text)
        );
    }
    // 發布、撤回和擋下照時間排在一起，才看得出撤回的是哪一版。
    let mut moves = Vec::new();
    for v in &cs.versions {
        let row = format!(
            r#"<li data-time-kind="修訂"><time>{}</time><div><strong>第 {} 版發布</strong><p>來源截點 {} · {} 筆來源</p></div></li>"#,
            fmt_time(v.at.as_str()),
            v.number,
            e(&v.cutoff),
            v.sources.len()
        );
        moves.push((ISO8601::parse_any_ms(v.at.as_str()), row));
    }
    for ev in cs.events.as_slice().iter().filter(|ev| ev.label == crate::RECALLED || (own && ev.label == crate::BLOCKED)) {
        // 和操作紀錄同一條規則：執行者與系統監看員只看得到狀態。
        let detail = if matches!(user, Role::Executor | Role::System) {
            String::new()
        } else {
            format!("<p>{}</p>", e(&ev.detail))
        };
        let row = format!(
            r#"<li data-time-kind="修訂"><time>{}</time><div><strong>{}</strong>{detail}</div></li>"#,
            fmt_time(ev.at.as_str()),
            e(&ev.label)
        );
        moves.push((ISO8601::parse_any_ms(ev.at.as_str()), row));
    }
    moves.sort_by_key(|(at, _)| *at);
    items.extend(moves.into_iter().map(|(_, row)| row));
    for t in cs.tasks.iter() {
        if let Some(traces) = cs.details.tracks.get(t.id.as_ref()) {
            for step in traces {
                w!(
                    items,
                    r#"<li data-time-kind="追蹤"><time>{}</time><div><strong>{} · {}</strong><p>{}</p></div></li>"#,
                    fmt_time(&step.at),
                    e(&step.owner),
                    status_label(&step.state),
                    e(&step.note)
                );
            }
        }
        if !t.done {
            w!(
                items,
                r#"<li data-time-kind="未結"><time>未結</time><div><strong>{}</strong><p>{}</p></div></li>"#,
                e(&t.title),
                e(latest(cs, t).map_or(t.owner.as_ref(), |p| &p.owner))
            );
        }
    }
    disc(
        "nd-card nd-disclosure",
        "timeline",
        false,
        "班別與病況時間軸",
        &format!(
            r#"<div class="nd-extra-body"><label class="time-filter">顯示紀錄<select data-time-filter><option value="all">全部紀錄</option><option value="change">補充與修訂</option><option value="open">追蹤與未結事項</option></select></label><ol class="handoff-timeline">{items}</ol></div>"#
        ),
    )
}

#[cfg(test)]
mod draft_tool_tests {
    use super::*;
    use crate::workflow::ActionPayload;

    const ID: CaseId = CaseId::Eval04;

    fn generated() -> CaseState {
        let start = Workflow::initial_state();
        let request = ActionPayload {
            confirmed: Some(true),
            ..Default::default()
        };
        let mut state = Workflow::apply(
            &start[ID.idx()],
            ID,
            "generate",
            &request,
            false,
            ISO8601::now_ms(),
        )
        .unwrap();
        state.initial_generated_draft = Some(std::sync::Arc::new(crate::InitialGeneratedDraft {
            text: state.draft.clone(),
            cutoff: state.cutoff.to_string(),
            engine: std::borrow::Cow::Borrowed("template"),
            at: None,
            reason: None,
            execution_id: None,
        }));
        state.checks = ReviewKey::ALL.to_vec();
        state
    }

    fn page(state: &CaseState, role: Role) -> String {
        let portal = if matches!(role, Role::System | Role::Admin) {
            Portal::Back
        } else {
            Portal::Front
        };
        case_page(portal, role, ID, state, 21, 99, None, None)
    }

    #[test]
    fn rejected_model_can_offer_only_its_verified_local_source() {
        let mut state = generated();
        state.manual = true;
        state.draft.clear();
        let src = Workflow::drafting_input(ID, &state).unwrap().sources;
        let note = src.iter().find(|s| s.id.ends_with("-P2")).unwrap();
        let text = note.fields.as_ref().unwrap().iter().find(|f| f.label == "本班病況").unwrap().text.trim();
        let mut trial = crate::generation::round("model");
        trial.status = "fallback".to_owned();
        trial.raw = "已攔截字詞".to_owned();
        trial.model_input = crate::generation::observation_prompt(text, &trial.prompt).unwrap();
        state.details.round = trial;
        let html = direct_observation(ID, &state, Role::Outgoing).unwrap();
        assert!(html.contains(&e(text)) && html.contains(&crate::clinical::source_token(note)));
        assert!(!html.contains("已攔截字詞"));
        for user in [Role::Incoming, Role::Executor, Role::Admin, Role::System] {
            assert!(direct_observation(ID, &state, user).is_none());
        }
        assert!(direct_observation(CaseId::Eval01, &state, Role::Outgoing).is_none());
        state.phase = Phase::Receive;
        assert!(direct_observation(ID, &state, Role::Outgoing).is_none());
        state.phase = Phase::Review;
        state.details.round.model_input.push('x');
        assert!(direct_observation(ID, &state, Role::Outgoing).is_none());
    }

    #[test]
    fn only_outgoing_review_has_draft_controls() {
        let mut state = generated();
        let html = page(&state, Role::Outgoing);
        for action in [
            "undo",
            "redo",
            "clear",
            "confirm-clear",
            "versions",
            "restore",
        ] {
            assert_eq!(html.matches(&format!("data-draft=\"{action}\"")).count(), 1);
        }
        assert_eq!(html.matches("<textarea data-isbar-field=").count(), 5);
        assert!(html.contains("id=\"draft-history-dialog\""));
        for role in [Role::Incoming, Role::Executor, Role::Admin, Role::System] {
            assert!(!page(&state, role).contains("data-draft-scope"));
        }
        for phase in [Phase::Prepare, Phase::Receive, Phase::Tasks, Phase::Done] {
            state.phase = phase;
            assert!(!page(&state, Role::Outgoing).contains("data-draft-scope"));
        }
    }

    #[test]
    fn clear_and_restore_recheck_without_rewriting_prior_publication() {
        let state = generated();
        let action = |state: &CaseState, name: &str, text: &str| {
            let payload = ActionPayload {
                text: Some(text.to_owned()),
                ..Default::default()
            };
            Workflow::apply(state, ID, name, &payload, false, ISO8601::now_ms())
        };
        let signed = action(&state, "approve", "").unwrap();
        assert_eq!(signed.versions.len(), 1);
        assert!(action(&signed, "edit", "").is_err());
        let mut reopened = action(&signed, "revise", "請再比對來源").unwrap();
        assert_ne!(draft_tools(&state), draft_tools(&reopened));
        reopened.checks = ReviewKey::ALL.to_vec();
        let copied = reopened.draft.clone();
        let cleared = action(&reopened, "edit", "").unwrap();
        assert!(cleared.checks.is_empty() && cleared.draft.is_empty());
        assert!(action(&cleared, "approve", "").is_err());
        let restored = action(&cleared, "edit", &copied).unwrap();
        assert_eq!(restored.draft, copied);
        assert_eq!(restored.sources, signed.sources);
        assert!(restored.initial_generated_draft.is_some());
        assert_eq!(
            restored.initial_generated_draft,
            signed.initial_generated_draft
        );
        assert_eq!(restored.versions, signed.versions);
        assert!(restored.checks.is_empty());
        assert!(action(&restored, "approve", "").is_err());
    }
}
