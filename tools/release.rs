//! Standalone macOS builder and portable-package verifier. Rebuild using rustc, no crates.
use std::{
    collections::HashSet,
    env,
    error::Error,
    ffi::{CString, OsString},
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Component, Path, PathBuf},
    process::{self, Command, ExitCode},
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const PRODUCT: &str = "GenAI護理交接班系統";
const MAC: &str = "aarch64-apple-darwin";
const WIN: &str = "x86_64-pc-windows-gnu";
const WASM: &str = "wasm32-unknown-unknown";
const RELEASE: &str = "runtime/darwin-arm64/handoff-release";
const TOMLS: [&str; 3] = ["Cargo.toml", "web/Cargo.toml", "inference/Cargo.toml"];
const NATIVE_BINS: [(&str, &str); 3] = [
    (TOMLS[0], "handoff-station"),
    (TOMLS[2], "handoff-inference"),
    (TOMLS[2], "handoff-transcribe"),
];

// Only these paths may be packaged. No directory walks or user-provided patterns.
const FILES: &[&str] = &[
    "office.css",
    "src/office/accounts.rs",
    "src/office/audit.rs",
    "src/office/backups.rs",
    "src/office/config.rs",
    "src/office/health.rs",
    "src/office/incidents.rs",
    "src/office/notices.rs",
    "src/office/reviews.rs",
    "src/office/routes.rs",
    "src/office/routine.rs",
    "src/office/tickets.rs",
    "src/office/usage.rs",
    "src/office.rs",
    "src/render/office.rs",
    "src/render/office/accounts.rs",
    "src/render/office/ai.rs",
    "src/render/office/data.rs",
    "src/render/office/downtime.rs",
    "src/render/office/drafts.rs",
    "src/render/office/home.rs",
    "src/render/office/incidents.rs",
    "src/render/office/log.rs",
    "src/render/office/messages.rs",
    "src/render/office/system.rs",
    "tests/incidents.rs",
    "tests/office.rs",
    "tests/office_bugs.rs",
    "tests/office_pages.rs",
    "tests/office_pages/access.rs",
    "tests/office_pages/invalid.rs",
    "tests/office_pages/inventory.rs",
    "tests/office_pages/log.rs",
    "tests/office_pages/operations.rs",
    "tests/office_pages/policy.rs",
    "tests/round2.rs",
    "tests/round3.rs",
    "tests/round4.rs",
    "tests/round5.rs",
    "tests/round6.rs",
    "tests/text_limits.rs",
    "src/clinical/critical.rs",
    "src/clinical/reason.rs",
    "src/golden/challenges.rs",
    "src/governance/recheck.rs",
    "src/questions.rs",
    "src/safety.rs",
    "src/safety/batch.rs",
    "src/safety/drill.rs",
    "src/safety/drill/tests.rs",
    "src/safety/human.rs",
    "src/safety/register.rs",
    "src/safety/value.rs",
    "src/safety/value/metrics.rs",
    "src/safety/value/plan.rs",
    "src/safety/value/tests.rs",
    "tests/continuity430.rs",
    "tests/critical430.rs",
    "tests/incident430.rs",
    "tests/llm430.rs",
    "tests/questions430.rs",
    "tests/safety430.rs",
    "evidence/week16/report.json",
    "Cargo.toml",
    "Cargo.lock",
    "src/assessment.rs",
    "src/audio.rs",
    "src/audio/routes.rs",
    "src/backup.rs",
    "src/clinical.rs",
    "src/database.rs",
    "src/database/recovery.rs",
    "src/engine.rs",
    "src/eval.rs",
    "src/generation.rs",
    "src/golden.rs",
    "src/golden/http.rs",
    "src/golden/scoring.rs",
    "src/golden/trials.rs",
    "src/golden/tests.rs",
    "src/governance.rs",
    "src/install.rs",
    "src/intake.rs",
    "src/intake/routes.rs",
    "src/intake/scripts.rs",
    "src/isbar.rs",
    "src/json.rs",
    "src/lib.rs",
    "src/main.rs",
    "src/render.rs",
    "src/reports.rs",
    "src/voice_install.rs",
    "src/workflow.rs",
    "src/bin/handoff_bench.rs",
    "src/render/admin.rs",
    "src/render/desk.rs",
    "src/render/quality.rs",
    "src/render/triage.rs",
    "src/render/audio.rs",
    "src/render/audio/contrast.rs",
    "src/render/audio/tests.rs",
    "src/render/bed.rs",
    "src/render/golden.rs",
    "src/render/golden/evidence.rs",
    "src/render/golden/overview.rs",
    "src/render/golden/tests.rs",
    "src/render/history.rs",
    "src/render/intake.rs",
    "src/render/peer.rs",
    "src/render/peer/form.rs",
    "src/render/recovery.rs",
    "src/render/library.rs",
    "src/render/replay.rs",
    "src/render/shift.rs",
    "web/Cargo.toml",
    "web/Cargo.lock",
    "web/src/lib.rs",
    "web/src/assessment.rs",
    "web/src/editor.rs",
    "web/src/editor/history.rs",
    "web/src/editor/timeline.rs",
    "web/src/history.rs",
    "web/src/history/state.rs",
    "web/src/peer.rs",
    "web/src/reader.rs",
    "inference/Cargo.toml",
    "inference/Cargo.lock",
    "inference/src/main.rs",
    "inference/src/bin/handoff-transcribe.rs",
    "inference/src/phi4.rs",
    "tests/common/mod.rs",
    "tests/audio.rs",
    "tests/golden.rs",
    "tests/admin_desk.rs",
    "tests/admin_triage.rs",
    "tests/intake.rs",
    "tests/intake_page.rs",
    "tests/peer.rs",
    "tests/shift_view.rs",
    "tests/voice_install.rs",
    "tests/formal_invariants.rs",
    "tests/property_tests.rs",
    "tests/synthetic_red_team.rs",
    "tests/v4_workflow.rs",
    "tests/continuity.rs",
    "tests/fidelity.rs",
    "tests/red_team_v2.rs",
    "tests/history_view.rs",
    "tests/restore_reset.rs",
    "tests/web_delivery.rs",
    "examples/synthetic_run.rs",
    "examples/golden_run.rs",
    "examples/red_team_replay.rs",
    "evidence/week15/input.json",
    "evidence/week15/reference.json",
    "evidence/week15/report.json",
    "evidence/week15/pilot.json",
    "evidence/week15/quote.json",
    "evidence/week15/ward.json",
    "evidence/week15/audio.json",
    "evidence/本機模型十例_試跑紀錄.json",
    "evidence/本機模型十例_提示校準.json",
    "station.css",
    "enhance.js",
    "handoff_web.js",
    "handoff_web_bg.wasm",
    "runtime/darwin-arm64/handoff-station",
    "runtime/darwin-arm64/handoff-inference",
    "runtime/darwin-arm64/handoff-transcribe",
    "runtime/win-x64/handoff-station.exe",
    "runtime/win-x64/handoff-inference.exe",
    "runtime/win-x64/handoff-transcribe.exe",
    "GenAI護理交接班系統_KPI定義與實務依據.md",
    "GenAI護理交接班系統_十個合成評估案例.json",
    "GenAI護理交接班系統_泳道流程圖.xml",
    "GenAI護理交接班系統_流程圖.drawio",
    "病房交班_臺灣格式合成示例.json",
    "臺灣交班範例依據.md",
    "evidence/紅隊回放_v2.json",
    "evidence/紅隊回放_v3.json",
    "紅隊測試.md",
    "UIVERSE-LICENSE.txt",
    "第三方套件授權.txt",
    "模型授權.txt",
    "語音模型授權.txt",
    "使用說明.txt",
    "停機備援交班單.html",
    "啟動GenAI護理交接班系統.command",
    "啟動GenAI護理交接班系統管理後台.command",
    "啟動GenAI護理交接班系統.cmd",
    "啟動GenAI護理交接班系統管理後台.cmd",
    "安裝本機模型.command",
    "安裝本機模型.cmd",
    "build-release.command",
    "建立分享壓縮檔.command",
    "tools/release.rs",
    RELEASE,
];

// Darwin's public libc interfaces. The signal handler only sets an atomic flag.
extern "C" {
    fn renamex_np(old: *const std::ffi::c_char, new: *const std::ffi::c_char, flags: u32) -> i32;
    fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
}
const RENAME_EXCL: u32 = 0x00000004;
const O_NOFOLLOW_ANY: i32 = 0x20000000;
const O_NONBLOCK: i32 = 0x0004;
static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn request_stop(_: i32) {
    STOP.store(true, Ordering::Relaxed);
}
fn active() -> Result<()> {
    if STOP.load(Ordering::Relaxed) {
        return Err("已中止，未完成的變更會回復。".into());
    }
    Ok(())
}

fn checked(cmd: &mut Command) -> Result<()> {
    active()?;
    let status = cmd.status()?;
    active()?;
    if !status.success() {
        return Err(format!(
            "執行 {} 未成功（{}）。",
            cmd.get_program().to_string_lossy(),
            status
        )
        .into());
    }
    Ok(())
}
fn capture(cmd: &mut Command) -> Result<String> {
    active()?;
    let output = cmd.output()?;
    active()?;
    if !output.status.success() {
        return Err(format!(
            "{} 未成功。{}",
            cmd.get_program().to_string_lossy(),
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

// Avoid crossing symlinks at any level, including symlinked source directories.
fn valid_relative(item: &str) -> Result<()> {
    if item.is_empty()
        || !Path::new(item)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(format!("路徑不符：{item}").into());
    }
    Ok(())
}
fn dir_below(base: &Path, item: &str) -> Result<PathBuf> {
    valid_relative(item)?;
    let mut path = base.to_path_buf();
    for component in Path::new(item).parent().unwrap().components() {
        path.push(component);
        match fs::symlink_metadata(&path) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Err(format!("產物目錄不是實體資料夾：{}", path.display()).into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir(&path)?,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(base.join(item))
}
fn ordinary(base: &Path, item: &str) -> Result<File> {
    valid_relative(item)?;
    let path = base.join(item);
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW_ANY | O_NONBLOCK)
        .open(&path)
        .map_err(|e| format!("無法開啟必要檔案，請檢查有無遺失或捷徑：{item}（{e}）"))?;
    let m = f.metadata()?;
    if !m.is_file() || m.len() == 0 {
        return Err(format!("檔案空白或類型不符：{item}").into());
    }
    if (item.ends_with(".command") || item.starts_with("runtime/darwin-arm64/"))
        && m.permissions().mode() & 0o100 == 0
    {
        return Err(format!("請先恢復執行權限：{item}").into());
    }
    Ok(f)
}
fn verify_product(base: &Path, item: &str) -> Result<()> {
    let mut f = ordinary(base, item)?;
    let incomplete = |e| format!("無法讀取完整的執行檔或前端檔案標頭：{item}（{e}）");
    let valid = if item.starts_with("runtime/darwin-arm64/") {
        let mut hdr = [0; 16];
        f.read_exact(&mut hdr).map_err(incomplete)?;
        hdr[..8] == [0xcf, 0xfa, 0xed, 0xfe, 12, 0, 0, 1] && hdr[12..] == 2u32.to_le_bytes()
    } else if item.starts_with("runtime/win-x64/") {
        let mut dos = [0; 64];
        f.read_exact(&mut dos).map_err(incomplete)?;
        let offset = u32::from_le_bytes(dos[60..64].try_into()?) as u64;
        if &dos[..2] != b"MZ" || offset < 64 || offset + 26 > f.metadata()?.len() {
            return Err(format!("Windows x64 執行檔標頭損毀或不完整：{item}").into());
        }
        f.seek(SeekFrom::Start(offset))?;
        let mut pe = [0; 26];
        f.read_exact(&mut pe).map_err(incomplete)?;
        &pe[..6] == b"PE\0\0\x64\x86" && pe[22] & 2 != 0 && pe[24..] == [0x0b, 0x02]
    } else if item == "handoff_web_bg.wasm" {
        let mut hdr = [0; 8];
        f.read_exact(&mut hdr).map_err(incomplete)?;
        &hdr == b"\0asm\x01\0\0\0"
    } else {
        true
    };
    if !valid {
        return Err(format!("執行檔架構或前端格式不符：{item}").into());
    }
    Ok(())
}
fn parse_version(toml: &str) -> Result<String> {
    let mut in_package = false;
    let mut version = None;
    for line in toml.lines().map(str::trim) {
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if !in_package {
            continue;
        }
        let Some((key, raw)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "version" {
            continue;
        }
        let Some(val) = raw
            .trim()
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
        else {
            return Err("版號必須是雙引號中的數字。".into());
        };
        if version.is_some()
            || val.split('.').count() != 3
            || !val
                .split('.')
                .all(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
        {
            return Err("版號應為三段數字且只列一次。".into());
        }
        version = Some(val.to_string());
    }
    version.ok_or_else(|| "缺少版本資訊。".into())
}
fn manifests(root: &Path) -> Result<String> {
    let mut version = String::new();
    for item in TOMLS {
        let mut txt = String::new();
        ordinary(root, item)?.read_to_string(&mut txt)?;
        let n = parse_version(&txt).map_err(|e| format!("{item} 的版號無法確認。{e}"))?;
        if !version.is_empty() && n != version {
            return Err(format!("{item} 版號不一致。").into());
        }
        version = n;
    }
    Ok(version)
}
struct Temp {
    path: PathBuf,
    keep: bool,
}
impl Temp {
    fn new(root: &Path, prefix: &str) -> Result<Self> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let path = root.join(format!(".handoff-{prefix}.{}-{stamp}", process::id()));
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self { path, keep: false })
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        if self.keep {
            eprintln!("已保留待回復的備份於 {}", self.path.display());
            return;
        }
        if let Err(e) = fs::remove_dir_all(&self.path) {
            eprintln!("無法清除暫存資料夾 {}。{e}", self.path.display());
        }
    }
}
fn same(first: &Path, second: &Path, item: &str) -> Result<bool> {
    let mut a = ordinary(first, item)?;
    let mut b = ordinary(second, item)?;
    let size = a.metadata()?.len();
    if size != b.metadata()?.len() {
        return Ok(false);
    }
    let mut count = size;
    let mut left = [0; 32768];
    let mut right = [0; 32768];
    while count > 0 {
        let n = count.min(left.len() as u64) as usize;
        a.read_exact(&mut left[..n])?;
        b.read_exact(&mut right[..n])?;
        if left[..n] != right[..n] {
            return Ok(false);
        }
        count -= n as u64;
    }
    Ok(a.metadata()?.len() == size && b.metadata()?.len() == size)
}
fn move_exclusive(src: &Path, dst: &Path) -> io::Result<()> {
    let src = CString::new(src.as_os_str().as_bytes())?;
    let dst = CString::new(dst.as_os_str().as_bytes())?;
    // Both C strings live through this call. Darwin handles the no-clobber check atomically.
    if unsafe { renamex_np(src.as_ptr(), dst.as_ptr(), RENAME_EXCL) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
fn archive_cmd(binary: &str) -> Command {
    let mut cmd = Command::new(binary);
    cmd.env("LC_ALL", "en_US.UTF-8")
        .env("COPYFILE_DISABLE", "1")
        .env_remove("TAR_OPTIONS")
        .env_remove("UNZIP")
        .env_remove("UNZIPOPT")
        .env_remove("ZIPOPT")
        .env_remove("OPENSSL_CONF");
    cmd
}
fn pack(root: &Path) -> Result<()> {
    let version = manifests(root)?;
    let parent = root.parent().ok_or("無上一層目錄。")?;
    let t = Temp::new(parent, "package")?;
    let snapshot = t.path.join(PRODUCT);
    fs::create_dir(&snapshot)?;
    let mut paths = Vec::new();
    let mut seen = HashSet::new();
    for &item in FILES {
        active()?;
        if !seen.insert(item) {
            return Err(format!("清單重複：{item}").into());
        }
        let mut source = ordinary(root, item)?;
        let to = dir_below(&snapshot, item)?;
        let mut dst = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(to)?;
        io::copy(&mut source, &mut dst)?;
        let mode = if item.ends_with(".command") || item.starts_with("runtime/") {
            0o755
        } else {
            0o644
        };
        dst.set_permissions(fs::Permissions::from_mode(mode))?;
        verify_product(&snapshot, item)?;
        if private_path(&fs::read(snapshot.join(item))?) {
            return Err(format!("{item} 含有這台電腦的個人資料夾路徑，請重新建置後再封裝。").into());
        }
        paths.push(format!("{PRODUCT}/{item}"));
    }
    if version != manifests(&snapshot)? {
        return Err("封裝期間版號變動，請重新執行。".into());
    }
    let archive = t.path.join("package.zip");
    checked(
        archive_cmd("/usr/bin/tar")
            .current_dir(&t.path)
            .args([
                "--format",
                "zip",
                "--options",
                "zip:hdrcharset=UTF-8",
                "--no-mac-metadata",
                "-cf",
                "package.zip",
                "--",
            ])
            .args(&paths),
    )?;
    fs::set_permissions(&archive, fs::Permissions::from_mode(0o600))?;
    checked(archive_cmd("/usr/bin/unzip").args(["-tqq"]).arg(&archive))?;
    let actual = capture(archive_cmd("/usr/bin/tar").arg("-tf").arg(&archive))?;
    if actual.lines().ne(paths.iter().map(String::as_str)) {
        return Err("實際 ZIP 項目與清單不同。".into());
    }
    let unpack = t.path.join("verify");
    checked(
        archive_cmd("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(&archive)
            .arg(&unpack),
    )?;
    let restored = unpack.join(PRODUCT);
    for &item in FILES {
        active()?;
        if !same(&restored, &snapshot, item)? || !same(&restored, root, item)? {
            return Err(format!("解壓內容與快照或目前檔案不同：{item}").into());
        }
    }
    let raw = capture(
        archive_cmd("/usr/bin/openssl")
            .args(["dgst", "-sha256", "-r"])
            .arg(&archive),
    )?;
    let digest = raw.split_whitespace().next().ok_or("無法取得 SHA-256。")?;
    if digest.len() != 64 || !digest.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("SHA-256 格式錯誤。".into());
    }
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let stem = format!("{PRODUCT}_Rust_v{version}_分享版");
    for n in 0..1000 {
        active()?;
        let suffix = if n == 0 {
            String::new()
        } else {
            format!("_{stamp}-{n}")
        };
        let output = parent.join(format!("{stem}{suffix}.zip"));
        match move_exclusive(&archive, &output) {
            Ok(()) => {
                println!(
                    "已逐檔驗收 {} 個檔案。分享包位於 {}",
                    paths.len(),
                    output.display()
                );
                println!("SHA-256 {digest}");
                return Ok(());
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err("同名分享包太多，未覆寫原檔。".into())
}

fn configured(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}
fn executable(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}
fn resolve(name: &str) -> Option<PathBuf> {
    env::split_paths(&env::var_os("PATH")?)
        .filter(|d| d.is_absolute())
        .map(|dir| dir.join(name))
        .find(|p| executable(p))
}
fn development_paths() -> Result<()> {
    let mut paths = Vec::new();
    if let Some(home) = configured("HOME") {
        paths.push(home.join(".cargo/bin"));
    }
    paths.push(PathBuf::from("/opt/homebrew/bin"));
    paths.extend(
        env::split_paths(&env::var_os("PATH").unwrap_or_default()).filter(|p| p.is_absolute()),
    );
    // Single-threaded CLI. Only this process and its child tools inherit these changes.
    env::set_var("PATH", env::join_paths(paths)?);
    for tool in ["cargo", "rustc", "rustup"] {
        if resolve(tool).is_none() {
            return Err(format!("缺少 {tool}，請先安裝 Rust 與 rustup。").into());
        }
    }
    Ok(())
}
fn tools_root() -> Option<PathBuf> {
    configured("HOME")
        .map(|x| x.join("Library/Application Support/GenAI-Handoff/build-tools-4.0.0"))
}
fn wasm_bindgen() -> Result<PathBuf> {
    let p = configured("WASM_BINDGEN")
        .or_else(|| resolve("wasm-bindgen"))
        .or_else(|| {
            tools_root().map(|d| d.join("wasm-bindgen-0.2.130-aarch64-apple-darwin/wasm-bindgen"))
        })
        .filter(|p| executable(p))
        .ok_or("請用 WASM_BINDGEN 指定 wasm-bindgen 0.2.130 的完整路徑。")?;
    if capture(Command::new(&p).arg("--version"))?.trim() != "wasm-bindgen 0.2.130" {
        return Err("wasm-bindgen 版本需與 web/Cargo.lock 相符，請使用 0.2.130。".into());
    }
    Ok(p)
}
struct WinTools {
    bin: PathBuf,
    lib: PathBuf,
    builtins: PathBuf,
}
fn win_tools() -> Result<WinTools> {
    let p = configured("LLVM_MINGW")
        .or_else(|| {
            resolve("x86_64-w64-mingw32-clang")
                .and_then(|p| p.parent()?.parent().map(Path::to_path_buf))
        })
        .or_else(|| tools_root().map(|d| d.join("llvm-mingw-20261202-ucrt-macos-universal")))
        .filter(|p| p.is_dir())
        .ok_or("請將 LLVM_MINGW 指向已解壓的 llvm-mingw 工具目錄。")?
        .canonicalize()?;
    let bin = p.join("bin");
    let lib = p.join("x86_64-w64-mingw32/lib");
    for name in [
        "x86_64-w64-mingw32-clang",
        "x86_64-w64-mingw32-dlltool",
        "llvm-ar",
    ] {
        if !executable(&bin.join(name)) {
            return Err(format!("Windows 交叉編譯器不完整，缺少 {name}。").into());
        }
    }
    let mut found = Vec::new();
    for dir in fs::read_dir(p.join("lib/clang"))? {
        let a = dir?
            .path()
            .join("lib/windows/libclang_rt.builtins-x86_64.a");
        if a.is_file() {
            found.push(a);
        }
    }
    if found.len() != 1 || !lib.join("libunwind.a").is_file() {
        return Err("請核對 x64 compiler-rt 及 libunwind.a。".into());
    }
    Ok(WinTools {
        bin,
        lib,
        builtins: found.remove(0),
    })
}
fn make_windows_env(tools: &WinTools, stage: &Path) -> Result<Vec<(String, OsString)>> {
    let compat = stage.join("llvm-mingw-compat");
    fs::create_dir(&compat)?;
    std::os::unix::fs::symlink(&tools.builtins, compat.join("libgcc.a"))?;
    std::os::unix::fs::symlink(tools.lib.join("libunwind.a"), compat.join("libgcc_eh.a"))?;
    let path = env::var_os("PATH").unwrap_or_default();
    let path = env::join_paths(std::iter::once(tools.bin.clone()).chain(env::split_paths(&path)))?;
    let cc = tools.bin.join("x86_64-w64-mingw32-clang").into_os_string();
    let mut flags = OsString::from("-Lnative=");
    flags.push(&compat);
    flags.push("\x1f-Lnative=");
    flags.push(&tools.lib);
    flags.push("\x1f");
    flags.push(anonymous_paths());
    Ok(vec![
        ("PATH".into(), path),
        ("CC_x86_64_pc_windows_gnu".into(), cc.clone()),
        (
            "AR_x86_64_pc_windows_gnu".into(),
            tools.bin.join("llvm-ar").into_os_string(),
        ),
        ("CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER".into(), cc),
        ("CARGO_ENCODED_RUSTFLAGS".into(), flags),
    ])
}
/// 執行檔會記下套件原始碼的位置。換成固定名稱，才不會帶著製作者的個人資料夾。
fn anonymous_paths() -> OsString {
    let mut flag = OsString::from("--remap-path-prefix=");
    flag.push(configured("CARGO_HOME").unwrap_or_else(|| home().join(".cargo")));
    flag.push("=/build");
    flag
}
fn home() -> PathBuf {
    env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}
/// 要給別人的檔案不能出現個人資料夾路徑。
fn private_path(bytes: &[u8]) -> bool {
    let home = home().into_os_string().into_encoded_bytes();
    home.len() > 1 && bytes.windows(home.len()).any(|part| part == home)
}
fn compile(target: &str, cache: &Path, manifest: &str) -> Command {
    let mut cmd = Command::new("cargo");
    cmd.env("CARGO_ENCODED_RUSTFLAGS", anonymous_paths());
    cmd.args([
        "build",
        "--locked",
        "--release",
        "--target",
        target,
        "--target-dir",
    ])
    .arg(cache)
    .arg("--manifest-path")
    .arg(manifest);
    cmd
}
fn native(
    target: &str,
    cache: &Path,
    new: &Path,
    vars: &[(String, OsString)],
    products: &mut Vec<String>,
) -> Result<()> {
    let (platform, ext) = if target == WIN {
        ("win-x64", ".exe")
    } else {
        ("darwin-arm64", "")
    };
    for (manifest, bin) in NATIVE_BINS {
        let mut cmd = compile(target, cache, manifest);
        cmd.args(["--bin", bin])
            .envs(vars.iter().map(|(k, v)| (k, v)));
        // Both Candle workers use the same slim Windows dependency profile.
        if target == WIN && manifest == TOMLS[2] {
            cmd.args(["--config", r#"profile.release.lto="thin""#]);
        }
        checked(&mut cmd)?;
        let name = format!("runtime/{platform}/{bin}{ext}");
        let dest = dir_below(new, &name)?;
        fs::copy(
            cache
                .join(target)
                .join("release")
                .join(format!("{bin}{ext}")),
            &dest,
        )?;
        fs::set_permissions(dest, fs::Permissions::from_mode(0o755))?;
        products.push(name);
    }
    Ok(())
}

// All outputs and backups must be ready before the first installed file is replaced.
fn commit(root: &Path, stage: &mut Temp, products: &[String]) -> Result<()> {
    let new = stage.path.join("new");
    let previous = stage.path.join("previous");
    fs::create_dir(&previous)?;
    let mut prior = Vec::new();
    for item in products {
        active()?;
        verify_product(&new, item)?;
        let to = dir_below(root, item)?;
        let exists = match fs::symlink_metadata(&to) {
            Ok(meta) if meta.is_file() => {
                let backup = dir_below(&previous, item)?;
                fs::copy(&to, &backup)?;
                true
            }
            Ok(_) => return Err(format!("產物不是一般檔案，請確認 {item}。").into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) => return Err(e.into()),
        };
        prior.push((item, exists));
    }
    let mut applied = 0;
    let result = (|| -> Result<()> {
        for &(item, exists) in &prior {
            active()?;
            let dest = dir_below(root, item)?;
            let src = new.join(item);
            if exists {
                if fs::symlink_metadata(&dest)?.file_type().is_symlink()
                    || !same(root, &previous, item)?
                {
                    return Err(format!("建置期間原檔變動，請核對 {item}。").into());
                }
                fs::rename(src, dest)?;
            } else {
                move_exclusive(&src, &dest)?;
            }
            applied += 1;
        }
        active()
    })();
    if let Err(error) = result {
        for &(item, exists) in prior[..applied].iter().rev() {
            let restore = if exists {
                fs::rename(previous.join(item), root.join(item))
            } else {
                fs::remove_file(root.join(item))
            };
            if let Err(e) = restore {
                stage.keep = true;
                eprintln!("無法回復 {item}。{e}");
            }
        }
        return Err(error);
    }
    Ok(())
}
fn build(root: &Path, mode: &str) -> Result<()> {
    manifests(root)?;
    development_paths()?;
    let all = mode == "all" || mode == "check";
    let installed = capture(Command::new("rustup").args(["target", "list", "--installed"]))?;
    for (part, triple) in [("mac", MAC), ("windows", WIN), ("web", WASM)] {
        if (all || part == mode) && !installed.lines().any(|s| s.trim() == triple) {
            return Err(format!("缺少 Rust 目標。請先執行 rustup target add {triple}。").into());
        }
    }
    if all || mode == "mac" {
        capture(Command::new("/usr/bin/xcrun").args(["--sdk", "macosx", "--show-sdk-path"]))?;
    }
    let bind = if all || mode == "web" {
        Some(wasm_bindgen()?)
    } else {
        None
    };
    let linker = if all || mode == "windows" {
        Some(win_tools()?)
    } else {
        None
    };
    if mode == "check" {
        for m in TOMLS {
            capture(Command::new("cargo").args([
                "metadata",
                "--no-deps",
                "--format-version",
                "1",
                "--locked",
                "--offline",
                "--manifest-path",
                m,
            ]))?;
        }
        println!("已核對工具鏈、三份 Cargo 專案設定、編譯目標與 WASM 產生工具。");
        return Ok(());
    }
    let cache = if let Some(c) = configured("CARGO_TARGET_DIR") {
        fs::create_dir_all(&c)?;
        c.canonicalize()?
    } else {
        dir_below(root, "target/handoff-v4/output")?;
        root.join("target/handoff-v4")
    };
    let mut stage = Temp::new(root, "build")?;
    let new = stage.path.join("new");
    fs::create_dir(&new)?;
    let mut products = Vec::new();
    if let Some(tool) = bind {
        checked(&mut compile(WASM, &cache, TOMLS[1]))?;
        checked(
            Command::new(tool)
                .args(["--target", "web", "--no-typescript", "--out-dir"])
                .arg(&new)
                .arg(cache.join(WASM).join("release/handoff_web.wasm")),
        )?;
        products.extend([
            "handoff_web.js".to_string(),
            "handoff_web_bg.wasm".to_string(),
        ]);
    }
    if all || mode == "mac" {
        native(MAC, &cache, &new, &[], &mut products)?;
        let dest = dir_below(&new, RELEASE)?;
        checked(
            Command::new("rustc")
                .args([
                    "--edition=2021",
                    "--target",
                    MAC,
                    "-C",
                    "opt-level=z",
                    "-C",
                    "strip=symbols",
                    "tools/release.rs",
                    "-o",
                ])
                .arg(dest),
        )?;
        products.push(RELEASE.to_string());
    }
    if let Some(tool) = linker {
        let vars = make_windows_env(&tool, &stage.path)?;
        native(WIN, &cache, &new, &vars, &mut products)?;
    }
    commit(root, &mut stage, &products)?;
    println!(
        "已更新 {} 個產物。請在獨立資料目錄驗收後再建立分享包。",
        products.len()
    );
    Ok(())
}
fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let task = args.first().and_then(|v| v.to_str()).unwrap_or("");
    let mode = args.get(1).map_or("all", |v| v.to_str().unwrap_or(""));
    if !matches!((task, args.len()), ("pack", 1) | ("build", 1 | 2))
        || !matches!(mode, "all" | "mac" | "windows" | "web" | "check")
    {
        eprintln!(
            "用法：build-release.command [all|mac|windows|web|check] 或 建立分享壓縮檔.command"
        );
        return ExitCode::from(2);
    }
    let result = (|| -> Result<()> {
        for sig in [1, 2, 15] {
            // SIGHUP, SIGINT, SIGTERM. SIG_ERR is (void *)-1 on Darwin.
            if unsafe { signal(sig, request_stop) } == usize::MAX {
                return Err(io::Error::last_os_error().into());
            }
        }
        let exe = env::current_exe()?.canonicalize()?;
        let root = exe.ancestors().nth(3).ok_or("無法定位工作站資料夾。")?;
        if exe != root.join(RELEASE) {
            return Err("請將 handoff-release 放在 runtime/darwin-arm64 中。".into());
        }
        env::set_current_dir(root)?;
        let lock = ordinary(root, "Cargo.toml")?;
        lock.try_lock()
            .map_err(|_| "無法鎖定專案。請確認其他建置或打包工作已完成。")?;
        match task {
            "pack" => pack(root),
            _ => build(root, mode),
        }
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(if STOP.load(Ordering::Relaxed) { 130 } else { 1 })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numeric_package_version_only() {
        assert_eq!(
            parse_version("[package]\nversion = \"4.0.1\"\n[dependencies]\nversion = \"1.0\"")
                .unwrap(),
            "4.0.1"
        );
        for malformed in [
            "",
            "",
            "4.0",
            "..",
            "4.0.a",
            "4.0.1/other",
            "4.0.1-rc",
            "４.０.１",
        ] {
            assert!(parse_version(&format!("[package]\nversion = \"{malformed}\"")).is_err());
        }
        assert!(parse_version("[workspace]\nversion=\"4.0.1\"").is_err());
        assert!(parse_version("[package]\nversion=\"4.0.1\"\nversion=\"4.0.1\"").is_err());
    }
    #[test]
    fn listing_is_closed() {
        assert_eq!(FILES.len(), 197);
        let mut unique = HashSet::new();
        for &item in FILES {
            valid_relative(item).unwrap();
            assert!(unique.insert(item));
            assert!(![
                ".py",
                ".gguf",
                ".safetensors",
                ".bin",
                ".wav",
                ".m4a",
                ".qta",
                "sqlite3",
                "tokenizer.json",
                "n8n",
                "本機資料",
                "來源紀錄"
            ]
            .iter()
            .any(|s| item.contains(s)));
        }
    }
    /// 新增了程式或測試檔卻忘了列進清單，收到分享包的人會編不起來。
    #[test]
    fn every_source_file_in_the_project_is_listed() {
        fn walk(dir: &Path, out: &mut Vec<String>) {
            let Ok(list) = fs::read_dir(dir) else { return };
            for item in list.flatten() {
                let path = item.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs" || e == "css") {
                    out.push(path.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let mut found = Vec::new();
        for dir in ["src", "tests", "web/src", "inference/src", "examples"] {
            walk(Path::new(dir), &mut found);
        }
        assert!(found.len() > 100, "請在系統資料夾裡執行");
        found.retain(|path| !FILES.contains(&path.as_str()));
        assert!(found.is_empty(), "沒有列進分享包：{found:?}");
    }
    #[test]
    fn all_runtime_programs_are_packaged_for_both_targets() {
        let mut bins = HashSet::new();
        for (manifest, name) in NATIVE_BINS {
            assert!(FILES.contains(&manifest));
            assert!(bins.insert(name));
            assert!(FILES.contains(&format!("runtime/darwin-arm64/{name}").as_str()));
            assert!(FILES.contains(&format!("runtime/win-x64/{name}.exe").as_str()));
        }
        assert_eq!(bins.len(), 3);
        assert!(NATIVE_BINS.contains(&(TOMLS[2], "handoff-transcribe")));
        assert!(FILES.contains(&"inference/src/bin/handoff-transcribe.rs"));
        assert_eq!(
            FILES
                .iter()
                .filter(|item| item.starts_with("runtime/"))
                .count(),
            7
        );
        assert!(FILES.contains(&RELEASE));
    }

    #[test]
    fn teaching_evidence_uses_a_fixed_allow_list() {
        let mut evidence = FILES
            .iter()
            .filter_map(|item| item.strip_prefix("evidence/week15/"))
            .collect::<Vec<_>>();
        evidence.sort_unstable();
        assert_eq!(
            evidence,
            [
                "audio.json",
                "input.json",
                "pilot.json",
                "quote.json",
                "reference.json",
                "report.json",
                "ward.json"
            ]
        );
        for name in [
            "src/audio.rs",
            "src/audio/routes.rs",
            "src/golden/tests.rs",
            "src/render/audio.rs",
            "src/render/audio/contrast.rs",
            "src/render/audio/tests.rs",
            "src/render/golden/tests.rs",
            "src/intake/scripts.rs",
            "src/intake/routes.rs",
            "src/render/peer/form.rs",
            "web/src/peer.rs",
            "examples/golden_run.rs",
            "src/voice_install.rs",
            "語音模型授權.txt",
            "模型授權.txt",
            "第三方套件授權.txt",
            "tests/golden.rs",
            "tests/audio.rs",
            "tests/voice_install.rs",
            "tests/intake_page.rs",
        ] {
            assert!(FILES.contains(&name), "missing {name}");
        }
    }

    #[test]
    fn personal_folder_paths_are_replaced_and_refused() {
        let own = home().join(".cargo/registry/src/crate/lib.rs");
        assert!(private_path(format!("panicked at {}", own.display()).as_bytes()));
        assert!(!private_path(b"panicked at /build/registry/src/crate/lib.rs"));
        assert!(anonymous_paths().to_string_lossy().ends_with("=/build"));
    }
    #[test]
    fn cannot_publish_over_another_file() {
        let t = Temp::new(&env::temp_dir().canonicalize().unwrap(), "test-publish").unwrap();
        let a = t.path.join("a");
        let b = t.path.join("b");
        fs::write(&a, "new").unwrap();
        fs::write(&b, "old").unwrap();
        assert_eq!(
            move_exclusive(&a, &b).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&a).unwrap(), b"new");
        assert_eq!(fs::read(&b).unwrap(), b"old");
    }
    #[test]
    fn symlinked_file_and_ancestor_refused() {
        let t = Temp::new(&env::temp_dir().canonicalize().unwrap(), "test-link").unwrap();
        fs::create_dir(t.path.join("files")).unwrap();
        fs::write(t.path.join("files/doc"), "x").unwrap();
        std::os::unix::fs::symlink("files/doc", t.path.join("direct")).unwrap();
        std::os::unix::fs::symlink("files", t.path.join("redirect")).unwrap();
        assert!(ordinary(&t.path, "files/doc").is_ok());
        assert!(ordinary(&t.path, "direct").is_err());
        assert!(ordinary(&t.path, "redirect/doc").is_err());
        assert!(dir_below(&t.path, "redirect/doc").is_err());
        assert!(dir_below(&t.path, "../doc").is_err());
        assert!(ordinary(&t.path, "/etc/hosts").is_err());
    }
    #[test]
    fn restore_previous_artifact_when_second_commit_fails() {
        let t = Temp::new(&env::temp_dir().canonicalize().unwrap(), "test-recover").unwrap();
        let mut s = Temp::new(&t.path, "stage").unwrap();
        fs::create_dir(s.path.join("new")).unwrap();
        fs::write(t.path.join("handoff_web.js"), "previous").unwrap();
        fs::write(s.path.join("new/handoff_web.js"), "new").unwrap();
        let duplicate = vec!["handoff_web.js".to_owned(); 2];
        assert!(commit(&t.path, &mut s, &duplicate).is_err());
        assert_eq!(
            fs::read(t.path.join("handoff_web.js")).unwrap(),
            b"previous"
        );
        assert!(!s.keep);
    }
    #[test]
    fn preflight_does_not_modify_existing_files() {
        let t = Temp::new(&env::temp_dir().canonicalize().unwrap(), "test-preflight").unwrap();
        let mut s = Temp::new(&t.path, "stage").unwrap();
        fs::create_dir(s.path.join("new")).unwrap();
        fs::write(t.path.join("handoff_web.js"), "previous").unwrap();
        fs::write(s.path.join("new/handoff_web.js"), "new").unwrap();
        fs::write(s.path.join("new/handoff_web_bg.wasm"), b"\0asm\x02\0\0\0").unwrap();
        assert!(commit(
            &t.path,
            &mut s,
            &["handoff_web.js".into(), "handoff_web_bg.wasm".into()]
        )
        .is_err());
        assert_eq!(
            fs::read(t.path.join("handoff_web.js")).unwrap(),
            b"previous"
        );
        assert!(!t.path.join("handoff_web_bg.wasm").exists());
    }
}
