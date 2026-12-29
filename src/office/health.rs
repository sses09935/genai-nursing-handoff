//! 服務狀態。每一項都是當下實際查的，查不到就說查不到。
use super::{audit, backups, config::Config};
use crate::{database, database::Result, generation, voice_install, ISO8601};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Ok,
    Warn,
    Down,
    Off,
}
impl State {
    pub fn key(self) -> &'static str {
        match self {
            State::Ok => "ok",
            State::Warn => "warn",
            State::Down => "down",
            State::Off => "off",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            State::Ok => "正常",
            State::Warn => "要留意",
            State::Down => "異常",
            State::Off => "未使用",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub key: &'static str,
    pub name: &'static str,
    pub state: State,
    pub value: String,
    pub note: String,
    pub href: &'static str,
}

pub fn size(bytes: u64) -> String {
    let n = bytes as f64;
    match bytes {
        0..=1023 => format!("{bytes} 位元組"),
        1024..=1_048_575 => format!("{:.0} KB", n / 1024.0),
        1_048_576..=1_073_741_823 => format!("{:.1} MB", n / 1_048_576.0),
        _ => format!("{:.1} GB", n / 1_073_741_824.0),
    }
}
/// 中文後面接時間。數字開頭才空一格，「不到 1 分鐘」「剛剛」直接接上。
pub fn join(before: &str, text: &str) -> String {
    let gap = if text.starts_with(|c: char| c.is_ascii_digit()) { " " } else { "" };
    format!("{before}{gap}{text}")
}
pub fn lasted(before: &str, ms: i64) -> String {
    join(before, &span(ms))
}
pub fn span(ms: i64) -> String {
    let min = ms.max(0) / 60_000;
    match min {
        0 => "不到 1 分鐘".into(),
        1..=59 => format!("{min} 分鐘"),
        60..=1439 => format!("{} 小時 {} 分", min / 60, min % 60),
        _ => format!("{} 天 {} 小時", min / 1440, min % 1440 / 60),
    }
}

/// 資料夾所在磁碟的剩餘空間。只有 macOS 和 Linux 查得到。
fn free_space(dir: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        let out = std::process::Command::new("/bin/df").args(["-Pk"]).arg(dir).output().ok()?;
        let text = String::from_utf8(out.stdout).ok()?;
        text.lines().nth(1)?.split_whitespace().nth(3)?.parse::<u64>().ok().map(|kb| kb * 1024)
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        None
    }
}

fn engine(db: &rusqlite::Connection, mode: &str) -> Result<String> {
    let (model, rules) = crate::governance::version(mode)?;
    Ok(database::status(db, mode, model, rules)?.1)
}

pub fn checks(site: &Path, data: &Path, cfg: &Config, started_ms: i64) -> Result<Vec<Check>> {
    let (db, now) = (database::open(data)?, ISO8601::now_ms());
    let mut out = vec![Check {
        key: "station",
        name: "工作站",
        state: State::Ok,
        value: lasted("已執行", now - started_ms),
        note: format!("版本 {}，{} 修訂", env!("CARGO_PKG_VERSION"), crate::REVISION),
        href: "",
    }];

    let intact: String = db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
    let bytes = std::fs::metadata(data.join(database::DB_NAME)).map_or(0, |m| m.len());
    out.push(Check {
        key: "database",
        name: "資料庫",
        state: if intact == "ok" { State::Ok } else { State::Down },
        value: if intact == "ok" { format!("檢查通過，{}", size(bytes)) } else { "檔案結構有損壞".into() },
        note: if intact == "ok" { "SQLite，存在這台電腦".into() } else { "請先停止使用，改用最近一份備份還原".into() },
        href: "",
    });

    let chain = audit::verify(&db)?;
    out.push(Check {
        key: "audit",
        name: "稽核紀錄",
        state: if chain.broken.is_none() { State::Ok } else { State::Down },
        value: match chain.broken {
            None => format!("{} 筆，前後相符", chain.total),
            Some(at) => format!("第 {at} 筆起對不上"),
        },
        note: if chain.broken.is_none() { "每一筆都和前一筆核對過".into() } else { "有紀錄被改過或少了，請保留現況並查明".into() },
        href: "/admin/audit",
    });

    let copies = backups::list(data)?;
    let late = backups::stale(&copies, now);
    // 最近一份試過不能還原，就不能算有備份。
    let broken = copies.iter().find(|c| !c.note.at.is_empty()).is_some_and(|c| c.note.result == "failed");
    out.push(Check {
        key: "backup",
        name: "備份",
        state: if broken { State::Down } else if late { State::Warn } else { State::Ok },
        value: if broken { "最近一份不能還原".into() } else { backups::latest_ms(&copies).map_or("還沒有備份".into(), |at| format!("{}前，共 {} 份", span(now - at), copies.len())) },
        note: if broken { "請馬上再備份一次，並試還原新的那一份" } else if backups::latest_ms(&copies).is_some_and(|at| at > now) { "最近一份的時間在未來，電腦時間可能調過，請再備份一次" } else if late { "超過一天沒有備份" } else if cfg.on("backup-daily") { "每天自動一次" } else { "自動備份已關閉" }.into(),
        href: "/admin/data",
    });

    for (key, name, mode) in [("model", "B 本機模型", "model"), ("template", "C 固定範本", "template")] {
        let status = engine(&db, mode)?;
        let installed = mode == "template" || generation::ready(site);
        let scope = if mode == "model" { cfg.get("model-scope") } else { "all" };
        let (state, value, note) = match (installed, status.as_str(), scope) {
            (_, "paused", _) => (State::Warn, "已停用", "前台不能選，請到版本治理查看原因"),
            (_, "tested", _) => (State::Warn, "回測完成，等候簽認", "簽認後才會恢復"),
            (false, ..) => (State::Off, "沒有安裝", "前台按 B 會轉成人工撰寫"),
            (_, _, "off") => (State::Off, "可使用，但沒有開放", "開放範圍在系統設定調整"),
            (_, _, "eval") => (State::Ok, "可使用，只開放評估案例", "開放範圍在系統設定調整"),
            _ => (State::Ok, "可使用", if mode == "model" { "在這台電腦執行，不連網" } else { "固定規則整理，不需要模型" }),
        };
        out.push(Check { key, name, state, value: value.into(), note: note.into(), href: "/admin/governance" });
    }

    let (paused, weak) = (!cfg.on("front-open"), super::config::advice(cfg));
    let mut shut = Vec::new();
    for role in crate::Role::ALL.into_iter().filter(|r| r.portal() == crate::Portal::Front) {
        if super::accounts::find(&db, role)?.disabled || super::accounts::locked_until(&db, role, cfg, now)?.is_some() {
            shut.push(crate::render::role_name(role));
        }
    }
    out.push(Check {
        key: "front",
        name: "前台",
        state: if paused { State::Warn } else { State::Ok },
        value: if paused { "暫停使用" } else { "開放使用" }.into(),
        note: if paused {
            "三個前台角色不能登入，恢復時到系統設定打開".into()
        } else if shut.is_empty() {
            "三個前台角色可以登入".into()
        } else {
            format!("{}目前不能登入，其他角色照常", shut.join("、"))
        },
        href: "/admin/settings#front-open",
    });
    out.push(Check {
        key: "settings",
        name: "設定",
        state: if weak.is_empty() { State::Ok } else { State::Warn },
        value: if weak.is_empty() { "沒有要留意的".into() } else { weak.join("、") },
        note: "檢查自動登出、密碼鎖定和每天備份".into(),
        href: "/admin/settings",
    });

    let voice = voice_install::installed(site);
    out.push(Check {
        key: "speech",
        name: "語音辨識",
        state: if voice { State::Ok } else { State::Off },
        value: if voice { "模型檔齊全" } else { "沒有安裝" }.into(),
        note: "只用在語音核對頁，交班流程不需要".into(),
        href: "/admin/speech",
    });

    // 沒有連網，不能和標準時間比。至少看得出電腦時間有沒有倒退。
    let newest: Option<String> = db.query_row("SELECT max(at) FROM audit", [], |r| r.get(0))?;
    let ahead = newest.as_deref().and_then(ISO8601::parse_any_ms).map_or(0, |at| at - now);
    out.push(Check {
        key: "clock",
        name: "電腦時間",
        state: if ahead > 120_000 { State::Warn } else { State::Ok },
        value: if ahead > 120_000 { "比最近一筆紀錄還早".into() } else { "沒有倒退".into() },
        note: if ahead > 120_000 { "逾時和紀錄的先後會不準，請校正電腦時間".into() } else { "沒有連網，不能和標準時間核對".into() },
        href: "",
    });

    if let Some(free) = free_space(data) {
        out.push(Check {
            key: "disk",
            name: "磁碟空間",
            state: if free < 1 << 30 { State::Warn } else { State::Ok },
            value: format!("剩 {}", size(free)),
            note: if free < 1 << 30 { "少於 1 GB，備份可能寫不進去".into() } else { "資料夾所在的磁碟".into() },
            href: "",
        });
    }
    Ok(out)
}

/// 單一資料表的筆數讀不到時，保留其他筆數和服務檢查。
pub fn tables(data: &Path) -> Result<Vec<(&'static str, Option<i64>)>> {
    const NAMES: [(&str, &str); 8] = [
        ("rounds", "起草紀錄"),
        ("publications", "已發布的稿"),
        ("reads", "來源點選"),
        ("ratings", "評分"),
        ("governance", "版本停用與恢復"),
        ("audit", "稽核紀錄"),
        ("notices", "公告"),
        ("tickets", "問題回報"),
    ];
    let db = database::open(data)?;
    let mut counts = Vec::new();
    for (table, name) in NAMES {
        let count = db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).ok();
        counts.push((name, count));
    }
    Ok(counts)
}
