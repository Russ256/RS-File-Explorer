//! Restoring items from the Windows Recycle Bin, for Undo Delete.
//!
//! When Windows recycles `C:\Docs\a.txt`, it moves it into
//! `C:\$Recycle.Bin\<user SID>\` as `$Rxxxxxx.txt` and writes a matching `$Ixxxxxx.txt`
//! holding the original path and when it was deleted. Restoring, as Explorer's own Restore
//! does, moves the `$R` item back to its original path and removes the `$I` file.
//! Kept free of UI code so it can be unit tested on any OS.

#![cfg_attr(not(windows), allow(dead_code))]

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// One item in the Recycle Bin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecycledItem {
    /// The `$I…` file describing the item.
    pub info_file: PathBuf,
    /// The `$R…` file or folder holding the item itself.
    pub data: PathBuf,
    /// Where the item was before it was deleted.
    pub original: PathBuf,
    /// When it was deleted, as a FILETIME (100 ns ticks since 1601).
    pub deleted: u64,
}

/// Reads a `$I` file: returns the original path and the deletion time.
/// Handles both layouts: version 1 (Windows Vista to 8.1, a fixed 260-character path) and
/// version 2 (Windows 10 and 11, a length-prefixed path).
pub fn parse_info(bytes: &[u8]) -> Option<(PathBuf, u64)> {
    let u64_at = |at: usize| Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?));
    let version = u64_at(0)?;
    let deleted = u64_at(16)?;
    let (start, chars) = match version {
        1 => (24, 260),
        2 => {
            let len = u32::from_le_bytes(bytes.get(24..28)?.try_into().ok()?) as usize;
            (28, len)
        }
        _ => return None,
    };
    let raw = bytes.get(start..start + chars * 2)?;
    let units: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    let path = String::from_utf16(&units[..end]).ok()?;
    (!path.is_empty()).then(|| (PathBuf::from(path), deleted))
}

/// Builds a `$I` file's contents (version 2). Used by the tests.
#[cfg(test)]
pub fn make_info(original: &str, size: u64, deleted: u64) -> Vec<u8> {
    let path: Vec<u16> = original.encode_utf16().chain(std::iter::once(0)).collect();
    let mut out = Vec::new();
    out.extend(2u64.to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(deleted.to_le_bytes());
    out.extend((path.len() as u32).to_le_bytes());
    for unit in path {
        out.extend(unit.to_le_bytes());
    }
    out
}

/// The Recycle Bin folder on the drive that holds `path`, e.g. `C:\$Recycle.Bin`.
#[cfg(windows)]
pub fn bin_for(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    match path.components().next()? {
        Component::Prefix(prefix) => Some(PathBuf::from(format!(
            "{}\\$Recycle.Bin",
            prefix.as_os_str().to_string_lossy()
        ))),
        _ => None,
    }
}

/// Whether two paths are the same, apart from case and, on a network, a backslash at the end: Rust
/// has one after the shared folder that holds a file, but not in the path of the folder alone.
pub fn same_path(a: &Path, b: &Path) -> bool {
    // This is asked very often, such as for each item that is drawn and each that was cut. Most
    // paths differ near their ends, in plain letters, which is quick to see.
    let on_network = |path: &Path| path.as_os_str().as_encoded_bytes().starts_with(b"\\\\");
    let ends = |path| {
        let bytes = Path::as_os_str(path).as_encoded_bytes();
        let end = if on_network(path) { b"\\" } else { &b""[..] };
        bytes.strip_suffix(end).unwrap_or(bytes).iter().rev()
    };
    let plain = |(x, y): &(&u8, &u8)| x.is_ascii() && y.is_ascii();
    let mut both = ends(a).zip(ends(b)).take_while(plain);
    if both.any(|(x, y)| !x.eq_ignore_ascii_case(y)) {
        return false;
    }
    let whole = |path: &Path| {
        let text = path.to_string_lossy();
        let end = if on_network(path) { "\\" } else { "" };
        text.strip_suffix(end).unwrap_or(&text).to_lowercase()
    };
    whole(a) == whole(b)
}

/// Finds, for each path in `wanted`, the most recent item in the Recycle Bin at `bin` that
/// came from that path and was deleted at or after `since` (a FILETIME). Looks in every
/// user folder under `bin` that can be read; other users' folders are skipped.
pub fn find(bin: &Path, wanted: &[PathBuf], since: u64) -> Vec<RecycledItem> {
    let mut best: Vec<Option<RecycledItem>> = vec![None; wanted.len()];
    let Ok(user_folders) = fs::read_dir(bin) else {
        return Vec::new();
    };
    for folder in user_folders.filter_map(Result::ok) {
        let Ok(items) = fs::read_dir(folder.path()) else {
            continue;
        };
        for item in items.filter_map(Result::ok) {
            let name = item.file_name().to_string_lossy().into_owned();
            let Some(suffix) = name.strip_prefix("$I") else {
                continue;
            };
            let Ok(bytes) = fs::read(item.path()) else {
                continue;
            };
            let Some((original, deleted)) = parse_info(&bytes) else {
                continue;
            };
            if deleted < since {
                continue;
            }
            let Some(slot) = wanted.iter().position(|w| same_path(w, &original)) else {
                continue;
            };
            if best[slot].as_ref().is_some_and(|b| b.deleted >= deleted) {
                continue;
            }
            let data = folder.path().join(format!("$R{suffix}"));
            if fs::symlink_metadata(&data).is_ok() {
                best[slot] = Some(RecycledItem {
                    info_file: item.path(),
                    data,
                    original,
                    deleted,
                });
            }
        }
    }
    best.into_iter().flatten().collect()
}

/// Puts an item back where it came from. Fails, leaving it in the Recycle Bin, if something
/// else is at that path now.
pub fn restore(item: &RecycledItem) -> io::Result<()> {
    if fs::symlink_metadata(&item.original).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} already exists", item.original.display()),
        ));
    }
    if let Some(parent) = item.original.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(&item.data, &item.original)?;
    // The item is back even if this fails; a stray $I file is ignored by Windows.
    let _ = fs::remove_file(&item.info_file);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_folder_is_the_same_with_a_backslash_after_it() {
        let same = |a: &str, b: &str| same_path(a.as_ref(), b.as_ref());
        assert!(same("\\\\NAS\\Films", "\\\\nas\\films\\"));
        assert!(same("\\\\NAS\\\u{c9}t\u{e9}\\", "\\\\nas\\\u{e9}t\u{e9}"));
        assert!(!same("\\\\NAS\\Films", "\\\\NAS\\Films\\Old"));
        assert!(!same("\\\\NAS", "\\\\NAS\\Films"));
    }

    #[test]
    fn paths_are_the_same_apart_from_case() {
        let same = |a: &str, b: &str| same_path(a.as_ref(), b.as_ref());
        assert!(same("C:\\Docs\\Año.TXT", "c:\\docs\\aÑo.txt"));
        assert!(same("", ""));
        assert!(!same("C:\\Docs\\a.txt", "D:\\Docs\\a.txt"));
        assert!(!same("C:\\Docs\\a.txt", "Docs\\a.txt"));
        assert!(!same("C:\\Docs", "C:\\Docs\\"));
        assert!(!same("C:\\\u{c9}", "C:\\\u{c9}\\"));
    }

    #[test]
    fn reads_both_info_layouts() {
        let v2 = make_info("C:\\Docs\\a.txt", 5, 1234);
        assert_eq!(
            parse_info(&v2),
            Some((PathBuf::from("C:\\Docs\\a.txt"), 1234))
        );

        let mut v1 = Vec::new();
        v1.extend(1u64.to_le_bytes());
        v1.extend(5u64.to_le_bytes());
        v1.extend(99u64.to_le_bytes());
        let mut path: Vec<u16> = "D:\\x".encode_utf16().collect();
        path.resize(260, 0);
        for unit in path {
            v1.extend(unit.to_le_bytes());
        }
        assert_eq!(parse_info(&v1), Some((PathBuf::from("D:\\x"), 99)));

        assert_eq!(parse_info(&[0u8; 10]), None);
        assert_eq!(parse_info(&make_info("", 0, 0)), None);
    }

    #[test]
    fn finds_the_newest_match_and_restores_it() {
        let root = std::env::temp_dir().join(format!("rsfe-bin-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let bin = root.join("bin");
        let user = bin.join("S-1-5-21-test");
        fs::create_dir_all(&user).unwrap();
        let home = root.join("home");
        fs::create_dir_all(&home).unwrap();
        let original = home.join("a.txt");
        let original_str = original.to_string_lossy().into_owned();

        // An older copy, a newer copy, and one deleted before the undo window.
        for (id, when, text) in [
            ("OLD", 200, "old"),
            ("NEW", 300, "new"),
            ("TOOOLD", 50, "x"),
        ] {
            fs::write(
                user.join(format!("$I{id}.txt")),
                make_info(&original_str, 3, when),
            )
            .unwrap();
            fs::write(user.join(format!("$R{id}.txt")), text).unwrap();
        }

        let found = find(&bin, std::slice::from_ref(&original), 100);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].deleted, 300);
        assert_eq!(found[0].data, user.join("$RNEW.txt"));

        restore(&found[0]).unwrap();
        assert_eq!(fs::read_to_string(&original).unwrap(), "new");
        assert!(!user.join("$INEW.txt").exists());

        // Restoring over an existing file is refused.
        let again = find(&bin, std::slice::from_ref(&original), 100);
        assert_eq!(again[0].deleted, 200);
        assert_eq!(
            restore(&again[0]).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(user.join("$ROLD.txt").exists());

        fs::remove_dir_all(&root).unwrap();
    }
}
