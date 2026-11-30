// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use crate::Baseline;

/// A baseline together with the revision or content digest used to load it.
///
/// # Examples
///
/// Baselines are loaded from a fixed project configuration revision.
///
/// ```
/// use qubit_infra_dependency::{Baseline, LoadedBaseline};
///
/// let loaded = LoadedBaseline {
///     commit: "0123456789abcdef0123456789abcdef01234567".into(),
///     release: "v2026.09.0".into(),
///     baseline: Baseline::parse("serde 1.0\n").expect("valid baseline"),
/// };
/// assert_eq!(loaded.release, "v2026.09.0");
/// ```
#[derive(Debug, Clone)]
pub struct LoadedBaseline {
    /// Git commit for a legacy source, or SHA-256 digest for a project copy.
    pub commit: String,
    /// Baseline release selected by the shared current-policy file.
    pub release: String,
    /// Parsed and validated baseline.
    pub baseline: Baseline,
}
