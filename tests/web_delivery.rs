//! 驗證工作站實際交付的位元組。接收方暫不讀取，在本機模擬瀏覽器準備編譯 WASM。
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};
use std::thread::sleep;
use std::time::{Duration, Instant};
static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);
static STARTUP: Mutex<()> = Mutex::new(());
struct Local {
    dir: PathBuf,
    server: Child,
    port: u16,
}
impl Drop for Local {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
        let _ = fs::remove_dir_all(&self.dir);
    }
}
impl Local {
    fn start() -> Self {
        // Do not release the startup lock until the child has bound its port.
        // The two tests may exercise independent connections concurrently.
        let _guard = STARTUP.lock().unwrap_or_else(|p| p.into_inner());
        let site = Path::new(env!("CARGO_MANIFEST_DIR"));
        let port = TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let serial = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("station-http-{}-{t}-{serial}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let env_path = dir.join("no-tools");
        fs::create_dir(&env_path).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_handoff-station"));
        cmd.env_clear()
            .env("PATH", env_path)
            .env("HOME", &dir)
            .env("TMPDIR", &dir)
            .env("HANDOFF_SITE_DIR", site)
            .env("HANDOFF_PORT", port.to_string())
            .env("HANDOFF_DATA_DIR", dir.join("test-database"))
            .env("HANDOFF_MODEL_DIR", dir.join("no-model"))
            .arg("--no-browser")
            .current_dir(site);
        if let Some(root) = std::env::var_os("SystemRoot") {
            cmd.env("SystemRoot", root);
        }
        let server = cmd.stdout(Stdio::null()).spawn().unwrap();
        let mut instance = Self { dir, server, port };
        let start = Instant::now();
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(
                instance.server.try_wait().unwrap().is_none(),
                "測試工作站提前結束"
            );
            assert!(start.elapsed() < Duration::from_secs(20), "測試啟動逾時");
            sleep(Duration::from_millis(45))
        }
        instance
    }
    fn get(&self, file: &str, delayed: bool) {
        let expected = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap();
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(9))).unwrap();
        write!(
            s,
            "GET /{file} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            self.port
        )
        .unwrap();
        if delayed {
            sleep(Duration::from_millis(550));
        }
        let mut response = Vec::new();
        let read = s.read_to_end(&mut response);
        let n = response
            .windows(4)
            .position(|a| a == b"\r\n\r\n")
            .expect("HTTP 標頭不全")
            + 4;
        assert!(response.starts_with(b"HTTP/1.1 200"));
        let raw = &response[n..];
        assert_eq!(
            raw.len(),
            expected.len(),
            "{file} 接收不完整，讀取狀態 {read:?}"
        );
        assert!(read.is_ok() && raw == expected, "網頁檔案與封裝內容不同");
    }
}
#[test]
fn native_binary_serves_complete_assets_without_language_tools() {
    let app = Local::start();
    for file in [
        "enhance.js",
        "handoff_web.js",
        "station.css",
        "handoff_web_bg.wasm",
    ] {
        app.get(file, false);
    }
}
#[test]
fn wasm_delivered_even_when_webview_pauses_before_reading() {
    let app = Local::start();
    app.get("handoff_web_bg.wasm", true)
}
