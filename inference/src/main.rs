//! Short-lived local worker. Receives only a projection of the synthetic case.
//! Model files stay on disk and are verified before Candle parses their contents.
mod phi4;
use candle_core::quantized::gguf_file;

use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read, Seek};
use std::path::PathBuf;
use std::time::Instant;
use tokenizers::Tokenizer;

type Error = Box<dyn std::error::Error + Send + Sync>;
const WEIGHTS: &str = "88c00229914083cd112853aab84ed51b87bdf6b9ce42f532d8c85c7c63b1730a";
const VOCAB: &str = "382cc235b56c725945e149cc25f191da667c836655efd0857b004320e90e91ea";

fn checked(path: PathBuf, expected: &str) -> Result<File, Error> {
    let mut file = File::open(path)?;
    let mut digest = Sha256::new();
    io::copy(&mut file, &mut digest)?;
    if format!("{:x}", digest.finalize()) != expected {
        return Err("模型檔案驗證失敗，請核對安裝版本。".into());
    }
    file.rewind()?;
    Ok(file)
}

fn main() -> Result<(), Error> {
    let start = Instant::now();
    let dir = PathBuf::from(std::env::args_os().nth(1).ok_or("缺少模型目錄")?);
    let mut prompt = String::new();
    io::stdin().take(60_001).read_to_string(&mut prompt)?;
    if prompt.is_empty() || prompt.len() > 60_000 {
        return Err("輸入長度異常".into());
    }
    let mut vocab = Vec::new();
    checked(dir.join("tokenizer.json"), VOCAB)?.read_to_end(&mut vocab)?;
    let tokenizer = Tokenizer::from_bytes(vocab)?;
    let ids = tokenizer.encode(prompt.as_str(), false)?.get_ids().to_vec();
    if ids.is_empty() || ids.len() > phi4::LIMIT - 112 {
        return Err("輸入超過本機測試上限".into());
    }
    let mut file = checked(dir.join("phi4-mini.gguf"), WEIGHTS)?;
    let content = gguf_file::Content::read(&mut file)?;
    let mut model = phi4::Decoder::open(content, &mut file)?;
    let mut generated = Vec::new();
    let mut logits = model.next(&mut file, &ids)?;
    let mut finished = false;
    for _ in 0..112 {
        let token = logits.argmax(1)?.to_vec1::<u32>()?[0];
        if matches!(token, 199999 | 200020) {
            finished = true;
            break;
        }
        generated.push(token);
        logits = model.next(&mut file, &[token])?;
    }
    println!(
        "{}",
        json!({
            "text": tokenizer.decode(&generated, true)?,
            "input_tokens": ids.len(), "output_tokens": generated.len(),
            "elapsed_ms": start.elapsed().as_millis(), "finished": finished
        })
    );
    Ok(())
}
