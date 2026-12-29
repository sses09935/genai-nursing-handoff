//! Explicit, source-pinned installation of the optional Whisper speech model.
//! Verification never creates a file or launches curl. Each recognition checks
//! the five runtime inputs separately from the downloadable model card.
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};

pub const MODEL: &str = "openai/whisper-base";
pub const REVISION: &str = "e37978b90ca9030d5170a5c07aadb050351a65bb";
const CARD: &str = "README.md";

#[derive(Clone, Copy)]
struct Asset {
    name: &'static str,
    size: u64,
    sha: &'static str,
}

/// 語音模型檔的指紋。
pub const MODEL_SHA: &str = "07cadb9f25677c8d50df603e66a98fbd842cce45047139baeb16e6219a1e807b";
const ASSETS: &[Asset] = &[
    Asset {
        name: "config.json",
        size: 1_983,
        sha: "a153c53883a6799b6f056b4a8d1a515c9926d03994682ba88a7616618d7da0c1",
    },
    Asset {
        name: "preprocessor_config.json",
        size: 184_990,
        sha: "9b5cd03a36fbb8a627c64d98a5b5b126ead95a77720723944487311f0110b666",
    },
    Asset {
        name: "tokenizer.json",
        size: 2_480_466,
        sha: "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566",
    },
    Asset {
        name: "generation_config.json",
        size: 3_807,
        sha: "444b3f636d2fff89dd9ecf549e2a085b61f7ff0fa0246d4628bac6a3b8cc9ba4",
    },
    Asset {
        name: "model.safetensors",
        size: 290_403_936,
        sha: MODEL_SHA,
    },
    Asset {
        name: "README.md",
        size: 19_811,
        sha: "72895b74a093b6a84ded3eecb5d9c8ebaa2d271d16d37ee0fb0115b6fe62c36c",
    },
];

pub fn dir(site: &Path) -> PathBuf {
    if let Some(d) = env::var_os("HANDOFF_SPEECH_DIR") {
        return d.into();
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = env::var_os("HOME").filter(|s| !s.is_empty()) {
        return PathBuf::from(home)
            .join("Library/Application Support/GenAI-Handoff/models/whisper-base");
    }
    site.join("runtime/models/whisper-base")
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}
fn metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Includes directory junctions as well as ordinary symlinks.
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

// Resolve existing ancestors even for an as-yet missing target.
fn local_path(path: &Path) -> io::Result<PathBuf> {
    if !path.is_absolute() || path.components().any(|p| p == Component::ParentDir) {
        return Err(invalid(
            "請以 HANDOFF_SPEECH_DIR 指定本機完整目錄，不可使用上層相對路徑。",
        ));
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
        {
            return Err(invalid("語音模型目錄必須位於本機磁碟。"));
        }
    }
    for ancestor in path.ancestors() {
        if metadata(ancestor)?.is_some() {
            let mut actual = ancestor.canonicalize()?;
            let suffix = path
                .strip_prefix(ancestor)
                .map_err(|_| invalid("目錄無法解析。"))?;
            if !suffix.as_os_str().is_empty() {
                actual.push(suffix);
            }
            return Ok(actual);
        }
    }
    Err(invalid("語音模型目錄無法定位。"))
}

fn validate_dir(path: &Path, phi: &Path) -> io::Result<()> {
    if path.file_name().is_none() {
        return Err(invalid("請使用獨立的語音模型資料夾。"));
    }
    let physical = local_path(path)?;
    if let Some(meta) = metadata(path)? {
        if link(&meta) || !meta.is_dir() {
            return Err(invalid("語音模型目錄必須是實體資料夾。"));
        }
    }
    let named_phi = physical
        .components()
        .chain(path.components())
        .any(|c| c.as_os_str().eq_ignore_ascii_case("phi4-mini"));
    let configured_phi = phi.is_absolute() && {
        let p = local_path(phi)?;
        physical.starts_with(&p) || physical.as_os_str().eq_ignore_ascii_case(p.as_os_str())
    };
    if named_phi || configured_phi || metadata(&physical.join("phi4-mini.gguf"))?.is_some() {
        return Err(invalid(
            "這是 Phi 模型目錄。請指定獨立的 HANDOFF_SPEECH_DIR，原有模型不會被改動。",
        ));
    }
    Ok(())
}

// Missing is the only recoverable on-disk state. An existing unsafe, damaged,
// or other-version file is never replaced, even with explicit installation.
fn present(dir: &Path, file: Asset) -> io::Result<bool> {
    let path = dir.join(file.name);
    let Some(meta) = metadata(&path)? else {
        return Ok(false);
    };
    if link(&meta) || !meta.is_file() || meta.len() != file.size {
        return Err(invalid(format!(
            "{} 的類型或大小不符，已保留原檔。請改用獨立目錄。",
            file.name
        )));
    }
    let mut reader = File::open(path)?.take(file.size + 1);
    let mut digest = Sha256::new();
    let n = io::copy(&mut reader, &mut digest)?;
    if n != file.size || format!("{:x}", digest.finalize()) != file.sha {
        return Err(invalid(format!(
            "{} 的 SHA-256 或長度不符，已保留原檔。",
            file.name
        )));
    }
    Ok(true)
}

fn missing(dir: &Path, assets: &[Asset], runtime_only: bool) -> io::Result<Vec<Asset>> {
    let mut need = Vec::new();
    for &a in assets {
        if !(runtime_only && a.name == CARD) && !present(dir, a)? {
            need.push(a)
        }
    }
    Ok(need)
}

fn require_complete(need: &[Asset]) -> io::Result<()> {
    if need.is_empty() {
        return Ok(());
    }
    let names = need.iter().map(|f| f.name).collect::<Vec<_>>().join("、");
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("缺少 {names}。如要下載缺檔，請在本機執行 handoff-station --install-speech。"),
    ))
}

/// 檔案都在，而且大小相符。系統狀態頁每次都會看，所以不重算雜湊，完整核對用 `verify_runtime`。
pub fn installed(site: &Path) -> bool {
    complete(&dir(site))
}
fn complete(dest: &Path) -> bool {
    ASSETS.iter().all(|a| fs::metadata(dest.join(a.name)).is_ok_and(|m| m.is_file() && m.len() == a.size))
}
pub fn verify_runtime(site: &Path) -> io::Result<()> {
    let dest = dir(site);
    validate_dir(&dest, &crate::generation::model_dir(site))?;
    require_complete(&missing(&dest, ASSETS, true)?)
}

// Only the six pinned repository URLs are entry points. Redirects are checked
// before each new request. No model URL or authorization key comes from input.
fn url(a: Asset) -> String {
    format!(
        "https://huggingface.co/{MODEL}/resolve/{REVISION}/{}",
        a.name
    )
}
fn allowed(url: &str, a: Asset) -> bool {
    if url.len() > 16384
        || !url
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\' | b'#'))
    {
        return false;
    }
    let Some((host, tail)) = url.strip_prefix("https://").and_then(|s| s.split_once('/')) else {
        return false;
    };
    let path = tail.split('?').next().unwrap_or_default();
    if host == "huggingface.co" {
        return path == format!("{MODEL}/resolve/{REVISION}/{}", a.name)
            || path == format!("api/resolve-cache/models/{MODEL}/{REVISION}/{}", a.name);
    }
    // 模型網站會更換存放大檔的主機，官方建議放行 hf.co 和 huggingface.co 底下的全部主機。
    // 主機名稱只收英數、點和連字號，避免「別的網站?x=.hf.co」混進來。
    // 下載完還會核對固定的大小和 SHA-256，換了主機也不會裝到別的檔案。
    a.name == "model.safetensors"
        && !path.is_empty()
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        && (host.ends_with(".hf.co") || host.ends_with(".huggingface.co"))
}

fn transport() -> io::Result<Command> {
    #[cfg(windows)]
    let curl = {
        let root = env::var_os("SystemRoot")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or_else(|| invalid("找不到 Windows 系統目錄。"))?;
        root.join("System32/curl.exe")
    };
    #[cfg(not(windows))]
    let curl = "/usr/bin/curl";
    let mut c = Command::new(curl);
    // -q is deliberately the very first argument. Do not read a personal
    // curl configuration or emit a signed CDN link in a process listing.
    c.args([
        "-q",
        "--silent",
        "--fail",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--max-redirs",
        "0",
        "--connect-timeout",
        "20",
        "--max-time",
        "1800",
        "--speed-limit",
        "512",
        "--speed-time",
        "45",
        "--globoff",
        "--config",
        "-",
        "--write-out",
        "%{stderr}%{response_code}\n%{redirect_url}",
    ])
    .env_remove("SSLKEYLOGFILE")
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    Ok(c)
}

fn bounded(mut input: impl Read, output: &mut File, limit: u64) -> io::Result<u64> {
    let n = io::copy(&mut input.by_ref().take(limit), output)?;
    if input.read(&mut [0; 1])? != 0 {
        return Err(invalid("下載超過固定版本的檔案大小限制。"));
    }
    Ok(n)
}

fn transfer(a: Asset, out: &mut File, offset: u64, count: u64) -> io::Result<()> {
    let ranged = count != a.size;
    let mut link = url(a);
    for _ in 0..=5 {
        if !allowed(&link, a) {
            return Err(invalid("下載站台或版本不符合固定清單。"));
        }
        out.set_len(offset)?;
        out.seek(SeekFrom::Start(offset))?;
        let mut cmd = transport()?;
        cmd.arg("--max-filesize").arg(count.to_string());
        if ranged {
            cmd.arg("--range")
                .arg(format!("{}-{}", offset, offset + count - 1));
        }
        let mut child = cmd.spawn()?;
        let result = std::thread::scope(|scope| -> io::Result<(u64, String)> {
            let mut stderr = child
                .stderr
                .take()
                .ok_or_else(|| invalid("缺少傳輸狀態。"))?
                .take(16385);
            let status = scope.spawn(move || {
                let mut buf = String::new();
                stderr.read_to_string(&mut buf)?;
                Ok::<_, io::Error>(buf)
            });
            writeln!(
                child
                    .stdin
                    .take()
                    .ok_or_else(|| invalid("無法指定版本。"))?,
                "url = \"{link}\""
            )?;
            let body = child
                .stdout
                .take()
                .ok_or_else(|| invalid("缺少下載資料。"))?;
            let n = bounded(body, out, count).inspect_err(|_| {
                let _ = child.kill();
            })?;
            let report = status.join().map_err(|_| invalid("無法讀取傳輸狀態。"))??;
            Ok((n, report))
        });
        if result.is_err() {
            let _ = child.kill();
        }
        let exit = child.wait()?;
        let (bytes, info) = result?;
        let (code, next) = info
            .split_once('\n')
            .ok_or_else(|| invalid("未收到完整的 HTTPS 回應。"))?;
        if !exit.success() {
            return Err(io::Error::other(format!(
                "{} 下載未完成。請檢查連線。",
                a.name
            )));
        }
        match code.trim_end_matches('\r') {
            "301" | "302" | "303" | "307" | "308" => link = next.to_owned(),
            "200" if !ranged && bytes == count => return Ok(()),
            "206" if ranged && bytes == count => return Ok(()),
            _ => return Err(invalid(format!("{} 長度或回應不符。", a.name))),
        }
    }
    Err(invalid("轉址次數超過上限。"))
}

fn download(a: Asset, path: &Path) -> io::Result<()> {
    let mut out = OpenOptions::new().write(true).create_new(true).open(path)?;
    // A long safetensors transfer may fail on a slow link. Re-fetch bounded
    // ranges if needed; verify the full file again before publishing it.
    if let Err(e) = transfer(a, &mut out, 0, a.size) {
        if a.name != "model.safetensors" || e.kind() == io::ErrorKind::InvalidData {
            return Err(e);
        }
        let mut offset = 0;
        while offset < a.size {
            let limit = (a.size - offset).min(1024 * 1024);
            transfer(a, &mut out, offset, limit)
                .or_else(|_| transfer(a, &mut out, offset, limit))?;
            offset += limit;
        }
    }
    out.sync_all()
}

struct Stage(PathBuf);
impl Stage {
    fn new(parent: &Path) -> io::Result<Self> {
        let mut token = [0; 16];
        getrandom::fill(&mut token).map_err(|_| io::Error::other("無法建立專用暫存目錄。"))?;
        let path = parent.join(format!(
            ".handoff-speech-{:032x}",
            u128::from_ne_bytes(token)
        ));
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&path)?;
        }
        #[cfg(not(unix))]
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.0).is_err() {
            eprintln!("無法清理這次的語音模型暫存目錄，原有模型未被覆蓋。");
        }
    }
}
fn check_contents(dest: &Path, assets: &[Asset]) -> io::Result<()> {
    if metadata(dest)?.is_some() {
        for row in fs::read_dir(dest)? {
            let name = row?.file_name();
            if name != ".DS_Store" && !assets.iter().any(|a| name == a.name) {
                return Err(invalid(
                    "語音模型目錄含其他檔案。已保留原內容，請指定獨立的 HANDOFF_SPEECH_DIR。",
                ));
            }
        }
    }
    Ok(())
}

fn reconcile(
    dest: &Path,
    phi: &Path,
    assets: &[Asset],
    may_fetch: bool,
    mut fetch: impl FnMut(Asset, &Path) -> io::Result<()>,
) -> io::Result<usize> {
    validate_dir(dest, phi)?;
    let need = missing(dest, assets, false)?;
    if need.is_empty() {
        return Ok(0);
    }
    if !may_fetch {
        return require_complete(&need).map(|_| 0);
    }
    check_contents(dest, assets)?;
    let parent = dest
        .parent()
        .ok_or_else(|| invalid("需要獨立的語音模型目錄。"))?;
    fs::create_dir_all(parent)?;
    let stage = Stage::new(parent)?;
    for &item in &need {
        eprintln!("取得 {}（{} 位元組）", item.name, item.size);
        fetch(item, &stage.0.join(item.name))?;
        if !present(&stage.0, item)? {
            return Err(invalid(format!("缺少已下載的 {}。", item.name)));
        }
    }
    // Do not expose a partial download. The sibling staging directory lets
    // hard_link create only missing names without an overwrite race.
    validate_dir(dest, phi)?;
    check_contents(dest, assets)?;
    if metadata(dest)?.is_none() {
        fs::create_dir(dest)?;
    }
    let mut installed = 0;
    for &item in &need {
        validate_dir(dest, phi)?;
        if !present(dest, item)? {
            fs::hard_link(stage.0.join(item.name), dest.join(item.name)).map_err(|e| {
                io::Error::other(format!(
                    "無法安全加入 {}。請使用支援硬連結的本機磁碟，並確認目標未變更。{e}",
                    item.name
                ))
            })?;
            installed += 1;
        }
    }
    require_complete(&missing(dest, assets, false)?)?;
    Ok(installed)
}

fn explicitly_requested(args: &[std::ffi::OsString], verify_only: bool) -> bool {
    !verify_only
        && args.iter().any(|arg| arg == "--install-speech")
        && args
            .iter()
            .all(|arg| arg == "--install-speech" || arg == "--no-browser" || arg == "--launch")
}

pub fn install(site: &Path, verify_only: bool) -> io::Result<()> {
    let dest = dir(site);
    let args: Vec<_> = env::args_os().skip(1).collect();
    let permitted = explicitly_requested(&args, verify_only);
    let count = reconcile(
        &dest,
        &crate::generation::model_dir(site),
        ASSETS,
        permitted,
        download,
    )?;
    let bytes: u64 = ASSETS.iter().map(|a| a.size).sum();
    println!(
        "已核對 {MODEL} 共 {} 個檔案（{bytes} 位元組），本次新增 {count} 個。",
        ASSETS.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA_ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn mock_files() -> Vec<Asset> {
        ASSETS
            .iter()
            .map(|item| Asset {
                name: item.name,
                size: 3,
                sha: SHA_ABC,
            })
            .collect()
    }
    fn fixture() -> (Stage, PathBuf, PathBuf) {
        let root = Stage::new(&std::env::temp_dir()).unwrap();
        let dest = root.0.join("whisper-base");
        let phi = root.0.join("phi4-mini");
        (root, dest, phi)
    }
    fn never_fetch(_: Asset, _: &Path) -> io::Result<()> {
        panic!("a read-only or invalid request reached a transfer")
    }

    /// 只有資料夾，或少了其中一個檔，都不能說裝好了。
    #[test]
    fn an_empty_or_partial_folder_is_not_installed() {
        let dest = env::temp_dir().join(format!("speech-files-{}", std::process::id()));
        fs::create_dir_all(&dest).unwrap();
        assert!(!complete(&dest));
        for a in ASSETS {
            fs::File::create(dest.join(a.name)).unwrap().set_len(a.size).unwrap();
        }
        assert!(complete(&dest));
        fs::remove_file(dest.join(ASSETS[0].name)).unwrap();
        assert!(!complete(&dest));
        fs::remove_dir_all(&dest).unwrap();
    }
    #[test]
    fn installation_is_cli_only_and_verify_wins() {
        let install = std::ffi::OsString::from("--install-speech");
        assert!(explicitly_requested(std::slice::from_ref(&install), false));
        assert!(!explicitly_requested(std::slice::from_ref(&install), true));
        assert!(!explicitly_requested(&[], false));
        for arg in [
            "--verify-speech",
            "--install-model",
            "--launch",
            "--no-browser",
            "--other",
        ] {
            assert!(!explicitly_requested(&[arg.into()], false));
        }
        assert!(!explicitly_requested(
            &[install, "--verify-speech".into()],
            false
        ));
    }

    #[test]
    fn metadata_describes_the_two_distinct_sizes_and_fixed_origins() {
        let runtime: Vec<_> = ASSETS.iter().filter(|a| a.name != CARD).collect();
        assert_eq!(runtime.len(), 5);
        assert_eq!(runtime.iter().map(|a| a.size).sum::<u64>(), 293_075_182);
        assert_eq!(ASSETS.len(), 6);
        assert_eq!(ASSETS.iter().map(|a| a.size).sum::<u64>(), 293_094_993);
        let license = include_str!("../語音模型授權.txt");
        assert!(license.contains(REVISION) && license.contains("apache-2.0"));
        assert_eq!(REVISION.len(), 40);
        for &a in ASSETS {
            assert!(license.contains(&format!("{}  {}  {}", a.name, a.size, a.sha)));
            assert!(a.sha.len() == 64 && a.sha.bytes().all(|ch| ch.is_ascii_hexdigit()));
            assert!(allowed(&url(a), a));
            assert!(allowed(&format!("https://huggingface.co/api/resolve-cache/models/{MODEL}/{REVISION}/{}?download=true",a.name),a));
            assert!(!allowed(&url(a).replace(REVISION, "main"), a));
            assert!(!allowed(&url(a).replace("https:", "http:"), a));
            assert!(!allowed(
                &url(a).replace("huggingface.co", "example.invalid"),
                a
            ));
            assert!(!allowed("https://huggingface.co/another/model", a));
            assert!(!allowed("https://example.invalid/file", a));
            for host in ["cas-bridge.xethub.hf.co", "us.aws.cdn.hf.co", "us.gcp.cdn.hf.co", "cdn-lfs-eu-1.hf.co", "cdn-lfs.huggingface.co"] {
                assert_eq!(allowed(&format!("https://{host}/xet-bridge-us/sample"), a), a.name == "model.safetensors", "{host}");
            }
            for fake in ["example.invalid?x=.hf.co", "hf.co.example.invalid", "examplehf.co", "us.aws.cdn.hf.co:443@example.invalid", "example.invalid:1.hf.co"] {
                assert!(!allowed(&format!("https://{fake}/xet-bridge-us/sample"), a), "{fake}");
            }
            assert!(!allowed("http://us.aws.cdn.hf.co/xet-bridge-us/sample", a));
        }
    }

    #[test]
    fn five_files_allow_recognition_without_model_card_and_only_card_is_added() {
        let (_root, dest, phi) = fixture();
        let files = mock_files();
        fs::create_dir(&dest).unwrap();
        for item in files.iter().filter(|a| a.name != CARD) {
            fs::write(dest.join(item.name), b"abc").unwrap();
        }
        assert!(missing(&dest, &files, true).unwrap().is_empty());
        assert_eq!(missing(&dest, &files, false).unwrap().len(), 1);
        assert_eq!(
            reconcile(&dest, &phi, &files, false, never_fetch)
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
        assert!(!dest.join(CARD).exists());
        let added = reconcile(&dest, &phi, &files, true, |a, path| {
            assert_eq!(a.name, CARD);
            assert!(!path.exists());
            fs::write(path, b"abc")
        })
        .unwrap();
        assert_eq!(added, 1);
        assert_eq!(
            reconcile(&dest, &phi, &files, true, never_fetch).unwrap(),
            0
        );
        assert_eq!(
            reconcile(&dest, &phi, &files, false, never_fetch).unwrap(),
            0
        );
        assert_eq!(fs::read_dir(dest).unwrap().count(), 6);
    }

    #[test]
    fn all_missing_files_are_staged_and_checked_before_publication() {
        let (_root, dest, phi) = fixture();
        let files = mock_files();
        let mut fetched = Vec::new();
        let n = reconcile(&dest, &phi, &files, true, |a, path| {
            assert!(!dest.exists(), "an unchecked download became visible");
            assert!(path.parent().unwrap().starts_with(dest.parent().unwrap()));
            assert!(!path.starts_with(&dest));
            fetched.push(a.name);
            fs::write(path, b"abc")
        })
        .unwrap();
        assert_eq!(n, 6);
        assert_eq!(fetched, files.iter().map(|a| a.name).collect::<Vec<_>>());
        assert!(missing(&dest, &files, false).unwrap().is_empty());
    }

    #[test]
    fn failed_or_wrong_data_only_removes_this_attempts_staging_directory() {
        let (root, dest, phi) = fixture();
        let files = mock_files();
        let other = root.0.join(".handoff-speech-unrelated");
        fs::create_dir(&other).unwrap();
        fs::write(other.join("keep"), b"preserve").unwrap();
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join(CARD), b"abc").unwrap();
        for invalid in ["error", "wrong", "long", "short"] {
            let mut calls = 0;
            assert!(reconcile(&dest, &phi, &files, true, |_, path| {
                calls += 1;
                if calls == 2 {
                    match invalid {
                        "error" => Err(io::Error::other("fixture transfer failed")),
                        "wrong" => fs::write(path, b"zzz"),
                        "long" => fs::write(path, b"abcd"),
                        _ => fs::write(path, b"a"),
                    }
                } else {
                    fs::write(path, b"abc")
                }
            })
            .is_err());
            assert_eq!(calls, 2);
            assert_eq!(fs::read_dir(&root.0).unwrap().count(), 2);
            assert_eq!(fs::read_dir(&dest).unwrap().count(), 1);
            assert_eq!(fs::read(dest.join(CARD)).unwrap(), b"abc");
            assert_eq!(fs::read(other.join("keep")).unwrap(), b"preserve");
        }
    }

    #[test]
    fn existing_files_and_phi_directories_never_trigger_an_install() {
        let (root, dest, phi) = fixture();
        let files = mock_files();
        assert!(reconcile(&phi, &phi, &files, true, never_fetch).is_err());
        assert!(!phi.exists());
        let custom = root.0.join("custom-model");
        assert!(reconcile(&custom, &custom, &files, true, never_fetch).is_err());
        assert!(!custom.exists());
        fs::create_dir(&dest).unwrap();
        for name in ["notes.txt", "phi4-mini.gguf", "tokenizer.json"] {
            let f = dest.join(name);
            fs::write(&f, b"xyz").unwrap();
            assert!(reconcile(&dest, &phi, &files, true, never_fetch).is_err());
            assert_eq!(fs::read(&f).unwrap(), b"xyz");
            fs::remove_file(&f).unwrap();
        }
        let mut entered = false;
        let result = reconcile(&dest, &phi, &files, true, |a, p| {
            if !entered {
                fs::write(dest.join(a.name), b"old")?;
                entered = true;
            }
            fs::write(p, b"abc")
        });
        assert!(result.is_err() && entered);
        assert_eq!(fs::read(dest.join(files[0].name)).unwrap(), b"old");
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 1);
    }

    #[test]
    fn transfer_limit_rejects_extra_bytes_without_writing_them() {
        let (root, _, _) = fixture();
        let path = root.0.join("bounded");
        let mut out = File::create(&path).unwrap();
        assert!(bounded(&b"abcd"[..], &mut out, 3).is_err());
        drop(out);
        assert_eq!(fs::read(path).unwrap(), b"abc");
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_links_are_not_valid_cache_entries() {
        let (root, dest, phi) = fixture();
        let files = mock_files();
        fs::create_dir(&dest).unwrap();
        let other = root.0.join("trusted");
        fs::write(&other, b"abc").unwrap();
        std::os::unix::fs::symlink(&other, dest.join("tokenizer.json")).unwrap();
        assert!(reconcile(&dest, &phi, &files, true, never_fetch).is_err());
        let alias = root.0.join("alias");
        std::os::unix::fs::symlink(&dest, &alias).unwrap();
        assert!(reconcile(&alias, &phi, &files, true, never_fetch).is_err());
        assert_eq!(fs::read(other).unwrap(), b"abc");
    }
}
