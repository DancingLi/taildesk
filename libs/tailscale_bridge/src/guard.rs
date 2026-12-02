//! Strict Tailscale network address validation and public-server blocking.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// Returns `true` when `ip` falls inside Tailscale's CGNAT IPv4 range (`100.64.0.0/10`).
#[inline]
pub fn is_tailscale_ipv4(ip: Ipv4Addr) -> bool {
    (u32::from(ip) & 0xffc0_0000) == 0x6440_0000
}

/// Returns `true` when `ip` falls inside Tailscale's ULA IPv6 prefix (`fd7a:115c:a1e0::/48`).
#[inline]
pub fn is_tailscale_ipv6(ip: Ipv6Addr) -> bool {
    let segs = ip.segments();
    segs[0] == 0xfd7a && segs[1] == 0x115c && segs[2] == 0xa1e0
}

/// Returns `true` when `ip` is either a Tailscale CGNAT IPv4 or Tailscale ULA IPv6 address.
#[inline]
pub fn is_tailscale_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_tailscale_ipv4(v4),
        IpAddr::V6(v6) => is_tailscale_ipv6(v6),
    }
}

/// Checks whether `target` is a valid Tailscale MagicDNS hostname (`<label>...ts.net`).
pub fn is_tailscale_magic_dns(target: &str) -> bool {
    let Some((host, _port, is_bracketed)) = split_host_and_optional_port(target) else {
        return false;
    };
    if is_bracketed {
        return false;
    }
    is_valid_ts_net_hostname(host)
}

/// Validates an outbound connection target against Tailscale-only policy.
///
/// Accepts:
/// - `100.64.0.0/10` (`100.x.y.z` or `100.x.y.z:port`)
/// - `fd7a:115c:a1e0::/48` (`fd7a:115c:a1e0::1` or `[fd7a:115c:a1e0::1]` or `[fd7a:115c:a1e0::1]:port`)
/// - `*.ts.net` (`host.tailnet.ts.net` or `host.tailnet.ts.net:port`)
///
/// Rejects public IPs, RFC1918 LAN IPs, loopback, unspecified addresses,
/// arbitrary domains, `rustdesk.com`, URLs with schemes/paths, and malformed strings.
pub fn is_tailscale_target(target: &str) -> bool {
    let Some((host, _port, is_bracketed)) = split_host_and_optional_port(target) else {
        return false;
    };
    if is_bracketed {
        return host
            .parse::<Ipv6Addr>()
            .map(is_tailscale_ipv6)
            .unwrap_or(false);
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return is_tailscale_ip(ip);
    }
    is_valid_ts_net_hostname(host)
}

/// Normalizes a valid Tailscale target to `host:port` (or `[ipv6]:port`) using
/// `default_port` when no explicit port was provided. Returns `None` if invalid.
pub fn normalize_tailscale_target(target: &str, default_port: u16) -> Option<String> {
    if !is_tailscale_target(target) {
        return None;
    }
    let (host, port_opt, _) = split_host_and_optional_port(target)?;
    let port = port_opt.unwrap_or(default_port);
    if port == 0 {
        return None;
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Some(SocketAddr::new(ip, port).to_string());
    }
    let clean_host = host.strip_suffix('.').unwrap_or(host);
    Some(format!("{clean_host}:{port}"))
}

/// Extracts the bare host portion (without port, brackets, or trailing dot) from a
/// valid Tailscale target for peer matching. Returns `None` if `target` is empty or malformed.
pub fn extract_target_host(target: &str) -> Option<String> {
    let (host, _port, is_bracketed) = split_host_and_optional_port(target)?;
    if is_bracketed {
        return host.parse::<Ipv6Addr>().ok().map(|ip| ip.to_string());
    }
    let clean = host.strip_suffix('.').unwrap_or(host);
    if clean.is_empty() {
        return None;
    }
    Some(clean.to_ascii_lowercase())
}

/// Returns `true` if `host_or_url` resolves to `rustdesk.com` or any `*.rustdesk.com` subdomain.
pub fn is_blocked_public_rustdesk_host(host_or_url: &str) -> bool {
    let Some(host) = extract_authority_host(host_or_url) else {
        return false;
    };
    host == "rustdesk.com" || host.ends_with(".rustdesk.com")
}

/// Returns `true` if `raw_url` uses `http://`, `https://`, `ws://`, or `wss://`
/// and points exclusively to a valid Tailscale target (never `rustdesk.com`,
/// public IPs, RFC1918 LAN, or userinfo-spoofed authorities).
pub fn is_tailscale_url(raw_url: &str) -> bool {
    let trimmed = raw_url.trim();
    if is_blocked_public_rustdesk_host(trimmed) {
        return false;
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return false;
    };
    let scheme_lower = scheme.to_ascii_lowercase();
    if !matches!(scheme_lower.as_str(), "http" | "https" | "ws" | "wss") {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    is_tailscale_target(authority)
}

/// Filters `self_ips` down to valid Tailscale addresses bound to `port`,
/// prioritizing IPv4 CGNAT addresses first, followed by Tailscale IPv6 addresses.
/// Never emits `0.0.0.0` or `[::]`.
pub fn select_tailscale_bind_addrs(self_ips: &[IpAddr], port: u16) -> Vec<SocketAddr> {
    let mut v4_addrs = Vec::new();
    let mut v6_addrs = Vec::new();

    for ip in self_ips {
        match ip {
            IpAddr::V4(v4) if is_tailscale_ipv4(*v4) => {
                let sa = SocketAddr::new(IpAddr::V4(*v4), port);
                if !v4_addrs.contains(&sa) {
                    v4_addrs.push(sa);
                }
            }
            IpAddr::V6(v6) if is_tailscale_ipv6(*v6) => {
                let sa = SocketAddr::new(IpAddr::V6(*v6), port);
                if !v6_addrs.contains(&sa) {
                    v6_addrs.push(sa);
                }
            }
            _ => {}
        }
    }

    v4_addrs.extend(v6_addrs);
    v4_addrs
}

fn split_host_and_optional_port(target: &str) -> Option<(&str, Option<u16>, bool)> {
    let t = target.trim();
    if t.is_empty()
        || t.contains("://")
        || t.chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '?' | '#' | '@'))
    {
        return None;
    }

    if let Some(after_open) = t.strip_prefix('[') {
        let (inside, rest) = after_open.split_once(']')?;
        if inside.is_empty() {
            return None;
        }
        if rest.is_empty() {
            return Some((inside, None, true));
        }
        let port_str = rest.strip_prefix(':')?;
        let port = parse_nonzero_port(port_str)?;
        return Some((inside, Some(port), true));
    }

    if t.parse::<IpAddr>().is_ok() {
        return Some((t, None, false));
    }

    if let Some((host, port_str)) = t.split_once(':') {
        if host.is_empty() || host.contains(':') {
            return None;
        }
        let port = parse_nonzero_port(port_str)?;
        return Some((host, Some(port), false));
    }

    Some((t, None, false))
}

fn parse_nonzero_port(port_str: &str) -> Option<u16> {
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port = port_str.parse::<u16>().ok()?;
    if port == 0 {
        return None;
    }
    Some(port)
}

fn is_valid_ts_net_hostname(host: &str) -> bool {
    let h = host.strip_suffix('.').unwrap_or(host);
    if h.is_empty() || h.len() > 253 {
        return false;
    }
    let lower = h.to_ascii_lowercase();
    if !lower.ends_with(".ts.net") || lower.len() <= ".ts.net".len() {
        return false;
    }
    for label in lower.split('.') {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        let bytes = label.as_bytes();
        if !bytes[0].is_ascii_alphanumeric() || !bytes[bytes.len() - 1].is_ascii_alphanumeric() {
            return false;
        }
        if !bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
        {
            return false;
        }
    }
    true
}

fn extract_authority_host(input: &str) -> Option<String> {
    let t = input.trim();
    if t.is_empty() || t.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let after_scheme = if let Some((_, rest)) = t.split_once("://") {
        rest
    } else {
        t
    };
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return None;
    }
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(after_open) = host_port.strip_prefix('[') {
        let (inside, rest) = after_open.split_once(']')?;
        if !rest.is_empty() {
            let port_str = rest.strip_prefix(':')?;
            parse_nonzero_port(port_str)?;
        }
        inside
    } else if host_port.parse::<IpAddr>().is_ok() {
        host_port
    } else if let Some((h, port_str)) = host_port.split_once(':') {
        if h.contains(':') {
            return None;
        }
        parse_nonzero_port(port_str)?;
        h
    } else {
        host_port
    };
    let normalized = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    if normalized.is_empty() {
        return None;
    }
    Some(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tailscale_ipv4_cgnat_boundaries() {
        assert!(!is_tailscale_ipv4(Ipv4Addr::new(100, 63, 255, 255)));
        assert!(is_tailscale_ipv4(Ipv4Addr::new(100, 64, 0, 0)));
        assert!(is_tailscale_ipv4(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(is_tailscale_ipv4(Ipv4Addr::new(100, 100, 100, 100)));
        assert!(is_tailscale_ipv4(Ipv4Addr::new(100, 127, 255, 255)));
        assert!(!is_tailscale_ipv4(Ipv4Addr::new(100, 128, 0, 0)));
        assert!(!is_tailscale_ipv4(Ipv4Addr::new(192, 168, 1, 10)));
        assert!(!is_tailscale_ipv4(Ipv4Addr::new(10, 0, 0, 1)));
        assert!(!is_tailscale_ipv4(Ipv4Addr::new(172, 16, 0, 1)));
        assert!(!is_tailscale_ipv4(Ipv4Addr::new(127, 0, 0, 1)));
        assert!(!is_tailscale_ipv4(Ipv4Addr::new(8, 8, 8, 8)));
        assert!(!is_tailscale_ipv4(Ipv4Addr::UNSPECIFIED));
    }

    #[test]
    fn tailscale_ipv6_ula_boundaries() {
        assert!(is_tailscale_ipv6("fd7a:115c:a1e0::1".parse().unwrap()));
        assert!(is_tailscale_ipv6(
            "fd7a:115c:a1e0:ab12:4843:cd96:624e:1234".parse().unwrap()
        ));
        assert!(!is_tailscale_ipv6("fd7a:115c:a1e1::1".parse().unwrap()));
        assert!(!is_tailscale_ipv6("::1".parse().unwrap()));
        assert!(!is_tailscale_ipv6("::".parse().unwrap()));
        assert!(!is_tailscale_ipv6("fe80::1".parse().unwrap()));
        assert!(!is_tailscale_ipv6("2001:db8::1".parse().unwrap()));
    }

    #[test]
    fn tailscale_target_accepts_and_rejects_strictly() {
        for valid in [
            "100.64.0.1",
            "100.101.102.103:21118",
            "fd7a:115c:a1e0::1",
            "[fd7a:115c:a1e0::1]",
            "[fd7a:115c:a1e0::1]:21118",
            "mac-studio.tail1a2b3.ts.net",
            "Win-Desktop.Tail1A2B3.TS.NET:21118",
            "dev.ts.net.",
        ] {
            assert!(is_tailscale_target(valid), "expected valid: {valid}");
        }

        for invalid in [
            "",
            "   ",
            "0.0.0.0",
            "127.0.0.1",
            "127.0.0.1:21118",
            "::1",
            "[::1]:21118",
            "[100.64.0.1]:21118",
            "192.168.1.50",
            "10.0.0.5:21118",
            "172.16.10.20",
            "8.8.8.8",
            "100.63.255.255",
            "100.128.0.1",
            "100.64.0.1:0",
            "rs-ny.rustdesk.com",
            "rustdesk.com:21116",
            "ts.net",
            "not-ts.net",
            "foo.ts.net.evil.com",
            "*.ts.net",
            "-bad.ts.net",
            "bad-.ts.net",
            "bad..host.ts.net",
            "http://100.64.0.1:21118",
            "https://mac.tail.ts.net/path",
            "user@100.64.0.1",
        ] {
            assert!(!is_tailscale_target(invalid), "expected invalid: {invalid}");
        }
    }

    #[test]
    fn blocked_public_rustdesk_hosts() {
        assert!(is_blocked_public_rustdesk_host("rustdesk.com"));
        assert!(is_blocked_public_rustdesk_host("RUSTDESK.COM."));
        assert!(is_blocked_public_rustdesk_host("rs-ny.rustdesk.com"));
        assert!(is_blocked_public_rustdesk_host("rs-ny.rustdesk.com:21116"));
        assert!(is_blocked_public_rustdesk_host(
            "https://api.rustdesk.com/version/latest"
        ));
        assert!(is_blocked_public_rustdesk_host(
            "https://admin.rustdesk.com"
        ));

        assert!(!is_blocked_public_rustdesk_host("hello-rustdesk.com"));
        assert!(!is_blocked_public_rustdesk_host(
            "api.rustdesk.com.evil.test"
        ));
        assert!(!is_blocked_public_rustdesk_host(
            "https://rustdesk.com@evil.test"
        ));
        assert!(!is_blocked_public_rustdesk_host("100.64.0.1"));
        assert!(!is_blocked_public_rustdesk_host("mac.tail123.ts.net"));
    }

    #[test]
    fn tailscale_url_validation() {
        assert!(is_tailscale_url("http://100.64.0.10:21114/api/heartbeat"));
        assert!(is_tailscale_url("https://headscale.tail123.ts.net/api"));
        assert!(is_tailscale_url("wss://[fd7a:115c:a1e0::10]:21118/ws"));

        assert!(!is_tailscale_url("https://api.rustdesk.com/version/latest"));
        assert!(!is_tailscale_url("https://admin.rustdesk.com"));
        assert!(!is_tailscale_url("https://100.64.0.1@evil.com/api"));
        assert!(!is_tailscale_url("http://192.168.1.1:21114"));
        assert!(!is_tailscale_url("ftp://100.64.0.10/file"));
    }

    #[test]
    fn bind_addrs_prioritize_v4_and_never_bind_unspecified() {
        let ips = vec![
            "0.0.0.0".parse().unwrap(),
            "::".parse().unwrap(),
            "192.168.1.20".parse().unwrap(),
            "fd7a:115c:a1e0::2".parse().unwrap(),
            "127.0.0.1".parse().unwrap(),
            "100.88.1.5".parse().unwrap(),
            "100.88.1.5".parse().unwrap(),
            "2001:db8::9".parse().unwrap(),
        ];
        let addrs = select_tailscale_bind_addrs(&ips, 21118);
        assert_eq!(
            addrs,
            vec![
                "100.88.1.5:21118".parse().unwrap(),
                "[fd7a:115c:a1e0::2]:21118".parse().unwrap(),
            ]
        );
    }

    #[test]
    fn normalize_target_adds_default_port() {
        assert_eq!(
            normalize_tailscale_target("100.64.0.5", 21118),
            Some("100.64.0.5:21118".to_owned())
        );
        assert_eq!(
            normalize_tailscale_target("100.64.0.5:21120", 21118),
            Some("100.64.0.5:21120".to_owned())
        );
        assert_eq!(
            normalize_tailscale_target("fd7a:115c:a1e0::5", 21118),
            Some("[fd7a:115c:a1e0::5]:21118".to_owned())
        );
        assert_eq!(
            normalize_tailscale_target("[fd7a:115c:a1e0::5]", 21118),
            Some("[fd7a:115c:a1e0::5]:21118".to_owned())
        );
        assert_eq!(
            normalize_tailscale_target("mac.tailnet.ts.net", 21118),
            Some("mac.tailnet.ts.net:21118".to_owned())
        );
        assert_eq!(normalize_tailscale_target("8.8.8.8", 21118), None);
    }
}
