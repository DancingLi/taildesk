//! Pure-Rust Tailscale discovery, strict address guard, and office stream
//! profile selection for TailDesk.

pub mod guard;
pub mod profile;
pub mod status;

pub use guard::{
    is_blocked_public_rustdesk_host, is_tailscale_ip, is_tailscale_ipv4, is_tailscale_ipv6,
    is_tailscale_magic_dns, is_tailscale_target, is_tailscale_url, normalize_tailscale_target,
    select_tailscale_bind_addrs,
};
pub use profile::{profile_for_path, OfficeStreamProfile};
pub use status::{
    find_profile_for_target, find_tailscale_binary, get_android_local_tailscale_ips,
    parse_tailscale_status_json, query_tailscale_status, set_android_local_tailscale_ips,
    set_android_local_tailscale_ips_from_csv, TailscalePeer, TailscaleSnapshot,
    DEFAULT_DIRECT_PORT,
};
