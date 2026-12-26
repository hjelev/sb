//! Tell folders on a network from local ones without touching them: asking a
//! server that is slow or gone may block for a long time.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

/// Whether listing `path` may have to wait for a server: it lies on a network
/// file system, or one is mounted on an item in it. Always false where
/// `/proc/mounts` is not available.
pub fn may_wait_for_server(path: &Path) -> bool {
    std::fs::read("/proc/mounts").is_ok_and(|table| waits_for_server(&table, path))
}

/// Whether `path` is a folder, assuming so without asking if that may have to
/// wait for a server, also one that a link leads to.
pub fn is_dir_or_slow(path: &Path) -> bool {
    if may_wait_for_server(path) {
        return true;
    }
    let target = std::fs::read_link(path)
        .ok()
        .and_then(|target| Some(path.parent()?.join(target)));
    target.is_some_and(|target| may_wait_for_server(&target)) || path.is_dir()
}

/// Whether something is mounted at `path`; None if that is not known.
pub fn is_mount_point(path: &Path) -> Option<bool> {
    let table = std::fs::read("/proc/mounts").ok()?;
    Some(has_mount_at(&table, path))
}

fn has_mount_at(table: &[u8], path: &Path) -> bool {
    table
        .split(|b| *b == b'\n')
        .filter_map(|line| line.split(|b| *b == b' ').nth(1))
        .any(|dir| unescape(dir) == path)
}

fn waits_for_server(table: &[u8], path: &Path) -> bool {
    let mounts = || {
        table.split(|b| *b == b'\n').filter_map(|line| {
            let mut fields = line.split(|b| *b == b' ').skip(1);
            Some((unescape(fields.next()?), is_network_type(fields.next()?)))
        })
    };
    let holds_mount = mounts().any(|(dir, network)| network && dir.parent() == Some(path));
    holds_mount
        || mounts()
            .filter(|(dir, _)| path.starts_with(dir))
            // The deepest mount holds the path; of several on one folder, the last.
            .max_by_key(|(dir, _)| dir.components().count())
            .is_some_and(|(_, network)| network)
}

fn is_network_type(fs_type: &[u8]) -> bool {
    // Any FUSE file system but `fuseblk` (local disks, e.g. ntfs-3g): sshfs,
    // rclone, gvfs, ... A local one merely takes the background route too.
    fs_type.starts_with(b"fuse.")
        || matches!(
            fs_type,
            b"nfs" | b"nfs4" | b"cifs" | b"smb3" | b"smbfs" | b"9p" | b"ceph" | b"afs" | b"davfs"
        )
}

/// Undo the octal escapes (`\040` for a space) of `/proc/mounts`.
fn unescape(field: &[u8]) -> PathBuf {
    let mut out = Vec::with_capacity(field.len());
    let mut rest = field;
    while let Some((&byte, tail)) = rest.split_first() {
        let code = (byte == b'\\')
            .then(|| tail.get(..3))
            .flatten()
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 8).ok());
        match code {
            Some(code) => {
                out.push(code);
                rest = &tail[3..];
            }
            None => {
                out.push(byte);
                rest = tail;
            }
        }
    }
    PathBuf::from(OsString::from_vec(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deepest_mount_decides() {
        let table = b"/dev/sda1 / ext4 rw 0 0\n\
            box: /mnt/my\\040box fuse.sshfs rw 0 0\n\
            /dev/sdb1 /mnt/my\\040box/usb fuseblk rw 0 0\n\
            nas:/x /srv/nas nfs4 rw 0 0\n";
        let on = |p: &str| waits_for_server(table, Path::new(p));
        assert!(on("/mnt/my box"));
        assert!(on("/mnt/my box/a/b"));
        assert!(!on("/mnt/my box/usb/a"));
        assert!(!on("/mnt/my boxes"));
        assert!(!on("/home"));
        assert!(on("/mnt"));
        assert!(!on("/"));
        assert!(on("/srv/nas/dir"));
        assert!(has_mount_at(table, Path::new("/mnt/my box/usb")));
        assert!(!has_mount_at(table, Path::new("/mnt/my box/usb/a")));
    }
}
