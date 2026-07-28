set shell := ["bash", "-euo", "pipefail", "-c"]

alias b := build
alias r := release

# List available project commands.
default:
    @just --list

# Build the debug binary.
build:
    cargo build --locked

# Build the optimized release binary.
release:
    cargo build --release --locked

# Type-check all targets and features.
check:
    cargo check --all-targets --all-features --locked

# Run the test suite.
test:
    cargo test --all-features --locked

# Check Rust formatting without changing files.
fmt-check:
    cargo fmt --check

# Format the Rust source files.
fmt:
    cargo fmt

# Run Clippy with warnings treated as errors.
lint:
    cargo clippy --all-targets --all-features --locked -- -D warnings

# Run formatting, lint, and test gates.
verify: fmt-check lint test

# Show the program's command-line usage.
usage:
    cargo run --quiet --locked -- --help

# Fetch a PR into an output directory using the debug build.
run pr_url output="pr-comments":
    cargo run --locked -- "{{ pr_url }}" --output "{{ output }}"

# Fetch a PR and replace an existing output directory.
run-force pr_url output="pr-comments":
    cargo run --locked -- "{{ pr_url }}" --output "{{ output }}" --force

# Fetch a PR using the optimized release build.
run-release pr_url output="pr-comments":
    cargo run --release --locked -- "{{ pr_url }}" --output "{{ output }}"

# Install or update the binary in Cargo's global bin directory.
install:
    cargo install --path . --locked --force

# Remove the globally installed binary.
uninstall:
    cargo uninstall gh-pr-comments-fetch
