//! AI-generated git commit messages.
//!
//! Generates a one-line commit message from the working-tree diff via an
//! OpenAI-compatible chat-completions endpoint (Groq or GitHub Models). The
//! request runs on a background worker thread (see [`crate::util::background`])
//! and the result is delivered back over an `mpsc` channel, polled each frame by
//! [`App::pump_ai_commit`].

use std::time::{Duration, Instant};

use crate::util::background::{pump_once, spawn_worker};
use crate::{AiCommitMsg, AiKeyCheckMsg, AiKeyStatus, App, AppMode};

/// The rows of the Settings panel that are about the AI; they come first.
pub(crate) const AI_SETTINGS_ROWS: usize = 4;

/// Wait this long after the last keystroke before validating the API key, so a
/// pasted or typed key is only tested once the user pauses.
const KEY_CHECK_DEBOUNCE: Duration = Duration::from_millis(600);

/// Cap on a single key-validation request so a stalled connection can't leak a
/// worker thread indefinitely.
const KEY_CHECK_TIMEOUT: Duration = Duration::from_secs(15);

/// Cap on a full generation request (commit message, organize plan) for the
/// same reason — `ureq` has no default timeout, so without one a stalled
/// connection would leave the UI on "generating..." forever.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// A supported AI provider: its endpoint, default model, and the env var that
/// holds the API key when one is not set in the persisted config.
pub(crate) struct AiProvider {
    pub key: &'static str,
    pub label: &'static str,
    pub endpoint: &'static str,
    pub default_model: &'static str,
    pub env_var: &'static str,
}

pub(crate) const AI_PROVIDERS: &[AiProvider] = &[
    AiProvider {
        key: "groq",
        label: "Groq",
        endpoint: "https://api.groq.com/openai/v1/chat/completions",
        default_model: "openai/gpt-oss-120b",
        env_var: "GROQ_API_KEY",
    },
    AiProvider {
        key: "github",
        label: "GitHub Models",
        endpoint: "https://models.github.ai/inference/chat/completions",
        default_model: "openai/gpt-4o-mini",
        env_var: "GITHUB_TOKEN",
    },
];

/// Look up a provider by its persisted key, defaulting to the first provider.
pub(crate) fn provider_by_key(key: &str) -> &'static AiProvider {
    AI_PROVIDERS
        .iter()
        .find(|p| p.key == key)
        .unwrap_or(&AI_PROVIDERS[0])
}

const MAX_DIFF_LINES: usize = 6000;
const MAX_DIFF_BYTES: usize = 100_000;

/// Bound a diff so a huge changeset can't blow up the request body. Truncates to
/// at most `MAX_DIFF_LINES` lines and `MAX_DIFF_BYTES` bytes (on a char
/// boundary), appending a marker when anything was dropped.
pub(crate) fn truncate_diff(diff: &str) -> String {
    let total_lines = diff.lines().count();
    let mut out: String = diff
        .lines()
        .take(MAX_DIFF_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    let mut truncated = total_lines > MAX_DIFF_LINES;

    if out.len() > MAX_DIFF_BYTES {
        let mut end = MAX_DIFF_BYTES;
        while end > 0 && !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        truncated = true;
    }

    if truncated {
        out.push_str("\n... [diff truncated]");
    }
    out
}

/// Failure of an AI (chat-completions) request, shared with
/// [`crate::app_organize`]. `Display` is the status-line message.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AiError {
    /// Network/TLS/timeout — the request never got an HTTP response.
    #[error("AI request failed: {0}")]
    Transport(#[source] Box<ureq::Error>),
    /// The API answered with a non-2xx status.
    #[error("AI API error {status}: {detail}")]
    Api { status: u16, detail: String },
    #[error("invalid AI response: {0}")]
    InvalidResponse(#[source] std::io::Error),
    #[error("AI response missing message content")]
    MissingContent,
    #[error("AI ran out of tokens before finishing its answer")]
    OutOfTokens,
    #[error("AI returned an empty message")]
    EmptyMessage,
    #[error("AI returned invalid plan JSON: {0}")]
    InvalidPlan(#[source] serde_json::Error),
    #[error("AI proposed no changes")]
    NoChanges,
}

/// Validate an API key with a tiny authenticated request, classifying the
/// outcome by HTTP status. A 401/403 is a clear rejection; any other status
/// (success, bad model, rate limit, …) still means the credentials were
/// accepted. Transport errors are reported separately so they don't masquerade
/// as a rejected key.
fn check_api_key(endpoint: &str, api_key: &str, model: &str) -> Result<bool, AiError> {
    let body = serde_json::json!({
        "model": model,
        "messages": [{ "role": "user", "content": "ping" }],
        "max_tokens": 1
    });
    match ureq::post(endpoint)
        .timeout(KEY_CHECK_TIMEOUT)
        .set("Authorization", &format!("Bearer {}", api_key))
        .set("Content-Type", "application/json")
        .send_json(body)
    {
        Ok(_) => Ok(true),
        Err(ureq::Error::Status(401, _)) | Err(ureq::Error::Status(403, _)) => Ok(false),
        Err(ureq::Error::Status(_, _)) => Ok(true),
        Err(e) => Err(AiError::Transport(Box::new(e))),
    }
}

/// Build the chat-completions request body for a commit-message generation.
fn build_request_body(model: &str, diff: &str) -> serde_json::Value {
    serde_json::json!({
        "model": model,
        "messages": [
            {
                "role": "system",
                "content": "You write git commit messages. Reply with ONLY a single-line \
                    commit message in the imperative mood (max 72 characters). No quotes, \
                    no body, no explanation, no markdown."
            },
            {
                "role": "user",
                "content": format!("Write a commit message for this diff:\n\n{}", diff)
            }
        ],
        "temperature": 0.2,
        // Generous because reasoning models (e.g. gpt-oss) spend completion
        // tokens on hidden reasoning first; a tight cap leaves the content empty.
        "max_tokens": 2000
    })
}

/// Extract the assistant message content from a chat-completions response.
fn parse_commit_message(value: &serde_json::Value) -> Result<String, AiError> {
    let content = value["choices"][0]["message"]["content"]
        .as_str()
        .ok_or(AiError::MissingContent)?;
    let msg = content
        .trim()
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches('"')
        .trim()
        .to_string();
    if msg.is_empty() {
        if value["choices"][0]["finish_reason"].as_str() == Some("length") {
            return Err(AiError::OutOfTokens);
        }
        Err(AiError::EmptyMessage)
    } else {
        Ok(msg)
    }
}

/// POST a chat-completions request and return the parsed JSON response.
/// Blocking — runs on a worker thread. Shared by commit-message generation
/// and the organize-plan request in [`crate::app_organize`].
pub(crate) fn post_chat_completions(
    endpoint: &str,
    api_key: &str,
    body: serde_json::Value,
) -> Result<serde_json::Value, AiError> {
    match ureq::post(endpoint)
        .timeout(REQUEST_TIMEOUT)
        .set("Authorization", &format!("Bearer {}", api_key))
        .set("Content-Type", "application/json")
        .send_json(body)
    {
        Ok(resp) => resp.into_json().map_err(AiError::InvalidResponse),
        Err(ureq::Error::Status(status, resp)) => {
            let detail: String = resp
                .into_string()
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect();
            Err(AiError::Api { status, detail })
        }
        Err(e) => Err(AiError::Transport(Box::new(e))),
    }
}

/// Perform the blocking HTTP request. Runs on a worker thread.
fn generate_commit_message(
    endpoint: &str,
    api_key: &str,
    model: &str,
    default_model: &str,
    diff: &str,
) -> Result<String, AiError> {
    let mut result = post_chat_completions(endpoint, api_key, build_request_body(model, diff));
    // A custom model that no longer exists comes back as a 404; retry once
    // with the provider default so generation keeps working.
    if model != default_model
        && let Err(AiError::Api { status: 404, .. }) = &result
    {
        result = post_chat_completions(endpoint, api_key, build_request_body(default_model, diff));
    }
    parse_commit_message(&result?)
}

impl App {
    /// Resolve the API key: the persisted config value, or the provider's env
    /// var as a fallback. Returns `None` when neither is set.
    pub(crate) fn resolve_ai_api_key(&self) -> Option<String> {
        let key = self.ai.api_key.trim();
        if !key.is_empty() {
            return Some(key.to_string());
        }
        let provider = provider_by_key(&self.ai.provider);
        std::env::var(provider.env_var)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    /// Resolve the model id: the configured value, or the provider default.
    pub(crate) fn resolve_ai_model(&self) -> String {
        let provider = provider_by_key(&self.ai.provider);
        let model = self.ai.model.trim();
        if model.is_empty() {
            provider.default_model.to_string()
        } else {
            model.to_string()
        }
    }

    /// Kick off a background AI commit-message generation from the current diff.
    /// On success [`pump_ai_commit`](Self::pump_ai_commit) prefills the commit
    /// input; on any failure it sets a status message instead.
    pub(crate) fn request_commit_message(&mut self) {
        if self.ai.commit_rx.is_some() {
            self.set_status("AI commit message already generating...");
            return;
        }
        let provider = provider_by_key(&self.ai.provider);
        let Some(api_key) = self.resolve_ai_api_key() else {
            self.set_status(format!(
                "no API key — set it in Settings (Tab) or export ${}",
                provider.env_var
            ));
            return;
        };
        let diff = self.collect_commit_diff();
        if diff.trim().is_empty() {
            self.set_status("no changes to summarize");
            return;
        }
        let endpoint = provider.endpoint.to_string();
        let model = self.resolve_ai_model();
        let default_model = provider.default_model.to_string();
        self.set_status(format!(
            "generating commit message via {}...",
            provider.label
        ));
        self.ai.commit_rx = Some(spawn_worker(move |tx| {
            let result =
                generate_commit_message(&endpoint, &api_key, &model, &default_model, &diff);
            let _ = tx.send(match result {
                Ok(msg) => AiCommitMsg::Ok(msg),
                Err(err) => AiCommitMsg::Err(err.to_string()),
            });
        }));
    }

    /// Cycle the Settings panel's provider selection and persist it.
    pub(crate) fn settings_cycle_provider(&mut self, forward: bool) {
        let n = AI_PROVIDERS.len();
        let idx = AI_PROVIDERS
            .iter()
            .position(|p| p.key == self.ai.provider)
            .unwrap_or(0);
        let next = if forward {
            (idx + 1) % n
        } else {
            (idx + n - 1) % n
        };
        // Save the current provider's model + key, then switch and load the
        // new provider's model + key into the live buffers so the Settings
        // fields show them.
        self.ai
            .models
            .insert(self.ai.provider.clone(), self.ai.model.clone());
        self.ai
            .api_keys
            .insert(self.ai.provider.clone(), self.ai.api_key.clone());
        self.ai.provider = AI_PROVIDERS[next].key.to_string();
        self.ai.model = self
            .ai
            .models
            .get(&self.ai.provider)
            .cloned()
            .unwrap_or_default();
        self.ai.api_key = self
            .ai
            .api_keys
            .get(&self.ai.provider)
            .cloned()
            .unwrap_or_default();
        // Reset validation state for the newly-shown key, then re-validate it.
        self.ai.key_status = AiKeyStatus::Unknown;
        self.ai.key_checked = None;
        self.ai.key_edit_at = None;
        self.maybe_check_api_key();
        self.set_status(format!("AI provider: {}", AI_PROVIDERS[next].label));
        self.persist_ai_settings();
    }

    /// Move to another row of the Settings panel. Leaving the API key checks it.
    pub(crate) fn select_settings_row(&mut self, row: usize) {
        let was_key = self.settings_selected == 2;
        self.settings_selected = row.min(crate::ui::panels::SETTINGS_ROWS - 1);
        if was_key && self.settings_selected != 2 {
            self.maybe_check_api_key();
        }
    }

    /// Append a character to the focused Settings text field (Model or API Key).
    pub(crate) fn settings_input_char(&mut self, c: char) {
        match self.settings_selected {
            1 => {
                self.ai.model.push(c);
                self.sync_active_model();
            }
            2 => {
                self.ai.api_key.push(c);
                self.sync_active_api_key();
                self.note_ai_key_edited();
            }
            _ => return,
        }
        self.ai.unsaved_since = Some(Instant::now());
    }

    /// Delete the last character of the focused Settings text field.
    pub(crate) fn settings_input_backspace(&mut self) {
        match self.settings_selected {
            1 => {
                self.ai.model.pop();
                self.sync_active_model();
            }
            2 => {
                self.ai.api_key.pop();
                self.sync_active_api_key();
                self.note_ai_key_edited();
            }
            _ => return,
        }
        self.ai.unsaved_since = Some(Instant::now());
    }

    /// Mirror the live model buffer into the active provider's slot so the
    /// per-provider store stays authoritative between provider switches.
    fn sync_active_model(&mut self) {
        self.ai
            .models
            .insert(self.ai.provider.clone(), self.ai.model.clone());
    }

    /// Mirror the live API-key buffer into the active provider's slot so the
    /// per-provider store stays authoritative between provider switches.
    fn sync_active_api_key(&mut self) {
        self.ai
            .api_keys
            .insert(self.ai.provider.clone(), self.ai.api_key.clone());
    }

    /// Mark the API key as just-edited: clear any prior validation result (the
    /// ✓/✗ disappears the moment the key changes) and arm the debounce so the
    /// new value is re-checked once the user pauses.
    fn note_ai_key_edited(&mut self) {
        self.ai.key_status = AiKeyStatus::Unknown;
        self.ai.key_edit_at = Some(Instant::now());
    }

    /// Begin a background validation of the current API key — unless it's empty
    /// or unchanged since the last check. Called when focus leaves the key
    /// field, when typing pauses (debounce), and when the Settings panel opens.
    pub(crate) fn maybe_check_api_key(&mut self) {
        // Consume any pending debounce regardless of outcome.
        self.ai.key_edit_at = None;
        let key = self.ai.api_key.trim().to_string();
        if key.is_empty() {
            self.ai.key_status = AiKeyStatus::Unknown;
            self.ai.key_checked = None;
            return;
        }
        if self.ai.key_checked.as_deref() == Some(key.as_str()) {
            return; // already validated this exact value
        }
        self.ai.key_checked = Some(key.clone());
        self.ai.key_status = AiKeyStatus::Checking;
        let provider = provider_by_key(&self.ai.provider);
        let endpoint = provider.endpoint.to_string();
        let model = self.resolve_ai_model();
        // Replacing the receiver drops any in-flight check; its result is for an
        // older key and `pump_ai_key_check` would discard it anyway.
        self.ai.key_check_rx = Some(spawn_worker(move |tx| {
            let msg = match check_api_key(&endpoint, &key, &model) {
                Ok(valid) => AiKeyCheckMsg::Result { key, valid },
                Err(err) => AiKeyCheckMsg::Error {
                    key,
                    message: format!("key check failed: {err}"),
                },
            };
            let _ = tx.send(msg);
        }));
    }

    /// Fire the debounced key check after the user pauses, and poll the
    /// validation channel. Results for a since-changed key are discarded.
    pub(crate) fn pump_ai_key_check(&mut self) {
        if let Some(edited) = self.ai.unsaved_since
            && edited.elapsed() >= KEY_CHECK_DEBOUNCE
        {
            self.persist_ai_settings();
        }
        if let Some(edited) = self.ai.key_edit_at
            && edited.elapsed() >= KEY_CHECK_DEBOUNCE
        {
            self.maybe_check_api_key();
        }
        let was_checking = self.ai.key_check_rx.is_some();
        match pump_once(&mut self.ai.key_check_rx) {
            Some(AiKeyCheckMsg::Result { key, valid }) if self.ai.api_key.trim() == key => {
                self.ai.key_status = if valid {
                    AiKeyStatus::Valid
                } else {
                    AiKeyStatus::Invalid
                };
            }
            Some(AiKeyCheckMsg::Error { key, message }) if self.ai.api_key.trim() == key => {
                self.ai.key_status = AiKeyStatus::Unknown;
                self.set_status(message);
            }
            // Worker disconnected without sending: leave "checking" state.
            None if was_checking
                && self.ai.key_check_rx.is_none()
                && self.ai.key_status == AiKeyStatus::Checking =>
            {
                self.ai.key_status = AiKeyStatus::Unknown;
            }
            _ => {}
        }
    }

    /// Save what was typed into the settings right before quitting.
    pub(crate) fn save_edited_ai_settings(&mut self) {
        if self.ai.unsaved_since.is_some() {
            self.persist_ai_settings();
        }
    }

    /// Persist the current AI settings (provider/model/key/auto-commit) to the
    /// config file. A failed write would silently lose the user's API key, so
    /// it is surfaced as a status message.
    fn persist_ai_settings(&mut self) {
        self.ai.unsaved_since = None;
        let provider = self.ai.provider.clone();
        let models = self.ai.models.clone();
        let keys = self.ai.api_keys.clone();
        let auto = self.ai.auto_commit;
        let result = crate::util::config::SbPersistConfig::update(move |cfg| {
            cfg.ai_provider = provider;
            cfg.ai_models = models;
            cfg.ai_api_keys = keys;
            cfg.ai_auto_commit = auto;
        });
        if let Err(e) = result {
            self.set_status(format!("failed to save AI settings: {}", e));
        }
    }

    /// Toggle the "auto AI commit message" setting (Settings row 3) and persist
    /// it. When enabled, opening the commit prompt generates an AI message
    /// automatically without pressing Ctrl+G.
    pub(crate) fn settings_toggle_auto_commit(&mut self) {
        self.ai.auto_commit = !self.ai.auto_commit;
        self.set_status(format!(
            "Auto AI commit: {}",
            if self.ai.auto_commit { "on" } else { "off" }
        ));
        self.persist_ai_settings();
    }

    /// Poll the AI commit-message channel. On success, prefill the (still
    /// editable) commit-message input if the user is still entering one.
    pub(crate) fn pump_ai_commit(&mut self) {
        let was_running = self.ai.commit_rx.is_some();
        match pump_once(&mut self.ai.commit_rx) {
            Some(AiCommitMsg::Ok(text)) => {
                if self.mode == AppMode::GitCommitMessage {
                    self.begin_input_edit(AppMode::GitCommitMessage, text);
                    self.set_status(
                        "AI message ready — edit and Enter to commit, or Ctrl+G to retry",
                    );
                }
            }
            Some(AiCommitMsg::Err(err)) => {
                self.set_status(err);
            }
            // Worker disconnected without sending: don't leave the status on
            // "generating..." forever.
            None if was_running && self.ai.commit_rx.is_none() => {
                self.set_status("AI commit message failed: worker stopped unexpectedly");
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_error_messages_are_status_line_ready() {
        let e = AiError::Api {
            status: 404,
            detail: "model not found".into(),
        };
        assert_eq!(e.to_string(), "AI API error 404: model not found");
        assert_eq!(
            AiError::MissingContent.to_string(),
            "AI response missing message content"
        );
    }

    #[test]
    fn truncate_diff_passes_small_diffs_through() {
        let diff = "line one\nline two\n";
        assert_eq!(truncate_diff(diff), "line one\nline two");
    }

    #[test]
    fn truncate_diff_caps_long_diffs_by_line_count() {
        let diff = (0..MAX_DIFF_LINES + 50)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let out = truncate_diff(&diff);
        assert!(out.ends_with("... [diff truncated]"));
        // MAX_DIFF_LINES kept lines + the marker line.
        assert_eq!(out.lines().count(), MAX_DIFF_LINES + 1);
    }

    #[test]
    fn parse_commit_message_extracts_first_line() {
        let v = serde_json::json!({
            "choices": [{"message": {"content": "\"feat: add settings tab\"\nextra"}}]
        });
        assert_eq!(parse_commit_message(&v).unwrap(), "feat: add settings tab");
    }

    #[test]
    fn parse_commit_message_errors_on_missing_content() {
        let v = serde_json::json!({"choices": []});
        assert!(parse_commit_message(&v).is_err());
    }

    #[test]
    fn provider_lookup_defaults_to_groq() {
        assert_eq!(provider_by_key("github").key, "github");
        assert_eq!(provider_by_key("nonexistent").key, "groq");
    }
}
