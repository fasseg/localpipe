//! Moves finished files from the output folders of the engine and the tools into the library.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use lp_core::JobId;
use serde_json::Value;

use crate::files;
use crate::workflow::is_plain_path;

/// Files that `node` saved, as listed in the engine's history. Fails if one of them lies outside
/// `output_folder`.
pub fn saved_files(outputs: &Value, node: &str, output_folder: &Path) -> io::Result<Vec<PathBuf>> {
    let root = output_folder.canonicalize()?;
    outputs[node]
        .as_object()
        .into_iter()
        .flat_map(|lists| lists.values())
        .filter_map(Value::as_array)
        .flatten()
        .filter(|entry| entry["type"] == "output")
        .filter_map(|entry| Some((entry["subfolder"].as_str()?, entry["filename"].as_str()?)))
        .map(|(subfolder, name)| file_inside(&root, &Path::new(subfolder).join(name)))
        .collect()
}

/// Finds an existing file below `folder`. Fails if `relative` leads out of it.
pub fn file_inside(folder: &Path, relative: &Path) -> io::Result<PathBuf> {
    let unsafe_path = || io::Error::other(format!("unexpected file {relative:?}"));
    if !is_plain_path(relative) {
        return Err(unsafe_path());
    }
    let path = folder.join(relative).canonicalize()?;
    let is_inside = path.starts_with(folder.canonicalize()?) && path.is_file();
    if is_inside { Ok(path) } else { Err(unsafe_path()) }
}

/// Copies `source` to `<yyyy-mm>/<job>-<name>.<extension>` in the library. Returns the path
/// relative to the library. An existing file is never replaced; the new one gets a number.
pub fn add_to_library(
    library: &Path,
    job: JobId,
    name: &str,
    source: &Path,
) -> io::Result<PathBuf> {
    let month = PathBuf::from(this_month());
    let folder = library.join(&month);
    std::fs::create_dir_all(&folder)?;
    let extension = source.extension().unwrap_or_default().to_string_lossy();
    let free_name = (1..)
        .map(|n| match n {
            1 => format!("{job}-{name}.{extension}"),
            n => format!("{job}-{name}-{n}.{extension}"),
        })
        .find(|file| !folder.join(file).exists())
        .expect("one of endlessly many names is free");
    let temporary = folder.join(format!(".{free_name}.part"));
    let copied = std::fs::copy(source, &temporary)
        .and_then(|_| std::fs::rename(&temporary, folder.join(&free_name)));
    if copied.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    copied.map(|()| month.join(free_name))
}

/// Copies several files of one job into the library, each under its name: all of them or none.
pub fn add_all_to_library<'a>(
    library: &Path,
    job: JobId,
    files: impl IntoIterator<Item = (&'a str, PathBuf)>,
) -> io::Result<Vec<PathBuf>> {
    let mut added = vec![];
    for (name, source) in files {
        match add_to_library(library, job, name, &source) {
            Ok(path) => added.push(path),
            Err(e) => {
                discard(library, &added);
                return Err(e);
            }
        }
    }
    Ok(added)
}

/// Removes library files of a job whose result is not wanted.
pub fn discard(library: &Path, outputs: &[PathBuf]) {
    for output in outputs {
        let _ = std::fs::remove_file(library.join(output));
    }
}

/// Deletes a file of the library. One that is missing or lies outside is left alone.
pub fn delete(library: &Path, output: &Path) -> io::Result<()> {
    let path = library.join(output);
    let folder = path.parent().and_then(|folder| folder.canonicalize().ok());
    let is_inside = is_plain_path(output)
        && folder.is_some_and(|f| library.canonicalize().is_ok_and(|root| f.starts_with(root)));
    if is_inside { files::remove(&path) } else { Ok(()) }
}

/// Local year and month, for example "2026-12".
fn this_month() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let now = now as libc::time_t;
    // SAFETY: both pointers are valid for the call, and all-zero is a valid `tm`.
    let date = unsafe {
        let mut date: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut date);
        date
    };
    format!("{:04}-{:02}", date.tm_year + 1900, date.tm_mon + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn existing_library_files_are_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("image_00001_.png");
        std::fs::write(&source, "new").unwrap();
        let library = dir.path().join("library");
        let first = add_to_library(&library, 7, "image", &source).unwrap();
        std::fs::write(library.join(&first), "old").unwrap();
        let second = add_to_library(&library, 7, "image", &source).unwrap();
        assert_eq!(first.file_name().unwrap(), "7-image.png");
        assert_eq!(second.file_name().unwrap(), "7-image-2.png");
        assert_eq!(std::fs::read_to_string(library.join(first)).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(library.join(&second)).unwrap(), "new");
        let folder = library.join(second.parent().unwrap());
        assert_eq!(std::fs::read_dir(folder).unwrap().count(), 2, "no temporary files are left");
    }

    #[test]
    fn several_files_are_saved_all_or_none() {
        let dir = tempfile::tempdir().unwrap();
        let (source, library) = (dir.path().join("map.png"), dir.path().join("library"));
        std::fs::write(&source, "map").unwrap();
        let gone = dir.path().join("gone.png");
        let files = [("base_color", source.clone()), ("normal", gone)];
        assert!(add_all_to_library(&library, 3, files).is_err());
        let month = std::fs::read_dir(&library).unwrap().next().unwrap().unwrap().path();
        assert_eq!(std::fs::read_dir(month).unwrap().count(), 0);

        let files = [("normal", source.clone()), ("base_color", source)];
        let added = add_all_to_library(&library, 3, files).unwrap();
        let names: Vec<_> = added.iter().map(|path| path.file_name().unwrap()).collect();
        assert_eq!(names, ["3-normal.png", "3-base_color.png"]);
    }

    #[test]
    fn only_library_files_are_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let (library, outside) = (dir.path().join("library"), dir.path().join("outside"));
        for folder in [&library.join("2026-12"), &outside] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join("a.png"), "").unwrap();
        }
        std::os::unix::fs::symlink(&outside, library.join("link")).unwrap();
        let absolute = outside.join("a.png");
        for output in ["../outside/a.png", "link/a.png", "gone/a.png", ""] {
            delete(&library, Path::new(output)).unwrap();
        }
        delete(&library, &absolute).unwrap();
        assert!(absolute.exists() && library.join("2026-12/a.png").exists());
        delete(&library, Path::new("2026-12/a.png")).unwrap();
        delete(&library, Path::new("2026-12/a.png")).unwrap();
        assert!(!library.join("2026-12/a.png").exists());
    }

    #[test]
    fn only_files_inside_the_output_folder_are_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("output");
        std::fs::create_dir_all(output.join("job-1")).unwrap();
        std::fs::write(output.join("job-1/a.png"), "").unwrap();
        std::fs::write(dir.path().join("secret"), "").unwrap();
        std::os::unix::fs::symlink(dir.path().join("secret"), output.join("link")).unwrap();
        let files = |subfolder: &str, name: &str, kind: &str| {
            let entry = json!({"subfolder": subfolder, "filename": name, "type": kind});
            saved_files(&json!({"save": {"images": [entry], "animated": [false]}}), "save", &output)
        };
        assert_eq!(files("job-1", "a.png", "output").unwrap().len(), 1);
        assert!(files("", "a.png", "temp").unwrap().is_empty());
        for (subfolder, name) in [("..", "secret"), ("", "/etc/passwd"), ("", "link")] {
            assert!(files(subfolder, name, "output").is_err(), "{subfolder} {name}");
        }
    }
}
