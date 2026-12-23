//! Keeps a second program away from the same library.

use std::fs::File;
use std::path::Path;

use lp_core::ProjectPaths;

/// Ends with the process at the latest.
#[derive(Debug)]
pub struct Lock(File);

impl Lock {
    /// The right to use the library. None if another program has it.
    pub fn library(paths: &ProjectPaths) -> Result<Option<Self>, String> {
        Self::take(&paths.lock_file())
    }

    /// The right to be the next one that takes the library. Everybody takes it first, so nobody can
    /// be faster than an app that waits for an MCP server to close the library.
    pub fn turn(paths: &ProjectPaths) -> Result<Option<Self>, String> {
        Self::take(&paths.turn_file())
    }

    fn take(path: &Path) -> Result<Option<Self>, String> {
        let file = std::fs::create_dir_all(path.parent().unwrap_or(path))
            .and_then(|()| File::create(path))
            .map_err(|e| format!("The project folder is not writable: {e}"))?;
        Ok(file.try_lock().is_ok().then_some(Self(file)))
    }
}

impl Drop for Lock {
    /// Closing the file is not enough: a program that is being started at this moment has a copy.
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_library_is_free_as_soon_as_the_app_lets_go() {
        let folder = tempfile::tempdir().unwrap();
        let paths = ProjectPaths::new(folder.path());
        let lock = Lock::library(&paths).unwrap().unwrap();
        let copy = lock.0.try_clone().unwrap();
        assert!(Lock::library(&paths).unwrap().is_none());
        assert!(Lock::turn(&paths).unwrap().is_some(), "they do not depend on each other");
        drop(lock);
        assert!(Lock::library(&paths).unwrap().is_some());
        drop(copy);
    }
}
