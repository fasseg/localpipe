//! The last few loaded 3D models and materials. Loading itself happens in `effects`.

use std::path::PathBuf;

use lp_viewport::Model;

/// A model with large textures takes a few hundred megabytes.
const KEPT: usize = 4;
const AT_ONCE: usize = 2;

#[derive(Debug, Clone)]
pub enum Slot {
    Loading,
    Ready(Model),
    /// A sentence for the user.
    Failed(String),
}

/// By what they are loaded from. The most recently used ones come last.
pub struct Models<K = PathBuf>(Vec<(K, Slot)>);

impl<K> Default for Models<K> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<K: Clone + PartialEq> Models<K> {
    /// `wanted` starts with the model on the stage; the others are likely to be next. Returns what
    /// has to be loaded now.
    pub fn need(&mut self, wanted: &[K]) -> Option<K> {
        for path in wanted.iter().rev() {
            if let Some(at) = self.0.iter().position(|(known, _)| known == path) {
                let slot = self.0.remove(at);
                self.0.push(slot);
            }
        }
        let loading = self.0.iter().filter(|(_, slot)| matches!(slot, Slot::Loading)).count();
        let missing = wanted.iter().position(|path| self.get(path).is_none())?;
        // What the user is waiting for does not queue behind a guess.
        if loading >= if missing == 0 { AT_ONCE } else { 1 } {
            return None;
        }
        self.0.push((wanted[missing].clone(), Slot::Loading));
        while self.0.len() > KEPT {
            let old = self
                .0
                .iter()
                .position(|(path, slot)| !matches!(slot, Slot::Loading) && !wanted.contains(path));
            let Some(old) = old else { break };
            self.0.remove(old);
        }
        Some(wanted[missing].clone())
    }

    /// Ignores models that were forgotten while they were loading.
    pub fn loaded(&mut self, path: &K, result: Result<Model, String>) {
        if let Some((_, slot)) = self.0.iter_mut().find(|(known, _)| known == path) {
            *slot = result.map_or_else(Slot::Failed, Slot::Ready);
        }
    }

    pub fn get(&self, path: &K) -> Option<&Slot> {
        self.0.iter().find(|(known, _)| known == path).map(|(_, slot)| slot)
    }

    pub fn ready(&self, path: &K) -> Option<&Model> {
        match self.get(path) {
            Some(Slot::Ready(model)) => Some(model),
            _ => None,
        }
    }

    pub fn forget(&mut self, path: &K) {
        self.0.retain(|(known, _)| known != path);
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.0.len()
    }
}
