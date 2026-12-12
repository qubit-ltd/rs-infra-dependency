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
use qubit_infra_dependency::LoadedBaseline;
use qubit_infra_dependency::ProjectConfig;
use qubit_infra_dependency::evaluate;
use qubit_infra_dependency::load_baseline;

mod support;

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
    let toolchain = support::configured_build_toolchain();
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
        format!("build_toolchain = \"{toolchain}\"\n"),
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
    let toolchain = support::configured_build_toolchain();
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
        format!("build_toolchain = \"{toolchain}\"\n"),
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

#[test]
fn test_rejects_patch_requirements_inherited_by_workspace_members() {
    let temporary = tempfile::tempdir().expect("temporary project");
    let project = Utf8PathBuf::from_path_buf(temporary.path().to_owned()).expect("UTF-8 path");
    let toolchain = support::configured_build_toolchain();
    std::fs::create_dir_all(project.join(".infra/tools")).expect("tool defaults directory");
    std::fs::write(
        project.join(".infra/tools/defaults.toml"),
        format!("build_toolchain = \"{toolchain}\"\n"),
    )
    .expect("tool defaults");
    std::fs::create_dir_all(project.join("member/src")).expect("member source directory");
    std::fs::write(project.join("member/src/lib.rs"), "").expect("library source");
    std::fs::write(
        project.join("member/Cargo.toml"),
        r#"[package]
name = "member"
version = "0.1.0"
edition = "2024"

[target.'cfg(unix)'.build-dependencies]
time.workspace = true
"#,
    )
    .expect("member manifest");
    let baseline = LoadedBaseline {
        commit: String::new(),
        release: String::new(),
        baseline: Baseline::parse("time ^0.3\n").expect("baseline"),
    };
    let mut config = config(&project);
    config.internal_prefixes = vec!["time".into()];
    for (requirement, expected_violations) in [("^0.3.41", 1), (">=0.3,<0.3.55", 1), ("^0.3", 0)] {
        std::fs::write(
            project.join("Cargo.toml"),
            format!("[workspace]\nmembers = [\"member\"]\nresolver = \"3\"\n[workspace.dependencies]\ntime = \"{requirement}\"\n"),
        )
        .expect("workspace manifest");

        let evaluation = evaluate(&project, &config, &baseline).expect("evaluation");

        assert_eq!(
            evaluation.violations.iter().filter(|item| item.code == "DP205").count(),
            expected_violations
        );
    }
}

#[test]
fn test_compares_registered_prereleases_even_for_internal_renamed_dependencies() {
    let temporary = tempfile::tempdir().expect("temporary project");
    let project = Utf8PathBuf::from_path_buf(temporary.path().to_owned()).expect("UTF-8 path");
    let toolchain = support::configured_build_toolchain();
    std::fs::create_dir_all(project.join("src")).expect("source directory");
    std::fs::write(project.join("src/lib.rs"), "").expect("library source");
    std::fs::create_dir_all(project.join(".infra/tools")).expect("tool defaults directory");
    std::fs::write(
        project.join(".infra/tools/defaults.toml"),
        format!("build_toolchain = \"{toolchain}\"\n"),
    )
    .expect("tool defaults");
    let mut config = config(&project);
    config.internal_prefixes = vec!["qubit-".into()];
    let baseline = LoadedBaseline {
        commit: String::new(),
        release: String::new(),
        baseline: Baseline::parse("qubit-redis =2.0.0-rc.2\nort >=2.0.0-rc.12,<2.1\n").expect("baseline"),
    };

    for (requirement, expected_drift) in [("=2.0.0-rc.2", false), ("=2.0.0-rc.1", true)] {
        std::fs::write(
            project.join("Cargo.toml"),
            format!(
                r#"[package]
name = "prerelease-policy-fixture"
version = "0.1.0"
edition = "2024"

[dependencies]
redis = {{ package = "qubit-redis", version = "{requirement}" }}
ort = ">=2.0.0-rc.12, <2.1"
"#,
            ),
        )
        .expect("manifest");

        let evaluation = evaluate(&project, &config, &baseline).expect("evaluation");

        assert_eq!(evaluation.violations.is_empty(), !expected_drift);
        if expected_drift {
            assert!(
                evaluation
                    .violations
                    .iter()
                    .any(|violation| { violation.code == "DP202" && violation.crate_name == "qubit-redis" })
            );
        }
    }
}
