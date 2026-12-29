//! 每次使用全新的暫存資料庫，僅接受被本程序啟動的本站實例。
use crate::driver::Result;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub fn epoch() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}
pub fn digest(path: &Path) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(fs::read(path)?)))
}
pub fn assets(root: &Path) -> Result<Value> {
    let mut o = json!({});
    for name in [
        "runtime/darwin-arm64/handoff-station",
        "station.css",
        "enhance.js",
        "handoff_web.js",
        "handoff_web_bg.wasm",
    ] {
        o[name] = json!(digest(&root.join(name))?)
    }
    Ok(o)
}
pub struct Station {
    proc: Child,
    path: PathBuf,
    pub port: u16,
    pub version: String,
    expected: String,
}
impl Drop for Station {
    fn drop(&mut self) {
        let _ = self.proc.kill();
        let _ = self.proc.wait();
        if self.path.parent() == Some(env::temp_dir().as_path())
            && self
                .path
                .file_name()
                .and_then(|x| x.to_str())
                .is_some_and(|s| s.starts_with("handoff-fresh-webcheck-"))
        {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
impl Station {
    pub fn start(site: &Path, port: u16) -> Result<Self> {
        if !(19841..=19865).contains(&port) {
            return Err("只允許本機驗收埠 19841–19865".into());
        }
        let bind = TcpListener::bind(std::net::SocketAddr::from(([127, 0, 0, 1], port)))?;
        let site = site.canonicalize()?;
        let code = site.join("runtime/darwin-arm64/handoff-station");
        if !code.is_file() || !code.canonicalize()?.starts_with(&site) {
            return Err("找不到本站原生程式".into());
        }
        let path = env::temp_dir().join(format!(
            "handoff-fresh-webcheck-{}-{}",
            std::process::id(),
            epoch()
        ));
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&path)?;
        }
        #[cfg(not(unix))]
        {
            fs::create_dir(&path)?;
        }
        let mut h = Sha256::new();
        for x in [&site, &path] {
            h.update(x.canonicalize()?.as_os_str().as_encoded_bytes());
            h.update([0]);
        }
        let expected = format!("{:x}", h.finalize());
        drop(bind);
        let proc = Command::new(code)
            .current_dir(&site)
            .arg("--no-browser")
            .env("HANDOFF_SITE_DIR", &site)
            .env("HANDOFF_DATA_DIR", &path)
            .env("HANDOFF_PORT", port.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()?;
        let mut s = Self {
            proc,
            path,
            port,
            version: String::new(),
            expected,
        };
        let st = Instant::now();
        loop {
            if s.proc.try_wait()?.is_some() {
                return Err("測試工作站啟動失敗".into());
            }
            if let Ok(v) = s.verify() {
                s.version = v;
                return Ok(s);
            }
            if st.elapsed() > Duration::from_secs(35) {
                return Err("未能核對獨立工作站的安裝識別".into());
            }
            thread::sleep(Duration::from_millis(200));
        }
    }
    pub fn verify(&mut self) -> Result<String> {
        if self.proc.try_wait()?.is_some() {
            return Err("本次建立的服務已停止".into());
        }
        let mut socket = TcpStream::connect_timeout(
            &([127, 0, 0, 1], self.port).into(),
            Duration::from_secs(3),
        )?;
        socket.set_read_timeout(Some(Duration::from_secs(6)))?;
        write!(
            socket,
            "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            self.port
        )?;
        let mut raw = String::new();
        socket.take(8192).read_to_string(&mut raw)?;
        let (_, data) = raw.split_once("\r\n\r\n").ok_or("無回應")?;
        let j: Value = serde_json::from_str(data)?;
        if j["app"] != "handoff-station"
            || j["apiVersion"] != 1
            || j["site"] != self.expected
            || j["release"] != "4.2.1"
        {
            return Err("驗收站不符，拒絕操作".into());
        }
        Ok(j["release"].as_str().ok_or("缺少工作站版本")?.to_owned())
    }
    pub fn probe(&mut self, root: &Path) -> Result<Value> {
        let mut checks = vec![];
        for asset in ["station.css", "handoff_web.js", "handoff_web_bg.wasm"] {
            let bytes = fs::read(root.join(asset))?;
            for keep in [true, false] {
                self.verify()?;
                let mut stream = TcpStream::connect_timeout(
                    &([127, 0, 0, 1], self.port).into(),
                    Duration::from_secs(3),
                )?;
                stream.set_read_timeout(Some(Duration::from_secs(10)))?;
                let conn = if keep { "keep-alive" } else { "close" };
                write!(
                    stream,
                    "GET /{asset} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: {conn}\r\n\r\n",
                    self.port
                )?;
                let mut raw = vec![];
                let mut offset = None;
                let mut reason = String::new();
                while raw.len() < bytes.len() + 16384 {
                    let mut buf = [0; 16384];
                    match stream.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => raw.extend(&buf[..n]),
                        Err(e) => {
                            reason = e.to_string();
                            break;
                        }
                    }
                    if offset.is_none() {
                        offset = raw.windows(4).position(|q| q == b"\r\n\r\n").map(|i| i + 4)
                    }
                    if offset.is_some_and(|i| raw.len() >= i + bytes.len()) {
                        break;
                    }
                }
                let split = offset.ok_or("沒有 HTTP 標頭")?;
                let head = std::str::from_utf8(&raw[..split])?;
                let len = head.lines().find_map(|s| {
                    s.split_once(':')
                        .filter(|(k, _)| k.eq_ignore_ascii_case("Content-Length"))
                        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                });
                let body = &raw[split..];
                checks.push(json!({"asset":asset,"keepAlive":keep,"expected":bytes.len(),"header":len,"received":body.len(),"identical":body==bytes,"returnedPrefix":bytes.starts_with(body),"ioError":reason,"status":head.lines().next()}));
            }
        }
        Ok(json!({"version":self.version,"checks":checks}))
    }
}
