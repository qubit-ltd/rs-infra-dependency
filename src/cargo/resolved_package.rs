// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use serde::Serialize;

/// A resolved package represented in a policy report.
///
/// # Examples
///
/// ```
/// use qubit_infra_dependency::ResolvedPackage;
///
/// let package = ResolvedPackage {
///     name: "serde".into(),
///     version: semver::Version::parse("1.0.0").expect("valid version"),
///     source: Some("registry+https://github.com/rust-lang/crates.io-index".into()),
/// };
/// assert_eq!(package.name, "serde");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedPackage {
    /// Cargo package name used in reports and diagnostics.
    pub name: String,
    /// Version selected by Cargo for this package.
    pub version: semver::Version,
    /// Registry, Git, or path source identifier, when Cargo reports one.
    pub source: Option<String>,
}
