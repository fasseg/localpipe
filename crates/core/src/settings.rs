use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::movement::USUAL;
use crate::online::BUILT_IN_HOSTS;
use crate::{ExportProfile, HostSetting};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// VRAM the engine leaves free for the desktop and this app. Applies on engine start.
    pub reserve_vram_gb: f32,
    /// Show the image while it is being generated. Applies on engine start.
    pub live_preview: bool,
    pub start_engine_on_launch: bool,
    /// Unload models from VRAM after this many idle minutes, so games get the GPU. 0 = never.
    pub unload_after_minutes: u32,
    /// Where to search for LoRAs and checkpoints. Always includes the built-in hosts.
    pub hosts: Vec<HostSetting>,
    /// Show search results that are rated as adult content.
    pub show_adult: bool,
    /// The game engine that was last exported for.
    pub export_profile: ExportProfile,
    /// Where exported models go. Asked for on the first export.
    pub export_folder: Option<PathBuf>,
    /// Ids of the movements that exported characters get.
    pub export_movements: Vec<String>,
    /// The MCP server may make things for the user's agents.
    pub agents: bool,
    pub remote_agents: RemoteAgents,
}

/// Agents on other computers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteAgents {
    /// They can connect while the app is open. Only counts together with [`Settings::agents`].
    pub enabled: bool,
    pub address: SocketAddr,
    /// The only folder that they can read from and export into.
    pub folder: Option<PathBuf>,
}

impl Default for RemoteAgents {
    fn default() -> Self {
        // All networks, and a port that no widespread program uses.
        Self { enabled: false, address: (Ipv4Addr::UNSPECIFIED, 7420).into(), folder: None }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            reserve_vram_gb: 1.5,
            live_preview: true,
            start_engine_on_launch: true,
            unload_after_minutes: 10,
            hosts: BUILT_IN_HOSTS
                .map(|host| HostSetting { host: host.into(), enabled: host == BUILT_IN_HOSTS[0] })
                .into(),
            show_adult: false,
            export_profile: ExportProfile::default(),
            export_folder: None,
            export_movements: USUAL.map(Into::into).into(),
            agents: true,
            remote_agents: RemoteAgents::default(),
        }
    }
}

impl Settings {
    /// Clamps values that would make the engine unusable.
    pub fn sanitized(mut self) -> Self {
        let reserve = if self.reserve_vram_gb.is_finite() { self.reserve_vram_gb } else { 1.5 };
        self.reserve_vram_gb = reserve.clamp(0.0, 8.0);
        self.unload_after_minutes = self.unload_after_minutes.min(24 * 60);
        for host in Self::default().hosts {
            if !self.hosts.iter().any(|known| known.host == host.host) {
                self.hosts.push(host);
            }
        }
        self
    }
}
