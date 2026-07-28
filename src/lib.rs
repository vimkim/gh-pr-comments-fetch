use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::thread;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use tempfile::Builder;
use url::Url;

const BOT_META_MARKERS: [&str; 2] = [
    "<!-- greptile_other_comments_section -->",
    "<!-- This is an auto-generated comment: summarize by CodeRabbit -->",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PrRef {
    pub owner: String,
    pub repo: String,
    pub number: u64,
}

impl PrRef {
    pub fn parse(input: &str) -> Result<Self> {
        let url =
            Url::parse(input).context("PR reference must be a full GitHub pull request URL")?;
        if url.scheme() != "https" && url.scheme() != "http" {
            bail!("PR URL must use http or https");
        }
        if !matches!(url.host_str(), Some("github.com" | "www.github.com")) {
            bail!("PR URL host must be github.com");
        }

        let segments: Vec<_> = url
            .path_segments()
            .ok_or_else(|| anyhow!("PR URL has no path"))?
            .filter(|part| !part.is_empty())
            .collect();
        if segments.len() < 4 || segments[2] != "pull" {
            bail!("expected a PR URL like https://github.com/OWNER/REPO/pull/123");
        }
        let number = segments[3]
            .parse::<u64>()
            .context("PR URL does not contain a valid pull request number")?;
        if number == 0 {
            bail!("pull request number must be greater than zero");
        }
        Ok(Self {
            owner: segments[0].to_owned(),
            repo: segments[1].to_owned(),
            number,
        })
    }

    #[must_use]
    pub fn canonical_url(&self) -> String {
        format!(
            "https://github.com/{}/{}/pull/{}",
            self.owner, self.repo, self.number
        )
    }

    fn repo_slug(&self) -> String {
        format!("{}/{}", self.owner, self.repo)
    }
}

#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub output: PathBuf,
    pub force: bool,
}

#[derive(Clone, Debug)]
pub struct ExportReport {
    pub output: PathBuf,
    pub comment_count: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Source {
    Inline,
    Review,
    Discussion,
    BotMeta,
}

impl Source {
    const fn label(self) -> &'static str {
        match self {
            Self::Inline => "inline-review-comment",
            Self::Review => "review-summary",
            Self::Discussion => "discussion-comment",
            Self::BotMeta => "bot-meta-comment",
        }
    }

    const fn file_prefix(self) -> &'static str {
        match self {
            Self::Inline => "inline",
            Self::Review => "review",
            Self::Discussion => "discussion",
            Self::BotMeta => "bot-meta",
        }
    }
}

#[derive(Clone, Debug)]
struct Comment {
    source: Source,
    raw: Value,
}

impl Comment {
    fn id(&self) -> u64 {
        self.raw["id"].as_u64().unwrap_or_default()
    }

    fn filename(&self) -> String {
        format!("{}-{}.md", self.source.file_prefix(), self.id())
    }

    fn author(&self) -> &str {
        self.raw["user"]["login"].as_str().unwrap_or("ghost")
    }

    fn body(&self) -> &str {
        self.raw["body"].as_str().unwrap_or("")
    }

    fn created_at(&self) -> &str {
        self.raw["created_at"]
            .as_str()
            .or_else(|| self.raw["submitted_at"].as_str())
            .unwrap_or("")
    }

    fn html_url(&self, pr: &PrRef) -> String {
        self.raw["html_url"]
            .as_str()
            .map_or_else(|| pr.canonical_url(), ToOwned::to_owned)
    }

    fn in_reply_to_id(&self) -> Option<u64> {
        self.raw["in_reply_to_id"].as_u64()
    }
}

#[derive(Debug)]
struct FetchedData {
    pr: Value,
    comments: Vec<Comment>,
}

pub fn export_pr(pr: &PrRef, options: &ExportOptions) -> Result<ExportReport> {
    validate_output(options)?;
    let fetched = fetch_all(pr)?;
    write_export(pr, options, &fetched)
}

fn validate_output(options: &ExportOptions) -> Result<()> {
    if options.output.exists() && !options.force {
        bail!(
            "output path {} already exists; pass --force to replace it",
            options.output.display()
        );
    }
    if options.output.as_os_str().is_empty() {
        bail!("output path cannot be empty");
    }
    Ok(())
}

fn fetch_all(pr: &PrRef) -> Result<FetchedData> {
    ensure_gh_available()?;
    let pr_endpoint = format!("repos/{}/{}/pulls/{}", pr.owner, pr.repo, pr.number);
    let pr_json = gh_api_one(&pr_endpoint).context("failed to fetch pull request metadata")?;

    let endpoints = [
        (
            Source::Inline,
            format!("{pr_endpoint}/comments?per_page=100"),
        ),
        (
            Source::Review,
            format!("{pr_endpoint}/reviews?per_page=100"),
        ),
        (
            Source::Discussion,
            format!(
                "repos/{}/{}/issues/{}/comments?per_page=100",
                pr.owner, pr.repo, pr.number
            ),
        ),
    ];

    let results = thread::scope(|scope| {
        let handles: Vec<_> = endpoints
            .into_iter()
            .map(|(source, endpoint)| {
                scope.spawn(move || {
                    gh_api_paginated(&endpoint)
                        .with_context(|| format!("failed to fetch {source:?} endpoint"))
                        .map(|items| (source, items))
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .map_err(|_| anyhow!("a GitHub API worker thread panicked"))?
            })
            .collect::<Result<Vec<_>>>()
    })?;

    let mut comments = Vec::new();
    for (source, values) in results {
        for value in values {
            let actual_source = match source {
                Source::Review if !keep_review(&value) => continue,
                Source::Discussion if is_bot_meta(&value) => Source::BotMeta,
                other => other,
            };
            comments.push(Comment {
                source: actual_source,
                raw: value,
            });
        }
    }
    comments.sort_by(|left, right| {
        left.created_at()
            .cmp(right.created_at())
            .then_with(|| left.id().cmp(&right.id()))
    });

    Ok(FetchedData {
        pr: pr_json,
        comments,
    })
}

fn ensure_gh_available() -> Result<()> {
    let output = Command::new("gh")
        .args(["auth", "status"])
        .output()
        .context("could not run `gh`; install GitHub CLI and authenticate with `gh auth login`")?;
    if !output.status.success() {
        bail!(
            "GitHub CLI is not authenticated:\n{}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

fn gh_api_one(endpoint: &str) -> Result<Value> {
    let output = run_gh(["api", "--method", "GET", endpoint])?;
    serde_json::from_slice(&output.stdout)
        .with_context(|| format!("GitHub returned invalid JSON for {endpoint}"))
}

fn gh_api_paginated(endpoint: &str) -> Result<Vec<Value>> {
    let output = run_gh(["api", "--method", "GET", "--paginate", "--slurp", endpoint])?;
    let pages: Value = serde_json::from_slice(&output.stdout)
        .with_context(|| format!("GitHub returned invalid paginated JSON for {endpoint}"))?;
    let mut values = Vec::new();
    for page in pages
        .as_array()
        .ok_or_else(|| anyhow!("paginated response for {endpoint} was not an array"))?
    {
        let items = page
            .as_array()
            .ok_or_else(|| anyhow!("a paginated response page for {endpoint} was not an array"))?;
        values.extend(items.iter().cloned());
    }
    Ok(values)
}

fn run_gh<I, S>(args: I) -> Result<Output>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let output = Command::new("gh")
        .args(args)
        .output()
        .context("failed to execute GitHub CLI")?;
    if !output.status.success() {
        bail!(
            "GitHub API request failed:\n{}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output)
}

#[allow(clippy::match_same_arms)] // Keep every documented GitHub state explicit.
fn keep_review(review: &Value) -> bool {
    match review["state"].as_str().unwrap_or("") {
        "APPROVED" | "CHANGES_REQUESTED" => true,
        "COMMENTED" => !review["body"].as_str().unwrap_or("").is_empty(),
        "DISMISSED" | "PENDING" => false,
        _ => false,
    }
}

fn is_bot_meta(comment: &Value) -> bool {
    let body = comment["body"].as_str().unwrap_or("");
    BOT_META_MARKERS.iter().any(|marker| body.contains(marker))
        || (body.contains("<!-- This is an auto-generated comment") && body.contains("coderabbit"))
}

fn write_export(
    pr: &PrRef,
    options: &ExportOptions,
    fetched: &FetchedData,
) -> Result<ExportReport> {
    let output_parent = options.output.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(output_parent).with_context(|| {
        format!(
            "failed to create output parent directory {}",
            output_parent.display()
        )
    })?;
    let staging = Builder::new()
        .prefix(".pr-comments-staging-")
        .tempdir_in(output_parent)
        .context("failed to create staging directory")?;

    let mut filenames = BTreeSet::new();
    for comment in &fetched.comments {
        if comment.id() == 0 {
            bail!("GitHub returned a comment without a numeric ID");
        }
        if !filenames.insert(comment.filename()) {
            bail!(
                "GitHub returned duplicate comment file {}",
                comment.filename()
            );
        }
        let text = render_comment(pr, fetched, comment)?;
        fs::write(staging.path().join(comment.filename()), text)
            .with_context(|| format!("failed to write {}", comment.filename()))?;
    }
    fs::write(staging.path().join("index.md"), render_index(pr, fetched)?)
        .context("failed to write index.md")?;
    let instructions = render_agent_instructions(pr);
    fs::write(staging.path().join("AGENTS.md"), &instructions)
        .context("failed to write AGENTS.md")?;
    fs::write(staging.path().join("CLAUDE.md"), &instructions)
        .context("failed to write CLAUDE.md")?;

    install_staging(staging, &options.output, options.force)?;
    Ok(ExportReport {
        output: options.output.clone(),
        comment_count: fetched.comments.len(),
    })
}

fn install_staging(staging: tempfile::TempDir, output: &Path, force: bool) -> Result<()> {
    let staged_path = staging.keep();
    if !output.exists() {
        return fs::rename(&staged_path, output)
            .with_context(|| format!("failed to move completed export into {}", output.display()));
    }
    if !force {
        bail!("output path {} already exists", output.display());
    }

    let file_name = output
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or("pr-comments");
    let backup = output.with_file_name(format!(".{file_name}.backup-{}", std::process::id()));
    if backup.exists() {
        bail!("temporary backup path {} already exists", backup.display());
    }
    fs::rename(output, &backup).context("failed to preserve the previous output directory")?;
    if let Err(error) = fs::rename(&staged_path, output) {
        let _ = fs::rename(&backup, output);
        return Err(error)
            .context("failed to install the completed export; previous output restored");
    }
    if backup.is_dir() {
        fs::remove_dir_all(&backup)
            .context("new export installed but old output cleanup failed")?;
    } else {
        fs::remove_file(&backup).context("new export installed but old output cleanup failed")?;
    }
    Ok(())
}

fn render_index(pr: &PrRef, fetched: &FetchedData) -> Result<String> {
    let mut out = String::new();
    let title = string_at(&fetched.pr, &["title"]).unwrap_or("(untitled pull request)");
    let state = string_at(&fetched.pr, &["state"]).unwrap_or("unknown");
    let author = string_at(&fetched.pr, &["user", "login"]).unwrap_or("ghost");
    let head = string_at(&fetched.pr, &["head", "sha"]).unwrap_or("unknown");
    let base = string_at(&fetched.pr, &["base", "sha"]).unwrap_or("unknown");
    writeln!(out, "# Pull request comments\n")?;
    writeln!(
        out,
        "> Generated file. Start here, then open the linked comment files.\n"
    )?;
    writeln!(
        out,
        "- **Pull request:** [{}]({})",
        escape_link_label(title),
        pr.canonical_url()
    )?;
    writeln!(out, "- **Repository:** `{}`", pr.repo_slug())?;
    writeln!(out, "- **Number:** `{}`", pr.number)?;
    writeln!(out, "- **State:** `{state}`")?;
    writeln!(out, "- **Author:** `{author}`")?;
    writeln!(out, "- **Head commit:** `{head}`")?;
    writeln!(out, "- **Base commit:** `{base}`")?;
    writeln!(
        out,
        "- **Exported comments:** `{}`\n",
        fetched.comments.len()
    )?;

    let counts = category_counts(&fetched.comments);
    writeln!(out, "## Counts\n")?;
    writeln!(out, "| Category | Count |")?;
    writeln!(out, "|---|---:|")?;
    for (category, count) in counts {
        writeln!(out, "| `{category}` | {count} |")?;
    }

    render_action_queue(&mut out, fetched, author)?;

    writeln!(out, "## Chronological index\n")?;
    writeln!(
        out,
        "| Date/time | Author | Category | Summary | File | GitHub |"
    )?;
    writeln!(out, "|---|---|---|---|---|---|")?;
    for comment in &fetched.comments {
        writeln!(
            out,
            "| {} | `{}` | `{}` | {} | [{}](./{}) | [open]({}) |",
            escape_table(comment.created_at()),
            escape_inline(comment.author()),
            comment.source.label(),
            escape_table(&summary(comment.body(), 140)),
            comment.filename(),
            comment.filename(),
            comment.html_url(pr)
        )?;
    }
    render_scope_notes(&mut out)?;
    Ok(out)
}

fn render_action_queue(out: &mut String, fetched: &FetchedData, pr_author: &str) -> Result<()> {
    writeln!(out, "\n## Action queue\n")?;
    writeln!(
        out,
        "These inline roots were written by someone other than the PR author and have no API-linked replies. This does **not** prove that the GitHub thread is unresolved; this exporter does not query GraphQL `reviewThreads.isResolved`.\n"
    )?;
    let unreplied: Vec<_> = fetched
        .comments
        .iter()
        .filter(|comment| {
            comment.source == Source::Inline
                && comment.in_reply_to_id().is_none()
                && comment.author() != pr_author
                && !fetched
                    .comments
                    .iter()
                    .any(|other| other.in_reply_to_id() == Some(comment.id()))
        })
        .collect();
    if unreplied.is_empty() {
        writeln!(out, "No textually unreplied inline roots were found.\n")?;
    } else {
        for comment in unreplied {
            writeln!(
                out,
                "- [{}](./{}) — `{}` at `{}`: {}",
                comment.id(),
                comment.filename(),
                comment.author(),
                location(comment),
                summary(comment.body(), 120)
            )?;
        }
        writeln!(out)?;
    }
    Ok(())
}

fn render_scope_notes(out: &mut String) -> Result<()> {
    writeln!(out, "\n## Scope notes\n")?;
    writeln!(
        out,
        "- Inline comments and their replies come from the pull-request review-comments API."
    )?;
    writeln!(
        out,
        "- Review summaries retain `APPROVED` and `CHANGES_REQUESTED`, plus non-empty `COMMENTED` reviews. Empty `COMMENTED` wrappers, `DISMISSED`, and `PENDING` reviews are omitted."
    )?;
    writeln!(
        out,
        "- Discussion comments come from the issue-comments API. Known bot index comments are categorized as `bot-meta-comment`."
    )?;
    writeln!(
        out,
        "- GitHub does not expose formal reply links for review summaries or discussion comments. Their files provide a permalink-referencing response workflow."
    )?;
    Ok(())
}

fn render_comment(pr: &PrRef, fetched: &FetchedData, comment: &Comment) -> Result<String> {
    let mut out = String::new();
    writeln!(out, "# {} `{}`\n", comment.source.label(), comment.id())?;
    writeln!(
        out,
        "> Generated from GitHub. Read the raw API response before relying on a field omitted from the normalized sections.\n"
    )?;
    writeln!(out, "## Identity and status\n")?;
    field(&mut out, "Category", comment.source.label())?;
    field(&mut out, "Comment ID", &comment.id().to_string())?;
    field(
        &mut out,
        "Pull request",
        &format!("[{}]({})", pr.canonical_url(), pr.canonical_url()),
    )?;
    field(&mut out, "Author", comment.author())?;
    optional_field(
        &mut out,
        "Author association",
        string_at(&comment.raw, &["author_association"]),
    )?;
    field(&mut out, "Created", comment.created_at())?;
    optional_field(
        &mut out,
        "Updated",
        string_at(&comment.raw, &["updated_at"]),
    )?;
    optional_field(
        &mut out,
        "Review state",
        string_at(&comment.raw, &["state"]),
    )?;
    field(
        &mut out,
        "GitHub URL",
        &format!("[open comment]({})", comment.html_url(pr)),
    )?;
    optional_field(&mut out, "API URL", string_at(&comment.raw, &["url"]))?;
    optional_field(&mut out, "Node ID", string_at(&comment.raw, &["node_id"]))?;

    render_pr_context(&mut out, fetched)?;

    writeln!(out, "\n## Commit and code location\n")?;
    optional_field(
        &mut out,
        "Commit ID",
        string_at(&comment.raw, &["commit_id"]),
    )?;
    optional_field(
        &mut out,
        "Original commit ID",
        string_at(&comment.raw, &["original_commit_id"]),
    )?;
    optional_value_field(
        &mut out,
        "Pull request review ID",
        &comment.raw["pull_request_review_id"],
    )?;
    optional_field(&mut out, "Path", string_at(&comment.raw, &["path"]))?;
    optional_field(
        &mut out,
        "Subject type",
        string_at(&comment.raw, &["subject_type"]),
    )?;
    for key in [
        "side",
        "line",
        "start_side",
        "start_line",
        "original_line",
        "original_start_line",
        "position",
        "original_position",
    ] {
        optional_value_field(&mut out, &title_case(key), &comment.raw[key])?;
    }
    if comment.raw["path"].is_null() {
        writeln!(
            out,
            "- **Code reference:** not attached to a specific diff location"
        )?;
    }

    writeln!(out, "\n## Comment body\n")?;
    writeln!(out, "{}\n", fenced("text", comment.body()))?;

    writeln!(out, "## Code excerpt supplied by GitHub\n")?;
    if let Some(hunk) = string_at(&comment.raw, &["diff_hunk"]) {
        writeln!(out, "{}\n", fenced("diff", hunk))?;
    } else {
        writeln!(out, "No diff excerpt is associated with this comment.\n")?;
    }

    render_related_context(&mut out, fetched, comment)?;
    render_reply_instructions(&mut out, pr, comment)?;

    writeln!(out, "## Complete GitHub API response\n")?;
    let json = serde_json::to_string_pretty(&comment.raw)?;
    writeln!(out, "{}", fenced("json", &json))?;
    Ok(out)
}

fn render_pr_context(out: &mut String, fetched: &FetchedData) -> Result<()> {
    writeln!(out, "\n## Pull request context\n")?;
    field(
        out,
        "Title",
        string_at(&fetched.pr, &["title"]).unwrap_or("(untitled pull request)"),
    )?;
    field(
        out,
        "PR author",
        string_at(&fetched.pr, &["user", "login"]).unwrap_or("ghost"),
    )?;
    optional_field(out, "State", string_at(&fetched.pr, &["state"]))?;
    optional_field(out, "Base branch", string_at(&fetched.pr, &["base", "ref"]))?;
    optional_field(out, "Base commit", string_at(&fetched.pr, &["base", "sha"]))?;
    optional_field(out, "Head branch", string_at(&fetched.pr, &["head", "ref"]))?;
    optional_field(out, "Head commit", string_at(&fetched.pr, &["head", "sha"]))?;
    writeln!(out, "\n### Pull request description\n")?;
    writeln!(
        out,
        "{}\n",
        fenced(
            "text",
            string_at(&fetched.pr, &["body"]).unwrap_or("(no pull request description)")
        )
    )?;
    Ok(())
}

fn render_related_context(
    out: &mut String,
    fetched: &FetchedData,
    comment: &Comment,
) -> Result<()> {
    writeln!(out, "## Related context\n")?;
    if comment.source == Source::Inline {
        let root_id = comment.in_reply_to_id().unwrap_or_else(|| comment.id());
        writeln!(out, "- **Thread root ID:** `{root_id}`")?;
        if let Some(parent) = comment.in_reply_to_id() {
            writeln!(
                out,
                "- **This comment replies to:** [`{parent}`](./inline-{parent}.md)"
            )?;
        }
        let thread: Vec<_> = fetched
            .comments
            .iter()
            .filter(|other| {
                other.source == Source::Inline
                    && (other.id() == root_id || other.in_reply_to_id() == Some(root_id))
            })
            .collect();
        writeln!(out, "\n### API-linked thread messages\n")?;
        for item in thread {
            writeln!(
                out,
                "#### [{} by `{}` at {}](./{})\n\n{}\n",
                item.id(),
                item.author(),
                item.created_at(),
                item.filename(),
                fenced("text", item.body())
            )?;
        }
    } else if comment.source == Source::Review {
        let review_id = comment.id();
        let linked: Vec<_> = fetched
            .comments
            .iter()
            .filter(|other| {
                other.source == Source::Inline
                    && other.raw["pull_request_review_id"].as_u64() == Some(review_id)
            })
            .collect();
        if linked.is_empty() {
            writeln!(
                out,
                "No inline comments in this export reference this review ID.\n"
            )?;
        } else {
            writeln!(out, "Inline comments submitted with this review:\n")?;
            for item in linked {
                writeln!(
                    out,
                    "- [`{}` by `{}`](./{}) — {}",
                    item.id(),
                    item.author(),
                    item.filename(),
                    summary(item.body(), 140)
                )?;
            }
            writeln!(out)?;
        }
    } else {
        writeln!(
            out,
            "This API category has no formal reply/thread linkage. Use the chronological [index](./index.md) to inspect surrounding discussion.\n"
        )?;
    }
    Ok(())
}

fn render_reply_instructions(out: &mut String, pr: &PrRef, comment: &Comment) -> Result<()> {
    writeln!(out, "## Reply\n")?;
    writeln!(
        out,
        "Write the reply in a UTF-8 file such as `reply.md`, review it, then run:\n"
    )?;
    let command = if comment.source == Source::Inline {
        let root_id = comment.in_reply_to_id().unwrap_or_else(|| comment.id());
        format!(
            "gh api --method POST \\\n  repos/{}/{}/pulls/{}/comments/{root_id}/replies \\\n  -F body=@reply.md",
            pr.owner, pr.repo, pr.number
        )
    } else {
        format!(
            "gh pr comment {} --repo {} --body-file reply.md",
            pr.number,
            pr.repo_slug()
        )
    };
    writeln!(out, "{}\n", fenced("bash", &command))?;
    if comment.source == Source::Inline {
        writeln!(
            out,
            "The endpoint creates a formal inline-thread reply and reads the reply body verbatim from `reply.md`.\n"
        )?;
    } else {
        writeln!(
            out,
            "GitHub has no formal reply relationship for this category. Include the author and [comment permalink]({}) in the reply body so readers can identify the context.\n",
            comment.html_url(pr)
        )?;
    }
    Ok(())
}

fn render_agent_instructions(pr: &PrRef) -> String {
    format!(
        "# Working with this PR comment export\n\n\
This directory is generated from [{url}]({url}). Begin with [`index.md`](./index.md), use its action queue and chronological table, then open individual comment files for complete context.\n\n\
## Workflow\n\n\
1. Read the target comment's identity, body, code excerpt, and related context.\n\
2. Inspect the current repository code before deciding whether feedback still applies; exported diff hunks can be outdated.\n\
3. Do not treat the action queue as proof that a GitHub thread is unresolved. This export does not query GraphQL `reviewThreads.isResolved`.\n\
4. Draft replies in a separate UTF-8 file and review them before sending. Each comment file contains the category-appropriate `gh` command. Never send a reply merely because you opened a file.\n\
5. Inline files use GitHub's formal review-thread reply endpoint. Review summaries and discussion comments have no formal REST reply relation, so their commands create a PR conversation comment; cite the permalink and author.\n\n\
## File conventions\n\n\
- `inline-ID.md`: an inline review root or reply.\n\
- `review-ID.md`: an approved, changes-requested, or non-empty commented review summary.\n\
- `discussion-ID.md`: a PR Conversation-tab comment.\n\
- `bot-meta-ID.md`: a recognized bot index/summary comment. Treat it as navigation, not automatically as an independent task.\n\
- Every comment file ends with the complete GitHub REST API response so no fetched field is silently discarded.\n\n\
## Safety\n\n\
- `gh` must be authenticated for `{repo}` before replying.\n\
- Verify the destination repository and PR number in the command.\n\
- Do not expose tokens, paste secrets into replies, or alter these generated files as a substitute for changing GitHub.\n",
        url = pr.canonical_url(),
        repo = pr.repo_slug()
    )
}

fn category_counts(comments: &[Comment]) -> BTreeMap<&'static str, usize> {
    let mut counts = BTreeMap::new();
    for comment in comments {
        *counts.entry(comment.source.label()).or_insert(0) += 1;
    }
    counts
}

fn location(comment: &Comment) -> String {
    let path = string_at(&comment.raw, &["path"]).unwrap_or("no path");
    let line = comment.raw["line"]
        .as_u64()
        .or_else(|| comment.raw["original_line"].as_u64())
        .map_or_else(|| "-".to_owned(), |number| number.to_string());
    format!("{path}:{line}")
}

fn summary(body: &str, limit: usize) -> String {
    let normalized = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = normalized.chars();
    let prefix: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else if prefix.is_empty() {
        "(empty body)".to_owned()
    } else {
        prefix
    }
}

fn string_at<'a>(value: &'a Value, path: &[&str]) -> Option<&'a str> {
    let mut current = value;
    for key in path {
        current = &current[*key];
    }
    current.as_str()
}

fn field(out: &mut String, name: &str, value: &str) -> Result<()> {
    writeln!(out, "- **{name}:** {value}")?;
    Ok(())
}

fn optional_field(out: &mut String, name: &str, value: Option<&str>) -> Result<()> {
    if let Some(value) = value {
        field(out, name, &format!("`{}`", escape_inline(value)))?;
    }
    Ok(())
}

fn optional_value_field(out: &mut String, name: &str, value: &Value) -> Result<()> {
    if !value.is_null() {
        field(
            out,
            name,
            &format!("`{}`", escape_inline(&value.to_string())),
        )?;
    }
    Ok(())
}

fn title_case(value: &str) -> String {
    value
        .split('_')
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().collect::<String>() + chars.as_str()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn fenced(language: &str, content: &str) -> String {
    let longest = content
        .split(|ch| ch != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}{language}\n{content}\n{fence}")
}

fn escape_inline(value: &str) -> String {
    value.replace('`', "\\`").replace('|', "\\|")
}

fn escape_link_label(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
}

fn escape_table(value: &str) -> String {
    escape_inline(value).replace(['\r', '\n'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    #[test]
    fn parses_canonical_pr_urls() {
        assert_eq!(
            PrRef::parse("https://github.com/cubrid/cubrid/pull/42/files#x").unwrap(),
            PrRef {
                owner: "cubrid".to_owned(),
                repo: "cubrid".to_owned(),
                number: 42,
            }
        );
    }

    #[test]
    fn rejects_non_pr_urls() {
        assert!(PrRef::parse("https://github.com/cubrid/cubrid/issues/42").is_err());
        assert!(PrRef::parse("42").is_err());
        assert!(PrRef::parse("https://example.com/a/b/pull/42").is_err());
    }

    #[test]
    fn applies_review_filter_exactly() {
        assert!(keep_review(&json!({"state":"APPROVED", "body":""})));
        assert!(keep_review(
            &json!({"state":"CHANGES_REQUESTED", "body":null})
        ));
        assert!(keep_review(&json!({"state":"COMMENTED", "body":"summary"})));
        assert!(!keep_review(&json!({"state":"COMMENTED", "body":""})));
        assert!(!keep_review(&json!({"state":"DISMISSED", "body":"old"})));
        assert!(!keep_review(&json!({"state":"PENDING", "body":"draft"})));
    }

    #[test]
    fn detects_known_bot_meta_markers() {
        assert!(is_bot_meta(
            &json!({"body":"<!-- greptile_other_comments_section -->"})
        ));
        assert!(is_bot_meta(
            &json!({"body":"<!-- This is an auto-generated comment x coderabbit -->"})
        ));
        assert!(!is_bot_meta(&json!({"body":"ordinary feedback"})));
    }

    #[test]
    fn fence_is_longer_than_embedded_backticks() {
        assert_eq!(fenced("text", "a ``` b"), "````text\na ``` b\n````");
    }

    #[test]
    fn unicode_summary_uses_character_limit() {
        assert_eq!(summary("가나다라마", 3), "가나다…");
        assert_eq!(summary("  ", 3), "(empty body)");
    }

    #[test]
    fn generated_comment_contains_context_raw_data_and_reply_command() {
        let pr = PrRef {
            owner: "acme".into(),
            repo: "widget".into(),
            number: 7,
        };
        let root = Comment {
            source: Source::Inline,
            raw: json!({
                "id": 101, "user":{"login":"reviewer"},
                "created_at":"2026-01-01T00:00:00Z", "body":"Please fix this.",
                "html_url":"https://github.com/acme/widget/pull/7#discussion_r101",
                "commit_id":"abc", "original_commit_id":"def", "path":"src/lib.rs",
                "line":12, "side":"RIGHT", "diff_hunk":"@@ -1 +1 @@\n-old\n+new",
                "pull_request_review_id":201
            }),
        };
        let reply = Comment {
            source: Source::Inline,
            raw: json!({
                "id": 102, "user":{"login":"author"},
                "created_at":"2026-01-01T01:00:00Z", "body":"Fixed.",
                "in_reply_to_id":101, "pull_request_review_id":201
            }),
        };
        let fetched = FetchedData {
            pr: json!({
                "title":"Improve parsing", "body":"Why and how this PR changes parsing.",
                "state":"open", "user":{"login":"author"},
                "base":{"ref":"develop", "sha":"base"},
                "head":{"ref":"feature", "sha":"head"}
            }),
            comments: vec![root.clone(), reply],
        };
        let rendered = render_comment(&pr, &fetched, &root).unwrap();
        assert!(rendered.contains("Please fix this."));
        assert!(rendered.contains("src/lib.rs"));
        assert!(rendered.contains("@@ -1 +1 @@"));
        assert!(rendered.contains("102 by `author`"));
        assert!(rendered.contains("comments/101/replies"));
        assert!(rendered.contains("Complete GitHub API response"));
        assert!(rendered.contains("Pull request context"));
        assert!(rendered.contains("Why and how this PR changes parsing."));
        assert!(rendered.contains("develop"));
    }

    #[test]
    fn generated_index_is_chronological_and_actionable() {
        let pr = PrRef {
            owner: "acme".into(),
            repo: "widget".into(),
            number: 7,
        };
        let comments = vec![
            Comment {
                source: Source::Review,
                raw: json!({"id":2,"user":{"login":"r"},"submitted_at":"2026-01-02T00:00:00Z","body":"Approved","state":"APPROVED"}),
            },
            Comment {
                source: Source::Inline,
                raw: json!({"id":1,"user":{"login":"r"},"created_at":"2026-01-01T00:00:00Z","body":"Fix it","path":"a.rs","original_line":8}),
            },
        ];
        let fetched = FetchedData {
            pr: json!({"title":"[CBRD-1] PR title","state":"open","user":{"login":"author"},"head":{"sha":"head"},"base":{"sha":"base"}}),
            comments,
        };
        let rendered = render_index(&pr, &fetched).unwrap();
        assert!(rendered.contains("inline-1.md"));
        assert!(rendered.contains("review-2.md"));
        assert!(rendered.contains("a.rs:8"));
        assert!(rendered.contains("does **not** prove"));
        assert!(rendered.contains("[\\[CBRD-1\\] PR title]"));
    }

    #[test]
    fn instructions_explain_every_filename_and_reply_limitation() {
        let pr = PrRef {
            owner: "acme".into(),
            repo: "widget".into(),
            number: 7,
        };
        let rendered = render_agent_instructions(&pr);
        for name in [
            "inline-ID.md",
            "review-ID.md",
            "discussion-ID.md",
            "bot-meta-ID.md",
        ] {
            assert!(rendered.contains(name));
        }
        assert!(rendered.contains("no formal REST reply relation"));
    }

    #[test]
    fn writes_complete_directory_for_every_comment_category() {
        let temp = tempfile::tempdir().unwrap();
        let output = temp.path().join("pr-comments");
        let pr = PrRef {
            owner: "acme".into(),
            repo: "widget".into(),
            number: 7,
        };
        let fetched = FetchedData {
            pr: json!({
                "title":"PR title", "state":"open", "user":{"login":"author"},
                "head":{"sha":"head"}, "base":{"sha":"base"}
            }),
            comments: vec![
                Comment {
                    source: Source::Inline,
                    raw: json!({
                        "id":1, "user":{"login":"reviewer"},
                        "created_at":"2026-01-01T00:00:00Z", "body":"Inline",
                        "path":"src/lib.rs", "line":10, "diff_hunk":"@@ excerpt"
                    }),
                },
                Comment {
                    source: Source::Review,
                    raw: json!({
                        "id":2, "user":{"login":"reviewer"},
                        "submitted_at":"2026-01-02T00:00:00Z", "body":"Review",
                        "state":"CHANGES_REQUESTED", "commit_id":"abc"
                    }),
                },
                Comment {
                    source: Source::Discussion,
                    raw: json!({
                        "id":3, "user":{"login":"author"},
                        "created_at":"2026-01-03T00:00:00Z", "body":"Discussion"
                    }),
                },
                Comment {
                    source: Source::BotMeta,
                    raw: json!({
                        "id":4, "user":{"login":"bot"},
                        "created_at":"2026-01-04T00:00:00Z", "body":"Bot index"
                    }),
                },
            ],
        };
        let report = write_export(
            &pr,
            &ExportOptions {
                output: output.clone(),
                force: false,
            },
            &fetched,
        )
        .unwrap();

        assert_eq!(report.comment_count, 4);
        for filename in [
            "inline-1.md",
            "review-2.md",
            "discussion-3.md",
            "bot-meta-4.md",
            "index.md",
            "AGENTS.md",
            "CLAUDE.md",
        ] {
            assert!(output.join(filename).is_file(), "missing {filename}");
        }
        let index = fs::read_to_string(output.join("index.md")).unwrap();
        assert!(index.contains("Inline"));
        assert!(index.contains("Review"));
        assert!(index.contains("Discussion"));
        assert!(index.contains("Bot index"));
        let inline = fs::read_to_string(output.join("inline-1.md")).unwrap();
        assert!(inline.contains("Complete GitHub API response"));
        assert!(inline.contains("src/lib.rs"));
        assert_eq!(
            fs::read_to_string(output.join("AGENTS.md")).unwrap(),
            fs::read_to_string(output.join("CLAUDE.md")).unwrap()
        );
    }

    #[test]
    fn duplicate_comment_identifiers_cannot_overwrite_files() {
        let temp = tempfile::tempdir().unwrap();
        let output = temp.path().join("pr-comments");
        let duplicate = || Comment {
            source: Source::Inline,
            raw: json!({
                "id":1, "user":{"login":"reviewer"},
                "created_at":"2026-01-01T00:00:00Z", "body":"Comment"
            }),
        };
        let fetched = FetchedData {
            pr: json!({}),
            comments: vec![duplicate(), duplicate()],
        };
        let error = write_export(
            &PrRef {
                owner: "acme".into(),
                repo: "widget".into(),
                number: 7,
            },
            &ExportOptions {
                output: output.clone(),
                force: false,
            },
            &fetched,
        )
        .unwrap_err();
        assert!(error.to_string().contains("duplicate comment file"));
        assert!(!output.exists());
    }
}
