//! No model download. All paths are isolated synthetic fixtures, including HOME.
//! The actual command-line verifier must not start a web service or alter the cache.
mod common;
use common::TempDir;
use handoff_core::voice_install;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn environment<'a>(cmd: &'a mut Command, base: &Path) -> &'a mut Command {
    cmd.env_clear()
        .current_dir(base)
        .env("HOME", base)
        .env("USERPROFILE", base)
        .env("TMPDIR", base)
        .env("TEMP", base)
        .env("TMP", base)
        .env("PATH", base.join("no-tools"))
        .env("HANDOFF_SITE_DIR", env!("CARGO_MANIFEST_DIR"))
        .env("HANDOFF_DATA_DIR", base.join("no-station"))
        .env("HANDOFF_MODEL_DIR", base.join("fake-phi-store"))
        .stdin(Stdio::null());
    if let Some(root) = env::var_os("SystemRoot") {
        cmd.env("SystemRoot", root);
    }
    cmd
}

fn verify_failure(d: &TempDir, target: &Path) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_handoff-station"));
    let result = environment(&mut cmd, d.path())
        .arg("--verify-speech")
        .arg("--no-browser")
        .env("HANDOFF_SPEECH_DIR", target)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(!d.path().join("no-station").exists());
    assert!(!String::from_utf8_lossy(&result.stdout).contains("已啟動"));
    String::from_utf8(result.stderr).unwrap()
}

#[test]
fn verify_missing_is_read_only_and_names_the_optional_download() {
    let d = TempDir::new("speech-absent");
    let dir = d.path().join("語音 模型").join("whisper-base");
    let msg = verify_failure(&d, &dir);
    for required in [
        "config.json",
        "tokenizer.json",
        "preprocessor_config.json",
        "generation_config.json",
        "model.safetensors",
        "README.md",
        "--install-speech",
    ] {
        assert!(msg.contains(required), "missing item {required}");
    }
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 0);
}

#[test]
fn verify_refuses_partial_empty_and_same_size_corrupt_files_without_replacement() {
    let d = TempDir::new("speech-integrity");
    let dir = d.path().join("whisper-base");
    fs::create_dir(&dir).unwrap();
    let path = dir.join("config.json");
    for size in [0usize, 31, 1983, 1984] {
        let original = vec![b'X'; size];
        fs::write(&path, &original).unwrap();
        let result = verify_failure(&d, &dir);
        assert!(result.contains("config.json"));
        assert!(result.contains(if size == 1983 { "SHA-256" } else { "大小" }));
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    }
}

#[test]
fn mistaken_phi_target_is_rejected_even_when_its_path_is_custom_or_empty() {
    let d = TempDir::new("speech-phi-guard");
    for name in ["phi4-mini", "fake-phi-store", "renamed"] {
        let p = d.path().join(name);
        if name == "renamed" {
            fs::create_dir(&p).unwrap();
            fs::write(p.join("phi4-mini.gguf"), b"sample").unwrap();
        }
        assert!(verify_failure(&d, &p).contains("Phi"));
        if name == "renamed" {
            assert_eq!(fs::read(p.join("phi4-mini.gguf")).unwrap(), b"sample");
            assert_eq!(fs::read_dir(&p).unwrap().count(), 1);
        } else {
            assert!(!p.exists());
        }
    }
}

#[test]
fn platform_defaults_and_test_override_are_independent_of_the_phi_directory() {
    const PROBE: &str = "HANDOFF_QA_SPEECH_LOCATION";
    if let Some(expected) = env::var_os(PROBE) {
        let site = env::current_dir().unwrap().join("app");
        assert_eq!(voice_install::dir(&site), PathBuf::from(expected));
        assert_ne!(
            voice_install::dir(&site),
            handoff_core::generation::model_dir(&site)
        );
        assert!(voice_install::verify_runtime(&site).is_err());
        return;
    }
    let d = TempDir::new("speech-dir");
    let root = d.path().canonicalize().unwrap();
    let default = if cfg!(target_os = "macos") {
        root.join("Library/Application Support/GenAI-Handoff/models/whisper-base")
    } else {
        root.join("app/runtime/models/whisper-base")
    };
    for custom in [false, true] {
        let mut cmd = Command::new(env::current_exe().unwrap());
        environment(&mut cmd, &root)
            .arg("--exact")
            .arg("platform_defaults_and_test_override_are_independent_of_the_phi_directory");
        if custom {
            let path = root.join("自訂 輸入模型");
            cmd.env(PROBE, &path).env("HANDOFF_SPEECH_DIR", &path);
        } else {
            cmd.env(PROBE, &default);
        }
        let result = cmd.output().unwrap();
        assert!(result.status.success());
        assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    }
}
