// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use std::fs;
use std::process::Command;

use camino::Utf8Path;

fn write_crate(root: &Utf8Path, name: &str, version: &str) {
    fs::create_dir_all(root.join("src")).expect("crate source directory");
    fs::write(
        root.join("Cargo.toml"),
        format!("[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2021\"\n"),
    )
    .expect("crate manifest");
    fs::write(root.join("src/lib.rs"), "").expect("crate source");
}

fn fake_crates_io(temp: &tempfile::TempDir, version: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let bin = temp.path().join("bin");
    fs::create_dir_all(&bin).expect("bin directory");
    let curl = bin.join("curl");
    fs::write(
        &curl,
        format!("#!/bin/sh\nprintf '{{\"crate\":{{\"max_stable_version\":\"{version}\"}}}}\\n200'\n"),
    )
    .expect("fake curl");
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).expect("executable curl");
    bin
}

#[cfg(unix)]
fn fake_missing_crates_io(temp: &tempfile::TempDir) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let bin = temp.path().join("bin");
    fs::create_dir_all(&bin).expect("bin directory");
    let curl = bin.join("curl");
    fs::write(
        &curl,
        "#!/bin/sh\nprintf '{\"crate\":{\"max_stable_version\":null}}\\n200'\n",
    )
    .expect("fake curl");
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).expect("executable curl");
    bin
}

#[cfg(unix)]
#[test]
fn test_preserves_prerelease_requirement_when_crates_io_has_no_stable_release() {
    let temp = tempfile::tempdir().expect("temporary directory");
    let root = Utf8Path::from_path(temp.path()).expect("UTF-8 temp path");
    let project = root.join("project");
    fs::create_dir_all(project.join("src")).expect("project source directory");
    fs::write(
        project.join("Cargo.toml"),
        "[package]\nname = \"root-crate\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nqubit-redis = { version = \"=2.0.0-rc.2\" }\n",
    )
    .expect("project manifest");
    fs::write(project.join("src/lib.rs"), "").expect("project source");
    let bin = fake_missing_crates_io(&temp);
    let mut paths = vec![bin];
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").expect("PATH")));
    let output = Command::new(env!("CARGO_BIN_EXE_rs-infra-dependency"))
        .args(["--project"])
        .arg(project.as_str())
        .args(["update-prefix", "--prefix", "qubit-", "--dry-run"])
        .env("PATH", std::env::join_paths(paths).expect("joined PATH"))
        .output()
        .expect("run prefix updater");

    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
}

#[cfg(unix)]
#[test]
fn test_resolves_nested_declared_path_when_crate_has_no_crates_io_release() {
    let temp = tempfile::tempdir().expect("temporary directory");
    let root = Utf8Path::from_path(temp.path()).expect("UTF-8 temp path");
    let project = root.join("project");
    let local_crate = project.join("tests/internal/process-watchdog");
    fs::create_dir_all(&local_crate).expect("nested local crate directory");
    write_crate(&project, "root-crate", "0.1.0");
    write_crate(&local_crate, "qubit-executor-test-watchdog", "0.0.1");
    fs::write(
        local_crate.join("Cargo.toml"),
        "[package]\nname = \"qubit-executor-test-watchdog\"\nversion = \"0.0.1\"\nedition = \"2021\"\n\n[dependencies]\nexample = {\n  package = \"example-package\",\n  version = \"1\",\n}\n",
    )
    .expect("local crate manifest with a multiline inline table");
    fs::write(
        project.join("Cargo.toml"),
        "[package]\nname = \"root-crate\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dev-dependencies]\nqubit-executor-test-watchdog = { path = \"tests/internal/process-watchdog\" }\n",
    )
    .expect("root manifest");
    let bin = fake_missing_crates_io(&temp);
    let mut paths = vec![bin];
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").expect("PATH")));
    let output = Command::new(env!("CARGO_BIN_EXE_rs-infra-dependency"))
        .args(["--project"])
        .arg(project.as_str())
        .args(["update-prefix", "--prefix", "qubit-", "--dry-run"])
        .env("PATH", std::env::join_paths(paths).expect("joined PATH"))
        .output()
        .expect("run prefix updater");

    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("path tests/internal/process-watchdog"), "{stdout}");
    assert!(stdout.contains("version = \"^0.0\""), "{stdout}");
}

#[cfg(unix)]
#[test]
fn test_updates_fixture_to_newer_local_crate_and_preserves_other_fields() {
    let temp = tempfile::tempdir().expect("temporary directory");
    let root = Utf8Path::from_path(temp.path()).expect("UTF-8 temp path");
    let project = root.join("project");
    let fixture = project.join("tests/fixtures/application_consumer");
    let local_crate = root.join("qubit-fs-registry");
    fs::create_dir_all(&fixture).expect("fixture directory");
    write_crate(&project, "root-crate", "0.1.0");
    write_crate(&local_crate, "qubit-fs-registry", "0.8.0");
    fs::write(
        fixture.join("Cargo.toml"),
        "[package]\nname = \"application-consumer\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n\n[dependencies]\nqubit-fs-registry = { path = \"../../../../qubit-fs-registry\", version = \"0.7\", features = [\"sync\"], optional = true }\n",
    )
    .expect("fixture manifest");
    let before = fs::read_to_string(fixture.join("Cargo.toml")).expect("read fixture manifest");
    let bin = fake_crates_io(&temp, "0.7.9");
    let mut paths = vec![bin];
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").expect("PATH")));
    let output = Command::new(env!("CARGO_BIN_EXE_rs-infra-dependency"))
        .args(["--project"])
        .arg(project.as_str())
        .args(["update-prefix", "--prefix", "qubit-", "--dry-run"])
        .env("PATH", std::env::join_paths(paths).expect("joined PATH"))
        .output()
        .expect("run prefix updater");

    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("path ../../../../qubit-fs-registry"), "{stdout}");
    assert!(stdout.contains("version = \"^0.8\""), "{stdout}");
    assert_eq!(
        fs::read_to_string(fixture.join("Cargo.toml")).expect("read fixture manifest"),
        before
    );
}

#[cfg(unix)]
#[test]
fn test_switches_path_dependency_to_crates_io_when_local_version_is_older() {
    let temp = tempfile::tempdir().expect("temporary directory");
    let root = Utf8Path::from_path(temp.path()).expect("UTF-8 temp path");
    let project = root.join("project");
    let fixture = project.join("tests/fixtures/application_consumer");
    let local_crate = root.join("qubit-fs-registry");
    fs::create_dir_all(&fixture).expect("fixture directory");
    write_crate(&project, "root-crate", "0.1.0");
    write_crate(&local_crate, "qubit-fs-registry", "0.7.9");
    fs::write(
        fixture.join("Cargo.toml"),
        "[package]\nname = \"application-consumer\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n\n[dependencies]\nqubit-fs-registry = { path = \"../../../../qubit-fs-registry\", version = \"0.7\", features = [\"sync\"], optional = true }\n",
    )
    .expect("fixture manifest");
    let bin = fake_crates_io(&temp, "0.8.1");
    let mut paths = vec![bin];
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").expect("PATH")));
    let output = Command::new(env!("CARGO_BIN_EXE_rs-infra-dependency"))
        .args(["--project"])
        .arg(project.as_str())
        .args(["update-prefix", "--prefix", "qubit-"])
        .env("PATH", std::env::join_paths(paths).expect("joined PATH"))
        .output()
        .expect("run prefix updater");

    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let updated = fs::read_to_string(fixture.join("Cargo.toml")).expect("read fixture manifest");
    assert!(updated.contains("version = \"^0.8\""), "{updated}");
    assert!(!updated.contains("path ="), "{updated}");
    assert!(updated.contains("features = [\"sync\"]"), "{updated}");
    assert!(updated.contains("optional = true"), "{updated}");
}

#[cfg(unix)]
#[test]
fn test_keeps_explicit_internal_paths_when_registry_version_is_equal_or_newer() {
    for (local_version, registry_version, requirement) in [
        ("0.16.0", "0.16.0", "^0.16"),
        ("0.16.0", "0.17.0", "^0.16"),
        ("0.16.0-rc.2", "0.17.0", "^0.16.0-rc.2"),
    ] {
        let temp = tempfile::tempdir().expect("temporary directory");
        let root = Utf8Path::from_path(temp.path()).expect("UTF-8 temp path");
        let project = root.join("project");
        write_crate(&project, "qubit-datatype", local_version);

        let cases = [
            (
                "fuzz",
                "[dependencies]\nqubit-datatype = { path = \"..\", version = \"^0.15\", features = [\"all\"] }\n",
                "..",
            ),
            (
                "benches/standalone",
                "[dev-dependencies]\nqubit-datatype = { path = \"../..\" }\n",
                "../..",
            ),
            (
                "examples/standalone",
                "[workspace.dependencies.datatype]\npackage = \"qubit-datatype\"\npath = \"../..\"\n",
                "../..",
            ),
            (
                "tests/fixtures/consumer",
                "[target.'cfg(unix)'.build-dependencies]\nqubit-datatype = { path = \"../../..\" }\n",
                "../../..",
            ),
        ];
        for (directory, dependency, _) in cases {
            let fixture = project.join(directory);
            write_crate(&fixture, "consumer", "0.1.0");
            let manifest = fixture.join("Cargo.toml");
            let before = fs::read_to_string(&manifest).expect("read fixture manifest");
            fs::write(&manifest, format!("{before}\n[workspace]\n\n{dependency}")).expect("write fixture manifest");
        }

        let bin = fake_crates_io(&temp, registry_version);
        let mut paths = vec![bin];
        paths.extend(std::env::split_paths(&std::env::var_os("PATH").expect("PATH")));
        let output = Command::new(env!("CARGO_BIN_EXE_rs-infra-dependency"))
            .arg("--project")
            .arg(&project)
            .args(["update-prefix", "--prefix", "qubit-"])
            .env("PATH", std::env::join_paths(paths).expect("joined PATH"))
            .output()
            .expect("run prefix updater");

        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        for (directory, _, path) in cases {
            let updated =
                fs::read_to_string(project.join(directory).join("Cargo.toml")).expect("read updated manifest");
            assert!(
                updated.contains(&format!("path = \"{path}\"")),
                "{directory}: {updated}"
            );
            assert!(
                updated.contains(&format!("version = \"{requirement}\"")),
                "{directory}: {updated}"
            );
            if directory == "fuzz" {
                assert!(updated.contains("features = [\"all\"]"), "{updated}");
            }
        }
    }
}
