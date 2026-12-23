//! Reads VRAM usage from the kernel's amdgpu driver.

use std::path::{Path, PathBuf};
use std::time::Duration;

use lp_core::api::{Event, VramUsage};
use tokio::sync::mpsc;

const INTERVAL: Duration = Duration::from_secs(1);
/// Smaller changes are noise from the desktop.
const MEANINGFUL_BYTES: u64 = 64 << 20;

#[derive(Debug, Clone)]
pub struct Gpu {
    device: PathBuf,
}

impl Gpu {
    pub fn find() -> Option<Self> {
        Self::find_in(Path::new("/sys/class/drm"))
    }

    /// The card with the most VRAM, so that integrated graphics are not picked.
    fn find_in(folder: &Path) -> Option<Self> {
        std::fs::read_dir(folder)
            .ok()?
            .flatten()
            .map(|entry| Self { device: entry.path().join("device") })
            .filter_map(|gpu| Some((gpu.usage()?.total, gpu)))
            .max_by_key(|(total, _)| *total)
            .map(|(_, gpu)| gpu)
    }

    pub fn usage(&self) -> Option<VramUsage> {
        let read = |name: &str| {
            std::fs::read_to_string(self.device.join(name)).ok()?.trim().parse::<u64>().ok()
        };
        Some(VramUsage { used: read("mem_info_vram_used")?, total: read("mem_info_vram_total")? })
    }

    pub async fn watch(self, events: mpsc::UnboundedSender<Event>, mut sent: Option<VramUsage>) {
        let mut timer = tokio::time::interval(INTERVAL);
        loop {
            timer.tick().await;
            let Some(usage) = self.usage() else { continue };
            if sent.is_none_or(|sent| is_meaningful(sent, usage)) {
                sent = Some(usage);
                let _ = events.send(Event::Vram(usage));
            }
        }
    }
}

fn is_meaningful(before: VramUsage, now: VramUsage) -> bool {
    before.total != now.total || before.used.abs_diff(now.used) >= MEANINGFUL_BYTES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_card_with_the_most_vram() {
        let dir = tempfile::tempdir().unwrap();
        for (card, total) in [("card0", "536870912\n"), ("card1", "17163091968\n")] {
            let device = dir.path().join(card).join("device");
            std::fs::create_dir_all(&device).unwrap();
            std::fs::write(device.join("mem_info_vram_total"), total).unwrap();
            std::fs::write(device.join("mem_info_vram_used"), "1000\n").unwrap();
        }
        std::fs::create_dir_all(dir.path().join("card1-DP-1")).unwrap();
        let gpu = Gpu::find_in(dir.path()).unwrap();
        assert_eq!(gpu.usage(), Some(VramUsage { used: 1000, total: 17_163_091_968 }));
        assert!(Gpu::find_in(&dir.path().join("none")).is_none());
    }

    #[test]
    fn small_changes_are_ignored() {
        let usage = |used| VramUsage { used, total: 1 << 34 };
        assert!(!is_meaningful(usage(1 << 30), usage((1 << 30) + (1 << 20))));
        assert!(is_meaningful(usage(1 << 30), usage(1 << 31)));
    }
}
