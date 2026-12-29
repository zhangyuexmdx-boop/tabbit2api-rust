use std::ffi::OsString;
use std::io::Write;
use std::net::{Ipv6Addr, SocketAddr, TcpListener};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

const ROOT: &str = match option_env!("RUST_ANYTHING_REPO") {
    Some(root) => root,
    None => concat!(env!("CARGO_MANIFEST_DIR"), "/../.."),
};
const RUN: &[&str] = &["node", "rust/record-start.mjs", "{port}"];
const FALLBACK_LOG: &str = "RUST_ANYTHING_FALLBACK_LOG";
const READY: Option<&str> = Some("GET /health");

fn resolve(word: &str, port: u16) -> OsString {
    let word = word.replace("{port}", &port.to_string());
    if word.starts_with('-') {
        return word.into();
    }
    let path = Path::new(ROOT).join(&word);
    let looks_like_path = word.contains('/') || word.contains('\\') || path.is_file();
    if looks_like_path && path.exists() {
        return std::path::absolute(&path).unwrap_or(path).into_os_string();
    }
    word.into()
}

fn log() -> Option<std::fs::File> {
    let path = std::env::var_os(FALLBACK_LOG)?;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()
}

/// Tells `rust-anything app replay` this build counts its fallbacks, even when it makes none.
pub fn report_fallbacks() {
    let _ = log();
}

/// The original server, started on a free port of its own.
#[derive(Clone)]
pub struct Original {
    /// Interior mutability: a replacement original answers on a new port.
    base: Arc<std::sync::RwLock<String>>,
    client: reqwest::Client,
    child: Arc<Running>,
    /// Serialises restarts, so concurrent fallbacks start one original, not several.
    restart: Arc<tokio::sync::Mutex<()>>,
}

/// Headers a hop-by-hop transport owns, which the original sets itself.
const HOP: &[&str] = &[
    "host",
    "connection",
    "keep-alive",
    "proxy-connection",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "content-length",
];

impl Original {
    /// Reads a JSON document from the original, sending the caller's headers.
    pub async fn get_json(
        &self,
        path: &str,
        headers: &axum::http::HeaderMap,
    ) -> Result<serde_json::Value, String> {
        self.send_json(axum::http::Method::GET, path, headers, Vec::new())
            .await
    }

    /// Sends `body` to the original and reads its JSON answer.
    pub async fn post_json(
        &self,
        path: &str,
        headers: &axum::http::HeaderMap,
        body: Vec<u8>,
    ) -> Result<serde_json::Value, String> {
        self.send_json(axum::http::Method::POST, path, headers, body)
            .await
    }

    async fn send_json(
        &self,
        method: axum::http::Method,
        path: &str,
        headers: &axum::http::HeaderMap,
        body: Vec<u8>,
    ) -> Result<serde_json::Value, String> {
        let mut request = self
            .client
            .request(method, format!("{}{path}", self.base()))
            .body(body);
        for (name, value) in headers {
            let lower = name.as_str().to_ascii_lowercase();
            if HOP.contains(&lower.as_str()) {
                continue;
            }
            request = request.header(name, value);
        }
        let answer = request.send().await.map_err(|error| error.to_string())?;
        let text = answer.text().await.map_err(|error| error.to_string())?;
        serde_json::from_str(&text).map_err(|error| error.to_string())
    }
}

/// The original this process started, so a unit can reach it without the router's state.
static RUNNING: std::sync::OnceLock<Original> = std::sync::OnceLock::new();

pub fn running() -> Option<Original> {
    RUNNING.get().cloned()
}

/// The original's process and the processes it started, stopped when the last handle goes.
struct Running(Mutex<Option<Child>>);

impl Running {
    fn signal(&self, signal: &str) {
        if let Ok(slot) = self.0.lock()
            && let Some(child) = slot.as_ref()
        {
            #[cfg(unix)]
            let _ = Command::new("kill")
                .args([signal, "--", &format!("-{}", child.id())])
                .stderr(Stdio::null())
                .status();
            #[cfg(windows)]
            if signal == "-KILL" {
                let _ = Command::new("taskkill")
                    .args(["/T", "/F", "/PID", &child.id().to_string()])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
    }

    fn exited(&self) -> Option<std::process::ExitStatus> {
        let mut slot = self.0.lock().ok()?;
        slot.as_mut()?.try_wait().ok().flatten()
    }

    fn alive(&self) -> bool {
        let Ok(mut slot) = self.0.lock() else {
            return false;
        };
        match slot.as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => false,
        }
    }

    fn take(&self) -> Option<Child> {
        self.0.lock().ok()?.take()
    }

    fn replace(&self, child: Child) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = Some(child);
        }
    }

    fn stop(&self) {
        self.signal("-KILL");
        if let Ok(mut slot) = self.0.lock()
            && let Some(mut child) = slot.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Set by Ctrl-C or SIGTERM, which the original also gets: SIGTERM only while it starts, so
/// once it serves, the open requests finish before it stops.
static STOPPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn stopping() -> bool {
    STOPPING.load(std::sync::atomic::Ordering::Relaxed)
}

/// A port free on both loopback addresses.
fn free_port() -> u16 {
    for _ in 0..16 {
        let v4 = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let port = v4.local_addr().expect("a free port").port();
        match TcpListener::bind(SocketAddr::from((Ipv6Addr::LOCALHOST, port))) {
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => continue,
            _ => return port,
        }
    }
    panic!("no free loopback port");
}

impl Original {
    pub async fn start() -> Self {
        let client = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(10))
            // A thinking-mode session can run for minutes; 60s cut real answers off and surfaced as 502.
            // This matches the gateway's own TABBIT_SEND_TIMEOUT_MS default (10 minutes).
            .read_timeout(Duration::from_secs(600))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("an HTTP client");
        let (base, child) = Self::spawn(&client).await.expect("starting the original");
        let original = Original {
            base: Arc::new(std::sync::RwLock::new(base)),
            client,
            child: Arc::new(Running(Mutex::new(Some(child)))),
            restart: Arc::new(tokio::sync::Mutex::new(())),
        };
        let _ = RUNNING.set(original.clone());
        original
    }

    /// Starts one original on a fresh port and waits until it answers.
    async fn spawn(client: &reqwest::Client) -> Result<(String, Child), String> {
        let (program, rest) = RUN.split_first().expect("the original's command");
        let mut attempt = 0;
        'start: loop {
            attempt += 1;
            let port = free_port();
            let mut command = Command::new(resolve(program, port));
            command
                .args(rest.iter().map(|w| resolve(w, port)))
                .args(std::env::args_os().skip(1))
                .current_dir(ROOT)
                .env("PORT", port.to_string())
                .env_remove(FALLBACK_LOG)
                .env_remove(journal::ENV)
                // The pipe stays open for as long as this process holds the child, and the OS
                // closes it even on a hard kill, so the original can exit with its parent.
                .env("TABBIT_PARENT_WATCH", "1")
                .stdin(Stdio::piped());
            #[cfg(unix)]
            std::os::unix::process::CommandExt::process_group(&mut command, 0);
            #[cfg(unix)]
            let (mut interrupt, mut terminate) = {
                use tokio::signal::unix::{SignalKind, signal};
                (
                    signal(SignalKind::interrupt()).expect("a SIGINT handler"),
                    signal(SignalKind::terminate()).expect("a SIGTERM handler"),
                )
            };
            let child = command
                .spawn()
                .map_err(|error| format!("starting the original: {error}"))?;
            let running = Arc::new(Running(Mutex::new(Some(child))));
            #[cfg(unix)]
            {
                let running = Arc::downgrade(&running);
                tokio::spawn(async move {
                    let signal = tokio::select! {
                        _ = interrupt.recv() => "-INT",
                        _ = terminate.recv() => "-TERM",
                    };
                    STOPPING.store(true, std::sync::atomic::Ordering::Relaxed);
                    if (signal == "-INT" || !STARTED.load(std::sync::atomic::Ordering::Relaxed))
                        && let Some(running) = running.upgrade()
                    {
                        running.signal(signal);
                    }
                });
            }
            let deadline = Instant::now().checked_add(Duration::from_secs(150));
            loop {
                let mut up = None;
                for host in ["127.0.0.1", "[::1]"] {
                    // Each attempt gets only the budget that is left, so a connect that never
                    // answers still honours `--ready-timeout`.
                    let left = deadline.map_or(Duration::from_secs(5), |d| {
                        d.saturating_duration_since(Instant::now())
                            .min(Duration::from_secs(5))
                    });
                    let answers = if let Some(request) = READY {
                        // A framework opens the port before its routes answer, so the configured
                        // request has to succeed: an open port alone is not ready.
                        let (method, path) = request.split_once(' ').unwrap_or(("GET", request));
                        let method = reqwest::Method::from_bytes(method.as_bytes())
                            .unwrap_or(reqwest::Method::GET);
                        let url = format!("http://{host}:{port}{path}");
                        left > Duration::ZERO
                            && tokio::time::timeout(left, client.request(method, url).send())
                                .await
                                .is_ok_and(|r| r.is_ok_and(|resp| resp.status().is_success()))
                    } else {
                        let ip = host.trim_matches(['[', ']']);
                        left > Duration::ZERO
                            && tokio::time::timeout(
                                left,
                                tokio::net::TcpStream::connect((ip, port)),
                            )
                            .await
                            .is_ok_and(|r| r.is_ok())
                    };
                    if answers {
                        up = Some(host);
                        break;
                    }
                }
                if STOPPING.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err(format!("stopped before the original listened on port {port}"));
                }
                if let Some(status) = running.exited() {
                    let taken = std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
                        || std::net::TcpStream::connect((Ipv6Addr::LOCALHOST, port)).is_ok();
                    if taken && attempt < 3 {
                        continue 'start;
                    }
                    return Err(format!(
                        "the original exited ({status}) before listening on port {port}"
                    ));
                }
                if let Some(host) = up {
                    STARTED.store(true, std::sync::atomic::Ordering::Relaxed);
                    let child = running
                        .take()
                        .ok_or_else(|| "the original's process went missing".to_string())?;
                    return Ok((format!("http://{host}:{port}"), child));
                }
                if !deadline.is_none_or(|d| Instant::now() < d) {
                    return Err(format!("the original did not listen on port {port}"));
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }

    /// The original's current base URL, which changes when a replacement starts.
    fn base(&self) -> String {
        self.base
            .read()
            .map(|base| base.clone())
            .unwrap_or_default()
    }

    /// Restarts an original that has exited; `false` when it was alive or the restart failed.
    pub async fn restart_if_dead(&self) -> bool {
        let _guard = self.restart.lock().await;
        if self.child.alive() {
            return false;
        }
        let _ = self.child.take();
        eprintln!("front door: the original exited; starting a replacement");
        self.replace_original().await
    }

    /// Answers a lightweight liveness probe; a hung original still owns its port.
    pub async fn responsive(&self) -> bool {
        let base = self.base();
        if base.is_empty() {
            return false;
        }
        let probe = self
            .client
            .get(format!("{base}/__rust/alive"))
            .timeout(Duration::from_secs(3))
            .send();
        matches!(
            tokio::time::timeout(Duration::from_secs(4), probe).await,
            Ok(Ok(answer)) if answer.status().is_success()
        )
    }

    /// Replaces a live but unresponsive original.
    pub async fn restart(&self) -> bool {
        let _guard = self.restart.lock().await;
        self.child.stop();
        let _ = self.child.take();
        eprintln!("front door: the original stopped answering; restarting");
        self.replace_original().await
    }

    async fn replace_original(&self) -> bool {
        match Self::spawn(&self.client).await {
            Ok((base, child)) => {
                if let Ok(mut slot) = self.base.write() {
                    *slot = base.clone();
                }
                self.child.replace(child);
                eprintln!("front door: the original is serving at {base}");
                true
            }
            Err(error) => {
                eprintln!("front door: could not restart the original: {error}");
                false
            }
        }
    }

    /// Restarts the original when it has exited; a cheap check while it is alive.
    pub async fn ensure_alive(&self) -> bool {
        if self.child.alive() {
            return false;
        }
        self.restart_if_dead().await
    }

    pub fn stop(&self) {
        self.child.stop();
    }
}

/// Writes the journal line off the async workers (the file system may be slow) and waits for it
/// before the answer goes out, so a client that has its answer finds the line written.
async fn journal_http(
    method: &str,
    target: &str,
    sent: &Option<axum::body::Bytes>,
    status: Option<u16>,
) {
    if let Some(sent) = sent {
        let (method, target, sent) = (method.to_string(), target.to_string(), sent.clone());
        let _ = tokio::task::spawn_blocking(move || {
            journal::record_http(&method, &target, &sent, status);
        })
        .await;
    }
}

/// Sends the request to the original and passes its answer through. Each call is one fallback.
/// The path `normalizedPathname` (`src/http-utils.js:52`) leaves for the router.
fn normalized_path(raw: &str) -> String {
    match raw.strip_prefix("/v1/v1/") {
        Some(rest) => format!("/v1/{rest}"),
        None => raw.to_string(),
    }
}

/// Whether the original answers this path itself, at any method (the Rust router keys on method
/// already). A dot segment, backslash or other URL normalization lets the original resolve it.
fn answers_by_original(raw: &str) -> bool {
    let path = normalized_path(raw);
    if path.contains('\\')
        || path
            .split('/')
            .any(|segment| segment == "." || segment == "..")
    {
        return true;
    }
    path == "/health"
        || path == "/dashboard"
        || path == "/stats"
        || path == "/debug"
        || path.starts_with("/__rust/")
        || path == "/v1/models"
        || path.starts_with("/v1/models/")
        || path == "/v1/quotas"
        || path == "/v1/messages"
        || path == "/v1/messages/count_tokens"
        || path == "/v1/responses"
        || path == "/v1/chat/completions"
        || path == "/v1/realtime"
        || path == "/v1/assistants"
        || path.starts_with("/v1/assistants/")
        || path == "/v1/threads"
        || path.starts_with("/v1/threads/")
}

/// `writeJson(res, 404, { error: "not_found" })` (`src/gateway-app.js`).
fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        "{\"error\":\"not_found\"}".to_string(),
    )
        .into_response()
}

/// Tunnels a WebSocket upgrade (`/v1/realtime`) to the original. reqwest cannot forward an
/// upgrade, so the handshake is replayed over a raw TCP stream and the two sockets are then
/// piped together.
async fn proxy_websocket(original: Original, req: Request) -> Response {
    use axum::http::{HeaderName, HeaderValue};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let Some(on_upgrade) = req.extensions().get::<hyper::upgrade::OnUpgrade>().cloned() else {
        return (
            StatusCode::BAD_GATEWAY,
            "front door: websocket upgrade is unavailable",
        )
            .into_response();
    };
    let (parts, _body) = req.into_parts();
    let target = parts
        .uri
        .path_and_query()
        .map_or("/", |p| p.as_str())
        .to_string();
    let base = original.base();
    let Some(addr) = base.strip_prefix("http://") else {
        return (StatusCode::BAD_GATEWAY, "front door: invalid original address")
            .into_response();
    };
    let Ok(mut upstream) = tokio::net::TcpStream::connect(addr).await else {
        return (StatusCode::BAD_GATEWAY, "front door: original is unreachable")
            .into_response();
    };
    let mut handshake = format!("{} {} HTTP/1.1\r\n", parts.method, target);
    for (name, value) in &parts.headers {
        if name == header::CONTENT_LENGTH {
            continue;
        }
        if let Ok(text) = value.to_str() {
            handshake.push_str(&format!("{}: {}\r\n", name.as_str(), text));
        }
    }
    handshake.push_str("\r\n");
    if upstream.write_all(handshake.as_bytes()).await.is_err() {
        return (StatusCode::BAD_GATEWAY, "front door: websocket handshake failed")
            .into_response();
    }

    let mut buffer = Vec::new();
    let mut chunk = [0u8; 2048];
    let split = loop {
        match upstream.read(&mut chunk).await {
            Ok(0) => break None,
            Ok(n) => {
                buffer.extend_from_slice(&chunk[..n]);
                if let Some(index) = buffer
                    .windows(4)
                    .position(|window| window == b"\r\n\r\n")
                {
                    break Some(index + 4);
                }
                if buffer.len() > 64 * 1024 {
                    break None;
                }
            }
            Err(_) => break None,
        }
    };
    let Some(split) = split else {
        return (StatusCode::BAD_GATEWAY, "front door: original did not answer the upgrade")
            .into_response();
    };
    let head = String::from_utf8_lossy(&buffer[..split]).to_string();
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .and_then(|code| StatusCode::from_u16(code).ok())
        .unwrap_or(StatusCode::BAD_GATEWAY);
    let leftover = buffer[split..].to_vec();

    if status != StatusCode::SWITCHING_PROTOCOLS {
        let body = String::from_utf8_lossy(&buffer[..]).to_string();
        return (status, body).into_response();
    }

    let mut response = Response::builder().status(StatusCode::SWITCHING_PROTOCOLS);
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let Ok(name) = HeaderName::from_bytes(name.trim().as_bytes()) else {
            continue;
        };
        let Ok(value) = HeaderValue::from_str(value.trim()) else {
            continue;
        };
        if name == header::CONTENT_LENGTH || name == header::TRANSFER_ENCODING {
            continue;
        }
        response = response.header(name, value);
    }
    let response = response
        .body(Body::empty())
        .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response());

    tokio::spawn(async move {
        let Ok(upgraded) = on_upgrade.await else {
            return;
        };
        let mut client = hyper_util::rt::TokioIo::new(upgraded);
        if !leftover.is_empty() && client.write_all(&leftover).await.is_err() {
            return;
        }
        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
    });
    response
}

pub async fn proxy(State(original): State<Original>, req: Request) -> Response {
    // `normalizedPathname` (`src/http-utils.js:52`) collapses a leading `/v1/v1/`, then the
    // route table in `src/gateway-app.js` answers a fixed set; every other path is its plain
    // `{"error":"not_found"}` 404. Answering it here saves a round trip to the original.
    if !answers_by_original(req.uri().path()) {
        return not_found();
    }
    if req
        .headers()
        .get(header::UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
    {
        return proxy_websocket(original, req).await;
    }
    let (parts, body) = req.into_parts();
    let target = parts
        .uri
        .path_and_query()
        .map_or("/", |p| p.as_str())
        .to_string();
    if let Some(mut file) = log() {
        let _ = writeln!(file, "{} {target}", parts.method);
    }
    let Ok(body) = axum::body::to_bytes(body, 64 * 1024 * 1024).await else {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            "front door: request body too large or unreadable",
        )
            .into_response();
    };
    let method = parts.method.to_string();
    let sent = journal::enabled().then(|| body.clone());
    // A crashed original is replaced before the request and once more on a connection failure,
    // so a dead child no longer turns every fallback into a 502 until a manual restart.
    let _ = original.ensure_alive().await;
    let conn_headers: Vec<String> = parts
        .headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(','))
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();
    let mut last_error = String::new();
    for attempt in 0..2 {
        let mut request = original
            .client
            .request(parts.method.clone(), format!("{}{target}", original.base()))
            .body(body.clone());
        for (name, value) in &parts.headers {
            let lower = name.as_str().to_ascii_lowercase();
            let hop = matches!(
                lower.as_str(),
                "host"
                    | "connection"
                    | "keep-alive"
                    | "proxy-connection"
                    | "proxy-authenticate"
                    | "proxy-authorization"
                    | "te"
                    | "trailer"
                    | "transfer-encoding"
                    | "upgrade"
                    | "content-length"
            ) || conn_headers.iter().any(|h| h == &lower);
            if !hop {
                request = request.header(name, value);
            }
        }
        match request.send().await {
            Ok(answer) => {
                let status = answer.status();
                let mut response = Response::builder().status(status);
                for (name, value) in answer.headers() {
                    if name != header::TRANSFER_ENCODING && name != header::CONNECTION {
                        response = response.header(name, value);
                    }
                }
                // The body is streamed through, so the journal notes the status the original
                // announced: a body that breaks off later reaches the client under that status too.
                journal_http(&method, &target, &sent, Some(status.as_u16())).await;
                return response
                    .body(Body::new(reqwest::Body::from(answer)))
                    .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response());
            }
            Err(error) => {
                last_error = error.to_string();
                if attempt == 0 && original.restart_if_dead().await {
                    continue;
                }
                break;
            }
        }
    }
    journal_http(&method, &target, &sent, None).await;
    (
        StatusCode::BAD_GATEWAY,
        format!("front door: the original did not answer: {last_error}"),
    )
        .into_response()
}

#[allow(dead_code)]
mod journal {
    // The fallback journal of a generated front door. This one file is the whole writer: it is pasted
    // into the CLI and the HTTP front door (`include_str!`) and also included by the strict reader of
    // `obligations fallbacks`, which takes its bounds (`MAX_FILE`, `MAX_LINE`, the status range) from
    // here, so the writer never produces a line the reader refuses.
    //
    // It stays out of the way: when `RUST_ANYTHING_FALLBACK_JOURNAL` names no file nothing happens, and
    // when it does, every error is swallowed. The line is written once the original's outcome is known
    // (a command's exit code; a request's status, before its body streams through), in one
    // `write_all`, to a file opened for appending. Never the content of a stdin or a body, nor a
    // header: a length and a FNV-1a 64 digest. No `serde_json`: the generated crate does not have it.

    use std::ffi::OsString;
    use std::io::Write;

    pub const ENV: &str = "RUST_ANYTHING_FALLBACK_JOURNAL";
    /// A journal that already holds this much takes no more lines.
    pub const MAX_FILE: u64 = 1024 * 1024;
    /// A line longer than this is replaced by a `skipped` line.
    pub const MAX_LINE: usize = 64 * 1024;
    /// The HTTP statuses a line carries (hyper accepts 100 to 999). Any other status is written as no
    /// answer. The reader of `obligations fallbacks` takes its bounds from here.
    pub const HTTP_STATUS_MIN: u16 = 100;
    pub const HTTP_STATUS_MAX: u16 = 999;

    /// FNV-1a 64 as 16 lowercase hexadecimal digits.
    pub fn fnv(bytes: &[u8]) -> String {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for b in bytes {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        format!("{hash:016x}")
    }

    /// The file named by the variable, when it names one.
    fn target() -> Option<OsString> {
        std::env::var_os(ENV).filter(|path| !path.is_empty())
    }

    pub fn enabled() -> bool {
        target().is_some()
    }

    /// `text` as a JSON string: `"` and `\` escaped, characters below 0x20 as `\u00XX`, the rest as is.
    fn quote(text: &str, out: &mut String) {
        out.push('"');
        for c in text.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
                c => out.push(c),
            }
        }
        out.push('"');
    }

    /// The line of one fallback of a command line. `stdin` is what the front door sent to the original,
    /// when it read it first.
    pub fn cli_line(args: &[OsString], stdin: Option<&[u8]>, status: u8) -> String {
        let mut lossy = false;
        let mut line = String::from("{\"v\":1,\"kind\":\"cli\",\"args\":[");
        for (i, arg) in args.iter().enumerate() {
            if i > 0 {
                line.push(',');
            }
            match arg.to_str() {
                Some(text) => quote(text, &mut line),
                None => {
                    lossy = true;
                    quote(&arg.to_string_lossy(), &mut line);
                }
            }
        }
        line.push(']');
        if lossy {
            line.push_str(",\"lossy\":true");
        }
        if let Some(input) = stdin {
            line.push_str(&format!(
                ",\"stdin_bytes\":{},\"stdin_fnv\":\"{}\"",
                input.len(),
                fnv(input)
            ));
        }
        line.push_str(&format!(",\"status\":{status}}}"));
        bounded(line)
    }

    /// The line of one fallback of an HTTP request. `status` is absent when the original did not answer.
    pub fn http_line(method: &str, path: &str, body: &[u8], status: Option<u16>) -> String {
        if !path.starts_with('/') {
            return skipped(path.len(), path.as_bytes());
        }
        let status = status.filter(|s| (HTTP_STATUS_MIN..=HTTP_STATUS_MAX).contains(s));
        let mut line = String::from("{\"v\":1,\"kind\":\"http\",\"method\":");
        quote(method, &mut line);
        line.push_str(",\"path\":");
        quote(path, &mut line);
        if !body.is_empty() {
            line.push_str(&format!(
                ",\"body_bytes\":{},\"body_fnv\":\"{}\"",
                body.len(),
                fnv(body)
            ));
        }
        if let Some(status) = status {
            line.push_str(&format!(",\"status\":{status}"));
        }
        line.push('}');
        bounded(line)
    }

    /// The line standing for what was not written: its size and the FNV-1a 64 digest of it, so that two
    /// different fallbacks of one size are two different entries to the reader.
    fn skipped(bytes: usize, what: &[u8]) -> String {
        format!(
            "{{\"v\":1,\"kind\":\"skipped\",\"bytes\":{bytes},\"fnv\":\"{}\"}}",
            fnv(what)
        )
    }

    fn bounded(line: String) -> String {
        if line.len() > MAX_LINE {
            skipped(line.len(), line.as_bytes())
        } else {
            line
        }
    }

    /// Whether `file` is the file behind this process's stdout or stderr (same device and inode): a
    /// journal named like the redirected output would add its line to what the program prints.
    #[cfg(unix)]
    fn is_standard_stream(file: &std::fs::File) -> bool {
        use std::os::fd::AsFd;
        use std::os::unix::fs::MetadataExt;
        let Ok(mine) = file.metadata() else {
            return true;
        };
        [
            std::io::stdout().as_fd().try_clone_to_owned(),
            std::io::stderr().as_fd().try_clone_to_owned(),
        ]
        .into_iter()
        .flatten()
        .any(|fd| {
            std::fs::File::from(fd)
                .metadata()
                .is_ok_and(|m| m.dev() == mine.dev() && m.ino() == mine.ino())
        })
    }

    #[cfg(not(unix))]
    fn is_standard_stream(_file: &std::fs::File) -> bool {
        false
    }

    /// Appends `line` and a newline in one write to the regular file `path`, unless the journal is
    /// already full. Never opens anything else: a named pipe with no reader would hold the process, and
    /// `/dev/stdout` would add the line to the output. Every failure is swallowed.
    pub fn append_to(path: &std::ffi::OsStr, line: &str) {
        match std::fs::metadata(path) {
            Ok(meta) if meta.is_file() => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => return,
        }
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let Ok(mut file) = options.open(path) else {
            return;
        };
        // The path may have changed between the two looks: judge what was opened.
        match file.metadata() {
            Ok(meta) if meta.is_file() && meta.len() < MAX_FILE => {}
            _ => return,
        }
        if is_standard_stream(&file) {
            return;
        }
        let mut bytes = Vec::with_capacity(line.len() + 1);
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        let _ = file.write_all(&bytes);
    }

    fn append(line: &str) {
        if let Some(path) = target() {
            append_to(&path, line);
        }
    }

    /// One fallback of a command line, after the original returned `status`.
    pub fn record_cli(args: &[OsString], stdin: Option<&[u8]>, status: u8) {
        if enabled() {
            append(&cli_line(args, stdin, status));
        }
    }

    /// One fallback of an HTTP request, after the original answered `status` (or did not).
    pub fn record_http(method: &str, path: &str, body: &[u8], status: Option<u16>) {
        if enabled() {
            append(&http_line(method, path, body, status));
        }
    }
}

/// Ctrl-C or SIGTERM: stop taking requests and finish the open ones.
pub async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("a SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
