//! Path-aware cross-border office and coding remote desktop stream profiles.

use serde::{Deserialize, Serialize};

/// Stream tuning preset derived from the active Tailscale path to a peer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficeStreamProfile {
    pub mode: String,
    pub max_bitrate_kbps: u32,
    pub target_fps: u32,
    pub quality_label: String,
    pub enable_sharp_text: bool,
    pub is_relayed: bool,
    pub relay_region: Option<String>,
}

impl OfficeStreamProfile {
    /// Direct WireGuard P2P over Tailscale: crisp 60 fps coding/office text clarity.
    pub fn direct() -> Self {
        Self {
            mode: "office_direct".to_owned(),
            max_bitrate_kbps: 12_000,
            target_fps: 60,
            quality_label: "balanced_crisp_text".to_owned(),
            enable_sharp_text: true,
            is_relayed: false,
            relay_region: None,
        }
    }

    /// Relayed over Tailscale DERP TCP (cross-border fallback): bounded bitrate for low jitter.
    pub fn derp_relay(relay: Option<&str>) -> Self {
        let relay_region = relay
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        Self {
            mode: "office_derp_relay".to_owned(),
            max_bitrate_kbps: 3_500,
            target_fps: 30,
            quality_label: "crisp_text_low_jitter".to_owned(),
            enable_sharp_text: true,
            is_relayed: true,
            relay_region,
        }
    }

    /// Conservative safe fallback for offline, self, or unrecognized peers.
    pub fn conservative() -> Self {
        Self {
            mode: "office_conservative".to_owned(),
            max_bitrate_kbps: 4_000,
            target_fps: 30,
            quality_label: "crisp_text_conservative".to_owned(),
            enable_sharp_text: true,
            is_relayed: false,
            relay_region: None,
        }
    }
}

impl Default for OfficeStreamProfile {
    fn default() -> Self {
        Self::conservative()
    }
}

/// Maps a Tailscale peer `path_kind` (`"direct"`, `"relay"`, `"offline"`, `"self"`)
/// and optional DERP region code to an `OfficeStreamProfile`.
pub fn profile_for_path(path_kind: &str, relay: Option<&str>) -> OfficeStreamProfile {
    match path_kind {
        "direct" => OfficeStreamProfile::direct(),
        "relay" => OfficeStreamProfile::derp_relay(relay),
        _ => OfficeStreamProfile::conservative(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_profile_matches_contract() {
        let p = profile_for_path("direct", Some("sjc"));
        assert_eq!(p.mode, "office_direct");
        assert_eq!(p.max_bitrate_kbps, 12_000);
        assert_eq!(p.target_fps, 60);
        assert_eq!(p.quality_label, "balanced_crisp_text");
        assert!(p.enable_sharp_text);
        assert!(!p.is_relayed);
        assert_eq!(p.relay_region, None);
    }

    #[test]
    fn relay_profile_matches_contract() {
        let p = profile_for_path("relay", Some("lax"));
        assert_eq!(p.mode, "office_derp_relay");
        assert_eq!(p.max_bitrate_kbps, 3_500);
        assert_eq!(p.target_fps, 30);
        assert_eq!(p.quality_label, "crisp_text_low_jitter");
        assert!(p.enable_sharp_text);
        assert!(p.is_relayed);
        assert_eq!(p.relay_region.as_deref(), Some("lax"));
    }

    #[test]
    fn offline_and_unknown_use_conservative_fallback() {
        for kind in ["offline", "self", "unknown", ""] {
            let p = profile_for_path(kind, Some("sin"));
            assert_eq!(p.mode, "office_conservative");
            assert_eq!(p.max_bitrate_kbps, 4_000);
            assert_eq!(p.target_fps, 30);
            assert!(p.enable_sharp_text);
            assert!(!p.is_relayed);
            assert_eq!(p.relay_region, None);
        }
    }
}
