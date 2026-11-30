// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use camino::Utf8Path;
use camino::Utf8PathBuf;
use qubit_infra_dependency::ProjectConfig;
use qubit_infra_dependency::evaluate;
use qubit_infra_dependency::load_baseline;

fn config(_project: &Utf8Path) -> ProjectConfig {
    ProjectConfig {
        format: 2,
        source: format!(
            "file://{}",
            Utf8Path::new("tests/fixtures/policy-repo")
                .canonicalize_utf8()
                .expect("policy fixture")
        ),
        revision: "0123456789abcdef0123456789abcdef01234567".into(),
        baseline: "v2026.09.0".into(),
        internal_prefixes: Vec::new(),
    }
}

#[test]
fn test_reports_a_direct_num_bigint_version_drift() {
    let project = Utf8PathBuf::from("tests/fixtures/num-bigint-05");
    let config = config(&project);
    let baseline = load_baseline(&config, Utf8Path::new("target/t3/cache")).expect("baseline");
    let evaluation = evaluate(&project, &config, &baseline).expect("evaluation");
    assert!(evaluation.violations.iter().any(|item| item.code == "DP202"));
}

#[test]
fn test_accepts_an_application_without_a_lockfile() {
    let project = Utf8PathBuf::from("tests/fixtures/application-no-lock");
    let config = config(&project);
    let baseline = load_baseline(&config, Utf8Path::new("target/t3/cache")).expect("baseline");
    let evaluation = evaluate(&project, &config, &baseline).expect("evaluation");
    assert!(!evaluation.violations.iter().any(|item| item.code == "DP201"));
}

#[test]
fn test_reports_an_external_direct_dependency_missing_from_the_baseline() {
    let temporary = tempfile::tempdir().expect("temporary project");
    let project = Utf8PathBuf::from_path_buf(temporary.path().to_owned()).expect("UTF-8 path");
    std::fs::create_dir_all(project.join("src").as_std_path()).expect("source directory");
    std::fs::write(
        project.join("Cargo.toml").as_std_path(),
        "[package]\nname = \"missing-baseline\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nserde = \"1.0\"\n",
    )
    .expect("manifest");
    std::fs::write(project.join("src/lib.rs").as_std_path(), "").expect("library source");
    std::fs::create_dir_all(project.join(".infra/tools").as_std_path()).expect("defaults directory");
    std::fs::write(
        project.join(".infra/tools/defaults.toml").as_std_path(),
        "build_toolchain = \"1.94.0\"\n",
    )
    .expect("tool defaults");
    let config = config(&project);
    let baseline = load_baseline(&config, Utf8Path::new("target/t3/cache")).expect("baseline");

    let evaluation = evaluate(&project, &config, &baseline).expect("evaluation");

    assert!(evaluation.violations.iter().any(|item| item.code == "DP203"));
}

#[test]
fn test_skips_path_dependencies_classified_as_internal_by_prefix() {
    let temporary = tempfile::tempdir().expect("temporary project");
    let project = Utf8PathBuf::from_path_buf(temporary.path().to_owned()).expect("UTF-8 path");
    std::fs::create_dir_all(project.join("src")).expect("source directory");
    std::fs::write(project.join("src/lib.rs"), "").expect("source");
    std::fs::write(
        project.join("Cargo.toml"),
        "[package]\nname = \"application\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nqubit-internal-util = { path = \"internal-util\" }\n",
    )
    .expect("application manifest");
    std::fs::create_dir_all(project.join("internal-util/src")).expect("internal crate directory");
    std::fs::write(
        project.join("internal-util/Cargo.toml"),
        "[package]\nname = \"qubit-internal-util\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("internal manifest");
    std::fs::write(project.join("internal-util/src/lib.rs"), "").expect("internal source");
    std::fs::create_dir_all(project.join(".infra/tools")).expect("tool defaults directory");
    std::fs::write(
        project.join(".infra/tools/defaults.toml"),
        "build_toolchain = \"1.94.0\"\n",
    )
    .expect("tool defaults");
    let mut config = config(&project);
    config.internal_prefixes = vec!["qubit-internal-".into()];
    let baseline = load_baseline(&config, Utf8Path::new("target/t3/cache")).expect("baseline");

    let evaluation = evaluate(&project, &config, &baseline).expect("evaluation");

    assert!(
        !evaluation
            .violations
            .iter()
            .any(|item| item.crate_name == "qubit-internal-util")
    );
}

#[test]
fn test_reports_a_resolved_package_below_its_minimum() {
    let project = Utf8PathBuf::from("tests/fixtures/num-bigint-04");
    let mut config = config(&project);
    config.baseline = "v2026.09.1".into();
    let baseline = load_baseline(&config, Utf8Path::new("target/t3/cache")).expect("baseline");
    let evaluation = evaluate(&project, &config, &baseline).expect("evaluation");
    assert!(evaluation.violations.iter().any(|item| item.code == "DP401"));
}
