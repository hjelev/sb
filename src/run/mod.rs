//! Main TUI event loop (extracted from main.rs).

mod column_headers;
mod footer_shortcuts;
mod key_dispatch;
mod render_footer;
mod render_header;
mod render_overlays;
mod render_overlays_secondary;
use render_overlays_secondary::*;
mod render_places;
mod render_row;
mod render_scrollbar;
mod render_table;
use render_scrollbar::*;
#[cfg(test)]
mod render_tests;
mod render_types;
mod render_util;
mod run_loop_body;

use column_headers::*;
use footer_shortcuts::*;
use render_footer::*;
use render_header::*;
use render_overlays::*;
use render_places::*;
use render_row::*;
use render_table::*;
use render_types::*;
use render_util::*;

use std::{
    collections::VecDeque,
    env,
    io::{self, Stdout},
    time::Duration,
};

use crossterm::{
    cursor::SetCursorStyle,
    event::{self, Event, KeyEvent},
    execute,
};
use ratatui::{prelude::*, widgets::*};
use unicode_width::UnicodeWidthStr;

use crate::{App, AppMode, InternalSearchResult, InternalSearchScope, RemoteEntry, ui};

pub(crate) fn run_tui(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    app: &mut App,
) -> io::Result<()> {
    run_loop_body::run_tui_body(terminal, app)
}
