//! Optional, explicit local model installation. The station never downloads
//! anything when browsing cases, scoring work or generating a handover.
use crate::generation;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io,
    path::Path,
    process::Command,
};

/// 起草模型檔的指紋，下載和驗證都用這一個值。
pub const MODEL_SHA: &str = "88c00229914083cd112853aab84ed51b87bdf6b9ce42f532d8c85c7c63b1730a";
const FILES:[(&str,&str,&str);2]=[
    ("phi4-mini.gguf",MODEL_SHA,
    "https://huggingface.co/unsloth/Phi-4-mini-instruct-GGUF/resolve/78eb92a46fc37e6b524df991ed9aca9bc6aa7b80/Phi-4-mini-instruct-Q4_K_M.gguf"),
    ("tokenizer.json","382cc235b56c725945e149cc25f191da667c836655efd0857b004320e90e91ea",
    "https://huggingface.co/microsoft/Phi-4-mini-instruct/resolve/cfbefacb99257ffa30c83adab238a50856ac3083/tokenizer.json"),
];

fn verified(file: &Path, hash: &str) -> io::Result<bool> {
    let mut reader = File::open(file)?;
    let mut sum = Sha256::new();
    io::copy(&mut reader, &mut sum)?;
    Ok(format!("{:x}", sum.finalize()) == hash)
}
pub fn install(site: &Path, check_only: bool) -> io::Result<()> {
    let dest = generation::model_dir(site);
    if FILES
        .iter()
        .all(|(name, hash, _)| verified(&dest.join(name), hash).unwrap_or(false))
    {
        println!("已核對模型與詞表。{}", dest.display());
        return Ok(());
    }
    if check_only {
        return Err(io::Error::other("模型尚未就緒，請核對資料夾與檔案版本。"));
    }
    if dest.exists() {
        return Err(io::Error::other(
            "目標已有其他檔案，已保留原內容。請指定新的 HANDOFF_MODEL_DIR。",
        ));
    }
    let parent = dest
        .parent()
        .ok_or_else(|| io::Error::other("請設定完整資料夾路徑。"))?;
    fs::create_dir_all(parent)?;
    let work = parent.join(format!(
        ".handoff-download-{}",
        generation::round("manual").id
    ));
    fs::create_dir(&work)?;
    let result = (|| {
        for (name, hash, url) in FILES {
            let path = work.join(name);
            println!("下載 {name} …");
            #[cfg(windows)]
            let curl = std::path::PathBuf::from(
                std::env::var_os("SystemRoot")
                    .ok_or_else(|| io::Error::other("缺少 Windows 系統目錄"))?,
            )
            .join("System32/curl.exe");
            #[cfg(not(windows))]
            let curl = "/usr/bin/curl";
            let status = Command::new(curl)
                .args([
                    "-q",
                    "--fail",
                    "--location",
                    "--proto",
                    "=https",
                    "--proto-redir",
                    "=https",
                    "--retry",
                    "2",
                    "--connect-timeout",
                    "20",
                    "--output",
                ])
                .arg(&path)
                .arg(url)
                .status()?;
            if !status.success() || !verified(&path, hash)? {
                return Err(io::Error::other("下載或版本驗證失敗，請確認網路後重試。"));
            }
        }
        fs::copy(
            site.join("模型授權.txt"),
            work.join("Microsoft-Phi-LICENSE.txt"),
        )?;
        fs::rename(&work, &dest)?;
        println!("已安裝至 {}", dest.display());
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&work);
    }
    result
}

// The public evidence and model prompts are tied to the same frozen ten cases.
// Check the portable folder before creating a database or opening any state.
pub fn verify_site(site: &Path) -> io::Result<()> {
    const CASES: &str = "GenAI護理交接班系統_十個合成評估案例.json";
    let evidence: serde_json::Value =
        serde_json::from_str(include_str!("../evidence/本機模型十例_試跑紀錄.json"))
            .map_err(|_| io::Error::other("內建評估版本不完整。"))?;
    let hash = evidence["source_sha256"]
        .as_str()
        .ok_or_else(|| io::Error::other("缺少合成案例版本。"))?;
    if !verified(&site.join(CASES), hash).unwrap_or(false) {
        return Err(io::Error::other(
            "找不到與本版相符的十床合成案例，請將分享版完整解壓到另一個資料夾。原有資料不會清除。",
        ));
    }
    for asset in [
        "enhance.js",
        "handoff_web.js",
        "handoff_web_bg.wasm",
        "station.css",
    ] {
        if !site
            .join(asset)
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0)
        {
            return Err(io::Error::other(format!(
                "缺少介面檔 {asset}，請檢查是否已完整解壓。"
            )));
        }
    }
    Ok(())
}
