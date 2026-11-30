// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use camino::Utf8PathBuf;
use toml_edit::DocumentMut;

use super::change::Change;

/// Parsed manifest and edits held until every update plan has succeeded.
#[derive(Debug)]
pub(super) struct ManifestPlan {
    /// Path to the manifest that will be written.
    pub(super) path: Utf8PathBuf,
    /// Updated manifest retained in memory until commit of the full plan.
    pub(super) document: DocumentMut,
    /// Dependency edits to print after planning succeeds.
    pub(super) changes: Vec<Change>,
}
