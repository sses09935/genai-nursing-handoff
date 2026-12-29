//! 本機句段轉寫。只載入特定版本的多語 Whisper-base，不連線，不接收參考答案。
//! handoff-transcribe <模型目錄> <一句.wav> [更多.wav ...]
use candle_core::{Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::whisper::{self as w, model::Whisper};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;
use tokenizers::Tokenizer;

type Error = Box<dyn std::error::Error + Send + Sync>;
type Result<T> = std::result::Result<T, Error>;
const MODEL: &str = "openai/whisper-base";
const REVISION: &str = "e37978b90ca9030d5170a5c07aadb050351a65bb";
const PROMPT: &str = " 繁體中文。";
const MAX_FILES: usize = 32;
const MAX_OUTPUT: usize = 224;
const MAX_WAV_BYTES: usize = 2 * w::N_SAMPLES + 65536;
const ARTIFACTS: [(&str, usize, &str); 5] = [
    (
        "config.json",
        1983,
        "a153c53883a6799b6f056b4a8d1a515c9926d03994682ba88a7616618d7da0c1",
    ),
    (
        "tokenizer.json",
        2480466,
        "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566",
    ),
    (
        "preprocessor_config.json",
        184990,
        "9b5cd03a36fbb8a627c64d98a5b5b126ead95a77720723944487311f0110b666",
    ),
    (
        "generation_config.json",
        3807,
        "444b3f636d2fff89dd9ecf549e2a085b61f7ff0fa0246d4628bac6a3b8cc9ba4",
    ),
    (
        "model.safetensors",
        290403936,
        "07cadb9f25677c8d50df603e66a98fbd842cce45047139baeb16e6219a1e807b",
    ),
];

fn sha(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn bounded_read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_file() || m.len() > limit as u64 {
        return Err("檔案類型或大小不符".into());
    }
    let mut out = Vec::with_capacity(m.len() as usize);
    fs::File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut out)?;
    if out.len() as u64 != m.len() {
        return Err("檔案讀取時已變更".into());
    }
    Ok(out)
}

fn artifact(dir: &Path, n: usize) -> Result<Vec<u8>> {
    let (name, size, hash) = ARTIFACTS[n];
    let bytes = bounded_read(&dir.join(name), size).map_err(|e| format!("無法讀取 {name}，{e}"))?;
    if bytes.len() != size || sha(&bytes) != hash {
        return Err(format!("{name} 的大小或 SHA-256 與固定模型版本不符").into());
    }
    Ok(bytes)
}

struct Clip {
    name: String,
    hash: String,
    samples: Vec<f32>,
}

fn u32_le(bytes: &[u8]) -> usize {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize
}

// WAV files can have LIST or other ancillary chunks between format and data.
// Only conventional little-endian 16-bit signed PCM is accepted.
fn read_pcm(bytes: &[u8]) -> Result<Vec<f32>> {
    if bytes.len() < 44
        || bytes.len() > MAX_WAV_BYTES
        || &bytes[..4] != b"RIFF"
        || &bytes[8..12] != b"WAVE"
        || u32_le(&bytes[4..8]) != bytes.len() - 8
    {
        return Err("請使用完整的 RIFF/WAVE 音檔".into());
    }
    let mut chunks = &bytes[12..];
    let mut fmt = false;
    let mut pcm = None;
    while !chunks.is_empty() {
        if chunks.len() < 8 {
            return Err("WAV 區段標頭不完整".into());
        }
        let sz = u32_le(&chunks[4..8]);
        let padded = sz + (sz & 1);
        if padded > chunks.len() - 8 {
            return Err("WAV 區段長度錯誤".into());
        }
        let data = &chunks[8..8 + sz];
        match &chunks[..4] {
            b"fmt " => {
                if fmt
                    || !(sz == 16 || sz == 18 && data[16..18] == [0, 0])
                    || data[0..4] != [1, 0, 1, 0]
                    || u32_le(&data[4..8]) != w::SAMPLE_RATE
                    || u32_le(&data[8..12]) != w::SAMPLE_RATE * 2
                    || data[12..16] != [2, 0, 16, 0]
                {
                    return Err("每段須為單聲道 16 kHz PCM16 WAV".into());
                }
                fmt = true;
            }
            b"data" => {
                if !fmt || pcm.is_some() || !sz.is_multiple_of(2) {
                    return Err("WAV 音訊區段不符合 PCM16 格式".into());
                }
                if !(w::SAMPLE_RATE / 5..=w::N_SAMPLES).contains(&(sz / 2)) {
                    return Err("每段音檔限 0.2 至 30 秒".into());
                }
                pcm = Some(data);
            }
            _ => {}
        }
        chunks = &chunks[8 + padded..];
    }
    let raw = pcm.ok_or("WAV 缺少音訊區段")?;
    let mut min = i16::MAX;
    let mut max = i16::MIN;
    let mut values = Vec::with_capacity(raw.len() / 2);
    for pair in raw.as_chunks::<2>().0 {
        let v = i16::from_le_bytes(*pair);
        min = min.min(v);
        max = max.max(v);
        values.push(f32::from(v) / 32768.);
    }
    if i32::from(max) - i32::from(min) < 32 {
        return Err("偵測到靜音或振幅過低，請人工確認".into());
    }
    Ok(values)
}

impl Clip {
    fn load(path: &Path) -> Result<Self> {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("音檔名稱無效")?
            .to_owned();
        let raw = bounded_read(path, MAX_WAV_BYTES)?;
        let samples = read_pcm(&raw)?;
        Ok(Self {
            name,
            hash: sha(&raw),
            samples,
        })
    }
}

fn filters(bytes: &[u8]) -> Result<Vec<f32>> {
    let data: Value = serde_json::from_slice(bytes)?;
    let matrix = data["mel_filters"].as_array().ok_or("缺少梅爾濾波器")?;
    let bins = w::N_FFT / 2 + 1;
    if data["sampling_rate"] != w::SAMPLE_RATE
        || data["n_fft"] != w::N_FFT
        || data["hop_length"] != w::HOP_LENGTH
        || matrix.len() != 80
    {
        return Err("語音前處理的取樣規格不符".into());
    }
    let mut weights = Vec::with_capacity(80 * bins);
    for band in matrix {
        let row = band
            .as_array()
            .filter(|r| r.len() == bins)
            .ok_or("梅爾濾波器維度不符")?;
        for (i, f) in row.iter().enumerate() {
            let v = f.as_f64().ok_or("濾波係數不符")? as f32;
            // Candle 0.11.1 folds both halves of the power spectrum. The HF
            // filters expect one-sided STFT powers, so do not count them twice.
            weights.push(if i == 0 || i == bins - 1 { v } else { v * 0.5 });
        }
    }
    Ok(weights)
}

fn features(cfg: &w::Config, samples: &[f32], mf: &[f32]) -> Result<Tensor> {
    // Center the first analysis window on sample zero with reflection padding.
    // pcm_to_mel supplies the remaining zero padding. Restrict *each band*
    // to the first 3000 frames, including for clips longer than 15 seconds.
    let left = w::N_FFT / 2;
    let mut aligned = Vec::with_capacity(samples.len() + left);
    aligned.extend(samples[1..=left].iter().rev().copied());
    aligned.extend_from_slice(samples);
    let mel = w::audio::pcm_to_mel(cfg, &aligned, mf);
    let bins = cfg.num_mel_bins;
    let frames = mel.len() / bins;
    if frames < w::N_FRAMES {
        return Err("語音前處理長度不足".into());
    }
    Ok(Tensor::from_vec(mel, (1, bins, frames), &Device::Cpu)?
        .narrow(2, 0, w::N_FRAMES)?
        .contiguous()?)
}

struct Engine {
    model: Whisper,
    tokenizer: Tokenizer,
    mf: Vec<f32>,
    prefix: Vec<u32>,
    suppress: Vec<usize>,
    begin_suppress: Vec<usize>,
    eot: usize,
}

fn ids(data: &Value, key: &str) -> Result<Vec<usize>> {
    Ok(serde_json::from_value(data[key].clone())?)
}

impl Engine {
    fn load(dir: &Path) -> Result<Self> {
        let cfg: w::Config = serde_json::from_slice(&artifact(dir, 0)?)?;
        let tokenizer = Tokenizer::from_bytes(artifact(dir, 1)?)?;
        let mf = filters(&artifact(dir, 2)?)?;
        let gen: Value = serde_json::from_slice(&artifact(dir, 3)?)?;
        let token = |s: &str| -> Result<u32> {
            tokenizer
                .token_to_id(s)
                .ok_or_else(|| format!("缺少語音控制詞 {s}").into())
        };
        let eot = token(w::EOT_TOKEN)?;
        let mut prefix = vec![token("<|startofprev|>")?];
        prefix.extend_from_slice(tokenizer.encode(PROMPT, false)?.get_ids());
        let init = [
            token(w::SOT_TOKEN)?,
            token("<|zh|>")?,
            token(w::TRANSCRIBE_TOKEN)?,
            token(w::NO_TIMESTAMPS_TOKEN)?,
        ];
        prefix.extend_from_slice(&init);
        if cfg.num_mel_bins != 80
            || cfg.max_target_positions < prefix.len() + MAX_OUTPUT
            || gen["lang_to_id"]["<|zh|>"] != init[1]
            || gen["eos_token_id"] != eot
            || gen["no_timestamps_token_id"] != init[3]
            || gen["task_to_id"]["transcribe"] != init[2]
        {
            return Err("模型與轉寫控制詞不相容".into());
        }
        let suppress = ids(&gen, "suppress_tokens")?;
        let begin_suppress = ids(&gen, "begin_suppress_tokens")?;
        let weights = artifact(dir, 4)?;
        let vb = VarBuilder::from_slice_safetensors(&weights, w::DTYPE, &Device::Cpu)?;
        let model = Whisper::load(&vb, cfg)?;
        Ok(Self {
            model,
            tokenizer,
            mf,
            prefix,
            suppress,
            begin_suppress,
            eot: eot as usize,
        })
    }

    fn transcribe(&mut self, clip: &Clip, index: usize) -> Result<Value> {
        let start = Instant::now();
        self.model.reset_kv_cache();
        let mel = features(&self.model.config, &clip.samples, &self.mf)?;
        let encoded = self.model.encoder.forward(&mel, true)?;
        let mut tokens = self.prefix.clone();
        let mut status = "limit";
        for i in 0..MAX_OUTPUT {
            let input = Tensor::new(tokens.as_slice(), &Device::Cpu)?.unsqueeze(0)?;
            let hidden = self.model.decoder.forward(&input, &encoded, i == 0)?;
            let last = hidden.narrow(1, tokens.len() - 1, 1)?.contiguous()?;
            let mut scores = self
                .model
                .decoder
                .final_linear(&last)?
                .flatten_all()?
                .to_vec1::<f32>()?;
            // IDs after end-of-text are control or timestamp tokens.
            scores.truncate(self.eot + 1);
            for &n in self
                .suppress
                .iter()
                .chain(self.begin_suppress.iter().filter(|_| i == 0))
            {
                if let Some(v) = scores.get_mut(n) {
                    *v = f32::NEG_INFINITY;
                }
            }
            let next = scores
                .iter()
                .enumerate()
                .filter(|(_, v)| v.is_finite())
                .max_by(|a, b| a.1.total_cmp(b.1))
                .ok_or("模型未產生可讀文字")?
                .0;
            if next == self.eot {
                status = "transcribed";
                break;
            }
            tokens.push(next as u32);
            let generated = &tokens[self.prefix.len()..];
            if repeated(generated) {
                status = "repetition";
                break;
            }
        }
        let generated = &tokens[self.prefix.len()..];
        let text = self.tokenizer.decode(generated, true)?;
        if text.trim().is_empty() {
            status = "empty";
        }
        if text.trim() == PROMPT.trim() {
            status = "prompt_echo";
        }
        Ok(
            json!({"index":index,"file":clip.name,"audio_sha256":clip.hash,
                  "seconds":clip.samples.len() as f64/w::SAMPLE_RATE as f64,
                  "elapsed_ms":start.elapsed().as_millis(),"text":text,"status":status,
                  "needs_review":true,"tokens":generated.len()}),
        )
    }
}

fn repeated(s: &[u32]) -> bool {
    (1..=12).any(|n| {
        s.len() >= n * 5
            && s[s.len() - n * 5..]
                .chunks_exact(n)
                .all(|t| t == &s[s.len() - n..])
    })
}

fn run() -> Result<()> {
    let start = Instant::now();
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let dir = args
        .next()
        .ok_or("請指定模型目錄與一個以上的合成語音 WAV 檔")?;
    let files: Vec<_> = args.take(MAX_FILES + 1).collect();
    if files.is_empty() || files.len() > MAX_FILES {
        return Err("每次須提供 1 至 32 段合成音檔".into());
    }
    let mut clips = Vec::new();
    for (i, path) in files.iter().enumerate() {
        clips.push(Clip::load(path).map_err(|e| format!("第 {} 段音檔無法讀取，{e}", i + 1))?);
    }
    let before_load = Instant::now();
    let mut engine = Engine::load(&dir)?;
    let load_ms = before_load.elapsed().as_millis();
    let mut segments = Vec::new();
    for (i, clip) in clips.iter().enumerate() {
        segments.push(engine.transcribe(clip, i + 1)?);
    }
    let hashes: serde_json::Map<String, Value> = ARTIFACTS
        .iter()
        .map(|(name, _, hash)| (name.to_string(), json!(hash)))
        .collect();
    println!(
        "{}",
        json!({"model":MODEL,"revision":REVISION,"file_sha256":hashes,
        "language":"zh","prompt":PROMPT,"device":"cpu","decoder":"greedy","timestamps":false,
        "load_ms":load_ms,"segments":segments,"elapsed_ms":start.elapsed().as_millis()})
    );
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("handoff-transcribe: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(n: usize) -> Vec<u8> {
        let mut clip =
            b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0"
                .to_vec();
        // A real WAVE may include a padded odd-length ancillary chunk.
        clip.extend_from_slice(b"LIST\x03\0\0\0ABC\0data");
        clip.extend_from_slice(&(2 * n as u32).to_le_bytes());
        for k in 0..n {
            clip.extend_from_slice(&(if k % 2 == 0 { i16::MAX } else { i16::MIN }).to_le_bytes());
        }
        resize(&mut clip);
        clip
    }
    fn resize(clip: &mut [u8]) {
        let len = (clip.len() - 8) as u32;
        clip[4..8].copy_from_slice(&len.to_le_bytes());
    }

    #[test]
    fn mono_pcm_and_padding() {
        let clip = wav(16000);
        let decoded = read_pcm(&clip).unwrap();
        assert_eq!(decoded.len(), 16000);
        assert_eq!(decoded[0], 32767. / 32768.);
        assert_eq!(decoded[1], -1.);
    }
    #[test]
    fn rejects_unsupported_formats() {
        for (i, val) in [
            (0, 0),
            (8, 0),
            (20, 3),
            (22, 2),
            (24, 0),
            (28, 2),
            (32, 4),
            (34, 8),
        ] {
            let mut b = wav(8000);
            b[i] = val;
            assert!(read_pcm(&b).is_err(), "invalid byte {i}");
        }
    }
    #[test]
    fn rejects_truncated_or_duplicated_chunks() {
        let mut b = wav(8000);
        for len in [0, 4, 11, 35, 44, 51, b.len() - 1] {
            assert!(read_pcm(&b[..len]).is_err());
        }
        b.extend_from_slice(b"data\0\0\0\0");
        resize(&mut b);
        assert!(read_pcm(&b).is_err());
        b[48..52].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(read_pcm(&b).is_err());
    }
    #[test]
    fn rejects_constant_signals_and_duration_outliers() {
        let mut b = wav(8000);
        b[56..].fill(0);
        assert!(read_pcm(&b).is_err());
        assert!(read_pcm(&wav(3199)).is_err());
        assert!(read_pcm(&wav(w::N_SAMPLES + 1)).is_err());
    }
    #[test]
    fn guards_repetitive_decoding() {
        assert!(!repeated(&[1, 2, 1, 2, 1, 2]));
        assert!(repeated(&[1, 2, 1, 2, 1, 2, 1, 2, 1, 2]));
        assert!(repeated(&[42, 42, 42, 42, 42]));
    }
}
