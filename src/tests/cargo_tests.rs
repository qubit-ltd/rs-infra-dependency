// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use camino::Utf8Path;
use camino::Utf8PathBuf;

use crate::ProjectConfig;
use crate::cargo::build_toolchain;
use crate::cargo::load_locked_metadata;
use crate::cargo::load_metadata;
use crate::cargo::resolved_packages;
use crate::cargo::workspace_root;

fn project() -> (tempfile::TempDir, Utf8PathBuf) {
    let temporary = tempfile::tempdir().expect("temporary project");
    let root = Utf8PathBuf::from_path_buf(temporary.path().to_owned()).expect("UTF-8 project path");
    let toolchain = crate::tests::configured_build_toolchain();
    std::fs::create_dir_all(root.join(".infra/tools")).expect("tool defaults directory");
    std::fs::write(
        root.join(".infra/tools/defaults.toml"),
        format!("build_toolchain = \"{toolchain}\"\n"),
    )
    .expect("tool defaults");
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"coverage-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("manifest");
    std::fs::create_dir_all(root.join("src")).expect("source directory");
    std::fs::write(root.join("src/lib.rs"), "pub fn value() -> u8 { 1 }\n").expect("source");
    std::fs::write(
        root.join("Cargo.lock"),
        "version = 4\n\n[[package]]\nname = \"coverage-fixture\"\nversion = \"0.1.0\"\n",
    )
    .expect("lockfile");
    (temporary, root)
}

#[test]
fn test_reads_toolchain_and_reports_bad_defaults() {
    let (_temporary, root) = project();
    assert_eq!(
        build_toolchain(&root).unwrap(),
        crate::tests::configured_build_toolchain()
    );
    std::fs::write(root.join(".infra/tools/defaults.toml"), "build_toolchain = \" \"\n").unwrap();
    assert!(build_toolchain(&root).is_err());
    std::fs::write(root.join(".infra/tools/defaults.toml"), "not = [toml").unwrap();
    assert!(build_toolchain(&root).is_err());
    assert!(build_toolchain(Utf8Path::new("missing-project")).is_err());
}

#[test]
fn test_loads_project_metadata_and_workspace_root() {
    let (_temporary, root) = project();
    let toolchain = crate::tests::configured_build_toolchain();
    let (metadata, package) = load_metadata(&root).expect("metadata");
    assert_eq!(package.unwrap().name, "coverage-fixture");
    assert_eq!(metadata.root_package().unwrap().name, "coverage-fixture");
    assert_eq!(workspace_root(&root, &toolchain).unwrap(), root);
    let locked = load_locked_metadata(&root).expect("locked metadata");
    assert_eq!(resolved_packages(&locked).len(), 1);
    assert!(load_metadata(Utf8Path::new("missing-project")).is_err());
    assert!(workspace_root(Utf8Path::new("missing-project"), &toolchain).is_err());
    assert!(load_locked_metadata(Utf8Path::new("missing-project")).is_err());
    std::fs::write(root.join("Cargo.lock"), "not valid lockfile").expect("invalid lockfile");
    assert!(load_locked_metadata(&root).is_err());
    std::fs::write(root.join("Cargo.lock"), "version = 4\n").expect("restore lockfile");
    std::fs::write(root.join("Cargo.toml"), "not = [valid toml").expect("invalid manifest");
    assert!(load_metadata(&root).is_err());
    assert!(workspace_root(&root, &toolchain).is_err());
}

#[test]
fn test_classifies_registry_prefix_and_path_dependencies() {
    let (_temporary, root) = project();
    std::fs::create_dir_all(root.join("local/src")).expect("local dependency");
    std::fs::write(
        root.join("local/Cargo.toml"),
        "[package]\nname = \"local-dependency\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("local manifest");
    std::fs::write(root.join("local/src/lib.rs"), "pub fn local() {}\n").expect("local source");
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"coverage-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nserde = \"1.0\"\nlocal-dependency = { path = \"local\" }\n",
    )
    .expect("manifest with dependencies");
    let (_, package) = load_metadata(&root).expect("metadata");
    let package = package.expect("root package");
    let config = ProjectConfig {
        format: 2,
        source: String::new(),
        revision: String::new(),
        baseline: "v1".into(),
        internal_prefixes: vec!["ser".into()],
    };
    let serde = package
        .dependencies
        .iter()
        .find(|dependency| dependency.name == "serde")
        .unwrap();
    let local = package
        .dependencies
        .iter()
        .find(|dependency| dependency.name == "local-dependency")
        .unwrap();
    assert!(config.is_internal_dependency(serde));
    assert!(config.is_internal_dependency(local));

    let public_config = ProjectConfig {
        internal_prefixes: Vec::new(),
        ..config
    };
    assert!(!public_config.is_internal_dependency(serde));
}
