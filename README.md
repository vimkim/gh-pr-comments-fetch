# gh-pr-comments-fetch

Export every kind of comment on a GitHub pull request into one context-rich Markdown file per comment. The exporter covers all three REST sources that GitHub uses for pull-request feedback:

- inline review comments and replies;
- top-level review summaries and decisions;
- Conversation-tab discussion comments.

It preserves the complete API response in every file, adds normalized code and thread context, produces a chronological `index.md`, and generates `AGENTS.md` and `CLAUDE.md` instructions with safe reply workflows.

## Requirements

- Rust 1.89 or newer;
- [GitHub CLI](https://cli.github.com/) installed and authenticated with access to the target repository (`gh auth login`).

## Build and run

With [`just`](https://github.com/casey/just) installed, run `just` to list the project commands. Common recipes are:

```bash
just build
just release
just verify
just run https://github.com/OWNER/REPO/pull/123
just run-force https://github.com/OWNER/REPO/pull/123 ./pr-comments
just install
```

`just install` runs `cargo install --path . --locked --force`, placing or updating `gh-pr-comments-fetch` in Cargo's global binary directory. Remove it with `just uninstall`.

Without `just`, use Cargo directly:

```bash
cargo build --release
./target/release/gh-pr-comments-fetch https://github.com/OWNER/REPO/pull/123
```

The default destination is `./pr-comments`. Existing output is preserved unless replacement is explicitly requested:

```bash
gh-pr-comments-fetch https://github.com/OWNER/REPO/pull/123 \
  --output ./another-directory \
  --force
```

The three paginated comment endpoints are fetched concurrently. The completed export is staged before it replaces existing output, so a fetch or rendering failure does not destroy a prior export.

## Output

Open `pr-comments/index.md` first. Each row links both to GitHub and to a stable local filename containing the API comment ID. Every comment document contains:

- author, timestamps, URLs, category, state, and identifiers;
- commit IDs, path, line/range/side information, and GitHub's diff excerpt when available;
- the full body and related inline-thread or review context;
- a category-appropriate reply command;
- the complete unmodified REST API JSON object.

Review records are filtered deliberately: approvals and change requests are always retained; commented reviews are retained only when they have a body; dismissed reviews, pending reviews, and empty wrappers around inline comments are omitted. Known bot index comments are kept but categorized separately.

The exporter does not query GraphQL thread state. A textually unreplied inline root in the action queue may already be resolved in GitHub's UI.
