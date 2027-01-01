//! The package managers that can install a missing integration.

use std::{
    env,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use super::{catalog, probe};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageManager {
    Homebrew,
    Apt,
    Cargo,
}

impl PackageManager {
    pub fn label(self) -> &'static str {
        match self {
            PackageManager::Homebrew => "Homebrew",
            PackageManager::Apt => "apt",
            PackageManager::Cargo => "Cargo",
        }
    }

    pub fn command(self) -> &'static str {
        match self {
            PackageManager::Homebrew => "brew",
            PackageManager::Apt => "apt-get",
            PackageManager::Cargo => "cargo",
        }
    }

    /// What picks it in the install dialog.
    pub fn key(self) -> &'static str {
        match self {
            PackageManager::Homebrew => "b",
            PackageManager::Apt => "a",
            PackageManager::Cargo => "c",
        }
    }

    /// How to run it to install `package`, if this system can.
    fn runner(self, package: &str) -> Option<Vec<String>> {
        if self != PackageManager::Apt {
            return Some(vec![self.find()?]);
        }
        // macOS once had another program called `apt`.
        if !cfg!(target_os = "linux") {
            return None;
        }
        let apt = self.find()?;
        let runner = if is_root() {
            vec![apt]
        } else {
            let (true, sudo) = probe::integration_probe("sudo") else {
                return None;
            };
            vec![sudo, apt]
        };
        apt_has(package).then_some(runner)
    }

    /// Path of the program, also when its folder is not in `PATH`.
    fn find(self) -> Option<String> {
        if let (true, path) = probe::integration_probe(self.command()) {
            return Some(path);
        }
        self.usual_paths()
            .into_iter()
            .find(|path| path.exists())
            .map(|path| path.to_string_lossy().into_owned())
    }

    fn usual_paths(self) -> Vec<PathBuf> {
        let home = env::var_os("HOME").map(PathBuf::from);
        match self {
            PackageManager::Homebrew if cfg!(target_os = "macos") => vec![
                PathBuf::from("/opt/homebrew/bin/brew"),
                PathBuf::from("/usr/local/bin/brew"),
            ],
            PackageManager::Homebrew if cfg!(target_os = "linux") => {
                let mut paths = vec![PathBuf::from("/home/linuxbrew/.linuxbrew/bin/brew")];
                paths.extend(home.map(|home| home.join(".linuxbrew/bin/brew")));
                paths
            }
            PackageManager::Homebrew | PackageManager::Apt => Vec::new(),
            PackageManager::Cargo => env::var_os("CARGO_HOME")
                .map(PathBuf::from)
                .or_else(|| home.map(|home| home.join(".cargo")))
                .map(|cargo_home| cargo_home.join("bin/cargo"))
                .into_iter()
                .collect(),
        }
    }
}

#[cfg(unix)]
fn is_root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

#[cfg(not(unix))]
fn is_root() -> bool {
    false
}

/// Whether the package sources of this system have `package`: that depends on
/// the distribution, its release and the components switched on.
fn apt_has(package: &str) -> bool {
    Command::new("apt-cache")
        .args(["policy", package])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|out| has_candidate(&String::from_utf8_lossy(&out.stdout)))
}

/// `apt-cache policy` prints nothing for an unknown package, and `(none)` for
/// one that other packages merely mention.
fn has_candidate(policy: &str) -> bool {
    policy
        .lines()
        .filter_map(|line| line.trim().strip_prefix("Candidate:"))
        .any(|version| version.trim() != "(none)")
}

/// A way to install one integration on this system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installer {
    pub manager: PackageManager,
    /// The package manager, with `sudo` before it if it needs that.
    pub runner: Vec<String>,
    pub package: &'static str,
}

impl Installer {
    /// The arguments that install the package itself.
    fn install_args(&self) -> Vec<&'static str> {
        match self.manager {
            PackageManager::Homebrew | PackageManager::Apt => vec!["install", self.package],
            // The dependency versions the tool was released with.
            PackageManager::Cargo => vec!["install", "--locked", self.package],
        }
    }

    /// The command to show to the user.
    pub fn command_line(&self) -> String {
        let mut words: Vec<&str> = self
            .runner
            .iter()
            .map(|program| {
                let name = Path::new(program).file_name();
                name.and_then(|name| name.to_str()).unwrap_or(program)
            })
            .collect();
        words.extend(self.install_args());
        words.join(" ")
    }

    /// Arguments of each run of the package manager that installing `key` takes.
    pub fn steps(&self, key: &str) -> Vec<Vec<&'static str>> {
        let mut steps = Vec::new();
        if self.manager == PackageManager::Homebrew {
            if cfg!(target_os = "macos") && catalog::needs_macfuse(key) {
                steps.push(vec!["install", "--cask", "macfuse"]);
            }
            if key == "mmdflux" {
                steps.push(vec!["tap", "kevinswiber/mmdflux"]);
            }
        }
        steps.push(self.install_args());
        steps
    }
}

/// The ways to install `key` with the package managers of this system, the
/// preferred one first.
pub fn installers(key: &str) -> Vec<Installer> {
    installers_with(key, PackageManager::runner)
}

fn installers_with(
    key: &str,
    mut runner: impl FnMut(PackageManager, &str) -> Option<Vec<String>>,
) -> Vec<Installer> {
    [
        (
            PackageManager::Homebrew,
            catalog::integration_brew_package(key),
        ),
        (PackageManager::Apt, catalog::integration_apt_package(key)),
        (PackageManager::Cargo, catalog::integration_crate(key)),
    ]
    .into_iter()
    .filter_map(|(manager, package)| {
        let package = package?;
        Some(Installer {
            manager,
            runner: runner(manager, package)?,
            package,
        })
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commands(key: &str, present: &[PackageManager]) -> Vec<String> {
        installers_with(key, |manager, _| {
            let runner = match manager {
                PackageManager::Apt => vec!["/usr/bin/sudo", "/usr/bin/apt-get"],
                _ => vec![manager.command()],
            };
            present
                .contains(&manager)
                .then(|| runner.into_iter().map(String::from).collect())
        })
        .iter()
        .map(Installer::command_line)
        .collect()
    }

    #[test]
    fn only_package_managers_that_are_present_and_have_the_tool_are_offered() {
        use PackageManager::{Apt, Cargo, Homebrew};
        let brew = "brew install git-delta".to_string();
        let cargo = "cargo install --locked git-delta".to_string();
        assert_eq!(
            commands("delta", &[Homebrew, Cargo]),
            [brew.clone(), cargo.clone()]
        );
        assert_eq!(commands("delta", &[Homebrew]), [brew]);
        assert_eq!(commands("delta", &[Cargo]), [cargo]);
        assert!(commands("delta", &[]).is_empty());
        assert_eq!(
            commands("pdftotext", &[Homebrew, Apt, Cargo]),
            ["brew install poppler", "sudo apt-get install poppler-utils"]
        );
        // Not in Debian.
        assert!(commands("mmdflux", &[Apt]).is_empty());
        // Not written in Rust.
        assert_eq!(commands("fzf", &[Homebrew, Cargo]), ["brew install fzf"]);
        assert!(commands("fzf", &[Cargo]).is_empty());
    }

    #[test]
    fn apt_only_offers_what_its_sources_have() {
        let known = "bat:\n  Installed: (none)\n  Candidate: 0.26.1+ds-1\n  Version table:\n";
        assert!(has_candidate(known));
        assert!(!has_candidate("p7zip-full:\n  Candidate: (none)\n"));
        assert!(!has_candidate(""));
    }

    #[test]
    fn only_homebrew_needs_the_tap() {
        let steps = |manager| {
            Installer {
                manager,
                runner: Vec::new(),
                package: "mmdflux",
            }
            .steps("mmdflux")
        };
        assert_eq!(steps(PackageManager::Homebrew).len(), 2);
        assert_eq!(
            steps(PackageManager::Cargo),
            [["install", "--locked", "mmdflux"]]
        );
    }
}
