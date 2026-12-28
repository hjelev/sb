use std::collections::VecDeque;
use std::{
    env, fs,
    io::{self, Stdout},
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

use crossterm::{
    cursor::MoveTo,
    event::{self, Event, KeyCode, KeyEvent, KeyModifiers},
    execute,
    terminal::{Clear as TermClear, ClearType},
};
use ratatui::prelude::*;

use crate::{App, AppMode, DualPanelSide, InternalSearchScope, RemoteEntry};

mod browsing;
mod internal_search;
mod key_dispatch_body;
mod ssh_picker;

pub(crate) use browsing::pump_plugins;
use browsing::*;
use internal_search::*;
use ssh_picker::*;

pub(crate) enum KeyDispatchOutcome {
    Ok,
    Quit,
    ContinueLoop,
}

pub(crate) fn handle_app_key_event(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    app: &mut App,
    key: KeyEvent,
    deferred: &mut VecDeque<Event>,
) -> io::Result<KeyDispatchOutcome> {
    key_dispatch_body::handle_app_key_event_body(terminal, app, key, deferred)
}
