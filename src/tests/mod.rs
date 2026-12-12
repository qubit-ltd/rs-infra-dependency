// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

mod baseline_tests;
mod cargo_tests;

pub(crate) fn configured_build_toolchain() -> String {
    let defaults: toml::Value = toml::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/.infra/tools/defaults.toml"
    )))
    .expect("project tool defaults");
    defaults
        .get("build_toolchain")
        .and_then(toml::Value::as_str)
        .expect("configured build toolchain")
        .to_owned()
}
