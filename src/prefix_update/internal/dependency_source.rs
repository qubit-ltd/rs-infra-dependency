// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use camino::Utf8PathBuf;

/// Source selected for a dependency declaration.
#[derive(Debug, Clone)]
pub(super) enum DependencySource {
    /// Package is resolved from its registry.
    Registry,
    /// Package is resolved from this local repository path.
    Path(
        /// Path to the local package selected for the dependency.
        Utf8PathBuf,
    ),
}
