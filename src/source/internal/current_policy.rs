// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use serde::Deserialize;

/// Release selected by the shared current-policy pointer.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CurrentPolicy {
    /// Release name shared by projects after an infrastructure update.
    pub(super) baseline: String,
}
