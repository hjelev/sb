//! Moving files to the trash: the freedesktop.org one on Linux, so that any
//! file manager can restore them, and the Finder's on macOS.
//!
//! Files are only ever renamed, never copied: a filesystem without a usable
//! trash gives an error instead.

use std::ffi::OsString;
use std::fs;
use std::io;

use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

use super::fsops::rename_noreplace;

/// A trash folder. Those outside the home folder belong to a filesystem.
struct Trash {
    dir: PathBuf,
    /// Top folder of the filesystem, which recorded paths are relative to.
    top_dir: Option<PathBuf>,
}

/// Move `path` to the trash; a symlink is moved itself, not its target.
pub fn move_to_trash(path: &Path) -> io::Result<()> {
    let home = home_trash().ok_or_else(|| io::Error::other("no home folder for the trash"))?;
    move_to_trash_of(path, &home)
}

#[cfg(not(target_os = "macos"))]
fn home_trash() -> Option<PathBuf> {
    let absolute = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    absolute("XDG_DATA_HOME")
        .or_else(|| Some(absolute("HOME")?.join(".local/share")))
        .map(|data| data.join("Trash"))
}

#[cfg(target_os = "macos")]
fn home_trash() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".Trash"))
}

/// The folder with the files in the home folder's trash, which may not exist.
pub fn home_trash_files() -> Option<PathBuf> {
    let trash = home_trash()?;
    Some(if cfg!(target_os = "macos") {
        trash
    } else {
        trash.join("files")
    })
}

/// Fail as [`move_to_trash`] would if there is no trash for `path`, before
/// anything is done that depends on it.
pub fn check_trash_for(path: &Path) -> io::Result<()> {
    let home = home_trash().ok_or_else(|| io::Error::other("no home folder for the trash"))?;
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    let parent = fs::canonicalize(path.parent().ok_or_else(invalid)?)?;
    find_trash(&parent, fs::symlink_metadata(path)?.dev(), &home).map(drop)
}

fn move_to_trash_of(path: &Path, home_trash: &Path) -> io::Result<()> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    let name = path.file_name().ok_or_else(invalid)?;
    let parent = fs::canonicalize(path.parent().ok_or_else(invalid)?)?;
    let path = parent.join(name);
    let dev = fs::symlink_metadata(&path)?.dev();
    let trash = find_trash(&parent, dev, home_trash)?;
    if path.starts_with(&trash.dir) {
        return Err(io::Error::other("already in the trash"));
    }
    if trash.dir.starts_with(&path) {
        return Err(io::Error::other("contains the trash"));
    }
    put(&path, &trash).map_err(|e| {
        if e.kind() == io::ErrorKind::CrossesDevices {
            no_trash_here()
        } else {
            e
        }
    })
}

fn no_trash_here() -> io::Error {
    io::Error::other("no trash on this filesystem, only deleting works")
}

/// The trash for files on filesystem `dev` below `parent`, created if needed.
fn find_trash(parent: &Path, dev: u64, home_trash: &Path) -> io::Result<Trash> {
    create_private_dir(home_trash)?;
    if fs::metadata(home_trash)?.dev() == dev {
        return Ok(Trash {
            dir: fs::canonicalize(home_trash)?,
            top_dir: None,
        });
    }
    let on_dev = |p: &&Path| fs::metadata(p).is_ok_and(|m| m.dev() == dev);
    // Nothing: `path` itself is a mount point.
    let top = parent
        .ancestors()
        .take_while(on_dev)
        .last()
        .ok_or_else(no_trash_here)?;
    // A btrfs subvolume inside a mounted one looks like a filesystem of its
    // own. File managers only know the trash of mounted ones, and what is
    // moved to another place there would never be found or emptied.
    if super::mounts::is_mount_point(top) == Some(false) {
        return Err(no_trash_here());
    }
    let dir = filesystem_trash(top).map_err(|_| no_trash_here())?;
    Ok(Trash {
        dir,
        top_dir: Some(top.to_path_buf()),
    })
}

/// The user's trash in the top folder of a filesystem. Others may be able to
/// write there, so nothing that isn't ours is trusted.
fn filesystem_trash(top: &Path) -> io::Result<PathBuf> {
    let uid = unsafe { libc::getuid() };
    let shared = top.join(if cfg!(target_os = "macos") {
        ".Trashes"
    } else {
        ".Trash"
    });
    let has_shared =
        fs::symlink_metadata(&shared).is_ok_and(|m| m.is_dir() && m.mode() & 0o1000 != 0);
    if has_shared {
        let dir = shared.join(uid.to_string());
        if ensure_own_dir(&dir, uid).is_ok() {
            return Ok(dir);
        }
    }
    if cfg!(target_os = "macos") {
        return Err(no_trash_here());
    }
    let dir = top.join(format!(".Trash-{uid}"));
    ensure_own_dir(&dir, uid)?;
    Ok(dir)
}

fn ensure_own_dir(dir: &Path, uid: u32) -> io::Result<()> {
    if fs::symlink_metadata(dir).is_err() {
        create_private_dir(dir)?;
    }
    let meta = fs::symlink_metadata(dir)?;
    if meta.is_dir() && meta.uid() == uid {
        Ok(())
    } else {
        Err(io::ErrorKind::PermissionDenied.into())
    }
}

fn create_private_dir(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

/// Name number `n` (from 1) to try for an item called `name`.
fn candidate_name(name: &std::ffi::OsStr, n: usize) -> OsString {
    /// Leaves room for the number and ".trashinfo" within the usual 255 bytes.
    const MAX_LEN: usize = 200;
    let mut out = if name.len() > MAX_LEN {
        let text = name.to_string_lossy();
        let end = (0..=MAX_LEN).rev().find(|&i| text.is_char_boundary(i));
        OsString::from(&text[..end.unwrap_or(0)])
    } else {
        name.to_os_string()
    };
    if n > 1 {
        out.push(format!(".{n}"));
    }
    out
}

#[cfg(target_os = "macos")]
fn put(path: &Path, trash: &Trash) -> io::Result<()> {
    let _ = &trash.top_dir;
    let name = path.file_name().unwrap_or_default();
    for n in 1.. {
        match rename_noreplace(path, &trash.dir.join(candidate_name(name, n))) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            result => return result,
        }
    }
    unreachable!()
}

#[cfg(not(target_os = "macos"))]
fn put(path: &Path, trash: &Trash) -> io::Result<()> {
    use std::io::Write;

    let (files, info) = (trash.dir.join("files"), trash.dir.join("info"));
    create_private_dir(&files)?;
    create_private_dir(&info)?;
    let recorded = match &trash.top_dir {
        Some(top) => path.strip_prefix(top).unwrap_or(path),
        None => path,
    };
    let content = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode(recorded),
        chrono::Local::now().format("%Y-%m-%dT%H:%M:%S")
    );
    let name = path.file_name().unwrap_or_default();
    for n in 1.. {
        let name = candidate_name(name, n);
        let mut info_name = name.clone();
        info_name.push(".trashinfo");
        // The info file comes first, and reserves the name.
        let info_path = info.join(info_name);
        let mut file = match fs::File::create_new(&info_path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let result = file
            .write_all(content.as_bytes())
            .and_then(|()| rename_noreplace(path, &files.join(name)));
        let Err(e) = result else {
            return Ok(());
        };
        let _ = fs::remove_file(&info_path);
        // Else a leftover without info file has that name.
        if e.kind() != io::ErrorKind::AlreadyExists {
            return Err(e);
        }
    }
    unreachable!()
}

#[cfg(not(target_os = "macos"))]
fn percent_encode(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;

    let mut out = String::new();
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trashes_files_folders_and_links_without_replacing() {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let trash = root.join("data/Trash");
        let put = |name: &str| move_to_trash_of(&root.join(name), &trash);
        let file = root.join("a b");
        for text in ["one", "two"] {
            fs::write(&file, text).unwrap();
            put("a b").unwrap();
            assert!(!file.exists());
        }
        fs::create_dir(root.join("dir")).unwrap();
        fs::write(root.join("dir/f"), "x").unwrap();
        std::os::unix::fs::symlink("dir", root.join("link")).unwrap();
        put("link").unwrap();
        assert!(root.join("dir/f").exists());
        put("dir").unwrap();
        fs::write(root.join("x".repeat(250)), "").unwrap();
        put(&"x".repeat(250)).unwrap();

        let files = if cfg!(target_os = "macos") {
            trash.clone()
        } else {
            trash.join("files")
        };
        assert_eq!(fs::read_to_string(files.join("a b")).unwrap(), "one");
        assert_eq!(fs::read_to_string(files.join("a b.2")).unwrap(), "two");
        assert!(files.join("dir/f").exists());
        assert!(
            fs::symlink_metadata(files.join("link"))
                .unwrap()
                .is_symlink()
        );

        #[cfg(not(target_os = "macos"))]
        {
            let info = fs::read_to_string(trash.join("info/a b.2.trashinfo")).unwrap();
            let expected = format!("Path={}\n", percent_encode(&file));
            assert!(expected.ends_with("/a%20b\n"));
            assert!(info.starts_with("[Trash Info]\n") && info.contains(&expected));
        }
    }

    #[test]
    fn refuses_the_trash_itself_and_what_is_in_it() {
        let tmp = tempfile::tempdir().unwrap();
        let trash = tmp.path().join("data/Trash");
        fs::create_dir_all(&trash).unwrap();
        fs::write(trash.join("f"), "").unwrap();
        for path in [tmp.path().join("data"), trash.clone(), trash.join("f")] {
            assert!(move_to_trash_of(&path, &trash).is_err());
            assert!(path.exists());
        }
        let missing = move_to_trash_of(&tmp.path().join("missing"), &trash);
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::NotFound);
    }
}
