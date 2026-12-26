//! Filesystem operations that refuse to destroy existing data.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Rename `src` to `dst`, failing with `AlreadyExists` instead of silently
/// replacing `dst` the way [`fs::rename`] does.
///
/// Renaming an entry to itself, or changing only the case of its name on a
/// case-insensitive filesystem, is allowed.
pub fn rename_noreplace(src: &Path, dst: &Path) -> io::Result<()> {
    if src == dst {
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    match renameat2_noreplace(src, dst) {
        Ok(()) => return Ok(()),
        // Kernel or filesystem without RENAME_NOREPLACE (e.g. some FUSE and
        // network mounts), or a case-only rename: use the check below.
        Err(e)
            if matches!(
                e.raw_os_error(),
                Some(libc::ENOSYS | libc::EINVAL | libc::EEXIST | libc::ENOTSUP)
            ) => {}
        Err(e) => return Err(e),
    }
    // symlink_metadata: a dangling symlink is an existing entry too.
    match fs::symlink_metadata(dst) {
        Ok(_) if is_case_only_rename(src, dst) => {}
        Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    fs::rename(src, dst)
}

#[cfg(target_os = "linux")]
fn renameat2_noreplace(src: &Path, dst: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    const RENAME_NOREPLACE: libc::c_uint = 1;
    let src = CString::new(src.as_os_str().as_bytes())?;
    let dst = CString::new(dst.as_os_str().as_bytes())?;
    // SAFETY: both pointers are valid NUL-terminated strings for the call.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            src.as_ptr(),
            libc::AT_FDCWD,
            dst.as_ptr(),
            RENAME_NOREPLACE,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Whether `src` and `dst` are the same entry spelled with different case.
fn is_case_only_rename(src: &Path, dst: &Path) -> bool {
    let lower = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    if src.parent() != dst.parent() || lower(src) != lower(dst) {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        matches!(
            (fs::symlink_metadata(src), fs::symlink_metadata(dst)),
            (Ok(a), Ok(b)) if a.dev() == b.dev() && a.ino() == b.ino()
        )
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Replace the contents of `path` atomically with an owner-only (`0600`) file:
/// a crash or full disk leaves the old contents intact, never a truncated
/// file. If `path` is a symlink (e.g. into a dotfiles repo), its target is
/// replaced and the link is kept.
pub fn write_private_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    let target = match fs::canonicalize(path) {
        Ok(target) => target,
        Err(e) if e.kind() == io::ErrorKind::NotFound => path.to_path_buf(),
        Err(e) => return Err(e),
    };
    let dir = target
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    // tempfile creates the file as 0600 and removes it again on error.
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(contents)?;
    File::sync_all(tmp.as_file())?;
    tmp.persist(&target).map_err(|e| e.error)?;
    Ok(())
}

/// Move `src` to `dst` by renaming, without replacing an existing `dst`.
///
/// Returns `Ok(false)` when a rename can't do it but copying and deleting the
/// source may (different filesystem, or a mount that can't rename). Errors a
/// copy would only hit again, after doing half the work, are returned as such.
pub fn try_move(src: &Path, dst: &Path) -> io::Result<bool> {
    ensure_not_inside(src, dst)?;
    match rename_noreplace(src, dst) {
        Ok(()) => Ok(true),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::PermissionDenied
                    | io::ErrorKind::ReadOnlyFilesystem
                    | io::ErrorKind::StorageFull
                    | io::ErrorKind::NotFound
                    | io::ErrorKind::AlreadyExists
            ) =>
        {
            Err(e)
        }
        Err(_) => Ok(false),
    }
}

/// Delete a file, symlink (not its target) or whole directory.
pub fn remove_entry(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// [`remove_entry`] that stops once `cancel` is set, failing with
/// `Interrupted`. What was removed until then is gone.
pub fn remove_entry_cancellable(path: &Path, cancel: &AtomicBool) -> io::Result<()> {
    /// Deeper folders are removed in one go, to not exhaust the stack.
    const MAX_DEPTH: usize = 32;
    fn remove(path: &Path, cancel: &AtomicBool, depth: usize) -> io::Result<()> {
        check_cancel(cancel)?;
        if depth >= MAX_DEPTH || !fs::symlink_metadata(path)?.is_dir() {
            return remove_entry(path);
        }
        // Listed in full first: some network filesystems skip entries when
        // others are removed meanwhile.
        let children = fs::read_dir(path)?.collect::<io::Result<Vec<_>>>()?;
        for child in children {
            remove(&child.path(), cancel, depth + 1)?;
        }
        fs::remove_dir(path)
    }
    remove(path, cancel, 0)
}

/// Fail if `dst` lies inside the directory `src`: copying would never end.
fn ensure_not_inside(src: &Path, dst: &Path) -> io::Result<()> {
    let is_real_dir = fs::symlink_metadata(src).is_ok_and(|m| m.is_dir());
    if is_real_dir
        && let Some(parent) = dst.parent()
        && fs::canonicalize(parent)?.starts_with(fs::canonicalize(src)?)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "can't put a folder inside itself",
        ));
    }
    Ok(())
}

/// Recursively copy `src` to `dst`, which must not exist yet.
///
/// Permissions are preserved (minus setuid/setgid) and symlinks are copied as
/// symlinks; with `keep_times`, modification times are preserved too (for
/// moves). `on_progress` receives the total bytes copied so far. Stops at the
/// first error, which names the entry; a partly written file is removed.
pub fn copy_tree(
    src: &Path,
    dst: &Path,
    keep_times: bool,
    on_progress: &mut dyn FnMut(u64),
) -> io::Result<()> {
    copy_tree_cancellable(src, dst, keep_times, &AtomicBool::new(false), on_progress)
}

/// [`copy_tree`] that stops once `cancel` is set, failing with `Interrupted`
/// and removing what it had copied.
///
/// Walks with an explicit stack: recursion overflowed the worker thread's
/// stack on deeply nested trees.
pub fn copy_tree_cancellable(
    src: &Path,
    dst: &Path,
    keep_times: bool,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(u64),
) -> io::Result<()> {
    let mut created = Vec::new();
    let result = copy_steps(src, dst, keep_times, cancel, &mut created, on_progress);
    if result.is_err() && cancel.load(Ordering::Relaxed) {
        remove_created(&created);
    }
    result
}

/// Undo a copy: remove `created` (parents listed first), but nothing somebody
/// else put into the new folders meanwhile.
fn remove_created(created: &[PathBuf]) {
    let is_dir = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
    // Finished folders may be read-only already.
    #[cfg(unix)]
    for dir in created.iter().filter(|p| is_dir(p)) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    for path in created.iter().rev() {
        let _ = if is_dir(path) {
            fs::remove_dir(path)
        } else {
            fs::remove_file(path)
        };
    }
}

fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
    }
    Ok(())
}

fn copy_steps(
    src: &Path,
    dst: &Path,
    keep_times: bool,
    cancel: &AtomicBool,
    created: &mut Vec<PathBuf>,
    on_progress: &mut dyn FnMut(u64),
) -> io::Result<()> {
    enum Step {
        Copy(PathBuf, PathBuf),
        /// Applied once a directory is filled: it may be read-only, and adding
        /// entries changes its modification time.
        FinishDir(PathBuf, fs::Metadata),
    }

    ensure_not_inside(src, dst)?;
    let mut copied = 0u64;
    let mut buffer = vec![0u8; 64 * 1024];
    let mut steps = vec![Step::Copy(src.to_path_buf(), dst.to_path_buf())];
    while let Some(step) = steps.pop() {
        match step {
            Step::FinishDir(dir, meta) => apply_metadata(&dir, &meta, keep_times),
            Step::Copy(from, to) => {
                let result = (|| {
                    check_cancel(cancel)?;
                    let mut meta = fs::symlink_metadata(&from)?;
                    if meta.is_symlink() {
                        match copy_symlink(&from, &to) {
                            // Filesystem without symlinks (e.g. a FAT stick):
                            // copy the file it points to instead.
                            Err(e)
                                if matches!(
                                    e.kind(),
                                    io::ErrorKind::PermissionDenied | io::ErrorKind::Unsupported
                                ) && fs::metadata(&from).is_ok_and(|m| m.is_file()) =>
                            {
                                meta = fs::metadata(&from)?;
                            }
                            result => {
                                result?;
                                created.push(to.clone());
                                return Ok(());
                            }
                        }
                    }
                    if meta.is_dir() {
                        fs::create_dir(&to)?;
                        created.push(to.clone());
                        steps.push(Step::FinishDir(to.clone(), meta));
                        for child in fs::read_dir(&from)? {
                            let child = child?;
                            steps.push(Step::Copy(child.path(), to.join(child.file_name())));
                        }
                        Ok(())
                    } else if meta.is_file() {
                        copy_file(&from, &to, &mut buffer, cancel, &mut |n| {
                            copied = copied.saturating_add(n);
                            on_progress(copied);
                        })?;
                        created.push(to.clone());
                        apply_metadata(&to, &meta, keep_times);
                        Ok(())
                    } else {
                        // Opening a FIFO would block forever.
                        Err(io::Error::new(
                            io::ErrorKind::Unsupported,
                            "can't copy a pipe, socket or device",
                        ))
                    }
                })();
                result.map_err(|e| with_name(&from, e))?;
            }
        }
    }
    Ok(())
}

/// Prefix `e` with the file name it happened on, keeping its kind.
fn with_name(path: &Path, e: io::Error) -> io::Error {
    let name = path.file_name().unwrap_or(path.as_os_str());
    io::Error::new(e.kind(), format!("{}: {e}", name.to_string_lossy()))
}

/// Copy into a temporary file next to `dst` that gets its name only once
/// complete, so that no interruption leaves a cut-off file looking whole.
fn copy_file(
    src: &Path,
    dst: &Path,
    buffer: &mut [u8],
    cancel: &AtomicBool,
    on_chunk: &mut dyn FnMut(u64),
) -> io::Result<()> {
    // Checked again by the rename; this saves copying for nothing.
    if fs::symlink_metadata(dst).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let mut input = File::open(src)?;
    let dir = dst
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    // Owner-only until complete, so a private file is never exposed midway.
    // Removed again when dropped on an error.
    let mut output = tempfile::Builder::new()
        .prefix(".sbrs_copy_")
        .tempfile_in(dir)?;
    loop {
        check_cancel(cancel)?;
        let n = match input.read(buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        output.write_all(&buffer[..n])?;
        on_chunk(n as u64);
    }
    let output = output.into_temp_path();
    rename_noreplace(&output, dst)?;
    // Renamed: nothing left to remove.
    let _ = output.keep();
    Ok(())
}

#[cfg(unix)]
fn copy_symlink(src: &Path, dst: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(fs::read_link(src)?, dst)
}

#[cfg(not(unix))]
fn copy_symlink(_src: &Path, _dst: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "can't copy symlinks on this platform",
    ))
}

/// Best-effort: filesystems such as FAT can't store these, which must not
/// fail an otherwise complete copy.
fn apply_metadata(path: &Path, meta: &fs::Metadata, keep_times: bool) {
    if keep_times
        && let Ok(modified) = meta.modified()
        && let Ok(file) = File::open(path)
    {
        let _ = file.set_modified(modified);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Not setuid/setgid: the copy may have a different owner.
        let mode = meta.permissions().mode() & 0o1777;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = fs::set_permissions(path, meta.permissions());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy(src: &Path, dst: &Path) -> io::Result<()> {
        copy_tree(src, dst, true, &mut |_| {})
    }

    #[cfg(unix)]
    #[test]
    fn copy_tree_preserves_metadata_and_links() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        fs::create_dir_all(src.join("ro")).unwrap();
        for (name, mode) in [("run.sh", 0o755), ("key", 0o600), ("ro/f", 0o444)] {
            fs::write(src.join(name), name).unwrap();
            fs::set_permissions(src.join(name), fs::Permissions::from_mode(mode)).unwrap();
        }
        symlink("nowhere", src.join("dangling")).unwrap();
        symlink("..", src.join("loop")).unwrap();
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        for p in ["ro", "run.sh"] {
            File::open(src.join(p)).unwrap().set_modified(old).unwrap();
        }
        fs::set_permissions(src.join("ro"), fs::Permissions::from_mode(0o555)).unwrap();

        let mut bytes = 0;
        copy_tree(&src, &dst, true, &mut |n| bytes = n).unwrap();
        let mode = |p: &str| fs::metadata(dst.join(p)).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            [mode("run.sh"), mode("key"), mode("ro/f"), mode("ro")],
            [0o755, 0o600, 0o444, 0o555]
        );
        assert_eq!(fs::read_to_string(dst.join("ro/f")).unwrap(), "ro/f");
        assert_eq!(
            fs::read_link(dst.join("dangling")).unwrap(),
            Path::new("nowhere")
        );
        assert_eq!(fs::read_link(dst.join("loop")).unwrap(), Path::new(".."));
        for p in ["ro", "run.sh"] {
            assert_eq!(fs::metadata(dst.join(p)).unwrap().modified().unwrap(), old);
        }
        assert_eq!(
            bytes,
            "run.sh".len() as u64 + "key".len() as u64 + "ro/f".len() as u64
        );

        // Let tempdir clean up.
        for d in [&src, &dst] {
            fs::set_permissions(d.join("ro"), fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn copy_tree_handles_deep_nesting() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("s"), tmp.path().join("d"));
        // Close to the longest path macOS allows (1024 bytes).
        let deep: PathBuf = std::iter::repeat_n("d", 400).collect();
        fs::create_dir_all(src.join(&deep)).unwrap();
        fs::write(src.join(&deep).join("f"), "x").unwrap();
        // Default test-thread stack size, like the copy worker's.
        copy(&src, &dst).unwrap();
        assert_eq!(fs::read_to_string(dst.join(&deep).join("f")).unwrap(), "x");
    }

    #[test]
    fn cancelled_copy_removes_only_what_it_created() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("s"), tmp.path().join("d"));
        fs::create_dir_all(src.join("sub")).unwrap();
        for f in ["a", "sub/b"] {
            fs::write(src.join(f), vec![0; 200_000]).unwrap();
        }
        let cancel = AtomicBool::new(false);
        // Stop midway through the second file.
        let mut stop = |n| cancel.store(n > 250_000, Ordering::Relaxed);
        let err = copy_tree_cancellable(&src, &dst, false, &cancel, &mut stop).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
        assert!(!dst.exists());

        // Already cancelled: an existing target isn't ours to remove.
        fs::write(&dst, "mine").unwrap();
        copy_tree_cancellable(&src, &dst, false, &cancel, &mut |_| {}).unwrap_err();
        assert_eq!(fs::read_to_string(&dst).unwrap(), "mine");
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 2);
    }

    #[test]
    fn copy_and_move_into_self_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("a");
        fs::create_dir_all(src.join("sub")).unwrap();
        for dst in [src.join("a"), src.join("sub/a")] {
            let kind = io::ErrorKind::InvalidInput;
            assert_eq!(copy(&src, &dst).unwrap_err().kind(), kind);
            assert_eq!(try_move(&src, &dst).unwrap_err().kind(), kind);
            assert!(!dst.exists());
        }
        // A sibling sharing the name prefix is fine.
        copy(&src, &tmp.path().join("ab")).unwrap();
    }

    #[test]
    fn copy_tree_never_overwrites_and_names_the_culprit() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        let err = copy(&a, &b).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert!(err.to_string().starts_with("a: "), "{err}");
        assert_eq!(fs::read_to_string(&b).unwrap(), "B");
    }

    #[cfg(unix)]
    #[test]
    fn copy_tree_refuses_fifo_instead_of_blocking() {
        let tmp = tempfile::tempdir().unwrap();
        let fifo = tmp.path().join("pipe");
        let path = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
        let err = copy(&fifo, &tmp.path().join("copy")).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
    }

    #[cfg(unix)]
    #[test]
    fn remove_entry_keeps_symlink_target() {
        let tmp = tempfile::tempdir().unwrap();
        let (dir, link) = (tmp.path().join("dir"), tmp.path().join("link"));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("f"), "").unwrap();
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        remove_entry(&link).unwrap();
        assert!(dir.join("f").exists());
        remove_entry(&dir).unwrap();
        assert!(!dir.exists());
    }

    #[cfg(unix)]
    #[test]
    fn cancellable_removal_keeps_link_targets_and_stops() {
        let tmp = tempfile::tempdir().unwrap();
        let (dir, kept) = (tmp.path().join("dir"), tmp.path().join("kept"));
        let deep: PathBuf = std::iter::repeat_n("d", 100).collect();
        fs::create_dir_all(dir.join(deep)).unwrap();
        fs::create_dir(&kept).unwrap();
        fs::write(kept.join("f"), "").unwrap();
        std::os::unix::fs::symlink(&kept, dir.join("link")).unwrap();
        let err = remove_entry_cancellable(&dir, &AtomicBool::new(true)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
        assert!(dir.join("link").exists());
        remove_entry_cancellable(&dir, &AtomicBool::new(false)).unwrap();
        assert!(!dir.exists());
        assert!(kept.join("f").exists());
    }

    #[test]
    fn rename_noreplace_keeps_existing_target() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b, c) = (
            tmp.path().join("a"),
            tmp.path().join("b"),
            tmp.path().join("c"),
        );
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();

        let err = rename_noreplace(&a, &b).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&a).unwrap(), "A");
        assert_eq!(fs::read_to_string(&b).unwrap(), "B");

        rename_noreplace(&a, &a).unwrap();
        rename_noreplace(&a, &c).unwrap();
        assert!(!a.exists());
        assert_eq!(fs::read_to_string(&c).unwrap(), "A");
        assert_eq!(
            rename_noreplace(&a, &tmp.path().join("d"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
    }

    #[cfg(unix)]
    #[test]
    fn rename_noreplace_keeps_dangling_symlink() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, link) = (tmp.path().join("a"), tmp.path().join("link"));
        fs::write(&a, "A").unwrap();
        std::os::unix::fs::symlink("nowhere", &link).unwrap();
        let err = rename_noreplace(&a, &link).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert!(a.exists());
    }

    #[cfg(unix)]
    #[test]
    fn write_private_atomic_is_0600_and_keeps_symlink() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let (real, link) = (tmp.path().join("real"), tmp.path().join("link"));
        fs::write(&real, "old").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o644)).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        write_private_atomic(&link, b"new").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), "new");
        let mode = fs::metadata(&real).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 2);
    }
}
