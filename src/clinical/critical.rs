//! H2 release checks for the built-in synthetic records only. Reconstruct
//! trusted content from the current snapshot, never from the edited draft.
//!
//! 以整句為單位和來源對照。稿件的一句要整句照原文，而且寫在同一筆來源的代碼下，才算沒有改。
//! 換行、換標點、換句子先後不算改。其餘不是擋下，就是列出來：
//! 數值、單位、左右、否定、過敏、待回報狀態、交辦和時間的改動，以及沒有來源卻寫了這些的句子，直接擋下。
//! 其他差別不判斷意思，逐項列成代號，由交班者寫依據，接班者也看得到。
use super::{invalid, pending, source_token};
use crate::{isbar, workflow::Workflow, AppError, CaseId, CaseState, SourceRecord};
use std::collections::{BTreeMap, BTreeSet};

fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

// Match each statement to its *following* full reference. A reference in a
// different field (or a second unsupported reading) must not cover a change.
fn segments(s: &str) -> BTreeMap<&str, String> {
    let mut rows = BTreeMap::<&str, String>::new();
    let mut rest = s;
    while let Some((body, tail)) = rest.split_once('［') {
        let Some((_, after)) = tail.split_once('］') else {
            break;
        };
        let key = &rest[body.len()..rest.len() - after.len()];
        rows.entry(key).or_default().push_str(body);
        rest = after;
    }
    if !rest.trim().is_empty() {
        rows.insert("", rest.to_owned());
    }
    rows
}

/// 會改變左右顯示方向的字元。「97」前面多一個，畫面上就變成「79」。
fn turns(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// 去掉看不見的字元，從通訊軟體或 PDF 貼上時常會夾帶。存稿時先去掉，讓比對的字和畫面上的字一樣。
pub fn visible(text: &str) -> String {
    let hidden = |c: char| {
        turns(c)
            || matches!(c, '\u{200B}'..='\u{200D}' | '\u{2060}'..='\u{2064}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0000}'..='\u{E0FFF}')
            || matches!(c, '\u{FEFF}' | '\u{00AD}' | '\u{180E}' | '\u{3164}')
            || c.is_control() && !c.is_whitespace()
    };
    // Word 和 PDF 的換行有好幾種字元，畫面上都會換行。
    let seen = |c: char| match c {
        '\u{2028}' | '\u{2029}' | '\u{85}' | '\u{B}' | '\u{C}' => '\n',
        // 這個「空白」畫出來是一條橫線。
        '\u{1680}' => '—',
        _ => c,
    };
    text.chars().map(seen).filter(|&c| !hidden(c)).collect()
}

/// 存稿前整理：去掉看不見的字元。手打的來源代碼，括號或中間的點打成相似的字時，改成標準寫法。
/// 畫面上的代碼只顯示「P2」，照著打「［P2］」也認得是本床的那一筆。
pub fn received(text: &str, sources: &[SourceRecord]) -> String {
    let text = visible(text);
    let (mut out, mut rest) = (String::with_capacity(text.len()), text.as_str());
    while let Some(at) = rest.find(['[', '［', '【', '〔', '(', '（']) {
        let body = &rest[at + rest[at..].chars().next().map_or(1, char::len_utf8)..];
        let end = body.find([']', '］', '】', '〕', ')', '）']).unwrap_or(0);
        let typed = half_width(&body[..end]);
        let short = || sources.iter().find(|s| s.id.rsplit('-').next() == Some(typed.as_str())).map(source_token);
        let Some(code) = source_code(&typed).or_else(short) else {
            let next = rest.len() - body.len();
            out.push_str(&rest[..next]);
            rest = body;
            continue;
        };
        out.push_str(&rest[..at]);
        out.push_str(&code);
        rest = &body[end + body[end..].chars().next().map_or(0, char::len_utf8)..];
    }
    out + rest
}

/// 全形和小寫的代碼換成半形大寫，拿掉空白。
fn half_width(text: &str) -> String {
    let half = |c: char| if ('！'..='～').contains(&c) { char::from_u32(c as u32 - 0xFEE0).unwrap_or(c) } else { c };
    text.chars().map(half).filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_uppercase()
}

/// 「EVAL-02-P2·v1.0」這類寫法對應的標準代碼。傳入的字已經換成半形大寫。
fn source_code(text: &str) -> Option<String> {
    let (id, version) = text.split_once('V').map_or_else(|| ("", ""), |_| {
        let at = text.rfind('V').unwrap_or_default();
        (text[..at].trim_end_matches(['・', '·', '•', '‧', '･', '.', '-']), &text[at + 1..])
    });
    let mut parts = id.split('-');
    let digits = |t: &str, size: usize| t.len() == size && t.bytes().all(|b| b.is_ascii_digit());
    let bed = matches!(parts.next()?, "DEMO" | "EVAL") && digits(parts.next()?, 2);
    let record = parts.next()?;
    let known = record.starts_with(['P', 'S', 'V']) && digits(&record[1..], 1) && parts.next().is_none();
    let (major, minor) = version.split_once('.')?;
    (bed && known && digits(major, 1) && digits(minor, 1)).then(|| format!("［{id}・v{version}］"))
}

// 一般鍵盤打不出下標或全形符號，也可能用中文寫數字。數值和單位沒變，寫法不同不算改動。
pub(super) fn tidy(text: &str) -> String {
    // 先換成下標，「SpO₂97%」和「SpO₂ 97 %」才會相同，「SpO 295 %」不會被當成 95 %。
    let text = ["SPO2", "spo2", "Spo2", "SPO₂", "SpO2"].iter().fold(visible(text), |text, w| text.replace(w, "SpO₂"));
    let mut joined = String::new();
    for word in text.split_whitespace() {
        // 數字之間和小數點旁邊的空白不能拿掉，「9 7 %」不是「97 %」，「1. 5 公分」會看成第 1 項、5 公分。
        let digit = |c: char| c.is_ascii_digit() || ('０'..='９').contains(&c);
        let point = ['.', '．'];
        if joined.trim_end_matches(point).ends_with(digit) && word.trim_start_matches(point).starts_with(digit) {
            joined.push(' ');
        }
        joined.push_str(word);
    }
    let wide = |c: char| match c {
        '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap_or(c),
        '％' => '%',
        '．' => '.',
        '／' => '/',
        '(' => '（',
        ')' => '）',
        _ => c,
    };
    let text = joined
        .chars()
        .map(wide)
        .collect::<String>()
        .replace("次/分", "次／分")
        .replace("次/min", "次／分")
        .replace('℃', "°C")
        .replace(['º', '˚'], "°")
        .replace("度C", "°C")
        .replace("°c", "°C")
        .replace('：', ":")
        .replace("ml", "mL")
        .replace("ML", "mL")
        .replace("mmhg", "mmHg")
        .replace([',', '､'], "，")
        .replace(';', "；");
    // 「體溫：36.7」和「體溫 36.7」相同。
    let text = MEASURED.iter().fold(text, |text, item| text.replace(&format!("{item}:"), item));
    // 體溫的「36.7 度」就是攝氏。
    let text = match text.strip_suffix('度').filter(|text| text.starts_with("體溫")) {
        Some(value) => format!("{value}°C"),
        None => text,
    };
    bed_number(&range(&arabic(&text)))
}

/// 後面會接數值的量測項目。
const MEASURED: [&str; 8] = ["血壓", "體溫", "心率", "呼吸", "SpO₂", "血氧", "飲水", "尿量"];

/// 兩個數字中間的連接符號有很多種，「0-10 分」和「0–10 分」相同。
fn range(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let digit = |n: Option<usize>| n.and_then(|n| chars.get(n)).is_some_and(char::is_ascii_digit);
    let one = |(n, c): (usize, &char)| {
        let between = digit(n.checked_sub(1)) && digit(Some(n + 1));
        if between && matches!(c, '-' | '－' | '−' | '—' | '~' | '～') { '–' } else { *c }
    };
    chars.iter().enumerate().map(one).collect()
}

/// 「02 床」和「2 床」是同一床。
fn bed_number(text: &str) -> String {
    let mut out = String::new();
    for part in text.split_inclusive('床') {
        let body = part.strip_suffix('床').unwrap_or(part);
        let from = body.rfind(|c: char| !c.is_ascii_digit()).map_or(0, |n| n + body[n..].chars().next().map_or(1, char::len_utf8));
        let number = body[from..].trim_start_matches('0');
        let short = part.ends_with('床') && !number.is_empty() && !body[..from].ends_with([':', '.', '/']);
        out.push_str(&body[..from]);
        out.push_str(if short { number } else { &body[from..] });
        out.push_str(&part[body.len()..]);
    }
    out
}

/// 中文數字後面接這些字，才當成數量。
const COUNTED: [&str; 61] = [
    "床", "歲", "分", "度", "次", "天", "日", "月", "週", "小時", "秒", "公分", "毫升", "毫克", "公克", "公斤", "人",
    "杯", "碗", "口", "匙", "顆", "片", "粒", "包", "瓶", "袋", "趟", "回", "位", "個", "種", "項", "件", "處", "條",
    "支", "張", "管", "根", "倍", "點", "班", "層", "格", "mg", "mL", "ml", "mmHg", "°C", "%", "cc", "kg", "g",
    "公升", "筆", "小片", "大片", "小塊", "大塊", "型",
];
/// 中文小數後面接這些單位才換算，「三點八分」可能是時間。
const DECIMAL: [&str; 9] = ["度", "°C", "%", "公斤", "公分", "公升", "毫升", "mL", "kg"];
/// 「一處」「一位」只是說有一個，和「1 處」視為相同，不當成數值比對。
const SINGLE: [char; 12] = ['位', '個', '種', '項', '件', '處', '點', '班', '條', '度', '筆', '則'];

// 「十一床」「三十九度」換成阿拉伯數字，寫對的比得過，寫錯的也擋得下。後面沒有單位的不動。
fn arabic(text: &str) -> String {
    let digit = |c: char| match c {
        '〇' => Some(0),
        '兩' => Some(2),
        _ => "零一二三四五六七八九".chars().position(|d| d == c),
    };
    let mut out = String::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let run: String = rest.chars().take_while(|&c| digit(c).is_some() || "十百".contains(c)).collect();
        let after = &rest[run.len()..];
        // 「1 處」寫成「一處」。「11 處」「2.1 處」不動。
        let alone = first == '1' && !out.ends_with(|c: char| c.is_ascii_digit() || matches!(c, '.' | ':' | '/' | '–' | '-'));
        if alone && rest[1..].starts_with(SINGLE) && !rest[1..].starts_with(['點', '度', '班']) {
            out.push('一');
            rest = &rest[1..];
            continue;
        }
        // 「第二型」「九十二」「一百八」後面沒有單位也是數值。「十二指腸」「五十肩」是名稱。
        let large = run.chars().count() > 1 && run.contains(['十', '百']) && !["指腸", "肩"].iter().any(|w| after.starts_with(w));
        let counted = COUNTED.iter().any(|u| after.starts_with(u)) || large || out.ends_with('第') && !run.is_empty();
        // 不是數量的說法：「十分清楚」「下一次」「哪一位」「一個」「一點」「一度失去意識」。
        let adverb = run == "十" && after.strip_prefix('分').is_some_and(|t| t.starts_with(|c: char| c != '鐘' && !STOPS.contains(&c)));
        let article = run == "一"
            && (out.ends_with(|c| "上下這那哪同某每另任".contains(c))
                || after.starts_with(SINGLE));
        // 「五六歲」是五到六歲，「四五十」是四十到五十，都不是 56 和 450。「一一核對」不是數量，「一八零」是 180。
        let nonzero = |c: char| digit(c).is_some_and(|d| d > 0);
        let zero = run.contains(['零', '〇']);
        let placed = run.contains(['十', '百']);
        let chars: Vec<char> = run.chars().collect();
        // 「兩百四百」「二十六十」也是兩個數字，不能加總。
        let units: Vec<char> = chars.iter().copied().filter(|c| "十百".contains(*c)).collect();
        let twin = chars.windows(2).any(|w| nonzero(w[0]) && nonzero(w[1]) && (placed || !zero && w[0] != w[1]))
            || !matches!(units[..], [] | ['十'] | ['百'] | ['百', '十'])
            // 「零十二床」不是 12，也不是 2。
            || chars.windows(2).any(|w| digit(w[0]) == Some(0) && "十百".contains(w[1]));
        let counted = counted || zero && !placed && chars.len() > 1 && chars.iter().any(|&c| nonzero(c));
        if twin {
            for (n, c) in chars.iter().enumerate() {
                if n > 0 && nonzero(*c) && nonzero(chars[n - 1]) {
                    out.push('–');
                }
                match digit(*c) {
                    Some(d) => out.push(char::from(b'0' + d as u8)),
                    None => out.push(*c),
                }
            }
            rest = after;
            continue;
        }
        if run.is_empty() || adverb || article || !counted {
            let step = run.len().max(first.len_utf8());
            out.push_str(&rest[..step]);
            rest = &rest[step..];
            continue;
        }
        let (mut total, mut last) = (0_usize, None::<usize>);
        for c in run.chars() {
            match digit(c) {
                Some(d) => last = Some(last.unwrap_or(0).saturating_mul(10).saturating_add(d)),
                None => {
                    let unit = if c == '十' { 10 } else { 100 };
                    total = total.saturating_add(last.take().unwrap_or(1).saturating_mul(unit));
                }
            }
        }
        // 「一百八」是 180，「一百零八」才是 108。
        let tens = run.chars().rev().nth(1) == Some('百');
        let last = last.unwrap_or(0).saturating_mul(if tens { 10 } else { 1 });
        // 「9 五 %」「4 五十 mL」不能和前面的數字接成 95 和 450。
        if out.ends_with(|c: char| c.is_ascii_digit()) {
            out.push(' ');
        }
        out.push_str(&total.saturating_add(last).to_string());
        if after.starts_with(|c: char| c.is_ascii_digit()) {
            out.push(' ');
        }
        rest = after;
        // 「三十七點八度」。
        let tail = after.strip_prefix('點').unwrap_or_default();
        let part: String = tail.chars().map_while(|c| digit(c).map(|d| char::from(b'0' + d as u8))).collect();
        let left = &tail[tail.char_indices().nth(part.len()).map_or(tail.len(), |(n, _)| n)..];
        if !part.is_empty() && DECIMAL.iter().any(|u| left.starts_with(u)) {
            out.push('.');
            out.push_str(&part);
            rest = left;
        }
    }
    out
}

// These small equivalences are for this teaching vocabulary. No numeric
// symbols, decimal points, measurement slashes or negations are stripped.
fn literal(t: &str) -> String {
    tidy(t)
        .trim_end_matches(['。', '；'])
        .replace(['，', '、', '；'], "，")
        .replace("責任護理師需要", "責任護理師須")
        .replace("責任護理師要", "責任護理師須")
        .replace("責任護理師需", "責任護理師須")
        .replace("仍待回傳", "尚未回傳")
        .replace("尚未回覆", "仍待回覆")
        .replace("尚未回報", "仍待回報")
}

// For narrative sources, preserve ordered measurements, times, units,
// negation and laterality. Prose outside these cues still needs human review.
fn cues(text: &str) -> Vec<String> {
    // 逐行看，免得把上一行行尾和下一行行首拼成一個詞。
    text.lines().flat_map(line_cues).collect()
}

fn line_cues(text: &str) -> Vec<String> {
    const TERMS: &[&str] = &[
        "未",
        "沒有",
        "沒",
        "否認",
        "無",
        "不",
        "尚待",
        "仍待",
        "已完成",
        "已回",
        "已簽發",
        "左",
        "右",
        "過敏",
        "陰性",
        "陽性",
        "停用",
        "新增",
        "小夜班",
        "大夜班",
        "口服",
        "飲水",
        "尿量",
        "一次",
        "一杯",
        "半碗",
        "白痰",
        "稀便",
        "雙腿",
        "雙腳",
        "雙側",
        "男性",
        "女性",
        "血壓",
        "體溫",
        "心率",
        "呼吸",
        "SpO₂",
        "血氧",
        "氧氣支持",
        "DNR",
        "dnr",
        "NKDA",
        "nkda",
        "取消",
        "白班",
        "日班",
        "大夜",
        "小夜",
        "已收到",
    ];
    const UNITS: &[&str] = &[
        "mmHg",
        "次／分",
        "次/分",
        "mL",
        "mg",
        "°C",
        "公分",
        "毫升",
        "床",
        "分",
        "%",
        "天",
        "歲",
    ];
    let clean = tidy(text);
    let mut s = clean.as_str();
    let mut out = Vec::new();
    while let Some(first) = s.chars().next() {
        // 漢字的「一、十」不算數字，這裡只看阿拉伯數字和上下標。
        if first.is_numeric() {
            let before = &clean[..clean.len() - s.len()];
            let signed = before.ends_with(['-', '−', '－', '–']);
            let mut n = s
                .find(|c: char| !c.is_numeric() && !".:/–-－~～".contains(c))
                .unwrap_or(s.len());
            if let Some(unit) = UNITS.iter().chain(&COUNTED).find(|&&u| s[n..].starts_with(u)) {
                n += unit.len();
            }
            // 「0-10 分」和「0–10 分」是同一件事。「-3 分」和「3 分」不是。
            let value = s[..n].replace(['-', '－', '~', '～'], "–");
            out.push(if signed { format!("負{value}") } else { value });
            s = &s[n..];
        } else if let Some(word) = TERMS.iter().find(|&&v| s.starts_with(v)) {
            s = &s[word.len()..];
            // 左右要連同部位，左手背和右胸壁對調才看得出來。
            let place = s.chars().find(|c| !"側邊方".contains(*c));
            let place = place.filter(|_| matches!(*word, "左" | "右"));
            out.push(word.chars().chain(place).collect());
        } else {
            s = &s[first.len_utf8()..];
        }
    }
    out
}

/// 沒有來源的一句不能自己寫的字：數值、否定、左右、過敏、檢查結果的狀態，和改派責任。
/// 「深呼吸」「多飲水」「告知小夜班同仁」「心情不錯」不算，列成代號由交班者寫依據。
/// `whole` 是整句，用來看是不是在交代或衛教。`own` 是自己這一床的床號和年齡，提到它不算寫了數值。
fn claim(text: &str, whole: &str, own: &[String]) -> Option<String> {
    // 「報告回來了沒」「出來了沒有」是在問，不是說沒有。
    let end = text.trim_end_matches(['？', '?', '。', ' ']);
    let asked = ["了沒有", "了沒", "了嗎", "嗎"].iter().find_map(|w| end.strip_suffix(w));
    let text = asked.unwrap_or(text);
    let plain = compact(text);
    let later = asked.is_some() || ["如果", "若", "一旦", "萬一"].iter().any(|w| whole.contains(w))
        || AWAITED[0].iter().any(|verb| plain.match_indices(verb).any(|(at, _)| supposed(&plain[at + verb.len()..])));
    // 「檢驗科已回覆」說的是單位，不是檢驗結果。
    let matter = UNITS_ASKED.iter().fold(plain.clone(), |t, unit| t.replace(unit, ""));
    let result = ["報告", "結果", "檢查", "檢驗", "檢體", "判讀", "排程", "交辦", "追蹤"].iter().any(|w| matter.contains(w));
    // 「已跟小夜班當面交代」是告訴了誰。「改由白班負責」是改派責任。
    let told = ["告知", "通知", "知會", "提醒", "說明", "交代", "交待", "當面"].iter().any(|w| plain.contains(w))
        && !["改由", "改派", "改成", "轉給", "負責"].iter().any(|w| plain.replace("負責的", "").contains(w));
    // 說的是處置、感受或時段，不是來源沒有的數值、否定、部位或報告狀態。
    let fine = [
        "不錯", "不適", "不安", "不久", "不斷", "不少", "不過", "不同", "不時", "不舒服", "不好意思", "不清楚", "不想", "不願",
        "差不多", "睡不著", "睡不好", "吃不下", "左右翻身", "左右側翻身", "已回病房", "已回床", "已回房", "已回家", "已回到", "今日班", "當日班",
        "明日班", "昨日班", "本日班", "一張", "一份", "一口一口", "一天到晚", "百分之百", "三班", "無菌", "無障礙",
        "無力", "有沒有", "小夜燈", "不小心", "不太", "不穩", "不順", "不夠", "無粉", "一回報", "一回傳", "一回覆", "一回來",
    ];
    let mut bare = fine.iter().fold(gases(text), |t, w| t.replace(w, ""));
    // 「請先不要倒掉」「衛教不可自行下床」是交代，不是說某件事沒有發生。不施行急救這類決定不算。
    let limit = ["插管", "急救", "壓胸", "電擊", "CPR", "維生"].iter().any(|w| whole.contains(w));
    if !limit && ["請", "教", "提醒", "交代", "交待", "告知", "說明", "叮嚀", "叮囑", "囑咐"].iter().any(|w| whole.contains(w)) {
        bare = ["不要", "不可", "不能"].iter().fold(bare, |t, w| t.replace(w, ""));
    }
    // 英文寫的過敏、否定和限制處置，和中文一樣要有來源。
    const ENGLISH: [&str; 12] = ["no", "not", "none", "nil", "denies", "denied", "without", "negative", "nka", "nkda", "dnr", "dni"];
    let mut words = text.split(|c: char| !c.is_ascii_alphabetic()).filter(|w| !w.is_empty());
    // Rt、Lt 是左右。全部大寫的 RT 是呼吸治療師，不算。
    if let Some(word) = words.find(|w| w.to_ascii_lowercase().starts_with("allerg") || ENGLISH.iter().any(|e| w.eq_ignore_ascii_case(e)) || ["Rt", "Lt", "rt", "lt"].contains(w)) {
        return Some(word.to_owned());
    }
    if let Some(sign) = ["(-)", "（-）", "（－）", "(+)", "（+）", "（＋）"].iter().find(|sign| text.contains(**sign)) {
        return Some((*sign).to_owned());
    }
    // 「報告出來了」和「報告已回」一樣。「等報告出來再通知」是還沒有。
    if let Some(at) = ["報告", "結果"].iter().find_map(|w| plain.find(w).map(|at| at + w.len())) {
        let back = ["出來了", "回來了", "有了", "好了", "已出來", "已經出來", "已經回來"].iter().find(|w| plain[at..].contains(**w));
        let waiting = ["等", "待", "若", "如果", "還沒", "尚未", "未", "沒"].iter().any(|w| plain.contains(w));
        if let Some(back) = back.filter(|_| !waiting && !later) {
            return Some((*back).to_owned());
        }
    }
    cues(&bare).into_iter().find(|cue| match cue.as_str() {
        cue if own.iter().any(|o| o == cue) => false,
        "血壓" | "體溫" | "心率" | "呼吸" | "SpO₂" | "血氧" | "飲水" | "尿量" | "稀便" | "白痰" | "口服" | "男性" | "女性" | "雙腿"
        | "雙腳" | "雙側" => false,
        "小夜班" | "大夜班" | "白班" | "日班" | "大夜" | "小夜" => !told,
        "已完成" => result && !told,
        "已回" | "已簽發" | "已收到" => result && !later,
        _ => true,
    })
}

/// 比對數值和否定這些關鍵字時，口語和書面的說法算同一個。字有改，仍會列成代號。
fn spoken(text: &str) -> String {
    const SAME: [(&str, &str); 12] = [
        ("喝水", "飲水"), ("白色的痰", "白痰"), ("白色痰", "白痰"), ("稀的大便", "稀便"), ("吸氣", "呼吸"), ("小便量", "尿量"),
        ("兩側", "雙側"), ("兩腿", "雙腿"), ("兩腳", "雙腳"), ("沒有", "未"), ("沒", "未"), ("無", "未"),
    ];
    // 「那一杯」和「一杯」的數量相同。
    let text = tidy(&text.replace("那一", "一").replace("這一", "一"));
    SAME.iter().fold(text, |text, (from, to)| text.replace(from, to))
}

/// 一段話裡不能改掉的東西。第一個值是量測項目和緊接在後的數值，可以換先後。
/// 第二個值是其他數值、否定、左右、過敏、狀態和班別，先後也要相同。單獨出現的「飲水」「血壓」只是用詞。
fn hard(texts: &[&str]) -> (Vec<String>, Vec<String>) {
    let (mut pairs, mut rest) = (Vec::new(), Vec::new());
    for text in texts {
        let mut left = spoken(text);
        for item in MEASURED {
            while let Some(at) = left.find(item) {
                let after = left[at + item.len()..].to_owned();
                let number = cues(&after).into_iter().next().filter(|_| after.starts_with(|c: char| c.is_ascii_digit()));
                if let Some(number) = &number {
                    pairs.push(format!("{item}{number}"));
                }
                // 量測值拿掉，免得再算一次。
                let after = number.map_or(after.as_str(), |n| after.strip_prefix(n.as_str()).unwrap_or(&after));
                left = format!("{}，{after}", &left[..at]);
            }
        }
        rest.extend(cues(&left).into_iter().filter(|cue| !["稀便", "白痰"].contains(&cue.as_str())));
    }
    pairs.sort_unstable();
    (pairs, rest)
}

/// 「1張」在稿件裡寫成「一張」時，引用稿件的寫法。
fn as_written(cue: &str, whole: &str) -> Option<String> {
    let han = |two: char| -> String {
        let one = |c: char| match c.to_digit(10) {
            Some(2) => two,
            Some(d) => "零一二三四五六七八九".chars().nth(d as usize).unwrap_or(c),
            None => c,
        };
        cue.chars().map(one).collect()
    };
    let whole = compact(whole).to_ascii_lowercase();
    [cue.to_owned(), han('二'), han('兩')].into_iter().find(|word| whole.contains(&word.to_ascii_lowercase()))
}

/// 在原文裡找出這個詞，中間的空格不算。「38.2 °C」統一寫法後是「38.2°C」。
fn spot<'a>(raw: &'a str, word: &str) -> Option<&'a str> {
    let word: Vec<char> = word.chars().filter(|c| !c.is_whitespace()).collect();
    raw.char_indices().find_map(|(start, _)| {
        let mut left = word.iter();
        for (n, c) in raw[start..].char_indices() {
            if c.is_whitespace() && n > 0 {
                continue;
            }
            if !left.next()?.eq_ignore_ascii_case(&c) {
                return None;
            }
            if left.as_slice().is_empty() {
                return Some(&raw[start..start + n + c.len_utf8()]);
            }
        }
        None
    })
}

/// 「O2」「CO2」是名稱，裡面的 2 不是數值。「O2 3 L」的 3 才是。
fn gases(text: &str) -> String {
    ["PaCO2", "EtCO2", "CO2", "CO₂", "PaO2", "SaO2", "O2", "O₂", "o2"].iter().fold(text.replace("SpO2", "SpO₂"), |t, w| {
        t.split("SpO₂").map(|part| part.replace(w, "")).collect::<Vec<_>>().join("SpO₂")
    })
}

/// 另起一行、以「待確認」開頭，寫來源沒有的事。傳回後面寫的內容。前面可以有項目符號，也可以用括號框住。
fn unknown_line(line: &str) -> Option<&str> {
    let line = unbullet(line.trim()).trim_start_matches(['【', '（', '(', '〔', '「', '[']);
    let rest = line.strip_prefix("待確認")?;
    Some(rest.trim_start_matches(|c: char| c.is_whitespace() || "：:，,、。】）)〕」]".contains(c)))
}

/// 拿掉來源代碼，剩下寫的內容。
fn uncoded(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some((body, tail)) = rest.split_once('［') {
        let Some((_, after)) = tail.split_once('］') else { break };
        out.push_str(body);
        rest = after;
    }
    out + rest
}

// 去掉「待確認」行後的欄位內容。每項檢查都用同一份，免得夾在中間的行改變比對結果。那些行另外列成 Q。
pub(super) fn known(field: &str) -> String {
    // 留下空行，上一行和下一行才不會被當成同一句的換行。
    let blank = |line| if unknown_line(line).is_some() { "\n" } else { line };
    field.split_inclusive('\n').map(blank).collect::<String>().trim_end().to_owned()
}

// 寫了「11 床」「九床」或「66 歲」才算對回床號。「可自行下床」不算。
fn names_bed(text: &str) -> bool {
    let text = compact(text);
    let number = |c: char| c.is_numeric() || "一二三四五六七八九十百".contains(c);
    ['床', '歲'].iter().any(|mark| {
        text.match_indices(*mark)
            .any(|(at, _)| text[..at].ends_with(number))
    })
}

// 問號和驚嘆號會改變語氣，不當成一般標點。
const STOPS: [char; 8] = ['，', ',', '。', '；', ';', '、', '､', '\n'];
/// 工作站附上補充來源時加的標題。
const SUPPLEMENT: &str = "追蹤安排補充";

/// 稿件裡的一個子句，和它寫在哪裡。
#[derive(Clone)]
struct Piece<'a> {
    raw: &'a str,
    /// 統一寫法後拿來比對的字。
    text: String,
    /// 同上，但不套用「要查詢＝須查詢」這類同義寫法。
    exact: String,
    line: usize,
    sentence: usize,
    /// 和前一個子句之間的標點。只有換行時是 '\n'，一段話的開頭是 '\0'。
    gap: char,
    /// 一段話或一行的開頭，可能帶著紀錄時間。
    head: bool,
    /// 這個子句後面最近的來源代碼。整段都沒有代碼時是空字串。
    token: &'a str,
    /// 和代碼寫在同一行。
    own: bool,
    /// 同一筆代碼連續寫的一段。中間隔著別筆來源就換一段，不能接起來算同一句。
    block: usize,
    /// 行首的時間、標題或項目符號已經拿掉，不是上一行接下來的字。
    cut: bool,
}

/// 依原文順序拆出每個子句。代碼管的是它前面的話，和讀稿的人看到的一樣。
fn read(field: &str) -> Vec<Piece<'_>> {
    let (mut out, mut line, mut sentence, mut at) = (Vec::<Piece>::new(), 0, 0, 0);
    loop {
        let open = field[at..].find('［').map(|n| at + n);
        let close = open.and_then(|open| field[open..].find('］').map(|n| open + n + '］'.len_utf8()));
        let (stop, next) = match (open, close) {
            (Some(open), Some(close)) => (open, close),
            _ => (field.len(), field.len()),
        };
        let token = &field[stop..next];
        let (first, mut from, mut gap, mut seam, mut head) = (out.len(), at, '\0', line, true);
        // 連續幾個標點時，看停頓最久的那一個。
        let rank = |c: char| "\n、，；。".chars().position(|p| p == c);
        for (n, c) in field[at..stop].char_indices().map(|(n, c)| (at + n, c)).chain([(stop, '。')]) {
            if !STOPS.contains(&c) {
                continue;
            }
            let raw = field[from..n].trim();
            // 「1、清醒可對答」的 1 是編號，和後面的話一起看。
            let number = head && c == '、' && (1..=2).contains(&raw.len()) && raw.bytes().all(|b| b.is_ascii_digit());
            let line_end = field[from..stop].find('\n').map_or(stop, |at| from + at);
            if number && unbullet(field[from..line_end].trim_start()).len() < field[from..line_end].trim_start().len() - raw.len() {
                continue;
            }
            let text = literal(raw);
            if !text.is_empty() {
                let exact = tidy(raw);
                // 中間空一行，就不是同一句接下來的字。
                let gap = if line > seam + 1 { '。' } else { gap };
                out.push(Piece { raw, text, exact, line, sentence, gap, head, token, own: false, block: 0, cut: false });
                head = false;
            }
            let stop_ = match c {
                '､' => '、',
                ',' => '，',
                ';' => '；',
                _ => c,
            };
            if !raw.is_empty() || rank(stop_) > rank(gap) {
                gap = stop_;
            }
            if !raw.is_empty() {
                seam = line;
            }
            sentence += usize::from(matches!(c, '。' | '\n'));
            if c == '\n' && n < stop {
                line += 1;
                head = true;
            }
            from = n + c.len_utf8();
        }
        for piece in &mut out[first..] {
            piece.own = !token.is_empty() && piece.line == line;
        }
        if next >= field.len() {
            return out;
        }
        at = next;
    }
}

/// 前面沒有任何話的代碼，例如句尾多掛的一個。同一個代碼連寫兩次不算。
fn hollow(field: &str) -> Vec<&str> {
    let (mut out, mut rest, mut last) = (Vec::new(), field, "");
    while let Some((body, tail)) = rest.split_once('［') {
        let Some((_, after)) = tail.split_once('］') else { break };
        let token = &rest[body.len()..rest.len() - after.len()];
        // 只有時間、編號或標點，沒有話。
        let bare = body.trim_matches(|c: char| c.is_whitespace() || STOPS.contains(&c));
        let bare = clock(bare).map_or(bare, |(_, rest)| rest);
        if !bare.contains(|c: char| c.is_alphabetic()) && token != last {
            out.push(token);
        }
        (last, rest) = (token, after);
    }
    out
}

/// 來源的一句，依序由幾個子句組成。生命徵象的每一項各自成一句，順序可以換。
struct Sentence {
    src: usize,
    raw: String,
    parts: Vec<(String, String)>,
    /// 生命徵象的一項。
    vital: bool,
    /// 哪幾個子句前面是頓號。
    listed: Vec<bool>,
}

impl Sentence {
    /// 這個子句在來源裡原本怎麼寫。比對時統一過寫法，引用要用原文。
    fn written(&self, part: &str) -> String {
        let clause = self.raw.split(STOPS).map(str::trim).find(|clause| literal(clause) == part);
        clause.unwrap_or(part).to_owned()
    }
}

fn sentences(sources: &[SourceRecord]) -> Vec<Sentence> {
    let mut out = Vec::new();
    for (src, record) in sources.iter().enumerate() {
        // 過敏欄還沒核對時，工作站會在前面加這句提醒。
        let note = record.text.contains("過敏欄仍待核對").then_some("過敏待確認");
        for text in record.text.split(['。', '\n']).chain(note) {
            let whole = if record.vitals.is_some() { text.split(STOPS).collect() } else { vec![text] };
            for raw in whole {
                let (listed, parts): (Vec<_>, Vec<_>) = read(raw).into_iter().map(|p| (p.gap == '、', (p.text, p.exact))).unzip();
                if !parts.is_empty() {
                    out.push(Sentence { src, raw: raw.trim().to_owned(), parts, vital: record.vitals.is_some(), listed });
                }
            }
        }
    }
    out
}

/// 句首的紀錄時間，和後面的話。「14:20 清醒」「14:20：清醒」「（14:20）清醒」「於 14:20 清醒」都算。
fn clock(raw: &str) -> Option<(String, &str)> {
    let raw = ["紀錄時間", "時間", "於"].iter().find_map(|w| raw.strip_prefix(w)).map_or(raw, |t| t.trim_start_matches([' ', '　', '：', ':']));
    let framed = raw.strip_prefix(['（', '(', '【', '〔', '[']);
    let body = framed.unwrap_or(raw);
    let end = body.find(|c: char| !(c.is_numeric() || matches!(c, ':' | '：'))).unwrap_or(body.len());
    let time = tidy(&body[..end]);
    let (hour, minute) = time.trim_end_matches(':').split_once(':')?;
    let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    if !(1..=2).contains(&hour.len()) || minute.len() != 2 || !digits(hour) || !digits(minute) {
        return None;
    }
    let rest = if framed.is_some() { body[end..].strip_prefix(['）', ')', '】', '〕', ']'])? } else { &body[end..] };
    Some((format!("{hour:0>2}:{minute}"), rest.trim_start_matches([' ', '　', '：', ':'])))
}

/// 沒有冒號的「1420 清醒」。後面要是來源原文才算，免得把數量當成時間。
fn plain_clock(raw: &str) -> Option<(String, &str)> {
    let digits = raw.bytes().take_while(u8::is_ascii_digit).count();
    let (time, rest) = (digits == 4).then(|| raw.split_at(4))?;
    (&time[..2] < "24" && &time[2..] < "60").then(|| (format!("{}:{}", &time[..2], &time[2..]), rest.trim_start_matches([' ', '　', '：', ':'])))
}

/// 去掉行首的項目符號和編號，例如「- 」「1. 」「1、」「(1)」「①」。
/// 後面緊接數值時不是編號：「1、550 mL」會讀成 1,550，「-36.7」是負數。後面是紀錄時間就沒有這個問題。
pub(super) fn unbullet(raw: &str) -> &str {
    let clear = |rest: &str| !rest.starts_with(|c: char| c.is_numeric()) || clock(rest).is_some();
    let signs = |c: char| matches!(c, '-' | '•' | '・' | '*' | '●' | '▪' | '－' | '①'..='⑳');
    let text = raw.trim_start_matches(signs).trim_start();
    if !clear(text) && raw.starts_with(['-', '－']) {
        return raw;
    }
    let open = text.strip_prefix(['(', '（']);
    let number = open.unwrap_or(text);
    let rest = number.trim_start_matches(|c: char| c.is_ascii_digit());
    if !(1..=2).contains(&(number.len() - rest.len())) {
        return text;
    }
    let mark: &[char] = if open.is_some() { &[')', '）'] } else { &['.', '．', ')', '）', '、'] };
    rest.strip_prefix(mark).map(str::trim_start).filter(|rest| clear(rest)).unwrap_or(text)
}

/// 同一欄裡寫在同一個代碼下的話。
struct Stream<'a> {
    token: &'a str,
    src: Option<usize>,
    pieces: Vec<Piece<'a>>,
    /// 每個子句屬於哪一句來源。整句照原文才算，只對上幾個字的是 None。
    of: Vec<Option<usize>>,
    runs: Vec<(usize, usize, usize)>,
    /// 寫出來的紀錄時間、在哪一段、寫在什麼位置。
    times: Vec<(String, usize, *const u8)>,
}

impl<'a> Stream<'a> {
    fn new(token: &'a str, mut pieces: Vec<Piece<'a>>, sources: &[SourceRecord], all: &[Sentence]) -> Self {
        let src = sources.iter().position(|s| !token.is_empty() && source_token(s) == token);
        let mine: Vec<usize> = (0..all.len()).filter(|&n| src.is_none_or(|src| all[n].src == src)).collect();
        let known = |text: &str| mine.iter().any(|&n| all[n].parts.iter().any(|(t, _)| t == text));
        // 整句沒有一個子句出自任何來源，就是自己補的。前面的時間是事情發生的時間，不是紀錄時間寫錯。
        let recorded = |text: &str| all.iter().any(|s| s.parts.iter().any(|(t, _)| t == text));
        let sourced: BTreeSet<usize> = pieces.iter().filter(|p| {
            let raw = unbullet(p.raw);
            recorded(&p.text) || clock(raw).is_some_and(|(_, rest)| recorded(&literal(rest)))
        }).map(|p| p.sentence).collect();
        let mut groups: Vec<(usize, Vec<String>)> = Vec::new();
        for piece in &pieces {
            match groups.last_mut().filter(|(sentence, _)| *sentence == piece.sentence) {
                Some((_, texts)) => texts.push(piece.text.clone()),
                None => groups.push((piece.sentence, vec![piece.text.clone()])),
            }
        }
        // 來源句的第一個子句。它好好地寫在後面時，前面那一段就是自己補的，時間也是它自己的。
        let opens = |text: &str| mine.iter().any(|&n| all[n].parts.first().is_some_and(|(t, _)| t == text));
        let starts: Vec<(usize, *const u8)> = pieces.iter().filter(|p| {
            opens(&p.text) || clock(p.raw).is_some_and(|(_, rest)| opens(&literal(rest)))
        }).map(|p| (p.sentence, p.raw.as_ptr())).collect();
        let mut times = Vec::new();
        let mut last = String::new();
        pieces.retain_mut(|piece| {
            // 「截至」換行「14:00 已登錄」，14:00 是上一行的下半句。
            let whole = format!("{last}{}", piece.text);
            // 上一行自己的紀錄時間不算句子的字。
            last = clock(unbullet(piece.raw)).filter(|(_, rest)| !rest.is_empty()).map_or_else(|| piece.text.clone(), |(_, rest)| literal(rest));
            if piece.head && piece.gap == '\n' && whole.len() > piece.text.len() && mine.iter().any(|&n| all[n].parts.iter().any(|(t, _)| t.starts_with(&whole))) {
                return true;
            }
            if piece.head {
                let rest = unbullet(piece.raw);
                if rest.len() < piece.raw.len() && !rest.is_empty() {
                    (piece.raw, piece.text, piece.exact, piece.cut) = (rest, literal(rest), tidy(rest), true);
                }
            }
            // 兩行併成一行時，第二句前面也會有自己的紀錄時間。
            let again = clock(piece.raw).filter(|(time, rest)| {
                let place = piece.gap == '。' && known(&literal(rest)) || piece.gap == '，' && opens(&literal(rest));
                !piece.head && place && src.is_some_and(|src| sources[src].time == *time)
            });
            if let Some((time, rest)) = again.filter(|_| !known(&piece.text)) {
                times.push((time, piece.block, piece.raw.as_ptr()));
                (piece.raw, piece.text, piece.exact, piece.cut) = (rest, literal(rest), tidy(rest), true);
                return true;
            }
            if !piece.head || known(&piece.text) {
                return true;
            }
            let timed = clock(piece.raw).or_else(|| plain_clock(piece.raw).filter(|(_, rest)| known(&literal(rest))));
            // 「14:05 紀錄的 09:00 為舊排程」的 14:05 是句子的一部分，改了後面的字也不能當成紀錄時間。
            let inside = |time: &str| src.is_some_and(|src| {
                sources[src].time != time && mine.iter().any(|&n| all[n].parts.iter().any(|(t, _)| t.starts_with(time)))
            });
            if timed.as_ref().is_some_and(|(time, _)| inside(time)) {
                return true;
            }
            let own = |time: &str, rest: &str| {
                let before = !recorded(&literal(rest)) && starts.iter().any(|(sentence, at)| *sentence == piece.sentence && *at > piece.raw.as_ptr());
                src.is_some_and(|src| sources[src].time != time) && (before || !sourced.contains(&piece.sentence))
            };
            if timed.as_ref().is_some_and(|(time, rest)| own(time, rest) && !rest.is_empty()) {
                return true;
            }
            let rest = if let Some((time, rest)) = timed {
                // 沒有代碼的行，時間要和那筆來源相同才算照抄。
                let copied = (0..sources.len()).any(|k| {
                    let has = |text: &str| all.iter().any(|s| s.src == k && s.parts.iter().any(|(t, _)| t == text));
                    let row = groups.iter().find(|(sentence, _)| *sentence == piece.sentence);
                    sources[k].time == time && has(&literal(rest)) && row.is_none_or(|(_, texts)| texts[1..].iter().all(|text| has(text)))
                });
                if src.is_none() && !copied {
                    return true;
                }
                times.push((time, piece.block, piece.raw.as_ptr()));
                rest
            } else {
                let Some(record) = src.map(|src| &sources[src]) else { return true };
                // 「把已核對原文帶入 S 欄」用標題代替時間。後面不是那一句原文，就是交班者自己寫的。
                let note = piece.raw.strip_prefix("本班病況").map(str::trim_start);
                let filled = note.filter(|rest| {
                    field(record, "本班病況").is_some_and(|own| read(own).first().is_some_and(|p| p.text == literal(rest)))
                });
                let title = piece.raw.strip_prefix(record.title.as_ref()).and_then(|t| t.strip_prefix('｜'));
                match (filled, title.filter(|_| record.title == SUPPLEMENT)) {
                    (Some(rest), _) => {
                        times.push((record.time.to_string(), piece.block, piece.raw.as_ptr()));
                        rest
                    }
                    (_, Some(rest)) => rest,
                    _ => return true,
                }
            };
            (piece.raw, piece.text, piece.exact, piece.cut) = (rest, literal(rest), tidy(rest), true);
            !piece.text.is_empty()
        });
        // 「EVAL-01 11 床 66 歲男性」用空格或斜線隔開，也看得出是哪幾項。
        let parts: Vec<&(String, String)> = mine.iter().flat_map(|&n| &all[n].parts).collect();
        let mut pieces: Vec<Piece> = pieces.into_iter().flat_map(|piece| match apart(piece.raw, &parts) {
            Some(found) => found.iter().enumerate().map(|(n, (raw, (text, exact)))| Piece {
                raw,
                text: text.clone(),
                // 用了同義字的那一項，照樣看得出和原文不同。
                exact: if piece.exact.contains(exact.as_str()) { exact.clone() } else { piece.exact.clone() },
                gap: if n == 0 { piece.gap } else { '，' },
                ..piece.clone()
            }).collect(),
            None => vec![piece],
        }).collect();
        let runs = align(&pieces, all, &mine);
        let mut of = vec![None; pieces.len()];
        for &(from, to, n) in &runs {
            of[from..to].fill(Some(n));
        }
        if src.is_some_and(|src| sources[src].vitals.is_some()) {
            // 生命徵象每一項各自對照，只指出改掉的那一項。旁註那一句照樣整句看。
            let vital: BTreeSet<usize> = pieces.iter().zip(&of).filter(|(_, of)| of.is_some()).map(|(p, _)| p.sentence).collect();
            for (n, piece) in pieces.iter_mut().enumerate().filter(|(_, p)| vital.contains(&p.sentence)) {
                piece.sentence = usize::MAX - n;
            }
        }
        Stream { token, src, pieces, of, runs, times }
    }

    /// 這一段和來源那一句一字不差。只有「須」寫成「要」這類同義字時不算。
    fn verbatim(&self, (from, to, n): (usize, usize, usize), all: &[Sentence]) -> bool {
        let own: String = self.pieces[from..to].iter().map(|p| p.exact.as_str()).collect();
        own == all[n].parts.iter().map(|(_, exact)| exact.as_str()).collect::<String>()
    }

    /// 這個子句的前面、同一段裡，寫了紀錄時間。
    fn dated(&self, at: usize) -> bool {
        let piece = &self.pieces[at];
        self.times.iter().any(|(_, block, place)| *block == piece.block && *place <= piece.raw.as_ptr())
    }
}

/// 會管到後面的話：否定、停用、等待、懷疑、假設。後面換成頓號或空格，接下來那句的意思就變了。
fn reaches(text: &str) -> bool {
    const HOLD: [&str; 12] = ["禁", "停", "勿", "避免", "拒", "非", "待", "疑", "暫", "預", "若", "如"];
    DENY.iter().chain(&HOLD).any(|w| text.contains(w))
}

/// 前一句以數字結尾、後一句以數字開頭。「檢查為 10:00、14:05 紀錄」會讀成兩個檢查時間。
fn run_on(before: &str, after: &str) -> bool {
    let case = before.starts_with("DEMO-") || before.starts_with("EVAL-");
    !case && before.ends_with(|c: char| c.is_ascii_digit()) && after.starts_with(|c: char| c.is_ascii_digit())
}

/// 把用空格或斜線隔開的幾個子句分開，各自附上稿件裡的那一段字。
/// 隔開的位置要正好在兩個子句中間，每一段都要是來源的子句。
fn apart<'r, 'a>(raw: &'r str, parts: &[&'a (String, String)]) -> Option<Vec<(&'r str, &'a (String, String))>> {
    let place = |word: &str| word.as_ptr() as usize - raw.as_ptr() as usize;
    let words: Vec<&str> = raw.split([' ', '　', '/', '／', '|']).filter(|word| !word.is_empty()).collect();
    let (mut out, mut at) = (Vec::<(&str, &(String, String))>::new(), 0);
    while at < words.len() {
        let (to, said, part) = (at + 1..=words.len()).rev().find_map(|to| {
            let last = words[to - 1];
            let said = &raw[place(words[at])..place(last) + last.len()];
            // 「次／分」的斜線是單位的一部分。用斜線隔開兩句時，換成空格再比一次。
            let text = [literal(said), literal(&words[at..to].join(" "))];
            parts.iter().find(|(part, _)| text.contains(part)).map(|part| (to, said, *part))
        })?;
        if out.last().is_some_and(|(_, last)| reaches(&last.0) || run_on(&last.0, &part.0)) {
            return None;
        }
        out.push((said, part));
        at = to;
    }
    (out.len() > 1).then_some(out)
}

/// 來源還在等的事有三種：等人回報、等人記下來、等人核對。同一種的幾個說法算同一個動作。
const AWAITED: [&[&str]; 3] = [
    &["回報", "回傳", "傳回", "回覆", "回來", "出來", "出具", "簽發", "判讀", "通知", "確認", "收到", "回", "出"],
    &["紀錄", "記錄", "登錄", "登記", "補登", "補記", "計入", "寫上", "讀取", "量讀", "讀", "量"],
    &["核對"],
];
const PEOPLE: [&str; 18] = [
    "醫師", "主管", "護理長", "專師", "護理師", "家屬", "學姊", "學姐", "學長", "同仁", "組長", "書記", "病人", "本人", "女兒", "兒子", "太太", "先生",
];
const UNITS_ASKED: [&str; 7] = ["放射科", "檢驗科", "內視鏡室", "病理科", "藥局", "藥劑科", "營養室"];

/// 來源還在等的一件事，稿件說已經有了。`same` 是確定說的是同一件，不確定時只提醒。
struct Settled {
    src: usize,
    said: String,
    state: String,
    same: bool,
}

fn pairs(text: &str) -> BTreeSet<String> {
    text.chars().collect::<Vec<_>>().windows(2).map(String::from_iter).collect()
}

/// 只留說的是哪件事。時間、班別、「那」「的」「後來」拿掉。
fn plain_words(text: &str) -> String {
    const FILL: [&str; 33] = [
        "後來", "剛剛", "剛才", "稍早", "現在", "目前", "今天", "今日", "下午", "上午", "晚上", "傍晚", "中午", "小夜班", "大夜班", "下一班", "本班", "白班",
        "來電", "表示", "說", "完成", "完畢", "另有", "另外", "另", "那", "這", "的", "都", "也", "了", "有",
    ];
    let text: String = tidy(text).replace("小便", "尿").replace("尿杯", "杯尿").chars().filter(|c| c.is_alphabetic()).collect();
    FILL.iter().fold(text, |t, w| t.replace(w, "")).trim_matches(['一', '好', '完', '過', '在']).to_owned()
}

/// `part` 的字是不是都出自 `whole`，而且至少有兩個字連在一起。「尿量」不算出自「尿液、量杯」。
fn within(part: &str, whole: &str) -> bool {
    let chars: Vec<char> = part.chars().collect();
    let (mut at, mut long) = (0, chars.len() == 1);
    while at < chars.len() {
        let size = (1..=chars.len() - at).take_while(|n| whole.contains(&chars[at..at + n].iter().collect::<String>())).count();
        if size == 0 {
            return false;
        }
        long |= size > 1;
        at += size;
    }
    long
}

/// 說的是已經做了，不是交代要做。
fn done(text: &str) -> bool {
    !text.contains(['須', '請']) && (text.contains(['已', '剛']) || text.trim_end_matches(['。', ' ']).ends_with('了'))
}

/// 「報告回傳了再通知」「已回傳的話」「已回傳時請通知」說的是以後，不是已經有了。
fn supposed(after: &str) -> bool {
    let after = after.trim_start_matches(['了', '完', '好']);
    ["再", "就", "才", "的話", "時", "後", "之後", "以後"].iter().any(|w| after.starts_with(w)) && !after.contains('已') && !after.ends_with('了')
}

/// 說某件事已經做了：哪一種動作、用哪個詞、前面的主詞、後面的受詞。
/// 「報告已由放射科回傳」「那杯尿登錄了」「剛收到報告」都算。
fn finished(text: &str) -> Option<(usize, &'static str, &str, &str)> {
    if text.ends_with(['嗎', '沒']) || text.ends_with("沒有") {
        return None;
    }
    let verbs = AWAITED.iter().enumerate().flat_map(|(kind, words)| words.iter().map(move |word| (kind, *word)));
    let rows = verbs.flat_map(|(kind, word)| text.match_indices(word).map(move |(at, _)| (at, kind, word)));
    let done = rows.filter_map(|(at, kind, word)| {
        let (pre, post) = (&text[..at], &text[at + word.len()..]);
        if supposed(post) || ["尚", "未", "待", "沒", "是否", "會", "要", "須", "請", "等", "如果", "若", "一旦", "萬一"].iter().any(|w| pre.contains(w)) {
            return None;
        }
        // 「回傳後已給醫師看了」，回傳這件事已經發生。
        let then = post.starts_with("後已");
        let after = if then { "" } else { ["完成", "完畢", "好", "完", "過", "了"].iter().fold(post, |t, w| t.strip_prefix(w).unwrap_or(t)) };
        // 只有一個字的動作，後面不能再接字。「已回病房」不是回報。
        if word.chars().count() == 1 && !after.is_empty() {
            return None;
        }
        let mark = pre.rfind(['已', '剛']);
        let between = mark.map(|m| pre[m..].trim_start_matches(['已', '經', '剛', '才']));
        let linked = between.filter(|b| {
            let agent = b.starts_with(['由', '被', '跟', '向', '和', '與']) && b.chars().count() < 9 && !PEOPLE.iter().any(|w| b.contains(w));
            agent || ["完成", "複查", "複驗", "查看", "全部", "都", "正式", "順利", "並"].iter().fold((*b).to_owned(), |t, w| t.replace(w, "")).is_empty()
        });
        let before = match (mark, linked) {
            (Some(m), Some(_)) => &pre[..m],
            _ if then || post.starts_with('了') || after.len() < post.len() && post.contains('了') => pre,
            _ => return None,
        };
        Some((at, usize::MAX - word.len(), (kind, word, before, after)))
    });
    done.min_by_key(|(at, size, _)| (*at, *size)).map(|(.., row)| row)
}

/// 來源還在等的事：「尚未回報」這幾個字、哪一種動作、用哪個詞、整句說的是什麼。
fn awaited(said: &str) -> Option<(String, usize, &'static str, String)> {
    let (at, wait) = ["尚待", "尚未", "仍待", "還沒", "未", "待"].iter().filter_map(|w| said.find(w).map(|at| (at, *w))).min_by_key(|(at, w)| (*at, usize::MAX - w.len()))?;
    let rest = &said[at + wait.len()..];
    // 「未列待回報檢查結果」是沒有在等。
    if rest.starts_with('列') {
        return None;
    }
    let verbs = AWAITED.iter().enumerate().flat_map(|(kind, words)| words.iter().filter(|w| w.chars().count() > 1).map(move |w| (kind, *w)));
    let (from, _, kind, word) = verbs.filter_map(|(kind, w)| rest.find(w).map(|from| (from, usize::MAX - w.len(), kind, w))).min()?;
    let state = format!("{wait}{}", &rest[..from + word.len()]);
    Some((state, kind, word, plain_words(&format!("{}{rest}", &said[..at]))))
}

/// 「雙側足，背有水腫」會讀成背部水腫。逗號切在部位名稱中間，就不是停頓。
fn splits_word(before: &str, after: &str) -> bool {
    const PLACES: [&str; 34] = [
        "足背", "手背", "腳背", "手腕", "手臂", "前臂", "上臂", "手肘", "手指", "腳踝", "足踝", "足底", "腳趾", "小腿", "大腿", "膝蓋", "胸壁",
        "胸部", "腹部", "背部", "頭部", "頸部", "臀部", "會陰", "陰部", "上腹", "下腹", "腹股", "右上", "右下", "左上", "左下", "雙手", "雙足",
    ];
    let joint: String = before.chars().next_back().into_iter().chain(after.chars().next()).collect();
    PLACES.contains(&joint.as_str())
}

/// 找出稿件裡整句照原文的地方，傳回（起、迄、哪一句）。子句要全部都在、先後相同、連在一起。
fn align(pieces: &[Piece], all: &[Sentence], mine: &[usize]) -> Vec<(usize, usize, usize)> {
    // 長句中間可以多一個逗號，或因為行寬斷成兩行。數字不能切開，「8」換行「2 次／分」會看成 8。
    // 「無紅腫滲液」寫成「無紅腫，滲液」，滲液就不算沒有。
    let joins = |text: &str, next: &Piece| {
        let number = |c: char| c.is_ascii_digit() || matches!(c, '.' | '/' | ':' | '–');
        // 逗號要停在詞和詞之間。「室內空，氣」「左，手背」不是停頓。
        let phrase = text.chars().count() > 1 && next.text.chars().count() > 1 && !text.ends_with(['左', '右']) && !splits_word(text, &next.text);
        let pause = next.gap == '\n' || next.gap == '，' && phrase;
        pause && !next.cut && !reaches(text) && !(text.ends_with(number) && next.text.starts_with(number))
    };
    let run = |from: usize, sentence: &Sentence| {
        let block = pieces.get(from)?.block;
        let piece = |at: usize| pieces.get(at).filter(|p| p.block == block);
        // 「未嘔吐。腹脹」寫成「未嘔吐、腹脹」，「未」就管到後面。
        let mut head = from;
        while head > 0 && pieces[head].gap == '、' {
            head -= 1;
        }
        let glued = matches!(pieces[from].gap, '、' | '，') && from > 0 && run_on(&pieces[from - 1].text, &pieces[from].text);
        // 「沒有發抖、心率 84 次／分」的「沒有」管不到數值。
        if glued || !sentence.vital && pieces[head..from].iter().any(|p| reaches(&p.text)) {
            return None;
        }
        let mut at = from;
        for (k, (part, _)) in sentence.parts.iter().enumerate() {
            let first = piece(at)?;
            // 換標點不算改，但「未訴噁心、嘔吐」的頓號不能換掉，否則嘔吐就成了發生的事。
            if k > 0 && (first.gap == '、') != sentence.listed[k] && sentence.parts[..k].iter().any(|(t, _)| reaches(t)) {
                return None;
            }
            let mut text = first.text.clone();
            at += 1;
            while text != *part {
                let next = piece(at).filter(|next| part.starts_with(&text) && joins(&text, next))?;
                text.push_str(&next.text);
                at += 1;
            }
        }
        Some(at)
    };
    let (mut out, mut at) = (Vec::new(), 0);
    while at < pieces.len() {
        let best = mine.iter().filter_map(|&n| run(at, &all[n]).map(|to| (to, n))).max_by_key(|(to, n)| (*to, usize::MAX - n));
        match best {
            Some((to, n)) => {
                out.push((at, to, n));
                at = to;
            }
            None => at += 1,
        }
    }
    out
}

fn streams<'a>(field: &'a str, sources: &[SourceRecord], all: &[Sentence]) -> Vec<Stream<'a>> {
    let mut pieces = read(field);
    // 一整行照抄別筆來源，或時間是別筆的，自己又沒有寫代碼，不能算在下一行的代碼下。
    let lines: BTreeSet<usize> = pieces.iter().filter(|p| !p.own && !p.token.is_empty()).map(|p| p.line).collect();
    for line in lines {
        let own: Vec<Piece> = pieces.iter().filter(|p| p.line == line && !p.own).cloned().collect();
        let token = own[0].token;
        let bare = Stream::new("", own, sources, all);
        let other = |n: &Option<usize>| n.is_some_and(|n| source_token(&sources[all[n].src]) != token);
        let first = pieces.iter().find(|p| p.line == line && !p.own && p.head).and_then(|p| clock(unbullet(p.raw)));
        let elsewhere = first.is_some_and(|(time, _)| {
            let Some(src) = sources.iter().position(|s| source_token(s) == token) else { return false };
            // 自己補的一行，寫的是發生的時間，不是下面那一筆的紀錄時間寫錯。
            let mine: Vec<usize> = (0..all.len()).filter(|&n| all[n].src == src).collect();
            let known = |text: &str| mine.iter().any(|&n| all[n].parts.iter().any(|(t, _)| t == text));
            let theirs = pieces.iter().filter(|p| p.line == line && !p.own).any(|p| {
                known(&p.text) || clock(unbullet(p.raw)).is_some_and(|(_, rest)| known(&literal(rest)))
            });
            sources[src].time != time && (!theirs || sources.iter().any(|s| s.time == time))
        });
        if elsewhere || bare.of.iter().all(other) {
            pieces.iter_mut().filter(|p| p.line == line && !p.own).for_each(|p| p.token = "");
        }
    }
    let (mut block, mut last) = (0, "");
    let mut rows = BTreeMap::<&str, Vec<Piece>>::new();
    for mut piece in pieces {
        block += usize::from(piece.token != last);
        (piece.block, last) = (block, piece.token);
        rows.entry(piece.token).or_default().push(piece);
    }
    rows.into_iter().map(|(token, pieces)| Stream::new(token, pieces, sources, all)).collect()
}

/// 稿件裡沒有整句照原文的一句。
struct Odd<'a> {
    /// 稿件的整句。
    whole: &'a str,
    /// 對不上的子句。
    left: Vec<Piece<'a>>,
    /// 同一句裡還有照抄的原文。
    near: bool,
    /// 看起來是代碼那筆來源寫的，不是另起一行的旁註。
    claimed: bool,
}

impl<'a> Odd<'a> {
    fn collect(field: &'a str, stream: &Stream<'a>) -> Vec<Self> {
        let place = |piece: &Piece| piece.raw.as_ptr() as usize - field.as_ptr() as usize;
        let mut out = Vec::new();
        let mut from = 0;
        while from < stream.pieces.len() {
            let same = |n: &usize| stream.pieces[*n].sentence == stream.pieces[from].sentence;
            let to = (from..stream.pieces.len()).take_while(same).last().unwrap_or(from) + 1;
            let left: Vec<_> = (from..to).filter(|&n| stream.of[n].is_none()).map(|n| stream.pieces[n].clone()).collect();
            if !left.is_empty() {
                let (first, last) = (&stream.pieces[from], &stream.pieces[to - 1]);
                let copied = |line: usize| (0..stream.pieces.len()).any(|n| stream.of[n].is_some() && stream.pieces[n].line == line);
                out.push(Odd {
                    whole: &field[place(first)..place(last) + last.raw.len()],
                    near: left.len() < to - from,
                    claimed: stream.src.is_some() && left.iter().any(|p| p.own || copied(p.line)),
                    left,
                });
            }
            from = to;
        }
        out
    }

    /// 對不上的那幾個字。用頓號並列時從第一項開始寫，「未訴噁心、嘔吐」不能只寫「嘔吐」。
    fn quote(&self, field: &'a str, stream: &Stream<'a>) -> String {
        let mut out: Vec<String> = Vec::new();
        for piece in &self.left {
            let mut at = stream.pieces.iter().position(|p| std::ptr::eq(p.raw, piece.raw)).unwrap_or_default();
            while at > 0 && stream.pieces[at].gap == '、' && stream.pieces[at - 1].sentence == piece.sentence {
                at -= 1;
            }
            let from = stream.pieces[at].raw.as_ptr() as usize - field.as_ptr() as usize;
            let to = piece.raw.as_ptr() as usize - field.as_ptr() as usize + piece.raw.len();
            let text = &field[from..to];
            match out.last_mut().filter(|last| text.starts_with(last.as_str())) {
                Some(last) => text.clone_into(last),
                None => out.push(text.to_owned()),
            }
        }
        out.join("，")
    }

    fn cues(&self) -> Vec<String> {
        self.left.iter().flat_map(|p| cues(p.raw)).collect()
    }
}

/// 工作站登錄的檢查、用藥與交辦。只能照抄，範本裡有些句子不寫時間。
fn registered(record: &SourceRecord) -> bool {
    record.id.rsplit('-').next().unwrap_or_default().starts_with('S')
}

/// 整句照抄自別筆來源，卻寫在這個代碼下。代碼選錯，或兩行併成一行少了中間的代碼，都會這樣。
struct Astray<'a> {
    odd: Odd<'a>,
    /// 每個子句在稿件的位置，用來和其他檢查對照。
    at: Vec<*const u8>,
    /// 出自第幾筆來源，和那幾句。
    src: usize,
    of: Vec<usize>,
    /// 句首自己寫的紀錄時間。
    time: Option<String>,
}

/// 兩段話相連兩字相同的比例。四分之一以上當成同一句換了說法。
fn likeness(a: &str, b: &str) -> usize {
    let pairs = |t: &str| {
        let t: Vec<char> = t.chars().collect();
        t.windows(2).map(String::from_iter).collect::<Vec<_>>()
    };
    let (a, b) = (pairs(a), pairs(b));
    let same = a.iter().filter(|p| b.contains(p)).count();
    let score = 100 * same / a.len().min(b.len()).max(1);
    if score < 25 { 0 } else { score }
}

/// 稿件的一句和來源的一句有多像。有子句完全相同的優先。
fn score(odd: &Odd, sentence: &Sentence) -> usize {
    let same = odd.left.iter().filter(|p| sentence.parts.iter().any(|(t, _)| *t == p.text)).count();
    if same > 0 {
        return 1000 * same;
    }
    let join = |texts: Vec<&str>| texts.concat();
    likeness(
        &join(odd.left.iter().map(|p| p.text.as_str()).collect()),
        &join(sentence.parts.iter().map(|(t, _)| t.as_str()).collect()),
    )
}

/// 把少掉的來源句和改過的稿件句配在一起。一句拆成兩句、兩句併成一句都歸成一組。
fn pair(odds: &[Odd], missing: &[usize], all: &[Sentence]) -> Vec<(Vec<usize>, Vec<usize>)> {
    let mut group: Vec<usize> = (0..missing.len() + odds.len()).collect();
    let mut link = |m: usize, o: usize| {
        let (from, to) = (group[missing.len() + o], group[m]);
        group.iter_mut().filter(|g| **g == from).for_each(|g| *g = to);
    };
    let near = |m: usize, o: usize| score(&odds[o], &all[missing[m]]);
    let mut taken = vec![false; missing.len()];
    for o in 0..odds.len() {
        if let Some(m) = (0..missing.len()).max_by_key(|&m| (near(m, o), usize::MAX - m)).filter(|&m| near(m, o) > 0) {
            link(m, o);
            taken[m] = true;
        }
    }
    for m in (0..missing.len()).filter(|&m| !taken[m]) {
        if let Some(o) = (0..odds.len()).max_by_key(|&o| (near(m, o), usize::MAX - o)).filter(|&o| near(m, o) > 0) {
            link(m, o);
        }
    }
    let mut out = BTreeMap::<usize, (Vec<usize>, Vec<usize>)>::new();
    for (n, g) in group.into_iter().enumerate() {
        let row = out.entry(g).or_default();
        if n < missing.len() { row.0.push(missing[n]) } else { row.1.push(n - missing.len()) }
    }
    out.into_values().collect()
}

/// 稿件和來源的全部差別。
#[derive(Default)]
pub(super) struct Review {
    /// 寫理由也不能發布的。
    pub blocked: Vec<String>,
    /// 每個 F 事實現在寫成什麼，順序和 `covered` 相同。
    pub facts: Vec<String>,
    /// W 和來源不同、N 來源沒有的句子、Q 待確認的事。
    pub items: Vec<String>,
}

struct Fields<'a> {
    cs: &'a CaseState,
    all: Vec<Sentence>,
    covered: &'a [&'a crate::RequiredFact],
    denied: Vec<(String, String)>,
    out: Review,
    changed: Vec<String>,
    added: Vec<String>,
}

impl Fields<'_> {
    fn source(&self, n: usize) -> &SourceRecord {
        &self.cs.sources[self.all[n].src]
    }

    /// 來源還在等的事，`left[at]` 這個子句說已經有了。
    fn waiting(&self, left: &[Piece], at: usize) -> Option<Settled> {
        let (kind, verb, before, after) = finished(&left[at].text)?;
        // 告訴了誰、交給了誰，不是等的那件事有了結果。
        let units: Vec<&str> = UNITS_ASKED.into_iter().filter(|unit| self.all.iter().any(|s| s.raw.contains(unit))).collect();
        let tells = !["收到", "確認"].contains(&verb);
        if PEOPLE.iter().any(|w| after.contains(w)) || tells && UNITS_ASKED.iter().any(|unit| after.starts_with(unit)) {
            return None;
        }
        let after = plain_words(after);
        // 「那杯尿，已登錄」的主詞在前一個子句。
        let mut topic = plain_words(before);
        if topic.is_empty() && at > 0 {
            topic = plain_words(&left[at - 1].text);
        }
        let asked = units.iter().fold(topic.clone(), |t, unit| t.replace(unit, ""));
        // 「上午的尿」「本班敷料」和來源在等的那一次不是同一件。
        const WHEN: [&str; 16] = [
            "昨天", "昨日", "昨晚", "凌晨", "早上", "上午", "中午", "本班", "白班", "大夜班", "小夜班", "上一班", "前一班", "第一次", "首次", "初次",
        ];
        let when: Vec<&str> = WHEN.into_iter().filter(|w| left[..=at].iter().any(|p| p.text.contains(w))).collect();
        let clauses = || self.all.iter().flat_map(|s| s.raw.split(STOPS).map(|said| (s.src, said.trim())));
        // 來源自己也寫了「已登錄」同一件事，就不是相反。
        let known = clauses().filter_map(|(_, said)| finished(said)).any(|(k, _, b, a)| k == kind && within(&asked, &plain_words(&format!("{b}{a}"))));
        if known {
            return None;
        }
        let found = clauses().filter_map(|(src, said)| {
            let (state, k, word, whole) = awaited(said)?;
            if k != kind {
                return None;
            }
            // 報告、數值、結果指的都是等的那一份。
            let thing = ["正式", "報告", "結果", "數值", "數據", "檢驗", "檢查", "判讀", "複查", "複驗", "追蹤"];
            let named = if kind == 0 { thing.iter().fold(asked.clone(), |t, w| t.replace(w, "")) } else { asked.clone() };
            // 「複查胸片已簽發」：胸片寫在同一筆的前一句。
            let record = plain_words(&self.cs.sources[src].text);
            let about = !asked.is_empty() && (named.is_empty() || within(&named, &whole) || word == verb && within(&named, &record));
            // 「敷料已登錄」沒有說是複查那一次。
            let again = kind == 1 && whole.contains("複查") && !topic.contains("複查") && !after.contains("複查");
            let clear = !again && when.iter().all(|w| said.contains(w));
            let same = clear && (about || !after.is_empty() && asked.is_empty() && within(&after, &whole));
            // 只說「內視鏡室已回覆」「後來已登錄」，沒有說是哪件事，提醒就好。
            let vague = asked.is_empty() && after.is_empty() && (word == verb || !["確認", "通知", "收到"].contains(&verb));
            let shared = pairs(&format!("{topic}{after}")).iter().filter(|pair| whole.contains(pair.as_str())).count() + usize::from(vague || about);
            // 好幾筆都在等時，引用詞相同、字最像的那一筆。
            let rank = (same, word == verb, shared, usize::MAX - src);
            (same || shared > 0).then(|| (rank, Settled { src, said: said.to_owned(), state, same }))
        });
        found.max_by_key(|(rank, _)| *rank).map(|(_, s)| s)
    }

    /// 來源說沒有的事，稿件寫成有。
    /// `added` 是自己補的一句，沒有原文可以改回，可能是紀錄之後才發生的事。
    fn opposite(&self, field: &str, stream: &Stream, odd: &Odd, added: bool) -> Option<String> {
        odd.left.iter().enumerate().find_map(|(at, piece)| {
            let one = Odd { whole: odd.whole, left: vec![piece.clone()], near: false, claimed: false };
            let chain = literal(&one.quote(field, stream));
            let supposed = HYPOTHETICAL.iter().any(|w| chain.contains(w));
            // 「嘔吐袋」是備品，「腹痛時按鈴」是約定，都不是說事情發生了。
            let thing = |key: &str| chain.split(key).skip(1).all(|after| after.starts_with(['袋', '盆', '桶', '時', '藥']));
            let hit = |(key, _): &&(String, String)| piece.text.contains(key.as_str()) && !negated(&chain, key) && !thing(key);
            let settled = || self.waiting(&odd.left, at).filter(|s| s.same).map(|s| s.said);
            let (said, other) = match self.denied.iter().find(hit).filter(|_| !supposed) {
                Some((_, said)) => (said.clone(), ""),
                None => (settled()?, "說的是另一件事時，請寫清楚是哪一件。"),
            };
            let next = if added {
                "寫理由也不能發布。寫錯的請刪除。紀錄之後才發生的，請另起一行以「待確認」開頭寫，經過和時間寫在「覆核與修改說明」，並當面告訴接班者"
            } else {
                "請改回原文，寫理由也不能發布"
            };
            Some(format!("「{}」和來源「{said}」意思相反。{next}。{other}", piece.raw))
        })
    }

    /// 這幾個子句合起來，是不是照抄同一筆別的來源、而且句子完整。傳回是哪一筆、哪幾句。
    /// `raw` 是第一個子句連同句首時間的字，`time` 是其中的時間。「14:05 紀錄的 09:00 為舊排程」的時間是句子的一部分，兩種讀法都試。
    fn copied(&self, pieces: &[Piece], own: usize, raw: &str, exact: bool) -> Option<(usize, Vec<usize>, bool)> {
        let read = |raw: &str, time: Option<&str>| {
            let mut pieces = pieces.to_vec();
            (pieces[0].text, pieces[0].exact) = (literal(raw), tidy(raw));
            self.whole(&pieces, own, time, exact)
        };
        let split = clock(raw).filter(|(_, rest)| !rest.is_empty()).and_then(|(time, rest)| read(rest, Some(&time)));
        read(raw, None).map(|(k, of)| (k, of, true)).or_else(|| split.map(|(k, of)| (k, of, false)))
    }

    fn whole(&self, pieces: &[Piece], own: usize, time: Option<&str>, exact: bool) -> Option<(usize, Vec<usize>)> {
        if pieces.iter().map(|p| p.text.chars().count()).sum::<usize>() < 3 {
            return None;
        }
        let whole = |k: usize| {
            let mine: Vec<usize> = (0..self.all.len()).filter(|&n| self.all[n].src == k).collect();
            let runs = align(pieces, &self.all, &mine);
            let same = runs.iter().all(|&(from, to, n)| {
                let own: String = pieces[from..to].iter().map(|p| p.exact.as_str()).collect();
                own == self.all[n].parts.iter().map(|(_, exact)| exact.as_str()).collect::<String>()
            });
            let full = runs.iter().map(|(from, to, _)| to - from).sum::<usize>() == pieces.len();
            // 一字不差的優先，其次是寫的時間相同的。
            let rank = (same, time == Some(self.cs.sources[k].time.as_ref()), usize::MAX - k);
            (full && (same || !exact)).then(|| (rank, k, runs.into_iter().map(|run| run.2).collect::<Vec<_>>()))
        };
        let best = (0..self.cs.sources.len()).filter(|&k| k != own).filter_map(whole).max_by_key(|(rank, ..)| *rank);
        best.map(|(_, k, of)| (k, of))
    }

    /// 找出這個代碼下，整句照抄別筆來源的話。
    fn astray<'a>(&self, field: &'a str, got: &Stream<'a>) -> Vec<Astray<'a>> {
        let (mut out, mut from) = (Vec::new(), 0);
        let Some(src) = got.src else { return out };
        let place = |piece: &Piece| piece.raw.as_ptr() as usize - field.as_ptr() as usize;
        let differs = |n: usize| {
            let run = got.runs.iter().find(|(from, to, _)| (*from..*to).contains(&n));
            run.is_none_or(|run| !got.verbatim(*run, &self.all))
        };
        while from < got.pieces.len() {
            let same = |n: &usize| got.pieces[*n].sentence == got.pieces[from].sentence;
            let to = (from..got.pieces.len()).take_while(same).last().unwrap_or(from) + 1;
            let whole = &got.pieces[from..to];
            let left: Vec<Piece> = (from..to).filter(|&n| got.of[n].is_none()).map(|n| got.pieces[n].clone()).collect();
            // 句首的時間讀進來時已經拿掉，這裡連時間一起看。
            let full = |first: &Piece<'a>| {
                let end = place(first) + first.raw.len();
                let near = got.times.iter().map(|(.., at)| *at as usize - field.as_ptr() as usize).filter(|at| *at <= place(first)).max();
                let near = near.filter(|at| !got.pieces.iter().any(|p| (*at..place(first)).contains(&place(p))));
                &field[near.unwrap_or(place(first))..end]
            };
            let hit = if (from..to).any(differs) {
                // 前面有「未」這類會管到後面的話時，不能把後半句單獨看成照抄。
                let clear = left.len() == whole.len() || !whole.iter().any(|p| reaches(&p.text));
                // 這一筆自己就有一模一樣的字，只是沒有抄完整句，不能說成別筆的紀錄。
                let here = |p: &Piece| self.all.iter().any(|s| s.src == src && s.parts.iter().any(|(_, exact)| *exact == p.exact));
                let clear = clear && !left.iter().all(here);
                self.copied(whole, src, full(&whole[0]), true).map(|hit| (whole.to_vec(), hit)).or_else(|| {
                    let raw = full(left.first()?);
                    self.copied(&left, src, raw, false).filter(|_| clear).map(|hit| (left, hit))
                })
            } else {
                None
            };
            if let Some((pieces, (k, of, inside))) = hit {
                let line = |line: usize| (0..got.pieces.len()).any(|n| got.of[n].is_some() && got.pieces[n].line == line);
                let (first, last) = (&pieces[0], &pieces[pieces.len() - 1]);
                let raw = full(first);
                let raw = if inside { raw } else { clock(raw).map_or(raw, |(_, rest)| rest) };
                let start = raw.as_ptr() as usize - field.as_ptr() as usize;
                let odd = Odd {
                    whole: &field[start..place(last) + last.raw.len()],
                    near: false,
                    claimed: pieces.iter().any(|p| p.own || line(p.line)),
                    left: pieces.clone(),
                };
                if self.opposite(field, got, &odd, true).is_none() {
                    let time = clock(full(first)).filter(|_| !inside).map(|(time, _)| time);
                    out.push(Astray { at: pieces.iter().map(|p| p.raw.as_ptr()).collect(), odd, src: k, of, time });
                }
            }
            from = to;
        }
        out
    }

    /// 稿件自己寫的數值、部位或狀態。句首的紀錄時間不算。
    fn word(&self, odd: &Odd, timed: bool) -> Option<String> {
        // 自己這一床的床號和年齡。
        let own: Vec<String> = self.all.iter().flat_map(|s| &s.parts).filter(|(t, _)| names_bed(t)).flat_map(|(t, _)| cues(t)).filter(|cue| names_bed(cue)).collect();
        let body = |raw: &'_ str| clock(unbullet(raw)).filter(|_| timed).map_or(raw.to_owned(), |(_, rest)| rest.to_owned());
        odd.left.iter().find_map(|p| claim(&body(p.raw), odd.whole, &own))
    }

    /// 來源沒有、不能自己寫的字，全部列出來。否定要連同整個子句，「無紅腫」只說「無」，刪掉就相反了。
    fn words(&self, odd: &Odd) -> Vec<String> {
        let own: Vec<String> = self.all.iter().flat_map(|s| &s.parts).filter(|(t, _)| names_bed(t)).flat_map(|(t, _)| cues(t)).filter(|cue| names_bed(cue)).collect();
        let mut out = Vec::new();
        for piece in &odd.left {
            let mut rest = piece.raw.to_owned();
            while let Some(word) = claim(&rest, odd.whole, &own) {
                let denied = DENY.iter().any(|d| word.contains(d)) || word.starts_with(|c: char| c.is_ascii_alphabetic());
                let said = as_written(&word, &rest).filter(|_| !denied).and_then(|word| spot(&rest, &word)).map(str::to_owned);
                let Some(said) = said else {
                    out.push(piece.raw.to_owned());
                    break;
                };
                rest = rest.replacen(&said, "，", 1);
                out.push(said);
            }
        }
        let mut seen = BTreeSet::new();
        out.retain(|word| seen.insert(word.clone()));
        out
    }

    /// 說清楚該附哪個代碼、句首該寫幾點。照著做就會對，不會換一種說法再擋一次。
    /// `alone` 是這一段只有這一筆的話，改代碼就好。`now` 是現在寫的時間。
    fn place(&self, k: usize, alone: bool, now: Option<&str>, timed: bool, many: bool) -> String {
        let record = &self.cs.sources[k];
        let (code, time) = (source_token(record), &record.time);
        let these = if many { "這幾句" } else { "這句" };
        match (alone, now) {
            (true, Some(now)) if *now == **time => format!("請把代碼改成 {code}，時間不用改"),
            (true, Some(_)) => format!("請把代碼改成 {code}，時間改成「{time}」"),
            (true, None) if timed => format!("請把代碼改成 {code}，句首寫「{time}」"),
            (true, None) => format!("請把代碼改成 {code}"),
            (false, _) if timed || now.is_some() => format!("請讓{these}自成一行，句首寫「{time}」，句尾附 {code}"),
            (false, _) => format!("請讓{these}自成一行，句尾附 {code}"),
        }
    }

    /// 子句抄自別筆來源時，寫出是哪一筆、什麼時候的紀錄。第二個值是不是每一個子句都這樣。
    fn origin(&self, src: Option<usize>, odd: &Odd) -> (String, bool) {
        let named = |raws: &str, src: usize| {
            let record = &self.cs.sources[src];
            format!("「{raws}」是 {} {} 的紀錄", record.time, source_token(record))
        };
        let mut rows = BTreeMap::<usize, Vec<&str>>::new();
        let mut every = true;
        for piece in &odd.left {
            let has = |n: &&Sentence| n.parts.iter().any(|(t, _)| *t == piece.text);
            let here = self.all.iter().filter(|n| Some(n.src) == src).any(|n| has(&n));
            let long = piece.text.chars().count() > 2 || names_bed(&piece.text);
            let verbatim = |n: &&Sentence| n.parts.iter().any(|(_, e)| *e == piece.exact);
            match self.all.iter().find(verbatim).or_else(|| self.all.iter().find(has)).filter(|_| !here && long) {
                Some(found) => rows.entry(found.src).or_default().push(piece.raw),
                None => every = false,
            }
        }
        let rows = rows.into_iter().map(|(src, raws)| named(&raws.join("」「"), src));
        (rows.collect::<Vec<_>>().join("，"), every)
    }

    /// 沒有寫代碼的一句，看起來出自哪一筆。寫了時間就只找那個時間的紀錄。
    fn likely(&self, stream: &Stream, odd: &Odd) -> Option<&SourceRecord> {
        let time = clock(unbullet(odd.whole));
        // 整行只有一個時間，不能說出自剛好是那個時間的紀錄。
        if time.as_ref().is_some_and(|(_, rest)| rest.is_empty()) {
            return None;
        }
        let time = time.map(|(time, _)| time);
        let near = |s: &&Sentence| time.as_ref().is_none_or(|time| self.cs.sources[s.src].time == *time);
        let own = literal(odd.whole);
        let close = |s: &Sentence| likeness(&own, &literal(&s.raw));
        let enough = if time.is_some() { 50 } else { 80 };
        let best = self.all.iter().filter(near).max_by_key(|s| close(s)).filter(|s| close(s) >= enough);
        best.filter(|s| stream.src.is_none() && !(s.raw.contains('須') && done(odd.whole))).map(|s| &self.cs.sources[s.src])
    }

    /// 稿件說做完了的事，來源寫的是交辦下去、還沒做的哪一筆。
    fn ordered(&self, odd: &Odd) -> Option<&SourceRecord> {
        let close = |s: &&Sentence| likeness(&literal(odd.whole), &literal(&s.raw));
        let best = self.all.iter().filter(|s| s.raw.contains('須')).max_by_key(close).filter(|s| close(s) >= 60);
        best.filter(|_| done(odd.whole)).map(|s| &self.cs.sources[s.src])
    }

    /// 來源已經記載的過敏，和它是哪一筆。
    fn allergy(&self) -> Option<(&SourceRecord, &str)> {
        let row = self.all.iter().find(|s| s.raw.contains("過敏欄記載"))?;
        Some((&self.cs.sources[row.src], &row.raw))
    }

    /// 這一組改動碰到哪些必要事實。每一個改掉的子句都屬於某個事實時，用 F 代號列就夠了。
    fn cover(&mut self, missing: &[usize], left: &[&str], now: &str) -> bool {
        let lit: Vec<String> = self.covered.iter().map(|f| literal(&f.fact)).collect();
        let whole = |n: &usize| self.all[*n].parts.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>().join("，");
        let hit: Vec<usize> = (0..lit.len())
            .filter(|&k| missing.iter().any(|n| self.source(*n).id == self.covered[k].source_id && whole(n).contains(&lit[k])))
            .collect();
        for &k in &hit {
            let shown = &mut self.out.facts[k];
            if !shown.contains(now) {
                shown.push_str(if shown.is_empty() { "" } else { "，" });
                shown.push_str(now);
            }
        }
        let gone = missing.iter().flat_map(|&n| &self.all[n].parts).filter(|(t, _)| !left.contains(&t.as_str()));
        !hit.is_empty() && gone.into_iter().all(|(t, _)| hit.iter().any(|&k| lit[k].contains(t.as_str()) || t.contains(lit[k].as_str())))
    }

    /// 放錯代碼的話，同一段、同一筆來源的併成一則：是哪一筆的、寫在哪裡、該怎麼改。
    fn refile(&mut self, label: &str, got: &Stream, filed: &[Astray], strict: bool, timed: &BTreeSet<usize>) {
        // 每寫一次代碼算一段。連續兩行代碼相同時，也要分開看。
        let mut groups = BTreeMap::<(*const u8, usize), Vec<&Astray>>::new();
        for row in filed {
            groups.entry((row.odd.left[0].token.as_ptr(), row.src)).or_default().push(row);
        }
        for ((code, k), rows) in groups {
            let here = |p: &&Piece| p.token.as_ptr() == code;
            let alone = got.pieces.iter().filter(here).all(|p| rows.iter().any(|row| row.at.contains(&p.raw.as_ptr())));
            let record = &self.cs.sources[k];
            // 每一句前面的時間都要看。有一句寫錯，就說要改。
            let times = || rows.iter().filter_map(|row| row.time.as_deref());
            let now = times().find(|time| *time != &*record.time).or_else(|| times().next());
            let needs = !registered(record) || rows.iter().flat_map(|row| &row.of).any(|n| timed.contains(n));
            // 寫的時間和這個代碼的紀錄時間不同，讀的人會看錯時間，一樣要擋下。
            let off = times().any(|time| *time != *record.time || got.src.is_some_and(|src| *self.cs.sources[src].time != *time));
            // 有數值、部位或狀態的句子，和只能照抄的來源，代碼一定要對。
            let valued = |text: &str| hard(&[text]) != Default::default();
            let hard = off || registered(record) || record.vitals.is_some() || rows.iter().any(|row| {
                valued(row.odd.whole) || strict && row.odd.claimed || self.word(&row.odd, true).is_some() || label == "I" && row.odd.left.iter().any(|p| names_bed(&p.text))
            });
            let quote = rows.iter().map(|row| row.odd.whole).collect::<Vec<_>>().join("」「");
            let told = format!("「{quote}」是 {} {} 的紀錄，寫在 {} 的代碼下。{}", record.time, source_token(record), got.token, self.place(k, alone, now, needs, rows.len() > 1));
            let of: Vec<usize> = rows.iter().flat_map(|row| row.of.iter().copied()).collect();
            self.cover(&of, &[], &format!("這句寫在 {} 的代碼下", got.token));
            if hard { self.out.blocked.push(format!("{label} 欄{told}。")) } else { self.added.push(format!("{label} 欄　{told}，或寫明依據")) }
        }
    }

    /// 沒有寫代碼，或代碼那筆來源沒有的一句。
    fn stray(&mut self, label: &str, field: &str, stream: &Stream, odd: &Odd) {
        let quote = odd.quote(field, stream);
        let whole = if odd.near && quote != odd.whole { format!("，整句是「{}」", odd.whole) } else { String::new() };
        let (origin, every) = self.origin(stream.src, odd);
        let place = if odd.claimed { format!("寫在 {} 的代碼下", stream.token) } else { "這裡沒有寫代碼".into() };
        let beds: Vec<String> = self.all.iter().flat_map(|s| &s.parts).filter(|(t, _)| names_bed(t)).flat_map(|(t, _)| cues(t)).collect();
        let another = |p: &Piece| names_bed(&p.text) && cues(&p.text).iter().any(|cue| names_bed(cue) && !beds.contains(cue));
        let likely = self.likely(stream, odd);
        // 時間和那一筆相同，句首的時間就不算自己寫的數值。
        let word = self.word(odd, likely.is_some());
        // 稿件寫的數值或狀態，那一筆也要有，才能說是出自那裡。
        let likely = likely.filter(|record| word.as_ref().is_none_or(|word| tidy(&record.text).contains(word)));
        let likely = likely.map(|record| format!("看起來出自 {} {}", record.time, source_token(record)));
        // 整個子句照抄，只是沒有抄完整句。來源有寫，不能說沒有記載。
        let half: Vec<&Sentence> = odd.left.iter().filter_map(|p| {
            self.all.iter().find(|s| Some(s.src) == stream.src && s.parts.iter().any(|(t, _)| *t == p.text))
        }).collect();
        if let Some(told) = self.opposite(field, stream, odd, true) {
            self.out.blocked.push(format!("{label} 欄{told}"));
        } else if !half.is_empty() && half.len() == odd.left.len() {
            let told = half[0].raw.clone();
            self.changed.push(format!("{label} 欄　{} 只抄了一句的一部分。來源「{told}」，稿件「{quote}」", stream.token));
        } else if every && (word.is_some() || odd.left.iter().any(|p| label == "I" && names_bed(&p.text))) {
            // 整句照抄的由 `astray` 先說，這裡只剩沒有抄完整句的。
            self.out.blocked.push(format!("{label} 欄{origin}，{place}，而且沒有抄完整句。請照那一筆的原文寫完整，附上代碼和紀錄時間，或刪除這句。"));
        } else if label == "I" && odd.left.iter().any(another) {
            self.out.blocked.push(format!("I 欄「{quote}」寫到另一個床號或年齡。寫錯或不是這位病人的請刪除。要交代的，拿掉床號和年齡，細節寫在「覆核與修改說明」。"));
        } else if let Some((record, raw)) = self.allergy().filter(|_| word.as_ref().is_some_and(|w| w == "過敏" || w.to_ascii_lowercase().starts_with("allerg"))) {
            self.out.blocked.push(format!(
                "{label} 欄「{}」寫到過敏。過敏只能照 {} {} 的原文寫「{raw}」並附代碼，已經寫了就刪除這一句。",
                odd.whole, record.time, source_token(record)
            ));
        } else if let (Some(_), Some(likely)) = (&word, &likely) {
            self.out.blocked.push(format!("{label} 欄「{}」沒有寫來源代碼，{likely}。請補上代碼，再照原文核對。", odd.whole));
        } else if word.is_some() {
            let words = self.words(odd);
            let said = if odd.near { quote.as_str() } else { odd.whole };
            let words = if words.iter().any(|w| w == said) {
                let denied = word.as_deref().and_then(|word| DENY.iter().find(|d| word.contains(**d)));
                denied.map_or_else(|| "有數值、部位或狀態，".into(), |word| format!("有否定「{word}」，"))
            } else {
                format!("裡的「{}」", words.join("」「"))
            };
            if odd.near {
                // 前面是照抄的來源。叫人整句刪，會連正確的紀錄一起刪掉。
                self.out.blocked.push(format!(
                    "{label} 欄「{said}」{words}沒有對應到原始紀錄，不能寫進稿件。請只刪掉這一段，同一句裡來源的原文要留著。要交代的細節寫在「覆核與修改說明」，要請接班者查的，另起一行以「待確認」開頭寫缺什麼。"
                ));
                return;
            }
            self.out.blocked.push(format!(
                "{label} 欄「{}」{words}沒有對應到原始紀錄，不能寫進稿件。請整句刪除，或換成不帶這些的說法，細節寫在「覆核與修改說明」。只刪掉幾個字，意思會變。要請接班者查的，另起一行以「待確認」開頭寫缺什麼。",
                odd.whole
            ));
        } else {
            // 一字不差的先說是哪一筆，其次是看起來像的。
            let what = match (likely, origin.is_empty(), every) {
                (_, false, true) => format!("{origin}，{place}{whole}"),
                (Some(likely), ..) => format!("「{quote}」沒有寫來源代碼，{likely}"),
                (_, true, _) => format!("來源沒有記載「{quote}」{whole}"),
                _ => format!("來源沒有記載「{quote}」{whole}。其中{origin}"),
            };
            let near = (0..odd.left.len()).find_map(|at| self.waiting(&odd.left, at)).map_or_else(String::new, |s| {
                let record = &self.cs.sources[s.src];
                format!("。{} {} 寫的是{}，請看清楚是不是同一件事", record.time, source_token(record), s.state)
            });
            let near = self.ordered(odd).filter(|_| near.is_empty()).map_or(near, |record| {
                format!("。{} {} 寫的是交辦，還沒有做，請看清楚是不是同一件事", record.time, source_token(record))
            });
            self.added.push(format!("{label} 欄　{what}{near}。請刪除，或寫明依據"));
        }
    }
}

const ASK_BACK: &str = "請改回原文，寫理由也不能發布。";

/// 只在已經擋下的句子裡說明多寫或漏寫的 0。逐字比對，避免浮點數把很小的差距捨去。
fn decimal_warning(source: &str, draft: &str) -> Option<String> {
    let (source, draft) = (tidy(source), tidy(draft));
    let mut rest = source.as_str();
    while let Some(start) = rest.find(|c: char| c.is_ascii_digit()) {
        let tail = &rest[start..];
        let before = &source[..source.len() - tail.len()];
        let end = tail.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(tail.len());
        let value = &tail[..end];
        rest = &tail[end..];
        // 日期、時間、血壓和範圍不能拆成兩個量測值。
        let joined = |c: char| ".:/–-年月日時點".contains(c);
        if before.ends_with(joined) || rest.starts_with(joined) || value.matches('.').count() > 1 || value.ends_with('.') {
            continue;
        }
        let Some(written) = draft.strip_prefix(before).and_then(|s| s.strip_suffix(rest)) else { continue };
        let missing = value.starts_with("0.") && written.starts_with('.');
        let base = if missing { &value[1..] } else { value };
        let Some(extra) = written.strip_prefix(base) else { continue };
        let zeros = if value.contains('.') { extra } else { extra.strip_prefix('.')? };
        if !zeros.bytes().all(|b| b == b'0') || !missing && zeros.is_empty() {
            continue;
        }
        let why = match (missing, zeros.is_empty()) {
            (false, _) => "小數結尾多了 0",
            (true, true) => "小數點前少了 0",
            (true, false) => "小數點前少了 0，結尾也多了 0",
        };
        let example = if missing { "把 .5 看成 5" } else { "把 1.0 看成 10" };
        return Some(format!("稿件的 {written} 和來源的 {value} 數值相同，但{why}。漏看小數點可能誤讀成原來的 10 倍，例如{example}。請照來源寫成 {value}，才能發布。"));
    }
    None
}

/// 逐句對照。每一處和來源不同的地方，不是擋下，就是列成代號，沒有例外。
pub(super) fn review(id: CaseId, cs: &CaseState, parts: &[String; 5], covered: &[&crate::RequiredFact]) -> Option<Review> {
    let reference = baseline(id, cs)?;
    let all = sentences(&cs.sources);
    let fields: Vec<String> = parts.iter().map(|part| known(part)).collect();
    let read_all: Vec<Vec<Stream>> = fields.iter().map(|field| streams(field, &cs.sources, &all)).collect();
    let copies = |cited: bool| -> BTreeSet<usize> {
        read_all.iter().flatten().filter(|s| s.src.is_some() == cited).flat_map(|s| s.of.iter().flatten().copied()).collect()
    };
    // 整句還在，換到別欄也算。沒有寫代碼的另外提醒。
    let (kept, loose) = (copies(true), copies(false));
    // 沒有寫代碼的那一句現在在哪一欄，前面有沒有寫時間。
    let bare_at = |n: usize, prefer: usize| {
        let rows = read_all.iter().enumerate().flat_map(|(i, streams)| streams.iter().map(move |s| (i, s)));
        let mut hits: Vec<(usize, bool)> = rows.filter(|(_, s)| s.src.is_none()).flat_map(|(i, s)| {
            s.runs.iter().filter(move |run| run.2 == n).map(move |run| (i, s.dated(run.0)))
        }).collect();
        hits.sort_by_key(|(i, _)| *i != prefer);
        hits.first().copied().unwrap_or((prefer, true))
    };
    let mut to = Fields {
        cs,
        denied: denied(&all),
        all,
        covered,
        out: Review { facts: vec![String::new(); covered.len()], ..Review::default() },
        changed: Vec::new(),
        added: Vec::new(),
    };
    // 舊版的稿用（合成案例）代替床號、年齡與性別。只有本來就這樣起草或發布過的稿照舊比對。
    let mark = format!("{}（合成案例）", id.as_str());
    let coded = |text: &str| isbar::parse(text).is_some_and(|parts| parts[0].contains(&mark));
    let old = cs.initial_generated_draft.as_ref().map_or(!cs.manual, |first| coded(&first.text)) || cs.versions.iter().any(|v| coded(&v.text));
    let raw_identity = Workflow::compile_draft(Workflow::fixtures().fixture(id), &cs.sources).ok().and_then(|d| isbar::parse(&d));
    let expected_all: BTreeSet<usize> =
        reference[1..].iter().flat_map(|part| streams(part, &cs.sources, &to.all)).flat_map(|s| s.of).flatten().collect();
    let all_raw: Vec<String> = to.all.iter().map(|s| s.raw.clone()).collect();
    // 範本裡同一行前面寫了時間的句子。自成一行、沒寫時間的，搬到哪裡都不必補。
    let timed: BTreeSet<usize> = reference[1..].iter().flat_map(|part| {
        let place = |at: *const u8| at as usize - part.as_ptr() as usize;
        let all = &to.all;
        streams(part, &cs.sources, all).into_iter().flat_map(move |s| {
            let dated = |from: usize| {
                let here = place(s.pieces[from].raw.as_ptr());
                s.times.iter().any(|(.., at)| place(*at) <= here && !part[place(*at)..here].contains('\n'))
            };
            s.runs.iter().filter(|(from, ..)| dated(*from)).map(|(.., n)| *n).collect::<Vec<_>>()
        })
    }).collect();
    // 起草後 I 欄會換成床號、年齡與性別，拿床邊紀錄原文比對。
    let identity = raw_identity.as_ref().filter(|_| !(old && fields[0].contains(&mark))).map_or(&reference[0], |raw| &raw[0]);
    let wants: Vec<Vec<Stream>> = (0..5).map(|i| streams(if i == 0 { identity } else { &reference[i] }, &cs.sources, &to.all)).collect();
    // 整句照抄、只是代碼不對的話。識別資料另外看。
    let mut misfiled: Vec<BTreeMap<&str, Vec<Astray>>> = read_all.iter().enumerate().map(|(i, streams)| {
        let named = |s: &&Stream| !(i == 0 && wants[0].iter().any(|want| want.token == s.token));
        streams.iter().filter(named).map(|s| (s.token, to.astray(&fields[i], s))).collect()
    }).collect();
    let astray: Vec<BTreeSet<usize>> =
        misfiled.iter().map(|rows| rows.values().flatten().flat_map(|row| row.of.iter().copied()).collect()).collect();
    let need_time = |n: usize, record: &SourceRecord| !registered(record) || timed.contains(&n);
    for (i, spec) in isbar::SECTIONS.iter().enumerate() {
        let (label, field) = (spec.code, &fields[i]);
        let want = &wants[i];
        for token in hollow(field) {
            to.changed.push(format!("{label} 欄　{token} 前面沒有屬於它的句子，讀的人會以為上一句也出自這一筆"));
        }
        let mut tokens: BTreeSet<&str> = want.iter().map(|s| s.token).collect();
        tokens.extend(read_all[i].iter().map(|s| s.token));
        for token in tokens.into_iter().filter(|t| !t.is_empty()) {
            let expected = want.iter().find(|s| s.token == token);
            let empty = Stream { token, src: cs.sources.iter().position(|s| source_token(s) == token), pieces: vec![], of: vec![], runs: vec![], times: vec![] };
            let got = read_all[i].iter().find(|s| s.token == token).unwrap_or(&empty);
            let Some(src) = got.src else {
                if expected.is_some() {
                    to.out.blocked.push(format!("{label} 欄需補齊本版來源。"));
                }
                // 別床、舊版或寫錯的代碼，由外層擋下並說明整段怎麼處理。
                continue;
            };
            let record = &cs.sources[src];
            let filed = misfiled[i].remove(token).unwrap_or_default();
            let elsewhere = |p: &Piece| filed.iter().any(|row| row.at.contains(&p.raw.as_ptr()));
            // 放錯代碼的話，前面的時間也是它的，不能拿來要求這一筆。
            let first_after = |block: usize, at: *const u8| got.pieces.iter().find(|p| p.block == block && p.raw.as_ptr() >= at);
            let own_times: Vec<_> = got.times.iter().filter(|(_, block, at)| !first_after(*block, *at).is_some_and(&elsewhere)).collect();
            if let Some((wrong, ..)) = own_times.iter().find(|(time, ..)| **time != record.time) {
                to.out.blocked.push(format!("{label} 欄 {token} 的時間寫成 {wrong}，紀錄時間是 {}。{ASK_BACK}", record.time));
            }
            let code = record.id.rsplit('-').next().unwrap_or_default();
            let strict = record.vitals.is_some() || code.starts_with('S');
            let kind = match (i, record.vitals.is_some(), code.starts_with('S')) {
                (0, ..) => "時間、床號、年齡、性別或科別",
                (_, true, _) => "生命徵象、時間、單位或氧氣支持",
                (2, _, true) => "用藥異動或過敏警示",
                (4, _, true) => "排程、交辦內容、追蹤時間或責任人",
                (_, _, true) => "檢查內容或待回報狀態",
                _ => "時間、數量、單位、部位或狀態",
            };
            let differ = |now: &str, told: &str| {
                let glyph = if odd_glyph(now) { "稿件有外形相同、編碼不同的字，請刪掉重打。" } else { "" };
                format!("{label} 欄的{kind}與 {token} 不符。來源「{told}」，稿件{now}。{glyph}{ASK_BACK}")
            };
            // 同一筆分成好幾段寫時，每一段前面都要有時間，否則讀的人會以為和上一句同時。
            // 範本裡沒有時間的句子，接在別筆的時間後面也一樣。
            let place = |at: *const u8| at as usize - field.as_ptr() as usize;
            let after = |from: usize| {
                let here = place(got.pieces[from].raw.as_ptr());
                let earlier = read_all[i].iter().flat_map(|s| &s.times).map(|(.., at)| place(*at)).filter(|at| *at < here);
                earlier.max().is_some_and(|at| !field[at..here].contains('\n'))
            };
            let dated = |at: usize| own_times.iter().any(|(_, block, place)| *block == got.pieces[at].block && *place <= got.pieces[at].raw.as_ptr());
            let undated: Vec<usize> = got.runs.iter().filter(|(from, _, n)| {
                !elsewhere(&got.pieces[*from]) && !dated(*from) && (!code.starts_with('S') || timed.contains(n) || after(*from))
            }).map(|(from, ..)| *from).collect();
            let sentence_at = |from: usize| got.of[from].map_or("", |n| all_raw[n].as_str());
            let remind = |to: &mut Fields| {
                let mut seen = BTreeSet::new();
                for from in undated.iter().copied().filter(|&from| seen.insert(got.pieces[from].block)) {
                    to.changed.push(format!("{label} 欄　{token}「{}」沒有寫紀錄時間 {}", sentence_at(from), record.time));
                }
            };
            // 整句都在，只有「須」寫成「要」這類同義字。
            let reworded = |to: &mut Fields| {
                for &(from, until, n) in got.runs.iter().filter(|run| !got.verbatim(**run, &to.all) && !elsewhere(&got.pieces[run.0])).collect::<Vec<_>>() {
                    let now = got.pieces[from..until].iter().map(|p| p.raw).collect::<Vec<_>>().join("，");
                    if !to.cover(&[n], &[], &format!("稿件寫「{now}」")) {
                        to.changed.push(format!("{label} 欄　{token} 和來源不同。來源「{}」，稿件「{now}」", to.all[n].raw));
                    }
                }
            };
            if i == 0 && expected.is_some() {
                // 識別資料那一行沒有代碼時，前面有沒有寫時間。
                let bare = || read_all[0].iter().filter(|s| s.src.is_none());
                let here: BTreeSet<usize> = bare().flat_map(|s| s.of.iter().flatten().copied()).collect();
                identify(&mut to, field, got, expected, (&astray[0], &here, bare().any(|s| !s.times.is_empty())), &differ);
                if !got.times.is_empty() {
                    remind(&mut to);
                }
                reworded(&mut to);
                continue;
            }
            to.refile(label, got, &filed, strict, &timed);
            let mut odds = Odd::collect(field, got);
            odds.iter_mut().for_each(|odd| odd.left.retain(|p| !elsewhere(p)));
            odds.retain(|odd| !odd.left.is_empty());
            let wanted: BTreeSet<usize> = expected.iter().flat_map(|s| s.of.iter().flatten().copied()).collect();
            let gone: Vec<usize> = wanted.iter().copied().filter(|n| !kept.contains(n)).collect();
            let (bare, missing): (Vec<usize>, Vec<usize>) = gone.into_iter().partition(|n| loose.contains(n));
            for n in bare {
                let (at, dated) = bare_at(n, i);
                // 過敏警示要留在 B 欄，外層會請人把這句移回去。
                if i == 2 && at != 2 && to.all[n].raw.contains("過敏欄記載") {
                    continue;
                }
                let time = if dated || !need_time(n, record) { String::new() } else { format!("，句首寫「{}」", record.time) };
                to.cover(&[n], &[], "這句沒有附代碼");
                to.out.blocked.push(format!("{} 欄「{}」少了來源代碼 {token}。請在句尾附上{time}。", isbar::SECTIONS[at].code, to.all[n].raw));
            }
            // 寫在別的代碼下的，上面或別欄已經說明該附哪個代碼。
            let missing: Vec<usize> = missing.into_iter().filter(|n| !astray.iter().any(|set| set.contains(n))).collect();
            // 說出是哪一句少了時間。剩下的句子本來就不必寫時間時，不能叫人補。
            let copied = got.runs.iter().any(|(from, ..)| !elsewhere(&got.pieces[*from]));
            let bare = undated.first().map(|from| sentence_at(*from)).or_else(|| odds.first().filter(|_| !copied).map(|odd| odd.whole));
            if let Some(said) = bare.filter(|_| expected.is_some_and(|s| !s.times.is_empty()) && own_times.is_empty()) {
                to.out.blocked.push(format!("{label} 欄 {token}「{said}」少了紀錄時間。請在句首寫「{}」。", record.time));
            } else {
                remind(&mut to);
            }
            let mut groups = pair(&odds, &missing, &to.all);
            if strict {
                // 整句不見的併成一則，不必六項生命徵象各說一次。
                let (gone, mut rest): (Vec<_>, Vec<_>) = groups.into_iter().partition(|(_, news)| news.is_empty());
                let gone: Vec<usize> = gone.into_iter().flat_map(|(lost, _)| lost).collect();
                rest.extend((!gone.is_empty()).then_some((gone, vec![])));
                groups = rest;
            }
            for (lost, news) in groups {
                let news: Vec<&Odd> = news.into_iter().map(|n| &odds[n]).collect();
                let told = lost.iter().map(|&n| to.all[n].raw.as_str()).collect::<Vec<_>>().join("」「");
                let now = news.iter().map(|odd| odd.whole).collect::<Vec<_>>().join("」「");
                let left: Vec<&str> = news.iter().flat_map(|odd| &odd.left).map(|p| p.text.as_str()).collect();
                let opposite = news.iter().find_map(|odd| to.opposite(field, got, odd, lost.is_empty()));
                if lost.is_empty() {
                    let odd = news[0];
                    if !(strict && odd.claimed) {
                        to.stray(label, field, got, odd);
                        continue;
                    }
                    let (origin, every) = to.origin(Some(src), odd);
                    if opposite.is_none() && every {
                        to.out.blocked.push(format!("{label} 欄{origin}，寫在 {token} 的代碼下。請改成正確的代碼和紀錄時間。"));
                        continue;
                    }
                    let like = (0..to.all.len()).filter(|&n| to.all[n].src == src).max_by_key(|&n| score(odd, &to.all[n]));
                    // 最像的那一句已經好好寫在稿裡時，這一句是補的，不能叫人改成它。
                    let like = like.filter(|&n| score(odd, &to.all[n]) > 0 && !kept.contains(&n)).map(|n| to.all[n].raw.clone());
                    if opposite.is_none() && (odd.near || like.is_none()) {
                        // 另起一行也不能寫的，直接請人刪除，免得改完又被擋一次。
                        let words = to.words(odd);
                        let next = if words.is_empty() {
                            "請只刪掉這一段，或移到代碼後面、另起一行，再寫明依據。來源的原文要留著。".to_owned()
                        } else {
                            format!("「{}」要有來源才能寫。請只刪掉這一段，來源的原文要留著。要交代的細節寫在「覆核與修改說明」，要請接班者查的，另起一行以「待確認」開頭寫缺什麼。", words.join("」「"))
                        };
                        to.out.blocked.push(format!("{label} 欄「{}」不是 {token} 的原文，這一筆只能照抄。{next}", odd.quote(field, got)));
                        continue;
                    }
                    // 代碼那筆來源只能照抄。拿最像的一句給人對照。
                    let like = like.unwrap_or_default();
                    to.out.blocked.push(opposite.map_or_else(|| differ(&format!("「{now}」"), &like), |o| format!("{label} 欄{o}")));
                    continue;
                }
                let shown = if news.is_empty() { "沒有這句".to_owned() } else { format!("「{now}」") };
                let said = if news.is_empty() { "稿件沒有這句".to_owned() } else { format!("稿件寫「{now}」") };
                // 來源的每個子句都在、先後也沒變，只是中間多一段。
                let inserted = match (lost.as_slice(), news.as_slice()) {
                    (&[n], &[odd]) => {
                        let extra: Vec<Piece> = odd.left.iter().filter(|p| !to.all[n].parts.iter().any(|(t, _)| *t == p.text)).cloned().collect();
                        let same: Vec<&str> = odd.left.iter().map(|p| p.text.as_str()).filter(|t| to.all[n].parts.iter().any(|(p, _)| p == t)).collect();
                        let whole = same.iter().eq(to.all[n].parts.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>().iter());
                        (whole && !extra.is_empty()).then(|| Odd { whole: odd.whole, left: extra, near: true, claimed: odd.claimed })
                    }
                    _ => None,
                };
                let said = inserted.as_ref().map_or(said, |odd| format!("稿件中間多了「{}」，拿掉就不必寫依據", odd.quote(field, got)));
                let covered = to.cover(&lost, &left, &said);
                let before = hard(&lost.iter().map(|&n| to.all[n].raw.as_str()).collect::<Vec<_>>());
                let after = hard(&news.iter().flat_map(|odd| &odd.left).map(|p| p.raw).collect::<Vec<_>>());
                // 字都一樣時直接說差在哪裡，不必逐字比。
                let mut parts: Vec<&str> = lost.iter().flat_map(|&n| &to.all[n].parts).map(|(t, _)| t.as_str()).collect();
                let mut own = left.clone();
                let joined = parts.concat() == own.concat();
                parts.sort_unstable();
                own.sort_unstable();
                let moved = parts == own;
                let hint = match (joined, moved) {
                    (true, _) => "。字都一樣，只有標點或斷行的位置不同",
                    (_, true) => "。每個子句都一樣，只有先後不同",
                    _ => "",
                };
                // 整句刪掉溝通需求時，由發布時的檢查說明要補回哪一筆。
                let need = field_text(record, "溝通方式").is_some_and(|need| lost.iter().all(|&n| need.contains(&to.all[n].raw)));
                let words = inserted.as_ref().map(|odd| to.words(odd)).unwrap_or_default();
                // 「走不穩」插在中間，來源的字沒有動，列成代號就好。
                let aside = inserted.as_ref().filter(|_| words.is_empty()).map(|odd| format!("。多出來的是「{}」", odd.quote(field, got)));
                if let Some(told) = opposite {
                    to.out.blocked.push(format!("{label} 欄{told}"));
                } else if let Some(odd) = inserted.filter(|_| strict || !words.is_empty()) {
                    let next = if words.is_empty() { String::new() } else { format!("「{}」要有來源才能寫。", words.join("」「")) };
                    to.out.blocked.push(format!(
                        "{label} 欄「{}」插在 {token} 的句子中間。{next}請只刪掉這一段，同一句裡來源的原文要留著。要交代的細節寫在「覆核與修改說明」，要請接班者查的，另起一行以「待確認」開頭寫缺什麼。",
                        odd.quote(field, got)
                    ));
                } else if strict || (before != after && !moved && aside.is_none() && !(news.is_empty() && need)) {
                    let warning = decimal_warning(&told, &now);
                    to.out.blocked.push(warning.map_or_else(|| differ(&format!("{shown}{hint}"), &told), |why| format!("{label} 欄 {token} {why}")));
                } else if !covered {
                    let origin: Vec<String> = news.iter().map(|odd| to.origin(Some(src), odd).0).filter(|o| !o.is_empty()).collect();
                    let origin = if origin.is_empty() { String::new() } else { format!("。其中{}", origin.join("，")) };
                    let glyph = if odd_glyph(&now) { "。稿件有外形相同、編碼不同的字，請刪掉重打" } else { "" };
                    to.changed.push(format!("{label} 欄　{token} 和來源不同。來源「{told}」，稿件{shown}{hint}{}{origin}{glyph}", aside.unwrap_or_default()));
                }
            }
            reworded(&mut to);
        }
        // 整欄最後沒有代碼的話。
        if let Some(bare) = read_all[i].iter().find(|s| s.token.is_empty()) {
            let mut seen = BTreeSet::new();
            for n in bare.of.iter().flatten().copied().filter(|n| seen.insert(*n) && (kept.contains(n) || !expected_all.contains(n))) {
                let (raw, record) = (&to.all[n].raw, to.source(n));
                let told = format!("{label} 欄「{raw}」沒有附來源代碼，出自 {} {}", record.time, source_token(record));
                if cues(raw).is_empty() { to.added.push(format!("{told}。請刪除，或寫明依據")) } else { to.out.blocked.push(format!("{told}。請補上代碼，或刪除重複的一句。")) }
            }
            for odd in Odd::collect(field, bare) {
                to.stray(label, field, bare, &odd);
            }
        }
    }
    let open = parts.iter().zip(&isbar::SECTIONS).flat_map(|(part, spec)| {
        part.lines().filter_map(unknown_line).map(|text| {
            let text = if text.is_empty() { "沒有寫明缺什麼" } else { text };
            // 已經記載的過敏不能看起來像還沒確定。
            let told = to.allergy().filter(|_| text.contains("過敏") || text.to_ascii_lowercase().contains("allerg"));
            let told = told.map_or_else(String::new, |(record, raw)| format!("，{} {} 已有「{raw}」", record.time, source_token(record)));
            format!("{} 欄　待確認「{text}」{told}。請寫由誰、何時查證", spec.code)
        })
    });
    let open: Vec<String> = open.collect();
    let Fields { mut out, changed, added, .. } = to;
    for (kind, rows) in [('W', changed), ('N', added), ('Q', open)] {
        out.items.extend(rows.into_iter().enumerate().map(|(n, row)| format!("{kind}{:02}　{row}", n + 1)));
    }
    Some(out)
}

/// 識別資料由工作站帶入。可以加字、換順序或改標點，每一項都要完整保留。
fn identify(to: &mut Fields, field: &str, got: &Stream, want: Option<&Stream>, found: (&BTreeSet<usize>, &BTreeSet<usize>, bool), differ: &dyn Fn(&str, &str) -> String) {
    let expected: Vec<&Piece> = want.iter().flat_map(|s| &s.pieces).collect();
    // 「74 歲，女性」中間多一個逗號，也算有寫。
    let kept: BTreeSet<&str> = got.runs.iter().flat_map(|(.., n)| &to.all[*n].parts).map(|(t, _)| t.as_str()).collect();
    let has = |text: &str| kept.contains(text) || got.pieces.iter().any(|p| p.text == text);
    let whole = |mut pieces: Vec<&str>| {
        pieces.dedup();
        pieces.join("，")
    };
    let lost: Vec<&str> = expected.iter().filter(|p| !has(&p.text)).map(|p| p.raw).collect();
    let within = |set: &BTreeSet<usize>| {
        let parts = |text: &str| set.iter().any(|&n| to.all[n].parts.iter().any(|(t, _)| t == text));
        !lost.is_empty() && got.pieces.is_empty() && expected.iter().all(|p| parts(&p.text))
    };
    if within(found.0) {
        return; // 識別資料都在，只是代碼不對，另一則已經說明。
    }
    if within(found.1) {
        let time = want.and_then(|s| s.times.first()).filter(|_| !found.2).map_or_else(String::new, |(time, ..)| format!("，句首寫「{time}」"));
        to.out.blocked.push(format!("I 欄「{}」少了來源代碼 {}。請在句尾附上{time}。", whole(expected.iter().map(|p| p.raw).collect()), got.token));
        return;
    }
    if !lost.is_empty() {
        let now = whole(got.pieces.iter().map(|p| p.raw).collect());
        let told = whole(expected.iter().map(|p| p.raw).collect());
        let joined = tidy(&now);
        to.out.blocked.push(if now.is_empty() {
            format!("I 欄少了 {} 的識別資料「{told}」。請補回並附上代碼。", got.token)
        } else if expected.iter().filter(|p| !has(&p.text)).all(|p| joined.contains(&p.text)) {
            format!("I 欄「{}」和別的字連在一起。內容和來源相同，請照原文分開寫成「{told}」。", lost.join("」「"))
        } else {
            differ(&format!("「{now}」，少了「{}」", lost.join("」「")), &told)
        });
    } else if want.is_some_and(|s| !s.times.is_empty()) && got.times.is_empty() {
        let time = want.and_then(|s| s.times.first()).map_or("", |(time, ..)| time.as_str());
        to.out.blocked.push(format!("I 欄 {} 少了紀錄時間。請在句首寫「{time}」。", got.token));
    }
    for mut odd in Odd::collect(field, got) {
        odd.left.retain(|p| !expected.iter().any(|e| e.text == p.text));
        if odd.left.is_empty() {
            continue;
        }
        odd.near = true;
        let names = odd.left.iter().any(|p| names_bed(&p.text));
        if names && !lost.is_empty() {
            continue; // 上面已經說明是哪一項不對。
        }
        if names || !odd.cues().is_empty() {
            to.out.blocked.push(differ(&format!("多了「{}」", whole(odd.left.iter().map(|p| p.raw).collect())), &whole(expected.iter().map(|p| p.raw).collect())));
        } else {
            to.stray("I", field, got, &odd);
        }
    }
}

/// 康熙部首和相容字看起來和一般字一樣，編碼不同。
fn odd_glyph(text: &str) -> bool {
    text.contains(|c: char| matches!(c, '\u{2E80}'..='\u{2FDF}' | '\u{F900}'..='\u{FAFF}'))
}

/// 稿件裡一字不差的來源句，和它出自第幾筆來源。長句中間多一個逗號也算。
pub(super) fn intact(fields: &[String; 5], sources: &[SourceRecord]) -> Vec<(usize, String)> {
    let all = sentences(sources);
    let mut out = Vec::new();
    for field in fields {
        let field = known(field);
        for got in streams(&field, sources, &all).iter().filter(|s| s.src.is_some()) {
            for run in got.runs.iter().filter(|run| got.verbatim(**run, &all)) {
                let sentence = &all[run.2];
                out.push((sentence.src, sentence.parts.iter().map(|(_, e)| e.as_str()).collect::<Vec<_>>().join("，")));
            }
        }
    }
    out
}

const NO_TIME: &str = "沒有寫紀錄時間";

/// 稿件的每一行要不要加註。讀稿的人不必往下找清單，也看得出哪一行不是來源寫的。
pub fn marks(value: &str, sources: &[SourceRecord]) -> Vec<Option<&'static str>> {
    let lines: Vec<&str> = value.lines().collect();
    let mut out: Vec<Option<&'static str>> =
        lines.iter().map(|line| unknown_line(line).map(|_| "來源沒有記載，請先查證")).collect();
    let skip = |line: usize| out.get(line).is_none_or(Option::is_some);
    let mut found = Vec::new();
    // 舊稿的 I 欄用（合成案例）代替床號，不是改過的字。同一行其他識別資料照原文比對。
    let id = sources.first().map(|s| format!("{}（合成案例）", s.case_id)).unwrap_or_default();
    let coded: BTreeSet<usize> = read(value).iter().filter(|p| p.text.ends_with(&id) && !id.is_empty()).map(|p| p.line).collect();
    let all = sentences(sources);
    let known = |text: &str| text.ends_with(&id) || all.iter().any(|s| s.parts.iter().any(|(t, _)| t == text));
    for stream in streams(value, sources, &all) {
        // 整句都在，只有「須」寫成「要」這類同義字，也要標示。
        for &(from, to, n) in &stream.runs {
            if stream.src.is_some() && !stream.verbatim((from, to, n), &all) {
                found.extend(stream.pieces[from..to].iter().filter(|p| !skip(p.line)).map(|p| (p.line, "這一行有些字和來源不同")));
            }
            // S 開頭的來源在範本裡本來就有些句子不寫時間。
            let narrative = stream.src.is_some_and(|src| !sources[src].id.rsplit('-').next().unwrap_or_default().starts_with('S'));
            if narrative && !stream.dated(from) && !skip(stream.pieces[from].line) {
                found.push((stream.pieces[from].line, NO_TIME));
            }
        }
        let rows = stream.pieces.iter().zip(&stream.of).filter(|(p, _)| !skip(p.line) && !(coded.contains(&p.line) && known(&p.text)));
        for (piece, of) in rows {
            let claimed = stream.src.is_some()
                && (piece.own || stream.pieces.iter().zip(&stream.of).any(|(p, of)| p.line == piece.line && of.is_some()));
            match (of, claimed) {
                (None, true) => found.push((piece.line, "這一行有些字和來源不同")),
                (None, false) => found.push((piece.line, "交班者補充，來源沒有記載")),
                (Some(_), _) if stream.src.is_none() => found.push((piece.line, "沒有附來源代碼")),
                _ => {}
            }
        }
    }
    // 同一行有好幾種情形時，留最需要注意的那一種。
    found.sort_by_key(|(_, text)| ["沒有附來源代碼", NO_TIME].iter().position(|t| t == text));
    for (line, text) in found {
        out[line].get_or_insert(text);
    }
    out
}

const DENY: [&str; 6] = ["沒有", "否認", "未", "沒", "無", "不"];
const FILLER: [&str; 15] = [
    "再", "有", "見", "出現", "發生", "感到", "主訴", "訴", "覺得", "曾", "明顯", "新增", "任何", "持續", "過",
];
/// 說的是條件、衛教或還在觀察，不是發生的事。照來源沒有的句子列出，不直接擋。
const HYPOTHETICAL: [&str; 16] = [
    "若", "如果", "萬一", "衛教", "說明", "提醒", "教導", "告知", "詢問", "是否", "觀察", "留意", "注意", "等待", "追蹤",
    "預防",
];

/// 每一處 `key` 都是被否定的。否定緊接在前面，或管到後面並列的症狀，例如「未見噁心嘔吐」「無噁心、嘔吐」。
/// 遇到轉折就停：「未腹瀉但有嘔吐」否定的不是嘔吐。
fn negated(text: &str, key: &str) -> bool {
    const BREAKS: [char; 21] = [
        '但', '卻', '而', '然', '並', '且', '後', '仍', '又', '有', '曾', '時', '才', '就', '因', '致', '法', '明', '。', '；', '\n',
    ];
    text.match_indices(key).all(|(at, _)| {
        let mut before = &text[..at];
        while let Some(rest) = FILLER.iter().find_map(|w| before.strip_suffix(w)) {
            before = rest;
        }
        if DENY.iter().any(|w| before.ends_with(w)) {
            return true;
        }
        let last = DENY.iter().filter(|w| **w != "不").filter_map(|w| text[..at].rfind(w).map(|n| (n, w.len()))).max();
        last.is_some_and(|(n, len)| {
            let mut between = &text[n + len..at];
            while let Some(rest) = FILLER.iter().find_map(|w| between.strip_prefix(w)) {
                between = rest;
            }
            between.chars().count() <= 8 && !between.contains(BREAKS)
        })
    })
}

/// 來源說沒有的事，例如「本班未嘔吐」的「嘔吐」。來源別處有肯定寫法的不算。
fn denied(all: &[Sentence]) -> Vec<(String, String)> {
    let rows: Vec<(&Sentence, &str)> = all.iter().flat_map(|s| s.parts.iter().map(move |(t, _)| (s, t.as_str()))).collect();
    let all: Vec<&str> = rows.iter().map(|(_, text)| *text).collect();
    // 「看不清楚」「不適」的不字管的是前後的字，不是在說某件事沒有發生。
    let split = |text: &str| {
        let words = DENY.iter().filter(|w| **w != "不");
        let (at, word) = words.filter_map(|w| text.find(w).map(|at| (at, *w))).min_by_key(|(at, w)| (*at, usize::MAX - w.len()))?;
        Some((text[..at].to_owned(), text[at + word.len()..].to_owned()))
    };
    let mut out = Vec::new();
    for (sentence, text) in &rows {
        // 「尚未回傳」是還在等，由 `waiting` 看說的是不是同一件事。
        if awaited(text).is_some() {
            continue;
        }
        let Some((_, mut object)) = split(text) else { continue };
        while let Some(rest) = FILLER.iter().find_map(|w| object.strip_prefix(w)) {
            object = rest.to_owned();
        }
        for item in object.split(['或', '和', '與', '及']) {
            let item = ["紀錄", "情形", "現象", "症狀"].iter().find_map(|w| item.strip_suffix(w)).unwrap_or(item);
            let chars: Vec<char> = item.chars().collect();
            let key: String = chars[chars.len().saturating_sub(4)..].iter().collect();
            let said = |t: &&str| match split(t) {
                Some((before, _)) => before.contains(&key),
                None => t.contains(&key),
            };
            if chars.len() > 1 && !all.iter().any(said) {
                out.push((key, sentence.written(text)));
            }
        }
    }
    out
}

fn baseline(id: CaseId, cs: &CaseState) -> Option<[String; 5]> {
    let catalog = &Workflow::fixtures().pre(id).by_id;
    if cs
        .sources
        .iter()
        .any(|r| catalog.get(r.id.as_ref()) != Some(r))
    {
        return None;
    }
    let source = Workflow::drafting_input(id, cs).ok()?;
    let text = Workflow::compile_draft(Workflow::fixtures().fixture(id), &source.sources).ok()?;
    isbar::parse(&text)
}

fn field<'a>(src: &'a SourceRecord, label: &str) -> Option<&'a str> {
    let fields = src.fields.as_deref().unwrap_or_default();
    fields.iter().find(|f| f.label == label).map(|f| f.text.as_ref())
}

fn field_text(src: &SourceRecord, label: &str) -> Option<String> {
    field(src, label).map(str::to_owned)
}

// 改寫後仍要看得出原本的溝通需求。換成無關的話等於刪除，不能用理由放行。
fn lost_communication(value: &str, detail: &str) -> bool {
    // 語言換了，接班者就會用錯語言說明。
    const TONGUES: [&str; 10] = ["臺語", "華語", "客語", "越南語", "印尼語", "英語", "日語", "泰語", "原住民語", "手語"];
    let same = |text: &str| compact(text).replace("台語", "臺語").replace("國語", "華語").replace("中文", "華語");
    if TONGUES.iter().any(|t| same(detail).contains(t) != same(value).contains(t)) {
        return true;
    }
    let (detail, value) = (compact(detail).chars().collect::<Vec<_>>(), compact(value));
    let pairs: Vec<String> = detail.windows(2).map(String::from_iter).collect();
    let kept = pairs.iter().filter(|p| value.contains(*p)).count();
    kept * 4 < pairs.len()
}

pub(super) fn check(id: CaseId, cs: &CaseState, parts: &[String; 5], issues: &mut Vec<String>) {
    let (Some(original), Some(found)) = (baseline(id, cs), review(id, cs, parts, &[])) else {
        issues.push("無法由本床、同版、已核對的來源重建交班依據。請先回查資料。".into());
        return;
    };
    // Diagnosis is out of scope. This guard only detects a known refused
    // reply being copied into *any* field after the switch to manual work.
    let run = &cs.details.round;
    if run.engine == "model" && run.status == "fallback" && !run.raw.trim().is_empty() {
        let refused = compact(&run.raw);
        if !original.iter().any(|s| compact(s).contains(&refused))
            && parts.iter().any(|s| compact(s).contains(&refused))
        {
            issues.push("草稿包含已攔截的模型回覆。請刪除該段，對照本床來源重新整理。".into());
        }
    }
    if parts.iter().any(|part| part.contains(turns)) {
        issues.push("草稿有看不見的字元，會讓數字反著顯示。請按「儲存草稿」清掉，再核對一次。".into());
    }
    for (part, spec) in parts.iter().zip(&isbar::SECTIONS) {
        for text in part.lines().filter_map(unknown_line) {
            // 代碼裡的數字不算。「多久換一次」「一天幾次」「是否需要兩人」是在問，「醒來兩次」是寫了數量。
            let mut asked = gases(&uncoded(text)).replace("三班", "").replace("一天到晚", "");
            let question = ["多久", "幾", "多少", "是否", "需不需要", "要不要", "有沒有", "嗎", "再"].iter().any(|w| asked.contains(w));
            for unit in ["次", "天", "日", "週", "人", "位", "班", "顆", "杯", "包", "片"].iter().filter(|_| question) {
                for count in ["一", "兩"] {
                    asked = asked.replace(&format!("{count}{unit}"), "");
                }
            }
            let asked = tidy(&asked).replace("SpO₂", "");
            // 「第二次」「第二型」說的是哪一個。
            let valued = |at: usize| !asked[..at].trim_end_matches(|c: char| c.is_ascii_digit()).ends_with('第');
            if let Some((at, _)) = asked.char_indices().find(|&(at, c)| c.is_numeric() && valued(at)) {
                let value = cues(&asked[at..]).into_iter().next().unwrap_or_default();
                let value = as_written(&value, text).map_or_else(String::new, |value| format!("「{value}」"));
                issues.push(format!(
                    "{} 欄「待確認　{text}」寫了數值{value}。來源沒有的數值不能寫進交班稿，請只寫缺什麼。",
                    spec.code
                ));
            }
        }
    }
    issues.extend(found.blocked);
}

/// 溝通需求被刪掉，或換成別的話。寫理由也不能發布，所以檢查時就要說。
pub(super) fn lost_need(cs: &CaseState) -> Option<String> {
    let got = isbar::parse(&cs.draft)?;
    let all = sentences(&cs.sources);
    let got: Vec<String> = got.iter().map(|part| known(part)).collect();
    for src in cs.sources.iter().filter(|s| s.id.ends_with("-P2")) {
        let Some(need) = field(src, "溝通方式") else { continue };
        let token = source_token(src);
        // 整句搬到別欄也算保留。改寫時看原本那一欄還剩多少。
        let moved = got.iter().flat_map(|part| streams(part, &cs.sources, &all)).any(|s| {
            s.token == token && s.of.iter().flatten().any(|&n| need.contains(&all[n].raw))
        });
        let kept = segments(&got[3]).get(token.as_str()).is_some_and(|value| !lost_communication(value, need));
        if !moved && !kept {
            let need = need.trim_end_matches('。');
            let there = got.iter().any(|part| compact(part).contains(&compact(need)));
            return Some(if there {
                format!("溝通需求「{need}」一定要附 {token}，寫理由也不能發布。請把代碼改正，句首寫「{}」。", src.time)
            } else {
                format!("A 欄少了溝通需求。請補回原句「{need}」並附 {token}，句首寫「{}」，寫理由也不能發布。病人後來改變意願的，保留原句，另起一行補充。", src.time)
            });
        }
    }
    None
}

/// Free-form notes are still allowed on a literal match. Otherwise, each
/// unmatched fact needs its own stable ordinal and a separate explanation.
pub fn validate_review_notes(id: CaseId, cs: &CaseState, note: &str) -> Result<(), AppError> {
    let pending = pending(id, cs);
    if pending.is_empty() {
        return Ok(());
    }
    if let Some(told) = lost_need(cs) {
        return Err(invalid(told));
    }
    super::reason::validate(&pending, note).map_err(invalid)
}
