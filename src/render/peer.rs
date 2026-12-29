//! 管理者的互測與治理工作簿。實測紀錄取自操作員自行填寫的本機副本。
use super::{e, page_head, shell};
use crate::{Portal, Role};
use serde_json::Value;
use std::fmt::Write;
mod form;
use form::{Field, Kind, IDS, SET};

fn field(item: Field) -> String {
    let Field { id, label, kind } = item;
    // 進度說明那一段已經用掉 peer-activity，選單要另取代號，欄位名稱才對得上。
    let dom = if id == "activity" { "peer-activity-pick".to_owned() } else { format!("peer-{id}") };
    let attrs = format!(r#"id="{dom}" data-peer-field="{id}" autocomplete="off""#);
    let control = match kind {
        Kind::Line => format!(
            r#"<input type="text" {attrs} maxlength="{}">"#,
            item.limit()
        ),
        Kind::Note => format!(
            r#"<textarea {attrs} rows="3" maxlength="{}"></textarea>"#,
            item.limit()
        ),
        Kind::Pick(items) => {
            let mut s = format!(r#"<select {attrs}><option value="">尚未填寫</option>"#);
            for t in items {
                let _ = write!(s, r#"<option value="{}">{}</option>"#, e(t), e(t));
            }
            s.push_str("</select>");
            s
        }
    };
    format!(
        r#"<label class="p15-field" for="{dom}"><span>{}</span>{control}</label>"#,
        e(label)
    )
}
fn fields(items: &[Field]) -> String {
    items.iter().copied().map(field).collect()
}

fn peer_work() -> String {
    let mut s = format!(
        r##"
<section class="p15-panel" aria-labelledby="peer-how">
    <div class="p15-heading"><h2 id="peer-how">先測兩題，再看參考答案</h2>
    <a class="p15-primary" href="/admin/golden?section=blind" target="_blank" rel="noopener">開啟盲測卡（新分頁）</a></div>
    <p>第 5 組提供護理交接班網站，第 6 組照說明操作並記錄。正常、例外各一題，先記下兩筆實際結果，再對照預期。第 5 組觀察員查看對話和操作紀錄，不提示答案。一人組可兼任。</p>
    <p class="p15-muted">若由本組練習，請選「第 5 組自行演練」。原型的自動試跑和同學實際操作分開保存。</p>
    <div class="p15-grid">{}</div>
</section>
<section class="p15-panel" aria-labelledby="peer-result">
    <h2 id="peer-result">第一次操作</h2>
    <p>記錄員請貼上畫面實際顯示的文字，包含轉人、拒答或失敗訊息。若無法執行，記下卡在哪一步。原件欄只寫本機檔名或代號。</p>
    <div class="p15-columns">"##,
        fields(&form::PEOPLE)
    );
    for (id, card) in IDS.iter().zip(form::CARDS) {
        let _ = write!(
            s,
            r#"<section class="p15-case" id="peer-{id}" aria-labelledby="peer-title-{id}">
        <h3 id="peer-title-{id}">測試卡 <span>{id}</span></h3>{}{}
        <div data-peer-reveal hidden><a class="p15-link" href="/admin/golden?case={id}" target="_blank" rel="noopener">對照 {id} 參考答案（新分頁）</a>{}{}</div></section>"#,
            field(card[0]),
            field(card[1]),
            field(card[2]),
            field(card[3])
        );
    }
    let _ = write!(
        s,
        r##"</div>
    <p class="p15-hint" id="peer-blind-hint">兩張卡都有實際輸出後，會顯示參考答案連結與判定欄。</p>
</section>
<section class="p15-panel" id="peer-fix" aria-labelledby="peer-fix-title">
    <h2 id="peer-fix-title">保留一次改動的理由</h2>
    <p>先核對資料及規則，再考慮提示詞、參數，最後才換模型。一次改一處，記下版本、原因與決定。請修正共通規則，別把單題答案寫進程式。換模型須重跑全套。若要比較另一個修法，請先下載這份紀錄。</p>
    <div class="p15-grid">{}</div>
</section>
<section class="p15-panel" id="peer-retest" aria-labelledby="peer-retest-title">
    <div class="p15-heading"><h2 id="peer-retest-title">四題回測</h2><span class="p15-chip">{SET}</span></div>
    <p>先重測互測的兩題，再用兩題原本能通過的案例查有沒有退步。每次都記錄輸出或停止位置。若原本未通過，請另外註明，別把它計為已通過的對照。</p>
    <p id="peer-counts" class="p15-hint">尚未登錄四題的改前及改後結果。</p>
    <div class="p15-columns">"##,
        fields(&form::CHANGE)
    );
    for (i, (id, fields)) in IDS.iter().zip(form::RECHECK).enumerate() {
        let role = if i < 2 {
            "互測原題"
        } else {
            "原有對照"
        };
        let _ = write!(
            s,
            r#"<section class="p15-case" aria-labelledby="peer-repeat-{id}"><h3 id="peer-repeat-{id}">{role} <span>{id}</span></h3>
        <div class="p15-pair">{}{}</div>{}
        <a class="p15-link" data-peer-reveal hidden href="/admin/golden?case={id}" target="_blank" rel="noopener">核對 {id} 原件（新分頁）</a></section>"#,
            field(fields[0]),
            field(fields[1]),
            field(fields[2])
        );
    }
    s.push_str(r##"</div><p class="p15-muted">本頁的通過數依你填的紀錄計算。另見<a href="/admin/golden/governance#peer-machine">系統自測對照</a>。整合報告第④節可依案件代號整理兩張互測卡和改前、改後證據。</p></section>"##);
    s
}

fn trial<'a>(rows: &'a Value, id: &str) -> Option<&'a Value> {
    let rows = rows.as_array()?;
    if rows.len() != 4 {
        return None;
    }
    let mut found = rows.iter().filter(|r| r["id"] == id);
    let row = found.next()?;
    if found.next().is_some() {
        return None;
    }
    row["grade"]["pass"].as_bool()?;
    row["summary"].as_str()?;
    row["run_id"].as_str().filter(|v| !v.is_empty())?;
    Some(row)
}
fn comparison(report: &Value) -> Option<String> {
    let c = &report["comparison"];
    if c["ids"] != serde_json::json!(IDS) {
        return None;
    }
    let mut html = String::new();
    let mut sums = [0, 0];
    let mut failed_controls = Vec::new();
    let labels = [c["before_label"].as_str()?, c["after_label"].as_str()?];
    for id in IDS {
        let _ = write!(
            html,
            r#"<details class="p15-proof"><summary><strong>{id}</strong>"#
        );
        let mut columns = String::new();
        for (i, k) in ["before", "after"].iter().enumerate() {
            let row = trial(&c[*k], id)?;
            if !matches!(row["route"].as_str(), Some("覆核" | "轉人")) {
                return None;
            }
            let pass = row["grade"]["pass"].as_bool()?;
            if i == 0 && IDS[2..].contains(&id) && !pass {
                failed_controls.push(id);
            }
            sums[i] += u64::from(pass);
            let status = if pass { "通過" } else { "未通過" };
            let phase = if i == 0 { "改前" } else { "改後" };
            let _ = write!(html, "<span>{phase} {status}</span>");
            let text = row["summary"].as_str()?;
            let reasons = row["reasons"]
                .as_array()?
                .iter()
                .map(Value::as_str)
                .collect::<Option<Vec<_>>>()?
                .join("、");
            let _ = write!(
                columns,
                r#"<section><h4>{phase} · {}</h4><p>{} · {status}</p><p class="p15-output">{}</p>"#,
                e(labels[i]),
                e(row["route"].as_str()?),
                if text.trim().is_empty() {
                    "本次沒有產生摘要。".into()
                } else {
                    e(text)
                }
            );
            if !reasons.is_empty() {
                let _ = write!(columns, "<p>{}</p>", e(&reasons));
            }
            let _ = write!(
                columns,
                "<small>試跑編號 {}</small></section>",
                e(row["run_id"].as_str()?)
            );
        }
        let _ = write!(
            html,
            r#"</summary><div class="p15-columns">{columns}</div></details>"#
        );
    }
    if c["before_passes"].as_u64()? != sums[0] || c["after_passes"].as_u64()? != sums[1] {
        return None;
    }
    let note = if failed_controls.is_empty() {
        format!(
            "{}、{} 在改前已通過，可用來檢查修正後有沒有退步。",
            IDS[2], IDS[3]
        )
    } else {
        format!(
            "{} 改前未通過，不能列為原有成功對照。",
            failed_controls.join("、")
        )
    };
    Some(format!(
        r#"<p class="p15-hint">四題各跑一次。改前通過 {}／4，改後通過 {}／4。{note}</p>
        <dl class="p15-facts"><div><dt>本次改動</dt><dd>{}</dd></div><div><dt>採用理由</dt><dd>{}</dd></div></dl>{html}"#,
        sums[0],
        sums[1],
        e(c["change"].as_str()?),
        e(c["why"].as_str()?)
    ))
}
fn governance(report: &Value) -> String {
    let evidence = comparison(report).unwrap_or_else(|| {
        "<p class=\"p15-hint\">本版尚無可完整核對的四題自測。請查原始試跑紀錄。</p>".into()
    });
    let [first, kind, repair, approval] = form::TICKET;
    format!(
        r##"
<section class="p15-panel" id="peer-machine" aria-labelledby="peer-machine-title">
    <div class="p15-heading"><h2 id="peer-machine-title">系統自測對照</h2><span class="p15-chip">與人工互測分列</span></div>
    <p>這裡顯示工作站留存的試跑，不回填同學的操作紀錄。如果正在盲測，請等兩題實際輸出均已記下再查看。</p>
    <details><summary>查看四題前後對照</summary>{evidence}
    <a class="p15-link" href="/admin/golden#g15-regression">回到原始對照表</a></details>
</section>
<section class="p15-panel" aria-labelledby="peer-govern-title">
    <h2 id="peer-govern-title">治理備忘錄</h2>
    <p>請記下實測問題、風險類別、處置與依據頁碼。</p>
    <details class="p15-example">
        <summary>查看工作站先前出錯的案例 EVAL-05</summary>
        <p><a href="/admin/replay?case=EVAL-05">EVAL-05 試跑原件</a>中的「前版 PHI-TW-1.1」顯示，模型將「解稀便一次」寫成「解稀一次」。工作站攔下字詞變動，轉回人工流程。這筆是既有合成案例試跑紀錄，未計入同學互測。</p>
        <dl class="p15-facts"><div><dt>輸出結果風險</dt><dd>漏一個字就改變排便描述。應保留原句、模型原文及來源，由交班護理師重新核對。</dd></div>
        <div><dt>人工核准</dt><dd>未釐清前停止發布。逐筆完成來源覆核與簽認後才能交班，不讓模型自行登錄。</dd></div>
        <div><dt>恢復條件建議</dt><dd>修正後重跑原題及既有對照題。比對用字、講者、引文和發布權限，未能確認時維持人工流程。</dd></div></dl>
        <p class="p15-muted">以上是本案的改善建議，參考課程教材的對照表與衛生福利部（2026，頁 10–11）。</p>
        <p class="apa">衛生福利部（2026 年 5 月 29 日）。<b>醫療機構應用生成式人工智慧指引</b>（衛部醫字第 1151663164 號函）。<a href="https://www.mohw.gov.tw/cp-18-86695-1.html" target="_blank" rel="noopener">https://www.mohw.gov.tw/cp-18-86695-1.html</a></p>
    </details>
    <div class="p15-grid">{}</div>
</section>
<section class="p15-panel" aria-labelledby="peer-stages">
    <h2 id="peer-stages">擴大使用前的三道檢查</h2>
    <p class="p15-muted">以下是合成演練的待核准方案。數量與門檻是本案提案，尚無院方核准或臨床成效證據。各階段條件依課程教材列出。</p>
    <dl class="p15-facts">
        <div><dt>影子試行</dt><dd>第 1–30 天，現行流程照舊。先在背景跑 12 題各 3 次，結果只給專案小組對照參考摘要。再以十床合成案例各做 A、B、C，兩位評閱者獨立對照原件。提議主訴與必要交班事項均保留、須轉人者全轉、兩組均無漏項，才申請下一步。漏轉一筆即由當班主管暫停。</dd></div>
        <div><dt>限量試行</dt><dd>第 31–60 天，另取單一模擬病房 10 床，以兩位護理師各自的判讀為對照，並請接班者複述追蹤責任。提議每床都完成覆核，所有歧見都已裁定才擴大。漏轉或有人未核准便發布，當班主管立即叫停。</dd></div>
        <div><dt>正式上線後的監測</dt><dd>目前未上線。第 61–90 天先擴大評估，另取兩批各十床，加入跨日交班與中斷。日後若核准上線，提議每週抽查 12 筆，與授權者的核准紀錄核對。每筆都能追溯、均有核准才繼續。若出現來源不明或跨床錯置，當班主管停用並回到人工流程。</dd></div>
    </dl>
    <details>
        <summary>日後若委外，合約要驗收什麼？</summary>
        <p>依課程教材擬定，供未來採購評估。先請廠商提供應用模型卡，載明用途、使用對象、效能、風險與維護方式。</p>
        <dl class="p15-facts">
            <div><dt>效能</dt><dd>約定測試樣本、通過門檻、複查頻率與未達標時的停用方式。</dd></div>
            <div><dt>資料隱私</dt><dd>列明資料流向、用途、保存期限和刪除證明，確認是否會用於訓練。</dd></div>
            <div><dt>版本變更</dt><dd>揭露模型與版本，改版前通知，提交同一題庫的改前與改後紀錄。</dd></div>
            <div><dt>服務事故</dt><dd>約定通報時限、應變窗口、人工備援和回到前一版的責任。</dd></div>
            <div><dt>退場</dt><dd>事先測試如何取回資料與稽核紀錄，確認檔案可讀、可移轉。</dd></div>
        </dl>
    </details>
</section>
<section class="p15-panel" id="peer-ticket" aria-labelledby="peer-ticket-title">
    <h2 id="peer-ticket-title">出場券</h2><p>請依你實際看到的例外親自回答三題。第二題分為類別與修復狀態兩欄，不會代填或回傳課程網站。</p>
    <div class="p15-ticket"><div><h3>01　最嚴重的例外</h3>{}</div>
    <div><h3>02　分類與修復</h3>{}{}</div>
    <div><h3>03　人工核准</h3>{}</div></div>
</section>"##,
        fields(&form::GOVERNANCE),
        field(first),
        field(kind),
        field(repair),
        field(approval)
    )
}
fn exchange(report: &Value) -> String {
    let original = if report["trials"]
        .as_array()
        .is_some_and(|rows| rows.len() == 42)
        && report["summary"]["trials"] == 36
    {
        r#"完整試跑原件請另外<a href="/admin/golden/export.json">下載系統自測 JSON</a>。"#
    } else {
        "完整自測批次尚未驗證，暫不提供原件下載。"
    };
    format!(
        r#"<section class="p15-panel" id="peer-transfer" aria-labelledby="peer-transfer-title">
    <h2 id="peer-transfer-title">保存或讀回本機進度</h2>
    <p>檔案含互測、修正、回測、治理和出場券兩頁的自填內容。{original}</p>
    <p class="p15-hint"><strong>課堂網站⑧需另行匯出。</strong> 這是本機工作站專用進度，尚未確認與正式網站相容，也不會替你送出或繳交。</p>
    <div class="p15-actions"><button type="button" data-peer-act="download" class="p15-primary">下載本機進度 JSON</button>
    <button type="button" data-peer-act="copy">複製進度</button>
    <button type="button" data-peer-act="show">顯示 JSON</button></div>
    <div hidden id="peer-copybox"><label class="p15-field" for="peer-export"><span>目前進度，可全選複製</span><textarea rows="5" id="peer-export" readonly spellcheck="false"></textarea></label></div>
    <div class="p15-restore">
    <label class="p15-field" for="peer-file"><span>選取已下載的本機進度 JSON</span>
    <input id="peer-file" type="file" accept=".json,application/json" aria-describedby="peer-file-hint"></label>
    <p class="p15-muted" id="peer-file-hint">可載入 4.2.0、4.2.1 或 4.3.0 的本機進度，檔案上限 512 KiB。資料只在此瀏覽器讀取。先預覽填寫進度，確認後才取代兩頁內容。</p>
    </div>
    <details id="peer-import-panel"><summary>貼上本機進度檔並檢查</summary>
    <label class="p15-field" for="peer-import"><span>貼上完整 JSON 內容</span><textarea rows="5" id="peer-import" spellcheck="false" autocomplete="off"></textarea></label>
    <div class="p15-actions"><button type="button" data-peer-act="inspect">檢查進度</button></div></details>
    <div class="p15-actions"><button type="button" data-peer-act="clear" class="p15-caution">清除本機填表紀錄</button>
    <button type="button" data-peer-act="undo" disabled>復原上次取代</button></div>
    <p class="p15-muted">清除只影響這兩頁的自填內容。建議先下載一份備份，離開本頁後無法復原取代。</p>
    <p id="peer-message" role="status" tabindex="-1"></p>
    <dialog id="peer-confirm" aria-labelledby="peer-confirm-title" aria-describedby="peer-preview">
    <h3 id="peer-confirm-title">確認變更本機進度</h3><p id="peer-preview"></p>
    <div class="p15-actions"><button type="button" data-peer-act="cancel" autofocus>取消</button><button type="button" data-peer-act="confirm" class="p15-primary">確認取代兩頁</button></div></dialog>
    </section>"#
    )
}
pub fn page(user: Role, sver: usize, governance_page: bool, report: &Value) -> String {
    if user != Role::Admin {
        return shell(
            Portal::Back,
            None,
            "golden",
            "無法開啟",
            "本機進度",
            sver,
            None,
            &page_head("無法開啟", "請使用教學管理者身分。"),
        );
    }
    let (title, description, section, next, other) = if governance_page {
        (
            "治理與出場券",
            "把實際問題連到風險、人工責任和恢復條件。",
            "governance",
            "/admin/golden/peer",
            "互測與回測",
        )
    } else {
        (
            "互測與回測",
            "第 5 組護理交接班網站與第 6 組員工教育訓練與工作輔助系統配對。",
            "peer",
            "/admin/golden/governance",
            "治理與出場券",
        )
    };
    let work = if governance_page {
        governance(report)
    } else {
        peer_work()
    };
    let body = format!(
        r##"<div class="peer15" data-peer-page="{section}" data-peer-set="{SET}" data-peer-total="{}">
        <nav class="p15-nav" aria-label="第十五週驗收"><a href="/admin/golden">← 黃金測試集</a><a href="{next}">{other}</a><a href="#peer-transfer">進度匯出與讀回</a></nav>
        {}
        <section class="p15-meter" aria-label="自填進度">
        <div><span>本機自填 · 互測卡</span><b id="peer-filled">待填</b></div>
        <div><span>四題回測</span><b id="peer-rechecked">待填</b></div>
        <div><span>出場券</span><b id="peer-answered">待填</b></div></section>
        <p class="p15-muted" id="peer-activity">尚無可核對的第 6 組互測紀錄。填寫不等於人工簽核。</p>
        <p class="p15-muted">只寫合成資訊，建議用代號。勿貼病歷、帳密或真實病人資料。紀錄留在本機瀏覽器，不隨交班資料庫備份。同一瀏覽器的使用者可能讀到，使用共用電腦時請下載後清除。</p>
        <p id="peer-state" role="status" aria-live="polite">正在讀取本機進度，請待控制項啟用。</p>
        <fieldset id="peer-edit" disabled><legend class="sr-only">第十五週本機紀錄</legend>{work}{}</fieldset>
    </div>"##,
        form::fields().count(),
        page_head(title, description),
        exchange(report)
    );
    shell(
        Portal::Back,
        Some(user),
        "class",
        title,
        title,
        sver,
        None,
        &body,
    )
}
