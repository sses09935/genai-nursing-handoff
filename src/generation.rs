//! The worker is an isolated Rust process. Only built-in, projected synthetic
//! records enter it. The worker has no facility for tools, URLs or file output.
use crate::clinical::{source_token, Round};
use crate::engine::{AbortToken, DraftResult};
use crate::workflow::Workflow;
use crate::{isbar, CaseFixture, CaseState, SourceRecord, ISO8601};
use serde::Deserialize;
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

pub const MODEL: &str = "Microsoft/Phi-4-mini-instruct-Q4_K_M@88c002299140";
pub const HELD_PROMPT: &str = "ISBAR-TW-4.1";
pub const PREVIOUS_PROMPT: &str = "PHI-TW-1.1";
/// Keep the tested quotation contract for both teaching dialogues and P2.
pub const QUOTE_PROMPT: &str = "PHI-QUOTE-1.3";
pub const PROMPT: &str = QUOTE_PROMPT;
pub const DIALOGUE_PILOT: &str = "PHI-QUOTE-1.2";
pub const TEMPLATE: &str = "Rust-ISBAR-4.0";
pub const RULES: &str = "rules-4.0";
static INFERENCE: Mutex<()> = Mutex::new(());

pub fn round(engine: &str) -> Round {
    let (model, prompt) = match engine {
        "model" => (MODEL, PROMPT),
        "template" => (TEMPLATE, RULES),
        _ => ("", ""),
    };
    let mut rng = [0u8; 16];
    getrandom::fill(&mut rng).expect("OS random");
    Round {
        id: format!("{:032x}", u128::from_le_bytes(rng)),
        engine: engine.into(),
        model: model.into(),
        prompt: prompt.into(),
        started: ISO8601::now(),
        ..Default::default()
    }
}

pub fn model_dir(site: &Path) -> PathBuf {
    if let Some(dir) = std::env::var_os("HANDOFF_MODEL_DIR") {
        return dir.into();
    }
    let bundled = site.join("runtime/models/phi4-mini");
    if bundled.join("phi4-mini.gguf").is_file() {
        return bundled;
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home)
            .join("Library/Application Support/GenAI-Handoff/models/phi4-mini");
    }
    bundled
}
pub fn binary(site: &Path) -> PathBuf {
    let platform = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        other => other,
    };
    site.join("runtime")
        .join(format!("{platform}-{arch}"))
        .join(format!("handoff-inference{}", std::env::consts::EXE_SUFFIX))
}
pub fn ready(site: &Path) -> bool {
    let dir = model_dir(site);
    binary(site).is_file()
        && dir.join("phi4-mini.gguf").is_file()
        && dir.join("tokenizer.json").is_file()
}

pub fn template(fx: &CaseFixture, item: &CaseState, _: &AbortToken) -> DraftResult {
    let result = Workflow::drafting_input(fx.id, item)
        .and_then(|input| Workflow::compile_draft(fx, &input.sources));
    match result {
        Ok(draft) => DraftResult {
            draft,
            engine: "rust-template".into(),
            execution_id: Some(item.details.round.id.clone()),
            reason: None,
        },
        Err(e) => fallback(&e.message),
    }
}
fn fallback(msg: &str) -> DraftResult {
    DraftResult {
        draft: String::new(),
        engine: "manual-fallback".into(),
        reason: Some(msg.into()),
        execution_id: None,
    }
}

/// Only a single current-shift observation goes to the local worker.
pub const TEST_PROMPT: &str = "PHI-TW-1.0";
pub fn observation_prompt(observation: &str, version: &str) -> Option<String> {
    let instruction=match version{
        QUOTE_PROMPT=>"逐字引用校對。原句已有標點時，請逐字原樣輸出。只允許補標點或空白。保留口語、第一人稱、助詞、否定詞、每個數字及原書寫方式。不改寫、不做數字轉換。保留原來的繁體字，禁止繁簡轉換。只輸出原來這一行，不加引號或評語。",
        DIALOGUE_PILOT=>"逐字引用校對。原句已有標點時，請逐字原樣輸出。只允許補標點或空白。保留口語、第一人稱、助詞、否定詞、每個數字及原書寫方式。不改寫、不做數字轉換。只輸出原來這一行，不加引號或評語。",
        TEST_PROMPT=>"你是臺灣病房交班紀錄編輯。請將一筆虛構的本班病況整理成一句易讀的繁體中文，保留所有事件、時間、數字、單位、方向、否定與未完成事項。不可推測或補寫。只輸出該句。",
        PREVIOUS_PROMPT=>"只將以下台灣病房合成紀錄整理成一行可朗讀的交班短句。保留原文、繁體字、時間、數量、單位大小寫、人物、左右和每個否定詞。只能調整標點與空白。不添加稱謂、說明、判斷或處置。直接輸出紀錄。",
        _=>return None,
    };
    Some(format!(
        "<|system|>{instruction}<|end|><|user|>{observation}<|end|><|assistant|>"
    ))
}
fn observation(sources: &[SourceRecord]) -> Option<(&SourceRecord, &str)> {
    let src = sources.iter().find(|s| s.id.ends_with("-P2"))?;
    let field = src
        .fields
        .as_ref()?
        .iter()
        .find(|f| f.label == "本班病況")?;
    Some((src, field.text.trim()))
}
fn numbers(t: &str) -> Vec<&str> {
    t.split(|c: char| !c.is_ascii_digit())
        .filter(|v| !v.is_empty())
        .collect()
}
pub fn preserved_text(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '，' | '。' | '；' | '、'))
        .collect()
}

/// Quote-layout changes have their own gate. Ignoring punctuation entirely
/// would equate e.g. 「沒有，噁心」 and 「沒有噁心」. Existing clause breaks
/// stay in place. Only a comma after a complete time expression may be added.
pub(crate) fn safe_quote_layout(original: &str, output: &str) -> bool {
    fn normalized(text: &str) -> String {
        // A semicolon may stand in for a sentence stop, but not a list
        // separator. Keep all internal whitespace, including digit boundaries.
        text.trim().replace('；', "。")
    }
    let source = normalized(original);
    let proposed = normalized(output);
    if source.is_empty() || proposed.chars().any(char::is_control) {
        return false;
    }
    if source == proposed {
        return true;
    }
    // No migration or deletion of existing punctuation. For an insertion,
    // compare both sides, including any space after the original clock time.
    proposed.match_indices('，').any(|(at, _)| {
        let prefix = &proposed[..at];
        let tail = &proposed[at + '，'.len_utf8()..];
        let Some(rest) = source.strip_prefix(prefix) else {
            return false;
        };
        let clock = prefix.strip_prefix("截至 ").is_some_and(|s| {
            let bytes = s.as_bytes();
            bytes.len() == 5
                && bytes[2] == b':'
                && [bytes[0], bytes[1], bytes[3], bytes[4]]
                    .iter()
                    .all(u8::is_ascii_digit)
                && &bytes[..2] <= b"23"
                && &bytes[3..] <= b"59"
        });
        let anchor = matches!(prefix, "今天" | "現在" | "昨天" | "本班" | "上午" | "下午")
            || prefix.ends_with("的時候")
            || clock;
        anchor
            && rest.trim_start() == tail.trim_start()
            && tail.trim_start().starts_with(char::is_alphabetic)
    })
}
/// A literal check cannot adjudicate clinical equivalence.
pub fn assemble_observation(
    raw: &str,
    parts: &[String; 5],
    sources: &[SourceRecord],
) -> Result<String, &'static str> {
    let (note, original) = observation(sources).ok_or("缺少本班觀察來源")?;
    let output = raw.trim();
    if output.is_empty()
        || output.chars().count() > 220
        || output.lines().count() != 1
        || ["［", "］", "<", ">", "EVAL-", "DEMO-", "｜"]
            .iter()
            .any(|bad| output.contains(bad))
    {
        return Err("模型輸出非單筆本班觀察，請改為人工交班");
    }
    if numbers(original) != numbers(output)
        || [
            "mL", "分", "次", "未", "無", "待", "否認", "尚未", "沒有", "一杯", "一筆", "一次",
            "半碗", "左", "右",
        ]
        .iter()
        .any(|term| original.matches(term).count() != output.matches(term).count())
    {
        return Err("本班觀察的時間、數字、單位或否定詞與原文不同，請人工重核");
    }
    if output
        .chars()
        .any(|c| "护师药体与续记录边验饮".contains(c) && !original.contains(c))
    {
        return Err("本班觀察出現非原文用字，請人工重核");
    }
    // No clinical terms may be guessed or silently changed. Only layout and
    // sentence punctuation may differ; digits and measurement delimiters stay literal.
    if preserved_text(original) != preserved_text(output) {
        return Err("模型增減或更動了本班觀察的字詞，請比對原始紀錄並由人工整理");
    }
    if !safe_quote_layout(original, output) {
        return Err("模型更動了原句的斷句或間隔，請人工比對否定詞、時間及各項紀錄。");
    }
    let mut fields = parts.clone();
    let anchor = source_token(note);
    let mut lines = parts[1].lines().map(str::to_owned).collect::<Vec<_>>();
    if lines.iter().filter(|s| s.contains(&anchor)).count() != 1 {
        return Err("本班觀察找不到唯一的同欄來源");
    }
    let line = lines.iter_mut().find(|s| s.contains(&anchor)).unwrap();
    *line = format!("{} {}{}", note.time, output, anchor);
    fields[1] = lines.join("\n");
    Ok(isbar::serialize_owned(&fields))
}

#[derive(Deserialize)]
pub(crate) struct WorkerOutput {
    pub(crate) text: String,
    pub(crate) input_tokens: usize,
    pub(crate) output_tokens: usize,
    pub(crate) finished: bool,
}

pub(crate) fn infer(
    site: &Path,
    prompt: &str,
    token: &AbortToken,
) -> Result<WorkerOutput, &'static str> {
    let _guard = INFERENCE
        .try_lock()
        .map_err(|_| "另一床正在起草，請稍後重試")?;
    if !ready(site) {
        return Err("尚未安裝已核對的本機模型或推論程式");
    }
    let mut child = Command::new(binary(site))
        .arg(model_dir(site))
        .env("RAYON_NUM_THREADS", "5")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "無法啟動本機推論程式")?;
    let start = Instant::now();
    let mut input = child.stdin.take().ok_or("無法傳入合成來源")?;
    if input.write_all(prompt.as_bytes()).is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return Err("推論輸入中斷");
    }
    drop(input);
    loop {
        if token.is_aborted() || start.elapsed() >= Duration::from_secs(60) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if token.is_aborted() {
                "本次起草已取消"
            } else {
                "本機模型起草超過 60 秒"
            });
        }
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => std::thread::sleep(Duration::from_millis(30)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("本機推論程序中斷");
            }
        }
    }
    let out = child.wait_with_output().map_err(|_| "無法讀取推論輸出")?;
    if !out.status.success() {
        return Err("模型檔案驗證或本機推論失敗");
    }
    serde_json::from_slice(&out.stdout).map_err(|_| "無法讀取模型輸出")
}

pub fn model(
    site: &Path,
    fx: &CaseFixture,
    item: &CaseState,
    token: &AbortToken,
    run: &mut Round,
) -> DraftResult {
    let attempt = || -> Result<_, &'static str> {
        let env = Workflow::drafting_input(fx.id, item).map_err(|_| "來源與合成案例不符")?;
        let template = Workflow::compile_draft(fx, &env.sources).map_err(|_| "來源缺欄")?;
        let fields = isbar::parse(&template).ok_or("欄位格式不正確")?;
        Ok((fields, env.sources))
    };
    let (parts, sources) = match attempt() {
        Ok(v) => v,
        Err(msg) => return fallback(msg),
    };
    let Some((_, observed)) = observation(&sources) else {
        return fallback("本班觀察來源不完整");
    };
    run.model_input = match observation_prompt(observed, &run.prompt) {
        Some(prompt) => prompt,
        None => return fallback("非本版提示，不執行推論"),
    };
    let out = match infer(site, &run.model_input, token) {
        Ok(v) => v,
        Err(msg) => return fallback(msg),
    };
    run.input_tokens = out.input_tokens;
    run.output_tokens = out.output_tokens;
    run.raw = out.text;
    if !out.finished {
        return fallback("模型回答超過長度上限");
    }
    match assemble_observation(&run.raw, &parts, &sources) {
        Ok(draft) => DraftResult {
            draft,
            engine: "rust-model".into(),
            reason: None,
            execution_id: Some(run.id.clone()),
        },
        Err(msg) => fallback(msg),
    }
}
