use super::*;
pub(super) fn ward_sheet(fx: &CaseFixture, cs: &CaseState) -> String {
    let mut html = String::from(r#"<dl class="ward-sheet">"#);
    let mut row = |key: &str, label: &str, body: &str| {
        if let Some(src) = cs.sources.iter().find(|s| s.id.ends_with(key)) {
            w!(
                html,
                r#"<div><dt>{label}</dt><dd>{body}<button class="fact-source" type="button" data-cite-id="{}" data-cite-version="{}" aria-label="查看{}來源 {}">{}</button></dd></div>"#,
                e(&src.id),
                e(&src.version),
                label,
                e(&src.time),
                e(&src.time)
            );
        }
    };
    let raw = |key: &str| {
        cs.sources
            .iter()
            .find(|s| s.id.ends_with(key))
            .map_or("", |s| s.text.as_ref())
    };
    let field = |key: &str, label: &str| {
        cs.sources
            .iter()
            .find(|s| s.id.ends_with(key))
            .and_then(|s| s.fields.as_ref())
            .and_then(|fs| fs.iter().find(|f| f.label == label))
            .map_or("", |f| f.text.as_ref())
    };
    row(
        "-P3",
        "I　基本資料",
        &format!(
            "{}　{}　{}",
            e(fx.id.as_str()),
            e(&fx.summary),
            e(field("-P3", "住院資料"))
        ),
    );
    row("-P2", "S　本班變化", &e(field("-P2", "本班病況")));
    row(
        "-V1",
        "最近一次 V/S",
        &e(&raw("-V1")
            .replace("體溫 ", "T ")
            .replace("心率 ", "P ")
            .replace("呼吸 ", "R ")
            .replace("血壓 ", "BP ")
            .replace("氧氣支持 室內空氣", "室內空氣")),
    );
    row("-P1", "B　入院／病史", &e(raw("-P1")));
    let conflict = fx.scenario == ScenarioKind::Conflict;
    let med = if conflict { "-S1" } else { "-S2" };
    row(med, "用藥／過敏", &e(raw(med)));
    row("-P2", "A　活動與協助", &e(field("-P2", "意識與活動")));
    row(
        "-P3",
        "管路／傷口",
        &format!(
            "{} {}",
            e(field("-P3", "管路／裝置")),
            e(field("-P3", "皮膚／傷口"))
        ),
    );
    if conflict {
        row("-S2", "原排程", &e(raw("-S2")));
        row("-S3", "排程差異", &e(raw("-S3")));
        row("-S5", "查證結果", &e(raw("-S5")));
    } else {
        row("-S1", "檢查進度", &e(raw("-S1")));
    }
    let task = if conflict { "-S4" } else { "-S3" };
    row(
        task,
        "R　小夜待辦",
        &e(&raw(task).replace("小夜班責任護理師須", "")),
    );
    if !field("-P2", "溝通方式").is_empty() {
        row("-P2", "溝通與告知", &e(field("-P2", "溝通方式")));
    }
    if cs.updated {
        row(
            if conflict { "-S6" } else { "-S4" },
            "補充交辦",
            &e(cs
                .sources
                .iter()
                .find(|s| s.time == "15:12")
                .map_or("", |s| &s.text)),
        );
    }
    html.push_str("</dl>");
    html
}

pub fn short_note(id: CaseId, cs: &CaseState) -> Result<String, AppError> {
    let note: serde_json::Value =
        serde_json::from_str(include_str!("../../病房交班_臺灣格式合成示例.json")).unwrap();
    let arr = note["cases"][id.as_str()]
        .as_array()
        .ok_or_else(|| crate::clinical::invalid("缺少此床示例。"))?;
    let mut parts = Vec::new();
    for line in arr {
        let mut text = line.as_str().unwrap_or_default().to_string();
        for record in cs.sources.iter() {
            if let Some(key) = record.id.rsplit('-').next() {
                text = text.replace(&format!("[{key}]"), &crate::clinical::source_token(record));
            }
        }
        if text.contains(['[', ']']) {
            return Err(crate::clinical::invalid("示例需先核對完整來源。"));
        }
        parts.push(text);
    }
    if parts.len() != 5 {
        return Err(crate::clinical::invalid("示例欄位不完整。"));
    }
    if let Some(v) = cs.sources.iter().find(|s| s.id.ends_with("-V1")) {
        let vitals = v
            .text
            .replace("體溫 ", "T ")
            .replace("心率 ", "P ")
            .replace("呼吸 ", "R ")
            .replace("血壓 ", "BP ")
            .replace("氧氣支持 室內空氣", "室內空氣");
        parts[3] = format!(
            "{} {}{}\n{}",
            v.time,
            vitals,
            crate::clinical::source_token(v),
            parts[3]
        );
    }
    Ok(isbar::serialize_owned(&parts))
}

pub fn page(role: Role, bed: CaseId, sver: usize) -> Result<String, AppError> {
    let mut html = page_head(
        "病房交班範例",
        "白班交小夜班 · 成人一般病房 · 臺灣公開格式改寫的合成教學稿",
    );
    html.push_str(
        r#"<div class="sample-layout"><nav class="sample-list" aria-label="選擇交班範例">"#,
    );
    for fx in &Workflow::fixtures().cases {
        w!(
            html,
            r#"<a href="/samples?bed={}" aria-current="{}"><b>{}</b><span>{}</span></a>"#,
            fx.id.as_str(),
            bed == fx.id,
            e(&fx.bed),
            e(&fx.title)
        );
    }
    let mut item = Workflow::initial_state()[bed.idx()].clone();
    if !item.resolved {
        item = Workflow::apply(
            &item,
            bed,
            "resolve",
            &Default::default(),
            false,
            ISO8601::now_ms(),
        )?;
    }
    let fx = Workflow::fixtures().fixture(bed);
    let note = short_note(bed, &item)?;
    w!(
        html,
        r#"</nav><section class="v4-panel ward-study"><div class="eyebrow">{}　／　資料截至 {}　／　教學短稿 TW-1.0</div><h2>{}　{}</h2><p class="v4-muted">以同床初始資料示範口語短稿，與工作站進度分開。照抄這裡的寫法不能發布，發布稿要保留來源原句，寫法可參考 C 固定範本。點選來源碼可回查當時的紀錄。</p>{}<div data-snapshot="ward" data-source-ctx="{} · 教學原件"><div hidden>{}</div>{}{} </div><a class="v4-link" href="/case/{}">開啟這床的演練 →</a></section></div>"#,
        bed.as_str(),
        e(&item.cutoff),
        e(&fx.bed),
        e(&fx.title),
        if bed == CaseId::Demo02 {
            "<p class=\"nd-notice\">已加入排程室 14:58 查證結果。正式演練仍須自行核對。</p>"
        } else {
            ""
        },
        e(&fx.bed),
        render_sources_list(&item.sources, false),
        isbar::paper(&note, &item.sources),
        disc(
            "nd-inline-disclosure",
            "ward-records",
            false,
            "對照病房交班單與各項時間",
            &ward_sheet(fx, &item)
        ),
        bed.as_str()
    );
    html.push_str(r#"<details class="v4-panel references"><summary>臺灣交班格式與資料來源</summary>
    <p>各院所欄位略有差異。本頁按原合成案例編寫，原始交班紀錄、時間及未回報狀態都可逐項查證。</p>
    <ul>
    <li><a href="https://www.ptch.org.tw/tw/ckfinder/userfiles/files/nl_06.pdf#page=4" target="_blank" rel="noopener">屏基醫療財團法人屏東基督教醫院（2019，頁 4–6）</a>　交接雙方、班內特殊事項和確認時點。</li>
    <li><a href="https://wd.vghtpe.gov.tw/manage/upload/cabfile/f_20220712211223172.pdf#page=62" target="_blank" rel="noopener">臺北榮民總醫院護理部品質管理委員會（2018，頁伍-13）</a>　依照護問題整理，核對傷口及管路。</li>
    <li><a href="https://www.ni.org.tw/v2/active/upload/202301061504212.pdf#page=19" target="_blank" rel="noopener">中山醫學大學附設醫院護理部（2023，頁 16–17，表一）</a>　症狀、評估、處理進度及待追蹤結果。</li>
    <li><a href="https://www.jmir.org/2026/1/e81604/" target="_blank" rel="noopener">Chen 等人（2026，表 1、2）</a>　生命徵象、報告、待檢項目與人工補充。</li>
    <li><a href="https://nc.tcu.edu.tw/var/file/14/1014/img/1958/343389110.pdf#page=5" target="_blank" rel="noopener">慈濟大學護理學系（2024，附件 2）</a>　供教學練習核對。</li>
    </ul><h3>參考文獻</h3><p class="apa">Chen, R.-J., Wu, M.-S., Tsai, L.-W., Chang, S.-S., Shen Hsiao, S.-T., &amp; Lo, Y.-S. (2026). Integrating a large language model to streamline nursing handover documentation across multiple hospitals in Taiwan: Development and implementation study. <i>Journal of Medical Internet Research, 28</i>, Article e81604. <a href="https://doi.org/10.2196/81604" target="_blank" rel="noopener">https://doi.org/10.2196/81604</a></p><p class="apa">中山醫學大學附設醫院護理部（2023）。<b>以 ISBAR 為架構之整合性護理交班功能</b>［2023 年智慧照護觀摩競賽參賽作品］。台灣護理資訊學會。<a href="https://www.ni.org.tw/v2/active/upload/202301061504212.pdf" target="_blank" rel="noopener">https://www.ni.org.tw/v2/active/upload/202301061504212.pdf</a></p><p class="apa">屏基醫療財團法人屏東基督教醫院（2019）。<b>護理交班 ISBAR 及系統操作步驟</b>（第 2 版）。<a href="https://www.ptch.org.tw/tw/ckfinder/userfiles/files/nl_06.pdf" target="_blank" rel="noopener">https://www.ptch.org.tw/tw/ckfinder/userfiles/files/nl_06.pdf</a></p><p class="apa">慈濟大學護理學系（2024）。<b>慈濟大學護理學系綜合（一）實習教學計畫</b>（113 學年度第一學期）。<a href="https://nc.tcu.edu.tw/var/file/14/1014/img/1958/343389110.pdf" target="_blank" rel="noopener">https://nc.tcu.edu.tw/var/file/14/1014/img/1958/343389110.pdf</a></p><p class="apa">臺北榮民總醫院護理部品質管理委員會（2018）。<b>病房作業常規</b>（第 8 次修訂）。臺北榮民總醫院。<a href="https://wd.vghtpe.gov.tw/manage/upload/cabfile/f_20220712211223172.pdf" target="_blank" rel="noopener">https://wd.vghtpe.gov.tw/manage/upload/cabfile/f_20220712211223172.pdf</a></p></details>"#);
    Ok(shell(
        Portal::Front,
        Some(role),
        "samples",
        "病房交班範例",
        "交班範例",
        sver,
        None,
        &html,
    ))
}
