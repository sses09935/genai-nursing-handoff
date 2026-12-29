//! Only the server determines the current pending facts from the saved draft at
//! the supplied revision.
const GENERIC: [&str; 24] = [
    "重新", "核對", "確認", "檢查", "對照", "查證", "看過", "沒問題", "無誤", "正確", "相同", "一致", "原文", "原件",
    "來源", "紀錄", "內容", "已", "有", "再", "過", "了", "均", "都",
];
const KEEP: &str = "保留";

/// 「保留 過敏欄已再查過原件」：交回後一個字都沒改時，說明為什麼保留原文。
pub fn kept(note: &str) -> Option<&str> {
    let gap = |c: char| c.is_whitespace() || c == '：' || c == ':';
    note.lines().find_map(|line| line.trim().strip_prefix(KEEP)?.strip_prefix(gap)).map(str::trim)
}

/// 一行說明拆成代號和依據。小寫、全形、行首的符號、代號後面的標點都認得，「- n1、依據」就是 N01。
fn entry(line: &str) -> Option<(String, &str)> {
    let half = |c: char| if ('！'..='～').contains(&c) { char::from_u32(c as u32 - 0xFEE0).unwrap_or(c) } else { c };
    let line = super::critical::unbullet(line.trim()).trim_start_matches(['[', '［', '【', '(', '（', '「']);
    let kind = line.chars().next()?;
    let body = &line[kind.len_utf8()..];
    let kind = half(kind).to_ascii_uppercase();
    let size = body.find(|c| !half(c).is_ascii_digit()).unwrap_or(body.len());
    let number: usize = body[..size].chars().map(half).collect::<String>().parse().ok()?;
    let gap = |c: char| c.is_whitespace() || "、，,：:．.。）)］]】」-－".contains(c);
    // 「P1」「V1」是來源代碼，待回查的要寫成兩位數「P01」。
    let source = "PV".contains(kind) && body[..size].chars().count() < 2;
    ("FWNQPV".contains(kind) && !source).then(|| (format!("{kind}{number:02}"), body[size..].trim_start_matches(gap)))
}

/// 說明欄整理成一行一個代號，存起來給接班者看的就是這一份。沒有代號的行是接著上一行寫的。
pub fn arranged(pending: &[String], note: &str) -> String {
    let codes: Vec<&str> = pending.iter().filter_map(|v| v.split_whitespace().next()).collect();
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for line in note.lines().map(str::trim).filter(|line| !line.is_empty()) {
        // 清單裡沒有的單一位數，當成接著寫的字。
        let own = entry(line).filter(|(code, _)| codes.contains(&code.as_str()));
        let wrong = own.is_none() && entry(line).is_some_and(|(code, _)| line.contains(&code));
        match (own, out.last_mut()) {
            (Some((code, why)), _) => {
                out.push(format!("{code} {why}"));
                open = true;
            }
            (None, Some(last)) if open && !wrong && !line.starts_with(KEEP) => {
                last.push(' ');
                last.push_str(line);
            }
            _ => {
                out.push(line.to_owned());
                open = false;
            }
        }
    }
    out.join("\n")
}

pub(super) fn validate(pending: &[String], note: &str) -> Result<(), String> {
    if pending.is_empty() {
        return Ok(());
    }
    let note = arranged(pending, note);
    // 代號要整個相同，P10 不能對到 P100。
    let number = |code: &str| {
        pending.iter().any(|item| item.split_whitespace().next() == Some(code) && item.contains(super::NO_NUMBER))
    };
    let unsure = |code: &str| {
        pending.iter().any(|item| item.split_whitespace().next() == Some(code) && item.contains(super::MAYBE_NUMBER))
    };
    let mut remaining: Vec<&str> = pending
        .iter()
        .filter_map(|v| v.split_whitespace().next())
        .collect();
    for line in note.lines() {
        // 交回後決定不改稿時另寫的一行，由 `kept` 檢查。
        if line.starts_with(KEEP) {
            continue;
        }
        let first = remaining.first().copied().unwrap_or("F02");
        let example = match &first[..1] {
            "Q" => "請小夜班於 20:00 前向家屬詢問",
            "P" => "高氧治療師是職稱，不是姓名",
            "V" => "換藥護理師的原話，已請對方補充",
            "N" => "本班親自給藥，已補記用藥單",
            _ => "病人的原話，和來源說的是同一件事",
        };
        let Some((key, reason)) = entry(line) else {
            return Err(format!("說明裡「{line}」這一行沒有代號。請先寫代號，再寫依據，例如「{first} {example}」。"));
        };
        let key = key.as_str();
        let Some(index) = remaining.iter().position(|id| *id == key) else {
            return Err(if pending.iter().any(|item| item.split_whitespace().next() == Some(key)) {
                format!("{key} 寫了兩次，請合成一行。")
            } else {
                format!("這次的待回查清單沒有 {key}，請對照清單上的代號。")
            });
        };
        if number(key) {
            return Err(format!("{key} 是電話或證號，寫理由也不能保留。請從稿件刪除。"));
        }
        if reason.chars().filter(|c| c.is_alphanumeric()).count() < 4 {
            return Err(format!("請在 {key} 後填寫至少四字的核對理由。"));
        }
        // 「已核對原文」套在哪一項都通，看不出查了什麼。
        let specific = GENERIC.iter().fold(reason.to_owned(), |s, w| s.replace(w, ""));
        if specific.chars().filter(|c| c.is_alphanumeric()).count() < 2 {
            return Err(format!("{key} 只寫「{}」看不出查了什麼。請寫明依據或改寫的原因。", reason.trim()));
        }
        remaining.remove(index);
    }
    if !remaining.is_empty() {
        // F、W 要改回來源原文。N 是來源沒有的句子。P、V 是姓名與含糊說法，要改寫。
        let codes = |kinds: &[char]| -> Vec<&str> {
            remaining.iter().copied().filter(|code| code.starts_with(kinds) && !number(code) && !unsure(code)).collect()
        };
        let numbers: Vec<&str> = remaining.iter().copied().filter(|code| number(code)).collect();
        let maybe: Vec<&str> = remaining.iter().copied().filter(|code| unsure(code)).collect();
        let steps: Vec<_> = [
            ("請補回 ", codes(&['F', 'W']), " 的原文及引用"),
            ("請刪除 ", codes(&['N']), " 列出的句子"),
            ("請寫明 ", codes(&['Q']), " 由誰、何時查證"),
            ("請改寫 ", codes(&['P', 'V']), " 的用字"),
            ("請刪除 ", numbers, " 列出的號碼"),
            ("請看 ", maybe, " 是不是電話，是就刪除"),
        ]
            .into_iter()
            .filter(|(_, codes, _)| !codes.is_empty())
            .map(|(before, codes, after)| format!("{before}{}{after}", codes.join("、")))
            .collect();
        let how = if remaining.iter().all(|code| number(code)) {
            ""
        } else if remaining.iter().all(|code| code.starts_with('Q')) {
            "在「覆核與修改說明」每項寫一行，先寫代號，再寫查證安排。"
        } else if remaining.iter().any(|code| number(code)) {
            "號碼以外的項目確認要保留時，在「覆核與修改說明」每項寫一行代號和依據。"
        } else {
            "確認要保留時，在「覆核與修改說明」每項寫一行代號和依據。"
        };
        return Err(format!("{}。{how}", steps.join("，")));
    }
    Ok(())
}
