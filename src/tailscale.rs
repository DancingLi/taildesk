//! Tailscale-only policy enforcement, status discovery, and stream presets.

use std::net::SocketAddr;

use base::config::keys;
use hbb_common::config::{Config, LocalConfig, RENDEZVOUS_PORT};
use tailscale_bridge::{
    find_profile_for_target, is_blocked_public_rustdesk_host, is_tailscale_ip, is_tailscale_target,
    is_tailscale_url, normalize_tailscale_target, query_tailscale_status, OfficeStreamProfile,
    TailscaleSnapshot,
};

pub const OPTION_TAILSCALE_ONLY: &str = "tailscale-only";
pub const TAILDESK_UPDATE_REPO_OWNER: &str = "DancingLi";
pub const TAILDESK_UPDATE_REPO_NAME: &str = "taildesk";

/// Returns the trusted GitHub `(owner, repo)` for software updates.
pub fn update_repo_owner_and_name() -> (&'static str, &'static str) {
    if is_tailscale_only_mode() {
        (TAILDESK_UPDATE_REPO_OWNER, TAILDESK_UPDATE_REPO_NAME)
    } else {
        ("rustdesk", "rustdesk")
    }
}

/// Returns `true` when silent background auto-update is enabled.
///
/// In Tailscale-only mode, auto-update defaults to enabled unless explicitly
/// disabled (`"N"`), so clients automatically pick up signed TailDesk releases.
pub fn is_auto_update_enabled() -> bool {
    if is_tailscale_only_mode() {
        Config::get_option(keys::OPTION_ALLOW_AUTO_UPDATE) != "N"
    } else {
        Config::get_bool_option(keys::OPTION_ALLOW_AUTO_UPDATE)
    }
}

/// Returns `true` when strict Tailscale-only mode is active.
///
/// Active whenever compiled with `--features tailscale-only`, or at runtime via
/// `TAILDESK_TAILSCALE_ONLY=1` or option `"tailscale-only" == "Y"`.
pub fn is_tailscale_only_mode() -> bool {
    if cfg!(feature = "tailscale-only") {
        return true;
    }
    if let Ok(val) = std::env::var("TAILDESK_TAILSCALE_ONLY") {
        let trimmed = val.trim();
        if trimmed == "1"
            || trimmed.eq_ignore_ascii_case("true")
            || trimmed.eq_ignore_ascii_case("yes")
            || trimmed.eq_ignore_ascii_case("y")
        {
            return true;
        }
        if trimmed == "0"
            || trimmed.eq_ignore_ascii_case("false")
            || trimmed.eq_ignore_ascii_case("no")
            || trimmed.eq_ignore_ascii_case("n")
        {
            return false;
        }
    }
    Config::get_option(OPTION_TAILSCALE_ONLY) == "Y"
        || LocalConfig::get_option(OPTION_TAILSCALE_ONLY) == "Y"
}

/// Returns the configured direct TCP access port, defaulting to 21118 (`RENDEZVOUS_PORT + 2`).
pub fn effective_direct_port() -> u16 {
    let parsed = Config::get_option("direct-access-port")
        .trim()
        .parse::<u16>()
        .unwrap_or(0);
    if parsed == 0 {
        (RENDEZVOUS_PORT + 2) as u16
    } else {
        parsed
    }
}

/// Queries local Tailscale status and returns the JSON-serialized `TailscaleSnapshot`.
pub fn get_tailscale_status_json() -> String {
    let tailscale_only = is_tailscale_only_mode();
    let snapshot = query_tailscale_status(effective_direct_port(), tailscale_only);
    serialize_snapshot(&snapshot)
}

fn serialize_snapshot(snapshot: &TailscaleSnapshot) -> String {
    serde_json::to_string(snapshot).unwrap_or_else(|err| {
        serde_json::json!({
            "available": false,
            "backend_state": "SerializationError",
            "tailscale_only_mode": snapshot.tailscale_only_mode,
            "direct_bind_addrs": [],
            "self_node": null,
            "peers": [],
            "error": err.to_string(),
        })
        .to_string()
    })
}

/// Looks up `target_ip` (IP, `ip:port`, MagicDNS, or hostname) in active Tailscale peers
/// and returns the JSON-serialized `OfficeStreamProfile` (falling back to conservative).
pub fn get_tailscale_office_preset_json(target_ip: String) -> String {
    let snapshot = query_tailscale_status(effective_direct_port(), is_tailscale_only_mode());
    let profile = find_profile_for_target(&snapshot, &target_ip);
    serde_json::to_string(&profile).unwrap_or_else(|_| {
        serde_json::to_string(&OfficeStreamProfile::conservative()).unwrap_or_default()
    })
}

/// Returns `true` if `target` is allowed under the current Tailscale policy.
pub fn validate_tailscale_target(target: String) -> bool {
    if is_tailscale_only_mode() {
        is_tailscale_target(&target)
    } else {
        true
    }
}

/// Resolves local Tailscale socket addresses to bind the direct TCP server onto.
/// Never returns `0.0.0.0` or `[::]`.
pub fn resolve_tailscale_bind_addrs(port: u16) -> Vec<SocketAddr> {
    let snapshot = query_tailscale_status(port, is_tailscale_only_mode());
    extract_valid_bind_addrs(&snapshot)
}

/// Checks authoritative Tailscale bind addresses for rebind monitoring.
///
/// Returns `None` on transient CLI probe errors/timeouts (so an already-bound
/// valid Tailscale listener does not flap), and `Some(addrs)` when Tailscale
/// reported an authoritative state (empty if Stopped/NeedsLogin).
pub fn check_tailscale_bind_addrs(port: u16) -> Option<Vec<SocketAddr>> {
    let snapshot = query_tailscale_status(port, is_tailscale_only_mode());
    if !snapshot.available
        && snapshot.error.is_some()
        && !matches!(
            snapshot.backend_state.as_str(),
            "Stopped" | "NeedsLogin" | "NoState" | "NeedsMachineAuth"
        )
    {
        return None;
    }
    Some(extract_valid_bind_addrs(&snapshot))
}

fn extract_valid_bind_addrs(snapshot: &TailscaleSnapshot) -> Vec<SocketAddr> {
    snapshot
        .direct_bind_addrs
        .iter()
        .filter_map(|raw| raw.parse::<SocketAddr>().ok())
        .filter(|sa| is_tailscale_ip(sa.ip()))
        .collect()
}

/// Returns `true` if a rendezvous server host is permitted under the current policy.
/// Under Tailscale-only mode, blocks `rustdesk.com` and any non-Tailscale host,
/// while allowing private Tailscale-internal `hbbs` hosts.
pub fn is_allowed_rendezvous_host(host: &str) -> bool {
    if !is_tailscale_only_mode() {
        return true;
    }
    let trimmed = host.trim();
    if trimmed.is_empty() || is_blocked_public_rustdesk_host(trimmed) {
        return false;
    }
    if trimmed.contains("://") {
        is_tailscale_url(trimmed)
    } else {
        is_tailscale_target(trimmed)
    }
}

/// Returns `true` if an outbound HTTP/API URL is permitted under the current policy.
pub fn is_allowed_http_url(url: &str) -> bool {
    if !is_tailscale_only_mode() {
        return true;
    }
    let trimmed = url.trim();
    if trimmed.is_empty() || is_blocked_public_rustdesk_host(trimmed) {
        return false;
    }
    is_tailscale_url(trimmed)
}

/// Validates and normalizes an outbound direct peer target against Tailscale-only policy.
pub fn validate_and_normalize_direct_peer(peer: &str, default_port: u16) -> Result<String, String> {
    if !is_tailscale_target(peer) {
        return Err(format!(
            "Blocked by Tailscale-only mode: target '{}' is not a Tailscale CGNAT IP (100.64.0.0/10), Tailscale IPv6 (fd7a:115c:a1e0::/48), or *.ts.net MagicDNS address",
            peer
        ));
    }
    normalize_tailscale_target(peer, default_port)
        .ok_or_else(|| format!("Invalid Tailscale target address '{}'", peer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tailscale_only_feature_flag_or_explicit_check() {
        if cfg!(feature = "tailscale-only") {
            assert!(is_tailscale_only_mode());
            assert_eq!(
                update_repo_owner_and_name(),
                (TAILDESK_UPDATE_REPO_OWNER, TAILDESK_UPDATE_REPO_NAME)
            );
        }
    }

    #[test]
    fn allowed_hosts_and_urls_enforce_tailscale_boundary() {
        // Test the underlying bridge checks regardless of compile-time feature flag.
        assert!(is_tailscale_target("100.64.0.10:21116"));
        assert!(is_tailscale_target("hbbs.tail1234.ts.net"));
        assert!(!is_tailscale_target("rs-ny.rustdesk.com"));
        assert!(is_blocked_public_rustdesk_host("rs-ny.rustdesk.com"));
        assert!(is_blocked_public_rustdesk_host(
            "https://api.rustdesk.com/version/latest"
        ));
        assert!(is_tailscale_url("http://100.64.0.10:21114/api/heartbeat"));
        assert!(!is_tailscale_url("https://admin.rustdesk.com"));
    }

    #[test]
    fn normalize_direct_peer_handles_v4_v6_and_magicdns() {
        assert_eq!(
            validate_and_normalize_direct_peer("100.64.0.12", 21118).unwrap(),
            "100.64.0.12:21118"
        );
        assert_eq!(
            validate_and_normalize_direct_peer("mac.tail123.ts.net", 21118).unwrap(),
            "mac.tail123.ts.net:21118"
        );
        assert_eq!(
            validate_and_normalize_direct_peer("fd7a:115c:a1e0::1", 21118).unwrap(),
            "[fd7a:115c:a1e0::1]:21118"
        );
        assert!(validate_and_normalize_direct_peer("8.8.8.8", 21118).is_err());
        assert!(validate_and_normalize_direct_peer("192.168.1.10", 21118).is_err());
        assert!(validate_and_normalize_direct_peer("rs-ny.rustdesk.com", 21118).is_err());
    }
}
