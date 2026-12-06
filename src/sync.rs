// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

//! Direct dependency-version synchronization planning and application.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use camino::Utf8Path;
use toml_edit::DocumentMut;
use toml_edit::Item;
use toml_edit::TableLike;
use toml_edit::Value;
use toml_edit::value;

use crate::Baseline;
use crate::PolicyError;
use crate::Violation;
use crate::baseline::allows_direct_requirement;

#[path = "file_edit.rs"]
mod file_edit;
#[path = "lock_update.rs"]
mod lock_update;
#[path = "sync_plan.rs"]
mod sync_plan;

pub use file_edit::FileEdit;
pub use lock_update::LockUpdate;
pub use sync_plan::SyncPlan;

/// Plans safe direct-dependency version replacements in standard dependency
/// tables.
///
/// The plan covers crates.io declarations in standard, workspace and target
/// dependency tables. Inherited dependencies and alternate sources are left
/// untouched. Declarations without a usable version are recorded in
/// `SyncPlan::blocked`.
///
/// # Errors
///
/// Returns [`PolicyError::Sync`] when the manifest cannot be read or parsed.
///
/// # Parameters
///
/// * `project` - Project root containing the Cargo manifest.
/// * `baseline` - Policy requirements used to construct edits.
///
/// # Returns
///
/// Returns safe manifest edits, compatibility lock updates, and blocked items.
pub fn plan_sync(project: &Utf8Path, baseline: &Baseline) -> Result<SyncPlan, PolicyError> {
    let manifest_path = project.join("Cargo.toml");
    let source = std::fs::read_to_string(manifest_path.as_std_path()).map_err(|error| PolicyError::Sync {
        message: format!("failed to read {manifest_path}: {error}"),
    })?;
    let document = source.parse::<DocumentMut>().map_err(|error| PolicyError::Sync {
        message: format!("failed to parse {manifest_path}: {error}"),
    })?;
    let mut plan = SyncPlan {
        manifest_edits: Vec::new(),
        lock_updates: Vec::new(),
        blocked: Vec::new(),
    };
    for table_name in DEPENDENCY_TABLES {
        if let Some(table) = document.get(table_name).and_then(Item::as_table_like) {
            plan_table(&mut plan, &manifest_path, &[table_name], table, baseline);
        }
    }
    if let Some(table) = document
        .get("workspace")
        .and_then(Item::as_table_like)
        .and_then(|workspace| workspace.get("dependencies"))
        .and_then(Item::as_table_like)
    {
        plan_table(
            &mut plan,
            &manifest_path,
            &["workspace", "dependencies"],
            table,
            baseline,
        );
    }
    if let Some(targets) = document.get("target").and_then(Item::as_table_like) {
        for (target_name, target) in targets.iter() {
            let Some(target) = target.as_table_like() else {
                continue;
            };
            for table_name in DEPENDENCY_TABLES {
                if let Some(table) = target.get(table_name).and_then(Item::as_table_like) {
                    plan_table(
                        &mut plan,
                        &manifest_path,
                        &["target", target_name, table_name],
                        table,
                        baseline,
                    );
                }
            }
        }
    }
    Ok(plan)
}

const DEPENDENCY_TABLES: [&str; 5] = [
    "dependencies",
    "dev-dependencies",
    "build-dependencies",
    "dev_dependencies",
    "build_dependencies",
];

/// Adds eligible declarations from one dependency table to the synchronization
/// plan.
///
/// Declarations outside the crates.io source are ignored, and declarations
/// without a usable version are recorded as blocked rather than edited.
///
/// # Parameters
///
/// * `plan` - Plan receiving safe edits and blocked declarations.
/// * `manifest_path` - Manifest path used to identify planned edits.
/// * `table_path` - TOML keys locating the dependency table.
/// * `table` - Dependency declarations to inspect.
/// * `baseline` - Policy requirements used to select eligible declarations.
fn plan_table(
    plan: &mut SyncPlan,
    manifest_path: &Utf8Path,
    table_path: &[&str],
    table: &dyn TableLike,
    baseline: &Baseline,
) {
    for (name, item) in table.iter() {
        let declaration = item.as_table_like();
        let package = declaration
            .and_then(|table| table.get("package"))
            .and_then(Item::as_str)
            .unwrap_or(name);
        let Some(requirement) = baseline.requirement(package) else {
            continue;
        };
        if declaration.is_some_and(is_other_source) {
            continue;
        }
        let current = item.as_str().or_else(|| {
            declaration
                .and_then(|table| table.get("version"))
                .and_then(Item::as_str)
        });
        match current {
            Some(old) if old != requirement.text() => {
                add_edit(plan, manifest_path, table_path, name, package, old, requirement.text());
            }
            None if declaration.is_some() => plan.blocked.push(Violation {
                code: "DP301",
                crate_name: name.into(),
                message: "external dependency has no version field".into(),
                exception_id: None,
            }),
            _ => {}
        }
    }
}

/// Reports whether a dependency declaration selects a source outside crates.io.
///
/// Path, workspace, Git, alternate registry-index, and named-registry
/// declarations are left untouched by synchronization.
///
/// # Parameters
///
/// * `table` - Dependency declaration whose source selectors are inspected.
fn is_other_source(table: &dyn TableLike) -> bool {
    ["path", "workspace", "git", "registry-index"]
        .iter()
        .any(|key| table.get(key).is_some())
        || table
            .get("registry")
            .and_then(Item::as_str)
            .is_some_and(|registry| registry != "crates-io")
}

/// Adds one manifest replacement and its corresponding compatibility update.
///
/// # Parameters
///
/// * `plan` - Plan receiving the manifest edit and lock update.
/// * `path` - Manifest path containing the declaration.
/// * `table_path` - TOML keys locating the dependency table.
/// * `name` - Dependency name to update.
/// * `package` - Actual Cargo package name when the declaration is renamed.
/// * `old` - Existing requirement text.
/// * `new` - Baseline requirement text.
fn add_edit(
    plan: &mut SyncPlan,
    path: &Utf8Path,
    table_path: &[&str],
    name: &str,
    package: &str,
    old: &str,
    new: &str,
) {
    plan.manifest_edits.push(FileEdit {
        path: path.to_string(),
        table_path: table_path.iter().map(ToString::to_string).collect(),
        dependency: name.into(),
        old: old.into(),
        new: new.into(),
    });
    plan.lock_updates.push(LockUpdate {
        package: package.into(),
        version: new.into(),
    });
}

/// Applies manifest edits from a synchronization plan.
///
/// Each affected manifest is read and checked before writing. The operation
/// stops before writing when the plan contains blocked entries or when an edit
/// no longer matches a supported dependency declaration.
///
/// # Errors
///
/// Returns [`PolicyError::Sync`] when the plan is blocked, a manifest cannot be
/// read or parsed, an edit target disappeared, or a write fails.
///
/// # Parameters
///
/// * `plan` - Synchronization plan whose safe edits should be applied.
///
/// # Returns
///
/// Returns `Ok(())` after all manifest edits are written successfully.
pub fn apply_sync(plan: &SyncPlan) -> Result<(), PolicyError> {
    if !plan.blocked.is_empty() {
        return Err(PolicyError::Sync {
            message: "sync plan contains blocked edits".into(),
        });
    }
    for edit in &plan.manifest_edits {
        let requirement = semver::VersionReq::parse(&edit.new).map_err(|error| PolicyError::Sync {
            message: format!("invalid requirement {} for {}: {error}", edit.new, edit.dependency),
        })?;
        if !allows_direct_requirement(&requirement) {
            return Err(PolicyError::Sync {
                message: format!(
                    "cannot write {} {}: dependency requirements may specify at most a minor version",
                    edit.dependency, edit.new
                ),
            });
        }
    }
    let mut manifests = BTreeMap::new();
    for edit in &plan.manifest_edits {
        let document = match manifests.entry(&edit.path) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let source = std::fs::read_to_string(&edit.path).map_err(|error| PolicyError::Sync {
                    message: format!("failed to read {}: {error}", edit.path),
                })?;
                let document = source.parse::<DocumentMut>().map_err(|error| PolicyError::Sync {
                    message: format!("failed to parse {}: {error}", edit.path),
                })?;
                entry.insert(document)
            }
        };
        let table = edit
            .table_path
            .iter()
            .try_fold(document.as_table_mut() as &mut dyn TableLike, |table, key| {
                table.get_mut(key).and_then(Item::as_table_like_mut)
            });
        if !table.is_some_and(|table| apply_edit_to_table(table, edit)) {
            return Err(PolicyError::Sync {
                message: format!(
                    "dependency {} disappeared or changed in {} [{}]",
                    edit.dependency,
                    edit.path,
                    edit.table_path.join(".")
                ),
            });
        }
    }
    for (path, document) in manifests {
        std::fs::write(path, document.to_string()).map_err(|error| PolicyError::Sync {
            message: format!("failed to write {path}: {error}"),
        })?;
    }
    Ok(())
}

/// Applies a planned replacement to the matching declaration in one table.
///
/// # Parameters
///
/// * `table` - Mutable dependency table containing the declaration.
/// * `edit` - Planned replacement with the expected current requirement.
///
/// # Returns
///
/// Returns `true` when the table contained a matching declaration and was
/// updated.
fn apply_edit_to_table(table: &mut dyn TableLike, edit: &FileEdit) -> bool {
    let Some(item) = table.get_mut(&edit.dependency) else {
        return false;
    };
    if let Item::Value(Value::String(current)) = item
        && current.value() == &edit.old
    {
        *item = value(edit.new.clone());
        return true;
    }
    if item.as_table_like().is_some_and(is_other_source) {
        return false;
    }
    if let Some(inline) = item.as_inline_table_mut() {
        if inline.get("version").and_then(Value::as_str) != Some(edit.old.as_str()) {
            return false;
        }
        inline.insert("version", Value::from(edit.new.clone()));
        return true;
    }
    if let Some(table) = item.as_table_mut() {
        if table.get("version").and_then(Item::as_str) != Some(edit.old.as_str()) {
            return false;
        }
        table.insert("version", value(edit.new.clone()));
        return true;
    }
    false
}
