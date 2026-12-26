use std::time::{Duration, Instant};

use super::config::{AppConfig, ProxyProtocol, ProxyType};

pub fn parse_proxy_string(input: &str) -> Option<(String, u16, ProxyProtocol)> {
    let mut s = input.trim();
    if s.is_empty() {
        return None;
    }
    let mut proto = ProxyProtocol::Http;
    let low = s.to_ascii_lowercase();
    if low.starts_with("socks5://") {
        proto = ProxyProtocol::Socks5;
        s = &s[9..];
    } else if low.starts_with("http://") {
        proto = ProxyProtocol::Http;
        s = &s[7..];
    } else if low.starts_with("https://") {
        proto = ProxyProtocol::Http;
        s = &s[8..];
    }
    let s = s.trim_end_matches('/');
    let colon = s.rfind(':')?;
    if colon == 0 || colon >= s.len() - 1 {
        return None;
    }
    let host = s[..colon].trim();
    let port = s[colon + 1..].trim().parse::<u16>().ok()?;
    if host.is_empty() || port == 0 {
        return None;
    }
    Some((host.to_string(), port, proto))
}

#[cfg(windows)]
fn detect_system_proxy_url() -> Option<String> {
    use windows::Win32::Networking::WinHttp::{
        WinHttpGetIEProxyConfigForCurrentUser, WINHTTP_CURRENT_USER_IE_PROXY_CONFIG,
    };
    use windows::Win32::Foundation::GlobalFree;
    use windows::Win32::Foundation::HGLOBAL;

    let mut cfg = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
    let ok = unsafe { WinHttpGetIEProxyConfigForCurrentUser(&mut cfg) };
    if ok.is_err() {
        return env_proxy_fallback();
    }
    let proxy_str = unsafe {
        let s = if !cfg.lpszProxy.is_null() {
            cfg.lpszProxy.to_string().ok()
        } else {
            None
        };
        if !cfg.lpszAutoConfigUrl.is_null() {
            let _ = GlobalFree(Some(HGLOBAL(cfg.lpszAutoConfigUrl.0 as _)));
        }
        if !cfg.lpszProxy.is_null() {
            let _ = GlobalFree(Some(HGLOBAL(cfg.lpszProxy.0 as _)));
        }
        if !cfg.lpszProxyBypass.is_null() {
            let _ = GlobalFree(Some(HGLOBAL(cfg.lpszProxyBypass.0 as _)));
        }
        s
    };

    if let Some(raw) = proxy_str {
        let raw = raw.trim();
        if !raw.is_empty() {
            // Handle "http=host:port;https=host:port" or single "host:port"
            if raw.contains('=') {
                let mut picked = None;
                for part in raw.split(';') {
                    let p = part.trim();
                    if let Some(v) = p.strip_prefix("https=") {
                        picked = Some(normalize_proxy_url(v));
                        break;
                    }
                    if let Some(v) = p.strip_prefix("http=") {
                        picked = Some(normalize_proxy_url(v));
                    }
                    if let Some(v) = p.strip_prefix("socks=") {
                        if picked.is_none() {
                            picked = Some(format!("socks5://{}", v.trim()));
                        }
                    }
                }
                if picked.is_some() {
                    return picked;
                }
            } else {
                return Some(normalize_proxy_url(raw));
            }
        }
    }
    env_proxy_fallback()
}

#[cfg(not(windows))]
fn detect_system_proxy_url() -> Option<String> {
    env_proxy_fallback()
}

fn env_proxy_fallback() -> Option<String> {
    for key in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
        if let Ok(v) = std::env::var(key) {
            let t = v.trim();
            if !t.is_empty() {
                return Some(normalize_proxy_url(t));
            }
        }
    }
    None
}

fn normalize_proxy_url(s: &str) -> String {
    let t = s.trim();
    let low = t.to_ascii_lowercase();
    if low.starts_with("http://") || low.starts_with("https://") || low.starts_with("socks5://") {
        t.to_string()
    } else {
        format!("http://{t}")
    }
}

pub fn build_ureq_agent(cfg: &AppConfig, timeout_secs: u64) -> ureq::Agent {
    build_ureq_agent_for(cfg.proxy_type, cfg.proxy_protocol, &cfg.proxy_host, cfg.proxy_port, timeout_secs)
}

pub fn build_ureq_agent_for(
    proxy_type: ProxyType,
    protocol: ProxyProtocol,
    host: &str,
    port: u16,
    timeout_secs: u64,
) -> ureq::Agent {
    let timeout = timeout_secs.max(1);
    let mut builder = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(timeout.min(15)))
        .timeout_read(Duration::from_secs(timeout))
        .timeout_write(Duration::from_secs(timeout))
        .redirects(10);

    let proxy_url = match proxy_type {
        ProxyType::Direct => None,
        ProxyType::System => detect_system_proxy_url(),
        ProxyType::Custom => {
            let h = host.trim();
            if h.is_empty() || port == 0 {
                None
            } else {
                let scheme = match protocol {
                    ProxyProtocol::Socks5 => "socks5",
                    ProxyProtocol::Http => "http",
                };
                Some(format!("{scheme}://{h}:{port}"))
            }
        }
    };

    if let Some(url) = proxy_url {
        if let Ok(p) = ureq::Proxy::new(&url) {
            builder = builder.proxy(p);
        }
    }
    builder.build()
}

pub fn test_connection_with_config(
    proxy_type: ProxyType,
    protocol: ProxyProtocol,
    host: &str,
    port: u16,
    target_url: &str,
) -> (bool, u64, String) {
    let h = host.trim();
    if proxy_type == ProxyType::Custom && (h.is_empty() || port == 0) {
        return (false, 0, "连接失败: 自定义代理地址或端口无效".into());
    }
    let url = if target_url.trim().is_empty() {
        "https://github.com"
    } else {
        target_url.trim()
    };
    let agent = build_ureq_agent_for(proxy_type, protocol, h, port, 5);
    let start = Instant::now();
    match agent
        .get(url)
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)")
        .call()
    {
        Ok(_) => {
            let ms = start.elapsed().as_millis() as u64;
            (true, ms, format!("连接成功 (耗时 {ms} ms)"))
        }
        Err(ureq::Error::Status(code, _)) => {
            let ms = start.elapsed().as_millis() as u64;
            if (200..400).contains(&code) {
                (true, ms, format!("连接成功 (耗时 {ms} ms)"))
            } else {
                (false, ms, format!("连接失败: HTTP {code}"))
            }
        }
        Err(e) => {
            let ms = start.elapsed().as_millis() as u64;
            (false, ms, format!("连接失败: {e}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_proxy_string() {
        assert_eq!(
            parse_proxy_string("http://127.0.0.1:7890/"),
            Some(("127.0.0.1".into(), 7890, ProxyProtocol::Http))
        );
        assert_eq!(
            parse_proxy_string("socks5://127.0.0.1:10808"),
            Some(("127.0.0.1".into(), 10808, ProxyProtocol::Socks5))
        );
        assert_eq!(parse_proxy_string("invalid"), None);
    }
}
