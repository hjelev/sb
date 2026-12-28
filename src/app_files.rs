use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use crate::util::classify::has_ext;
use crate::util::tui::{self, ResumeMode};
use crate::{App, ArchiveKind, ZIP_BASED_EXTENSIONS};

/// Tar-family suffixes (including compressed variants) recognized as archives.
const TAR_EXTENSIONS: &[&str] = &[
    ".tar", ".tar.gz", ".tgz", ".tar.bz2", ".tbz", ".tbz2", ".tar.xz", ".txz", ".tar.zst", ".tzst",
];

/// Returns true if a (lowercased) file name ends with a tar-family suffix.
fn is_tar_like(lower_name: &str) -> bool {
    TAR_EXTENSIONS.iter().any(|ext| lower_name.ends_with(ext))
}

impl App {
    pub(crate) fn is_supported_archive(path: &Path) -> bool {
        let lower_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        let tar_like = is_tar_like(&lower_name);

        let seven_zip = lower_name.ends_with(".7z");
        let rar = lower_name.ends_with(".rar");

        let ext_supported = has_ext(path, ZIP_BASED_EXTENSIONS);

        ext_supported || tar_like || seven_zip || rar || Self::has_zip_signature(path)
    }

    pub(crate) fn is_fuse_zip_archive(path: &Path) -> bool {
        matches!(Self::archive_kind(path), Some(ArchiveKind::Zip))
    }

    pub(crate) fn is_archivemount_archive(path: &Path) -> bool {
        matches!(
            Self::archive_kind(path),
            Some(ArchiveKind::Tar) | Some(ArchiveKind::Zip)
        )
    }

    /// Name of the folder an archive is extracted into: its file name without
    /// the archive suffix, both parts of it for `.tar.gz` and the like.
    pub(crate) fn archive_base_name(path: &Path) -> String {
        let name = crate::util::classify::display_name(path);
        let lower = name.to_ascii_lowercase();
        let base = TAR_EXTENSIONS
            .iter()
            .find_map(|ext| lower.strip_suffix(ext))
            // ASCII lowercasing keeps byte positions.
            .map(|stem| name[..stem.len()].to_string())
            .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .unwrap_or_default();
        if base.is_empty() {
            "extracted".to_string()
        } else {
            base
        }
    }

    pub(crate) fn archive_kind(path: &Path) -> Option<ArchiveKind> {
        let lower_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        let is_zip = has_ext(path, ZIP_BASED_EXTENSIONS) || Self::has_zip_signature(path);
        if is_zip {
            return Some(ArchiveKind::Zip);
        }

        if is_tar_like(&lower_name) {
            return Some(ArchiveKind::Tar);
        }
        if lower_name.ends_with(".7z") {
            return Some(ArchiveKind::SevenZip);
        }
        if lower_name.ends_with(".rar") {
            return Some(ArchiveKind::Rar);
        }
        None
    }

    pub(crate) fn is_image_file(path: &Path) -> bool {
        has_ext(
            path,
            &[
                "png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "avif", "heic", "ico",
            ],
        )
    }

    pub(crate) fn is_svg_file(path: &Path) -> bool {
        has_ext(path, &["svg"])
    }

    pub(crate) fn is_video_file(path: &Path) -> bool {
        has_ext(
            path,
            &[
                "mp4", "mkv", "webm", "mov", "avi", "m4v", "mpg", "mpeg", "wmv", "flv",
            ],
        )
    }

    pub(crate) fn is_audio_file(path: &Path) -> bool {
        has_ext(
            path,
            &[
                "mp3", "flac", "wav", "ogg", "opus", "m4a", "aac", "wma", "aiff", "aif", "alac",
                "mid", "midi",
            ],
        )
    }

    pub(crate) fn is_json_file(path: &Path) -> bool {
        has_ext(path, &["json", "jsonc", "jsonl", "ndjson", "geojson"])
    }

    pub(crate) fn is_markdown_file(path: &Path) -> bool {
        has_ext(path, &["md", "markdown", "mdown", "mkd", "mkdn"])
    }

    pub(crate) fn is_html_file(path: &Path) -> bool {
        has_ext(path, &["html", "htm", "xhtml"])
    }

    pub(crate) fn is_mermaid_file(path: &Path) -> bool {
        has_ext(path, &["mmd", "mermaid"])
    }

    pub(crate) fn is_pdf_file(path: &Path) -> bool {
        has_ext(path, &["pdf"])
    }

    pub(crate) fn is_excel_file(path: &Path) -> bool {
        has_ext(path, &["xlsx", "xls", "xlsm", "xlsb", "ods"])
    }

    pub(crate) fn is_docx_file(path: &Path) -> bool {
        has_ext(path, &["docx"])
    }

    pub(crate) fn is_cast_file(path: &Path) -> bool {
        has_ext(path, &["cast"])
    }

    pub(crate) fn is_diff_file(path: &Path) -> bool {
        has_ext(path, &["diff", "patch"])
    }

    pub(crate) fn is_age_protected_file(path: &Path) -> bool {
        has_ext(path, &["age"])
    }

    pub(crate) fn age_protected_output_path(path: &Path) -> PathBuf {
        PathBuf::from(format!("{}.age", path.to_string_lossy()))
    }

    pub(crate) fn age_plain_output_path(path: &PathBuf) -> PathBuf {
        let mut out = path.clone();
        out.set_extension("");
        if out == *path {
            path.with_extension("decrypted")
        } else {
            out
        }
    }

    pub(crate) fn age_temp_decrypt_paths(
        path: &PathBuf,
        purpose: &str,
    ) -> io::Result<(PathBuf, PathBuf)> {
        // Holds decrypted plaintext: must be owner-only and unpredictable.
        let tmp_dir = crate::util::tmp::private_dir(&format!("sbrs_age_{purpose}_"))?;

        let plain_name = Self::age_plain_output_path(path)
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_else(|| "decrypted.bin".into());
        let tmp_path = tmp_dir.join(plain_name);
        Ok((tmp_dir, tmp_path))
    }

    pub(crate) fn is_delimited_text_file(path: &Path) -> bool {
        has_ext(path, &["csv", "tsv", "tab", "psv", "dsv", "ssv"])
    }

    pub(crate) fn is_sqlite_db_file(path: &Path) -> bool {
        has_ext(path, &["db", "sqlite", "sqlite3", "db3", "s3db", "sl3"])
    }

    pub(crate) fn is_binary_file(path: &Path) -> bool {
        let Ok(mut file) = crate::util::fsops::open_regular(path) else {
            return false;
        };
        let mut buf = [0u8; 8192];
        let Ok(n) = file.read(&mut buf) else {
            return false;
        };
        buf[..n].contains(&0u8)
    }

    pub(crate) fn has_zip_signature(path: &Path) -> bool {
        let mut file = match crate::util::fsops::open_regular(path) {
            Ok(file) => file,
            Err(_) => return false,
        };

        let mut magic = [0u8; 4];
        match file.read(&mut magic) {
            Ok(read) if read >= 4 => {
                magic == [0x50, 0x4B, 0x03, 0x04]
                    || magic == [0x50, 0x4B, 0x05, 0x06]
                    || magic == [0x50, 0x4B, 0x07, 0x08]
            }
            _ => false,
        }
    }
}

impl App {
    pub(crate) fn age_encrypt_file_interactive(
        input: &PathBuf,
        output: &PathBuf,
    ) -> Result<(), String> {
        crate::util::command::run_interactive(
            Command::new("age")
                .args(["-p", "-o"])
                .arg(output)
                .arg(input),
        )
    }

    pub(crate) fn age_decrypt_file_interactive(
        input: &PathBuf,
        output: &PathBuf,
    ) -> Result<(), String> {
        crate::util::command::run_interactive(
            Command::new("age")
                .args(["-d", "-o"])
                .arg(output)
                .arg(input),
        )
    }

    /// Run `convert` (age) from `input` to the new file `output`, which ends up
    /// with the permissions of `input` and is private until then; age itself
    /// would make a private file readable by everyone.
    fn age_convert_keeping_mode(
        input: &PathBuf,
        output: &PathBuf,
        convert: fn(&PathBuf, &PathBuf) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(output).map_err(|e| e.to_string())?;
        let result = convert(input, output);
        if result.is_ok() {
            if let Ok(meta) = fs::metadata(input) {
                let _ = fs::set_permissions(output, meta.permissions());
            }
        } else {
            let _ = fs::remove_file(output);
        }
        result
    }

    /// Converting a link would replace just the link and leave the file it
    /// points to as it was.
    fn refuse_age_on_link(&mut self, input: &Path) -> bool {
        let is_link = crate::util::classify::is_symlink(input);
        if is_link {
            self.set_status("this is a link: select the file it points to instead");
        }
        is_link
    }

    /// Take the note of a converted file along to its new name.
    fn carry_note_or_status(&mut self, old: &Path, new: &Path) {
        if let Err(e) = self.carry_note(old, new) {
            self.set_status(format!("converted, but its note was not kept: {e}"));
        }
    }

    pub(crate) fn protect_file_with_age(&mut self, input: &PathBuf) -> io::Result<()> {
        if self.refuse_age_on_link(input) {
            return Ok(());
        }
        let protected_path = Self::age_protected_output_path(input);
        if protected_path.exists() {
            self.set_status(format!(
                "protected target exists: {}",
                protected_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("target")
            ));
            return Ok(());
        }

        let result = {
            let _tui = tui::suspend(ResumeMode::Cleared)?;
            Self::age_convert_keeping_mode(
                input,
                &protected_path,
                Self::age_encrypt_file_interactive,
            )
        };

        match result {
            Ok(()) => {
                match fs::remove_file(input) {
                    Ok(()) => {
                        self.set_status("file protected with age password");
                        self.carry_note_or_status(input, &protected_path);
                    }
                    Err(e) => self.set_status(format!(
                        "encrypted copy created, but the UNPROTECTED original could not be removed: {e}"
                    )),
                }
                self.refresh_active_panel_entries_or_status();
                self.sync_inactive_panel_if_same_dir();
            }
            Err(e) => {
                self.set_status(format!("protect failed: {}", e));
            }
        }
        Ok(())
    }

    pub(crate) fn unprotect_file_with_age(&mut self, input: &PathBuf) -> io::Result<()> {
        if self.refuse_age_on_link(input) {
            return Ok(());
        }
        let plain_path = Self::age_plain_output_path(input);
        if plain_path.exists() {
            self.set_status(format!(
                "unprotect target exists: {}",
                plain_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("target")
            ));
            return Ok(());
        }

        let result = {
            let _tui = tui::suspend(ResumeMode::Cleared)?;
            Self::age_convert_keeping_mode(input, &plain_path, Self::age_decrypt_file_interactive)
        };

        match result {
            Ok(()) => {
                match fs::remove_file(input) {
                    Ok(()) => {
                        self.set_status("password protection removed");
                        self.carry_note_or_status(input, &plain_path);
                    }
                    Err(e) => self.set_status(format!(
                        "decrypted, but the .age file could not be removed: {e}"
                    )),
                }
                self.refresh_active_panel_entries_or_status();
                self.sync_inactive_panel_if_same_dir();
            }
            Err(e) => {
                self.set_status(format!("unprotect failed: {}", e));
            }
        }

        Ok(())
    }

    pub(crate) fn preview_age_file(&mut self, input: &PathBuf) -> io::Result<bool> {
        let (tmp_dir, tmp_path) = match Self::age_temp_decrypt_paths(input, "preview") {
            Ok(paths) => paths,
            Err(e) => {
                self.set_status(format!("failed to prepare temporary file: {e}"));
                return Ok(false);
            }
        };

        let _tui = tui::suspend(ResumeMode::Cleared)?;
        let decrypted = Self::age_decrypt_file_interactive(input, &tmp_path);

        // No `?` from here to the cleanup below: it would leave the decrypted
        // copy behind.
        let mut shown = false;
        if decrypted.is_ok() {
            if Self::is_image_file(&tmp_path) && self.integration_active("timg") {
                shown = Self::preview_single_image_with_tool(&tmp_path, "timg --loops=1");
            } else if Self::is_image_file(&tmp_path) && self.integration_active("viu") {
                shown = Self::preview_single_image_with_tool(&tmp_path, "viu");
            } else if Self::is_image_file(&tmp_path) && self.integration_active("chafa") {
                shown = Self::preview_single_image_with_tool(&tmp_path, "chafa");
            } else if Self::is_markdown_file(&tmp_path) && self.integration_active("glow") {
                let mut cmd = Command::new("glow");
                cmd.arg("-p");
                shown = crate::util::command::stdin_from_file(&mut cmd, &tmp_path)
                    .and_then(|cmd| cmd.status())
                    .map(|s| s.success())
                    .unwrap_or(false);
            } else if Self::is_mermaid_file(&tmp_path) && self.integration_active("mmdflux") {
                let mut cmd = Command::new("mmdflux");
                cmd.arg(&tmp_path);
                shown = crate::util::command::pipe_to_pager(cmd);
            } else if Self::is_html_file(&tmp_path) && self.integration_active("links") {
                shown = Command::new("links")
                    .arg(&tmp_path)
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
            } else if Self::is_json_file(&tmp_path) && self.integration_active("jnv") {
                shown = Self::preview_json_with_jnv(&tmp_path).is_ok();
            } else if Self::is_delimited_text_file(&tmp_path) && self.integration_active("csvlens")
            {
                shown = Command::new("csvlens")
                    .arg(&tmp_path)
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
            } else if Self::is_audio_file(&tmp_path) && self.integration_active("sox") {
                let mut child = if Self::integration_probe("play").0 {
                    Command::new("play")
                        .arg(&tmp_path)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                } else {
                    Command::new("sox")
                        .arg(&tmp_path)
                        .arg("-d")
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                };

                if let Ok(ref mut proc) = child {
                    println!("Playing decrypted audio: {}", input.display());
                    println!("Press q, Esc, or Left to stop playback.");
                    shown = tui::wait_child_or_stop_key(proc).is_ok();
                }
            } else if Self::is_cast_file(&tmp_path) && self.integration_active("asciinema") {
                shown = Self::preview_cast_with_asciinema(&tmp_path).is_ok();
            } else if Self::is_excel_file(&tmp_path) && self.integration_active("xleak") {
                shown = Command::new("xleak")
                    .arg("-i")
                    .arg(&tmp_path)
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
            } else if Self::is_docx_file(&tmp_path) && self.integration_active("doxx") {
                shown = Command::new("doxx")
                    .arg(&tmp_path)
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
            } else if Self::is_supported_archive(&tmp_path) {
                shown = self.preview_archive_contents(&tmp_path);
            } else if Self::is_pdf_file(&tmp_path) && self.integration_active("pdftotext") {
                let mut cmd = Command::new("pdftotext");
                cmd.args(["-layout", "-nopgbrk"]).arg(&tmp_path).arg("-");
                shown = crate::util::command::pipe_to_pager(cmd);
            } else if Self::is_binary_file(&tmp_path) && self.integration_active("hexyl") {
                let mut cmd = Command::new("hexyl");
                cmd.arg(&tmp_path);
                shown = crate::util::command::pipe_to_pager(cmd);
            } else if self.integration_active("bat") {
                let bat_cmd = Self::bat_tool().unwrap_or_else(|| "bat".to_string());
                shown = Command::new(bat_cmd)
                    .args(["--paging=always", "--style=full", "--color=always"])
                    .arg(&tmp_path)
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
            } else {
                shown = Command::new("less")
                    .arg("-R")
                    .arg(&tmp_path)
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
            }
        }

        drop(_tui);
        let _ = fs::remove_file(&tmp_path);
        let _ = fs::remove_dir_all(&tmp_dir);

        if let Err(e) = decrypted {
            self.set_status(format!("decrypt failed: {}", e));
            return Ok(false);
        }
        // The archive listing sets its own message.
        if !shown && !Self::is_supported_archive(&tmp_path) {
            self.set_status(format!(
                "failed to preview {}",
                crate::util::classify::display_name(input)
            ));
        }
        Ok(shown)
    }

    pub(crate) fn edit_age_file(&mut self, input: &PathBuf) -> io::Result<bool> {
        let (tmp_dir, tmp_path) = match Self::age_temp_decrypt_paths(input, "edit") {
            Ok(paths) => paths,
            Err(e) => {
                self.set_status(format!("failed to prepare temporary file: {e}"));
                return Ok(false);
            }
        };

        let _tui = tui::suspend_showing_cursor(ResumeMode::Plain)?;
        let decrypted = Self::age_decrypt_file_interactive(input, &tmp_path);
        if decrypted.is_err() {
            drop(_tui);
            let _ = fs::remove_file(&tmp_path);
            let _ = fs::remove_dir_all(&tmp_dir);
            self.set_status(format!(
                "decrypt failed: {}",
                decrypted.err().unwrap_or_default()
            ));
            return Ok(false);
        }

        let original = fs::read(&tmp_path);
        let edited =
            crate::util::command::run_interactive(crate::util::command::editor().arg(&tmp_path));
        // Decide by content, not by the editor's exit status: some editors exit
        // non-zero after a successful save.
        let unchanged =
            matches!((&original, fs::read(&tmp_path)), (Ok(old), Ok(new)) if *old == new);

        // Until the edits are safely encrypted, tmp_path is their only copy, so
        // a mistyped passphrase must not discard it.
        let saved = unchanged || Self::reencrypt_with_retry(&tmp_path, input);
        drop(_tui);

        if saved {
            let _ = fs::remove_file(&tmp_path);
            let _ = fs::remove_dir_all(&tmp_dir);
        }
        match edited {
            _ if !saved => self.set_status(format!(
                "NOT re-encrypted; your UNPROTECTED edits are in {}",
                tmp_path.display()
            )),
            Err(msg) => self.set_status(msg),
            Ok(()) if unchanged => self.set_status("no changes to protected file"),
            Ok(()) => self.set_status("protected file updated"),
        }
        self.refresh_active_panel_entries_or_status();
        self.sync_inactive_panel_if_same_dir();
        Ok(true)
    }

    /// Encrypt `plain` over `protected`, asking to retry on failure. Returns
    /// false once the user gives up. Runs on the suspended terminal.
    fn reencrypt_with_retry(plain: &PathBuf, protected: &Path) -> bool {
        loop {
            let Err(e) = Self::age_reencrypt(plain, protected) else {
                return true;
            };
            println!("\nRe-encryption failed: {e}");
            println!(
                "The original is unchanged. Your edits are in {}",
                plain.display()
            );
            print!("Press Enter to try again, or type q to leave them there: ");
            let _ = io::stdout().flush();
            let mut answer = String::new();
            match io::stdin().read_line(&mut answer) {
                Ok(n) if n > 0 && !answer.trim().eq_ignore_ascii_case("q") => {}
                _ => return false,
            }
        }
    }

    /// Encrypt `plain` to a temp file next to `protected`, then swap it in, so
    /// an interrupted run can't damage the existing file.
    fn age_reencrypt(plain: &PathBuf, protected: &Path) -> Result<(), String> {
        let target = fs::canonicalize(protected).map_err(|e| e.to_string())?;
        let permissions = fs::metadata(&target)
            .map_err(|e| e.to_string())?
            .permissions();
        let dir = target.parent().ok_or("file has no parent folder")?;
        let tmp = tempfile::Builder::new()
            .prefix(".sbrs_age_")
            .tempfile_in(dir)
            .map_err(|e| e.to_string())?
            .into_temp_path();
        Self::age_encrypt_file_interactive(plain, &tmp.to_path_buf())?;
        fs::set_permissions(&tmp, permissions).map_err(|e| e.to_string())?;
        tmp.persist(&target).map_err(|e| e.error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_base_name_drops_the_whole_suffix() {
        let base = |n: &str| App::archive_base_name(Path::new(n));
        assert_eq!(base("/x/app-1.2.tar.gz"), "app-1.2");
        assert_eq!(base("Фото.TAR.XZ"), "Фото");
        assert_eq!(base("a.b.zip"), "a.b");
        assert_eq!(base("plain"), "plain");
        assert_eq!(base(".tar.gz"), "extracted");
    }

    #[cfg(unix)]
    #[test]
    fn age_output_keeps_private_mode() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
        fs::write(&a, "x").unwrap();
        fs::set_permissions(&a, fs::Permissions::from_mode(0o640)).unwrap();
        let copy = |i: &PathBuf, o: &PathBuf| {
            assert_eq!(fs::metadata(o).unwrap().permissions().mode() & 0o777, 0o600);
            fs::write(o, fs::read(i).unwrap()).map_err(|e| e.to_string())
        };
        App::age_convert_keeping_mode(&a, &b, copy).unwrap();
        assert_eq!(
            fs::metadata(&b).unwrap().permissions().mode() & 0o777,
            0o640
        );
        // An existing file is never touched, a failed run leaves nothing.
        assert!(App::age_convert_keeping_mode(&a, &b, copy).is_err());
        assert!(b.exists());
        let c = tmp.path().join("c");
        assert!(App::age_convert_keeping_mode(&a, &c, |_, _| Err("no".into())).is_err());
        assert!(!c.exists());
    }
}
