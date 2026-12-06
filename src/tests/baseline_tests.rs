// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use std::fs::read_to_string;
use std::path::Path;

use crate::Baseline;
use crate::baseline::allows_direct_requirement;

#[test]
fn test_current_shared_baseline_uses_supported_direct_requirements() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("conf/policy");
    let current = read_to_string(directory.join("current.toml")).expect("current policy");
    let current: toml::Table = toml::from_str(&current).expect("baseline pointer");
    let release = current["baseline"].as_str().expect("baseline release");
    let source = read_to_string(directory.join("baselines").join(format!("{release}.txt"))).expect("baseline source");
    let baseline = Baseline::parse(&source).expect("shared baseline");

    for (name, requirement) in baseline.iter() {
        assert!(
            allows_direct_requirement(requirement.version()),
            "{name} {}",
            requirement.text()
        );
    }
}
