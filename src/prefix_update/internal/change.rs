// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use camino::Utf8PathBuf;

/// One dependency declaration changed in a manifest update plan.
#[derive(Debug)]
pub(super) struct Change {
    /// Manifest containing the changed declaration.
    pub(super) manifest: Utf8PathBuf,
    /// Effective package name of the dependency.
    pub(super) package: String,
    /// Original declaration rendered as TOML.
    pub(super) old: String,
    /// New declaration and selected source rendered for reporting.
    pub(super) new: String,
}
