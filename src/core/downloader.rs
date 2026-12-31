use std::collections::VecDeque;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

use super::config::{
    AppConfig, ProxyType, DEFAULT_DOWNLOAD_THREADS, MAX_DOWNLOAD_THREADS, MIN_DOWNLOAD_THREADS,
};
use super::proxy::{build_download_ureq_agent, current_effective_proxy_url};

const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 12;
const DEFAULT_READ_TIMEOUT_SECS: u64 = 15;
const DEFAULT_MIN_CHUNK_SIZE: u64 = 512 * 1024;
const DEFAULT_MAX_CHUNK_SIZE: u64 = 4 * 1024 * 1024;
const READ_BUF_SIZE: usize = 32 * 1024;
const BACKOFF_MS: &[u64] = &[500, 1000, 2000, 4000, 6000, 8000, 10_000, 10_000];
const MAX_NET_RESETS: u32 = 5;
const GLOBAL_STALL_TIMEOUT: Duration = Duration::from_secs(180);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);
const PROXY_POLL_INTERVAL: Duration = Duration::from_millis(500);
const NET_CHANGE_STALL_INTERRUPT: Duration = Duration::from_millis(1500);

const REASON_NONE: u8 = 0;
const REASON_NETWORK: u8 = 1;
const REASON_PROXY: u8 = 2;

#[derive(Debug, Clone)]
pub struct DownloadOptions {
    pub url: String,
    pub dest_path: PathBuf,
    pub expected_size: u64,
    pub max_bytes: u64,
    pub threads: u8,
    pub auto_reconnect: bool,
    pub user_agent: String,
    pub connect_timeout_secs: u64,
    pub read_timeout_secs: u64,
    pub min_chunk_size: u64,
    pub max_chunk_size: u64,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            url: String::new(),
            dest_path: PathBuf::new(),
            expected_size: 0,
            max_bytes: 1024 * 1024 * 1024,
            threads: DEFAULT_DOWNLOAD_THREADS,
            auto_reconnect: true,
            user_agent: format!("Scrshot-App/{} (Windows x64)", super::config::APP_VERSION),
            connect_timeout_secs: DEFAULT_CONNECT_TIMEOUT_SECS,
            read_timeout_secs: DEFAULT_READ_TIMEOUT_SECS,
            min_chunk_size: DEFAULT_MIN_CHUNK_SIZE,
            max_chunk_size: DEFAULT_MAX_CHUNK_SIZE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadPhase {
    Connecting,
    Downloading,
    Reconnecting,
}

#[derive(Debug, Clone)]
pub struct DownloadProgress {
    pub phase: DownloadPhase,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_mbs: f64,
    pub active_threads: u8,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadError {
    Cancelled,
    HttpStatus { code: u16, message: String },
    SizeExceeded,
    RemoteChanged,
    Io(String),
    Network(String),
}

impl fmt::Display for DownloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => write!(f, "已取消下载"),
            Self::HttpStatus { message, .. } => write!(f, "{message}"),
            Self::SizeExceeded => write!(f, "下载文件超过安全大小上限"),
            Self::RemoteChanged => write!(f, "远端文件已发生变化，请重新点击下载"),
            Self::Io(msg) => write!(f, "{msg}"),
            Self::Network(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for DownloadError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChunkRange {
    pub start: u64,
    pub end: u64, // inclusive
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChangeReason {
    None,
    Network,
    SystemProxy,
}

impl ChangeReason {
    fn from_u8(v: u8) -> Self {
        match v {
            REASON_NETWORK => Self::Network,
            REASON_PROXY => Self::SystemProxy,
            _ => Self::None,
        }
    }
}

pub(crate) fn format_network_error(raw: &str) -> String {
    let low = raw.to_ascii_lowercase();
    if low.contains("close_notify")
        || low.contains("unexpected eof")
        || low.contains("unexpected-eof")
    {
        "连接被远端意外关闭 (TLS 中断)".into()
    } else if low.contains("timed out") || low.contains("timeout") {
        "网络连接超时".into()
    } else if low.contains("connection reset")
        || low.contains("broken pipe")
        || low.contains("forcibly closed")
        || low.contains("os error 10054")
    {
        "连接被重置".into()
    } else if low.contains("connection refused") || low.contains("os error 10061") {
        "无法连接服务器或代理端口".into()
    } else if low.contains("dns") || low.contains("resolve") || low.contains("no such host") {
        "域名解析失败".into()
    } else if low.contains("network is unreachable") || low.contains("os error 10051") {
        "网络不可达".into()
    } else {
        raw.trim().to_string()
    }
}

/// Parse HTTP `Content-Range` header, e.g. `bytes 0-0/12345` or `bytes 0-99/*`.
pub(crate) fn parse_content_range(val: &str) -> Option<(u64, u64, Option<u64>)> {
    let s = val.trim();
    if s.len() < 6 {
        return None;
    }
    let (unit, rest) = s.split_once(char::is_whitespace)?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (range_part, total_part) = rest.trim().split_once('/')?;
    let (start_s, end_s) = range_part.trim().split_once('-')?;
    let start = start_s.trim().parse::<u64>().ok()?;
    let end = end_s.trim().parse::<u64>().ok()?;
    if start > end {
        return None;
    }
    let total_trimmed = total_part.trim();
    let total = if total_trimmed == "*" {
        None
    } else {
        let t = total_trimmed.parse::<u64>().ok()?;
        if t <= end {
            return None;
        }
        Some(t)
    };
    Some((start, end, total))
}

pub(crate) fn plan_chunks(
    total_size: u64,
    threads: u8,
    min_chunk: u64,
    max_chunk: u64,
) -> VecDeque<ChunkRange> {
    let mut chunks = VecDeque::new();
    if total_size == 0 {
        return chunks;
    }
    let eff_threads =
        (threads as u64).clamp(MIN_DOWNLOAD_THREADS as u64, MAX_DOWNLOAD_THREADS as u64);
    let min_c = min_chunk.max(1);
    let max_c = max_chunk.max(min_c);

    if eff_threads <= 1 || total_size < min_c.saturating_mul(2) {
        chunks.push_back(ChunkRange {
            start: 0,
            end: total_size - 1,
        });
        return chunks;
    }

    let target_parts = eff_threads.saturating_mul(4).max(1);
    let chunk_size = (total_size / target_parts).clamp(min_c, max_c);
    let mut start = 0u64;
    while start < total_size {
        let end = start
            .saturating_add(chunk_size)
            .saturating_sub(1)
            .min(total_size - 1);
        chunks.push_back(ChunkRange { start, end });
        start = end.saturating_add(1);
    }
    chunks
}

fn is_strong_etag(tag: &str) -> bool {
    let t = tag.trim();
    !t.is_empty() && !t.starts_with("W/") && !t.starts_with("w/")
}

fn etags_conflict(old: &Option<String>, new: &Option<String>) -> bool {
    match (old.as_deref(), new.as_deref()) {
        (Some(a), Some(b)) if is_strong_etag(a) && is_strong_etag(b) => a.trim() != b.trim(),
        _ => false,
    }
}

fn is_hard_http_status(code: u16) -> bool {
    matches!(code, 400 | 401 | 403 | 404 | 405 | 451)
}

fn is_redirect_expired_status(code: u16) -> bool {
    matches!(code, 401 | 403 | 404 | 410)
}

fn is_retryable_http_status(code: u16) -> bool {
    matches!(code, 408 | 429 | 500 | 502 | 503 | 504)
}

struct NetworkMonitorInner {
    event_gen: AtomicU64,
    net_gen: AtomicU64,
    proxy_gen: AtomicU64,
    last_reason: AtomicU8,
    state: Mutex<u64>,
    cvar: Condvar,
}

impl NetworkMonitorInner {
    fn bump(&self, is_proxy: bool) {
        if is_proxy {
            self.proxy_gen.fetch_add(1, Ordering::AcqRel);
            self.last_reason.store(REASON_PROXY, Ordering::Release);
        } else {
            self.net_gen.fetch_add(1, Ordering::AcqRel);
            self.last_reason.store(REASON_NETWORK, Ordering::Release);
        }
        let next = self.event_gen.fetch_add(1, Ordering::AcqRel) + 1;
        if let Ok(mut g) = self.state.lock() {
            *g = next;
            self.cvar.notify_all();
        }
    }

    fn wake(&self) {
        if let Ok(_g) = self.state.lock() {
            self.cvar.notify_all();
        }
    }
}

#[cfg(windows)]
struct MibRegistration {
    handle: windows::Win32::Foundation::HANDLE,
    ctx: *mut Arc<NetworkMonitorInner>,
}

#[cfg(windows)]
unsafe impl Send for MibRegistration {}
#[cfg(windows)]
unsafe impl Sync for MibRegistration {}

#[cfg(windows)]
impl Drop for MibRegistration {
    fn drop(&mut self) {
        use windows::Win32::NetworkManagement::IpHelper::CancelMibChangeNotify2;
        unsafe {
            // CancelMibChangeNotify2 synchronously waits for in-flight callbacks to complete
            // before returning, so reclaiming ctx afterwards is safe against UAF.
            let _ = CancelMibChangeNotify2(self.handle);
            let _ = Box::from_raw(self.ctx);
        }
    }
}

#[cfg(windows)]
unsafe extern "system" fn on_unicast_ip_change(
    callercontext: *const core::ffi::c_void,
    _row: *const windows::Win32::NetworkManagement::IpHelper::MIB_UNICASTIPADDRESS_ROW,
    _notificationtype: windows::Win32::NetworkManagement::IpHelper::MIB_NOTIFICATION_TYPE,
) {
    if callercontext.is_null() {
        return;
    }
    let arc_ref = &*(callercontext as *const Arc<NetworkMonitorInner>);
    arc_ref.bump(false);
}

#[cfg(windows)]
unsafe extern "system" fn on_route_change(
    callercontext: *const core::ffi::c_void,
    _row: *const windows::Win32::NetworkManagement::IpHelper::MIB_IPFORWARD_ROW2,
    _notificationtype: windows::Win32::NetworkManagement::IpHelper::MIB_NOTIFICATION_TYPE,
) {
    if callercontext.is_null() {
        return;
    }
    let arc_ref = &*(callercontext as *const Arc<NetworkMonitorInner>);
    arc_ref.bump(false);
}

pub(crate) struct NetworkMonitor {
    inner: Arc<NetworkMonitorInner>,
    proxy_debounce: Duration,
    network_debounce: Duration,
    #[cfg(windows)]
    _registrations: Vec<MibRegistration>,
}

impl NetworkMonitor {
    pub(crate) fn new(enable_os_hooks: bool) -> Self {
        let inner = Arc::new(NetworkMonitorInner {
            event_gen: AtomicU64::new(0),
            net_gen: AtomicU64::new(0),
            proxy_gen: AtomicU64::new(0),
            last_reason: AtomicU8::new(REASON_NONE),
            state: Mutex::new(0),
            cvar: Condvar::new(),
        });

        #[cfg(windows)]
        let mut registrations = Vec::new();
        #[cfg(windows)]
        if enable_os_hooks {
            use windows::Win32::Foundation::{HANDLE, NO_ERROR};
            use windows::Win32::NetworkManagement::IpHelper::{
                NotifyRouteChange2, NotifyUnicastIpAddressChange,
            };
            use windows::Win32::Networking::WinSock::AF_UNSPEC;

            let ip_ctx = Box::into_raw(Box::new(Arc::clone(&inner)));
            let mut ip_handle = HANDLE::default();
            let ip_status = unsafe {
                NotifyUnicastIpAddressChange(
                    AF_UNSPEC,
                    Some(on_unicast_ip_change),
                    Some(ip_ctx as *const core::ffi::c_void),
                    false,
                    &mut ip_handle,
                )
            };
            if ip_status == NO_ERROR {
                registrations.push(MibRegistration {
                    handle: ip_handle,
                    ctx: ip_ctx,
                });
            } else {
                unsafe {
                    let _ = Box::from_raw(ip_ctx);
                }
                crate::log_warn!(
                    "[Downloader] NotifyUnicastIpAddressChange 注册失败: {}",
                    ip_status.0
                );
            }

            let route_ctx = Box::into_raw(Box::new(Arc::clone(&inner)));
            let mut route_handle = HANDLE::default();
            let route_status = unsafe {
                NotifyRouteChange2(
                    AF_UNSPEC,
                    Some(on_route_change),
                    route_ctx as *const core::ffi::c_void,
                    false,
                    &mut route_handle,
                )
            };
            if route_status == NO_ERROR {
                registrations.push(MibRegistration {
                    handle: route_handle,
                    ctx: route_ctx,
                });
            } else {
                unsafe {
                    let _ = Box::from_raw(route_ctx);
                }
                crate::log_warn!(
                    "[Downloader] NotifyRouteChange2 注册失败: {}",
                    route_status.0
                );
            }
        }
        #[cfg(not(windows))]
        let _ = enable_os_hooks;

        Self {
            inner,
            proxy_debounce: Duration::from_millis(200),
            network_debounce: Duration::from_millis(600),
            #[cfg(windows)]
            _registrations: registrations,
        }
    }

    #[cfg(test)]
    pub(crate) fn new_manual_for_test() -> Arc<Self> {
        let mut m = Self::new(false);
        m.proxy_debounce = Duration::from_millis(20);
        m.network_debounce = Duration::from_millis(30);
        Arc::new(m)
    }

    #[cfg(test)]
    pub(crate) fn signal_network_change(&self) {
        self.inner.bump(false);
    }

    pub(crate) fn signal_proxy_change(&self) {
        self.inner.bump(true);
    }

    pub(crate) fn wake_all(&self) {
        self.inner.wake();
    }

    pub(crate) fn event_gen(&self) -> u64 {
        self.inner.event_gen.load(Ordering::Acquire)
    }

    pub(crate) fn proxy_gen(&self) -> u64 {
        self.inner.proxy_gen.load(Ordering::Acquire)
    }

    pub(crate) fn last_reason(&self) -> ChangeReason {
        ChangeReason::from_u8(self.inner.last_reason.load(Ordering::Acquire))
    }

    /// Wait up to `timeout` for `event_gen > seen_event_gen` or `stop == true`.
    /// Returns `true` if a new network/proxy change event occurred.
    pub(crate) fn wait_for_change_or_timeout(
        &self,
        seen_event_gen: u64,
        timeout: Duration,
        stop: &AtomicBool,
    ) -> bool {
        let deadline = Instant::now() + timeout;
        let slice = Duration::from_millis(100);
        let mut guard = match self.inner.state.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        loop {
            if stop.load(Ordering::Relaxed) {
                return false;
            }
            if *guard > seen_event_gen {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return self.event_gen() > seen_event_gen;
            }
            let wait_for = (deadline - now).min(slice);
            let (next_guard, _) = match self.inner.cvar.wait_timeout(guard, wait_for) {
                Ok(res) => res,
                Err(e) => e.into_inner(),
            };
            guard = next_guard;
        }
    }

    pub(crate) fn debounce_after_change(&self, reason: ChangeReason, stop: &AtomicBool) {
        let settle = match reason {
            ChangeReason::SystemProxy => self.proxy_debounce,
            _ => self.network_debounce,
        };
        let cap = (settle.saturating_mul(3)).min(Duration::from_millis(1500));
        let start = Instant::now();
        let mut last_gen = self.event_gen();
        loop {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let elapsed = start.elapsed();
            if elapsed >= cap {
                return;
            }
            let remaining_cap = cap - elapsed;
            let wait_for = settle.min(remaining_cap);
            let changed = self.wait_for_change_or_timeout(last_gen, wait_for, stop);
            if changed {
                last_gen = self.event_gen();
            } else {
                return;
            }
        }
    }
}

#[derive(Debug, Clone)]
struct TargetSnapshot {
    resolved_url: String,
    etag: Option<String>,
    total_size: u64,
    refresh_gen: u64,
}

struct SharedTarget {
    origin_url: String,
    user_agent: String,
    max_bytes: u64,
    connect_timeout_secs: u64,
    read_timeout_secs: u64,
    snapshot: RwLock<TargetSnapshot>,
    refresh_lock: Mutex<()>,
}

impl SharedTarget {
    fn current(&self) -> TargetSnapshot {
        self.snapshot
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn refresh_if_stale(
        &self,
        cfg: &AppConfig,
        failed_refresh_gen: u64,
    ) -> Result<TargetSnapshot, DownloadError> {
        let _guard = self.refresh_lock.lock().unwrap_or_else(|e| e.into_inner());
        let cur = self.current();
        if cur.refresh_gen > failed_refresh_gen {
            return Ok(cur);
        }

        let agent = build_download_ureq_agent(
            cfg,
            self.connect_timeout_secs,
            self.read_timeout_secs,
            self.origin_url.starts_with("https://"),
        );
        let resp = agent
            .get(&self.origin_url)
            .set("User-Agent", &self.user_agent)
            .set("Accept-Encoding", "identity")
            .set("Range", "bytes=0-0")
            .call()
            .map_err(|e| map_ureq_err(e, "刷新下载地址失败"))?;

        if resp.status() != 206 {
            return Err(DownloadError::RemoteChanged);
        }
        let content_range = resp
            .header("content-range")
            .and_then(parse_content_range)
            .ok_or(DownloadError::RemoteChanged)?;
        let Some(new_total) = content_range.2 else {
            return Err(DownloadError::RemoteChanged);
        };
        if new_total > self.max_bytes {
            return Err(DownloadError::SizeExceeded);
        }
        let new_etag = resp.header("etag").map(|s| s.to_string());
        if new_total != cur.total_size || etags_conflict(&cur.etag, &new_etag) {
            return Err(DownloadError::RemoteChanged);
        }
        let new_url = resp.get_url().to_string();
        drop(resp);

        let updated = TargetSnapshot {
            resolved_url: new_url,
            etag: new_etag.or(cur.etag),
            total_size: new_total,
            refresh_gen: cur.refresh_gen + 1,
        };
        *self.snapshot.write().unwrap_or_else(|e| e.into_inner()) = updated.clone();
        Ok(updated)
    }
}

fn map_http_status_err(code: u16, context: &str) -> DownloadError {
    if is_hard_http_status(code) || !is_retryable_http_status(code) {
        DownloadError::HttpStatus {
            code,
            message: format!("下载异常: HTTP {code}"),
        }
    } else {
        DownloadError::Network(format!("{context}: HTTP {code}"))
    }
}

fn map_ureq_err(err: ureq::Error, context: &str) -> DownloadError {
    match err {
        ureq::Error::Status(code, _) => map_http_status_err(code, context),
        ureq::Error::Transport(t) => {
            let raw = t.to_string();
            crate::log_warn!("[Downloader] {context}: {raw}");
            DownloadError::Network(format_network_error(&raw))
        }
    }
}

enum ProbeResult {
    RangeSupported {
        resolved_url: String,
        etag: Option<String>,
        total_size: u64,
    },
    SingleStream {
        response: Box<ureq::Response>,
        total_size: Option<u64>,
    },
}

fn probe_target(agent: &ureq::Agent, opts: &DownloadOptions) -> Result<ProbeResult, DownloadError> {
    let resp = agent
        .get(&opts.url)
        .set("User-Agent", &opts.user_agent)
        .set("Accept-Encoding", "identity")
        .set("Range", "bytes=0-0")
        .call();

    match resp {
        Ok(r) => {
            let status = r.status();
            if status == 206 {
                if let Some((_, _, Some(total))) =
                    r.header("content-range").and_then(parse_content_range)
                {
                    if total == 0 {
                        return Err(DownloadError::Network("远端文件大小为 0".into()));
                    }
                    if total > opts.max_bytes {
                        return Err(DownloadError::SizeExceeded);
                    }
                    let resolved_url = r.get_url().to_string();
                    let etag = r.header("etag").map(|s| s.to_string());
                    // Consume the 1-byte body so the keep-alive connection stays clean if possible.
                    let mut discard = [0u8; 16];
                    let _ = r.into_reader().read(&mut discard);
                    return Ok(ProbeResult::RangeSupported {
                        resolved_url,
                        etag,
                        total_size: total,
                    });
                }
            }
            if status == 200 {
                let total_opt = r
                    .header("content-length")
                    .and_then(|v| v.parse::<u64>().ok());
                if let Some(t) = total_opt {
                    if t > opts.max_bytes {
                        return Err(DownloadError::SizeExceeded);
                    }
                }
                return Ok(ProbeResult::SingleStream {
                    response: Box::new(r),
                    total_size: total_opt,
                });
            }
            Err(DownloadError::HttpStatus {
                code: status,
                message: format!("下载异常: HTTP {status}"),
            })
        }
        Err(ureq::Error::Status(416, _)) => {
            let r = agent
                .get(&opts.url)
                .set("User-Agent", &opts.user_agent)
                .set("Accept-Encoding", "identity")
                .call()
                .map_err(|e| map_ureq_err(e, "单流回退请求失败"))?;
            let total_opt = r
                .header("content-length")
                .and_then(|v| v.parse::<u64>().ok());
            if let Some(t) = total_opt {
                if t > opts.max_bytes {
                    return Err(DownloadError::SizeExceeded);
                }
            }
            Ok(ProbeResult::SingleStream {
                response: Box::new(r),
                total_size: total_opt,
            })
        }
        Err(e) => Err(map_ureq_err(e, "建立下载连接失败")),
    }
}

fn check_global_stall(start: Instant, last_progress_ms: &AtomicU64) -> bool {
    let last_ms = last_progress_ms.load(Ordering::Acquire);
    let now_ms = start.elapsed().as_millis() as u64;
    now_ms.saturating_sub(last_ms) >= GLOBAL_STALL_TIMEOUT.as_millis() as u64
}

fn note_progress(start: Instant, last_progress_ms: &AtomicU64) {
    let now_ms = start.elapsed().as_millis() as u64;
    last_progress_ms.store(now_ms, Ordering::Release);
}

#[allow(clippy::too_many_arguments)]
fn download_single_stream<F>(
    initial_resp: Option<ureq::Response>,
    initial_total: Option<u64>,
    opts: &DownloadOptions,
    cfg: &AppConfig,
    cancel: Arc<AtomicBool>,
    monitor: Arc<NetworkMonitor>,
    mut on_progress: F,
) -> Result<u64, DownloadError>
where
    F: FnMut(DownloadProgress),
{
    let start = Instant::now();
    let last_progress_ms = AtomicU64::new(0);
    let mut consecutive_failures = 0usize;
    let mut net_resets = 0u32;
    let mut last_reset_event_gen = monitor.event_gen();
    let mut pending_resp = initial_resp;
    let mut total_hint = initial_total.unwrap_or(opts.expected_size);
    let mut speed_t = Instant::now();
    let mut speed_bytes = 0u64;
    let mut speed_mbs = 0.0;
    let mut seen_event_gen = monitor.event_gen();
    let mut seen_proxy_gen = monitor.proxy_gen();
    let mut last_proxy_url = current_effective_proxy_url(cfg);
    let mut last_proxy_poll = Instant::now();

    let res = (|| -> Result<u64, DownloadError> {
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(DownloadError::Cancelled);
            }
            let cur_proxy_gen = monitor.proxy_gen();
            let resp = if let Some(r) = pending_resp.take() {
                r
            } else {
                let agent = build_download_ureq_agent(
                    cfg,
                    opts.connect_timeout_secs,
                    opts.read_timeout_secs,
                    opts.url.starts_with("https://"),
                );
                match agent
                    .get(&opts.url)
                    .set("User-Agent", &opts.user_agent)
                    .set("Accept-Encoding", "identity")
                    .call()
                {
                    Ok(r) => r,
                    Err(e) => {
                        let derr = map_ureq_err(e, "单流下载失败");
                        let retryable = matches!(derr, DownloadError::Network(_));
                        if !opts.auto_reconnect || !retryable {
                            return Err(derr);
                        }
                        let cur_event_gen = monitor.event_gen();
                        if cur_event_gen > last_reset_event_gen && net_resets < MAX_NET_RESETS {
                            net_resets += 1;
                            last_reset_event_gen = cur_event_gen;
                            consecutive_failures = 0;
                        }
                        if consecutive_failures >= BACKOFF_MS.len()
                            || check_global_stall(start, &last_progress_ms)
                        {
                            return Err(derr);
                        }
                        let delay = Duration::from_millis(BACKOFF_MS[consecutive_failures]);
                        consecutive_failures += 1;
                        let msg = if cur_event_gen > seen_event_gen {
                            seen_event_gen = cur_event_gen;
                            "检测到网络变化，正在重新下载…"
                        } else {
                            "连接中断，正在自动重连…"
                        };
                        on_progress(DownloadProgress {
                            phase: DownloadPhase::Reconnecting,
                            downloaded_bytes: 0,
                            total_bytes: total_hint,
                            speed_mbs: 0.0,
                            active_threads: 1,
                            message: msg.into(),
                        });
                        if monitor.wait_for_change_or_timeout(seen_event_gen, delay, &cancel) {
                            let reason = monitor.last_reason();
                            seen_event_gen = monitor.event_gen();
                            monitor.debounce_after_change(reason, &cancel);
                            if seen_event_gen > last_reset_event_gen && net_resets < MAX_NET_RESETS
                            {
                                net_resets += 1;
                                last_reset_event_gen = seen_event_gen;
                                consecutive_failures = 0;
                            }
                        }
                        continue;
                    }
                }
            };

            let content_len = resp
                .header("content-length")
                .and_then(|v| v.parse::<u64>().ok());
            if let Some(cl) = content_len {
                if cl > opts.max_bytes {
                    return Err(DownloadError::SizeExceeded);
                }
                total_hint = cl;
            }
            let mut file = File::create(&opts.dest_path)
                .map_err(|e| DownloadError::Io(format!("无法创建临时下载文件: {e}")))?;
            let mut reader = resp.into_reader();
            let mut buf = [0u8; READ_BUF_SIZE];
            let mut received = 0u64;
            let mut stream_err: Option<DownloadError> = None;

            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err(DownloadError::Cancelled);
                }
                if opts.auto_reconnect
                    && cfg.proxy_type == ProxyType::System
                    && last_proxy_poll.elapsed() >= PROXY_POLL_INTERVAL
                {
                    last_proxy_poll = Instant::now();
                    let now_proxy = current_effective_proxy_url(cfg);
                    if now_proxy != last_proxy_url {
                        last_proxy_url = now_proxy;
                        monitor.signal_proxy_change();
                    }
                }
                if opts.auto_reconnect && monitor.proxy_gen() > cur_proxy_gen {
                    seen_proxy_gen = monitor.proxy_gen();
                    stream_err = Some(DownloadError::Network("系统代理已变更".into()));
                    break;
                }
                match reader.read(&mut buf) {
                    Ok(0) => {
                        if let Some(expected) = content_len {
                            if received < expected {
                                stream_err = Some(DownloadError::Network(
                                    "连接被远端意外关闭 (内容不完整)".into(),
                                ));
                            }
                        }
                        break;
                    }
                    Ok(n) => {
                        consecutive_failures = 0;
                        received = received.saturating_add(n as u64);
                        if received > opts.max_bytes {
                            return Err(DownloadError::SizeExceeded);
                        }
                        file.write_all(&buf[..n])
                            .map_err(|e| DownloadError::Io(format!("写入临时文件失败: {e}")))?;
                        note_progress(start, &last_progress_ms);
                        let elapsed = speed_t.elapsed();
                        if elapsed >= PROGRESS_INTERVAL {
                            let delta = received.saturating_sub(speed_bytes);
                            speed_mbs = (delta as f64 / (1024.0 * 1024.0))
                                / elapsed.as_secs_f64().max(1e-6);
                            speed_t = Instant::now();
                            speed_bytes = received;
                            let pct = if total_hint > 0 {
                                ((received as f64 / total_hint as f64) * 100.0).clamp(0.0, 99.0)
                                    as i32
                            } else {
                                0
                            };
                            on_progress(DownloadProgress {
                                phase: DownloadPhase::Downloading,
                                downloaded_bytes: received,
                                total_bytes: total_hint,
                                speed_mbs,
                                active_threads: 1,
                                message: if speed_mbs > 0.01 {
                                    format!("{pct}% · {speed_mbs:.2} MB/s")
                                } else {
                                    format!("{pct}%")
                                },
                            });
                        }
                    }
                    Err(e) => {
                        let raw = e.to_string();
                        crate::log_warn!("[Downloader] 单流读取中断: {raw}");
                        stream_err = Some(DownloadError::Network(format_network_error(&raw)));
                        break;
                    }
                }
            }

            if let Some(err) = stream_err {
                drop(file);
                if !opts.auto_reconnect {
                    return Err(err);
                }
                let cur_event_gen = monitor.event_gen();
                if cur_event_gen > last_reset_event_gen && net_resets < MAX_NET_RESETS {
                    net_resets += 1;
                    last_reset_event_gen = cur_event_gen;
                    consecutive_failures = 0;
                }
                if consecutive_failures >= BACKOFF_MS.len()
                    || check_global_stall(start, &last_progress_ms)
                {
                    return Err(err);
                }
                let delay = Duration::from_millis(BACKOFF_MS[consecutive_failures]);
                consecutive_failures += 1;
                let msg = if monitor.proxy_gen() > seen_proxy_gen || cur_proxy_gen != seen_proxy_gen
                {
                    seen_proxy_gen = monitor.proxy_gen();
                    "检测到代理变化，正在自动重连…"
                } else if cur_event_gen > seen_event_gen {
                    seen_event_gen = cur_event_gen;
                    "检测到网络变化，正在自动重连…"
                } else {
                    "连接中断，正在自动重连…"
                };
                on_progress(DownloadProgress {
                    phase: DownloadPhase::Reconnecting,
                    downloaded_bytes: 0,
                    total_bytes: total_hint,
                    speed_mbs: 0.0,
                    active_threads: 1,
                    message: msg.into(),
                });
                let wait_res = monitor.wait_for_change_or_timeout(seen_event_gen, delay, &cancel);
                if wait_res {
                    let reason = monitor.last_reason();
                    seen_event_gen = monitor.event_gen();
                    monitor.debounce_after_change(reason, &cancel);
                }
                continue;
            }

            file.flush()
                .map_err(|e| DownloadError::Io(format!("刷新临时文件失败: {e}")))?;
            return Ok(received);
        }
    })();

    if res.is_err() {
        let _ = fs::remove_file(&opts.dest_path);
    }
    res
}

struct WorkerState {
    opts: DownloadOptions,
    cfg: AppConfig,
    target: Arc<SharedTarget>,
    queue: Arc<Mutex<VecDeque<ChunkRange>>>,
    monitor: Arc<NetworkMonitor>,
    abort: Arc<AtomicBool>,
    downloaded: Arc<AtomicU64>,
    reconnecting_workers: Arc<AtomicU32>,
    active_workers: Arc<AtomicU32>,
    last_progress_ms: Arc<AtomicU64>,
    first_error: Arc<Mutex<Option<DownloadError>>>,
    start: Instant,
}

impl WorkerState {
    fn record_error(&self, err: DownloadError) {
        let mut g = self.first_error.lock().unwrap_or_else(|e| e.into_inner());
        if g.is_none() {
            *g = Some(err);
        }
        self.abort.store(true, Ordering::Release);
        self.monitor.wake_all();
    }
}

struct ActiveWorkerGuard {
    state: Arc<WorkerState>,
}

impl Drop for ActiveWorkerGuard {
    fn drop(&mut self) {
        let prev = self.state.active_workers.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 && self.state.abort.load(Ordering::Acquire) {
            let _ = fs::remove_file(&self.state.opts.dest_path);
        }
    }
}

struct ReconnectFlagGuard<'a> {
    counter: &'a AtomicU32,
    active: bool,
}

impl<'a> ReconnectFlagGuard<'a> {
    fn new(counter: &'a AtomicU32) -> Self {
        counter.fetch_add(1, Ordering::AcqRel);
        Self {
            counter,
            active: true,
        }
    }
    fn clear(&mut self) {
        if self.active {
            self.counter.fetch_sub(1, Ordering::AcqRel);
            self.active = false;
        }
    }
}

impl Drop for ReconnectFlagGuard<'_> {
    fn drop(&mut self) {
        self.clear();
    }
}

fn run_range_worker(state: Arc<WorkerState>) {
    let _worker_guard = ActiveWorkerGuard {
        state: Arc::clone(&state),
    };
    let mut file = match OpenOptions::new().write(true).open(&state.opts.dest_path) {
        Ok(f) => f,
        Err(e) => {
            state.record_error(DownloadError::Io(format!("无法打开临时下载文件: {e}")));
            return;
        }
    };

    let mut agent = build_download_ureq_agent(
        &state.cfg,
        state.opts.connect_timeout_secs,
        state.opts.read_timeout_secs,
        state.opts.url.starts_with("https://"),
    );
    let mut agent_event_gen = state.monitor.event_gen();
    let mut agent_proxy_gen = state.monitor.proxy_gen();
    let mut buf = [0u8; READ_BUF_SIZE];

    loop {
        if state.abort.load(Ordering::Acquire) {
            return;
        }
        let chunk = {
            let mut q = state.queue.lock().unwrap_or_else(|e| e.into_inner());
            q.pop_front()
        };
        let Some(chunk) = chunk else {
            return;
        };

        let mut next_offset = chunk.start;
        let mut consecutive_failures = 0usize;
        let mut net_resets = 0u32;
        let mut last_reset_event_gen = agent_event_gen;
        let mut chunk_last_data = Instant::now();

        while next_offset <= chunk.end {
            if state.abort.load(Ordering::Acquire) {
                return;
            }

            let cur_event_gen = state.monitor.event_gen();
            let cur_proxy_gen = state.monitor.proxy_gen();
            if cur_event_gen > agent_event_gen || cur_proxy_gen > agent_proxy_gen {
                agent = build_download_ureq_agent(
                    &state.cfg,
                    state.opts.connect_timeout_secs,
                    state.opts.read_timeout_secs,
                    state.opts.url.starts_with("https://"),
                );
                agent_event_gen = cur_event_gen;
                agent_proxy_gen = cur_proxy_gen;
            }

            let snap = state.target.current();
            let range_header = format!("bytes={next_offset}-{}", chunk.end);
            let resp_res = agent
                .get(&snap.resolved_url)
                .set("User-Agent", &state.opts.user_agent)
                .set("Accept-Encoding", "identity")
                .set("Range", &range_header)
                .call();

            let resp = match resp_res {
                Ok(r) => r,
                Err(ureq::Error::Status(code, _)) => {
                    if snap.resolved_url != state.target.origin_url
                        && is_redirect_expired_status(code)
                    {
                        if state.abort.load(Ordering::Acquire) {
                            return;
                        }
                        if let Err(err) =
                            state.target.refresh_if_stale(&state.cfg, snap.refresh_gen)
                        {
                            if state.abort.load(Ordering::Acquire) {
                                return;
                            }
                            if !state.opts.auto_reconnect
                                || !matches!(err, DownloadError::Network(_))
                            {
                                state.record_error(err);
                                return;
                            }
                            if !wait_retry(
                                &state,
                                &mut consecutive_failures,
                                &mut net_resets,
                                &mut last_reset_event_gen,
                                &mut agent,
                                &mut agent_event_gen,
                                &mut agent_proxy_gen,
                                err,
                            ) {
                                return;
                            }
                        }
                        continue;
                    }
                    let derr = map_http_status_err(code, "分片下载失败");
                    if !state.opts.auto_reconnect || !is_retryable_http_status(code) {
                        state.record_error(derr);
                        return;
                    }
                    if !wait_retry(
                        &state,
                        &mut consecutive_failures,
                        &mut net_resets,
                        &mut last_reset_event_gen,
                        &mut agent,
                        &mut agent_event_gen,
                        &mut agent_proxy_gen,
                        derr,
                    ) {
                        return;
                    }
                    continue;
                }
                Err(e) => {
                    let derr = map_ureq_err(e, "分片连接失败");
                    if !state.opts.auto_reconnect {
                        state.record_error(derr);
                        return;
                    }
                    if !wait_retry(
                        &state,
                        &mut consecutive_failures,
                        &mut net_resets,
                        &mut last_reset_event_gen,
                        &mut agent,
                        &mut agent_event_gen,
                        &mut agent_proxy_gen,
                        derr,
                    ) {
                        return;
                    }
                    continue;
                }
            };

            let status = resp.status();
            let valid_status = status == 206
                || (status == 200 && next_offset == 0 && chunk.end + 1 == snap.total_size);
            if !valid_status {
                let err =
                    DownloadError::Network(format!("服务端返回了非预期状态码: HTTP {status}"));
                if !state.opts.auto_reconnect {
                    state.record_error(err);
                    return;
                }
                if !wait_retry(
                    &state,
                    &mut consecutive_failures,
                    &mut net_resets,
                    &mut last_reset_event_gen,
                    &mut agent,
                    &mut agent_event_gen,
                    &mut agent_proxy_gen,
                    err,
                ) {
                    return;
                }
                continue;
            }

            if status == 206 {
                if let Some((start_b, _end_b, total_opt)) =
                    resp.header("content-range").and_then(parse_content_range)
                {
                    if start_b != next_offset {
                        state.record_error(DownloadError::RemoteChanged);
                        return;
                    }
                    if let Some(t) = total_opt {
                        if t != snap.total_size {
                            state.record_error(DownloadError::RemoteChanged);
                            return;
                        }
                    }
                }
            }

            if let Err(e) = file.seek(SeekFrom::Start(next_offset)) {
                state.record_error(DownloadError::Io(format!("定位临时文件偏移失败: {e}")));
                return;
            }

            let mut reader = resp.into_reader();
            let mut retry_err: Option<DownloadError> = None;

            while next_offset <= chunk.end {
                if state.abort.load(Ordering::Acquire) {
                    return;
                }
                if state.opts.auto_reconnect && state.monitor.proxy_gen() > agent_proxy_gen {
                    retry_err = Some(DownloadError::Network("系统代理已变更".into()));
                    break;
                }
                if state.opts.auto_reconnect
                    && state.monitor.event_gen() > agent_event_gen
                    && chunk_last_data.elapsed() >= NET_CHANGE_STALL_INTERRUPT
                {
                    retry_err = Some(DownloadError::Network("检测到网络变化".into()));
                    break;
                }

                let remaining = (chunk.end - next_offset + 1) as usize;
                let max_read = remaining.min(buf.len());
                match reader.read(&mut buf[..max_read]) {
                    Ok(0) => {
                        retry_err = Some(DownloadError::Network(
                            "连接被远端意外关闭 (TLS 中断)".into(),
                        ));
                        break;
                    }
                    Ok(n) => {
                        if state.abort.load(Ordering::Acquire) {
                            return;
                        }
                        let take = n.min(remaining);
                        if let Err(e) = file.write_all(&buf[..take]) {
                            state.record_error(DownloadError::Io(format!("写入临时文件失败: {e}")));
                            return;
                        }
                        next_offset = next_offset.saturating_add(take as u64);
                        state.downloaded.fetch_add(take as u64, Ordering::Relaxed);
                        note_progress(state.start, &state.last_progress_ms);
                        chunk_last_data = Instant::now();
                        consecutive_failures = 0;
                    }
                    Err(e) => {
                        let raw = e.to_string();
                        crate::log_warn!(
                            "[Downloader] 分片 [{}-{}] 在偏移 {next_offset} 中断: {raw}",
                            chunk.start,
                            chunk.end
                        );
                        retry_err = Some(DownloadError::Network(format_network_error(&raw)));
                        break;
                    }
                }
            }

            if let Some(err) = retry_err {
                if !state.opts.auto_reconnect {
                    state.record_error(err);
                    return;
                }
                if !wait_retry(
                    &state,
                    &mut consecutive_failures,
                    &mut net_resets,
                    &mut last_reset_event_gen,
                    &mut agent,
                    &mut agent_event_gen,
                    &mut agent_proxy_gen,
                    err,
                ) {
                    return;
                }
            }
        }
        debug_assert_eq!(next_offset, chunk.end + 1);
    }
}

#[allow(clippy::too_many_arguments)]
fn wait_retry(
    state: &WorkerState,
    consecutive_failures: &mut usize,
    net_resets: &mut u32,
    last_reset_event_gen: &mut u64,
    agent: &mut ureq::Agent,
    agent_event_gen: &mut u64,
    agent_proxy_gen: &mut u64,
    err: DownloadError,
) -> bool {
    if state.abort.load(Ordering::Acquire) {
        return false;
    }

    let cur_event_gen = state.monitor.event_gen();
    if cur_event_gen > *last_reset_event_gen && *net_resets < MAX_NET_RESETS {
        *net_resets += 1;
        *last_reset_event_gen = cur_event_gen;
        *consecutive_failures = 0;
    }

    if *consecutive_failures >= BACKOFF_MS.len()
        || check_global_stall(state.start, &state.last_progress_ms)
    {
        state.record_error(err);
        return false;
    }

    let delay = Duration::from_millis(BACKOFF_MS[*consecutive_failures]);
    *consecutive_failures += 1;

    let mut flag = ReconnectFlagGuard::new(&state.reconnecting_workers);
    let seen_before_wait = cur_event_gen;
    let changed = state
        .monitor
        .wait_for_change_or_timeout(seen_before_wait, delay, &state.abort);
    if state.abort.load(Ordering::Acquire) {
        return false;
    }
    if changed {
        let reason = state.monitor.last_reason();
        state.monitor.debounce_after_change(reason, &state.abort);
        if state.abort.load(Ordering::Acquire) {
            return false;
        }
        let after_gen = state.monitor.event_gen();
        if after_gen > *last_reset_event_gen && *net_resets < MAX_NET_RESETS {
            *net_resets += 1;
            *last_reset_event_gen = after_gen;
            *consecutive_failures = 0;
        }
    }
    flag.clear();

    let new_event_gen = state.monitor.event_gen();
    let new_proxy_gen = state.monitor.proxy_gen();
    *agent = build_download_ureq_agent(
        &state.cfg,
        state.opts.connect_timeout_secs,
        state.opts.read_timeout_secs,
        state.opts.url.starts_with("https://"),
    );
    *agent_event_gen = new_event_gen;
    *agent_proxy_gen = new_proxy_gen;

    // On network or proxy change, refresh redirected target URL via single-flight if needed.
    if new_event_gen > seen_before_wait {
        let snap = state.target.current();
        if snap.resolved_url != state.target.origin_url {
            if let Err(DownloadError::RemoteChanged) =
                state.target.refresh_if_stale(&state.cfg, snap.refresh_gen)
            {
                state.record_error(DownloadError::RemoteChanged);
                return false;
            }
        }
    }
    true
}

pub fn download_file<F>(
    opts: &DownloadOptions,
    cfg: &AppConfig,
    cancel: Arc<AtomicBool>,
    on_progress: F,
) -> Result<u64, DownloadError>
where
    F: FnMut(DownloadProgress),
{
    let monitor = Arc::new(NetworkMonitor::new(opts.auto_reconnect));
    download_file_with_monitor(opts, cfg, cancel, monitor, on_progress)
}

pub(crate) fn download_file_with_monitor<F>(
    opts: &DownloadOptions,
    cfg: &AppConfig,
    cancel: Arc<AtomicBool>,
    monitor: Arc<NetworkMonitor>,
    mut on_progress: F,
) -> Result<u64, DownloadError>
where
    F: FnMut(DownloadProgress),
{
    let url = opts.url.trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(DownloadError::Network("下载地址无效".into()));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(DownloadError::Cancelled);
    }

    on_progress(DownloadProgress {
        phase: DownloadPhase::Connecting,
        downloaded_bytes: 0,
        total_bytes: opts.expected_size,
        speed_mbs: 0.0,
        active_threads: 0,
        message: "正在建立连接…".into(),
    });

    let mut initial_proxy = current_effective_proxy_url(cfg);
    let mut last_proxy_poll = Instant::now();
    let probe_start = Instant::now();
    let probe_last_progress = AtomicU64::new(0);
    let mut probe_failures = 0usize;
    let mut probe_net_resets = 0u32;
    let mut probe_reset_gen = monitor.event_gen();

    let probe = loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        let cfg_probe = cfg.clone();
        let opts_probe = opts.clone();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let agent = build_download_ureq_agent(
                &cfg_probe,
                opts_probe.connect_timeout_secs,
                opts_probe.read_timeout_secs,
                opts_probe.url.starts_with("https://"),
            );
            let _ = tx.send(probe_target(&agent, &opts_probe));
        });
        let probe_res = loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(DownloadError::Cancelled);
            }
            match rx.recv_timeout(Duration::from_millis(40)) {
                Ok(res) => break res,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    break Err(DownloadError::Network("建立下载连接失败".into()));
                }
            }
        };
        match probe_res {
            Ok(p) => break p,
            Err(err) => {
                if !opts.auto_reconnect || !matches!(err, DownloadError::Network(_)) {
                    return Err(err);
                }
                let cur_gen = monitor.event_gen();
                if cur_gen > probe_reset_gen && probe_net_resets < MAX_NET_RESETS {
                    probe_net_resets += 1;
                    probe_reset_gen = cur_gen;
                    probe_failures = 0;
                }
                if probe_failures >= BACKOFF_MS.len()
                    || check_global_stall(probe_start, &probe_last_progress)
                {
                    return Err(err);
                }
                let delay = Duration::from_millis(BACKOFF_MS[probe_failures]);
                probe_failures += 1;
                on_progress(DownloadProgress {
                    phase: DownloadPhase::Reconnecting,
                    downloaded_bytes: 0,
                    total_bytes: opts.expected_size,
                    speed_mbs: 0.0,
                    active_threads: 0,
                    message: "连接失败，正在自动重连…".into(),
                });
                if monitor.wait_for_change_or_timeout(cur_gen, delay, &cancel) {
                    let reason = monitor.last_reason();
                    monitor.debounce_after_change(reason, &cancel);
                }
            }
        }
    };

    let (resolved_url, etag, total_size) = match probe {
        ProbeResult::SingleStream {
            response,
            total_size,
        } => {
            return download_single_stream(
                Some(*response),
                total_size,
                opts,
                cfg,
                cancel,
                monitor,
                on_progress,
            );
        }
        ProbeResult::RangeSupported {
            resolved_url,
            etag,
            total_size,
        } => (resolved_url, etag, total_size),
    };

    let chunks = plan_chunks(
        total_size,
        opts.threads,
        opts.min_chunk_size,
        opts.max_chunk_size,
    );
    let eff_threads = (opts.threads as usize)
        .clamp(MIN_DOWNLOAD_THREADS as usize, MAX_DOWNLOAD_THREADS as usize)
        .min(chunks.len().max(1));

    // Pre-allocate destination file before spawning workers.
    {
        if let Some(parent) = opts.dest_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let file = File::create(&opts.dest_path)
            .map_err(|e| DownloadError::Io(format!("无法创建临时下载文件: {e}")))?;
        file.set_len(total_size)
            .map_err(|e| DownloadError::Io(format!("预分配下载文件失败: {e}")))?;
    }

    let start = Instant::now();
    let target = Arc::new(SharedTarget {
        origin_url: opts.url.clone(),
        user_agent: opts.user_agent.clone(),
        max_bytes: opts.max_bytes,
        connect_timeout_secs: opts.connect_timeout_secs,
        read_timeout_secs: opts.read_timeout_secs,
        snapshot: RwLock::new(TargetSnapshot {
            resolved_url,
            etag,
            total_size,
            refresh_gen: 0,
        }),
        refresh_lock: Mutex::new(()),
    });

    let queue = Arc::new(Mutex::new(chunks));
    let abort = Arc::new(AtomicBool::new(false));
    let downloaded = Arc::new(AtomicU64::new(0));
    let reconnecting_workers = Arc::new(AtomicU32::new(0));
    let active_workers = Arc::new(AtomicU32::new(eff_threads as u32));
    let last_progress_ms = Arc::new(AtomicU64::new(0));
    let first_error = Arc::new(Mutex::new(None));

    let shared = Arc::new(WorkerState {
        opts: opts.clone(),
        cfg: cfg.clone(),
        target,
        queue,
        monitor: Arc::clone(&monitor),
        abort: Arc::clone(&abort),
        downloaded: Arc::clone(&downloaded),
        reconnecting_workers: Arc::clone(&reconnecting_workers),
        active_workers: Arc::clone(&active_workers),
        last_progress_ms,
        first_error: Arc::clone(&first_error),
        start,
    });

    let mut handles = Vec::with_capacity(eff_threads);
    for _ in 0..eff_threads {
        let ws = Arc::clone(&shared);
        handles.push(std::thread::spawn(move || run_range_worker(ws)));
    }

    let mut speed_t = Instant::now();
    let mut last_bytes = 0u64;

    loop {
        if cancel.load(Ordering::Relaxed) {
            abort.store(true, Ordering::Release);
            monitor.wake_all();
            let _ = fs::remove_file(&opts.dest_path);
            return Err(DownloadError::Cancelled);
        }

        if opts.auto_reconnect
            && cfg.proxy_type == ProxyType::System
            && last_proxy_poll.elapsed() >= PROXY_POLL_INTERVAL
        {
            last_proxy_poll = Instant::now();
            let now_proxy = current_effective_proxy_url(cfg);
            if now_proxy != initial_proxy {
                initial_proxy = now_proxy;
                monitor.signal_proxy_change();
            }
        }

        let got = downloaded.load(Ordering::Relaxed).min(total_size);
        let reconn = reconnecting_workers.load(Ordering::Relaxed);
        let active = active_workers.load(Ordering::Relaxed);

        let elapsed = speed_t.elapsed();
        if elapsed >= PROGRESS_INTERVAL {
            let delta = got.saturating_sub(last_bytes);
            let speed_mbs = (delta as f64 / (1024.0 * 1024.0)) / elapsed.as_secs_f64().max(1e-6);
            speed_t = Instant::now();
            last_bytes = got;
            let pct = if total_size > 0 {
                ((got as f64 / total_size as f64) * 100.0).clamp(0.0, 99.0) as i32
            } else {
                0
            };

            if reconn > 0 {
                let msg = match monitor.last_reason() {
                    ChangeReason::SystemProxy => {
                        format!("检测到代理变化，正在自动重连… ({pct}%)")
                    }
                    ChangeReason::Network => {
                        format!("检测到网络变化，正在自动重连… ({pct}%)")
                    }
                    ChangeReason::None => format!("连接中断，正在自动重连… ({pct}%)"),
                };
                on_progress(DownloadProgress {
                    phase: DownloadPhase::Reconnecting,
                    downloaded_bytes: got,
                    total_bytes: total_size,
                    speed_mbs: 0.0,
                    active_threads: active.min(u8::MAX as u32) as u8,
                    message: msg,
                });
            } else {
                let msg = if eff_threads > 1 {
                    if speed_mbs > 0.01 {
                        format!("{pct}% · {speed_mbs:.2} MB/s ({eff_threads} 线程)")
                    } else {
                        format!("{pct}% ({eff_threads} 线程)")
                    }
                } else if speed_mbs > 0.01 {
                    format!("{pct}% · {speed_mbs:.2} MB/s")
                } else {
                    format!("{pct}%")
                };
                on_progress(DownloadProgress {
                    phase: DownloadPhase::Downloading,
                    downloaded_bytes: got,
                    total_bytes: total_size,
                    speed_mbs,
                    active_threads: active.min(u8::MAX as u32) as u8,
                    message: msg,
                });
            }
        }

        if active == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    for h in handles {
        let _ = h.join();
    }

    if let Some(err) = first_error.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = fs::remove_file(&opts.dest_path);
        return Err(err);
    }

    if cancel.load(Ordering::Relaxed) {
        let _ = fs::remove_file(&opts.dest_path);
        return Err(DownloadError::Cancelled);
    }

    let got = downloaded.load(Ordering::Relaxed);
    let file_len = fs::metadata(&opts.dest_path).map(|m| m.len()).unwrap_or(0);
    if got != total_size || file_len != total_size {
        let _ = fs::remove_file(&opts.dest_path);
        return Err(DownloadError::Network(format!(
            "下载文件不完整 (已接收 {got} / {total_size} 字节)"
        )));
    }

    Ok(total_size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::{Shutdown, TcpListener, TcpStream};

    struct TestHttpReq {
        path: String,
        range: Option<(u64, Option<u64>)>,
    }

    fn read_http_req(stream: &mut TcpStream) -> Option<TestHttpReq> {
        let mut reader = BufReader::new(stream.try_clone().ok()?);
        let mut first = String::new();
        if reader.read_line(&mut first).ok()? == 0 {
            return None;
        }
        let path = first.split_whitespace().nth(1)?.to_string();
        let mut range = None;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).ok()? == 0 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                if k.trim().eq_ignore_ascii_case("range") {
                    if let Some(spec) = v.trim().strip_prefix("bytes=") {
                        let (s, e) = spec.split_once('-')?;
                        let start = s.trim().parse::<u64>().ok()?;
                        let end = if e.trim().is_empty() {
                            None
                        } else {
                            Some(e.trim().parse::<u64>().ok()?)
                        };
                        range = Some((start, end));
                    }
                }
            }
        }
        Some(TestHttpReq { path, range })
    }

    fn make_payload(len: usize) -> Vec<u8> {
        (0..len).map(|i| ((i * 37 + 13) % 251) as u8).collect()
    }

    fn direct_cfg() -> AppConfig {
        AppConfig {
            proxy_type: ProxyType::Direct,
            ..AppConfig::default()
        }
    }

    fn tmp_dest(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "scrshot_dl_test_{name}_{}_{stamp}.bin",
            std::process::id()
        ))
    }

    fn start_server<H>(handler: H) -> (String, Arc<AtomicBool>, std::thread::JoinHandle<()>)
    where
        H: Fn(TcpStream, TestHttpReq) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_t = Arc::clone(&stop);
        let handler = Arc::new(handler);
        let handle = std::thread::spawn(move || {
            while !stop_t.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let h = Arc::clone(&handler);
                        std::thread::spawn(move || {
                            if let Some(req) = read_http_req(&mut stream) {
                                h(stream, req);
                            }
                        });
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        (format!("http://127.0.0.1:{}", addr.port()), stop, handle)
    }

    #[test]
    fn test_parse_content_range() {
        assert_eq!(
            parse_content_range("bytes 0-0/12345"),
            Some((0, 0, Some(12345)))
        );
        assert_eq!(
            parse_content_range("BYTES   100-199/500"),
            Some((100, 199, Some(500)))
        );
        assert_eq!(parse_content_range("bytes 0-99/*"), Some((0, 99, None)));
        assert_eq!(parse_content_range("items 0-1/2"), None);
        assert_eq!(parse_content_range("bytes 20-10/100"), None);
        assert_eq!(parse_content_range("bytes 0-100/100"), None);
        assert_eq!(parse_content_range("garbage"), None);
    }

    #[test]
    fn test_plan_chunks() {
        let single = plan_chunks(1024 * 1024, 1, 512 * 1024, 4 * 1024 * 1024);
        assert_eq!(single.len(), 1);
        assert_eq!(
            single[0],
            ChunkRange {
                start: 0,
                end: 1024 * 1024 - 1
            }
        );

        let small = plan_chunks(600 * 1024, 4, 512 * 1024, 4 * 1024 * 1024);
        assert_eq!(small.len(), 1);

        let multi = plan_chunks(256 * 1024, 4, 32 * 1024, 128 * 1024);
        assert!(multi.len() >= 4);
        assert_eq!(multi.front().unwrap().start, 0);
        assert_eq!(multi.back().unwrap().end, 256 * 1024 - 1);
        let mut cursor = 0u64;
        for c in &multi {
            assert_eq!(c.start, cursor);
            cursor = c.end + 1;
        }
        assert_eq!(cursor, 256 * 1024);
    }

    #[test]
    fn test_multithread_range_download_with_redirect() {
        let payload = Arc::new(make_payload(256 * 1024));
        let range_hits = Arc::new(AtomicU32::new(0));
        let p_srv = Arc::clone(&payload);
        let rh_srv = Arc::clone(&range_hits);

        let (base, stop, handle) = start_server(move |mut stream, req| {
            if req.path == "/origin" {
                let resp = "HTTP/1.1 302 Found\r\nLocation: /cdn/file.bin\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(resp.as_bytes());
                return;
            }
            if req.path == "/cdn/file.bin" {
                if let Some((s, e_opt)) = req.range {
                    rh_srv.fetch_add(1, Ordering::Relaxed);
                    let end = e_opt
                        .unwrap_or((p_srv.len() - 1) as u64)
                        .min((p_srv.len() - 1) as u64);
                    let slice = &p_srv[s as usize..=end as usize];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {s}-{end}/{}\r\nContent-Length: {}\r\nETag: \"abc123\"\r\nConnection: close\r\n\r\n",
                        p_srv.len(),
                        slice.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(slice);
                }
            }
        });

        let dest = tmp_dest("mt_redirect");
        let opts = DownloadOptions {
            url: format!("{base}/origin"),
            dest_path: dest.clone(),
            expected_size: payload.len() as u64,
            max_bytes: 10 * 1024 * 1024,
            threads: 4,
            auto_reconnect: true,
            min_chunk_size: 32 * 1024,
            max_chunk_size: 64 * 1024,
            ..DownloadOptions::default()
        };
        let got = download_file(
            &opts,
            &direct_cfg(),
            Arc::new(AtomicBool::new(false)),
            |_| {},
        );
        stop.store(true, Ordering::Relaxed);
        let _ = handle.join();

        assert_eq!(got, Ok(payload.len() as u64));
        assert!(range_hits.load(Ordering::Relaxed) >= 5); // 1 probe + >=4 chunks
        assert_eq!(fs::read(&dest).unwrap(), *payload);
        let _ = fs::remove_file(&dest);
    }

    #[test]
    fn test_auto_reconnect_resumes_after_midstream_drop() {
        let payload = Arc::new(make_payload(128 * 1024));
        let drops = Arc::new(AtomicU32::new(0));
        let resumed_from_nonzero = Arc::new(AtomicBool::new(false));
        let p_srv = Arc::clone(&payload);
        let d_srv = Arc::clone(&drops);
        let r_srv = Arc::clone(&resumed_from_nonzero);

        let (base, stop, handle) = start_server(move |mut stream, req| {
            let (s, e_opt) = req.range.unwrap_or((0, Some((p_srv.len() - 1) as u64)));
            let end = e_opt
                .unwrap_or((p_srv.len() - 1) as u64)
                .min((p_srv.len() - 1) as u64);
            if s > 0 {
                r_srv.store(true, Ordering::Relaxed);
            }
            let slice = &p_srv[s as usize..=end as usize];
            let hdr = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {s}-{end}/{}\r\nContent-Length: {}\r\nETag: \"drop1\"\r\nConnection: close\r\n\r\n",
                p_srv.len(),
                slice.len()
            );
            let _ = stream.write_all(hdr.as_bytes());
            if s == 0 && end == 0 {
                let _ = stream.write_all(slice);
                return;
            }
            if d_srv.fetch_add(1, Ordering::Relaxed) < 3 {
                let half = (slice.len() / 3).max(1);
                let _ = stream.write_all(&slice[..half]);
                let _ = stream.flush();
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
            let _ = stream.write_all(slice);
        });

        let dest = tmp_dest("resume_drop");
        let opts = DownloadOptions {
            url: format!("{base}/file.bin"),
            dest_path: dest.clone(),
            threads: 1,
            auto_reconnect: true,
            min_chunk_size: 32 * 1024,
            max_chunk_size: 128 * 1024,
            ..DownloadOptions::default()
        };
        let monitor = NetworkMonitor::new_manual_for_test();
        let got = download_file_with_monitor(
            &opts,
            &direct_cfg(),
            Arc::new(AtomicBool::new(false)),
            monitor,
            |_| {},
        );
        stop.store(true, Ordering::Relaxed);
        let _ = handle.join();

        assert_eq!(got, Ok(payload.len() as u64));
        assert!(resumed_from_nonzero.load(Ordering::Relaxed));
        assert_eq!(fs::read(&dest).unwrap(), *payload);
        let _ = fs::remove_file(&dest);
    }

    #[test]
    fn test_auto_reconnect_disabled_fails_immediately() {
        let payload = Arc::new(make_payload(64 * 1024));
        let hits = Arc::new(AtomicU32::new(0));
        let p_srv = Arc::clone(&payload);
        let h_srv = Arc::clone(&hits);

        let (base, stop, handle) = start_server(move |mut stream, req| {
            let (s, e_opt) = req.range.unwrap_or((0, Some((p_srv.len() - 1) as u64)));
            let end = e_opt
                .unwrap_or((p_srv.len() - 1) as u64)
                .min((p_srv.len() - 1) as u64);
            let slice = &p_srv[s as usize..=end as usize];
            let hdr = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {s}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                p_srv.len(),
                slice.len()
            );
            let _ = stream.write_all(hdr.as_bytes());
            if s == 0 && end == 0 {
                let _ = stream.write_all(slice);
                return;
            }
            h_srv.fetch_add(1, Ordering::Relaxed);
            let _ = stream.write_all(&slice[..1024]);
            let _ = stream.shutdown(Shutdown::Both);
        });

        let dest = tmp_dest("no_retry");
        let opts = DownloadOptions {
            url: format!("{base}/file.bin"),
            dest_path: dest.clone(),
            threads: 1,
            auto_reconnect: false,
            min_chunk_size: 32 * 1024,
            ..DownloadOptions::default()
        };
        let got = download_file(
            &opts,
            &direct_cfg(),
            Arc::new(AtomicBool::new(false)),
            |_| {},
        );
        stop.store(true, Ordering::Relaxed);
        let _ = handle.join();

        assert!(matches!(got, Err(DownloadError::Network(_))));
        assert_eq!(hits.load(Ordering::Relaxed), 1);
        assert!(!dest.exists());
    }

    #[test]
    fn test_network_change_signal_wakes_and_refreshes_redirect() {
        let payload = Arc::new(make_payload(64 * 1024));
        let origin_hits = Arc::new(AtomicU32::new(0));
        let switched = Arc::new(AtomicBool::new(false));
        let p_srv = Arc::clone(&payload);
        let oh_srv = Arc::clone(&origin_hits);
        let sw_srv = Arc::clone(&switched);

        let (base, stop, handle) = start_server(move |mut stream, req| {
            if req.path == "/origin" {
                oh_srv.fetch_add(1, Ordering::Relaxed);
                let loc = if sw_srv.load(Ordering::Relaxed) {
                    "/new"
                } else {
                    "/old"
                };
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(resp.as_bytes());
                return;
            }
            if req.path == "/old" {
                if let Some((0, Some(0))) = req.range {
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/{}\r\nContent-Length: 1\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n",
                        p_srv.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(&p_srv[..1]);
                } else if sw_srv.load(Ordering::Relaxed) {
                    let _ = stream.write_all(
                        b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                } else {
                    let _ = stream.write_all(
                        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                }
                return;
            }
            if req.path == "/new" {
                let (s, e_opt) = req.range.unwrap_or((0, Some((p_srv.len() - 1) as u64)));
                let end = e_opt
                    .unwrap_or((p_srv.len() - 1) as u64)
                    .min((p_srv.len() - 1) as u64);
                let slice = &p_srv[s as usize..=end as usize];
                let hdr = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {s}-{end}/{}\r\nContent-Length: {}\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n",
                    p_srv.len(),
                    slice.len()
                );
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.write_all(slice);
            }
        });

        let monitor = NetworkMonitor::new_manual_for_test();
        let m_trig = Arc::clone(&monitor);
        let sw_trig = Arc::clone(&switched);
        let trig_thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            sw_trig.store(true, Ordering::Relaxed);
            m_trig.signal_network_change();
        });

        let dest = tmp_dest("net_refresh");
        let opts = DownloadOptions {
            url: format!("{base}/origin"),
            dest_path: dest.clone(),
            threads: 1,
            auto_reconnect: true,
            ..DownloadOptions::default()
        };
        let t0 = Instant::now();
        let got = download_file_with_monitor(
            &opts,
            &direct_cfg(),
            Arc::new(AtomicBool::new(false)),
            monitor,
            |_| {},
        );
        let elapsed = t0.elapsed();
        let _ = trig_thread.join();
        stop.store(true, Ordering::Relaxed);
        let _ = handle.join();

        assert_eq!(got, Ok(payload.len() as u64));
        assert!(origin_hits.load(Ordering::Relaxed) >= 2);
        assert!(
            elapsed < Duration::from_secs(2),
            "took too long: {elapsed:?}"
        );
        assert_eq!(fs::read(&dest).unwrap(), *payload);
        let _ = fs::remove_file(&dest);
    }

    #[test]
    fn test_fallback_single_stream_when_range_unsupported() {
        let payload = Arc::new(make_payload(64 * 1024));
        let hits = Arc::new(AtomicU32::new(0));
        let p_srv = Arc::clone(&payload);
        let h_srv = Arc::clone(&hits);

        let (base, stop, handle) = start_server(move |mut stream, _req| {
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                p_srv.len()
            );
            let _ = stream.write_all(hdr.as_bytes());
            if h_srv.fetch_add(1, Ordering::Relaxed) == 0 {
                let _ = stream.write_all(&p_srv[..10_000]);
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
            let _ = stream.write_all(&p_srv);
        });

        let dest = tmp_dest("single_stream");
        let opts = DownloadOptions {
            url: format!("{base}/file.bin"),
            dest_path: dest.clone(),
            threads: 4,
            auto_reconnect: true,
            ..DownloadOptions::default()
        };
        let monitor = NetworkMonitor::new_manual_for_test();
        let got = download_file_with_monitor(
            &opts,
            &direct_cfg(),
            Arc::new(AtomicBool::new(false)),
            monitor,
            |_| {},
        );
        stop.store(true, Ordering::Relaxed);
        let _ = handle.join();

        assert_eq!(got, Ok(payload.len() as u64));
        assert!(hits.load(Ordering::Relaxed) >= 2);
        assert_eq!(fs::read(&dest).unwrap(), *payload);
        let _ = fs::remove_file(&dest);
    }

    #[test]
    fn test_cancel_aborts_promptly() {
        let stop_server = Arc::new(AtomicBool::new(false));
        let s_srv = Arc::clone(&stop_server);
        let (base, stop, handle) = start_server(move |stream, _req| {
            let _keep = stream;
            while !s_srv.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(50));
            }
        });

        let cancel = Arc::new(AtomicBool::new(false));
        let c_trig = Arc::clone(&cancel);
        let trig = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            c_trig.store(true, Ordering::Relaxed);
        });

        let dest = tmp_dest("cancel");
        let opts = DownloadOptions {
            url: format!("{base}/hang"),
            dest_path: dest.clone(),
            threads: 4,
            auto_reconnect: true,
            ..DownloadOptions::default()
        };
        let t0 = Instant::now();
        let got = download_file(&opts, &direct_cfg(), cancel, |_| {});
        let elapsed = t0.elapsed();
        let _ = trig.join();
        stop_server.store(true, Ordering::Relaxed);
        stop.store(true, Ordering::Relaxed);
        let _ = handle.join();

        assert_eq!(got, Err(DownloadError::Cancelled));
        assert!(elapsed < Duration::from_secs(1), "cancel took {elapsed:?}");
        assert!(!dest.exists());
    }
}
