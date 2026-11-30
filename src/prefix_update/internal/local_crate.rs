// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use camino::Utf8PathBuf;
use semver::Version;

/// Stable local package candidate selected for a dependency update.
#[derive(Debug, Clone)]
pub(super) struct LocalCrate {
    /// Directory containing the package manifest and source.
    pub(super) path: Utf8PathBuf,
    /// Stable package version declared by the local manifest.
    pub(super) version: Version,
}
