//! The package managers that can install a missing integration.

use std::{env, path::PathBuf};

use super::{catalog, probe};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageManager {
    Homebrew,
    Cargo,
}

impl PackageManager {
    pub fn label(self) -> &'static str {
        match self {
            PackageManager::Homebrew => "Homebrew",
            PackageManager::Cargo => "Cargo",
        }
    }

    pub fn command(self) -> &'static str {
        match self {
            PackageManager::Homebrew => "brew",
            PackageManager::Cargo => "cargo",
        }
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
            PackageManager::Homebrew => Vec::new(),
            PackageManager::Cargo => env::var_os("CARGO_HOME")
                .map(PathBuf::from)
                .or_else(|| home.map(|home| home.join(".cargo")))
                .map(|cargo_home| cargo_home.join("bin/cargo"))
                .into_iter()
                .collect(),
        }
    }
}

/// A way to install one integration on this system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installer {
    pub manager: PackageManager,
    /// Path of the package manager.
    pub program: String,
    pub package: &'static str,
}

impl Installer {
    /// The arguments that install the package itself.
    fn install_args(&self) -> Vec<&'static str> {
        match self.manager {
            PackageManager::Homebrew => vec!["install", self.package],
            // The dependency versions the tool was released with.
            PackageManager::Cargo => vec!["install", "--locked", self.package],
        }
    }

    /// The command to show to the user.
    pub fn command_line(&self) -> String {
        format!(
            "{} {}",
            self.manager.command(),
            self.install_args().join(" ")
        )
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
    installers_with(key, PackageManager::find)
}

fn installers_with(
    key: &str,
    mut find: impl FnMut(PackageManager) -> Option<String>,
) -> Vec<Installer> {
    [
        (
            PackageManager::Homebrew,
            catalog::integration_brew_package(key),
        ),
        (PackageManager::Cargo, catalog::integration_crate(key)),
    ]
    .into_iter()
    .filter_map(|(manager, package)| {
        let package = package?;
        Some(Installer {
            manager,
            program: find(manager)?,
            package,
        })
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commands(key: &str, present: &[PackageManager]) -> Vec<String> {
        installers_with(key, |manager| {
            present
                .contains(&manager)
                .then(|| manager.command().to_string())
        })
        .iter()
        .map(Installer::command_line)
        .collect()
    }

    #[test]
    fn only_package_managers_that_are_present_and_have_the_tool_are_offered() {
        use PackageManager::{Cargo, Homebrew};
        let brew = "brew install git-delta".to_string();
        let cargo = "cargo install --locked git-delta".to_string();
        assert_eq!(
            commands("delta", &[Homebrew, Cargo]),
            [brew.clone(), cargo.clone()]
        );
        assert_eq!(commands("delta", &[Homebrew]), [brew]);
        assert_eq!(commands("delta", &[Cargo]), [cargo]);
        assert!(commands("delta", &[]).is_empty());
        // Not written in Rust.
        assert_eq!(commands("fzf", &[Homebrew, Cargo]), ["brew install fzf"]);
        assert!(commands("fzf", &[Cargo]).is_empty());
    }

    #[test]
    fn only_homebrew_needs_the_tap() {
        let steps = |manager| {
            Installer {
                manager,
                program: String::new(),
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
