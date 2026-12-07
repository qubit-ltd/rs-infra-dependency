// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

//! Command-line argument types and command execution.

use std::collections::BTreeSet;

use camino::Utf8Path;
use camino::Utf8PathBuf;
use cargo_metadata::Metadata;
use clap::Parser;
use clap::Subcommand;
use clap::ValueEnum;

use crate::PolicyError;
use crate::ProjectConfig;
use crate::Report;
use crate::apply_sync;
use crate::cargo::build_toolchain;
use crate::cargo::load_workspace_metadata;
use crate::evaluate;
use crate::inventory::scan_direct_dependencies;
use crate::load_project_baseline;
use crate::plan_sync;
use crate::render_inventory_json;
use crate::render_inventory_markdown;
use crate::render_json;
use crate::render_markdown;
use crate::rules::evaluate_workspace;
use crate::scan_projects;
use crate::temporary_lockfile::TemporaryLockfile;

/// Runs the command-line interface for either the native binary or the
/// compatibility Cargo subcommand.
///
/// This function parses `arguments`, executes the selected operation, and
/// writes command output or diagnostics to the process streams. On an error it
/// terminates the process with status `1` for policy violations and selected
/// source errors, or status `2` for other command failures.
///
/// # Parameters
///
/// * `arguments` - Process arguments, including the executable name at index
///   zero.
pub fn run_cli(mut arguments: Vec<std::ffi::OsString>) {
    if arguments.get(1).is_some_and(|argument| argument == "dependency-policy") {
        arguments.remove(1);
    }
    let cli = Cli::parse_from(arguments);
    let command = cli.command_name();
    match cli.execute() {
        Ok(()) => eprintln!("✅ rs-infra-dependency: {command} succeeded"),
        Err(error) => {
            eprintln!("{error}");
            eprintln!("❌ rs-infra-dependency: {command} failed");
            std::process::exit(if matches!(error.code(), "DP001" | "DP101") {
                1
            } else {
                2
            });
        }
    }
}

/// Command-line arguments for rs-infra-dependency.
///
/// # Examples
///
/// ```
/// use camino::Utf8PathBuf;
/// use qubit_infra_dependency::cli::{Cli, Command};
///
/// let cli = Cli {
///     project: Utf8PathBuf::from("."),
///     config: None,
///     recursive: false,
///     temporary_lockfile: false,
///     command: Command::Check,
/// };
/// assert_eq!(cli.project, Utf8PathBuf::from("."));
/// ```
#[derive(Debug, Parser)]
#[command(name = "rs-infra-dependency")]
pub struct Cli {
    /// Project root to inspect.
    #[arg(long, default_value = ".")]
    pub project: Utf8PathBuf,
    /// Explicit project configuration path.
    #[arg(long)]
    pub config: Option<Utf8PathBuf>,
    /// Include Cargo manifests in nested crates for check and sync.
    #[arg(long, global = true)]
    pub recursive: bool,
    /// Generate and remove a lock file when resolved rules need one.
    #[arg(long, global = true)]
    pub temporary_lockfile: bool,
    /// Policy operation.
    #[command(subcommand)]
    pub command: Command,
}

/// Supported policy operations.
///
/// # Examples
///
/// ```
/// use qubit_infra_dependency::cli::Command;
///
/// let command = Command::Check;
/// assert!(matches!(command, Command::Check));
/// ```
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Inventory direct declarations and resolved graphs across project roots.
    Inventory {
        /// Project roots to scan. Repeat the option for multiple repositories.
        #[arg(long = "root", required = true, num_args = 1..)]
        roots: Vec<Utf8PathBuf>,
        /// Collect only direct declarations, without resolving dependency
        /// graphs.
        #[arg(long)]
        direct_only: bool,
        /// Inventory serialization format.
        #[arg(long, value_enum, default_value_t = ReportFormat::Markdown)]
        format: ReportFormat,
        /// Optional output file; stdout is used when omitted.
        #[arg(long)]
        output: Option<Utf8PathBuf>,
    },
    /// Check a project against its selected baseline.
    Check,
    /// Render the policy report.
    Report {
        /// Report serialization format.
        #[arg(long, value_enum, default_value_t = ReportFormat::Markdown)]
        format: ReportFormat,
    },
    /// Plan or apply safe dependency-version edits.
    Sync {
        /// Print edits without writing files.
        #[arg(long)]
        dry_run: bool,
    },
    /// Update prefixed dependencies from crates.io or newer local crates.
    UpdatePrefix {
        /// Crate name prefix. Repeat to select multiple prefixes.
        #[arg(long = "prefix", required = true, action = clap::ArgAction::Append)]
        prefixes: Vec<String>,
        /// Print the planned manifest edits without writing files.
        #[arg(long)]
        dry_run: bool,
    },
}

/// Output formats supported by report.
///
/// # Examples
///
/// ```
/// use qubit_infra_dependency::cli::ReportFormat;
///
/// assert!(matches!(ReportFormat::Json, ReportFormat::Json));
/// ```
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ReportFormat {
    /// Human-readable Markdown.
    Markdown,
    /// Machine-readable JSON.
    Json,
}

impl Cli {
    /// Returns the stable command name used in completion diagnostics.
    #[must_use]
    #[inline]
    fn command_name(&self) -> &'static str {
        match &self.command {
            Command::Inventory { .. } => "inventory",
            Command::Check => "check",
            Command::Report { .. } => "report",
            Command::Sync { .. } => "sync",
            Command::UpdatePrefix { .. } => "update-prefix",
        }
    }

    /// Loads and validates the selected project configuration.
    ///
    /// # Errors
    ///
    /// Returns a [`PolicyError`] when the configuration file cannot be read,
    /// parsed, or validated.
    ///
    /// # Returns
    ///
    /// Returns the validated project configuration.
    pub fn load_config(&self) -> Result<ProjectConfig, PolicyError> {
        ProjectConfig::load(&self.project, self.config.as_deref())
    }

    /// Executes the selected command and writes successful output to stdout.
    ///
    /// # Errors
    ///
    /// Returns a [`PolicyError`] when configuration, baseline loading,
    /// evaluation, rendering, or synchronization fails. A failed policy check
    /// is returned as [`PolicyError::PolicyViolation`].
    ///
    /// # Returns
    ///
    /// Returns `Ok(())` after the command completes successfully.
    pub fn execute(&self) -> Result<(), PolicyError> {
        if let Command::UpdatePrefix { prefixes, dry_run } = &self.command {
            return crate::prefix_update::update_prefix_dependencies(&self.project, prefixes, *dry_run);
        }
        if let Command::Inventory {
            roots,
            direct_only,
            format,
            output,
        } = &self.command
        {
            let inventory = if *direct_only {
                scan_direct_dependencies(roots)?
            } else {
                scan_projects(roots)?
            };
            let text = match format {
                ReportFormat::Json => render_inventory_json(&inventory)?,
                ReportFormat::Markdown => render_inventory_markdown(&inventory),
            };
            if let Some(path) = output {
                std::fs::write(path.as_std_path(), format!("{text}\n")).map_err(|source| PolicyError::ReadConfig {
                    path: path.to_string(),
                    source,
                })?;
            } else {
                println!("{text}");
            }
            return Ok(());
        }
        let config = self.load_config()?;
        let baseline = load_project_baseline(&self.project)?;
        let needs_lock =
            baseline.baseline.has_resolved_rules() && matches!(self.command, Command::Check | Command::Report { .. });
        let workspaces = if self.recursive && matches!(self.command, Command::Check | Command::Sync { .. }) {
            discover_workspaces(&self.project, matches!(self.command, Command::Sync { .. }))?
        } else {
            Vec::new()
        };
        match &self.command {
            Command::Inventory { .. } => unreachable!("inventory handled before baseline loading"),
            Command::UpdatePrefix { .. } => {
                unreachable!("prefix update handled before baseline loading")
            }
            Command::Check => {
                let mut violations = 0;
                let targets = if self.recursive {
                    workspaces
                        .into_iter()
                        .map(|(project, metadata)| (project, Some(metadata)))
                        .collect()
                } else {
                    vec![(self.project.clone(), None)]
                };
                for (project, metadata) in targets {
                    let temporary_lockfile = TemporaryLockfile::prepare(&project, needs_lock, self.temporary_lockfile)?;
                    let evaluation = match metadata {
                        Some(metadata) => evaluate_workspace(&project, metadata, &config, &baseline)?,
                        None => evaluate(&project, &config, &baseline)?,
                    };
                    for violation in &evaluation.violations {
                        eprintln!(
                            "{}: [{}] {}: {}",
                            project, violation.code, violation.crate_name, violation.message
                        );
                    }
                    violations += evaluation.violations.len();
                    if let Some(lockfile) = temporary_lockfile {
                        lockfile.cleanup()?;
                    }
                }
                if violations == 0 {
                    Ok(())
                } else {
                    Err(PolicyError::PolicyViolation { count: violations })
                }
            }
            Command::Report { format } => {
                let temporary_lockfile =
                    TemporaryLockfile::prepare(&self.project, needs_lock, self.temporary_lockfile)?;
                let evaluation = evaluate(&self.project, &config, &baseline)?;
                let report = Report::from_evaluation(evaluation, &baseline);
                let text = match format {
                    ReportFormat::Json => render_json(&report)?,
                    ReportFormat::Markdown => render_markdown(&report),
                };
                println!("{text}");
                if let Some(lockfile) = temporary_lockfile {
                    lockfile.cleanup()?;
                }
                Ok(())
            }
            Command::Sync { dry_run } => {
                let mut plan = crate::SyncPlan {
                    manifest_edits: Vec::new(),
                    lock_updates: Vec::new(),
                    blocked: Vec::new(),
                };
                let mut manifests = BTreeSet::new();
                if self.recursive {
                    for (_, metadata) in &workspaces {
                        manifests.insert(metadata.workspace_root.as_path());
                        manifests.extend(
                            metadata
                                .workspace_packages()
                                .iter()
                                .filter_map(|package| package.manifest_path.parent()),
                        );
                    }
                } else {
                    manifests.insert(self.project.as_path());
                }
                for project in manifests {
                    let next = plan_sync(project, &baseline.baseline)?;
                    plan.manifest_edits.extend(next.manifest_edits);
                    plan.lock_updates.extend(next.lock_updates);
                    plan.blocked.extend(next.blocked);
                }
                for edit in &plan.manifest_edits {
                    println!("{}: {}: {} -> {}", edit.path, edit.dependency, edit.old, edit.new);
                }
                if *dry_run { Ok(()) } else { apply_sync(&plan) }
            }
        }
    }
}

/// Groups recursively discovered projects by Cargo workspace and keeps one
/// metadata snapshot per workspace, including members under ignored
/// directories.
///
/// # Parameters
///
/// * `root` - Project root whose nested workspaces should be discovered.
/// * `allow_missing_defaults` - Whether a missing toolchain configuration is
///   tolerated while preparing synchronization workspaces.
///
/// # Errors
///
/// Returns a [`PolicyError`] when project discovery, toolchain loading, or
/// Cargo workspace metadata loading fails.
///
/// # Returns
///
/// Returns each discovered workspace once, paired with its metadata snapshot.
fn discover_workspaces(
    root: &Utf8Path,
    allow_missing_defaults: bool,
) -> Result<Vec<(Utf8PathBuf, Metadata)>, PolicyError> {
    let mut covered = BTreeSet::new();
    let mut workspaces = Vec::new();
    for project in discover_projects(root)? {
        let canonical = project.canonicalize_utf8().map_err(|source| PolicyError::ReadConfig {
            path: project.to_string(),
            source,
        })?;
        if covered.contains(&canonical) {
            continue;
        }
        let toolchain = match build_toolchain(&project) {
            Ok(toolchain) => Some(toolchain),
            // Sync has historically worked without a configured toolchain.
            Err(PolicyError::ReadConfig { source, .. })
                if allow_missing_defaults && source.kind() == std::io::ErrorKind::NotFound =>
            {
                None
            }
            Err(error) => return Err(error),
        };
        let metadata = load_workspace_metadata(&project, toolchain.as_deref())?;
        if covered.insert(metadata.workspace_root.clone()) {
            covered.extend(
                metadata
                    .workspace_packages()
                    .iter()
                    .filter_map(|package| package.manifest_path.parent().map(Utf8Path::to_owned)),
            );
            workspaces.push((project, metadata));
        }
    }
    Ok(workspaces)
}

/// Discovers nested Cargo projects while honoring explicit archive exclusions.
///
/// Hidden directories, build output, test fixtures, and configured archive
/// paths are not traversed.
///
/// # Errors
///
/// Returns a [`PolicyError`] when a directory cannot be read, its manifest
/// configuration is invalid, or a nested path is not valid UTF-8.
///
/// # Parameters
///
/// * `root` - Project root whose nested Cargo projects should be found.
///
/// # Returns
///
/// Returns the root followed by all discovered nested project directories.
fn discover_projects(root: &camino::Utf8Path) -> Result<Vec<Utf8PathBuf>, PolicyError> {
    let excluded_projects = excluded_projects(root)?;
    let mut projects = vec![root.to_owned()];
    let mut pending = vec![root.to_owned()];
    while let Some(directory) = pending.pop() {
        let entries = std::fs::read_dir(directory.as_std_path()).map_err(|source| PolicyError::ReadConfig {
            path: directory.to_string(),
            source,
        })?;
        for entry in entries {
            let entry = entry.map_err(|source| PolicyError::ReadConfig {
                path: directory.to_string(),
                source,
            })?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.')
                || name == "target"
                || (name == "fixtures" && directory.file_name() == Some("tests"))
            {
                continue;
            }
            let file_type = entry.file_type().map_err(|source| PolicyError::ReadConfig {
                path: entry.path().display().to_string(),
                source,
            })?;
            if !file_type.is_dir() {
                continue;
            }
            let path = Utf8PathBuf::from_path_buf(entry.path()).map_err(|path| PolicyError::Sync {
                message: format!("nested crate path is not UTF-8: {}", path.display()),
            })?;
            let relative = path.strip_prefix(root).map_err(|_| PolicyError::Sync {
                message: format!("nested crate path escaped project root: {path}"),
            })?;
            if excluded_projects
                .iter()
                .any(|excluded| relative == excluded || relative.starts_with(excluded))
            {
                continue;
            }
            if path.join("Cargo.toml").is_file() {
                projects.push(path.clone());
            }
            pending.push(path);
        }
    }
    projects[1..].sort();
    Ok(projects)
}

/// Reads project-specific nested crate paths that recursive checks must omit.
///
/// Paths are declared in the root package manifest under
/// `package.metadata.rs-infra-dependency.exclude-projects`. Excluding a path
/// also excludes all nested directories below it.
///
/// # Errors
///
/// Returns a [`PolicyError`] when the root manifest cannot be read, is invalid,
/// or contains an empty, absolute, or parent-traversing excluded path.
///
/// # Parameters
///
/// * `root` - Project root containing the `Cargo.toml` to inspect.
///
/// # Returns
///
/// Returns the validated paths relative to the project root.
fn excluded_projects(root: &camino::Utf8Path) -> Result<Vec<Utf8PathBuf>, PolicyError> {
    let manifest = root.join("Cargo.toml");
    let text = match std::fs::read_to_string(manifest.as_std_path()) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => {
            return Err(PolicyError::ReadConfig {
                path: manifest.to_string(),
                source,
            });
        }
    };
    let value: toml::Value = toml::from_str(&text).map_err(|source| PolicyError::ParseConfig {
        path: manifest.to_string(),
        source,
    })?;
    let Some(excluded) = value
        .get("package")
        .and_then(|package| package.get("metadata"))
        .and_then(|metadata| metadata.get("rs-infra-dependency"))
        .and_then(|configuration| configuration.get("exclude-projects"))
    else {
        return Ok(Vec::new());
    };
    let excluded = excluded.as_array().ok_or_else(|| PolicyError::InvalidConfig {
        code: "DP001",
        message: "package.metadata.rs-infra-dependency.exclude-projects must be an array of relative paths".into(),
    })?;
    excluded
        .iter()
        .map(|entry| {
            let path = entry.as_str().ok_or_else(|| PolicyError::InvalidConfig {
                code: "DP001",
                message: "package.metadata.rs-infra-dependency.exclude-projects must contain only strings".into(),
            })?;
            let path = camino::Utf8Path::new(path);
            if path.as_str().is_empty()
                || path == "."
                || path.is_absolute()
                || path.components().any(|component| component.as_str() == "..")
            {
                return Err(PolicyError::InvalidConfig {
                    code: "DP001",
                    message: format!("excluded project path must stay below the project root: {path}"),
                });
            }
            Ok(path.to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;

    use super::discover_projects;
    use super::excluded_projects;

    #[test]
    fn test_discovers_nested_crates_and_skips_ignored_directories() {
        let temporary = tempfile::tempdir().expect("temporary project");
        let root = Utf8PathBuf::from_path_buf(temporary.path().to_owned()).expect("UTF-8 root");
        for relative in [
            "zeta",
            "alpha",
            "target/ignored",
            ".hidden/ignored",
            "tests/fixtures/ignored",
        ] {
            let directory = root.join(relative);
            std::fs::create_dir_all(&directory).expect("nested directory");
            std::fs::write(directory.join("Cargo.toml"), "[package]\nname = \"nested\"\n").expect("manifest");
        }

        let projects = discover_projects(&root).expect("discover nested crates");

        assert_eq!(projects, vec![root.clone(), root.join("alpha"), root.join("zeta")]);
    }

    #[test]
    fn test_recursive_discovery_skips_explicit_archive_and_keeps_other_nested_crates() {
        let temporary = tempfile::tempdir().expect("temporary project");
        let root = Utf8PathBuf::from_path_buf(temporary.path().to_owned()).expect("UTF-8 root");
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"root\"\nversion = \"0.1.0\"\n\n[package.metadata.rs-infra-dependency]\nexclude-projects = [\"doc/archive\"]\n",
        )
        .expect("root manifest");
        for relative in [
            "active",
            "doc/archive/baseline",
            "doc/archive/candidate",
            "doc/archive-copy",
        ] {
            let directory = root.join(relative);
            std::fs::create_dir_all(&directory).expect("nested directory");
            std::fs::write(directory.join("Cargo.toml"), "[package]\nname = \"nested\"\n").expect("manifest");
        }

        let projects = discover_projects(&root).expect("discover nested crates");

        assert_eq!(
            projects,
            vec![root.clone(), root.join("active"), root.join("doc/archive-copy")]
        );
    }

    #[test]
    fn test_excluded_project_paths_cannot_escape_or_replace_the_project_root() {
        let temporary = tempfile::tempdir().expect("temporary project");
        let root = Utf8PathBuf::from_path_buf(temporary.path().to_owned()).expect("UTF-8 root");
        for path in ["", ".", "../outside", "/absolute/path"] {
            std::fs::write(
                root.join("Cargo.toml"),
                format!(
                    "[package]\nname = \"root\"\nversion = \"0.1.0\"\n\n[package.metadata.rs-infra-dependency]\nexclude-projects = [{path:?}]\n"
                ),
            )
            .expect("root manifest");

            let error = excluded_projects(&root).expect_err("unsafe path should be rejected");

            assert_eq!(error.code(), "DP001");
            assert!(error.to_string().contains("excluded project path"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_reports_discovery_errors_for_missing_roots_and_non_utf8_nested_paths() {
        use std::os::unix::ffi::OsStringExt;

        let temporary = tempfile::tempdir().expect("temporary project");
        let root = Utf8PathBuf::from_path_buf(temporary.path().to_owned()).expect("UTF-8 root");
        let missing = root.join("missing");
        let error = discover_projects(&missing).expect_err("missing root should fail");
        assert_eq!(error.code(), "DP001");

        let non_utf8_name = std::ffi::OsString::from_vec(vec![b'n', b'o', b'n', b'-', 0xff]);
        std::fs::create_dir(root.as_std_path().join(non_utf8_name)).expect("non-UTF-8 nested directory");
        let error = discover_projects(&root).expect_err("non-UTF-8 nested path should fail");
        assert_eq!(error.code(), "DP301");
        assert!(error.to_string().contains("nested crate path is not UTF-8"));
    }
}
