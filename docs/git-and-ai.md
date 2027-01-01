# Git workflow and AI features

[← Back to the README](https://github.com/hjelev/sb#readme)

## Commit, push and tag

Press `G` in a Git working tree to:

- preview the current diff (`delta` side-by-side when available)
- view `git status`
- confirm whether to continue
- enter a commit message inside the TUI — or, once in the commit prompt, press `Ctrl+G` to generate one with AI from the current diff (the draft stays editable; `Ctrl+G` again retries)
- auto-run `git add --all`, `git commit`, and `git push origin HEAD`
- optionally press `t` immediately after a successful push to create and push a tag

When tagging, the tag input box is prefilled from the latest reachable Git tag when one exists.

## AI provider and API key

AI commit messages and AI organize use an OpenAI-compatible chat-completions API (Groq or GitHub Models). Pick the provider, model, and API key in the **Settings** panel (open the help overlay with `h`, then `Tab`/`Shift+Tab` to reach Settings). If no key is stored there, the provider's environment variable is used as a fallback (`GROQ_API_KEY` or `GITHUB_TOKEN`).

### Getting an API token

- **Groq**: sign up at [console.groq.com](https://console.groq.com), then create a key on the [API Keys page](https://console.groq.com/keys). Groq has a free tier. Paste the key into the Settings panel, or export it as `GROQ_API_KEY`.
- **GitHub Models**: create a [fine-grained personal access token](https://github.com/settings/personal-access-tokens/new) (or a classic token) — no extra scopes are required, just a valid token from a GitHub account with access to [GitHub Models](https://github.com/marketplace/models). Paste it into the Settings panel, or export it as `GITHUB_TOKEN`.

## AI organize

Press `Ctrl+O` on the active pane's current folder to:

- send the folder's top-level entry names to the same AI provider configured for commit messages (see [above](#ai-provider-and-api-key))
- review the proposed plan — new or reused subfolders and which entries would move into each
- press **Confirm** to create the folders and move the entries, or **Cancel**/`Esc` to discard the plan with no filesystem changes

Nothing is applied until you explicitly confirm. Hidden (dot) entries are never included, and any AI-proposed name that doesn't match a real entry, or any folder name containing a path separator, is dropped before the plan is even shown.
