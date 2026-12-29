//! Playwright 1.62.1 內建 run-driver 的 stdio 客戶端。
//! 只啟動暫存的瀏覽器情境，測試頁面僅允許連入指定的本機測試站。
use serde_json::{json, Value as V};
use std::{
    collections::HashMap,
    env,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{channel, Receiver},
    thread,
    time::{Duration, Instant},
};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn read_message(src: &mut impl Read) -> Result<V> {
    let mut b = [0; 4];
    src.read_exact(&mut b)?;
    let len = u32::from_le_bytes(b) as usize;
    if len == 0 || len > 96 * 1024 * 1024 {
        return Err("驅動回應長度異常".into());
    }
    let mut data = vec![0; len];
    src.read_exact(&mut data)?;
    Ok(serde_json::from_slice(&data)?)
}
fn guid(v: &V) -> Result<String> {
    Ok(v["guid"].as_str().ok_or("缺少瀏覽器物件參照")?.to_owned())
}
struct Driver {
    child: Child,
    tx: Option<ChildStdin>,
    rx: Receiver<V>,
    next: u64,
    objects: HashMap<String, V>,
    origin: String,
    errors: Vec<String>,
    requests: usize,
    denied: usize,
    inline_icons: usize,
    pending_trial: Option<&'static str>,
    submitted: Vec<String>,
    failures: Vec<V>,
}
impl Drop for Driver {
    fn drop(&mut self) {
        drop(self.tx.take());
        let before = Instant::now();
        while before.elapsed() < Duration::from_secs(6) {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(Duration::from_millis(70));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Driver {
    fn new(port: u16) -> Result<Self> {
        if !(19841..=19865).contains(&port) {
            return Err("只允許本機驗收埠 19841–19865".into());
        }
        let home = PathBuf::from(
            env::var_os("PW_NODE_HOME")
                .ok_or("請以 PW_NODE_HOME 指定外部 Playwright 驅動所在的 Node 目錄")?,
        );
        let pw = home.join("node_modules/playwright-core");
        let pkg: V = serde_json::from_slice(&std::fs::read(pw.join("package.json"))?)?;
        if pkg["version"] != "1.62.1" {
            return Err("請使用已驗證的 Playwright 驅動版本 1.62.1".into());
        }
        let mut child = Command::new(home.join("bin/node"))
            .arg(pw.join("cli.js"))
            .arg("run-driver")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .env_remove("NODE_OPTIONS")
            .env_remove("DEBUG")
            .env_remove("PWDEBUG")
            .spawn()?;
        let tx = child.stdin.take();
        let mut stdout = child.stdout.take().ok_or("驅動輸出無法開啟")?;
        let (sender, rx) = channel();
        thread::spawn(move || {
            while let Ok(v) = read_message(&mut stdout) {
                if sender.send(v).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            tx,
            rx,
            next: 0,
            origin: format!("http://127.0.0.1:{port}"),
            objects: HashMap::new(),
            errors: vec![],
            requests: 0,
            denied: 0,
            inline_icons: 0,
            pending_trial: None,
            submitted: vec![],
            failures: vec![],
        })
    }
    fn send(&mut self, dst: &str, method: &str, params: V) -> Result<u64> {
        self.next += 1;
        let timeout = if self.pending_trial.is_some() {
            115000
        } else {
            45000
        };
        let msg = json!({"id":self.next,"guid":dst,"method":method,"params":params,"metadata":{"timeout":timeout}});
        let raw = serde_json::to_vec(&msg)?;
        let tx = self.tx.as_mut().ok_or("驅動已結束")?;
        tx.write_all(&(raw.len() as u32).to_le_bytes())?;
        tx.write_all(&raw)?;
        tx.flush()?;
        Ok(self.next)
    }
    fn call(&mut self, dst: &str, method: &str, params: V) -> Result<V> {
        let n = self.send(dst, method, params)?;
        let t = Instant::now();
        loop {
            let max_wait = if self.pending_trial.is_some() {
                145
            } else {
                100
            };
            if t.elapsed() > Duration::from_secs(max_wait) {
                return Err(format!("{method} 等待驅動結果超過 {max_wait} 秒").into());
            }
            let v = self
                .rx
                .recv_timeout(Duration::from_secs(if self.pending_trial.is_some() {
                    130
                } else {
                    65
                }))
                .map_err(|_| format!("{method} 驅動通訊逾時或連線結束"))?;
            if let Some(id) = v["id"].as_u64() {
                if !v["error"].is_null() {
                    let err = v
                        .pointer("/error/error/message")
                        .and_then(V::as_str)
                        .unwrap_or("驅動操作失敗");
                    if id != n {
                        self.errors.push(format!("路由操作失敗 {err}"));
                        continue;
                    }
                    return Err(format!(
                        "驅動 {method} {}",
                        err.chars().take(240).collect::<String>()
                    )
                    .into());
                }
                if id == n {
                    return Ok(v["result"].clone());
                }
                continue;
            }
            let p = &v["params"];
            match v["method"].as_str().unwrap_or("") {
                "__create__" => {
                    let key = guid(p)?;
                    let init = &p["initializer"];
                    let body = match p["type"].as_str().unwrap_or("") {
                        "Playwright" | "LocalUtils" | "BrowserType" | "Browser" | "Page"
                        | "Route" => init.clone(),
                        "Request" => {
                            // 保留合成語音查看操作的布林判斷，不保存表單內容。
                            let viewing = init["method"] == "POST"
                                && init["url"]
                                    .as_str()
                                    .is_some_and(|u| u.ends_with("/audio-lab"))
                                && init["postData"]
                                    .as_str()
                                    .and_then(|body| decode64(body).ok())
                                    .is_some_and(|data| audio_show(&data));
                            let trial = if init["method"] == "POST" {
                                init["url"]
                                    .as_str()
                                    .and_then(|u| u.strip_prefix(&self.origin))
                                    .and_then(|endpoint| {
                                        if !matches!(
                                            endpoint,
                                            "/audio-lab"
                                                | "/admin/golden/run"
                                                | "/case/DEMO-01/action"
                                        ) {
                                            return None;
                                        }
                                        let data = decode64(init["postData"].as_str()?).ok()?;
                                        trial_id(endpoint, &data)
                                    })
                            } else {
                                None
                            };
                            let model = init["method"] == "POST"
                                && init["url"]
                                    .as_str()
                                    .and_then(|u| u.strip_prefix(&self.origin))
                                    .is_some_and(|p| p.ends_with("/action"))
                                && init["postData"]
                                    .as_str()
                                    .and_then(|body| decode64(body).ok())
                                    .is_some_and(|data| uses_model(&data));
                            json!({"url":init["url"],"kind":init["resourceType"],"method":init["method"],"audioShow":viewing,"trial":trial,"model":model})
                        }
                        _ => continue,
                    };
                    self.objects.insert(key, body);
                }
                "__dispose__" => {
                    self.objects.remove(v["guid"].as_str().unwrap_or(""));
                }
                "route" => {
                    let route = guid(&p["route"])?;
                    let request = guid(&self.objects[&route]["request"])?;
                    let url = self
                        .objects
                        .get(&request)
                        .and_then(|q| q["url"].as_str())
                        .unwrap_or("");
                    let endpoint = url
                        .strip_prefix(&self.origin)
                        .unwrap_or("")
                        .split('?')
                        .next()
                        .unwrap_or("");
                    let read = self.objects[&request]["method"] == "GET"
                        || self.objects[&request]["method"] == "HEAD";
                    let model_run = endpoint == "/admin/golden/run"
                        || self.objects[&request]["trial"].is_string()
                        || self.objects[&request]["model"] == true
                        || !read
                            && ((endpoint.starts_with("/audio-lab")
                                && self.objects[&request]["audioShow"] != true)
                                || endpoint.starts_with("/admin/golden"));
                    let local_icon = read
                        && self.objects[&request]["kind"] == "image"
                        && self.origin.starts_with("http://127.0.0.1:")
                        && url.starts_with(&format!("blob:{}/", self.origin));
                    let permitted = self.pending_trial.is_some_and(|id| {
                        self.objects[&request]["trial"] == id
                            && if id == "DEMO-01" {
                                self.submitted.is_empty()
                            } else {
                                crate::live::PLAN.get(self.submitted.len()) == Some(&id)
                            }
                    });
                    if permitted {
                        // 先記錄單次額度，任何中斷都不可重送。
                        self.submitted.push(self.pending_trial.unwrap().to_owned());
                        self.requests += 1;
                        self.send(&route, "continue", json!({"isFallback":false}))?;
                    } else if local_icon {
                        self.inline_icons += 1;
                        self.send(&route, "continue", json!({"isFallback":false}))?;
                    } else if url.starts_with(&format!("{}/", self.origin)) && !model_run {
                        self.requests += 1;
                        self.send(&route, "continue", json!({"isFallback":false}))?;
                    } else {
                        if self.denied < 4 {
                            let scheme = url
                                .split(':')
                                .next()
                                .unwrap_or("")
                                .chars()
                                .take(28)
                                .collect::<String>();
                            let detail = if scheme == "blob" {
                                let inner = url.strip_prefix("blob:").unwrap_or("");
                                format!(
                                    "inner scheme {:?}, null-origin={}",
                                    inner
                                        .split([':', '/'])
                                        .next()
                                        .unwrap_or("")
                                        .chars()
                                        .take(17)
                                        .collect::<String>(),
                                    inner.starts_with("null/")
                                )
                            } else if scheme == "data" {
                                url.split(',')
                                    .next()
                                    .unwrap_or("")
                                    .chars()
                                    .take(80)
                                    .collect::<String>()
                            } else {
                                String::new()
                            };
                            eprintln!(
                                "navigation blocked: scheme={scheme} kind={} {detail}",
                                self.objects[&request]["kind"]
                            );
                        }
                        self.denied += 1;
                        self.send(&route, "abort", json!({"errorCode":"blockedbyclient"}))?;
                    }
                    self.objects.remove(&route);
                }
                "requestFinished" | "requestFailed" => {
                    let req = guid(&p["request"])?;
                    if let Some(meta) = self.objects.remove(&req) {
                        let url = meta["url"].as_str().unwrap_or_default();
                        let path = url
                            .strip_prefix(&self.origin)
                            .unwrap_or("<blocked>")
                            .split('?')
                            .next()
                            .unwrap_or("");
                        if v["method"] == "requestFailed" && !path.ends_with("/api/events") {
                            self.failures.push(
                                json!({"kind":meta["kind"],"path":path,"reason":p["failureText"]}),
                            );
                        }
                    }
                }
                "pageError" => self.errors.push(
                    p.pointer("/error/error/message")
                        .and_then(V::as_str)
                        .unwrap_or("頁面錯誤")
                        .chars()
                        .take(240)
                        .collect(),
                ),
                _ => {}
            }
        }
    }
}
pub struct Session {
    d: Driver,
    browser: String,
    ctx: String,
    page: String,
    frame: String,
    pub engine: String,
    pub version: String,
    descr: HashMap<String, String>,
}
impl Session {
    pub fn launch(engine: &str, port: u16) -> Result<Self> {
        let mut d = Driver::new(port)?;
        let peer =
            guid(&d.call("", "initialize", json!({"sdkLanguage":"javascript"}))?["playwright"])?;
        let typename = match engine {
            "webkit" => "webkit",
            "chrome" => "chromium",
            _ => return Err("未支援的引擎".into()),
        };
        let init = &d.objects[&peer];
        let ty = guid(&init[typename])?;
        let utils = guid(&init["utils"])?;
        let devices = d.objects[&utils]["deviceDescriptors"]
            .as_array()
            .ok_or("缺少瀏覽器裝置參數")?;
        let descr = devices
            .iter()
            .filter_map(|d| {
                Some((
                    d["name"].as_str()?.to_owned(),
                    d["descriptor"]["userAgent"].as_str()?.to_owned(),
                ))
            })
            .collect();
        let mut opts = json!({"headless":true});
        if engine == "chrome" {
            opts["executablePath"] =
                json!("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
            opts["chromiumSandbox"] = json!(true)
        }
        let browser = guid(&d.call(&ty, "launch", opts)?["browser"])?;
        let version = d.objects[&browser]["version"]
            .as_str()
            .ok_or("瀏覽器版本未知")?
            .to_owned();
        Ok(Self {
            d,
            browser,
            ctx: String::new(),
            page: String::new(),
            frame: String::new(),
            engine: engine.to_string(),
            version,
            descr,
        })
    }
    pub fn context(&mut self, device: &str, scale: u32, width: u32, height: u32) -> Result<()> {
        let ua = self.descr.get(device).ok_or("找不到瀏覽器的行動裝置設定")?;
        self.open_context(json!({"viewport":{"width":width,"height":height},"isMobile":true,"hasTouch":true,"locale":"zh-TW","deviceScaleFactor":scale,"reducedMotion":"reduce","userAgent":ua,"serviceWorkers":"block","acceptDownloads":"deny"}))
    }
    pub fn observe_touches(&mut self) -> Result<()> {
        if self.d.origin.starts_with("file:///") {
            return Err("離線圖冊不安裝觸控觀測".into());
        }
        self.d.call(&self.ctx,"addInitScript",json!({"source":"document.addEventListener('touchstart',()=>{sessionStorage.setItem('qaTouches',String(Number(sessionStorage.getItem('qaTouches')||0)+1))},{passive:true,capture:true})"}))?;
        Ok(())
    }
    pub fn local_files(&mut self, root: &str) -> Result<()> {
        if !root.starts_with("file:///") || root.ends_with('/') || !self.ctx.is_empty() {
            return Err("圖冊必須使用單獨的離線瀏覽器環境".into());
        }
        self.d.origin = root.to_string();
        self.open_context(json!({"viewport":{"width":1366,"height":840},"javaScriptEnabled":false,"locale":"zh-TW","reducedMotion":"reduce","serviceWorkers":"block","acceptDownloads":"deny"}))
    }
    pub fn visit_file(&mut self, encoded_name: &str) -> Result<()> {
        if !self.d.origin.starts_with("file:///")
            || encoded_name
                .split('/')
                .any(|x| matches!(x, "." | ".." | ""))
        {
            return Err("本機圖冊路徑不合".into());
        }
        self.d.call(
            &self.frame,
            "goto",
            json!({"url":format!("{}/{encoded_name}",self.d.origin),"waitUntil":"load"}),
        )?;
        Ok(())
    }
    fn open_context(&mut self, opts: V) -> Result<()> {
        if !self.ctx.is_empty() {
            self.d.call(&self.ctx, "close", json!({}))?;
        }
        let c = self.d.call(&self.browser, "newContext", opts)?;
        let ctx = guid(&c["context"])?;
        self.d.call(
            &ctx,
            "setNetworkInterceptionPatterns",
            json!({"patterns":[{"glob":"**/*"}]}),
        )?;
        for event in ["requestFailed", "requestFinished"] {
            self.d.call(
                &ctx,
                "updateSubscription",
                json!({"event":event,"enabled":true}),
            )?;
        }
        let page = guid(&self.d.call(&ctx, "newPage", json!({}))?["page"])?;
        self.frame = guid(&self.d.objects[&page]["mainFrame"])?;
        self.ctx = ctx;
        self.page = page;
        Ok(())
    }
    pub fn close(mut self) -> Result<V> {
        if !self.ctx.is_empty() {
            self.d.call(&self.ctx, "close", json!({}))?;
        }
        self.d.call(&self.browser, "close", json!({}))?;
        Ok(
            json!({"engine":self.engine,"version":self.version,"requested":self.d.requests,"localBlobImages":self.d.inline_icons,"denied":self.d.denied,"modelRequests":self.d.submitted,"pageErrors":self.d.errors,"requestFailures":self.d.failures}),
        )
    }
    pub fn go(&mut self, path: &str) -> Result<()> {
        if !path.starts_with('/') || path.starts_with("//") {
            return Err("測試路徑必須為本機站內相對路徑".into());
        }
        self.d.call(
            &self.frame,
            "goto",
            json!({"url":format!("{}{path}",self.d.origin),"waitUntil":"load"}),
        )?;
        self.ready()
    }
    pub(crate) fn one_trial(
        &mut self,
        permit: &crate::live::OptIn,
        id: &'static str,
    ) -> Result<()> {
        if self.d.pending_trial.is_some() || !permit.allowed(id, &self.d.submitted) {
            return Err("單次重測順序錯誤或已用完".into());
        }
        let (submit, marker) = match id {
            "DEMO-01" => (
                "#handoff-check form[action='/case/DEMO-01/action'] [data-act=model]",
                "#handoff-editor textarea[data-isbar-field=S]",
            ),
            "T01" => (
                "[data-audio-retry=T01] button[type=submit]",
                "[data-audio-live]",
            ),
            "G01" => (
                "[data-golden-run=G01] [data-golden-submit]",
                "[data-golden-current]",
            ),
            "G09" => (
                "[data-golden-run=G09] [data-golden-submit]",
                "[data-golden-current]",
            ),
            _ => return Err("非指定的重測動作".into()),
        };
        self.d.pending_trial = Some(id);
        let result = (|| -> Result<()> {
            self.tap(submit)?;
            self.wait(marker)?;
            self.ready()?;
            Ok(())
        })();
        self.d.pending_trial = None;
        result?;
        if self.d.submitted.last().is_none_or(|sent| sent != id) {
            return Err("未觀測到指定的表單送出".into());
        }
        self.settle(135)
    }
    pub fn observed_trials(&self) -> &[String] {
        &self.d.submitted
    }
    pub fn wait(&mut self, sel: &str) -> Result<()> {
        if let Err(e) = self.d.call(
            &self.frame,
            "waitForSelector",
            json!({"selector":sel,"state":"attached","omitReturnValue":true}),
        ) {
            let dom=self.evaluate("({location:location.pathname,ready:document.body?.dataset.ui,role:document.body?.dataset.role,access:document.body?.dataset.access,heading:document.querySelector('h1')?.innerText,assets:performance.getEntriesByType('resource').map(e=>[new URL(e.name).pathname,e.responseStatus,e.transferSize]).slice(0,10)})").ok();
            return Err(format!("{sel}: {e}. DOM {dom:?}. Errors {:?}", self.d.errors).into());
        }
        Ok(())
    }
    pub fn ready(&mut self) -> Result<()> {
        self.wait("body[data-ui=ready]")
    }
    pub fn tap(&mut self, sel: &str) -> Result<()> {
        self.d.call(&self.frame, "tap", json!({"selector":sel}))?;
        Ok(())
    }
    pub fn count(&mut self, sel: &str) -> Result<u64> {
        self.d
            .call(&self.frame, "queryCount", json!({"selector":sel}))?["value"]
            .as_u64()
            .ok_or_else(|| "缺少元素計數".into())
    }
    pub fn login(&mut self, admin: bool) -> Result<()> {
        self.role(if admin { "admin" } else { "outgoing" })
    }
    pub fn role(&mut self, role: &str) -> Result<()> {
        if !matches!(
            role,
            "admin" | "outgoing" | "incoming" | "executor" | "system"
        ) {
            return Err("角色不符".into());
        }
        let lead = if matches!(role, "admin" | "system") {
            "/admin"
        } else {
            ""
        };
        self.go(&format!("{lead}/login?role={role}"))?;
        self.tap("[data-fill-demo]")?;
        self.tap("form[data-role-login] button")?;
        self.wait(&format!("body[data-access=session][data-role={role}]"))?;
        self.ready()
    }
    pub fn fill(&mut self, sel: &str, val: &str) -> Result<()> {
        self.d
            .call(&self.frame, "fill", json!({"selector":sel,"value":val}))?;
        Ok(())
    }
    /// 只選本次驗收產生的本機進度檔，走真實 file 控件與網站的 change 處理。
    pub fn select_peer_file(&mut self, file: &Path) -> Result<()> {
        let local = file.canonicalize()?;
        if !local.is_file()
            || local.extension().and_then(|s| s.to_str()) != Some("json")
            || !matches!(
                local.file_name().and_then(|s| s.to_str()),
                Some("previous.json" | "current.json" | "unsupported.json")
            )
            || local
                .parent()
                .and_then(|p| p.parent())
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                != Some("peer-files")
        {
            return Err("只允許當次合成輸入檔案".into());
        }
        self.d.call(
            &self.frame,
            "setInputFiles",
            json!({"selector":"#peer-file[type=file]","strict":true,"localPaths":[local]}),
        )?;
        Ok(())
    }
    pub fn choose(&mut self, sel: &str, value: &str) -> Result<()> {
        let r = self.d.call(
            &self.frame,
            "selectOption",
            json!({"selector":sel,"options":[{"value":value}]}),
        )?;
        if r["values"][0] != value {
            return Err("選單無法選取指定選項".into());
        }
        Ok(())
    }
    pub fn settle(&mut self, ms: u64) -> Result<()> {
        if ms > 0 {
            thread::sleep(Duration::from_millis(ms))
        }
        if self.d.origin.starts_with("file:///") {
            return Ok(());
        }
        self.evaluate(
            "new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(()=>r(true))))",
        )?;
        Ok(())
    }
    pub fn center(&mut self, sel: &str) -> Result<()> {
        let expr=format!("(document.querySelector({})?.scrollIntoView({{behavior:'instant',block:'center'}}),true)",json!(sel));
        self.evaluate(&expr)?;
        self.settle(82)
    }
    pub fn reload(&mut self) -> Result<()> {
        self.d
            .call(&self.page, "reload", json!({"waitUntil":"load"}))?;
        self.ready()
    }
    pub fn wait_for(&mut self, expr: &str, what: &str) -> Result<()> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(17) {
            if self.evaluate(expr)? == true {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(70));
        }
        Err(format!("未符合預期：{what}").into())
    }
    pub fn evaluate(&mut self, expr: &str) -> Result<V> {
        let res=self.d.call(&self.frame,"evaluateExpression",json!({"expression":format!("(async()=>JSON.stringify(await ({expr})))()"),"isFunction":false,"arg":{"value":{"v":"undefined"},"handles":[]}}))?;
        let out = res["value"]["s"].as_str().ok_or("DOM 讀取沒有可用結果")?;
        Ok(serde_json::from_str(out)?)
    }
    // 暫存主文件物件，不改 DOM、站台進度或 local/sessionStorage。
    // WebKit 的 timeOrigin 在同頁內可能有微小差異，僅作觀察值。
    pub fn pin_document(&mut self) -> Result<V> {
        self.evaluate("Object.defineProperty(window,Symbol.for('handoff.webcheck.document'),{value:document,configurable:true})===window")?;
        let before = self.document_identity()?;
        if before["sameObject"] != true
            || !before["href"].is_string()
            || !before["timeOrigin"].is_number()
        {
            return Err("無法留存當前主文件參照".into());
        }
        Ok(before)
    }
    pub fn document_identity(&mut self) -> Result<V> {
        self.evaluate("({sameObject:window[Symbol.for('handoff.webcheck.document')]===document,href:location.href,timeOrigin:performance.timeOrigin})")
    }
    pub fn unchanged_document(&mut self, before: &V) -> Result<bool> {
        let now = self.document_identity()?;
        Ok(now["sameObject"] == true && before["href"] == now["href"])
    }
    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        self.d.call(
            &self.page,
            "setViewportSize",
            json!({"viewportSize":{"width":width,"height":height}}),
        )?;
        Ok(())
    }
    pub fn shot(&mut self, file: &Path, w: u32, h: u32) -> Result<()> {
        let r = self.d.call(
            &self.page,
            "screenshot",
            json!({"type":"png","scale":"css"}),
        )?;
        let bytes = decode64(r["binary"].as_str().ok_or("截圖回應無圖檔")?)?;
        if bytes.len() < 33
            || !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
            || bytes[16..20] != w.to_be_bytes()
            || bytes[20..24] != h.to_be_bytes()
        {
            return Err("截圖大小或 PNG 格式不合".into());
        }
        let mut out = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(file)?;
        out.write_all(&bytes)?;
        Ok(())
    }
}
fn audio_show(data: &[u8]) -> bool {
    matches!(
        data,
        b"action=show&consent=yes" | b"consent=yes&action=show"
    )
}
fn uses_model(raw: &[u8]) -> bool {
    raw.split(|b| *b == b'&').any(|p| p == b"action=model")
        || raw.first() == Some(&b'{')
            && serde_json::from_slice::<V>(raw).is_ok_and(|v| v["action"] == "model")
}
fn trial_id(endpoint: &str, raw: &[u8]) -> Option<&'static str> {
    let mut params = std::str::from_utf8(raw)
        .ok()?
        .split('&')
        .collect::<Vec<_>>();
    params.sort_unstable();
    match (endpoint, params.as_slice()) {
        ("/case/DEMO-01/action", ["action=model", "confirmed=true", revision])
            if revision.strip_prefix("revision=").is_some_and(|v| {
                !v.is_empty() && v.len() <= 18 && v.bytes().all(|b| b.is_ascii_digit())
            }) =>
        {
            Some("DEMO-01")
        }
        ("/audio-lab", ["action=retry", "consent=yes", "id=T01"]) => Some("T01"),
        ("/admin/golden/run", ["case=G01", "consent=yes", "mode=blind"]) => Some("G01"),
        ("/admin/golden/run", ["case=G09", "consent=yes", "mode=blind"]) => Some("G09"),
        _ => None,
    }
}
pub(crate) fn decode64(input: &str) -> Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(input.len() * 3 / 4);
    let mut bits = 0;
    let mut acc = 0u32;
    for b in input.bytes() {
        let a = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return Err("圖檔編碼無效".into()),
        };
        acc = (acc << 6) | a as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            buf.push((acc >> bits) as u8);
        }
    }
    Ok(buf)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closed_trial_allowlist() {
        assert!(uses_model(b"revision=0&confirmed=true&action=model"));
        assert!(uses_model(br#"{"action":"model","id":"EVAL-04"}"#));
        assert!(!uses_model(
            br#"{"action":"edit","payload":{"text":"action=model"}}"#
        ));
        assert!(!uses_model(b"revision=0&confirmed=true&action=generate"));
        assert_eq!(
            trial_id("/audio-lab", b"action=retry&id=T01&consent=yes"),
            Some("T01")
        );
        assert_eq!(
            trial_id("/admin/golden/run", b"mode=blind&case=G09&consent=yes"),
            Some("G09")
        );
        assert_eq!(
            trial_id("/admin/golden/run", b"mode=blind&case=G01&consent=yes"),
            Some("G01")
        );
        for denied in [
            "mode=sample&case=G01&consent=yes",
            "mode=blind&case=G03&consent=yes",
            "mode=blind&case=G09",
            "mode=blind&case=G09&consent=yes&extra=1",
        ] {
            assert!(trial_id("/admin/golden/run", denied.as_bytes()).is_none())
        }
        assert!(trial_id("/audio-lab", b"action=retry&id=T02&consent=yes").is_none());
        assert_eq!(
            trial_id(
                "/case/DEMO-01/action",
                b"revision=0&confirmed=true&action=model"
            ),
            Some("DEMO-01")
        );
        for body in [
            "revision=0&action=model",
            "revision=0&confirmed=true&action=generate",
            "revision=0&confirmed=true&action=model&unattended=yes",
        ] {
            assert_eq!(trial_id("/case/DEMO-01/action", body.as_bytes()), None);
        }
        let key = crate::live::fallback_permission("DEMO-01-B-ONCE", &["chrome"]).unwrap();
        assert!(key.allowed("DEMO-01", &[]));
        assert!(!key.allowed("DEMO-01", &["DEMO-01".to_string()]));
        assert!(!key.allowed("G01", &[]));
        assert!(crate::live::fallback_permission("T01-G01-G09-ONCE", &["chrome"]).is_err());
        assert!(crate::live::fallback_permission("DEMO-01-B-ONCE", &["chrome", "webkit"]).is_err());
    }
    #[test]
    fn synthetic_view_only() {
        assert!(audio_show(b"action=show&consent=yes"));
        assert!(audio_show(b"consent=yes&action=show"));
        for bad in [
            "action=show",
            "action=retry&consent=yes",
            "action=show&consent=yes&action=retry",
            "action=show&consent=no",
        ] {
            assert!(!audio_show(bad.as_bytes()))
        }
    }
    #[test]
    fn binary_header() {
        assert_eq!(decode64("UklGRg==").unwrap(), b"RIFF");
        assert!(decode64("!").is_err());
    }
}
