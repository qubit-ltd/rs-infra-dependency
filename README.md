# rs-infra-dependency

[![Rust CI](https://github.com/qubit-ltd/rs-infra-dependency/actions/workflows/ci.yml/badge.svg)](https://github.com/qubit-ltd/rs-infra-dependency/actions/workflows/ci.yml)
[![Coverage](https://img.shields.io/endpoint?url=https://qubit-ltd.github.io/rs-infra-dependency/coverage-badge.json)](https://qubit-ltd.github.io/rs-infra-dependency/coverage/)
[![Crates.io](https://img.shields.io/crates/v/qubit-infra-dependency.svg?color=blue)](https://crates.io/crates/qubit-infra-dependency)
[![Rust](https://img.shields.io/badge/rust-1.94+-blue.svg?logo=rust)](https://www.rust-lang.org)
[![License](https://img.shields.io/badge/license-Apache%202.0-blue.svg)](LICENSE)
[![中文文档](https://img.shields.io/badge/文档-中文版-blue.svg)](README.zh_CN.md)

`rs-infra-dependency` gives an organization one small, readable baseline for
third-party Rust dependencies. It keeps direct declarations consistent and can
also require minimum versions for selected resolved packages such as security-
sensitive transitive dependencies, without replacing Cargo's resolver.

For example, a policy can require `num-bigint 0.4` across libraries, private
crates, and applications. Every project then declares `num-bigint = "0.4"`;
Cargo may adopt later `0.4.x` patches through its normal update process, but no
project can silently move to `0.5`.

## Installation

```bash
git clone https://github.com/qubit-ltd/rs-infra-dependency.git
cd rs-infra-dependency
cargo install --path .
```

This installs the generic Cargo subcommand `rs-infra-dependency`. Governed
repositories do not install the tool: local developers may install it once, and
GitHub Actions uses the reusable Action below.

## Create a baseline

Run the interactive generator in this repository:

```bash
./scripts/create-baseline.sh \
  --root /work/rust-common \
  --root /work/rust-platform \
  --internal-prefix acme- \
  --release v2026.09.13
```

Each `--root` is either a Rust project or a parent containing Rust projects.
The generator scans nested Cargo manifests recursively, skipping hidden directories,
`target`, `tests/fixtures`, and the paths in `exclude-projects`. It reads direct
declarations without resolving the dependency graph. It ignores `path` and
`workspace` dependencies and uses caller-supplied prefixes for published
first-party crates. Use `--include qubit-redis` to keep an exact package name
when excluding its prefix. For conflicts
between simple stable requirements, it selects the highest declared version
automatically, including across major versions (`^2` and `^3.0` become `^3.0`,
and `^0.9` and `^1.1.6` become `^1.1`). Other conflicts require a choice.
Simple stable requirements are written as `^major.minor`; a major-only
requirement uses the highest published minor in that major line. A prerelease
such as `=2.0.0-rc.2` keeps its declared requirement when the same major and
minor have no stable release. Explicit ranges such as `>=2.0.0-rc.12,<2.1`
are retained.

Recursive checks also discover standalone nested Cargo manifests. For archived
manifests that are evidence rather than active packages, declare their relative
directories in the parent package metadata:

```toml
[package.metadata.rs-infra-dependency]
exclude-projects = ["doc/performance-archive"]
```

Each entry excludes that directory and its descendants from recursive `check`
and `sync`; other nested Cargo projects remain included. Paths must be relative
and stay inside the project root.
It writes an immediately usable, sorted file at
`conf/policy/baselines/<release>.txt` (use a `.toml` output name for the new format):

```text
# package requirement
libc 0.2
num-bigint 0.4
serde 1.0
```

The legacy text format has no profile, exception, resolved-graph, or lockfile
rule. A non-comment line has exactly two fields: the package name and a Cargo
version requirement.

The TOML format separates direct declarations from selected resolved-package
minimums:

```toml
format = 3

[direct]
reqwest = "^0.13"
serde = "^1.0"

[resolved]
rustls = ">=0.23.45"
```

`[direct]` rules apply to `Cargo.toml`. `[resolved]` rules apply to every
matching package version recorded in the workspace `Cargo.lock`; a package
that is not present is allowed. Existing `.txt` baselines remain direct-only.

## Adopt and enforce it

Review the generated baseline, then set its release in
`conf/policy/current.toml` and list that versioned file in
`conf/manifest.json`. The project updater installs the shared policy, current
release pointer, and selected baseline from this repository's `main` branch:

```bash
./update-infra.sh --yes
```

The installed `.infra/dependency/policy.toml` contains the shared settings:

```toml
format = 3
internal-prefixes = ["qubit-"]
```

Projects do not select a baseline. The checker reads the installed
`.infra/dependency/policy/current.toml` and its versioned baseline file;
missing or invalid files fail the check. Reports identify the actual installed
baseline by release and content digest.

Check and synchronize a project:

```bash
rs-infra-dependency --project . --recursive check
rs-infra-dependency --project . --recursive sync --dry-run
rs-infra-dependency --project . --recursive sync
```

`check` rejects an external direct dependency missing from the baseline (`DP203`).
Every dependency registered in the baseline must match its requirement, including
first-party and renamed dependencies (`DP202`). Patch precision is permitted
only for matching prereleases or explicit ranges in the baseline (`DP205`).
`sync` updates crates.io version requirements in the standard and target-specific
dependency tables and in `[workspace.dependencies]`. It updates each matching
declaration, preserves features and inherited `workspace = true` entries, and
leaves path, Git, alternate-registry, and source override declarations intact.

When a TOML baseline has `[resolved]` rules, `check` validates the complete
locked graph with `cargo metadata --locked`. A checked-in `Cargo.lock` is never
changed by the checker. Library projects without a lock file use the reusable
Action's temporary lock-file mode; local checks can opt in explicitly:

```bash
rs-infra-dependency --project . --recursive check --temporary-lockfile
```

The temporary `Cargo.lock` is generated at the workspace root and removed after
the check. A resolved rule is a minimum version, for example `rustls >=0.23.45`;
all matching versions must satisfy it, while projects that do not use `rustls`
pass that rule.

Use the reusable Action in GitHub CI:

```yaml
- uses: qubit-ltd/rs-infra-dependency/.github/actions/check@<tool-commit-sha>
  with:
    project: .
```

## Patch upgrades and limits

The direct baseline is a uniform declaration policy. `num-bigint 0.4` permits
Cargo's compatible `0.4.x` updates. Selected resolved rules protect minimum
versions in the lockfile without forcing every project to use exactly one
version. Applications
that commit `Cargo.lock` should run their usual upgrade verification after a
patch release:

```bash
cargo update
cargo test
```

Changing a minor or major line is deliberate: change the central baseline,
update `conf/policy/current.toml` and `conf/manifest.json`, run each project's
`update-infra.sh`, then run `sync` and validate.
The tool does not automatically update transitive packages or replace Cargo's
resolver. It checks every matching lockfile version, including duplicates and
entries for other target platforms; `cargo audit` remains responsible for
advisories not yet represented in the baseline.

## Inventory

For a read-only multi-project inventory, use:

```bash
rs-infra-dependency inventory --root /work/rust-common --format markdown
```

The inventory is evidence for the generator; it is not a second policy format.

## Testing

```bash
# Run tests with the default feature set
cargo test

# Run tests with all declared features
cargo test --all-features

# Project CI checks
./ci-check.sh

# Check code coverage
./coverage.sh
```

## License

Copyright (c) 2025 - 2026. Haixing Hu. All rights reserved.

Licensed under the Apache License, Version 2.0. See [LICENSE](LICENSE) for the
full license text.

## Contributing

Contributions are welcome. Please follow the Rust API guidelines, keep public
API documentation and tests current, and run `./align-ci.sh` to format code and
`./ci-check.sh` to satisfy CI requirements before submitting a pull request.

## Author

**Haixing Hu** - *Qubit Co. Ltd.*

Repository: [https://github.com/qubit-ltd/rs-infra-dependency](https://github.com/qubit-ltd/rs-infra-dependency)
