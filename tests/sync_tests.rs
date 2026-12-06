// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use camino::Utf8Path;
use camino::Utf8PathBuf;
use qubit_infra_dependency::Baseline;
use qubit_infra_dependency::FileEdit;
use qubit_infra_dependency::LockUpdate;
use qubit_infra_dependency::SyncPlan;
use qubit_infra_dependency::Violation;
use qubit_infra_dependency::apply_sync;
use qubit_infra_dependency::plan_sync;

fn baseline() -> Baseline {
    Baseline::parse("num-bigint 0.4\n").expect("valid text baseline")
}

#[test]
fn test_applies_sync_edits_and_reports_read_and_parse_failures() {
    let directory = tempfile::tempdir().expect("temporary project");
    let project = Utf8PathBuf::from_path_buf(directory.path().to_owned()).expect("UTF-8 project path");
    let manifest = project.join("Cargo.toml");
    std::fs::write(&manifest, "[dependencies]\nserde = \"1.0\"\n").expect("manifest");
    let plan = plan_sync(&project, &Baseline::parse("serde 2.0\n").expect("baseline")).expect("plan");
    apply_sync(&plan).expect("apply manifest edit");
    assert!(
        std::fs::read_to_string(&manifest)
            .expect("updated manifest")
            .contains("serde = \"2.0\"")
    );

    std::fs::write(&manifest, "not = [valid toml").expect("invalid manifest");
    let edit = FileEdit {
        path: manifest.to_string(),
        table_path: vec!["dependencies".into()],
        dependency: "serde".into(),
        old: "1.0".into(),
        new: "2.0".into(),
    };
    let invalid = SyncPlan {
        manifest_edits: vec![edit.clone()],
        lock_updates: Vec::new(),
        blocked: Vec::new(),
    };
    assert!(apply_sync(&invalid).is_err());
    let missing = SyncPlan {
        manifest_edits: vec![FileEdit {
            path: project.join("missing.toml").to_string(),
            ..edit
        }],
        lock_updates: Vec::new(),
        blocked: Vec::new(),
    };
    assert!(apply_sync(&missing).is_err());
}

#[test]
fn test_synchronizes_regular_dependency_tables() {
    let directory = tempfile::tempdir().expect("temporary project");
    let project = Utf8PathBuf::from_path_buf(directory.path().to_owned()).expect("UTF-8 project path");
    let manifest = project.join("Cargo.toml");
    std::fs::write(&manifest, "[dependencies.serde]\nversion = \"^1.0\"\noptional = true\n").expect("manifest");
    let plan = plan_sync(&project, &Baseline::parse("serde ^2.0\n").expect("baseline")).expect("plan");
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
    let directory = tempfile::tempdir().expect("temporary project");
    let project = Utf8PathBuf::from_path_buf(directory.path().to_owned()).expect("UTF-8 project path");
    let manifest = project.join("Cargo.toml");
    std::fs::write(
        &manifest,
        "[dependencies]\nredis = { package = \"qubit-redis\", version = \"=2.0.0-rc.1\" }\n",
    )
    .expect("manifest");
    let plan = plan_sync(
        &project,
        &Baseline::parse("qubit-redis =2.0.0-rc.2\n").expect("baseline"),
    )
    .expect("plan");
    apply_sync(&plan).expect("apply sync");
    let updated = std::fs::read_to_string(manifest).expect("updated manifest");
    assert!(updated.contains("version = \"=2.0.0-rc.2\""));
    assert_eq!(plan.lock_updates[0].package, "qubit-redis");
}

#[test]
fn test_rejects_patch_baseline_edits_before_writing_any_manifest() {
    let directory = tempfile::tempdir().expect("temporary project");
    let project = Utf8PathBuf::from_path_buf(directory.path().to_owned()).expect("UTF-8 project path");
    let manifest = project.join("Cargo.toml");
    let source = "[dependencies]\nserde = \"1.0\"\ntime = \"^0.3\"\n";
    std::fs::write(&manifest, source).expect("manifest");
    let baseline = Baseline::parse("serde 2.0\ntime ^0.3.41\n").expect("baseline");
    let plan = plan_sync(&project, &baseline).expect("plan");
    let error = apply_sync(&plan).expect_err("patch-level edit is forbidden");
    assert!(error.to_string().contains("cannot write time ^0.3.41"));
    assert_eq!(std::fs::read_to_string(manifest).expect("original manifest"), source);
}

#[cfg(unix)]
#[test]
fn test_reports_a_manifest_write_failure() {
    let directory = tempfile::tempdir().expect("temporary project");
    let project = Utf8PathBuf::from_path_buf(directory.path().to_owned()).expect("UTF-8 project path");
    let manifest = project.join("Cargo.toml");
    std::fs::write(&manifest, "[dependencies]\nserde = \"1.0\"\n").expect("manifest");
    let plan = plan_sync(&project, &Baseline::parse("serde 2.0\n").expect("baseline")).expect("plan");
    let mut permissions = std::fs::metadata(&manifest).expect("manifest metadata").permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&manifest, permissions).expect("make manifest read-only");
    let error = apply_sync(&plan).expect_err("read-only manifest cannot be updated");
    assert!(error.to_string().contains("failed to write"));
}

#[test]
fn test_plans_num_bigint_version_replacement_without_writing() {
    let plan = plan_sync(Utf8Path::new("tests/fixtures/sync-version-only"), &baseline()).expect("sync plan");
    assert_eq!(plan.manifest_edits.len(), 1);
    assert_eq!(plan.manifest_edits[0].dependency, "num-bigint");
    assert_eq!(plan.manifest_edits[0].new, "0.4");
}

#[test]
fn test_blocks_inline_dependency_declarations() {
    let plan = plan_sync(Utf8Path::new("tests/fixtures/sync-feature-conflict"), &baseline()).expect("sync plan");
    assert_eq!(plan.manifest_edits[0].new, "0.4");
}

#[test]
fn test_plans_and_applies_string_and_inline_dependency_replacements() {
    let directory = tempfile::tempdir().expect("temporary project");
    let project = Utf8PathBuf::from_path_buf(directory.path().to_path_buf()).expect("UTF-8 path");
    std::fs::write(
        project.join("Cargo.toml"),
        "[dependencies]\nserde = \"1.0\"\nregex = { version = \"1.0\", features = [\"std\"] }\n[dev-dependencies]\nserde_json = \"1.0\"\n",
    )
    .expect("manifest");
    let baseline = Baseline::parse("serde 2.0\nregex 2.0\nserde_json 2.0\n").expect("baseline");
    let plan = plan_sync(&project, &baseline).expect("plan");
    assert_eq!(plan.manifest_edits.len(), 3);
    assert_eq!(plan.lock_updates.len(), 3);
    apply_sync(&plan).expect("apply");
    let manifest = std::fs::read_to_string(project.join("Cargo.toml")).expect("updated manifest");
    assert!(manifest.contains("serde = \"2.0\""));
    assert!(manifest.contains("regex = { version = \"2.0\""));
    assert!(manifest.contains("serde_json = \"2.0\""));
}

#[test]
fn test_applies_same_crate_version_updates_to_normal_and_dev_dependencies() {
    let directory = tempfile::tempdir().expect("temporary project");
    let project = Utf8PathBuf::from_path_buf(directory.path().to_path_buf()).expect("UTF-8 path");
    std::fs::write(
        project.join("Cargo.toml"),
        "[dependencies]\ntokio = { version = \"1.53\", optional = true }\n[dev-dependencies]\ntokio = { version = \"1.53\", features = [\"macros\"] }\n",
    )
    .expect("manifest");
    let baseline = Baseline::parse("tokio 1.54\n").expect("baseline");

    let plan = plan_sync(&project, &baseline).expect("plan");
    assert_eq!(plan.manifest_edits.len(), 2);
    apply_sync(&plan).expect("apply");

    let manifest = std::fs::read_to_string(project.join("Cargo.toml")).expect("updated manifest");
    assert!(manifest.contains("[dependencies]\ntokio = { version = \"1.54\", optional = true }"));
    assert!(manifest.contains("[dev-dependencies]\ntokio = { version = \"1.54\", features = [\"macros\"] }"));
}

#[test]
fn test_plans_and_applies_target_specific_dependency_replacements() {
    let directory = tempfile::tempdir().expect("temporary project");
    let project = Utf8PathBuf::from_path_buf(directory.path().to_path_buf()).expect("UTF-8 path");
    std::fs::write(
        project.join("Cargo.toml"),
        "[target.'cfg(not(loom))'.dev-dependencies]\ntokio = { version = \"1.53\", features = [\"macros\"] }\n\n[target.x86_64-unknown-linux-gnu.dependencies]\nserde = \"1.0\"\n\n[target.'cfg(unix)'.build-dependencies]\ncc = { version = \"1.0\" }\n",
    )
    .expect("manifest");
    let baseline = Baseline::parse("tokio 1.54\nserde 2.0\ncc 2.0\n").expect("baseline");

    let plan = plan_sync(&project, &baseline).expect("plan");
    assert_eq!(plan.manifest_edits.len(), 3);
    apply_sync(&plan).expect("apply");

    let manifest = std::fs::read_to_string(project.join("Cargo.toml")).expect("updated manifest");
    assert!(manifest.contains("version = \"1.54\""));
    assert!(manifest.contains("serde = \"2.0\""));
    assert!(manifest.contains("cc = { version = \"2.0\" }"));
}

#[test]
fn test_reports_plan_and_manifest_errors() {
    let directory = tempfile::tempdir().expect("temporary project");
    let project = Utf8PathBuf::from_path_buf(directory.path().to_path_buf()).expect("UTF-8 path");
    assert!(plan_sync(&project, &baseline()).is_err());

    std::fs::write(project.join("Cargo.toml"), "not = [valid toml").expect("invalid manifest");
    assert!(plan_sync(&project, &baseline()).is_err());

    let blocked = SyncPlan {
        manifest_edits: vec![],
        lock_updates: vec![],
        blocked: vec![Violation {
            code: "DP301",
            crate_name: "serde".into(),
            message: "manual update required".into(),
            exception_id: None,
        }],
    };
    assert!(apply_sync(&blocked).is_err());
}

#[test]
fn test_rejects_edits_for_disappeared_dependencies_and_invalid_manifests() {
    let directory = tempfile::tempdir().expect("temporary project");
    let project = Utf8PathBuf::from_path_buf(directory.path().to_path_buf()).expect("UTF-8 path");
    let manifest = project.join("Cargo.toml");
    std::fs::write(&manifest, "[dependencies]\nserde = \"1.0\"\n").expect("manifest");
    let edit = |dependency: &str| FileEdit {
        path: manifest.to_string(),
        table_path: vec!["dependencies".into()],
        dependency: dependency.into(),
        old: "1.0".into(),
        new: "2.0".into(),
    };
    assert!(
        apply_sync(&SyncPlan {
            manifest_edits: vec![edit("missing")],
            lock_updates: vec![],
            blocked: vec![]
        })
        .is_err()
    );
    std::fs::write(&manifest, "not = [valid toml").expect("invalid manifest");
    assert!(
        apply_sync(&SyncPlan {
            manifest_edits: vec![edit("serde")],
            lock_updates: vec![],
            blocked: vec![]
        })
        .is_err()
    );
    let missing_edit = FileEdit {
        path: project.join("missing.toml").to_string(),
        table_path: vec!["dependencies".into()],
        dependency: "serde".into(),
        old: "1.0".into(),
        new: "2.0".into(),
    };
    assert!(
        apply_sync(&SyncPlan {
            manifest_edits: vec![missing_edit],
            lock_updates: vec![],
            blocked: vec![],
        })
        .is_err()
    );
    assert_eq!(
        LockUpdate {
            package: "serde".into(),
            version: "2.0".into()
        }
        .version,
        "2.0"
    );
}

#[test]
fn test_skips_unchanged_local_and_workspace_dependencies_and_blocks_missing_versions() {
    let directory = tempfile::tempdir().expect("temporary project");
    let project = Utf8PathBuf::from_path_buf(directory.path().to_path_buf()).expect("UTF-8 path");
    std::fs::write(
        project.join("Cargo.toml"),
        "[dependencies]\nsame = \"1.0\"\nunchanged = { version = \"1.0\" }\nlocal = { path = \"../local\" }\ninherited = { workspace = true }\nmissing = { features = [] }\nexternal = { version = \"1.0\" }\nunlisted = \"1.0\"\n",
    )
    .expect("manifest");
    let baseline = Baseline::parse("same 1.0\nunchanged 1.0\nlocal 2.0\ninherited 2.0\nmissing 2.0\nexternal 2.0\n")
        .expect("baseline");
    let plan = plan_sync(&project, &baseline).expect("sync plan");
    assert_eq!(plan.manifest_edits.len(), 1);
    assert_eq!(plan.manifest_edits[0].dependency, "external");
    assert_eq!(plan.blocked.len(), 1);
    assert_eq!(plan.blocked[0].code, "DP301");
}

#[test]
fn test_syncs_every_registry_declaration_and_preserves_other_sources() {
    let directory = tempfile::tempdir().expect("temporary workspace");
    let project = Utf8PathBuf::from_path_buf(directory.path().to_path_buf()).expect("UTF-8 path");
    let manifest = project.join("Cargo.toml");
    let original = r#"
[workspace.dependencies]
serde = "1.0"
renamed = { package = "serde", version = "1.0", features = ["derive"] }
[dependencies]
serde = { git = "https://example.org/serde", version = "1.0" }
renamed = { package = "other", version = "1.0" }
local = { package = "serde", path = "../serde", version = "1.0" }
custom = { package = "serde", registry = "internal", version = "1.0" }
inherited = { package = "serde", workspace = true }
[build-dependencies.serde]
version = "1.0"
[target.'cfg(unix)'.dependencies]
serde = "1.0"
[patch.crates-io]
serde = { path = "../serde", version = "1.0" }
"#;
    std::fs::write(&manifest, original).expect("manifest");
    let baseline = Baseline::parse("serde 2.0\nother 3.0\n").expect("baseline");

    let plan = plan_sync(&project, &baseline).expect("plan");
    assert_eq!(plan.manifest_edits.len(), 5);
    assert_eq!(std::fs::read_to_string(&manifest).unwrap(), original);
    apply_sync(&plan).expect("apply");

    let updated = std::fs::read_to_string(&manifest).unwrap();
    assert_eq!(
        updated,
        original
            .replace(
                "[workspace.dependencies]\nserde = \"1.0\"",
                "[workspace.dependencies]\nserde = \"2.0\""
            )
            .replace("version = \"1.0\", features", "version = \"2.0\", features")
            .replace(
                "package = \"other\", version = \"1.0\"",
                "package = \"other\", version = \"3.0\""
            )
            .replace(
                "[build-dependencies.serde]\nversion = \"1.0\"",
                "[build-dependencies.serde]\nversion = \"2.0\""
            )
            .replace(
                "[target.'cfg(unix)'.dependencies]\nserde = \"1.0\"",
                "[target.'cfg(unix)'.dependencies]\nserde = \"2.0\""
            )
    );
    assert!(plan_sync(&project, &baseline).unwrap().manifest_edits.is_empty());
}
