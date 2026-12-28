//! Filesystem operations that refuse to destroy existing data.

use std::ffi::{CStr, CString};
use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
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

/// Open a regular file for reading. Opening a named pipe would block until
/// something writes to it, and reading a device may have side effects.
pub fn open_regular(path: &Path) -> io::Result<File> {
    if !fs::metadata(path)?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    File::open(path)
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
/// `Interrupted`. What was removed until then is gone. Contents that something
/// else removes meanwhile are fine.
///
/// Folders are opened without following links and emptied through the open
/// handle, so one that somebody swaps for a link meanwhile can't lead the
/// deletion elsewhere.
pub fn remove_entry_cancellable(path: &Path, cancel: &AtomicBool) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    struct Folder {
        fd: OwnedFd,
        name: CString,
        children: Vec<CString>,
    }
    let fd_of = |folder: Option<&Folder>| folder.map_or(libc::AT_FDCWD, |f| f.fd.as_raw_fd());

    // The folders being emptied, outermost first. Not recursive, as a deep
    // tree could exhaust the stack.
    let mut open: Vec<Folder> = Vec::new();
    let mut name = CString::new(path.as_os_str().as_bytes())?;
    loop {
        check_cancel(cancel)?;
        match unlink_or_open(fd_of(open.last()), &name) {
            Ok(Some(fd)) => {
                // Listed in full first: some network filesystems skip entries
                // when others are removed meanwhile.
                let children = entry_names(&fd)?;
                open.push(Folder { fd, name, children });
            }
            Ok(None) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound && !open.is_empty() => {}
            Err(e) => return Err(e),
        }
        name = loop {
            let Some(folder) = open.last_mut() else {
                return Ok(());
            };
            if let Some(child) = folder.children.pop() {
                break child;
            }
            let emptied = open.pop().map(|f| f.name).unwrap_or_default();
            let parent = fd_of(open.last());
            // SAFETY: the name is NUL-terminated and `parent` is open.
            let rc = unsafe { libc::unlinkat(parent, emptied.as_ptr(), libc::AT_REMOVEDIR) };
            ignore_missing(check_rc(rc).map(drop))?;
        };
    }
}

/// Remove `name` in the open folder `dir`, or open it if it is a folder.
fn unlink_or_open(dir: RawFd, name: &CStr) -> io::Result<Option<OwnedFd>> {
    // SAFETY: `name` is NUL-terminated, `dir` stays open for the calls, `stat`
    // is only read after success, and the new descriptor has no other owner.
    unsafe {
        let mut stat: libc::stat = std::mem::zeroed();
        let no_follow = libc::AT_SYMLINK_NOFOLLOW;
        check_rc(libc::fstatat(dir, name.as_ptr(), &mut stat, no_follow))?;
        if stat.st_mode & libc::S_IFMT != libc::S_IFDIR {
            check_rc(libc::unlinkat(dir, name.as_ptr(), 0))?;
            return Ok(None);
        }
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        let fd = check_rc(libc::openat(dir, name.as_ptr(), flags))?;
        Ok(Some(OwnedFd::from_raw_fd(fd)))
    }
}

fn check_rc(rc: libc::c_int) -> io::Result<libc::c_int> {
    if rc == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(rc)
    }
}

fn ignore_missing(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Names of the entries of an open folder. If reading breaks off, what is
/// missing makes removing the folder fail.
fn entry_names(folder: &OwnedFd) -> io::Result<Vec<CString>> {
    let mut names = Vec::new();
    // SAFETY: the stream owns the duplicated descriptor and is closed once;
    // each entry is copied before the next call.
    unsafe {
        let fd = folder.try_clone()?.into_raw_fd();
        let stream = libc::fdopendir(fd);
        if stream.is_null() {
            let e = io::Error::last_os_error();
            libc::close(fd);
            return Err(e);
        }
        loop {
            let entry = libc::readdir(stream);
            if entry.is_null() {
                break;
            }
            let name = CStr::from_ptr((*entry).d_name.as_ptr());
            if !matches!(name.to_bytes(), b"." | b"..") {
                names.push(name.to_owned());
            }
        }
        libc::closedir(stream);
    }
    Ok(names)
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

/// Puts an item somewhere else, such as into the trash.
pub type PutAway<'a> = &'a dyn Fn(&Path) -> io::Result<()>;

/// Copy or move `src` to `dst`, where something else is. That gives way only
/// once the new item is complete, so an error or `cancel` leaves it in place.
///
/// The old item is handed to `discard`, or deleted without that. Folders are replaced as a whole, not merged.
pub fn replace(
    src: &Path,
    dst: &Path,
    move_mode: bool,
    discard: Option<PutAway>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(u64),
) -> io::Result<()> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    let (dir, src_dir) = (
        dst.parent().ok_or_else(invalid)?,
        src.parent().ok_or_else(invalid)?,
    );
    ensure_not_inside(src, dst)?;
    if fs::symlink_metadata(dst).is_ok_and(|m| m.is_dir())
        && fs::canonicalize(src_dir)?.starts_with(fs::canonicalize(dst)?)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "can't replace the folder it is in",
        ));
    }
    // Next to `dst`, so that putting the new item in place is only a rename.
    let staging = tempfile::Builder::new()
        .prefix(".sbrs_paste_")
        .tempdir_in(dir)?
        // Never deleted with its contents: that may be the user's only copy.
        .keep();
    let result = replace_through(&staging, src, dst, move_mode, discard, cancel, on_progress);
    let _ = fs::remove_dir(&staging);
    result
}

fn replace_through(
    staging: &Path,
    src: &Path,
    dst: &Path,
    move_mode: bool,
    discard: Option<PutAway>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(u64),
) -> io::Result<()> {
    let (new, old) = (staging.join("new"), staging.join("old"));
    let mut created = Vec::new();
    let renamed = move_mode && try_move(src, &new)?;
    let undo = |created: &[PathBuf], e: io::Error| {
        if !renamed {
            remove_created(created);
        } else if rename_noreplace(&new, src).is_err() {
            return io::Error::other(format!("{e}; the item is now {}", new.display()));
        }
        e
    };
    if !renamed && let Err(e) = copy_steps(src, &new, move_mode, cancel, &mut created, on_progress)
    {
        return Err(undo(&created, e));
    }

    let put_away = match discard {
        Some(discard) => discard(dst),
        None => rename_noreplace(dst, &old),
    };
    // Somebody else may have removed it meanwhile.
    if let Err(e) = ignore_missing(put_away) {
        return Err(undo(&created, e));
    }
    if let Err(e) = rename_noreplace(&new, dst) {
        if discard.is_none() {
            let _ = rename_noreplace(&old, dst);
        }
        return Err(undo(&created, e));
    }
    if discard.is_none()
        && let Err(e) = ignore_missing(remove_entry_cancellable(&old, &AtomicBool::new(false)))
    {
        return Err(io::Error::other(format!(
            "replaced, but the old one could not be deleted from {}: {e}",
            old.display()
        )));
    }
    if move_mode && !renamed {
        remove_entry(src).map_err(|e| {
            io::Error::other(format!(
                "copied, but the original could not be removed: {e}"
            ))
        })?;
    }
    Ok(())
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
    let mut can_rename = true;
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
                        copy_file(&from, &to, &mut buffer, &mut can_rename, cancel, &mut |n| {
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
///
/// Some mounts can't rename. `can_rename` is cleared when that shows, and
/// files are then written under their own name, and removed on an error.
fn copy_file(
    src: &Path,
    dst: &Path,
    buffer: &mut [u8],
    can_rename: &mut bool,
    cancel: &AtomicBool,
    on_chunk: &mut dyn FnMut(u64),
) -> io::Result<()> {
    // Checked again by the rename; this saves copying for nothing.
    if fs::symlink_metadata(dst).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let mut input = File::open(src)?;
    if !*can_rename {
        return write_directly(&mut input, dst, buffer, cancel, on_chunk);
    }
    let dir = dst
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    // Owner-only until complete, so a private file is never exposed midway.
    // Removed again when dropped on an error.
    let mut output = tempfile::Builder::new()
        .prefix(".sbrs_copy_")
        .tempfile_in(dir)?;
    copy_contents(&mut input, output.as_file_mut(), buffer, cancel, on_chunk)?;
    let output = output.into_temp_path();
    match rename_noreplace(&output, dst) {
        Ok(()) => {
            // Renamed: nothing left to remove.
            let _ = output.keep();
            Ok(())
        }
        Err(e) if may_be_unable_to_rename(&e) => {
            drop(output);
            input.rewind()?;
            // These bytes were counted already.
            write_directly(&mut input, dst, buffer, cancel, &mut |_| {})?;
            *can_rename = false;
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// Whether a failed rename may be due to a mount that can't rename at all.
/// Such mounts report it in various ways, so only clear other causes don't count.
fn may_be_unable_to_rename(e: &io::Error) -> bool {
    !matches!(
        e.kind(),
        io::ErrorKind::AlreadyExists
            | io::ErrorKind::NotFound
            | io::ErrorKind::StorageFull
            | io::ErrorKind::QuotaExceeded
            | io::ErrorKind::ReadOnlyFilesystem
    ) && e.raw_os_error() != Some(libc::EACCES)
}

/// Copy to the new file `dst` itself, removing it again on an error.
fn write_directly(
    input: &mut File,
    dst: &Path,
    buffer: &mut [u8],
    cancel: &AtomicBool,
    on_chunk: &mut dyn FnMut(u64),
) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dst)?;
    let result = copy_contents(input, &mut output, buffer, cancel, on_chunk);
    drop(output);
    if result.is_err() {
        let _ = fs::remove_file(dst);
    }
    result
}

/// Copy all of `input` to the empty file `output`, leaving out the holes of
/// sparse files (disk images, for example) where `output` can have holes too.
fn copy_contents(
    input: &mut File,
    output: &mut File,
    buffer: &mut [u8],
    cancel: &AtomicBool,
    on_chunk: &mut dyn FnMut(u64),
) -> io::Result<()> {
    if !keeps_holes(input, output)? {
        copy_range(input, output, u64::MAX, buffer, cancel, on_chunk)?;
        return check_written(output);
    }
    let mut pos = 0;
    while let Some((start, end)) = next_data(input, pos)? {
        on_chunk(start - pos);
        input.seek(io::SeekFrom::Start(start))?;
        output.seek(io::SeekFrom::Start(start))?;
        let copied = copy_range(input, output, end - start, buffer, cancel, on_chunk)?;
        pos = start + copied;
        if pos < end {
            break; // cut off meanwhile
        }
    }
    let len = input.metadata()?.len();
    on_chunk(len.saturating_sub(pos));
    output.set_len(len)?;
    check_written(output)
}

/// Copy up to `limit` bytes from and to the current positions, stopping early
/// at the end of `input`. Returns how many were copied.
fn copy_range(
    input: &mut File,
    output: &mut File,
    limit: u64,
    buffer: &mut [u8],
    cancel: &AtomicBool,
    on_chunk: &mut dyn FnMut(u64),
) -> io::Result<u64> {
    let mut copied = 0;
    let mut in_kernel = true;
    while copied < limit {
        check_cancel(cancel)?;
        let left = limit - copied;
        if in_kernel {
            match copy_in_kernel(input, output, left) {
                Ok(n) if n > 0 => {
                    copied += n;
                    on_chunk(n);
                    continue;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                // The end, or not possible for these files: some report that
                // as an error, others (in /proc) as an end. Reading will tell.
                _ => in_kernel = false,
            }
        }
        let want = buffer
            .len()
            .min(usize::try_from(left).unwrap_or(usize::MAX));
        let n = match input.read(&mut buffer[..want]) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        output.write_all(&buffer[..n])?;
        copied += n as u64;
        on_chunk(n as u64);
    }
    Ok(copied)
}

/// Have the kernel copy up to `limit` bytes. Within a filesystem such as Btrfs
/// or XFS the copy then shares the original's disk space, and a file server may
/// copy without sending the data back and forth.
#[cfg(target_os = "linux")]
fn copy_in_kernel(input: &File, output: &File, limit: u64) -> io::Result<u64> {
    /// Small enough to show progress and to stop soon.
    const CHUNK: u64 = 16 * 1024 * 1024;
    // SAFETY: both descriptors are open; null offsets mean their positions.
    let n = unsafe {
        libc::copy_file_range(
            input.as_raw_fd(),
            std::ptr::null_mut(),
            output.as_raw_fd(),
            std::ptr::null_mut(),
            limit.min(CHUNK) as usize,
            0,
        )
    };
    u64::try_from(n).map_err(|_| io::Error::last_os_error())
}

#[cfg(not(target_os = "linux"))]
fn copy_in_kernel(_input: &File, _output: &File, _limit: u64) -> io::Result<u64> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Whether `input` has holes and `output`, still empty, can have them too. It
/// is given its full length then.
#[cfg(target_os = "linux")]
fn keeps_holes(input: &File, output: &File) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let meta = input.metadata()?;
    // A cheap check first, as most files have none.
    if meta.blocks().saturating_mul(512) >= meta.len()
        || !seek_to(input, 0, libc::SEEK_HOLE).is_ok_and(|hole| hole < meta.len())
        || output.set_len(meta.len()).is_err()
    {
        return Ok(false);
    }
    // Where holes are not supported, all of it counts as data.
    let kept = seek_to(output, 0, libc::SEEK_HOLE).is_ok_and(|hole| hole == 0);
    if !kept {
        output.set_len(0)?;
    }
    // Looking for holes moved the positions.
    for file in [input, output] {
        seek_to(file, 0, libc::SEEK_SET)?;
    }
    Ok(kept)
}

#[cfg(not(target_os = "linux"))]
fn keeps_holes(_input: &File, _output: &File) -> io::Result<bool> {
    Ok(false)
}

/// Start and end of the first data at or after `pos`; `None` if only a hole or
/// nothing is left.
#[cfg(target_os = "linux")]
fn next_data(input: &File, pos: u64) -> io::Result<Option<(u64, u64)>> {
    match seek_to(input, pos, libc::SEEK_DATA) {
        Ok(start) => Ok(Some((start, seek_to(input, start, libc::SEEK_HOLE)?))),
        Err(e) if e.raw_os_error() == Some(libc::ENXIO) => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(not(target_os = "linux"))]
fn next_data(_input: &File, _pos: u64) -> io::Result<Option<(u64, u64)>> {
    Ok(None)
}

#[cfg(target_os = "linux")]
fn seek_to(file: &File, pos: u64, whence: libc::c_int) -> io::Result<u64> {
    // SAFETY: the descriptor is open.
    let found = unsafe { libc::lseek64(file.as_raw_fd(), pos as i64, whence) };
    u64::try_from(found).map_err(|_| io::Error::last_os_error())
}

#[cfg(test)]
thread_local! {
    /// Makes [`check_written`] fail as on a server whose disk is full.
    static LATE_WRITE_ERROR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Fail if data written to `file` could not be stored. Network mounts (sshfs,
/// NFS) may only report that when the file is closed, which dropping a [`File`]
/// ignores. Closing a duplicate reports it too, and unlike `fsync` doesn't make
/// local disks slow.
pub fn check_written(file: &File) -> io::Result<()> {
    #[cfg(test)]
    if LATE_WRITE_ERROR.get() {
        return Err(io::Error::from_raw_os_error(libc::EIO));
    }
    let fd = file.try_clone()?.into_raw_fd();
    check_rc(unsafe { libc::close(fd) }).map(|_| ())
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

    #[cfg(target_os = "linux")]
    #[test]
    fn copies_keep_contents_and_holes() {
        use std::os::unix::fs::{FileExt, MetadataExt};
        const MB: u64 = 1024 * 1024;
        let tmp = tempfile::tempdir().unwrap();
        let path = |name: &str| tmp.path().join(name);
        let noise: Vec<u8> = (0..5 * MB).map(|i| ((i * i) >> 7) as u8).collect();
        // Data first, in the middle and last; none at all; a hole at the end.
        for (name, len, at) in [
            ("dense", 5 * MB, &[0][..]),
            ("mixed", 45 * MB, &[0, 20 * MB, 40 * MB]),
            ("late", 30 * MB, &[10 * MB]),
            ("empty", 0, &[]),
            ("hole", 30 * MB, &[]),
        ] {
            let file = File::create_new(path(name)).unwrap();
            file.set_len(len).unwrap();
            for &pos in at {
                file.write_all_at(&noise, pos).unwrap();
            }
            let copied_to = path(&format!("{name}.copy"));
            let mut counted = 0;
            copy_tree(&path(name), &copied_to, false, &mut |n| counted = n).unwrap();
            assert_eq!(counted, len, "{name}");
            assert!(
                fs::read(path(name)).unwrap() == fs::read(&copied_to).unwrap(),
                "{name}"
            );
            let (from, to) = (file.metadata().unwrap(), fs::metadata(&copied_to).unwrap());
            assert!(
                to.blocks() * 512 <= from.blocks() * 512 + MB,
                "{name}: {} blocks became {}",
                from.blocks(),
                to.blocks()
            );
        }
    }

    /// Such files claim to be empty, and the kernel copies nothing of them.
    #[cfg(target_os = "linux")]
    #[test]
    fn copies_files_of_unknown_length() {
        let tmp = tempfile::tempdir().unwrap();
        let dst = tmp.path().join("version");
        copy(Path::new("/proc/version"), &dst).unwrap();
        assert_eq!(fs::read(dst).unwrap(), fs::read("/proc/version").unwrap());
    }

    /// Paths of the files under `dir` with their contents, sorted.
    fn listing(dir: &Path) -> Vec<(String, String)> {
        let mut found = Vec::new();
        let mut dirs = vec![dir.to_path_buf()];
        while let Some(d) = dirs.pop() {
            for path in fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
                if path.is_dir() {
                    dirs.push(path);
                } else {
                    let name = path.strip_prefix(dir).unwrap().display().to_string();
                    found.push((name, fs::read_to_string(&path).unwrap()));
                }
            }
        }
        found.sort();
        found
    }

    #[test]
    fn replacing_puts_the_old_item_away_and_failing_changes_nothing() {
        let (go, stopped) = (AtomicBool::new(false), AtomicBool::new(true));
        for move_mode in [false, true] {
            for to_trash in [false, true] {
                let tmp = tempfile::tempdir().unwrap();
                let path = |name: &str| tmp.path().join(name);
                for (file, text) in [("in/a/new", "new"), ("out/a/old", "old")] {
                    fs::create_dir_all(path(file).parent().unwrap()).unwrap();
                    fs::write(path(file), text).unwrap();
                }
                let before = listing(tmp.path());
                let (src, dst) = (path("in/a"), path("out/a"));
                let run = |discard: Option<PutAway>, cancel| {
                    replace(&src, &dst, move_mode, discard, cancel, &mut |_| {})
                };

                let no_trash = |_: &Path| Err(io::Error::other("no trash"));
                assert_eq!(
                    run(Some(&no_trash), &go).unwrap_err().to_string(),
                    "no trash"
                );
                if !move_mode {
                    run(None, &stopped).unwrap_err();
                }
                assert_eq!(listing(tmp.path()), before);
                assert_eq!(fs::read_dir(path("out")).unwrap().count(), 1);

                let trash = |old: &Path| fs::rename(old, path("trashed"));
                run(to_trash.then_some(&trash as _), &go).unwrap();
                let mut expected = vec![("out/a/new", "new")];
                if !move_mode {
                    expected.insert(0, ("in/a/new", "new"));
                }
                if to_trash {
                    expected.push(("trashed/old", "old"));
                }
                let expected: Vec<_> = expected
                    .iter()
                    .map(|(a, b)| (a.to_string(), b.to_string()))
                    .collect();
                assert_eq!(listing(tmp.path()), expected);
                assert_eq!(fs::read_dir(path("out")).unwrap().count(), 1);
            }
        }
    }

    #[test]
    fn an_item_never_replaces_a_folder_around_it_or_in_it() {
        let tmp = tempfile::tempdir().unwrap();
        let outer = tmp.path().join("a");
        fs::create_dir_all(outer.join("a/a")).unwrap();
        fs::write(outer.join("a/f"), "x").unwrap();
        let before = listing(tmp.path());
        let go = AtomicBool::new(false);
        for (src, dst) in [
            (outer.join("a"), outer.clone()),
            (outer.clone(), outer.join("a")),
        ] {
            for move_mode in [false, true] {
                let e = replace(&src, &dst, move_mode, None, &go, &mut |_| {}).unwrap_err();
                assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
                assert_eq!(listing(tmp.path()), before);
            }
        }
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

    #[test]
    fn late_write_errors_fail_the_copy_and_leave_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        fs::write(&src, "text").unwrap();
        for mut can_rename in [true, false] {
            let mut copy = || {
                let go = AtomicBool::new(false);
                copy_file(&src, &dst, &mut [0; 3], &mut can_rename, &go, &mut |_| {})
            };
            LATE_WRITE_ERROR.set(true);
            let result = copy();
            LATE_WRITE_ERROR.set(false);
            assert_eq!(result.unwrap_err().raw_os_error(), Some(libc::EIO));
            // Neither the target nor a temp file.
            assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
            copy().unwrap();
            fs::remove_file(&dst).unwrap();
        }
    }

    #[test]
    fn copies_where_renaming_is_impossible() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        fs::write(&src, "text").unwrap();
        let copy = |cancel: bool| {
            let cancel = AtomicBool::new(cancel);
            copy_file(&src, &dst, &mut [0; 3], &mut false, &cancel, &mut |_| {})
        };
        assert!(copy(true).is_err());
        assert!(!dst.exists());
        copy(false).unwrap();
        assert_eq!(fs::read_to_string(&dst).unwrap(), "text");
        assert_eq!(
            copy(false).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        let error = io::Error::from_raw_os_error;
        for code in [libc::ENOSYS, libc::EPERM, libc::EIO, libc::EOPNOTSUPP] {
            assert!(may_be_unable_to_rename(&error(code)));
        }
        for code in [libc::EACCES, libc::ENOSPC, libc::EEXIST] {
            assert!(!may_be_unable_to_rename(&error(code)));
        }
    }

    #[test]
    fn removes_a_deep_tree() {
        let tmp = tempfile::tempdir().unwrap();
        let deep = tmp.path().join("d").join("d/".repeat(200));
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("f"), "").unwrap();
        remove_entry_cancellable(&tmp.path().join("d"), &AtomicBool::new(false)).unwrap();
        assert!(!tmp.path().join("d").exists());
    }

    #[test]
    fn removing_never_leaves_through_a_swapped_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let (dir, outside) = (tmp.path().join("dir"), tmp.path().join("outside"));
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("keep"), "").unwrap();
        let (sub, link) = (dir.join("sub"), tmp.path().join("link"));
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let go = AtomicBool::new(false);
        let done = AtomicBool::new(false);
        std::thread::scope(|s| {
            // Keep exchanging a folder and a link while deleting.
            s.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    let _ = fs::rename(&sub, tmp.path().join("aside"));
                    let _ = fs::rename(&link, &sub);
                    let _ = fs::rename(&sub, &link);
                    let _ = fs::rename(tmp.path().join("aside"), &sub);
                }
            });
            for _ in 0..2000 {
                let _ = fs::create_dir_all(&sub);
                let _ = remove_entry_cancellable(&dir, &go);
                if fs::symlink_metadata(&link).is_err() {
                    let _ = std::os::unix::fs::symlink(&outside, &link);
                }
            }
            done.store(true, Ordering::Relaxed);
        });
        assert!(outside.join("keep").exists());
    }

    #[test]
    fn removing_a_folder_tolerates_others_removing_its_contents() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("dir");
        fs::create_dir_all(dir.join("sub")).unwrap();
        let files: Vec<PathBuf> = (0..3000)
            .map(|i| {
                dir.join(if i % 2 == 0 { "sub" } else { "." })
                    .join(format!("{i}"))
            })
            .collect();
        for file in &files {
            fs::write(file, "").unwrap();
        }
        let go = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| files.iter().for_each(|f| drop(fs::remove_file(f))));
            remove_entry_cancellable(&dir, &go).unwrap();
        });
        assert!(!dir.exists());
        // The item itself has to be there.
        let err = remove_entry_cancellable(&dir, &go).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    #[cfg(unix)]
    #[test]
    fn open_regular_refuses_a_pipe_without_blocking() {
        let tmp = tempfile::tempdir().unwrap();
        let pipe = tmp.path().join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        assert!(open_regular(&pipe).is_err());
        fs::write(tmp.path().join("f"), "").unwrap();
        assert!(open_regular(&tmp.path().join("f")).is_ok());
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
