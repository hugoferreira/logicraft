# Contributing to Logicraft

## Find or report work

Search the [issues](https://github.com/hugoferreira/logicraft/issues) and
[pull requests](https://github.com/hugoferreira/logicraft/pulls) for related
work. Add a new reproduction or measurement to an existing issue when it fits.
For a bug report, include the Logicraft version or commit, your operating system,
the steps to reproduce, and the expected and observed results. Attach a small
circuit file when it helps reproduce the problem.

The [`next` backlog](https://github.com/hugoferreira/logicraft/issues?q=is%3Aissue+is%3Aopen+label%3Anext)
lists work ready to pick up. Leave a short comment identifying the part you plan
to tackle so others can coordinate with you.

## Build and verify

Use stable Rust. See the [development guide](docs/development.md) for Linux
dependencies, optional test corpora, and benchmark commands. From the
repository root, launch the app with `cargo run --release --locked`.
The workspace checks use the same commands as CI.

```sh
cargo test --workspace --locked
cargo clippy --workspace --locked --all-targets --all-features -- -D warnings
```

Add or update a focused check when behavior changes. For a performance change,
document the time and space bounds at the affected functions and measure the
same workload on both revisions. [Testing guide](docs/testing.md) ·
[Complexity guidance](docs/wow.md#document-critical-path-complexity)

## Open a pull request

Branch from `developer` and target `developer` in the PR. Link the related issue,
describe what changes for users or callers, and include the checks you ran and
their results. Put measured benchmark values in the PR with the units, revisions,
and workload. Include a screenshot when it makes a visual change easier to review.

The [Ways of Working guide](docs/wow.md) covers claims, handoffs, and how
reviewers can build on a contribution. Coding agents should also read
[`AGENTS.md`](AGENTS.md).
