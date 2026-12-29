//! 備份檔。存在資料夾裡的「備份」，每一份記下雜湊，也可以試著還原一次，確認真的能用。
//! 從備份還原要在工作站關閉時進行，畫面只列出步驟，不直接覆蓋正在使用的進度。
use super::{
    audit::{self, Event},
    config::Config,
};
use crate::{
    clinical::invalid,
    database::{self, Result},
    AppError, Role, ISO8601,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

const PREFIX: &str = "office/backup/";
const DAY: i64 = 86_400_000;

/// 建立時和核對時記下的資料。檔案被改過，雜湊就對不上。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub at: String,
    pub sha: String,
    pub by: String,
    pub checked: String,
    pub result: String,
    /// 建立時那一筆稽核紀錄的編號。先後看這個，不看檔名上的時間，電腦時間調過也不會弄錯。
    pub seq: i64,
    /// 試還原成功時檔案的修改時間和大小。沒有變就不必每次重讀整份內容。
    #[serde(skip_serializing_if = "String::is_empty")]
    pub stamp: String,
}
fn stamp(path: &Path) -> String {
    let Ok(meta) = fs::metadata(path) else { return String::new() };
    let at = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    format!("{at}-{}", meta.len())
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    /// 工作站自己每天存的。使用者改名、複製或搬進來的都不算，所以不會被自動刪除。
    pub auto: bool,
    pub bytes: u64,
    pub note: Note,
    /// 試還原成功以後，檔案有沒有被換掉。
    pub swapped: bool,
}

pub fn folder(data: &Path) -> PathBuf {
    data.join("備份")
}
/// 檔名是不是工作站取的格式：交班備份_日期_時間_方式.json。
fn ours(name: &str, way: &str) -> bool {
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    let parts: Option<Vec<&str>> = name.strip_prefix("交班備份_").and_then(|n| n.strip_suffix(".json")).map(|n| n.split('_').collect());
    matches!(parts.as_deref(), Some([day, time, kind]) if digits(day, 8) && digits(time, 6) && *kind == way)
}
fn io(_: std::io::Error) -> AppError {
    AppError::new(500, "BACKUP_IO", "備份檔沒有寫成功。請確認磁碟空間和資料夾權限。")
}

/// 新的在前。只認自己產生的檔名，資料夾裡其他檔案不列也不動。
pub fn list(data: &Path) -> Result<Vec<Item>> {
    let db = database::open(data)?;
    let mut out = Vec::new();
    let Ok(files) = fs::read_dir(folder(data)) else { return Ok(out) };
    for file in files.flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        let known = name.starts_with("交班備份_") && name.ends_with(".json");
        let Ok(meta) = file.metadata() else { continue };
        if !known || !meta.is_file() {
            continue;
        }
        let note: Note = database::setting(&db, &format!("{PREFIX}{name}"))?.and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default();
        let path = file.path();
        let swapped = note.result == "ok" && note.stamp != stamp(&path) && !fs::read(&path).is_ok_and(|bytes| sha(&bytes) == note.sha);
        out.push(Item { auto: ours(&name, "自動") && !note.at.is_empty(), bytes: meta.len(), note, name, swapped });
    }
    out.sort_by(|a, b| (b.note.seq, &b.name).cmp(&(a.note.seq, &a.name)));
    Ok(out)
}
fn find(data: &Path, name: &str) -> Result<Item> {
    list(data)?.into_iter().find(|item| item.name == name).ok_or_else(|| invalid("找不到這份備份，可能已經刪除。"))
}

/// 建立一份備份。檔案、雜湊和稽核紀錄要一起成功，沒有登記到的檔案不會留下。
pub fn create(data: &Path, auto: bool, by: Option<Role>, session: &str) -> Result<String> {
    make(data, auto, by, session)?.ok_or_else(|| invalid("今天已經自動備份過了。"))
}
/// 這一天的自動備份檔名開頭。
fn today() -> String {
    format!("交班備份_{}_", ISO8601::format_ms(ISO8601::now_ms() + 8 * 3_600_000)[..10].replace('-', ""))
}
fn saved_today(data: &Path) -> Result<bool> {
    let mark = today();
    // 試還原沒過的那一份不能用，不算今天備份過。
    Ok(list(data)?.iter().any(|item| item.auto && item.name.starts_with(&mark) && item.note.result != "failed" && !item.swapped))
}
fn make(data: &Path, auto: bool, by: Option<Role>, session: &str) -> Result<Option<String>> {
    let bytes = crate::backup::export(data)?;
    let dir = folder(data);
    fs::create_dir_all(&dir).map_err(io)?;
    let mut db = database::open(data)?;
    // 先取得寫入權再決定檔名，兩個視窗同時按也不會寫到同一個檔案。
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    // 等寫入權的時候，另一個工作站可能剛做完今天這一份。
    if auto && saved_today(data)? {
        return Ok(None);
    }
    let now = ISO8601::now_ms();
    let local = ISO8601::format_ms(now + 8 * 3_600_000);
    let stamp: String = local[..19].chars().filter(char::is_ascii_digit).collect();
    let name = format!("交班備份_{}_{}_{}.json", &stamp[..8], &stamp[8..], if auto { "自動" } else { "手動" });
    let path = dir.join(&name);
    if path.exists() {
        return Err(invalid("剛剛已經備份過一份了。"));
    }
    let action = if auto { "自動備份" } else { "建立備份" };
    let seq = audit::append(&tx, &Event { kind: "data", action, actor: by, session, target: &name, ..Default::default() })?;
    let note = Note { at: ISO8601::format_ms(now), sha: format!("{:x}", Sha256::digest(&bytes)), by: by.map_or("", Role::username).into(), seq, ..Default::default() };
    database::save_setting(&tx, &format!("{PREFIX}{name}"), &serde_json::to_string(&note).unwrap_or_default())?;
    let done = crate::engine::RuntimeIO::atomic_write(&path, &bytes).and_then(|()| Ok(tx.commit()?));
    if let Err(problem) = done {
        let _ = fs::remove_file(&path);
        return Err(problem);
    }
    Ok(Some(name))
}

fn changed() -> AppError {
    AppError::new(422, "BACKUP_CHANGED", "這份備份和登記時不同，可能被改過或沒有寫完整。請改用另一份。")
}
fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
/// 讀出一份備份，雜湊和登記時不同就不交出去。
pub fn read(data: &Path, name: &str) -> Result<Vec<u8>> {
    let item = find(data, name)?;
    let bytes = fs::read(folder(data).join(&item.name)).map_err(io)?;
    if item.note.sha.is_empty() && item.note.result == "failed" {
        return Err(AppError::new(422, "BACKUP_BROKEN", "這份檔案試還原沒有成功，不能當備份用。請改用另一份。"));
    }
    if !item.note.sha.is_empty() && sha(&bytes) != item.note.sha { Err(changed()) } else { Ok(bytes) }
}

/// 試著還原到暫存資料夾，成功後刪掉。正在使用的進度完全不動。
/// 自己放進來的檔案沒有登記過雜湊，試還原時才登記。換過內容就要重新試，不能沿用上次的結果。
pub fn verify(data: &Path, name: &str, by: Role, session: &str) -> Result<()> {
    // 清單上沒有的檔名不登記結果，免得留下一筆不存在的備份。
    let item = find(data, name)?;
    let path = folder(data).join(name);
    let mark = if item.note.at.is_empty() { sha(&fs::read(&path).map_err(io)?) } else { item.note.sha.clone() };
    let same = || fs::read(&path).map_err(io).and_then(|bytes| if mark.is_empty() || sha(&bytes) == mark { Ok(()) } else { Err(changed()) });
    let outcome = same().and_then(|()| {
        // 名稱用亂數取，不會撞到資料夾裡原有的東西。還原程式遇到已存在的資料夾會停下來。
        let trial = folder(data).join(format!(".試還原-{}", crate::generation::round("manual").id));
        crate::backup::restore(&path, &trial)?;
        let _ = fs::remove_dir_all(&trial);
        // 還原到一半檔案被換掉，試過的就不是現在這一份。
        same()
    });
    let mut db = database::open(data)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    // 等寫入權的時候檔案也可能被換掉，登記前再對一次。
    let mark_at = stamp(&path);
    let outcome = outcome.and_then(|()| same());
    let key = format!("{PREFIX}{name}");
    let mut note: Note = database::setting(&tx, &key)?.and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default();
    // 沒通過的不換雜湊。換掉的話，下載時就認不出檔案和上次試過的不同。
    if outcome.is_ok() {
        (note.sha, note.stamp) = (mark, mark_at);
    }
    note.checked = ISO8601::now();
    note.result = if outcome.is_ok() { "ok" } else { "failed" }.into();
    database::save_setting(&tx, &key, &serde_json::to_string(&note).unwrap_or_default())?;
    audit::append(
        &tx,
        &Event {
            kind: "data",
            action: "試還原備份",
            actor: Some(by),
            session,
            target: name,
            outcome: if outcome.is_ok() { "ok" } else { "failed" },
            ..Default::default()
        },
    )?;
    tx.commit()?;
    outcome
}

/// 從備份還原成新資料夾以後，在那一份的稽核紀錄記下來源。
pub fn mark_restored(dir: &Path, source: &Path) -> Result<()> {
    let name = source.file_name().unwrap_or_default().to_string_lossy();
    audit::record(dir, &Event { kind: "data", action: "由備份還原", target: &name, ..Default::default() })
}

/// 今天還沒有自動備份，就補一份，再把超過份數的舊自動備份刪掉。
pub fn daily(data: &Path, cfg: &Config) -> Result<Option<String>> {
    if !cfg.on("backup-daily") {
        return Ok(None);
    }
    let made = if saved_today(data)? { None } else { make(data, true, None, "")? };
    prune(data, cfg.backup_keep(), made.as_deref())?;
    Ok(made)
}
/// 只刪工作站自己存的自動備份，由最早建立的開始。剛建好的那一份一定留著。
/// 內容和登記時不同的不刪，可能是使用者把自己的檔案換成同一個名字。
/// 先把檔案移開再登記，登記沒成功就移回來，不會出現檔案不見卻查不到的情形。
fn prune(data: &Path, keep: usize, fresh: Option<&str>) -> Result<()> {
    let old: Vec<_> = list(data)?.into_iter().filter(|item| item.auto && Some(item.name.as_str()) != fresh).skip(keep.saturating_sub(usize::from(fresh.is_some()))).collect();
    for item in old {
        // 暫時移開的名字每次不同，不會蓋掉上次中斷時留下來的檔案。
        let (path, aside) = (folder(data).join(&item.name), folder(data).join(format!(".刪除中-{}-{}", crate::generation::round("manual").id, item.name)));
        let mut db = database::open(data)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // 拿到寫入權以後才核對，等待的時候檔案可能被換掉。沒有登記雜湊的認不出來，也不刪。
        let noted: Option<Note> = database::setting(&tx, &format!("{PREFIX}{}", item.name))?.and_then(|raw| serde_json::from_str(&raw).ok());
        if item.note.sha.is_empty() || noted.as_ref() != Some(&item.note) || read(data, &item.name).is_err() {
            continue;
        }
        tx.execute("DELETE FROM settings WHERE name=?", [format!("{PREFIX}{}", item.name)])?;
        audit::append(&tx, &Event { kind: "data", action: "刪除過期備份", target: &item.name, ..Default::default() })?;
        fs::rename(&path, &aside).map_err(io)?;
        // 移開以後再核對一次，核對的和要刪的才是同一個檔案。
        if !fs::read(&aside).is_ok_and(|bytes| sha(&bytes) == item.note.sha) {
            let _ = fs::rename(&aside, &path);
            continue;
        }
        if let Err(problem) = tx.commit() {
            let _ = fs::rename(&aside, &path);
            return Err(problem.into());
        }
        let _ = fs::remove_file(&aside);
    }
    Ok(())
}

/// 最近一份備份的建立時間。看建立的先後，不看哪個時間最晚，電腦時間調過才不會認錯。
pub fn latest_ms(items: &[Item]) -> Option<i64> {
    items.iter().filter(|item| item.note.result != "failed" && !item.swapped).max_by_key(|item| item.note.seq).and_then(|item| ISO8601::parse_any_ms(&item.note.at))
}
/// 超過一天沒有備份。時間在未來的，看不出多久以前做的，也算。
pub fn stale(items: &[Item], now_ms: i64) -> bool {
    latest_ms(items).is_none_or(|at| !(-5 * 60_000..=DAY).contains(&(now_ms - at)))
}
