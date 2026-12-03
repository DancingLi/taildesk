//! Cross-platform Tailscale CLI discovery and `tailscale status --json` parsing.

use std::{
    collections::HashMap,
    net::IpAddr,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use serde::{Deserialize, Deserializer, Serialize};

use crate::{
    guard::{
        extract_target_host, is_tailscale_ip, is_tailscale_ipv4, is_tailscale_ipv6,
        select_tailscale_bind_addrs,
    },
    profile::{profile_for_path, OfficeStreamProfile},
};

/// Default RustDesk direct TCP access port.
pub const DEFAULT_DIRECT_PORT: u16 = 21118;

const STATUS_QUERY_TIMEOUT: Duration = Duration::from_secs(5);

static ANDROID_LOCAL_TAILSCALE_IPS: OnceLock<Mutex<Vec<IpAddr>>> = OnceLock::new();

fn android_ip_store() -> &'static Mutex<Vec<IpAddr>> {
    ANDROID_LOCAL_TAILSCALE_IPS.get_or_init(|| Mutex::new(Vec::new()))
}

/// Updates the cached local Tailscale interface IPs reported by Android's
/// `ConnectivityManager` / `NetworkInterface` monitor.
///
/// Only valid Tailscale CGNAT IPv4 (`100.64.0.0/10`) and Tailscale ULA IPv6
/// (`fd7a:115c:a1e0::/48`) addresses are retained; non-Tailscale IPs are dropped.
pub fn set_android_local_tailscale_ips(ips: Vec<IpAddr>) {
    let mut filtered: Vec<IpAddr> = Vec::new();
    for ip in ips {
        if is_tailscale_ip(ip) && !filtered.contains(&ip) {
            filtered.push(ip);
        }
    }
    filtered.sort_by_key(|ip| match ip {
        IpAddr::V4(_) => 0u8,
        IpAddr::V6(_) => 1u8,
    });
    if let Ok(mut guard) = android_ip_store().lock() {
        *guard = filtered;
    }
}

/// Parses comma- or whitespace-separated IP addresses and updates the Android
/// local Tailscale IP cache.
pub fn set_android_local_tailscale_ips_from_csv(csv: &str) {
    let parsed = csv
        .split(|c: char| c == ',' || c.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<IpAddr>().ok())
        .collect();
    set_android_local_tailscale_ips(parsed);
}

/// Returns the cached local Tailscale interface IPs reported on Android.
pub fn get_android_local_tailscale_ips() -> Vec<IpAddr> {
    android_ip_store()
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TailscalePeer {
    pub id: String,
    pub hostname: String,
    pub dns_name: String,
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
    pub os: String,
    pub online: bool,
    pub active: bool,
    pub direct_addr: Option<String>,
    pub relay: Option<String>,
    pub path_kind: String,
    pub connect_target: String,
    pub recommended_profile: OfficeStreamProfile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TailscaleSnapshot {
    pub available: bool,
    pub backend_state: String,
    pub tailscale_only_mode: bool,
    pub direct_bind_addrs: Vec<String>,
    pub self_node: Option<TailscalePeer>,
    pub peers: Vec<TailscalePeer>,
    pub error: Option<String>,
}

impl TailscaleSnapshot {
    fn unavailable(
        backend_state: impl Into<String>,
        tailscale_only: bool,
        error: impl Into<String>,
    ) -> Self {
        Self {
            available: false,
            backend_state: backend_state.into(),
            tailscale_only_mode: tailscale_only,
            direct_bind_addrs: Vec::new(),
            self_node: None,
            peers: Vec::new(),
            error: Some(error.into()),
        }
    }
}

#[derive(Debug, Deserialize, Default)]
struct RawStatus {
    #[serde(rename = "BackendState", default, deserialize_with = "null_as_default")]
    backend_state: String,
    #[serde(rename = "Self", default)]
    self_node: Option<RawNode>,
    #[serde(rename = "Peer", default, deserialize_with = "null_as_default")]
    peer: HashMap<String, RawNode>,
}

#[derive(Debug, Deserialize, Default)]
struct RawNode {
    #[serde(rename = "ID", default, deserialize_with = "null_as_default")]
    id: String,
    #[serde(rename = "HostName", default, deserialize_with = "null_as_default")]
    hostname: String,
    #[serde(rename = "DNSName", default, deserialize_with = "null_as_default")]
    dns_name: String,
    #[serde(rename = "OS", default, deserialize_with = "null_as_default")]
    os: String,
    #[serde(rename = "TailscaleIPs", default, deserialize_with = "null_as_default")]
    tailscale_ips: Vec<String>,
    #[serde(rename = "Online", default, deserialize_with = "null_as_default")]
    online: bool,
    #[serde(rename = "Active", default, deserialize_with = "null_as_default")]
    active: bool,
    #[serde(rename = "CurAddr", default, deserialize_with = "null_as_default")]
    cur_addr: String,
    #[serde(rename = "Relay", default, deserialize_with = "null_as_default")]
    relay: String,
    #[serde(rename = "Tags", default, deserialize_with = "null_as_default")]
    #[allow(dead_code)]
    tags: Vec<String>,
    #[serde(rename = "RxBytes", default, deserialize_with = "null_as_default")]
    #[allow(dead_code)]
    rx_bytes: u64,
    #[serde(rename = "TxBytes", default, deserialize_with = "null_as_default")]
    #[allow(dead_code)]
    tx_bytes: u64,
}

fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Locates the Tailscale CLI binary across Windows, macOS, and Linux installations.
pub fn find_tailscale_binary() -> Option<PathBuf> {
    find_tailscale_binaries().into_iter().next()
}

fn find_tailscale_binaries() -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut push_unique = |candidate: PathBuf| {
        if candidate.is_file() && !found.contains(&candidate) {
            found.push(candidate);
        }
    };

    if let Ok(explicit) = std::env::var("TAILDESK_TAILSCALE_BIN") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            push_unique(PathBuf::from(trimmed));
        }
    }

    let binary_name = if cfg!(windows) {
        "tailscale.exe"
    } else {
        "tailscale"
    };

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            push_unique(dir.join(binary_name));
        }
    }

    for candidate in platform_fallback_paths() {
        push_unique(candidate);
    }

    found
}

fn platform_fallback_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    #[cfg(target_os = "windows")]
    {
        if let Some(service_cli) = windows_service_tailscale_path() {
            paths.push(service_cli);
        }
        if let Ok(pf) = std::env::var("ProgramFiles") {
            paths.push(Path::new(&pf).join("Tailscale").join("tailscale.exe"));
        }
        if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
            paths.push(Path::new(&pf86).join("Tailscale").join("tailscale.exe"));
        }
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            paths.push(
                Path::new(&local_app)
                    .join("Tailscale")
                    .join("tailscale.exe"),
            );
        }
        paths.push(PathBuf::from(r"C:\Program Files\Tailscale\tailscale.exe"));
        paths.push(PathBuf::from(
            r"C:\Program Files (x86)\Tailscale\tailscale.exe",
        ));
    }
    #[cfg(target_os = "macos")]
    {
        paths.push(PathBuf::from(
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        ));
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                paths.push(
                    Path::new(&home)
                        .join("Applications")
                        .join("Tailscale.app")
                        .join("Contents")
                        .join("MacOS")
                        .join("Tailscale"),
                );
            }
        }
        paths.push(PathBuf::from("/usr/local/bin/tailscale"));
        paths.push(PathBuf::from("/opt/homebrew/bin/tailscale"));
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        paths.push(PathBuf::from("/usr/bin/tailscale"));
        paths.push(PathBuf::from("/usr/local/bin/tailscale"));
    }
    paths
}

#[cfg(target_os = "windows")]
fn windows_service_tailscale_path() -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let output = Command::new("reg")
        .args([
            "query",
            r"HKLM\SYSTEM\CurrentControlSet\Services\Tailscale",
            "/v",
            "ImagePath",
        ])
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_windows_service_image_path(&stdout)
}

#[cfg(any(target_os = "windows", test))]
fn parse_windows_service_image_path(reg_output: &str) -> Option<PathBuf> {
    for line in reg_output.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("ImagePath") {
            continue;
        }
        let after_type = trimmed
            .split_once("REG_EXPAND_SZ")
            .or_else(|| trimmed.split_once("REG_SZ"))?
            .1
            .trim();
        if after_type.is_empty() {
            return None;
        }
        let exe_path = if let Some(rest) = after_type.strip_prefix('"') {
            rest.split('"').next().unwrap_or("").trim()
        } else if let Some(idx) = after_type.to_ascii_lowercase().find(".exe") {
            after_type[..idx + 4].trim()
        } else {
            after_type.split_whitespace().next().unwrap_or("").trim()
        };
        if exe_path.is_empty() {
            return None;
        }
        // Split on Windows backslash or forward slash so parsing works cleanly in
        // cross-platform unit tests too.
        let dir = match exe_path.rfind(['\\', '/']) {
            Some(pos) => &exe_path[..pos],
            None => return None,
        };
        if dir.is_empty() {
            return None;
        }
        return Some(PathBuf::from(format!("{dir}\\tailscale.exe")));
    }
    None
}

/// Parses raw `tailscale status --json` output into a normalized, deterministically
/// sorted `TailscaleSnapshot`.
pub fn parse_tailscale_status_json(
    raw: &str,
    direct_port: u16,
    tailscale_only: bool,
) -> Result<TailscaleSnapshot, String> {
    let parsed: RawStatus = serde_json::from_str(raw)
        .map_err(|err| format!("Failed to parse tailscale status JSON: {err}"))?;

    let effective_port = if direct_port == 0 {
        DEFAULT_DIRECT_PORT
    } else {
        direct_port
    };

    let mut direct_bind_addrs = Vec::new();
    let self_node = parsed.self_node.map(|raw_self| {
        let parsed_ips = parse_valid_tailscale_ips(&raw_self.tailscale_ips);
        direct_bind_addrs = select_tailscale_bind_addrs(&parsed_ips, effective_port)
            .into_iter()
            .map(|sa| sa.to_string())
            .collect();
        build_peer("self", &raw_self, true, effective_port)
    });

    let mut peers = Vec::with_capacity(parsed.peer.len());
    for (map_key, raw_peer) in &parsed.peer {
        let fallback_id = if raw_peer.id.trim().is_empty() {
            map_key.as_str()
        } else {
            raw_peer.id.as_str()
        };
        let peer = build_peer(fallback_id, raw_peer, false, effective_port);
        // Exclude Mullvad / exit-only / stub entries without a valid Tailscale CGNAT/ULA IP.
        if peer.ipv4.is_none() && peer.ipv6.is_none() {
            continue;
        }
        peers.push(peer);
    }

    sort_peers_deterministically(&mut peers);

    let backend_state = parsed.backend_state.trim().to_owned();
    let available = backend_state.eq_ignore_ascii_case("Running");
    let error = if available {
        None
    } else if backend_state.is_empty() {
        Some("Tailscale backend state is unknown".to_owned())
    } else {
        Some(format!("Tailscale backend state is {backend_state}"))
    };

    Ok(TailscaleSnapshot {
        available,
        backend_state,
        tailscale_only_mode: tailscale_only,
        direct_bind_addrs,
        self_node,
        peers,
        error,
    })
}

/// Runs `tailscale status --json` with a bounded timeout and never panics.
pub fn query_tailscale_status(direct_port: u16, tailscale_only: bool) -> TailscaleSnapshot {
    if cfg!(target_os = "android") {
        let ips = get_android_local_tailscale_ips();
        return build_android_snapshot(&ips, direct_port, tailscale_only);
    }

    let candidates = find_tailscale_binaries();
    let mut non_running_snapshot: Option<TailscaleSnapshot> = None;
    let mut last_state = "NotInstalled";
    let mut last_err =
        "Tailscale CLI binary was not found in PATH or standard installation paths".to_owned();

    for bin in &candidates {
        match run_tailscale_status_cmd(bin, STATUS_QUERY_TIMEOUT) {
            Ok((status_ok, stdout, stderr)) => {
                let stdout_trimmed = stdout.trim();
                if !stdout_trimmed.is_empty() {
                    if let Ok(mut snapshot) =
                        parse_tailscale_status_json(stdout_trimmed, direct_port, tailscale_only)
                    {
                        if !status_ok && snapshot.error.is_none() && !stderr.trim().is_empty() {
                            snapshot.error = Some(stderr.trim().to_owned());
                        }
                        if snapshot.available {
                            if snapshot.direct_bind_addrs.is_empty() {
                                let effective_port = if direct_port == 0 {
                                    DEFAULT_DIRECT_PORT
                                } else {
                                    direct_port
                                };
                                let fallback_ips = discover_local_tailscale_ips();
                                snapshot.direct_bind_addrs =
                                    select_tailscale_bind_addrs(&fallback_ips, effective_port)
                                        .into_iter()
                                        .map(|sa| sa.to_string())
                                        .collect();
                            }
                            return snapshot;
                        }
                        // Non-running CLI state (e.g. `NeedsLogin` from a sandboxed macOS
                        // App Store CLI or secondary daemon): continue checking other CLI
                        // binaries and active tunnel interfaces before giving up.
                        if let Some(ref err) = snapshot.error {
                            last_err = err.clone();
                        }
                        if non_running_snapshot.is_none() {
                            non_running_snapshot = Some(snapshot);
                        }
                        continue;
                    }
                }

                last_state = "Unavailable";
                last_err = if !stderr.trim().is_empty() {
                    stderr.trim().to_owned()
                } else if !stdout_trimmed.is_empty() {
                    let preview: String = stdout_trimmed.chars().take(160).collect();
                    format!("tailscale status --json returned non-JSON output: {preview}")
                } else if !status_ok {
                    "tailscale status --json exited with a non-zero status".to_owned()
                } else {
                    "tailscale status --json returned invalid or empty JSON".to_owned()
                };
            }
            Err(err) => {
                last_state = "Unavailable";
                last_err = err;
            }
        }
    }

    let local_ips = discover_local_tailscale_ips();
    resolve_non_running_with_interface_fallback(
        non_running_snapshot,
        &local_ips,
        direct_port,
        tailscale_only,
        last_state,
        last_err,
    )
}

fn resolve_non_running_with_interface_fallback(
    non_running_snapshot: Option<TailscaleSnapshot>,
    local_ips: &[IpAddr],
    direct_port: u16,
    tailscale_only: bool,
    last_state: &str,
    last_err: String,
) -> TailscaleSnapshot {
    let preferred_hostname = non_running_snapshot
        .as_ref()
        .and_then(|s| s.self_node.as_ref())
        .map(|n| n.hostname.as_str())
        .filter(|h| !h.trim().is_empty());

    if let Some(fallback_snapshot) = build_interface_fallback_snapshot(
        local_ips,
        direct_port,
        tailscale_only,
        preferred_hostname,
        last_err.clone(),
    ) {
        return fallback_snapshot;
    }

    if let Some(snapshot) = non_running_snapshot {
        return snapshot;
    }

    TailscaleSnapshot::unavailable(last_state, tailscale_only, last_err)
}

fn discover_local_tailscale_ips() -> Vec<IpAddr> {
    #[cfg(target_os = "macos")]
    {
        for ifconfig_bin in ["/sbin/ifconfig", "ifconfig"] {
            if let Ok(output) = Command::new(ifconfig_bin).stdin(Stdio::null()).output() {
                if output.status.success() {
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    let ips = parse_macos_ifconfig_tailscale_ips(&stdout);
                    if !ips.is_empty() {
                        return ips;
                    }
                }
            }
        }
    }
    Vec::new()
}

fn build_android_snapshot(
    ips: &[IpAddr],
    direct_port: u16,
    tailscale_only: bool,
) -> TailscaleSnapshot {
    let effective_port = if direct_port == 0 {
        DEFAULT_DIRECT_PORT
    } else {
        direct_port
    };
    let bind_addrs = select_tailscale_bind_addrs(ips, effective_port);
    if bind_addrs.is_empty() {
        return TailscaleSnapshot::unavailable(
            "Stopped",
            tailscale_only,
            "Tailscale VPN is not active on this Android device",
        );
    }

    let ipv4 = ips.iter().find_map(|ip| match ip {
        IpAddr::V4(v4) if is_tailscale_ipv4(*v4) => Some(v4.to_string()),
        _ => None,
    });
    let ipv6 = ips.iter().find_map(|ip| match ip {
        IpAddr::V6(v6) if is_tailscale_ipv6(*v6) => Some(v6.to_string()),
        _ => None,
    });
    let connect_target = compute_connect_target(ipv4.as_deref(), ipv6.as_deref(), effective_port);

    let self_node = TailscalePeer {
        id: "self".to_owned(),
        hostname: "Android".to_owned(),
        dns_name: String::new(),
        ipv4,
        ipv6,
        os: "android".to_owned(),
        online: true,
        active: true,
        direct_addr: None,
        relay: None,
        path_kind: "self".to_owned(),
        connect_target,
        recommended_profile: profile_for_path("self", None),
    };

    TailscaleSnapshot {
        available: true,
        backend_state: "Running".to_owned(),
        tailscale_only_mode: tailscale_only,
        direct_bind_addrs: bind_addrs.into_iter().map(|sa| sa.to_string()).collect(),
        self_node: Some(self_node),
        peers: Vec::new(),
        error: None,
    }
}

fn build_interface_fallback_snapshot(
    ips: &[IpAddr],
    direct_port: u16,
    tailscale_only: bool,
    preferred_hostname: Option<&str>,
    cli_err: String,
) -> Option<TailscaleSnapshot> {
    let effective_port = if direct_port == 0 {
        DEFAULT_DIRECT_PORT
    } else {
        direct_port
    };
    let bind_addrs = select_tailscale_bind_addrs(ips, effective_port);
    if bind_addrs.is_empty() {
        return None;
    }

    let ipv4 = ips.iter().find_map(|ip| match ip {
        IpAddr::V4(v4) if is_tailscale_ipv4(*v4) => Some(v4.to_string()),
        _ => None,
    });
    let ipv6 = ips.iter().find_map(|ip| match ip {
        IpAddr::V6(v6) if is_tailscale_ipv6(*v6) => Some(v6.to_string()),
        _ => None,
    });
    let connect_target = compute_connect_target(ipv4.as_deref(), ipv6.as_deref(), effective_port);

    let os_name = if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    };

    let hostname = preferred_hostname
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(local_machine_hostname);

    let self_node = TailscalePeer {
        id: "self".to_owned(),
        hostname,
        dns_name: String::new(),
        ipv4,
        ipv6,
        os: os_name.to_owned(),
        online: true,
        active: true,
        direct_addr: None,
        relay: None,
        path_kind: "self".to_owned(),
        connect_target,
        recommended_profile: profile_for_path("self", None),
    };

    Some(TailscaleSnapshot {
        available: true,
        backend_state: "Running".to_owned(),
        tailscale_only_mode: tailscale_only,
        direct_bind_addrs: bind_addrs.into_iter().map(|sa| sa.to_string()).collect(),
        self_node: Some(self_node),
        peers: Vec::new(),
        error: Some(format!(
            "Local Tailscale IP detected via tunnel interface (incoming connections enabled); peer list unavailable ({cli_err})."
        )),
    })
}

fn local_machine_hostname() -> String {
    #[cfg(target_os = "macos")]
    {
        if let Ok(output) = Command::new("/bin/hostname")
            .arg("-s")
            .stdin(Stdio::null())
            .output()
        {
            if output.status.success() {
                let name = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                if !name.is_empty() {
                    return name;
                }
            }
        }
    }
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_default()
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_ifconfig_tailscale_ips(ifconfig_output: &str) -> Vec<IpAddr> {
    struct TunnelCandidate {
        is_tailscale_mtu: bool,
        has_tailscale_v6: bool,
        ips: Vec<IpAddr>,
    }

    let mut candidates: Vec<TunnelCandidate> = Vec::new();
    let mut current: Option<TunnelCandidate> = None;

    for line in ifconfig_output.lines() {
        if !line.starts_with(char::is_whitespace) && !line.is_empty() {
            if let Some(done) = current.take() {
                if !done.ips.is_empty() {
                    candidates.push(done);
                }
            }
            if let Some((iface, rest)) = line.split_once(':') {
                let iface_lower = iface.trim().to_ascii_lowercase();
                let is_tunnel =
                    iface_lower.starts_with("utun") || iface_lower.starts_with("tailscale");
                let is_up = rest
                    .split_once('<')
                    .and_then(|(_, after_open)| after_open.split_once('>'))
                    .is_some_and(|(flags, _)| flags.split(',').any(|f| f.trim() == "UP"));
                if is_tunnel && is_up {
                    let is_tailscale_mtu = rest
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .windows(2)
                        .any(|w| w[0] == "mtu" && w[1] == "1280");
                    current = Some(TunnelCandidate {
                        is_tailscale_mtu,
                        has_tailscale_v6: false,
                        ips: Vec::new(),
                    });
                }
            }
            continue;
        }

        let Some(entry) = current.as_mut() else {
            continue;
        };

        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("inet ") {
            if let Some(token) = rest.split_whitespace().next() {
                if let Ok(v4) = token.parse::<std::net::Ipv4Addr>() {
                    if is_tailscale_ipv4(v4) {
                        let ip = IpAddr::V4(v4);
                        if !entry.ips.contains(&ip) {
                            entry.ips.push(ip);
                        }
                    }
                }
            }
        } else if let Some(rest) = trimmed.strip_prefix("inet6 ") {
            if let Some(token) = rest.split_whitespace().next() {
                let addr_only = token.split('%').next().unwrap_or(token);
                if let Ok(v6) = addr_only.parse::<std::net::Ipv6Addr>() {
                    if is_tailscale_ipv6(v6) {
                        entry.has_tailscale_v6 = true;
                        let ip = IpAddr::V6(v6);
                        if !entry.ips.contains(&ip) {
                            entry.ips.push(ip);
                        }
                    }
                }
            }
        }
    }

    if let Some(done) = current.take() {
        if !done.ips.is_empty() {
            candidates.push(done);
        }
    }

    // Prefer genuine Tailscale utun (carries fd7a:115c:a1e0::/48 or mtu 1280) ahead of
    // any coexisting third-party proxy TUN (e.g. Shadowrocket / Clash).
    candidates.sort_by_key(|c| (!c.has_tailscale_v6, !c.is_tailscale_mtu));

    let mut ordered = Vec::new();
    for c in candidates {
        for ip in c.ips {
            if !ordered.contains(&ip) {
                ordered.push(ip);
            }
        }
    }
    ordered
}

/// Resolves the recommended `OfficeStreamProfile` for a target IP, `ip:port`,
/// MagicDNS name, or hostname within a `TailscaleSnapshot`.
pub fn find_profile_for_target(snapshot: &TailscaleSnapshot, target: &str) -> OfficeStreamProfile {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return OfficeStreamProfile::conservative();
    }
    let normalized_host = extract_target_host(trimmed);

    for peer in &snapshot.peers {
        if peer.connect_target.eq_ignore_ascii_case(trimmed) {
            return peer.recommended_profile.clone();
        }
        if let Some(host) = normalized_host.as_deref() {
            if peer
                .ipv4
                .as_deref()
                .is_some_and(|ip| ip.eq_ignore_ascii_case(host))
                || peer
                    .ipv6
                    .as_deref()
                    .is_some_and(|ip| ip.eq_ignore_ascii_case(host))
                || (!peer.dns_name.is_empty() && peer.dns_name.eq_ignore_ascii_case(host))
                || (!peer.hostname.is_empty() && peer.hostname.eq_ignore_ascii_case(host))
            {
                return peer.recommended_profile.clone();
            }
        }
    }

    OfficeStreamProfile::conservative()
}

fn run_tailscale_status_cmd(
    bin: &Path,
    timeout: Duration,
) -> Result<(bool, String, String), String> {
    let mut cmd = Command::new(bin);
    cmd.args(["status", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    #[cfg(target_os = "macos")]
    {
        // Tailscale.app's embedded CLI checks for a terminal environment (`TERM`);
        // when spawned from a Finder/launchd GUI app with no `TERM`, it tries to
        // start the GUI and prints `Tailscale.CLIError error 3` to stdout instead of JSON.
        let has_term = std::env::var_os("TERM").is_some_and(|v| !v.is_empty());
        if !has_term {
            cmd.env("TERM", "xterm-256color");
        }
    }

    let mut child = cmd
        .spawn()
        .map_err(|err| format!("Failed to spawn {}: {err}", bin.display()))?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_reader = std::thread::spawn(move || -> String {
        let mut buf = String::new();
        if let Some(mut pipe) = stdout_pipe {
            let _ = std::io::Read::read_to_string(&mut pipe, &mut buf);
        }
        buf
    });
    let stderr_reader = std::thread::spawn(move || -> String {
        let mut buf = String::new();
        if let Some(mut pipe) = stderr_pipe {
            let _ = std::io::Read::read_to_string(&mut pipe, &mut buf);
        }
        buf
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(exit_status)) => break Ok(exit_status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err("Timed out waiting for tailscale status --json".to_owned());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(err) => break Err(format!("Failed while waiting for tailscale CLI: {err}")),
        }
    };

    let stdout = stdout_reader.join().unwrap_or_default();
    let stderr = stderr_reader.join().unwrap_or_default();

    match status {
        Ok(exit_status) => Ok((exit_status.success(), stdout, stderr)),
        Err(err) => Err(err),
    }
}

fn parse_valid_tailscale_ips(raw_ips: &[String]) -> Vec<IpAddr> {
    let mut out = Vec::new();
    for s in raw_ips {
        if let Ok(ip) = s.trim().parse::<IpAddr>() {
            match ip {
                IpAddr::V4(v4) if is_tailscale_ipv4(v4) => out.push(ip),
                IpAddr::V6(v6) if is_tailscale_ipv6(v6) => out.push(ip),
                _ => {}
            }
        }
    }
    out
}

fn build_peer(fallback_id: &str, raw: &RawNode, is_self: bool, direct_port: u16) -> TailscalePeer {
    let id = if raw.id.trim().is_empty() {
        fallback_id.to_owned()
    } else {
        raw.id.trim().to_owned()
    };

    let valid_ips = parse_valid_tailscale_ips(&raw.tailscale_ips);
    let ipv4 = valid_ips.iter().find_map(|ip| match ip {
        IpAddr::V4(v4) => Some(v4.to_string()),
        IpAddr::V6(_) => None,
    });
    let ipv6 = valid_ips.iter().find_map(|ip| match ip {
        IpAddr::V6(v6) => Some(v6.to_string()),
        IpAddr::V4(_) => None,
    });

    let direct_addr = non_empty_trimmed(&raw.cur_addr);
    let relay = non_empty_trimmed(&raw.relay);

    let path_kind = if is_self {
        "self".to_owned()
    } else if !raw.online {
        "offline".to_owned()
    } else if direct_addr.is_some() {
        "direct".to_owned()
    } else {
        "relay".to_owned()
    };

    let connect_target = compute_connect_target(ipv4.as_deref(), ipv6.as_deref(), direct_port);
    let recommended_profile = profile_for_path(&path_kind, relay.as_deref());

    TailscalePeer {
        id,
        hostname: raw.hostname.trim().to_owned(),
        dns_name: raw.dns_name.trim().trim_end_matches('.').to_owned(),
        ipv4,
        ipv6,
        os: raw.os.trim().to_owned(),
        online: raw.online,
        active: raw.active,
        direct_addr,
        relay,
        path_kind,
        connect_target,
        recommended_profile,
    }
}

fn non_empty_trimmed(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn compute_connect_target(ipv4: Option<&str>, ipv6: Option<&str>, direct_port: u16) -> String {
    if let Some(v4) = ipv4 {
        if direct_port == DEFAULT_DIRECT_PORT || direct_port == 0 {
            return v4.to_owned();
        }
        return format!("{v4}:{direct_port}");
    }
    if let Some(v6) = ipv6 {
        if direct_port == DEFAULT_DIRECT_PORT || direct_port == 0 {
            return v6.to_owned();
        }
        return format!("[{v6}]:{direct_port}");
    }
    String::new()
}

fn sort_peers_deterministically(peers: &mut [TailscalePeer]) {
    peers.sort_by(|a, b| {
        (!a.online)
            .cmp(&(!b.online))
            .then_with(|| path_rank(&a.path_kind).cmp(&path_rank(&b.path_kind)))
            .then_with(|| {
                a.hostname
                    .to_ascii_lowercase()
                    .cmp(&b.hostname.to_ascii_lowercase())
            })
            .then_with(|| {
                a.dns_name
                    .to_ascii_lowercase()
                    .cmp(&b.dns_name.to_ascii_lowercase())
            })
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn path_rank(path_kind: &str) -> u8 {
    match path_kind {
        "direct" => 0,
        "relay" => 1,
        "offline" => 2,
        _ => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_MIXED_STATUS: &str = r#"{
        "BackendState": "Running",
        "Self": {
            "ID": "nSelf001",
            "HostName": "win-workstation",
            "DNSName": "win-workstation.tail12345.ts.net.",
            "OS": "windows",
            "TailscaleIPs": ["100.64.0.10", "fd7a:115c:a1e0::10"],
            "Online": true,
            "Active": false,
            "CurAddr": "",
            "Relay": "sjc",
            "Tags": ["tag:office"],
            "RxBytes": 0,
            "TxBytes": 0
        },
        "Peer": {
            "nodekey:offline": {
                "ID": "nPeerOffline",
                "HostName": "alpha-linux",
                "DNSName": "alpha-linux.tail12345.ts.net.",
                "OS": "linux",
                "TailscaleIPs": ["100.64.0.30"],
                "Online": false,
                "Active": false,
                "CurAddr": "",
                "Relay": "lax"
            },
            "nodekey:relay": {
                "ID": "nPeerRelay",
                "HostName": "beijing-mac",
                "DNSName": "beijing-mac.tail12345.ts.net.",
                "OS": "macOS",
                "TailscaleIPs": ["100.64.0.20", "fd7a:115c:a1e0::20"],
                "Online": true,
                "Active": true,
                "CurAddr": "",
                "Relay": "sjc",
                "Tags": ["tag:dev"],
                "RxBytes": 4096,
                "TxBytes": 8192
            },
            "nodekey:direct": {
                "ID": "nPeerDirect",
                "HostName": "zeta-macbook",
                "DNSName": "zeta-macbook.tail12345.ts.net.",
                "OS": "macOS",
                "TailscaleIPs": ["100.64.0.15", "fd7a:115c:a1e0::15"],
                "Online": true,
                "Active": true,
                "CurAddr": "203.0.113.50:41641",
                "Relay": "lax",
                "Tags": null,
                "RxBytes": 99999,
                "TxBytes": 88888
            },
            "nodekey:v6only": {
                "ID": "nPeerV6Only",
                "HostName": "ipv6-mac",
                "DNSName": "ipv6-mac.tail12345.ts.net.",
                "OS": "macOS",
                "TailscaleIPs": ["fd7a:115c:a1e0::99"],
                "Online": true,
                "Active": false,
                "CurAddr": "[2001:db8::9]:41641",
                "Relay": "sjc"
            },
            "nodekey:mullvad": {
                "ID": "nMullvadExit",
                "HostName": "us-lax-wg-001",
                "DNSName": "us-lax-wg-001.mullvad.ts.net.",
                "OS": "linux",
                "TailscaleIPs": null,
                "Online": true,
                "Active": false,
                "CurAddr": "",
                "Relay": ""
            },
            "nodekey:bogusip": {
                "ID": "nBogusPublic",
                "HostName": "bogus-exit",
                "DNSName": "bogus.example.com.",
                "OS": "linux",
                "TailscaleIPs": ["192.168.1.99", "8.8.8.8"],
                "Online": true,
                "Active": false,
                "CurAddr": "",
                "Relay": ""
            }
        }
    }"#;

    #[test]
    fn parses_real_world_mixed_peers_and_sorts_deterministically() {
        let snap = parse_tailscale_status_json(SAMPLE_MIXED_STATUS, 21118, true).unwrap();
        assert!(snap.available);
        assert_eq!(snap.backend_state, "Running");
        assert!(snap.tailscale_only_mode);
        assert_eq!(snap.error, None);
        assert_eq!(
            snap.direct_bind_addrs,
            vec!["100.64.0.10:21118", "[fd7a:115c:a1e0::10]:21118"]
        );

        let self_node = snap.self_node.as_ref().unwrap();
        assert_eq!(self_node.path_kind, "self");
        assert_eq!(self_node.dns_name, "win-workstation.tail12345.ts.net");
        assert_eq!(self_node.connect_target, "100.64.0.10");

        // Mullvad and non-Tailscale-IP entries must be excluded.
        assert_eq!(snap.peers.len(), 4);

        // Sort order: Online Direct (ipv6-mac, zeta-macbook) -> Online Relay (beijing-mac) -> Offline (alpha-linux)
        assert_eq!(snap.peers[0].hostname, "ipv6-mac");
        assert_eq!(snap.peers[0].path_kind, "direct");
        assert_eq!(snap.peers[0].connect_target, "fd7a:115c:a1e0::99");
        assert_eq!(snap.peers[0].recommended_profile.mode, "office_direct");

        assert_eq!(snap.peers[1].hostname, "zeta-macbook");
        assert_eq!(snap.peers[1].path_kind, "direct");
        assert_eq!(snap.peers[1].connect_target, "100.64.0.15");
        assert_eq!(snap.peers[1].recommended_profile.max_bitrate_kbps, 12_000);
        assert_eq!(snap.peers[1].recommended_profile.target_fps, 60);

        assert_eq!(snap.peers[2].hostname, "beijing-mac");
        assert_eq!(snap.peers[2].path_kind, "relay");
        assert_eq!(snap.peers[2].connect_target, "100.64.0.20");
        assert_eq!(snap.peers[2].recommended_profile.mode, "office_derp_relay");
        assert_eq!(snap.peers[2].recommended_profile.max_bitrate_kbps, 3_500);
        assert_eq!(snap.peers[2].recommended_profile.target_fps, 30);
        assert_eq!(
            snap.peers[2].recommended_profile.relay_region.as_deref(),
            Some("sjc")
        );

        assert_eq!(snap.peers[3].hostname, "alpha-linux");
        assert_eq!(snap.peers[3].path_kind, "offline");
        assert_eq!(
            snap.peers[3].recommended_profile.mode,
            "office_conservative"
        );
    }

    #[test]
    fn custom_direct_port_updates_connect_target_and_bind_addrs() {
        let snap = parse_tailscale_status_json(SAMPLE_MIXED_STATUS, 22118, false).unwrap();
        assert!(!snap.tailscale_only_mode);
        assert_eq!(
            snap.direct_bind_addrs,
            vec!["100.64.0.10:22118", "[fd7a:115c:a1e0::10]:22118"]
        );
        assert_eq!(snap.peers[0].connect_target, "[fd7a:115c:a1e0::99]:22118");
        assert_eq!(snap.peers[1].connect_target, "100.64.0.15:22118");
    }

    #[test]
    fn handles_stopped_and_needs_login_and_null_peers() {
        let stopped_json = r#"{
            "BackendState": "Stopped",
            "Self": null,
            "Peer": null
        }"#;
        let snap = parse_tailscale_status_json(stopped_json, 21118, true).unwrap();
        assert!(!snap.available);
        assert_eq!(snap.backend_state, "Stopped");
        assert!(snap.self_node.is_none());
        assert!(snap.peers.is_empty());
        assert!(snap.direct_bind_addrs.is_empty());
        assert!(snap.error.as_deref().unwrap_or("").contains("Stopped"));
    }

    #[test]
    fn rejects_malformed_json_gracefully() {
        let err = parse_tailscale_status_json("{not valid json", 21118, true).unwrap_err();
        assert!(err.contains("Failed to parse tailscale status JSON"));
    }

    #[test]
    fn finds_profile_by_ip_port_or_magicdns() {
        let snap = parse_tailscale_status_json(SAMPLE_MIXED_STATUS, 21118, true).unwrap();
        assert_eq!(
            find_profile_for_target(&snap, "100.64.0.20").mode,
            "office_derp_relay"
        );
        assert_eq!(
            find_profile_for_target(&snap, "100.64.0.15:21118").mode,
            "office_direct"
        );
        assert_eq!(
            find_profile_for_target(&snap, "beijing-mac.tail12345.ts.net").mode,
            "office_derp_relay"
        );
        assert_eq!(
            find_profile_for_target(&snap, "100.64.0.99").mode,
            "office_conservative"
        );
    }

    #[test]
    fn snapshot_serializes_with_exact_contract_keys() {
        let snap = parse_tailscale_status_json(SAMPLE_MIXED_STATUS, 21118, true).unwrap();
        let val = serde_json::to_value(&snap).unwrap();
        for key in [
            "available",
            "backend_state",
            "tailscale_only_mode",
            "direct_bind_addrs",
            "self_node",
            "peers",
            "error",
        ] {
            assert!(val.get(key).is_some(), "missing snapshot key {key}");
        }
        let peer_val = &val["peers"][1];
        for key in [
            "id",
            "hostname",
            "dns_name",
            "ipv4",
            "ipv6",
            "os",
            "online",
            "active",
            "direct_addr",
            "relay",
            "path_kind",
            "connect_target",
            "recommended_profile",
        ] {
            assert!(peer_val.get(key).is_some(), "missing peer key {key}");
        }
        let prof_val = &peer_val["recommended_profile"];
        for key in [
            "mode",
            "max_bitrate_kbps",
            "target_fps",
            "quality_label",
            "enable_sharp_text",
            "is_relayed",
            "relay_region",
        ] {
            assert!(prof_val.get(key).is_some(), "missing profile key {key}");
        }
    }

    #[test]
    fn parses_windows_service_image_path_custom_drive_and_quoted() {
        let reg_unquoted = "\r\nHKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\Tailscale\r\n    ImagePath    REG_EXPAND_SZ    F:\\Tailscale\\tailscaled.exe\r\n";
        assert_eq!(
            parse_windows_service_image_path(reg_unquoted),
            Some(PathBuf::from(r"F:\Tailscale\tailscale.exe"))
        );

        let reg_quoted = "    ImagePath    REG_SZ    \"D:\\Program Files\\Tailscale\\tailscaled.exe\" /service\n";
        assert_eq!(
            parse_windows_service_image_path(reg_quoted),
            Some(PathBuf::from(r"D:\Program Files\Tailscale\tailscale.exe"))
        );

        assert_eq!(parse_windows_service_image_path("ERROR: not found"), None);
    }

    #[test]
    fn parses_macos_ifconfig_tailscale_ips_from_utun_only() {
        let sample = "\
lo0: flags=8049<UP,LOOPBACK,RUNNING,MULTICAST> mtu 16384
\tinet 127.0.0.1 netmask 0xff000000
en0: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500
\tinet 100.64.0.91 netmask 0xffffff00 broadcast 100.64.0.255
\tinet 192.168.1.20 netmask 0xffffff00
utun2: flags=8051<UP,POINTOPOINT,RUNNING,MULTICAST> mtu 4064
\tinet 100.64.0.88 --> 100.64.0.88 netmask 0xffffffff
utun3: flags=8050<POINTOPOINT,RUNNING,MULTICAST> mtu 1280
\tinet 100.64.0.92 --> 100.64.0.92 netmask 0xffffffff
utun4: flags=8051<UP,POINTOPOINT,RUNNING,MULTICAST> mtu 1280
\tinet 100.64.0.42 --> 100.64.0.42 netmask 0xffffffff
\tinet6 fe80::abcd:1234:5678:9abc%utun4 prefixlen 64 scopeid 0x16
\tinet6 fd7a:115c:a1e0::42%utun4 prefixlen 128
";
        let ips = parse_macos_ifconfig_tailscale_ips(sample);
        // Genuine Tailscale utun4 (mtu 1280 + fd7a:115c:a1e0::) must come ahead of proxy utun2
        assert_eq!(ips[0], "100.64.0.42".parse::<IpAddr>().unwrap());
        assert_eq!(ips[1], "fd7a:115c:a1e0::42".parse::<IpAddr>().unwrap());
        assert!(!ips.contains(&"100.64.0.91".parse::<IpAddr>().unwrap()));
        assert!(!ips.contains(&"100.64.0.92".parse::<IpAddr>().unwrap()));
    }

    #[test]
    fn interface_fallback_snapshot_populates_self_and_bind_addrs() {
        let ips = vec![
            "fd7a:115c:a1e0::42".parse::<IpAddr>().unwrap(),
            "100.64.0.42".parse::<IpAddr>().unwrap(),
        ];
        let snap = build_interface_fallback_snapshot(
            &ips,
            DEFAULT_DIRECT_PORT,
            true,
            Some("TestMac"),
            "Tailscale.CLIError error 3".to_owned(),
        )
        .expect("fallback snapshot should be constructed");

        assert!(snap.available);
        assert_eq!(snap.backend_state, "Running");
        assert!(snap.tailscale_only_mode);
        assert_eq!(
            snap.direct_bind_addrs,
            vec![
                "100.64.0.42:21118".to_owned(),
                "[fd7a:115c:a1e0::42]:21118".to_owned(),
            ]
        );
        let self_node = snap.self_node.expect("self_node populated");
        assert_eq!(self_node.hostname, "TestMac");
        assert_eq!(self_node.ipv4.as_deref(), Some("100.64.0.42"));
        assert_eq!(self_node.connect_target, "100.64.0.42");
        assert!(self_node.online);
        assert!(snap
            .error
            .as_deref()
            .unwrap_or("")
            .contains("Tailscale.CLIError error 3"));
    }

    #[test]
    fn overrides_needs_login_cli_when_active_utun_ip_exists() {
        let needs_login = parse_tailscale_status_json(
            r#"{"BackendState":"NeedsLogin","Self":{"HostName":"TestMac","TailscaleIPs":[]},"Peer":null}"#,
            DEFAULT_DIRECT_PORT,
            true,
        )
        .unwrap();
        assert!(!needs_login.available);

        let local_ips = vec!["100.64.0.42".parse::<IpAddr>().unwrap()];
        let resolved = resolve_non_running_with_interface_fallback(
            Some(needs_login.clone()),
            &local_ips,
            DEFAULT_DIRECT_PORT,
            true,
            "Unavailable",
            "Tailscale backend state is NeedsLogin".to_owned(),
        );
        assert!(resolved.available);
        assert_eq!(resolved.backend_state, "Running");
        assert_eq!(resolved.direct_bind_addrs, vec!["100.64.0.42:21118"]);
        assert_eq!(
            resolved.self_node.as_ref().map(|n| n.hostname.as_str()),
            Some("TestMac")
        );
        assert_eq!(
            resolved.self_node.as_ref().and_then(|n| n.ipv4.as_deref()),
            Some("100.64.0.42")
        );

        // When no active utun IP exists, preserve the authoritative NeedsLogin state.
        let still_needs_login = resolve_non_running_with_interface_fallback(
            Some(needs_login),
            &[],
            DEFAULT_DIRECT_PORT,
            true,
            "Unavailable",
            "Tailscale backend state is NeedsLogin".to_owned(),
        );
        assert!(!still_needs_login.available);
        assert_eq!(still_needs_login.backend_state, "NeedsLogin");
    }

    #[test]
    fn android_local_ip_cache_filters_and_builds_snapshot() {
        set_android_local_tailscale_ips_from_csv(
            "192.168.1.25, fd7a:115c:a1e0::42, 100.64.0.77, 10.0.0.1, 100.64.0.77",
        );
        let cached = get_android_local_tailscale_ips();
        assert_eq!(
            cached,
            vec![
                "100.64.0.77".parse::<IpAddr>().unwrap(),
                "fd7a:115c:a1e0::42".parse::<IpAddr>().unwrap(),
            ]
        );

        let running = build_android_snapshot(&cached, DEFAULT_DIRECT_PORT, true);
        assert!(running.available);
        assert_eq!(running.backend_state, "Running");
        assert!(running.error.is_none());
        assert_eq!(
            running.direct_bind_addrs,
            vec!["100.64.0.77:21118", "[fd7a:115c:a1e0::42]:21118"]
        );
        assert_eq!(
            running.self_node.as_ref().and_then(|n| n.ipv4.as_deref()),
            Some("100.64.0.77")
        );
        assert_eq!(
            running.self_node.as_ref().map(|n| n.os.as_str()),
            Some("android")
        );

        set_android_local_tailscale_ips_from_csv("");
        let stopped = build_android_snapshot(
            &get_android_local_tailscale_ips(),
            DEFAULT_DIRECT_PORT,
            true,
        );
        assert!(!stopped.available);
        assert_eq!(stopped.backend_state, "Stopped");
        assert!(stopped.direct_bind_addrs.is_empty());
        assert!(stopped.self_node.is_none());
    }
}
