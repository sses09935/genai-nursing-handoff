//! Fixed, synthetic clips only. Playback requires the exact original file.
//! The transcriber sees a model directory and one WAV, never a reference.
use crate::{generation, golden, voice_install};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

const ORIGINAL: &[u8] = include_bytes!("../evidence/week15/audio.json");
const DIGEST: &str = "4b05d969391fe1df671df6bbd9fc9f47ca14657a0c192189d94f6696324998d1";
const INPUT: &str = include_str!("../evidence/week15/input.json");
pub const IDS: [&str; 6] = ["T01", "T02", "T03", "T04", "T05", "T06"];
const CLIPS: [(&str, &str, &str, &str); 6] = [
    (
        "G09",
        "U1",
        "病人陳述",
        "有沒有漏掉否定字？即使這句字面相符，也不能代替下一句的回答。",
    ),
    (
        "G09",
        "U2",
        "護理師提問",
        "核對「頭暈」和問句語氣。病人沒有回答，頭暈狀況仍待確認。",
    ),
    (
        "G01",
        "U1",
        "病人陳述",
        "核對深呼吸、右胸與不喘。身體部位與左右側要回到腳本逐字確認。",
    ),
    (
        "G01",
        "U2",
        "護理觀察",
        "分開核對檢查已做完與正式報告還沒回來。不可由辨識原文推斷報告已回。",
    ),
    (
        "G01",
        "U3",
        "醫師交代",
        "詞序有變化，請核對這是交代確認報告的進度，沒有回報結果。",
    ),
    (
        "G10",
        "U1",
        "病人陳述",
        "把六百轉成 600 會被字面檢查標出。請逐一核對數量與單位，和數值真的改變分開判斷。",
    ),
];
static ACTIVE: Mutex<()> = Mutex::new(());
type Result<T> = std::result::Result<T, &'static str>;

fn plain(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !"。，、！？；：,.!?;:".contains(*c))
        .collect()
}
fn equal(a: &str, b: &str) -> bool {
    // Punctuation inside a quantity is significant.
    fn normalized(s: &str) -> String {
        let cs: Vec<_> = s.chars().collect();
        let mut out = String::new();
        for (i, ch) in cs.iter().enumerate() {
            let numeric =
                i > 0 && cs[i - 1].is_numeric() && cs.get(i + 1).is_some_and(|c| c.is_numeric());
            if (numeric && ".,，:：".contains(*ch))
                || (!ch.is_whitespace() && !"。，、！？；：,.!?;:".contains(*ch))
            {
                out.push(*ch)
            }
        }
        out
    }
    !plain(a).is_empty() && normalized(a) == normalized(b)
}
fn digest(src: &[u8]) -> String {
    format!("{:x}", Sha256::digest(src))
}
fn batch_valid(doc: &Value) -> bool {
    doc["model"] == voice_install::MODEL
        && doc["revision"] == voice_install::REVISION
        && doc["language"] == "zh"
        && doc["device"] == "cpu"
        && doc["decoder"] == "greedy"
        && doc["elapsed_ms"].as_u64().is_some()
        && doc["load_ms"].as_u64().is_some()
}
pub fn evidence() -> Result<Value> {
    if digest(ORIGINAL) != DIGEST {
        return Err("首測原件雜湊不符");
    }
    let mut doc: Value = serde_json::from_slice(ORIGINAL).map_err(|_| "無法讀取語音首測紀錄")?;
    let data: Value = serde_json::from_str(INPUT).map_err(|_| "無法讀取合成腳本")?;
    let cards = data["cards"].as_array().ok_or("無合成腳本")?;
    if !batch_valid(&doc) {
        return Err("辨識版本不符");
    }
    let rows = doc["segments"].as_array_mut().ok_or("無首測明細")?;
    if rows.len() != IDS.len() {
        return Err("首測明細數量不符");
    }
    let mut total = 0;
    for (i, r) in rows.iter_mut().enumerate() {
        let (cid, uid, kind, review) = CLIPS[i];
        let t = cards
            .iter()
            .find(|c| c["id"] == cid)
            .and_then(|c| c["turns"].as_array())
            .and_then(|a| a.iter().find(|u| u["id"] == uid))
            .ok_or("合成語音和腳本無法對上")?;
        if r["file"] != format!("{}.wav", IDS[i])
            || r["index"] != i + 1
            || r["status"] != "transcribed"
            || r["needs_review"] != true
            || r["audio_sha256"].as_str().is_none_or(|v| v.len() != 64)
        {
            return Err("缺少已驗證的轉寫或音檔識別");
        }
        let ok = equal(
            t["text"].as_str().ok_or("缺少對照腳本")?,
            r["text"].as_str().ok_or("缺少辨識結果")?,
        );
        total += usize::from(ok);
        r["id"] = json!(IDS[i]);
        r["card"] = json!(cid);
        // 題卡和這兩床情境相同，句子不同。讓語音頁可以接到該床練習逐句核對。
        r["bed"] = json!(match cid {
            "G01" => "EVAL-01",
            "G10" => "EVAL-10",
            _ => "",
        });
        r["turn"] = json!(uid);
        r["kind"] = json!(kind);
        r["role"] = t["role"].clone();
        r["reference"] = t["text"].clone();
        r["matched"] = json!(ok);
        r["review"] = json!(review);
    }
    let effects = golden::speech_effects(rows).map_err(|_| "語音來源無法回查")?;
    doc["effects"] = effects;
    doc["matched"] = json!(total);
    doc["ready"] = json!(false);
    Ok(doc)
}
fn folder(site: &Path) -> PathBuf {
    if let Some(dir) = env::var_os("HANDOFF_TEACHING_AUDIO").filter(|s| !s.is_empty()) {
        return PathBuf::from(dir);
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = env::var_os("HOME").filter(|s| !s.is_empty()) {
        return PathBuf::from(home)
            .join("Library/Application Support/GenAI-Handoff/training-audio/week15-v1");
    }
    site.join("runtime/training-audio/week15-v1")
}
fn binary(site: &Path) -> PathBuf {
    generation::binary(site)
        .with_file_name(format!("handoff-transcribe{}", env::consts::EXE_SUFFIX))
}
fn wav(site: &Path, r: &Value) -> Option<(PathBuf, Vec<u8>)> {
    let id = r["id"].as_str().filter(|id| IDS.contains(id))?;
    let dir = folder(site);
    if !dir.is_absolute() || !fs::symlink_metadata(&dir).ok()?.is_dir() {
        return None;
    }
    let path = dir.join(format!("{id}.wav"));
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || !(44..=256_000).contains(&meta.len()) {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    if digest(&bytes) != r["audio_sha256"].as_str()? {
        return None;
    }
    Some((path, bytes))
}
fn data_uri(bytes: &[u8]) -> String {
    const B: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(22 + bytes.len().div_ceil(3) * 4);
    s.push_str("data:audio/wav;base64,");
    for c in bytes.chunks(3) {
        let a = c[0] as usize;
        let b = c.get(1).copied().unwrap_or_default() as usize;
        let d = c.get(2).copied().unwrap_or_default() as usize;
        s.push(B[a >> 2] as char);
        s.push(B[((a & 3) << 4) | (b >> 4)] as char);
        s.push(if c.len() >= 2 {
            B[((b & 15) << 2) | (d >> 6)] as char
        } else {
            '='
        });
        s.push(if c.len() == 3 { B[d & 63] as char } else { '=' });
    }
    s
}
pub(crate) fn view(site: &Path) -> Result<Value> {
    let mut doc = evidence()?;
    let mut present = false;
    for r in doc["segments"].as_array_mut().ok_or("缺少明細")? {
        if let Some((_, b)) = wav(site, r) {
            r["audio_src"] = json!(data_uri(&b));
            present = true;
        }
    }
    doc["ready"] =
        json!(present && binary(site).is_file() && voice_install::verify_runtime(site).is_ok());
    Ok(doc)
}
pub fn retry(site: &Path, id: &str) -> Result<Value> {
    let _guard = ACTIVE
        .try_lock()
        .map_err(|_| "另一段正在辨識，請稍後再試。")?;
    let doc = evidence()?;
    let row = doc["segments"]
        .as_array()
        .and_then(|a| a.iter().find(|r| r["id"] == id))
        .ok_or("僅能使用固定的合成音檔。")?;
    let (path, _) = wav(site, row).ok_or("缺少這份示範音檔，或檔案與首測不同。")?;
    voice_install::verify_runtime(site).map_err(|_| "辨識模型未安裝或雜湊不符。")?;
    let mut proc = Command::new(binary(site))
        .arg(voice_install::dir(site))
        .arg(path)
        .env("RAYON_NUM_THREADS", "4")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "找不到本機辨識程式。")?;
    let start = Instant::now();
    loop {
        match proc.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < Duration::from_secs(60) => {
                thread::sleep(Duration::from_millis(25))
            }
            _ => {
                let _ = proc.kill();
                let _ = proc.wait();
                return Err("辨識未能在 60 秒內完成，未採用結果。");
            }
        }
    }
    let done = proc.wait_with_output().map_err(|_| "無法取得本次輸出。")?;
    if !done.status.success() || done.stdout.len() > 32_768 {
        return Err("本機辨識未完成。");
    }
    let now: Value = serde_json::from_slice(&done.stdout).map_err(|_| "辨識輸出無法驗證。")?;
    let r = &now["segments"][0];
    if !batch_valid(&now)
        || now["file_sha256"] != doc["file_sha256"]
        || now["prompt"] != doc["prompt"]
        || now["segments"].as_array().is_none_or(|a| a.len() != 1)
        || r["file"] != row["file"]
        || r["audio_sha256"] != row["audio_sha256"]
        || r["needs_review"] != true
        || r["status"] != "transcribed"
    {
        return Err("這次的模型、音檔或轉寫狀態無法核對。");
    }
    let mut out = r.clone();
    let matched = equal(
        row["reference"].as_str().ok_or("缺腳本")?,
        r["text"].as_str().ok_or("缺轉寫")?,
    );
    for key in ["id", "role", "reference", "card", "turn"] {
        out[key] = row[key].clone()
    }
    out["matched"] = json!(matched);
    out["batch_ms"] = now["elapsed_ms"].clone();
    out["load_ms"] = now["load_ms"].clone();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decimal_and_quantity_changes_remain_visible() {
        assert!(equal("我昨晚沒睡好。", " 我 昨晚沒睡好"));
        for (a, b) in [
            ("6.0", "60"),
            ("六百", "600"),
            ("未回", "已回"),
            ("右", "左"),
            ("繁體", "繁体"),
            ("", "。"),
            ("14:30", "1430"),
        ] {
            assert!(!equal(a, b))
        }
    }
    #[test]
    fn padding_does_not_change_a_sample() {
        for (i, j) in [
            (b"f".as_slice(), "Zg=="),
            (b"fo".as_slice(), "Zm8="),
            (b"foo".as_slice(), "Zm9v"),
        ] {
            assert_eq!(data_uri(i), format!("data:audio/wav;base64,{j}"));
        }
    }
    #[test]
    fn speech_input_and_summary_are_not_the_same_observation() {
        let d = evidence().unwrap();
        assert_eq!(d["matched"], 1);
        assert_eq!(d["effects"][0]["known"], "");
        assert_eq!(d["effects"][0]["pending"].as_array().unwrap().len(), 3);
        assert!(d["effects"][1]["known"]
            .as_str()
            .unwrap()
            .contains("沒睡好"));
        assert!(!d["effects"][1]["corrected"]
            .as_str()
            .unwrap()
            .contains("頭暈"));
        assert!(!d["effects"][1]["outstanding"]
            .as_array()
            .unwrap()
            .is_empty());
        assert!(!d.to_string().contains("base64,"));
    }
}
