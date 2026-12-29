<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./assets/readme/hero-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="./assets/readme/hero-light.svg">
    <img src="./assets/readme/hero-light.svg" width="100%" alt="gh-pr-comments-fetch: export every GitHub pull request comment to Markdown">
  </picture>
</p>

<p align="center"><strong>English</strong> · <a href="./README.ko.md">한국어</a></p>

`gh-pr-comments-fetch` exports every kind of comment on a GitHub pull request into one context-rich Markdown file per comment. It fetches inline review comments, top-level review summaries, and Conversation-tab discussion comments in parallel, preserves the unmodified REST API JSON in every file, and writes a chronological `index.md` plus `AGENTS.md` and `CLAUDE.md` reply guides.

## How it works

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./assets/readme/how-it-works-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="./assets/readme/how-it-works-light.svg">
    <img src="./assets/readme/how-it-works-light.svg" width="100%" alt="gh-pr-comments-fetch workflow from URL validation and parallel REST fetch to staged swap">
  </picture>
</p>

The CLI parses the pull request URL, checks that the target directory will not be overwritten without `--force`, and verifies `gh auth status`. It then fetches the pull request metadata and runs three scoped threads to paginate `/pulls/{n}/comments`, `/pulls/{n}/reviews`, and `/issues/{n}/comments` concurrently. Filtered comments, `index.md`, `AGENTS.md`, and `CLAUDE.md` are staged in a temporary directory and swapped into place atomically with backup restoration if `--force` replacement fails.

## Quickstart

Requirements: Rust 1.89 or newer, and [GitHub CLI](https://cli.github.com/) authenticated with access to the target repository (`gh auth login`).

```sh
just install
just run https://github.com/OWNER/REPO/pull/123
```

Run `just --choose` to pick a recipe interactively, or run without `just`:

```sh
cargo build --release --locked
./target/release/gh-pr-comments-fetch https://github.com/OWNER/REPO/pull/123
```

## Usage and output

By default, files are written to `./pr-comments`. Existing output is preserved unless you pass `--force`:

```sh
gh-pr-comments-fetch https://github.com/OWNER/REPO/pull/123 \
  --output ./another-directory \
  --force
```

| Flag | Default | Purpose |
|---|---|---|
| `<PR_URL>` | required | Full GitHub pull request URL (`https://github.com/OWNER/REPO/pull/123`) |
| `-o`, `--output <DIR>` | `pr-comments` | Destination directory for the Markdown export |
| `--force` | `false` | Replace an existing output directory after a complete new export is staged |

Common `just` recipes:

| Recipe | Action |
|---|---|
| `just build` / `just release` | Build the debug or release binary with `--locked` |
| `just run <PR_URL> [output]` | Fetch into `output` (default: `pr-comments`) |
| `just run-force <PR_URL> [output]` | Fetch and replace an existing output directory |
| `just run-release <PR_URL> [output]` | Fetch using the release build |
| `just install` / `just uninstall` | Install to or remove from Cargo's global bin directory |
| `just verify` | Run `fmt-check`, `lint` (`clippy -D warnings`), and `test` |

Open `pr-comments/index.md` first. Each row links to GitHub and to a local file named by category and API comment ID:

- `inline-ID.md`: inline review comments and replies.
- `review-ID.md`: `APPROVED` and `CHANGES_REQUESTED` reviews, plus non-empty `COMMENTED` reviews. Dismissed reviews, pending reviews, and empty wrappers around inline comments are omitted.
- `discussion-ID.md`: Conversation-tab issue comments.
- `bot-meta-ID.md`: recognized Greptile and CodeRabbit summary/index comments, kept for navigation.

Every comment file includes author, timestamps, URLs, category, state, commit IDs, path/line/side metadata, GitHub's diff excerpt when available, the full body, thread or review context, a category-appropriate `gh` reply command, and the complete unmodified REST API JSON object.

Limitation: the exporter does not query GraphQL `reviewThreads.isResolved`. An inline root listed as unreplied in the action queue may already be resolved in GitHub's UI.

## Development and license

Run formatting, Clippy, and tests before submitting a change:

```sh
just verify
```

MIT (declared in `Cargo.toml`; this repository does not currently contain a standalone `LICENSE` file).
