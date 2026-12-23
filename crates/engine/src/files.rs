//! Hashing, copying and naming of model files.

use std::ffi::CString;
use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use sha2::{Digest, Sha256};
use tokio::sync::watch;

pub const EXTENSION: &str = ".safetensors";

/// Hashes a file completely. None if it was stopped.
pub fn sha256(path: &Path, stopped: &watch::Receiver<bool>) -> io::Result<Option<String>> {
    let mut file = File::open(path)?;
    let hash = pump(&mut file, &mut io::sink(), stopped)?;
    // A power loss must not leave a file that looks complete but is not.
    file.sync_all()?;
    Ok(hash)
}

/// Copies a file and returns its hash, or None if it was stopped.
pub fn copy(
    source: &Path,
    target: &Path,
    stopped: &watch::Receiver<bool>,
) -> io::Result<Option<String>> {
    let mut output = File::create(target)?;
    let hash = pump(&mut File::open(source)?, &mut output, stopped)?;
    output.sync_all()?;
    Ok(hash)
}

fn pump(
    input: &mut impl Read,
    output: &mut impl Write,
    stopped: &watch::Receiver<bool>,
) -> io::Result<Option<String>> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        if *stopped.borrow() {
            return Ok(None);
        }
        match input.read(&mut buffer)? {
            0 => return Ok(Some(hex(&hasher.finalize()))),
            count => {
                hasher.update(&buffer[..count]);
                output.write_all(&buffer[..count])?;
            }
        }
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Deletes a file. A missing one is fine.
pub fn remove(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Writes a small file. Nobody ever sees it half written.
pub fn write(path: &Path, content: &[u8]) -> io::Result<()> {
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".part");
    std::fs::write(&temporary, content)?;
    std::fs::rename(temporary, path)
}

pub fn length(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

pub fn free_bytes(folder: &Path) -> Option<u64> {
    let path = CString::new(folder.as_os_str().as_bytes()).ok()?;
    // SAFETY: the path is a valid C string and all-zero is a valid `statvfs`.
    unsafe {
        let mut stats: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(path.as_ptr(), &mut stats) == 0).then(|| stats.f_bavail * stats.f_frsize)
    }
}

/// Moves `source` into `folder` under a sensible version of `name`, which may come from the
/// internet. Never replaces a file and never uses a name that `is_reserved`; it adds a number
/// instead. Returns the new file name.
pub fn place(
    source: &Path,
    folder: &Path,
    name: &str,
    is_reserved: impl Fn(&str) -> bool,
) -> io::Result<String> {
    let stem = safe_stem(name);
    for number in 1.. {
        let name = match number {
            1 => format!("{stem}{EXTENSION}"),
            n => format!("{stem}-{n}{EXTENSION}"),
        };
        if is_reserved(&name) {
            continue;
        }
        match rename_new(source, &folder.join(&name)) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            result => return result.map(|()| name),
        }
    }
    unreachable!("one of endlessly many names is free")
}

/// The name without folders, extension and unusual characters.
fn safe_stem(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let cut = name.len().saturating_sub(EXTENSION.len());
    let stem = match name.get(cut..) {
        Some(end) if end.eq_ignore_ascii_case(EXTENSION) => &name[..cut],
        _ => name,
    };
    let usual = |c: char| if c.is_alphanumeric() || " ._-+()[]".contains(c) { c } else { '_' };
    let stem: String = stem.chars().map(usual).take(80).collect();
    let stem = stem.trim_matches([' ', '.', '-']);
    if stem.is_empty() { "model".into() } else { stem.into() }
}

/// Fails with `AlreadyExists` instead of replacing a file.
fn rename_new(source: &Path, target: &Path) -> io::Result<()> {
    let path = |path: &Path| CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other);
    let (from, to) = (path(source)?, path(target)?);
    // SAFETY: both paths are valid C strings.
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    // Some file systems do not know the flag.
    if matches!(error.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS)) {
        if target.symlink_metadata().is_ok() {
            return Err(ErrorKind::AlreadyExists.into());
        }
        return std::fs::rename(source, target);
    }
    Err(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_outside_become_plain_file_names() {
        for (name, expected) in [
            ("Style v1.0.safetensors", "Style v1.0"),
            ("[Z]Größe_1.SafeTensors", "[Z]Größe_1"),
            ("../../../etc/passwd", "passwd"),
            ("..\\..\\evil.safetensors", "evil"),
            ("/abs/x.safetensors", "x"),
            ("..", "model"),
            (".safetensors", "model"),
            ("", "model"),
            ("a\0b\n<c>|d.safetensors", "a_b__c__d"),
            (".hidden.exe", "hidden.exe"),
        ] {
            assert_eq!(safe_stem(name), expected, "{name:?}");
        }
        assert!(safe_stem(&"ä".repeat(500)).len() < 200);
    }

    #[test]
    fn placing_a_file_never_replaces_another_one() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a.safetensors"), "old").unwrap();
        let source = folder.path().join("new.part");
        std::fs::write(&source, "new").unwrap();
        let reserved = |name: &str| name == "a-2.safetensors";
        let name = place(&source, folder.path(), "../a.safetensors", reserved).unwrap();
        assert_eq!(name, "a-3.safetensors");
        assert!(!source.exists());
        let read = |name: &str| std::fs::read_to_string(folder.path().join(name)).unwrap();
        assert_eq!((read("a.safetensors"), read(&name)), ("old".into(), "new".into()));
    }

    #[test]
    fn copying_returns_the_hash_and_can_be_stopped() {
        let folder = tempfile::tempdir().unwrap();
        let (source, target) = (folder.path().join("a"), folder.path().join("b"));
        std::fs::write(&source, "abc").unwrap();
        let (stop, stopped) = watch::channel(false);
        let hash = copy(&source, &target, &stopped).unwrap();
        assert!(hash.as_ref().unwrap().starts_with("ba7816bf"));
        assert_eq!(sha256(&target, &stopped).unwrap(), hash);
        stop.send_replace(true);
        assert_eq!(sha256(&target, &stopped).unwrap(), None);
    }

    #[test]
    fn free_space_can_be_read() {
        assert!(free_bytes(Path::new("/")).unwrap() > 0);
        assert_eq!(free_bytes(Path::new("/does/not/exist")), None);
    }
}
