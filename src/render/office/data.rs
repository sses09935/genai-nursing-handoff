//! 資料與備份：備份檔、匯出、清除與還原演練進度、匯入舊版進度。
use super::*;
use crate::office::{backups::Item, config::Config, health::size};

pub(crate) struct Backup<'a> {
    pub items: &'a [Item],
    pub cfg: &'a Config,
    /// 上次下載停機交班包的時間。
    pub package: Option<i64>,
    /// 清除、還原與匯入的區塊由原本的程式產生，搬到這一頁。
    pub tools: &'a str,
    pub location: &'a str,
    /// 目前使用的資料夾，寫在還原步驟裡。
    pub dir: String,
}

fn result(item: &Item) -> String {
    match item.note.result.as_str() {
        "ok" if item.swapped => format!("{}<small>和試還原時不同，請重新試一次</small>", chip("down", "檔案已變動")),
        "ok" => format!("{}<small>{}</small>", chip("ok", "可以還原"), when(&item.note.checked)),
        "failed" => format!("{}<small>{}</small>", chip("down", "不能還原"), when(&item.note.checked)),
        _ => chip("off", "還沒試過"),
    }
}

pub(crate) fn page(user: Role, b: &Backup<'_>, sver: usize, msg: Option<&str>, err: Option<&str>) -> String {
    let rows: Vec<_> = b
        .items
        .iter()
        .map(|item| {
            let link = format!(r#"<a class="o-btn" data-size="s" href="/admin/data/backup.json?name={}" download>下載</a>"#, crate::engine::url_encode(&item.name));
            let test = button("/admin/data", &[("op", "verify"), ("name", &item.name)], "試還原", "");
            vec![
                if item.note.at.is_empty() { e(&item.name) } else { when(&item.note.at) },
                if item.auto { "自動".into() } else { format!("手動<small>{}</small>", account_name(&item.note.by)) },
                size(item.bytes),
                result(item),
                format!("<code>{}</code>", e(&item.name)),
                format!(r#"<div class="o-inline">{test}{link}</div>"#),
            ]
        })
        .collect();
    let list = if rows.is_empty() {
        empty("還沒有備份", "按「立即備份」建立第一份。")
    } else {
        table("備份檔", &[("建立時間", "t"), ("方式", ""), ("大小", "n"), ("能不能還原", ""), ("檔名", ""), ("", "act")], &rows, "")
    };
    let rule = if b.cfg.on("backup-daily") {
        format!("工作站開著時每天自動備份一次，保留最近 {} 份。手動備份不會自動刪除。", b.cfg.backup_keep())
    } else {
        "自動備份已關閉，只剩手動備份。".into()
    };
    let now = button("/admin/data", &[("op", "backup")], "立即備份", "main");
    // 路徑可能有空格，整段加引號。波浪號放進引號裡不會展開，所以留在外面。
    let from = b.dir.strip_prefix("~/").map_or_else(|| format!("\"{}/備份/檔名.json\"", b.dir), |rest| format!("~/\"{rest}/備份/檔名.json\""));
    let steps = format!(r#"<p>備份包含稿件、來源、簽認、評分、稽核紀錄、公告、回報和事故登錄。「試還原」會先還原到暫存資料夾，確認可以用再刪掉，不影響目前進度。</p>
<details class="o-more"><summary>要換回某一份備份時</summary><ol><li>先按「立即備份」留下現在的進度，再到啟動工作站的視窗按 Control 加 C 關閉。</li><li>打開終端機，移到這個系統的資料夾，執行下面這一行。備份檔換成上面列出的檔名，新資料夾要是還不存在的名稱。<br><code class="o-code">./runtime/darwin-arm64/handoff-station --restore-json {} "還原後的資料"</code><br>Windows 改用 <code class="o-code">runtime\win-x64\handoff-station.exe</code></li><li>把原本的資料夾 <code>{}</code> 改名保留，再把「還原後的資料」移到原來的位置、改成原來的名稱，重新啟動。</li></ol></details>"#, e(&from), e(&b.dir));
    let exports = table(
        "可以下載的檔案",
        &[("檔案", ""), ("裡面有什麼", ""), ("適合給誰", ""), ("", "act")],
        &[
            ("去識別評估數據", "案例編號、量測和評分，不含稿件", "可以附在報告", "/admin/metrics.json", "交班評估_去識別.json"),
            ("床位清單", "案例代碼、階段、未結件數，不含床號和病況", "可以附在報告", "/admin/triage.csv?filter=all", ""),
            ("稽核紀錄", "帳號、時間、動作，不含交班內容", "稽核人員", "/admin/audit.csv", ""),
            ("驗收摘要", "黃金測試的合計，不含逐題內容", "可以附在報告", "/admin/quality.json", ""),
            ("風險與演練紀錄", "風險登錄、演練與試行的填寫內容", "品管與病安人員", "/admin/safety/export.json", ""),
        ]
        .iter()
        .map(|(name, what, whom, href, file)| {
            let file = if file.is_empty() { "download".to_owned() } else { format!(r#"download="{file}""#) };
            vec![(*name).to_owned(), (*what).to_owned(), (*whom).to_owned(), format!(r#"<a class="o-btn" data-size="s" href="{href}" {file}>下載</a>"#)]
        })
        .chain(std::iter::once(vec![
            "完整備份".to_owned(),
            "全部稿件、來源、簽認和自由文字".to_owned(),
            "只留在這台電腦".to_owned(),
            r#"<form class="o-inline o-form" method="GET" action="/admin/backup.json"><label class="sr-only" for="why-backup">下載完整備份的用途</label><select id="why-backup" name="for" required><option value="">用途</option><option>換電腦</option><option>另存一份</option><option>教學</option><option>查明問題</option></select><button class="o-btn" data-size="s" type="submit">下載</button></form>"#.to_owned(),
        ]))
        .collect::<Vec<_>>(),
        "",
    );
    let now_ms = ISO8601::now_ms();
    let last = b.package.map_or("還沒有下載過。".to_owned(), |at| format!("{}。", crate::office::health::join("上次下載是", &ago(at, now_ms))));
    let downtime = body(&format!("<p>一個檔案，裡面有每床最後發布的稿、還沒解決的疑點、承接後未結的待辦，以及停機期間要填的空白欄。不必連線就能打開和列印。</p><p>{last}每一班開始前下載一次，存到隨身碟或先印出來。只要空白單時，用資料夾裡的「停機備援交班單」。</p>"));
    let html = format!(
        "{}{}{}{}{}{}{}",
        head("資料與備份", "備份、匯出，以及清除和還原演練進度。下載過什麼都會記在稽核紀錄。", ""),
        flash(msg, err),
        panel("backups", "備份", &rule, &now, &format!("{list}{}", body(&steps))),
        panel("downtime", "停機交班包", "", r#"<a class="o-btn" data-kind="main" href="/admin/downtime.html" download="停機交班包.html">下載停機交班包</a>"#, &downtime),
        panel("exports", "匯出", "完整備份以外的檔案都不含稿件原文。", "", &exports),
        panel("where", "資料放在哪裡", "", "", &body(b.location)),
        b.tools
    );
    super::super::shell(Portal::Back, Some(user), "data", "資料與備份", "", sver, None, &html)
}
