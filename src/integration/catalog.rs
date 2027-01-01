#[derive(Clone)]
pub struct IntegrationSpec {
    pub key: &'static str,
    pub description: &'static str,
    pub category: &'static str,
    pub required: bool,
}

pub fn integration_catalog() -> Vec<IntegrationSpec> {
    vec![
        IntegrationSpec {
            key: "git",
            description: "branch & dirty status in header",
            category: "vcs",
            required: false,
        },
        IntegrationSpec {
            key: "less",
            description: "view files (Enter fallback)",
            category: "viewer",
            required: true,
        },
        IntegrationSpec {
            key: "$EDITOR",
            description: "edit files (e / F4)",
            category: "editor",
            required: true,
        },
        IntegrationSpec {
            key: "bat",
            description: "syntax-highlighted text (pane + Enter)",
            category: "viewer",
            required: false,
        },
        IntegrationSpec {
            key: "glow",
            description: "Markdown preview (pane + Enter)",
            category: "viewer",
            required: false,
        },
        IntegrationSpec {
            key: "mmdflux",
            description: "Mermaid diagram preview (pane + Enter, .mmd/.mermaid)",
            category: "viewer",
            required: false,
        },
        IntegrationSpec {
            key: "links",
            description: "HTML preview (pane + Enter)",
            category: "viewer",
            required: false,
        },
        IntegrationSpec {
            key: "pdftotext",
            description: "PDF text preview (pane + Enter)",
            category: "preview",
            required: false,
        },
        IntegrationSpec {
            key: "asciinema",
            description: "terminal recordings (.cast): text in pane, playback on Enter",
            category: "preview",
            required: false,
        },
        IntegrationSpec {
            key: "age",
            description: "password-protect/decrypt files (.age) with p/Enter/e",
            category: "security",
            required: false,
        },
        IntegrationSpec {
            key: "jnv",
            description: "interactive JSON preview on Enter",
            category: "preview",
            required: false,
        },
        IntegrationSpec {
            key: "csvlens",
            description: "interactive delimited preview (.csv/.tsv/.tab/.psv/.dsv/.ssv)",
            category: "preview",
            required: false,
        },
        IntegrationSpec {
            key: "sqlite3",
            description: "SQLite table/row preview (pane + Enter, .db/.sqlite/...)",
            category: "preview",
            required: false,
        },
        IntegrationSpec {
            key: "xleak",
            description: "Excel/ods spreadsheet viewer (pane + Enter, .xlsx/.xls/.ods)",
            category: "preview",
            required: false,
        },
        IntegrationSpec {
            key: "doxx",
            description: "Word document viewer (pane + Enter, .docx)",
            category: "preview",
            required: false,
        },
        IntegrationSpec {
            key: "delta",
            description: "colored .diff/.patch in pane, side-by-side compare (C)",
            category: "diff",
            required: false,
        },
        IntegrationSpec {
            key: "diffnav",
            description: "file-tree diff navigator for git diff preview (G)",
            category: "diff",
            required: false,
        },
        IntegrationSpec {
            key: "hexyl",
            description: "hex view for binary files (pane + Enter)",
            category: "preview",
            required: false,
        },
        IntegrationSpec {
            key: "hexedit",
            description: "hex edit for binary files (e / F4)",
            category: "editor",
            required: false,
        },
        IntegrationSpec {
            key: "vidir",
            description: "bulk rename when >1 marked (F2/r)",
            category: "rename",
            required: false,
        },
        IntegrationSpec {
            key: "zip",
            description: "create/extract archives (Z)",
            category: "archive",
            required: false,
        },
        IntegrationSpec {
            key: "tar",
            description: "extract tar/tar.gz/tar.xz/... archives",
            category: "archive",
            required: false,
        },
        IntegrationSpec {
            key: "7z",
            description: "extract .7z archives",
            category: "archive",
            required: false,
        },
        IntegrationSpec {
            key: "rar",
            description: "extract .rar archives",
            category: "archive",
            required: false,
        },
        IntegrationSpec {
            key: "fuse-zip",
            description: "browse zip-based archives as folders",
            category: "archive",
            required: false,
        },
        IntegrationSpec {
            key: "archivemount",
            description: "browse tar/zip archives as folders (Enter)",
            category: "archive",
            required: false,
        },
        IntegrationSpec {
            key: "sox",
            description: "play audio on Enter, tag info in pane (soxi)",
            category: "preview",
            required: false,
        },
        IntegrationSpec {
            key: "image-native",
            description: "native terminal image protocol preview (kitty/iterm2/sixel)",
            category: "preview",
            required: false,
        },
        IntegrationSpec {
            key: "timg",
            description: "image/video preview and open (preferred when installed)",
            category: "preview",
            required: false,
        },
        IntegrationSpec {
            key: "viu",
            description: "image preview on Enter (fallback)",
            category: "preview",
            required: false,
        },
        IntegrationSpec {
            key: "chafa",
            description: "image preview (pane + Enter, fallback for timg)",
            category: "preview",
            required: false,
        },
        IntegrationSpec {
            key: "resvg",
            description: "SVG preview and slideshow support (.svg)",
            category: "preview",
            required: false,
        },
        IntegrationSpec {
            key: "sshfs",
            description: "mount SSH hosts via S picker",
            category: "network",
            required: false,
        },
        IntegrationSpec {
            key: "rclone",
            description: "mount rclone remotes via S picker",
            category: "network",
            required: false,
        },
        IntegrationSpec {
            key: "wget",
            description: "download files from URL (w, preferred downloader)",
            category: "network",
            required: false,
        },
        IntegrationSpec {
            key: "curl",
            description: "download files from URL (w fallback, redirects supported)",
            category: "network",
            required: false,
        },
        IntegrationSpec {
            key: "tmux",
            description: "split shell + less preview (i), editor (E)",
            category: "terminal",
            required: false,
        },
        IntegrationSpec {
            key: "zellij",
            description: "split shell + preview/editor (i / E), tmux fallback",
            category: "terminal",
            required: false,
        },
        IntegrationSpec {
            key: "rg",
            description: "content search, fzf preview if avail (g)",
            category: "search",
            required: false,
        },
        IntegrationSpec {
            key: "fzf",
            description: "fuzzy file search (f)",
            category: "search",
            required: false,
        },
        IntegrationSpec {
            key: "wl-copy",
            description: "Wayland clipboard backend used by Ctrl+c full-path copy",
            category: "clipboard",
            required: false,
        },
        IntegrationSpec {
            key: "xclip",
            description: "X11 clipboard backend used by Ctrl+c full-path copy",
            category: "clipboard",
            required: false,
        },
        IntegrationSpec {
            key: "xsel",
            description: "X11 clipboard backend used by Ctrl+c full-path copy",
            category: "clipboard",
            required: false,
        },
        IntegrationSpec {
            key: "pbcopy",
            description: "macOS clipboard backend used by Ctrl+c full-path copy",
            category: "clipboard",
            required: false,
        },
    ]
}

pub fn integration_brew_package(key: &str) -> Option<&'static str> {
    brew_package(key, cfg!(target_os = "macos"))
}

/// The Debian and Ubuntu package that has the tool. Not all releases have all
/// of them.
pub fn integration_apt_package(key: &str) -> Option<&'static str> {
    match key {
        "7z" => Some("7zip"),
        "age" => Some("age"),
        "archivemount" => Some("archivemount"),
        "asciinema" => Some("asciinema"),
        "bat" => Some("bat"),
        "chafa" => Some("chafa"),
        "curl" => Some("curl"),
        "delta" => Some("git-delta"),
        "doxx" => Some("doxx"),
        "fuse-zip" => Some("fuse-zip"),
        "fzf" => Some("fzf"),
        "git" => Some("git"),
        "glow" => Some("glow"),
        "hexedit" => Some("hexedit"),
        "hexyl" => Some("hexyl"),
        "links" => Some("links"),
        "pdftotext" => Some("poppler-utils"),
        "rar" => Some("unrar"),
        "rclone" => Some("rclone"),
        "resvg" => Some("resvg"),
        "rg" => Some("ripgrep"),
        "sox" => Some("sox"),
        "sqlite3" => Some("sqlite3"),
        "sshfs" => Some("sshfs"),
        "tar" => Some("tar"),
        "timg" => Some("timg"),
        "tmux" => Some("tmux"),
        "vidir" => Some("moreutils"),
        "wget" => Some("wget"),
        "wl-copy" => Some("wl-clipboard"),
        "xclip" => Some("xclip"),
        "xleak" => Some("xleak"),
        "xsel" => Some("xsel"),
        "zellij" => Some("zellij"),
        "zip" => Some("zip"),
        _ => None,
    }
}

/// The crate on crates.io that has the tool. Crates named `age` and `timg`
/// exist too, but are a library and another program.
pub fn integration_crate(key: &str) -> Option<&'static str> {
    match key {
        "asciinema" => Some("asciinema"),
        "bat" => Some("bat"),
        "csvlens" => Some("csvlens"),
        "delta" => Some("git-delta"),
        "doxx" => Some("doxx"),
        "hexyl" => Some("hexyl"),
        "jnv" => Some("jnv"),
        "mmdflux" => Some("mmdflux"),
        "resvg" => Some("resvg"),
        "rg" => Some("ripgrep"),
        "viu" => Some("viu"),
        "xleak" => Some("xleak"),
        "zellij" => Some("zellij"),
        _ => None,
    }
}

/// Tools that need the macFUSE kernel extension on macOS.
pub fn needs_macfuse(key: &str) -> bool {
    matches!(key, "archivemount" | "fuse-zip" | "sshfs")
}

/// Homebrew's own FUSE tools are for Linux only; the macOS builds live in the
/// `gromgit/fuse` tap. `rar` in turn is a cask, which only macOS has.
fn brew_package(key: &str, macos: bool) -> Option<&'static str> {
    if macos {
        match key {
            "archivemount" => return Some("gromgit/fuse/archivemount-mac"),
            "fuse-zip" => return Some("gromgit/fuse/fuse-zip-mac"),
            "sshfs" => return Some("gromgit/fuse/sshfs-mac"),
            "rar" => return Some("rar"),
            _ => {}
        }
    }
    match key {
        "__all_optional__" | "$EDITOR" | "less" | "pbcopy" | "image-native" => None,
        "git" => Some("git"),
        "bat" => Some("bat"),
        "glow" => Some("glow"),
        "mmdflux" => Some("kevinswiber/mmdflux/mmdflux"),
        "links" => Some("links"),
        "7z" => Some("p7zip"),
        "zip" => Some("zip"),
        "tar" => Some("gnu-tar"),
        "asciinema" => Some("asciinema"),
        "age" => Some("age"),
        "jnv" => Some("jnv"),
        "csvlens" => Some("csvlens"),
        "sqlite3" => Some("sqlite"),
        "delta" => Some("git-delta"),
        "diffnav" => Some("dlvhdr/formulae/diffnav"),
        "xleak" => Some("bgreenwell/tap/xleak"),
        "doxx" => Some("doxx"),
        "hexyl" => Some("hexyl"),
        "hexedit" => Some("hexedit"),
        "vidir" => Some("moreutils"),
        "fuse-zip" => Some("fuse-zip"),
        "archivemount" => Some("archivemount"),
        "sox" => Some("sox"),
        "timg" => Some("timg"),
        "viu" => Some("viu"),
        "chafa" => Some("chafa"),
        "resvg" => Some("resvg"),
        "sshfs" => Some("sshfs"),
        "rclone" => Some("rclone"),
        "wget" => Some("wget"),
        "curl" => Some("curl"),
        "tmux" => Some("tmux"),
        "zellij" => Some("zellij"),
        "rg" => Some("ripgrep"),
        "fzf" => Some("fzf"),
        "wl-copy" => Some("wl-clipboard"),
        "xclip" => Some("xclip"),
        "xsel" => Some("xsel"),
        "pdftotext" => Some("poppler"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuse_tools_come_from_the_macos_tap_on_macos_only() {
        for key in ["sshfs", "fuse-zip", "archivemount"] {
            assert_eq!(
                brew_package(key, true),
                Some(format!("gromgit/fuse/{key}-mac").as_str())
            );
            assert_eq!(brew_package(key, false), Some(key));
            assert!(needs_macfuse(key));
        }
        assert_eq!(brew_package("rar", true), Some("rar"));
        assert_eq!(brew_package("rar", false), None);
        assert_eq!(brew_package("bat", true), brew_package("bat", false));
        assert!(!needs_macfuse("bat"));
    }

    #[test]
    fn tools_with_a_crate_are_in_the_catalog_and_in_homebrew() {
        let with_crate: Vec<_> = integration_catalog()
            .into_iter()
            .filter(|spec| integration_crate(spec.key).is_some())
            .collect();
        assert_eq!(with_crate.len(), 13);
        let apt = |spec: &&IntegrationSpec| integration_apt_package(spec.key).is_some();
        assert_eq!(integration_catalog().iter().filter(apt).count(), 35);
        // The setup guidance and its dialog count on a Homebrew package.
        for spec in with_crate {
            assert!(brew_package(spec.key, true).is_some(), "{}", spec.key);
            assert!(brew_package(spec.key, false).is_some(), "{}", spec.key);
        }
        for key in ["age", "timg"] {
            assert_eq!(integration_crate(key), None);
        }
    }
}
