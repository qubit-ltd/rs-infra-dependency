// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

//! Prefix-based dependency source selection and manifest updates.

use std::collections::HashMap;
use std::process::Command;

use camino::Utf8Path;
use camino::Utf8PathBuf;
use semver::Version;
use semver::VersionReq;
use toml_edit::DocumentMut;
use toml_edit::InlineTable;
use toml_edit::Item;
use toml_edit::TableLike;
use toml_edit::Value;
use toml_edit::value;

use crate::PolicyError;

#[path = "prefix_update/internal/change.rs"]
mod change;
#[path = "prefix_update/internal/dependency_source.rs"]
mod dependency_source;
#[path = "prefix_update/internal/local_crate.rs"]
mod local_crate;
#[path = "prefix_update/internal/manifest_plan.rs"]
mod manifest_plan;

use change::Change;
use dependency_source::DependencySource;
use local_crate::LocalCrate;
use manifest_plan::ManifestPlan;

/// Updates matching dependencies in every Cargo manifest below `project`.
///
/// Local crates found in ancestor directories take precedence only when their
/// stable version is newer than the latest stable crates.io release. Changes
/// are planned for all manifests before any file is written.
///
/// # Errors
///
/// Returns [`PolicyError::PrefixUpdate`] when a manifest is invalid, a
/// registry version cannot be queried, or a selected dependency cannot be
/// rewritten safely.
///
/// # Parameters
///
/// * `project` - Project root whose Cargo manifests are updated.
/// * `prefixes` - Dependency name prefixes selecting the declarations to
///   update.
/// * `dry_run` - When true, prints planned edits without writing manifests.
///
/// # Returns
///
/// Returns `Ok(())` after every selected manifest has been planned and, unless
/// `dry_run` is true, written.
pub(crate) fn update_prefix_dependencies(
    project: &Utf8Path,
    prefixes: &[String],
    dry_run: bool,
) -> Result<(), PolicyError> {
    if prefixes.is_empty() || prefixes.iter().any(|prefix| prefix.is_empty()) {
        return Err(update_error("at least one nonempty dependency prefix is required"));
    }
    let project = project
        .canonicalize_utf8()
        .map_err(|error| update_error(format!("failed to resolve project directory {project}: {error}")))?;
    let manifests = discover_manifests(&project)?;
    let mut latest_versions = HashMap::new();
    let mut local_crates = HashMap::new();
    let mut plans = Vec::new();

    for manifest in manifests {
        let source = std::fs::read_to_string(manifest.as_std_path())
            .map_err(|error| update_error(format!("failed to read manifest {manifest}: {error}")))?;
        let mut document = source
            .parse::<DocumentMut>()
            .map_err(|error| update_error(format!("failed to parse manifest {manifest}: {error}")))?;
        let mut changes = Vec::new();
        update_document(
            &mut document,
            &manifest,
            &project,
            prefixes,
            &mut latest_versions,
            &mut local_crates,
            &mut changes,
        )?;
        if !changes.is_empty() {
            plans.push(ManifestPlan {
                path: manifest,
                document,
                changes,
            });
        }
    }

    for plan in &plans {
        for change in &plan.changes {
            println!(
                "{}: {}: {} -> {}",
                change.manifest, change.package, change.old, change.new
            );
        }
    }
    if dry_run {
        return Ok(());
    }
    for plan in plans {
        std::fs::write(plan.path.as_std_path(), plan.document.to_string())
            .map_err(|error| update_error(format!("failed to write manifest {}: {error}", plan.path)))?;
    }
    Ok(())
}

/// Collects dependency declarations from every dependency table in one
/// manifest.
///
/// # Parameters
///
/// * `document` - Parsed manifest to inspect and update in memory.
/// * `manifest` - Path used to identify planned edits.
/// * `project` - Canonical project root used to identify internal paths.
/// * `prefixes` - Dependency prefixes selected by the caller.
/// * `latest_versions` - Per-package registry version cache for this update.
/// * `local_crates` - Per-package local source cache for this update.
/// * `changes` - Output list receiving each changed declaration.
///
/// # Returns
///
/// Returns `Ok(())` after processing the standard, workspace, and target
/// dependency tables.
///
/// # Errors
///
/// Returns a prefix-update error if a selected declaration cannot be resolved
/// or rewritten.
fn update_document(
    document: &mut DocumentMut,
    manifest: &Utf8Path,
    project: &Utf8Path,
    prefixes: &[String],
    latest_versions: &mut HashMap<String, Option<Version>>,
    local_crates: &mut HashMap<(Utf8PathBuf, String, Option<Utf8PathBuf>), Option<LocalCrate>>,
    changes: &mut Vec<Change>,
) -> Result<(), PolicyError> {
    for table_name in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(table) = document.get_mut(table_name).and_then(Item::as_table_like_mut) {
            update_dependency_table(
                table,
                manifest,
                project,
                prefixes,
                latest_versions,
                local_crates,
                changes,
            )?;
        }
    }
    if let Some(workspace) = document.get_mut("workspace").and_then(Item::as_table_like_mut)
        && let Some(table) = workspace.get_mut("dependencies").and_then(Item::as_table_like_mut)
    {
        update_dependency_table(
            table,
            manifest,
            project,
            prefixes,
            latest_versions,
            local_crates,
            changes,
        )?;
    }
    if let Some(targets) = document.get_mut("target").and_then(Item::as_table_like_mut) {
        let target_names: Vec<_> = targets.iter().map(|(name, _)| name.to_owned()).collect();
        for target_name in target_names {
            let Some(target) = targets.get_mut(&target_name).and_then(Item::as_table_like_mut) else {
                continue;
            };
            for table_name in ["dependencies", "dev-dependencies", "build-dependencies"] {
                if let Some(table) = target.get_mut(table_name).and_then(Item::as_table_like_mut) {
                    update_dependency_table(
                        table,
                        manifest,
                        project,
                        prefixes,
                        latest_versions,
                        local_crates,
                        changes,
                    )?;
                }
            }
        }
    }
    Ok(())
}

/// Plans updates for matching entries in one Cargo dependency table.
///
/// # Parameters
///
/// * `table` - Dependency table to inspect and mutate.
/// * `manifest` - Manifest path associated with the table.
/// * `project` - Canonical project root used to identify internal paths.
/// * `prefixes` - Dependency prefixes selected by the caller.
/// * `latest_versions` - Per-package registry version cache.
/// * `local_crates` - Per-package local source cache.
/// * `changes` - Output list receiving changed declarations.
///
/// # Returns
///
/// Returns `Ok(())` after all selected entries are planned.
///
/// # Errors
///
/// Returns a prefix-update error if a selected dependency cannot be resolved
/// or safely rewritten.
fn update_dependency_table(
    table: &mut dyn TableLike,
    manifest: &Utf8Path,
    project: &Utf8Path,
    prefixes: &[String],
    latest_versions: &mut HashMap<String, Option<Version>>,
    local_crates: &mut HashMap<(Utf8PathBuf, String, Option<Utf8PathBuf>), Option<LocalCrate>>,
    changes: &mut Vec<Change>,
) -> Result<(), PolicyError> {
    let manifest_dir = manifest
        .parent()
        .ok_or_else(|| update_error(format!("manifest has no parent directory: {manifest}")))?;
    let names: Vec<_> = table.iter().map(|(name, _)| name.to_owned()).collect();
    for dependency_key in names {
        let Some(item) = table.get(&dependency_key) else {
            continue;
        };
        let package = dependency_package_name(item, &dependency_key);
        if !prefixes.iter().any(|prefix| package.starts_with(prefix)) || uses_workspace_dependency(item) {
            continue;
        }
        let declared_path = dependency_path(item);
        let (source, version) = if let Some(path) = declared_path.as_deref()
            && let Ok(resolved) = manifest_dir.join(path).canonicalize_utf8()
            && resolved.starts_with(project)
            && let Some((name, version)) = read_package(&resolved.join("Cargo.toml"))?
            && name == package
        {
            (DependencySource::Path(path.to_owned()), version)
        } else {
            let cache_key = (manifest_dir.to_owned(), package.clone(), declared_path.clone());
            if !local_crates.contains_key(&cache_key) {
                local_crates.insert(
                    cache_key.clone(),
                    find_local_crate(manifest_dir, &package, declared_path.as_deref())?,
                );
            }
            let local = local_crates.get(&cache_key).cloned().flatten();
            if !latest_versions.contains_key(&package) {
                latest_versions.insert(package.clone(), latest_stable_version(&package)?);
            }
            let latest = latest_versions.get(&package).cloned().flatten();
            if local.is_none() && latest.is_none() && has_prerelease_requirement(item) {
                continue;
            }
            match (local, latest) {
                (Some(local), Some(latest)) if local.version > latest => (
                    DependencySource::Path(relative_path(manifest_dir, &local.path)?),
                    local.version,
                ),
                (Some(local), None) => (
                    DependencySource::Path(relative_path(manifest_dir, &local.path)?),
                    local.version,
                ),
                (_, Some(latest)) => (DependencySource::Registry, latest),
                (None, None) => {
                    return Err(update_error(format!(
                        "crate {package} has no crates.io release and no matching local repository"
                    )));
                }
            }
        };
        let requirement = if version.pre.is_empty() {
            format!("^{}.{}", version.major, version.minor)
        } else {
            format!("^{version}")
        };
        let item = table.get_mut(&dependency_key).expect("dependency key came from table");
        let old = item.to_string();
        update_dependency_item(item, &requirement, &source)?;
        let new = item.to_string();
        if old != new {
            let source_label = match source {
                DependencySource::Registry => "crates.io".to_owned(),
                DependencySource::Path(path) => format!("path {}", path),
            };
            changes.push(Change {
                manifest: manifest.to_owned(),
                package: package.clone(),
                old,
                new: format!("{new} ({source_label})"),
            });
        }
    }
    Ok(())
}

/// Returns the effective package name for a dependency declaration.
///
/// # Parameters
///
/// * `item` - Cargo dependency value, possibly containing a `package` rename.
/// * `key` - Manifest key used when no rename is present.
///
/// # Returns
///
/// Returns the renamed package name when present, or `key` otherwise.
fn dependency_package_name(item: &Item, key: &str) -> String {
    dependency_table(item)
        .and_then(|table| table.get("package"))
        .and_then(Item::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| key.to_owned())
}

/// Reads an optional local path from a dependency declaration.
///
/// # Parameters
///
/// * `item` - Cargo dependency value to inspect.
///
/// # Returns
///
/// Returns the declared path when the value is a table with a string `path`.
fn dependency_path(item: &Item) -> Option<Utf8PathBuf> {
    dependency_table(item)
        .and_then(|table| table.get("path"))
        .and_then(Item::as_str)
        .map(Utf8PathBuf::from)
}

/// Reports whether a declaration pins a prerelease version requirement.
///
/// # Parameters
///
/// * `item` - Cargo dependency value to inspect.
///
/// # Returns
///
/// Returns true when a valid parsed requirement contains a prerelease
/// comparator.
fn has_prerelease_requirement(item: &Item) -> bool {
    let requirement = item.as_str().or_else(|| {
        dependency_table(item)
            .and_then(|table| table.get("version"))
            .and_then(Item::as_str)
    });
    requirement
        .and_then(|requirement| VersionReq::parse(requirement).ok())
        .is_some_and(|requirement| {
            requirement
                .comparators
                .iter()
                .any(|comparator| !comparator.pre.is_empty())
        })
}

/// Reports whether a dependency entry inherits from workspace dependencies.
///
/// # Parameters
///
/// * `item` - Cargo dependency value to inspect.
///
/// # Returns
///
/// Returns true when the entry sets `workspace = true`.
fn uses_workspace_dependency(item: &Item) -> bool {
    dependency_table(item)
        .and_then(|table| table.get("workspace"))
        .and_then(Item::as_bool)
        == Some(true)
}

/// Views either supported dependency-table representation uniformly.
///
/// # Parameters
///
/// * `item` - Cargo dependency value to inspect.
///
/// # Returns
///
/// Returns a table-like view for inline or regular tables, and `None` for
/// other values.
fn dependency_table(item: &Item) -> Option<&dyn TableLike> {
    item.as_inline_table()
        .map(|table| table as &dyn TableLike)
        .or_else(|| item.as_table().map(|table| table as &dyn TableLike))
}

/// Rewrites one dependency value while retaining its supported table form.
///
/// # Parameters
///
/// * `item` - Dependency declaration to update.
/// * `requirement` - New Cargo requirement string.
/// * `source` - Registry or local path source selected for the dependency.
///
/// # Returns
///
/// Returns `Ok(())` after applying the version and source fields.
///
/// # Errors
///
/// Returns a prefix-update error when the declaration has an unsupported
/// value shape.
fn update_dependency_item(item: &mut Item, requirement: &str, source: &DependencySource) -> Result<(), PolicyError> {
    match item {
        Item::Value(Value::String(_)) => match source {
            DependencySource::Registry => *item = value(requirement),
            DependencySource::Path(path) => {
                let mut table = InlineTable::new();
                table.insert("version", Value::from(requirement));
                table.insert("path", Value::from(path.as_str()));
                *item = Item::Value(Value::InlineTable(table));
            }
        },
        Item::Value(Value::InlineTable(table)) => update_inline_table(table, requirement, source),
        Item::Table(table) => update_table(table, requirement, source),
        _ => {
            return Err(update_error(
                "dependency declaration is not a supported string or table",
            ));
        }
    }
    Ok(())
}

/// Sets the version and source fields in an inline dependency table.
///
/// # Parameters
///
/// * `table` - Inline table to update.
/// * `requirement` - New Cargo requirement string.
/// * `source` - Registry or local path source selected for the dependency.
fn update_inline_table(table: &mut InlineTable, requirement: &str, source: &DependencySource) {
    table.insert("version", Value::from(requirement));
    match source {
        DependencySource::Registry => remove_source_keys(table),
        DependencySource::Path(path) => {
            remove_git_keys(table);
            table.insert("path", Value::from(path.as_str()));
        }
    }
}

/// Sets the version and source fields in a regular dependency table.
///
/// # Parameters
///
/// * `table` - Table-like declaration to update.
/// * `requirement` - New Cargo requirement string.
/// * `source` - Registry or local path source selected for the dependency.
fn update_table(table: &mut dyn TableLike, requirement: &str, source: &DependencySource) {
    table.insert("version", value(requirement));
    match source {
        DependencySource::Registry => remove_source_keys(table),
        DependencySource::Path(path) => {
            remove_git_keys(table);
            table.insert("path", value(path.as_str()));
        }
    }
}

/// Removes fields that select a dependency source, including path and Git data.
///
/// # Parameters
///
/// * `table` - Dependency table to clear of source-selection fields.
fn remove_source_keys(table: &mut dyn TableLike) {
    for key in ["path", "git", "branch", "tag", "rev", "registry", "registry-index"] {
        table.remove(key);
    }
}

/// Removes Git and registry selectors while retaining an explicitly set path.
///
/// # Parameters
///
/// * `table` - Dependency table to clear of Git and registry fields.
fn remove_git_keys(table: &mut dyn TableLike) {
    for key in ["git", "branch", "tag", "rev", "registry", "registry-index"] {
        table.remove(key);
    }
}

/// Finds Cargo manifests recursively below a project root.
///
/// Hidden directories and `target` are skipped; the root manifest is always
/// included.
///
/// # Parameters
///
/// * `root` - Project root to scan.
///
/// # Returns
///
/// Returns sorted, de-duplicated manifest paths.
///
/// # Errors
///
/// Returns a prefix-update error if a directory cannot be read or a path is
/// not valid UTF-8.
fn discover_manifests(root: &Utf8Path) -> Result<Vec<Utf8PathBuf>, PolicyError> {
    let mut manifests = vec![root.join("Cargo.toml")];
    let mut pending = vec![root.to_owned()];
    while let Some(directory) = pending.pop() {
        let entries = std::fs::read_dir(directory.as_std_path())
            .map_err(|error| update_error(format!("failed to read directory {directory}: {error}")))?;
        for entry in entries {
            let entry =
                entry.map_err(|error| update_error(format!("failed to read an entry in {directory}: {error}")))?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || name == "target" {
                continue;
            }
            let file_type = entry
                .file_type()
                .map_err(|error| update_error(format!("failed to inspect {}: {error}", entry.path().display())))?;
            if !file_type.is_dir() {
                continue;
            }
            let path = Utf8PathBuf::from_path_buf(entry.path())
                .map_err(|path| update_error(format!("project path is not UTF-8: {}", path.display())))?;
            if path.join("Cargo.toml").is_file() {
                manifests.push(path.join("Cargo.toml"));
            }
            pending.push(path);
        }
    }
    manifests.sort();
    manifests.dedup();
    Ok(manifests)
}

/// Finds the newest stable local package matching a dependency.
///
/// An explicitly declared path is considered first, then sibling directories
/// from the manifest directory through its ancestors.
///
/// # Parameters
///
/// * `manifest_dir` - Directory of the manifest declaring the dependency.
/// * `package` - Effective package name to find.
/// * `declared_path` - Optional path declared by the dependency itself.
///
/// # Returns
///
/// Returns the newest matching stable local crate, if one exists.
///
/// # Errors
///
/// Returns a prefix-update error if a directory cannot be scanned or read.
fn find_local_crate(
    manifest_dir: &Utf8Path,
    package: &str,
    declared_path: Option<&Utf8Path>,
) -> Result<Option<LocalCrate>, PolicyError> {
    let mut newest: Option<LocalCrate> = None;
    if let Some(path) = declared_path {
        let candidate_dir = manifest_dir.join(path);
        let candidate_manifest = candidate_dir.join("Cargo.toml");
        if candidate_manifest.is_file()
            && let Some((candidate_name, version)) = read_package(&candidate_manifest)?
            && candidate_name == package
            && version.pre.is_empty()
        {
            newest = Some(LocalCrate {
                path: candidate_dir,
                version,
            });
        }
    }
    let mut ancestor = Some(manifest_dir);
    while let Some(directory) = ancestor {
        let entries = std::fs::read_dir(directory.as_std_path())
            .map_err(|error| update_error(format!("failed to scan ancestor directory {directory}: {error}")))?;
        for entry in entries {
            let entry =
                entry.map_err(|error| update_error(format!("failed to read an entry in {directory}: {error}")))?;
            let file_type = entry
                .file_type()
                .map_err(|error| update_error(format!("failed to inspect {}: {error}", entry.path().display())))?;
            if !file_type.is_dir() {
                continue;
            }
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') || name == "target" {
                continue;
            }
            let candidate_dir = Utf8PathBuf::from_path_buf(entry.path())
                .map_err(|path| update_error(format!("local crate path is not UTF-8: {}", path.display())))?;
            let candidate_manifest = candidate_dir.join("Cargo.toml");
            if !candidate_manifest.is_file() {
                continue;
            }
            let Some((candidate_name, version)) = read_package(&candidate_manifest)? else {
                continue;
            };
            if candidate_name != package || !version.pre.is_empty() {
                continue;
            }
            let candidate = LocalCrate {
                path: candidate_dir,
                version,
            };
            if newest
                .as_ref()
                .is_none_or(|current| candidate.version > current.version)
            {
                newest = Some(candidate);
            }
        }
        ancestor = directory.parent();
    }
    Ok(newest)
}

/// Reads a package name and stable version from a Cargo manifest.
///
/// Invalid, unreadable, or version-incomplete manifests are ignored because
/// they cannot identify a usable local crate.
///
/// # Parameters
///
/// * `manifest` - Manifest path to inspect.
///
/// # Returns
///
/// Returns the package name and parsed version when both are available.
fn read_package(manifest: &Utf8Path) -> Result<Option<(String, Version)>, PolicyError> {
    let Ok(text) = std::fs::read_to_string(manifest.as_std_path()) else {
        return Ok(None);
    };
    let Ok(document) = toml::from_str::<toml::Value>(&text) else {
        return Ok(None);
    };
    let Some(package) = document.get("package").and_then(toml::Value::as_table) else {
        return Ok(None);
    };
    let Some(name) = package.get("name").and_then(toml::Value::as_str) else {
        return Ok(None);
    };
    let version = package
        .get("version")
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .or_else(|| {
            let inherited = package
                .get("version")
                .and_then(toml::Value::as_table)
                .and_then(|item| item.get("workspace"))
                .and_then(toml::Value::as_bool)
                == Some(true);
            if inherited {
                manifest.parent().and_then(workspace_version)
            } else {
                None
            }
        });
    let Some(version) = version else {
        return Ok(None);
    };
    let Ok(version) = Version::parse(&version) else {
        return Ok(None);
    };
    Ok(Some((name.to_owned(), version)))
}

/// Finds a workspace package version declared by an ancestor manifest.
///
/// # Parameters
///
/// * `package_dir` - Package directory from which to search upward.
///
/// # Returns
///
/// Returns the first workspace package version found, if any.
fn workspace_version(package_dir: &Utf8Path) -> Option<String> {
    let mut ancestor = Some(package_dir);
    while let Some(directory) = ancestor {
        let manifest = directory.join("Cargo.toml");
        if let Ok(text) = std::fs::read_to_string(manifest.as_std_path())
            && let Ok(document) = toml::from_str::<toml::Value>(&text)
            && let Some(version) = document
                .get("workspace")
                .and_then(toml::Value::as_table)
                .and_then(|workspace| workspace.get("package"))
                .and_then(toml::Value::as_table)
                .and_then(|package| package.get("version"))
                .and_then(toml::Value::as_str)
        {
            return Some(version.to_owned());
        }
        ancestor = directory.parent();
    }
    None
}

/// Queries crates.io for the latest stable version of a package.
///
/// # Parameters
///
/// * `package` - Crates.io package name to query.
///
/// # Returns
///
/// Returns the latest stable version, or `None` when the crate has no stable
/// release.
///
/// # Errors
///
/// Returns a prefix-update error for network, HTTP, response, or version
/// parsing failures.
fn latest_stable_version(package: &str) -> Result<Option<Version>, PolicyError> {
    let url = format!("https://crates.io/api/v1/crates/{package}");
    let output = Command::new("curl")
        .args([
            "--silent",
            "--show-error",
            "--user-agent",
            "rs-infra-dependency prefix updater",
            "--write-out",
            "\n%{http_code}",
            &url,
        ])
        .output()
        .map_err(|error| update_error(format!("failed to start curl for {package}: {error}")))?;
    if !output.status.success() {
        return Err(update_error(format!(
            "crates.io request for {package} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let response = String::from_utf8(output.stdout)
        .map_err(|error| update_error(format!("crates.io response for {package} is not UTF-8: {error}")))?;
    let (body, status) = response
        .rsplit_once('\n')
        .ok_or_else(|| update_error(format!("crates.io response for {package} has no HTTP status")))?;
    if status == "404" {
        return Ok(None);
    }
    if status != "200" {
        return Err(update_error(format!("crates.io returned HTTP {status} for {package}")));
    }
    let json: serde_json::Value = serde_json::from_str(body)
        .map_err(|error| update_error(format!("invalid crates.io response for {package}: {error}")))?;
    let Some(version) = json
        .pointer("/crate/max_stable_version")
        .and_then(serde_json::Value::as_str)
    else {
        if json
            .pointer("/crate/max_stable_version")
            .is_some_and(serde_json::Value::is_null)
        {
            return Ok(None);
        }
        return Err(update_error(format!(
            "crates.io response has no stable version for {package}"
        )));
    };
    let version = Version::parse(version)
        .map_err(|error| update_error(format!("invalid crates.io version for {package}: {error}")))?;
    if !version.pre.is_empty() {
        return Err(update_error(format!(
            "crates.io latest version for {package} is not stable"
        )));
    }
    Ok(Some(version))
}

/// Computes a relative path from one existing directory to another.
///
/// # Parameters
///
/// * `from` - Existing directory that will contain the relative path.
/// * `to` - Existing destination directory.
///
/// # Returns
///
/// Returns a path that resolves from `from` to `to`.
///
/// # Errors
///
/// Returns a prefix-update error if either path cannot be canonicalized or
/// their relative path cannot be computed.
fn relative_path(from: &Utf8Path, to: &Utf8Path) -> Result<Utf8PathBuf, PolicyError> {
    let from = from
        .canonicalize_utf8()
        .map_err(|error| update_error(format!("failed to resolve manifest directory {from}: {error}")))?;
    let to = to
        .canonicalize_utf8()
        .map_err(|error| update_error(format!("failed to resolve local crate path {to}: {error}")))?;
    let common = from
        .ancestors()
        .find(|ancestor| to.starts_with(ancestor))
        .ok_or_else(|| update_error(format!("cannot compute relative path from {from} to {to}")))?;
    let from_tail = from
        .strip_prefix(common)
        .map_err(|error| update_error(error.to_string()))?;
    let to_tail = to
        .strip_prefix(common)
        .map_err(|error| update_error(error.to_string()))?;
    let mut relative = Utf8PathBuf::new();
    for _ in from_tail.components() {
        relative.push("..");
    }
    relative.push(to_tail);
    if relative.as_str().is_empty() {
        relative.push(".");
    }
    Ok(relative)
}

/// Creates the error variant used by prefix dependency updates.
///
/// # Parameters
///
/// * `message` - Context describing the rejected update operation.
///
/// # Returns
///
/// Returns a `PolicyError::PrefixUpdate` containing the supplied message.
fn update_error(message: impl Into<String>) -> PolicyError {
    PolicyError::PrefixUpdate {
        message: message.into(),
    }
}
