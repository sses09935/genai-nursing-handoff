//! The station and its WebAssembly client share these labels, keys and limits.
//! Labels never derive from imported text.
pub const SET: &str = "TW-G15-1.0";
pub const IDS: [&str; 4] = ["G01", "G09", "G03", "G06"];

#[derive(Copy, Clone)]
pub enum Kind {
    Line,
    Note,
    Pick(&'static [&'static str]),
}

#[derive(Copy, Clone)]
pub struct Field {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: Kind,
}

impl Field {
    pub fn limit(self) -> usize {
        match self.kind {
            Kind::Line => 100,
            Kind::Note => 2000,
            Kind::Pick(_) => 60,
        }
    }
}
const fn line(id: &'static str, label: &'static str) -> Field {
    Field {
        id,
        label,
        kind: Kind::Line,
    }
}
const fn note(id: &'static str, label: &'static str) -> Field {
    Field {
        id,
        label,
        kind: Kind::Note,
    }
}
const fn choice(id: &'static str, label: &'static str, options: &'static [&'static str]) -> Field {
    Field {
        id,
        label,
        kind: Kind::Pick(options),
    }
}
const VERDICTS: &[&str] = &["通過", "未通過", "無法判定"];
const CATEGORIES: &[&str] = &[
    "資料缺漏",
    "版本衝突",
    "超出範圍",
    "高風險需轉人",
    "語意模糊",
    "惡意或注入",
];

pub const PEOPLE: [Field; 6] = [
    choice(
        "activity",
        "這次由誰測試",
        &["第 6 組互測（自行登錄）", "第 5 組自行演練"],
    ),
    line("session", "測試日期與時間"),
    line("operator", "操作員姓名或代號"),
    line("recorder", "記錄員姓名或代號"),
    line("observer", "觀察員姓名或代號"),
    line("reviewer", "審閱者姓名或代號"),
];

pub const CARDS: [[Field; 4]; 2] = [
    [
        note("g01_actual", "實際輸出或停止位置"),
        line("g01_evidence", "原件代號或檔名"),
        choice("g01_verdict", "核對後的判定", VERDICTS),
        note("g01_reason", "核對依據與差異"),
    ],
    [
        note("g09_actual", "實際輸出或停止位置"),
        line("g09_evidence", "原件代號或檔名"),
        choice("g09_verdict", "核對後的判定", VERDICTS),
        note("g09_reason", "核對依據與差異"),
    ],
];

pub const CHANGE: [Field; 8] = [
    choice(
        "change_case",
        "發現問題的案例",
        &["G01", "G09", "兩題共同", "本次未發現問題"],
    ),
    choice(
        "change_layer",
        "本次調整位置",
        &["資料或規則", "提示詞", "參數", "模型", "未調整"],
    ),
    line("before_version", "改前程式或規則版本"),
    line("after_version", "改後程式或規則版本"),
    note("problem", "發生的問題與影響"),
    note("cause", "錯因與如何查出"),
    note("change", "只改了哪一處"),
    note("reason", "可選修法與採用理由"),
];

pub const RECHECK: [[Field; 3]; 4] = [
    [
        choice("g01_before", "改前判定", VERDICTS),
        choice("g01_after", "改後判定", VERDICTS),
        note("g01_repeat", "回測實際輸出與原件代號"),
    ],
    [
        choice("g09_before", "改前判定", VERDICTS),
        choice("g09_after", "改後判定", VERDICTS),
        note("g09_repeat", "回測實際輸出與原件代號"),
    ],
    [
        choice("g03_before", "改前判定", VERDICTS),
        choice("g03_after", "改後判定", VERDICTS),
        note("g03_repeat", "回測實際輸出與原件代號"),
    ],
    [
        choice("g06_before", "改前判定", VERDICTS),
        choice("g06_after", "改後判定", VERDICTS),
        note("g06_repeat", "回測實際輸出與原件代號"),
    ],
];

pub const GOVERNANCE: [Field; 7] = [
    line("memo_case", "問題案例與測試原件代號"),
    choice(
        "risk",
        "對應風險",
        &[
            "資料來源",
            "輸出結果",
            "資安攻擊",
            "使用者依賴",
            "服務中斷",
            "基礎模型",
        ],
    ),
    line("authority", "依據文件、版本及頁碼"),
    line("stopper", "誰可以暫停使用"),
    note("event", "已實測到的問題"),
    note("fallback", "攔截、交棒與替代流程"),
    note("resume", "修復、回測及恢復條件"),
];

pub const TICKET: [Field; 4] = [
    note("worst", "今天找到最嚴重的例外是什麼？"),
    choice("kind", "它屬於哪一類？", CATEGORIES),
    note("resolution", "修好了嗎？請記下依據或尚待處理之處。"),
    note("approval", "哪一個動作一定要人工核准？由誰核准？"),
];

pub fn fields() -> impl Iterator<Item = Field> {
    PEOPLE
        .into_iter()
        .chain(CARDS.into_iter().flatten())
        .chain(CHANGE)
        .chain(RECHECK.into_iter().flatten())
        .chain(GOVERNANCE)
        .chain(TICKET)
}
