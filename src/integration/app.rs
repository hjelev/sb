use std::{
    io::{self, Write},
    process::Command,
};

use crate::util::command::status_ignoring_sigint;
use crate::util::tui::{self, ResumeMode};
use crate::{App, AppMode, ArchiveKind, integration};

use super::{
    catalog,
    installer::{self, PackageManager},
    probe,
    rows::IntegrationRow,
};

fn wait_for_enter() {
    println!("\nPress Enter to return to shell buddy...");
    let _ = io::stdout().flush();
    let mut line = String::new();
    let _ = io::stdin().read_line(&mut line);
}

impl App {
    pub(crate) fn integration_catalog() -> Vec<catalog::IntegrationSpec> {
        catalog::integration_catalog()
    }

    pub(crate) fn clear_integration_install_prompt(&mut self) {
        self.integration.install_key = None;
        self.integration.installers.clear();
    }

    pub(crate) fn begin_integration_install_prompt_for_selected(&mut self) {
        if self.integration.rows_cache.is_empty() {
            self.set_status("no integration selected");
            return;
        }

        let Some(row) = self
            .integration
            .rows_cache
            .get(self.integration.selected)
            .cloned()
        else {
            self.set_status("invalid integration selection");
            return;
        };

        if row.key == "__all_optional__" {
            self.set_status("select a specific integration to install");
            return;
        }

        if row.required {
            self.set_status("required integration cannot be installed from here");
            return;
        }

        if row.available {
            self.set_status(format!("{} is already available", row.label));
            return;
        }

        let installers = installer::installers(&row.key);
        // Without any, the dialog leads to how to set up Homebrew.
        if installers.is_empty() && catalog::integration_brew_package(&row.key).is_none() {
            self.set_status(format!("no package known for {}", row.label));
            return;
        }

        self.integration.installers = installers;
        self.integration.install_key = Some(row.key);
        self.mode = AppMode::ConfirmIntegrationInstall;
        self.set_status("confirm integration install");
    }

    /// The keys and names of the package managers the open install dialog lets
    /// the user choose from; none if there is no choice.
    pub(crate) fn installer_choices(&self) -> Vec<(&'static str, &'static str)> {
        let installers = &self.integration.installers;
        if self.mode != AppMode::ConfirmIntegrationInstall || installers.len() < 2 {
            return Vec::new();
        }
        installers
            .iter()
            .map(|i| (i.manager.key(), i.manager.label()))
            .collect()
    }

    fn show_installer_setup_guidance(&mut self, key: &str) -> io::Result<()> {
        let _tui = tui::suspend(ResumeMode::Cleared)?;

        println!("Homebrew was not found on this system.");
        println!();
        println!("Install Homebrew first, then retry from Integrations:");
        println!(
            "  /bin/bash -c \"$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)\""
        );
        println!();
        println!("After install, verify with: brew --version");
        if catalog::integration_crate(key).is_some() {
            println!();
            println!("'{key}' can also be installed with Cargo, which comes with Rust:");
            println!("  https://rustup.rs");
        }
        wait_for_enter();
        Ok(())
    }

    /// Install the pending integration with `manager`, or with the preferred
    /// package manager if `None`.
    pub(crate) fn confirm_integration_install(
        &mut self,
        manager: Option<PackageManager>,
    ) -> io::Result<()> {
        let Some(key) = self.integration.install_key.clone() else {
            self.mode = AppMode::Integrations;
            self.set_status("no pending integration install");
            return Ok(());
        };

        let installer = self
            .integration
            .installers
            .iter()
            .find(|i| manager.is_none_or(|manager| i.manager == manager))
            .cloned();
        let Some(installer) = installer else {
            self.show_installer_setup_guidance(&key)?;
            self.mode = AppMode::Integrations;
            self.clear_integration_install_prompt();
            self.refresh_integration_rows_cache();
            self.set_status("brew not found; setup instructions shown");
            return Ok(());
        };
        let command = installer.manager.command();

        let _tui = tui::suspend(ResumeMode::Cleared)?;

        println!(
            "Installing integration '{}' with {}",
            key,
            installer.manager.label()
        );

        let mut failed_step: Option<String> = None;
        for step in installer.steps(&key) {
            let pretty = step.join(" ");
            println!("$ {} {}", installer.runner.join(" "), pretty);
            // Ctrl+C stops the install, which may be a long build, but not sb.
            let status = status_ignoring_sigint(
                Command::new(&installer.runner[0])
                    .args(&installer.runner[1..])
                    .args(&step),
            );

            match &status {
                Ok(s) => {
                    if let Some(code) = s.code() {
                        println!("\n[exit code: {}]", code);
                    } else {
                        println!("\n[process terminated by signal]");
                    }
                    if !s.success() {
                        failed_step = Some(pretty);
                        break;
                    }
                }
                Err(e) => {
                    println!("\n[failed to execute {}: {}]", command, e);
                    failed_step = Some(pretty);
                    break;
                }
            }
        }

        wait_for_enter();
        drop(_tui);

        probe::invalidate_probe_cache();
        match failed_step {
            None => {
                self.set_integration_enabled(&key, true);
                let package = installer.package;
                if Self::integration_availability_and_detail(&key).0 {
                    self.set_status(format!("installed {package} with {command}"));
                } else {
                    self.set_status(format!(
                        "installed {package} with {command}, but {key} is not in your PATH"
                    ));
                }
            }
            Some(step) => {
                self.set_status(format!("{command} {step} failed"));
            }
        }

        self.refresh_integration_rows_cache();
        self.mode = AppMode::Integrations;
        self.clear_integration_install_prompt();
        Ok(())
    }

    pub(crate) fn integration_probe(cmd: &str) -> (bool, String) {
        probe::integration_probe(cmd)
    }

    /// Re-probe tools on the next check (picks up installs made outside sb).
    pub(crate) fn invalidate_integration_probes() {
        probe::invalidate_probe_cache();
    }

    pub(crate) fn integration_availability_and_detail(key: &str) -> (bool, String) {
        probe::integration_availability_and_detail(key)
    }

    pub(crate) fn integration_support_and_detail(key: &str) -> (bool, bool, String) {
        probe::integration_support_and_detail(key)
    }

    pub(crate) fn terminal_image_protocol() -> (probe::TerminalImageProtocol, &'static str) {
        probe::terminal_image_protocol()
    }

    /// Pixel protocol for images inside the preview pane; `Unsupported` when
    /// the terminal has none or "image-native" is switched off, in which case
    /// images are drawn as block characters.
    pub(crate) fn pane_image_protocol(&self) -> probe::TerminalImageProtocol {
        if self.integration_enabled("image-native") {
            Self::terminal_image_protocol().0
        } else {
            probe::TerminalImageProtocol::Unsupported
        }
    }

    /// Cached previews were built with the previous set of tools: rebuild them.
    fn invalidate_previews(&mut self) {
        self.preview.cache.clear();
        self.preview.target_path = None;
    }

    pub(crate) fn integration_enabled(&self, key: &str) -> bool {
        if Self::integration_catalog()
            .iter()
            .any(|s| s.key == key && s.required)
        {
            true
        } else {
            self.integration.overrides.get(key).copied().unwrap_or(true)
        }
    }

    pub(crate) fn integration_active(&self, key: &str) -> bool {
        let (available, _) = Self::integration_availability_and_detail(key);
        self.integration_enabled(key) && available
    }

    pub(crate) fn set_integration_enabled(&mut self, key: &str, enabled: bool) {
        if Self::integration_catalog()
            .iter()
            .any(|s| s.key == key && s.required)
        {
            return;
        }
        self.integration.overrides.insert(key.to_string(), enabled);
        self.invalidate_previews();
    }

    pub(crate) fn set_all_optional_integrations(&mut self, enabled: bool) {
        for spec in Self::integration_catalog().iter().filter(|s| !s.required) {
            let (available, partially_supported, _) =
                Self::integration_support_and_detail(spec.key);
            if !available && !partially_supported {
                continue;
            }
            self.integration
                .overrides
                .insert(spec.key.to_string(), enabled);
        }
        self.invalidate_previews();
    }

    pub(crate) fn all_optional_integrations_enabled(&self) -> bool {
        Self::integration_catalog()
            .iter()
            .filter(|s| !s.required)
            .all(|s| self.integration_enabled(s.key))
    }

    pub(crate) fn integration_rows(&self) -> Vec<IntegrationRow> {
        integration::rows::build_integration_rows(
            self.all_optional_integrations_enabled(),
            Self::integration_catalog(),
            |key| self.integration_enabled(key),
            |key| {
                let (available, partially_supported, _) = Self::integration_support_and_detail(key);
                (available, partially_supported)
            },
        )
    }

    pub(crate) fn refresh_integration_rows_cache(&mut self) {
        let mut rows = self.integration_rows();
        let query = self.integration.search_query.trim().to_lowercase();
        if !query.is_empty() {
            rows.retain(|row| {
                row.key != "__all_optional__"
                    && (row.label.to_lowercase().contains(&query)
                        || row.category.to_lowercase().contains(&query)
                        || row.description.to_lowercase().contains(&query))
            });
        }
        self.integration.rows_cache = rows;
        let len = self.integration.rows_cache.len();
        if len == 0 {
            self.integration.selected = 0;
        } else if self.integration.selected >= len {
            self.integration.selected = len - 1;
        }
    }

    pub(crate) fn reset_integration_search(&mut self) {
        self.integration.search_active = false;
        self.integration.search_query.clear();
    }

    pub(crate) fn seven_zip_tool() -> Option<String> {
        probe::seven_zip_tool()
    }

    pub(crate) fn rar_tool() -> Option<String> {
        probe::rar_tool()
    }

    pub(crate) fn bat_tool() -> Option<String> {
        probe::bat_tool()
    }

    pub(crate) fn can_extract_archive(&self, path: &std::path::Path) -> bool {
        match Self::archive_kind(path) {
            Some(ArchiveKind::Zip) => {
                self.integration_enabled("zip") && Self::integration_probe("unzip").0
            }
            Some(ArchiveKind::Tar) => self.integration_active("tar"),
            Some(ArchiveKind::SevenZip) => {
                self.integration_enabled("7z") && Self::seven_zip_tool().is_some()
            }
            Some(ArchiveKind::Rar) => self.integration_enabled("rar") && Self::rar_tool().is_some(),
            None => false,
        }
    }
}
