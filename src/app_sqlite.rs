use std::{
    io,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::AtomicBool,
    time::Duration,
};

use crate::util::background::{pump_once, spawn_worker};
use crate::util::command::{CaptureLimits, output_with_limits};
use crate::{App, AppMode};

/// What a worker read for the database overlay.
pub(crate) struct DbPreviewData {
    /// The tables, if it had to look them up.
    tables: Option<Vec<String>>,
    rows: io::Result<Vec<String>>,
}

/// Runs a query with a time limit: a costly view, or a database locked by
/// another process, must not block the caller for good.
fn run_sqlite(cmd: Command, cancel: Option<&AtomicBool>) -> io::Result<Output> {
    output_with_limits(
        cmd,
        CaptureLimits {
            timeout: Duration::from_secs(10),
            cancel,
            ..CaptureLimits::default()
        },
    )
}

impl App {
    pub(crate) fn sqlite_quote_ident(name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }

    pub(crate) fn sqlite_query_rows(
        path: &PathBuf,
        sql: &str,
        with_header: bool,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<Vec<Vec<String>>> {
        let mut cmd = Command::new("sqlite3");
        cmd.args([
            "-readonly",
            "-batch",
            "-separator",
            "\x1f",
            "-nullvalue",
            "NULL",
        ]);
        if with_header {
            cmd.arg("-header");
        } else {
            cmd.arg("-noheader");
        }
        cmd.arg(path);
        cmd.arg(sql);
        let out = run_sqlite(cmd, cancel)?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let msg = if stderr.is_empty() {
                "sqlite3 query failed".to_string()
            } else {
                format!("sqlite3 query failed: {}", stderr)
            };
            return Err(io::Error::other(msg));
        }

        let stdout = String::from_utf8_lossy(&out.stdout);
        let rows = stdout
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                line.split('\x1f')
                    .map(|s| s.to_string())
                    .collect::<Vec<String>>()
            })
            .collect::<Vec<Vec<String>>>();
        Ok(rows)
    }

    pub(crate) fn sqlite_query_box_lines(
        path: &PathBuf,
        sql: &str,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<Vec<String>> {
        let mut cmd = Command::new("sqlite3");
        cmd.args(["-readonly", "-batch", "-header", "-box"])
            .arg(path)
            .arg(sql);
        let out = run_sqlite(cmd, cancel)?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let msg = if stderr.is_empty() {
                "sqlite3 query failed".to_string()
            } else {
                format!("sqlite3 query failed: {}", stderr)
            };
            return Err(io::Error::other(msg));
        }

        let stdout = String::from_utf8_lossy(&out.stdout);
        Ok(stdout.lines().map(|line| line.to_string()).collect())
    }

    pub(crate) fn sqlite_list_tables(
        path: &PathBuf,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<Vec<String>> {
        let rows = Self::sqlite_query_rows(
            path,
            "SELECT name FROM sqlite_master WHERE type IN ('table','view') AND name NOT LIKE 'sqlite_%' ORDER BY name;",
            false,
            cancel,
        )?;
        let mut tables = rows
            .into_iter()
            .filter_map(|row| row.first().cloned())
            .filter(|name| !name.trim().is_empty())
            .collect::<Vec<String>>();
        tables.sort();
        tables.dedup();
        Ok(tables)
    }

    /// Table list plus a sample of the first table's rows, rendered for the
    /// preview pane; None when sqlite3 can't read the file (e.g. a non-sqlite
    /// `.db`) so the caller falls back to the binary preview.
    pub(crate) fn render_sqlite_preview_lines(
        path: &PathBuf,
        cancel: &AtomicBool,
    ) -> Option<Vec<String>> {
        let tables = Self::sqlite_list_tables(path, Some(cancel)).ok()?;
        if tables.is_empty() {
            return Some(vec!["[sqlite database: no tables]".to_string()]);
        }
        let mut lines = vec![
            format!("[sqlite database: {} tables]", tables.len()),
            String::new(),
        ];
        for table in tables.iter().take(50) {
            lines.push(format!("  {}", table));
        }
        if tables.len() > 50 {
            lines.push(format!("  … and {} more", tables.len() - 50));
        }
        if let Some(first) = tables.first() {
            let sql = format!(
                "SELECT * FROM {} LIMIT 20;",
                Self::sqlite_quote_ident(first)
            );
            if let Ok(rows) = Self::sqlite_query_box_lines(path, &sql, Some(cancel)) {
                lines.push(String::new());
                lines.push(format!("{} — first rows:", first));
                lines.extend(rows.into_iter().take(60));
            }
        }
        Some(lines)
    }

    /// Load the rows of the selected table, and first the list of tables if it
    /// is not known yet, on a worker thread: a query may take its full time limit.
    pub(crate) fn refresh_sqlite_preview_rows(&mut self) {
        let db = &mut self.db_preview;
        db.output_lines.clear();
        db.error = None;
        let Some(path) = db.path.clone() else {
            return;
        };
        let selected = db.tables.get(db.selected).cloned();
        let limit = db.row_limit;
        let id = db.job.next_scan_id();
        let cancel = db.job.renew_cancel();
        db.job.rx = Some(spawn_worker(move |tx| {
            let load = || -> io::Result<DbPreviewData> {
                let (table, tables) = match selected {
                    Some(table) => (table, None),
                    None => {
                        let tables = App::sqlite_list_tables(&path, Some(&cancel))?;
                        let first = tables.first().cloned().ok_or_else(|| {
                            io::Error::other("No tables/views found in this database")
                        })?;
                        (first, Some(tables))
                    }
                };
                let sql = format!(
                    "SELECT * FROM {} LIMIT {limit};",
                    App::sqlite_quote_ident(&table)
                );
                // The tables are of use even if the rows can't be read.
                let rows = App::sqlite_query_box_lines(&path, &sql, Some(&cancel));
                Ok(DbPreviewData { tables, rows })
            };
            let _ = tx.send((id, load()));
        }));
    }

    pub(crate) fn pump_sqlite_preview(&mut self) {
        let db = &mut self.db_preview;
        let Some((id, data)) = pump_once(&mut db.job.rx) else {
            return;
        };
        if !db.job.is_current(id) {
            return;
        }
        let rows = data.and_then(|data| {
            if let Some(tables) = data.tables {
                db.tables = tables;
            }
            data.rows
        });
        match rows {
            Ok(lines) => db.output_lines = lines,
            Err(e) => db.error = Some(e.to_string()),
        }
    }

    pub(crate) fn begin_sqlite_preview(&mut self, db_path: PathBuf) {
        self.db_preview.path = Some(db_path);
        self.db_preview.tables.clear();
        self.db_preview.selected = 0;
        self.refresh_sqlite_preview_rows();
        self.mode = AppMode::DbPreview;
    }

    pub(crate) fn close_sqlite_preview(&mut self) {
        self.db_preview.job.abort_cancel();
        self.db_preview.job.clear_rx();
        self.mode = AppMode::Browsing;
    }

    pub(crate) fn switch_sqlite_preview_table(&mut self, delta: isize) {
        if self.db_preview.tables.is_empty() {
            return;
        }
        let last = self.db_preview.tables.len().saturating_sub(1) as isize;
        let next = (self.db_preview.selected as isize + delta).clamp(0, last) as usize;
        if next != self.db_preview.selected {
            self.db_preview.selected = next;
            self.refresh_sqlite_preview_rows();
        }
    }
}
