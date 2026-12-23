//! A bounded cache of decoded images. Decoding itself happens in `effects`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use iced::advanced::image::{Allocation, Handle};

use super::materials::item::Surface;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Quality {
    Thumbnail,
    Full,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Key {
    File(PathBuf, Quality),
    /// A preview from a search result, by its address.
    Web(String),
    /// A picture of a 3D model, which is rendered if `file` does not exist yet.
    Cover {
        model: PathBuf,
        file: PathBuf,
    },
    /// The same for a material, on a ball.
    Ball {
        surface: Surface,
        file: PathBuf,
    },
    /// A texture several times next to and below each other, or only next to each other.
    Repeated {
        file: PathBuf,
        sideways: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Thumbnail,
    Full,
    Web,
    Cover,
}

const GROUPS: [Group; 4] = [Group::Thumbnail, Group::Full, Group::Web, Group::Cover];

impl Group {
    fn capacity(self) -> usize {
        match self {
            Self::Thumbnail | Self::Web | Self::Cover => 160,
            // A one megapixel image takes 4 MB of RAM and as much VRAM.
            Self::Full => 6,
        }
    }

    /// More would only keep the ones that the user is looking at waiting.
    fn at_once(self) -> usize {
        match self {
            Self::Thumbnail => 6,
            Self::Full => 4,
            Self::Web => 6,
            // Rendering one needs a lot of memory for a moment.
            Self::Cover => 1,
        }
    }
}

impl Key {
    fn group(&self) -> Group {
        match self {
            Self::File(_, Quality::Thumbnail) => Group::Thumbnail,
            Self::File(_, Quality::Full) => Group::Full,
            Self::Web(_) => Group::Web,
            Self::Cover { .. } | Self::Ball { .. } => Group::Cover,
            Self::Repeated { .. } => Group::Full,
        }
    }
}

/// Decoded pixels that are already uploaded, so drawing them does not flicker.
#[derive(Debug, Clone)]
pub struct Picture {
    pub handle: Handle,
    /// Keeps the upload alive for as long as the picture is in use.
    pub _allocation: Option<Allocation>,
}

impl Picture {
    /// `None` for pictures that are not decoded yet, which only tests have.
    pub fn size(&self) -> Option<(u32, u32)> {
        match self.handle {
            Handle::Rgba { width, height, .. } => Some((width, height)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Slot {
    Loading,
    Ready(Picture),
    Failed,
}

#[derive(Default)]
pub struct Images {
    slots: HashMap<Key, (u64, Slot)>,
    clock: u64,
}

impl Images {
    /// Marks everything the current view needs, evicts the least recently used rest, and returns
    /// what has to be loaded now. What is left out because too much is loading already comes
    /// with a later call, unless the view has moved on by then.
    pub fn need(&mut self, keys: impl IntoIterator<Item = Key>) -> Vec<Key> {
        self.clock += 1;
        let mut missing = Vec::new();
        for key in keys {
            match self.slots.get_mut(&key) {
                Some((used, _)) => *used = self.clock,
                None => missing.push(key),
            }
        }
        if !missing.is_empty() {
            let mut started = HashSet::new();
            let mut room = GROUPS.map(|group| group.at_once().saturating_sub(self.loading(group)));
            missing.retain(|key| {
                let room = &mut room[GROUPS.iter().position(|g| *g == key.group()).unwrap_or(0)];
                let start = *room > 0 && started.insert(key.clone());
                *room -= usize::from(start);
                start
            });
            for key in &missing {
                self.slots.insert(key.clone(), (self.clock, Slot::Loading));
            }
        }
        for group in GROUPS {
            self.evict(group);
        }
        missing
    }

    fn loading(&self, group: Group) -> usize {
        let loading = |(key, (_, slot)): &(&Key, &(u64, Slot))| {
            matches!(slot, Slot::Loading) && key.group() == group
        };
        self.slots.iter().filter(loading).count()
    }

    fn evict(&mut self, group: Group) {
        // A slot that is still loading has to stay, or its place would be given away twice.
        let evictable =
            |key: &Key, slot: &Slot| key.group() == group && !matches!(slot, Slot::Loading);
        let mut ages: Vec<u64> = self
            .slots
            .iter()
            .filter(|(key, (_, slot))| evictable(key, slot))
            .map(|(_, (used, _))| *used)
            .collect();
        let excess = ages.len().saturating_sub(group.capacity());
        if excess == 0 {
            return;
        }
        ages.sort_unstable();
        // Images of the current view stay even if they alone exceed the capacity.
        let oldest_kept = ages[excess];
        self.slots.retain(|key, (used, slot)| !evictable(key, slot) || *used >= oldest_kept);
    }

    /// Ignores images that were forgotten while they were loading.
    pub fn loaded(&mut self, key: &Key, picture: Option<Picture>) {
        if let Some((_, slot)) = self.slots.get_mut(key) {
            *slot = picture.map_or(Slot::Failed, Slot::Ready);
        }
    }

    pub fn get(&self, key: &Key) -> Option<&Slot> {
        self.slots.get(key).map(|(_, slot)| slot)
    }

    pub fn ready(&self, path: &Path, quality: Quality) -> Option<&Picture> {
        self.picture(&Key::File(path.to_owned(), quality))
    }

    /// The sharpest version that is loaded.
    pub fn best(&self, path: &Path) -> Option<&Picture> {
        self.ready(path, Quality::Full).or_else(|| self.ready(path, Quality::Thumbnail))
    }

    pub fn picture(&self, key: &Key) -> Option<&Picture> {
        match self.get(key) {
            Some(Slot::Ready(picture)) => Some(picture),
            _ => None,
        }
    }

    pub fn failed(&self, path: &Path) -> bool {
        matches!(self.get(&Key::File(path.to_owned(), Quality::Full)), Some(Slot::Failed))
    }

    pub fn forget(&mut self, paths: &HashSet<PathBuf>) {
        let is_gone = |key: &Key| match key {
            Key::File(path, _)
            | Key::Cover { model: path, .. }
            | Key::Ball { surface: Surface { base_color: path, .. }, .. }
            | Key::Repeated { file: path, .. } => paths.contains(path),
            Key::Web(_) => false,
        };
        self.slots.retain(|key, _| !is_gone(key));
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.slots.len()
    }
}
