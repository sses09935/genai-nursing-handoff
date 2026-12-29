use handoff_core::engine::{
    frame_response, parse_http_frame, HttpResponse, RuntimeIO, ServerEngine,
};
use handoff_core::workflow::{locate_site_dir, Workflow};
use handoff_core::ISO8601;
use std::{
    io::{Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    path::PathBuf,
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

static STOP_FLAG: AtomicBool = AtomicBool::new(false);
struct SseHub(Mutex<Vec<(TcpStream, Option<String>)>>);
impl SseHub {
    fn send_all(&self, data: &[u8]) {
        self.0.lock().unwrap().retain_mut(|(s, _)| {
            if s.write_all(data).is_ok() {
                true
            } else {
                let _ = s.shutdown(Shutdown::Both);
                false
            }
        });
    }
    fn close_tok(&self, token: &str) {
        self.0.lock().unwrap().retain(|(s, t)| {
            if t.as_deref() == Some(token) {
                let _ = s.shutdown(Shutdown::Both);
                false
            } else {
                true
            }
        });
    }
    fn close_all(&self) {
        for (s, _) in self.0.lock().unwrap().drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}
/// 同一個資料夾的工作站已經開著時傳回 Some，內容是「是不是這個修訂版」。
/// 12 月 24 日版沒有修訂日期，也算另一個版本。
fn check_health(port: u16, site: &str) -> Option<bool> {
    let j = RuntimeIO::default_transport()(
        &format!("http://127.0.0.1:{}/api/health", port),
        "GET",
        &[],
        None,
        0.9,
    )
    .ok()
    .and_then(|r| RuntimeIO::read_local_json(r, 4096).ok())?;
    let ours = j.jstr("app") == Some("handoff-station") && j.jstr("site") == Some(site);
    ours.then(|| {
        j.ji64("apiVersion") == Some(1)
            && j.jstr("release") == Some(env!("CARGO_PKG_VERSION"))
            && j.jstr("revision") == Some(handoff_core::REVISION)
    })
}
fn open_browser(url: &str, admin: bool) {
    #[cfg(target_os = "macos")]
    {
        let _ = admin;
        if !Command::new("/usr/bin/open")
            .args(["-a", "Google Chrome", url])
            .status()
            .is_ok_and(|s| s.success())
        {
            let _ = Command::new("/usr/bin/open").arg(url).status();
        }
    }
    #[cfg(target_os = "linux")]
    {
        let _ = (admin, Command::new("xdg-open").arg(url).status());
    }
    #[cfg(target_os = "windows")]
    {
        let _ = (
            admin,
            Command::new("cmd").args(["/C", "start", "", url]).status(),
        );
    }
}
fn handle_client(mut stream: TcpStream, engine: Arc<ServerEngine>, hub: Arc<SseHub>) {
    // The listener polls for shutdown. On Darwin the accepted socket can inherit
    // nonblocking mode. Its worker uses write_all, so a full send buffer must
    // wait for the browser to drain it before continuing a large WASM response.
    if stream
        .set_nonblocking(false)
        .and_then(|_| stream.set_read_timeout(Some(Duration::from_secs(30))))
        .and_then(|_| stream.set_write_timeout(Some(Duration::from_secs(30))))
        .is_err()
    {
        return;
    }
    let _ = stream.set_nodelay(true);
    let (mut buf, mut tmp) = (Vec::with_capacity(8192), [0u8; 65536]);
    while !STOP_FLAG.load(Ordering::Acquire) {
        loop {
            match parse_http_frame(&mut buf) {
                Ok(Some(frame)) => {
                    let resp = engine.handle(&frame.as_request());
                    let (is_sse, sse_tok) = match &resp {
                        HttpResponse::Dynamic {
                            is_sse: true,
                            sse_token,
                            ..
                        } => (true, sse_token.clone()),
                        _ => (false, None),
                    };
                    if stream
                        .write_all(&frame_response(&resp, frame.keep_alive))
                        .is_err()
                    {
                        return;
                    }
                    if is_sse {
                        let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                        hub.0.lock().unwrap().push((stream, sse_tok));
                        return;
                    }
                    if !frame.keep_alive {
                        return;
                    }
                }
                Ok(None) => break,
                Err(code) => {
                    let _ = stream.write_all(format!("HTTP/1.1 {} Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", code).as_bytes());
                    return;
                }
            }
        }
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}
fn main() {
    if let Err(e) = ctrlc::set_handler(|| STOP_FLAG.store(true, Ordering::Release)) {
        eprintln!("無法註冊關閉事件：{e}");
        std::process::exit(1);
    }
    let args: Vec<String> = std::env::args().collect();
    let (launch, admin, no_br) = (
        args.iter().any(|a| a == "--launch"),
        args.iter().any(|a| a == "--admin"),
        args.iter().any(|a| a == "--no-browser"),
    );
    let site_path = locate_site_dir();
    if let Err(reason) = handoff_core::install::verify_site(&site_path) {
        eprintln!("無法開啟教學工作站。{reason}");
        std::process::exit(1);
    }
    let _ = Workflow::fixtures_init_or_get(&site_path);
    if args.iter().any(|s| matches!(s.as_str(), "--verify-speech" | "--install-speech")) {
        let verify = args.iter().any(|s| s == "--verify-speech");
        if let Err(e) = handoff_core::voice_install::install(&site_path, verify) {
            eprintln!("本機語音模型：{e}");
            std::process::exit(1);
        }
        println!("Whisper 本機語音模型檔案核對完成。");
        return;
    }
    if let Some(i) = args.iter().position(|v| v == "--golden-test") {
        if i != 1 || args.len() != 3 {
            eprintln!("用法：handoff-station --golden-test 新的結果目錄");
            std::process::exit(2);
        }
        match handoff_core::golden::run_batch(&site_path, std::path::Path::new(&args[2])) {
            Ok(summary) => { println!("{}",summary["summary"]); return }
            Err(e) => {eprintln!("本機試跑中止，已完成的個別紀錄保留。{e}");std::process::exit(1)}
        }
    }
    if args
        .iter()
        .any(|v| matches!(v.as_str(), "--install-model" | "--verify-model"))
    {
        if let Err(e) =
            handoff_core::install::install(&site_path, args.iter().any(|v| v == "--verify-model"))
        {
            eprintln!("本機模型：{e}");
            std::process::exit(1);
        }
        return;
    }
    if let Some(i) = args.iter().position(|v| v == "--restore-json") {
        let (Some(src), Some(dest)) = (args.get(i + 1), args.get(i + 2)) else {
            eprintln!("用法：handoff-station --restore-json 備份檔 新資料夾");
            std::process::exit(2)
        };
        if let Err(err) =
            handoff_core::backup::restore(std::path::Path::new(src), std::path::Path::new(dest))
        {
            eprintln!("{}", err.message);
            std::process::exit(1)
        }
        if let Err(err) = handoff_core::office::backups::mark_restored(std::path::Path::new(dest), std::path::Path::new(src)) {
            eprintln!("已還原，但稽核紀錄沒有寫成功。{}", err.message);
        }
        println!("已還原至 {dest}");
        return;
    }
    let data_dir = std::env::var("HANDOFF_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| site_path.join("本機資料"));
    let port = RuntimeIO::port("HANDOFF_PORT", 18764).unwrap_or_else(|e| {
        eprintln!("{}", e.message);
        std::process::exit(1);
    });

    let running = launch
        .then(|| check_health(port, &handoff_core::database::installation_id(&site_path, &data_dir)))
        .flatten();
    if running == Some(false) {
        eprintln!("這個資料夾已經開著另一個版本的工作站。請到原本的視窗按 Control＋C 關閉，再重新啟動，才會開到這一版。");
        std::process::exit(1);
    }
    if running == Some(true) {
        let p = format!(
            "http://127.0.0.1:{}/{}",
            port,
            if admin { "admin/" } else { "" }
        );
        println!("GenAI護理交接班系統 {}", p);
        if !no_br {
            open_browser(&p, admin);
        }
        return;
    }
    let lockfile = std::fs::create_dir_all(&data_dir)
        .and_then(|_| {
            std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(data_dir.join("工作站.lock"))
        })
        .unwrap_or_else(|e| {
            eprintln!("無法準備工作目錄：{e}");
            std::process::exit(1)
        });
    if lockfile.try_lock().is_err() {
        eprintln!("這份進度已有工作站開啟，請回到原視窗或指定另一份資料目錄。");
        std::process::exit(1);
    }
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap_or_else(|e| {
        eprintln!("連接埠 {port} 無法開啟。請確認是否已有另一份工作站執行中。{e}");
        std::process::exit(1);
    });
    let engine = Arc::new(ServerEngine::new(
        site_path, data_dir, port, None, None, None,
    ));
    let hub = Arc::new(SseHub(Mutex::new(Vec::new())));
    let (h1, h2) = (Arc::clone(&hub), Arc::clone(&hub));
    engine.set_callbacks(
        Arc::new(move |v| h1.send_all(format!("data: {}\n\n", v).as_bytes())),
        Arc::new(move |t| h2.close_tok(t)),
    );
    if let Err(e) = engine.init_store() {
        eprintln!("{}", e.message);
        std::process::exit(1);
    }
    let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(port);
    let _ = listener.set_nonblocking(true);
    let url = format!(
        "http://127.0.0.1:{}/{}",
        actual_port,
        if admin { "admin/" } else { "" }
    );
    println!("GenAI護理交接班系統已啟動：{}", url);
    let _ = std::io::stdout().flush();
    if launch && !no_br {
        open_browser(&url, admin);
    }
    let (mut last, mut backup) = (Instant::now(), Instant::now());
    while !STOP_FLAG.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _)) => {
                let (e, h) = (Arc::clone(&engine), Arc::clone(&hub));
                std::thread::spawn(move || handle_client(stream, e, h));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(12))
            }
            Err(e) => {
                eprintln!("本機連線失敗：{e}");
                break;
            }
        }
        if last.elapsed() >= Duration::from_secs(25) {
            for t in engine.cleanup_expired_sessions(ISO8601::now_ms()) {
                hub.close_tok(&t);
            }
            hub.send_all(b": ping\n\n");
            last = Instant::now();
        }
        // 開著過夜時，隔天也要有一份備份。
        if backup.elapsed() >= Duration::from_secs(1800) {
            engine.daily_backup();
            backup = Instant::now();
        }
    }
    hub.close_all();
    engine.stop();
}
