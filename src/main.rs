use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use gh_pr_comments_fetch::{ExportOptions, PrRef, export_pr};

#[derive(Debug, Parser)]
#[command(version, about, long_about = None)]
struct Cli {
    /// Full GitHub pull request URL, for example <https://github.com/OWNER/REPO/pull/123>
    pr_url: String,

    /// Directory in which the Markdown export is written
    #[arg(short, long, default_value = "pr-comments")]
    output: PathBuf,

    /// Replace an existing output directory after a complete new export is ready
    #[arg(long)]
    force: bool,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let pr = PrRef::parse(&cli.pr_url)?;
    let report = export_pr(
        &pr,
        &ExportOptions {
            output: cli.output,
            force: cli.force,
        },
    )?;

    println!(
        "Exported {} comments from {} to {}",
        report.comment_count,
        pr.canonical_url(),
        report.output.display()
    );
    println!("Open {} first.", report.output.join("index.md").display());
    Ok(())
}
