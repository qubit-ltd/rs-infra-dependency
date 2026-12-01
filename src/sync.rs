// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

//! Direct dependency-version synchronization planning and application.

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
/// The plan covers registry-style string and inline-table declarations while
/// leaving path and workspace dependencies unchanged. Inline declarations that
/// cannot be safely rewritten are recorded in `SyncPlan::blocked`.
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
    for table_name in ["dependencies", "dev-dependencies", "build-dependencies"] {
        let Some(table) = document.get(table_name).and_then(Item::as_table_like) else {
            continue;
        };
        plan_table(&mut plan, &manifest_path, table, baseline);
    }
    if let Some(targets) = document.get("target").and_then(Item::as_table_like) {
        for (_, target) in targets.iter() {
            let Some(target) = target.as_table_like() else {
                continue;
            };
            for table_name in ["dependencies", "dev-dependencies", "build-dependencies"] {
                let Some(table) = target.get(table_name).and_then(Item::as_table_like) else {
                    continue;
                };
                plan_table(&mut plan, &manifest_path, table, baseline);
            }
        }
    }
    Ok(plan)
}

/// Plans version replacements for one Cargo dependency table.
///
/// # Parameters
///
/// * `plan` - Accumulates safe replacements and blocked declarations.
/// * `manifest_path` - Manifest containing the dependency table.
/// * `table` - Dependency declarations to inspect.
/// * `baseline` - Requirements used to plan version replacements.
fn plan_table(plan: &mut SyncPlan, manifest_path: &Utf8Path, table: &dyn TableLike, baseline: &Baseline) {
    for (name, item) in table.iter() {
        let package = item
            .as_table_like()
            .and_then(|dependency| dependency.get("package"))
            .and_then(Item::as_str)
            .unwrap_or(name);
        let Some(requirement) = baseline.requirement(package) else {
            continue;
        };
        if let Item::Value(Value::String(old)) = item {
            let old = old.value().to_owned();
            if old != requirement.text() {
                add_edit(plan, manifest_path, name, package, old, requirement.text());
            }
        } else if let Some(inline) = item.as_inline_table() {
            if inline.get("path").is_some() || inline.get("workspace").is_some() {
                continue;
            }
            match inline.get("version").and_then(Value::as_str) {
                Some(old) if old != requirement.text() => {
                    add_edit(plan, manifest_path, name, package, old.into(), requirement.text())
                }
                Some(_) => {}
                None => plan.blocked.push(Violation {
                    code: "DP301",
                    crate_name: name.into(),
                    message: "external dependency has no version field".into(),
                    exception_id: None,
                }),
            }
        } else if let Some(table) = item.as_table() {
            if table.get("path").is_some() || table.get("workspace").is_some() {
                continue;
            }
            match table.get("version").and_then(Item::as_str) {
                Some(old) if old != requirement.text() => {
                    add_edit(plan, manifest_path, name, package, old.into(), requirement.text())
                }
                Some(_) => {}
                None => plan.blocked.push(Violation {
                    code: "DP301",
                    crate_name: name.into(),
                    message: "external dependency has no version field".into(),
                    exception_id: None,
                }),
            }
        }
    }
}

/// Adds one manifest replacement and its corresponding compatibility update.
///
/// # Parameters
///
/// * `plan` - Plan receiving the manifest edit and lock update.
/// * `path` - Manifest path containing the declaration.
/// * `name` - Dependency name to update.
/// * `package` - Actual Cargo package name when the declaration is renamed.
/// * `old` - Existing requirement text.
/// * `new` - Baseline requirement text.
fn add_edit(plan: &mut SyncPlan, path: &Utf8Path, name: &str, package: &str, old: String, new: &str) {
    plan.manifest_edits.push(FileEdit {
        path: path.to_string(),
        dependency: name.into(),
        old,
        new: new.into(),
    });
    plan.lock_updates.push(LockUpdate {
        package: package.into(),
        version: new.into(),
    });
}

/// Applies manifest edits from a synchronization plan.
///
/// Each edit is re-read and applied to the current manifest. The operation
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
        let requirement =
            semver::VersionReq::parse(&edit.new).map_err(|error| PolicyError::Sync {
                message: format!(
                    "invalid requirement {} for {}: {error}",
                    edit.new, edit.dependency
                ),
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
    for edit in &plan.manifest_edits {
        let path = Utf8Path::new(&edit.path);
        let source = std::fs::read_to_string(path.as_std_path()).map_err(|error| PolicyError::Sync {
            message: format!("failed to read {}: {error}", edit.path),
        })?;
        let mut document = source.parse::<DocumentMut>().map_err(|error| PolicyError::Sync {
            message: format!("failed to parse {}: {error}", edit.path),
        })?;
        let mut updated = false;
        'tables: for table_name in ["dependencies", "dev-dependencies", "build-dependencies"] {
            if let Some(table) = document.get_mut(table_name).and_then(Item::as_table_like_mut)
                && apply_edit_to_table(table, edit)
            {
                updated = true;
                break 'tables;
            }
        }
        if !updated && let Some(targets) = document.get_mut("target").and_then(Item::as_table_like_mut) {
            'targets: for (_, target) in targets.iter_mut() {
                let Some(target) = target.as_table_like_mut() else {
                    continue;
                };
                for table_name in ["dependencies", "dev-dependencies", "build-dependencies"] {
                    if let Some(table) = target.get_mut(table_name).and_then(Item::as_table_like_mut)
                        && apply_edit_to_table(table, edit)
                    {
                        updated = true;
                        break 'targets;
                    }
                }
            }
        }
        if !updated {
            return Err(PolicyError::Sync {
                message: format!("dependency {} disappeared", edit.dependency),
            });
        }
        std::fs::write(path.as_std_path(), document.to_string()).map_err(|error| PolicyError::Sync {
            message: format!("failed to write {}: {error}", edit.path),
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

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;

    use super::apply_sync;
    use super::plan_sync;
    use crate::Baseline;
    use crate::FileEdit;
    use crate::SyncPlan;

    #[test]
    fn test_applies_sync_edits_and_reports_read_and_parse_failures() {
        let temporary = tempfile::tempdir().expect("temporary project");
        let project = Utf8PathBuf::from_path_buf(temporary.path().to_owned()).expect("UTF-8 project path");
        let manifest = project.join("Cargo.toml");
        std::fs::write(&manifest, "[dependencies]\nserde = \"1.0\"\n").expect("manifest");
        let baseline = Baseline::parse("serde 2.0\n").expect("baseline");
        let plan = plan_sync(&project, &baseline).expect("sync plan");

        apply_sync(&plan).expect("apply manifest edit");
        assert!(
            std::fs::read_to_string(&manifest)
                .expect("updated manifest")
                .contains("serde = \"2.0\"")
        );

        std::fs::write(&manifest, "not = [valid toml").expect("invalid manifest");
        let parse_failure = SyncPlan {
            manifest_edits: vec![FileEdit {
                path: manifest.to_string(),
                dependency: "serde".into(),
                old: "1.0".into(),
                new: "2.0".into(),
            }],
            lock_updates: Vec::new(),
            blocked: Vec::new(),
        };
        assert!(apply_sync(&parse_failure).is_err());

        let read_failure = SyncPlan {
            manifest_edits: vec![FileEdit {
                path: project.join("missing.toml").to_string(),
                dependency: "serde".into(),
                old: "1.0".into(),
                new: "2.0".into(),
            }],
            lock_updates: Vec::new(),
            blocked: Vec::new(),
        };
        assert!(apply_sync(&read_failure).is_err());
    }

    #[test]
    fn test_synchronizes_regular_dependency_tables() {
        let temporary = tempfile::tempdir().expect("temporary project");
        let project = Utf8PathBuf::from_path_buf(temporary.path().to_owned()).expect("UTF-8 project path");
        let manifest = project.join("Cargo.toml");
        std::fs::write(
            &manifest,
            "[dependencies.serde]\nversion = \"^1.0\"\noptional = true\n",
        )
        .expect("manifest");
        let baseline = Baseline::parse("serde ^2.0\n").expect("baseline");

        let plan = plan_sync(&project, &baseline).expect("sync plan");
        assert_eq!(plan.manifest_edits.len(), 1);
        assert_eq!(plan.manifest_edits[0].old, "^1.0");
        assert_eq!(plan.manifest_edits[0].new, "^2.0");

        apply_sync(&plan).expect("apply sync");

        let updated = std::fs::read_to_string(manifest).expect("updated manifest");
        assert!(updated.contains("version = \"^2.0\""));
        assert!(updated.contains("optional = true"));
    }

    #[test]
    fn test_synchronizes_registered_prereleases_under_an_alias() {
        let temporary = tempfile::tempdir().expect("temporary project");
        let project = Utf8PathBuf::from_path_buf(temporary.path().to_owned()).expect("UTF-8 project path");
        let manifest = project.join("Cargo.toml");
        std::fs::write(
            &manifest,
            "[dependencies]\nredis = { package = \"qubit-redis\", version = \"=2.0.0-rc.1\" }\n",
        )
        .expect("manifest");
        let baseline = Baseline::parse("qubit-redis =2.0.0-rc.2\n").expect("baseline");
        let plan = plan_sync(&project, &baseline).expect("sync plan");

        apply_sync(&plan).expect("apply sync");

        let updated = std::fs::read_to_string(manifest).expect("updated manifest");
        assert!(updated.contains("version = \"=2.0.0-rc.2\""));
        assert_eq!(plan.lock_updates[0].package, "qubit-redis");
    }

    #[test]
    fn test_rejects_patch_baseline_edits_before_writing_any_manifest() {
        let temporary = tempfile::tempdir().expect("temporary project");
        let project = Utf8PathBuf::from_path_buf(temporary.path().to_owned()).expect("UTF-8 project path");
        let manifest = project.join("Cargo.toml");
        let source = "[dependencies]\nserde = \"1.0\"\ntime = \"^0.3\"\n";
        std::fs::write(&manifest, source).expect("manifest");
        let baseline = Baseline::parse("serde 2.0\ntime ^0.3.41\n").expect("historical baseline");
        let plan = plan_sync(&project, &baseline).expect("sync plan");

        let error = apply_sync(&plan).expect_err("patch-level edit is forbidden");

        assert!(error.to_string().contains("cannot write time ^0.3.41"));
        assert_eq!(std::fs::read_to_string(manifest).expect("original manifest"), source);
    }

    #[cfg(unix)]
    #[test]
    fn test_reports_a_manifest_write_failure() {
        let temporary = tempfile::tempdir().expect("temporary project");
        let project = Utf8PathBuf::from_path_buf(temporary.path().to_owned()).expect("UTF-8 project path");
        let manifest = project.join("Cargo.toml");
        std::fs::write(&manifest, "[dependencies]\nserde = \"1.0\"\n").expect("manifest");
        let plan = plan_sync(&project, &Baseline::parse("serde 2.0\n").expect("baseline")).expect("sync plan");
        let mut permissions = std::fs::metadata(&manifest).expect("manifest metadata").permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&manifest, permissions).expect("make manifest read-only");

        let error = apply_sync(&plan).expect_err("read-only manifest cannot be updated");

        assert!(error.to_string().contains("failed to write"));
    }
}
