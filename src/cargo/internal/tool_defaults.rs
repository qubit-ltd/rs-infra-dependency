// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use serde::Deserialize;

/// Toolchain settings loaded from the project's infrastructure defaults.
#[derive(Deserialize)]
pub(super) struct ToolDefaults {
    /// Rust toolchain used for Cargo commands launched for the project.
    pub(super) build_toolchain: String,
}
