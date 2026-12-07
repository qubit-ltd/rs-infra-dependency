// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

//! Direct and resolved third-party dependency baseline parsing.

use std::collections::BTreeMap;

use semver::VersionReq;

use crate::PolicyError;

#[path = "dependency_requirement.rs"]
mod dependency_requirement;

pub use dependency_requirement::DependencyRequirement;

/// A complete, organization-wide map of external direct dependencies.
///
/// # Examples
///
/// ```
/// use qubit_infra_dependency::Baseline;
///
/// let baseline = Baseline::parse("serde 1.0\n").expect("valid baseline");
/// assert_eq!(baseline.requirement("serde").expect("serde rule").text(), "1.0");
/// ```
#[derive(Debug, Clone)]
pub struct Baseline {
    /// Parsed requirements keyed by Cargo package name.
    requirements: BTreeMap<String, DependencyRequirement>,
    /// Minimum versions for packages in the resolved dependency graph.
    resolved_requirements: BTreeMap<String, DependencyRequirement>,
}

impl Baseline {
    /// Parses a baseline whose non-comment lines are `<package> <requirement>`.
    ///
    /// Blank lines and lines beginning with `#` are ignored. Every other line
    /// must contain exactly one Cargo package name and one valid requirement.
    ///
    /// # Parameters
    ///
    /// * `text` - Baseline text containing one package requirement per line.
    ///
    /// # Returns
    ///
    /// Returns a baseline containing the parsed requirements on success.
    ///
    /// # Errors
    ///
    /// Returns [`PolicyError::InvalidBaseline`] when a line is malformed, a
    /// package name is invalid, a requirement cannot be parsed, or a package
    /// appears more than once.
    pub fn parse(text: &str) -> Result<Self, PolicyError> {
        let mut requirements = BTreeMap::new();
        for (index, raw_line) in text.lines().enumerate() {
            let line_number = index + 1;
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut fields = line.split_whitespace();
            let name = fields.next().ok_or_else(|| invalid_line(line_number, line))?;
            let requirement = fields.next().ok_or_else(|| invalid_line(line_number, line))?;
            if fields.next().is_some() || !is_package_name(name) {
                return Err(invalid_line(line_number, line));
            }
            let version = VersionReq::parse(requirement).map_err(|error| PolicyError::InvalidBaseline {
                message: format!("line {line_number}: invalid Cargo requirement {requirement:?}: {error}"),
            })?;
            if requirements
                .insert(
                    name.into(),
                    DependencyRequirement {
                        text: requirement.into(),
                        version,
                    },
                )
                .is_some()
            {
                return Err(PolicyError::InvalidBaseline {
                    message: format!("line {line_number}: duplicate package {name:?}"),
                });
            }
        }
        Ok(Self {
            requirements,
            resolved_requirements: BTreeMap::new(),
        })
    }

    /// Parses a TOML baseline containing `direct` and `resolved` tables.
    ///
    /// # Parameters
    ///
    /// * `text` - TOML document containing the baseline rules.
    ///
    /// # Returns
    ///
    /// Returns a baseline containing the parsed direct and resolved rules.
    ///
    /// # Errors
    ///
    /// Returns [`PolicyError::InvalidBaseline`] when the TOML is malformed,
    /// its format is unsupported, or a direct or resolved rule is invalid.
    pub fn parse_toml(text: &str) -> Result<Self, PolicyError> {
        /// The format-versioned TOML representation of a dependency baseline.
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Document {
            /// Baseline schema version, currently `3`.
            format: u32,
            /// Direct dependency requirements keyed by package name.
            #[serde(default)]
            direct: BTreeMap<String, String>,
            /// Resolved package minimums keyed by package name.
            #[serde(default)]
            resolved: BTreeMap<String, String>,
        }

        let document: Document = toml::from_str(text).map_err(|error| PolicyError::InvalidBaseline {
            message: format!("invalid TOML baseline: {error}"),
        })?;
        if document.format != 3 {
            return Err(PolicyError::InvalidBaseline {
                message: format!("unsupported TOML baseline format {}", document.format),
            });
        }
        let requirements = parse_rules(document.direct, false)?;
        let resolved_requirements = parse_rules(document.resolved, true)?;
        Ok(Self {
            requirements,
            resolved_requirements,
        })
    }

    /// Returns the policy requirement for one package, if the baseline names
    /// it.
    ///
    /// The returned value borrows the parsed requirement from this baseline and
    /// remains valid for as long as the baseline is borrowed.
    ///
    /// # Parameters
    ///
    /// * `package` - Cargo package name to look up.
    ///
    /// # Returns
    ///
    /// Returns `Some` for a package declared by the baseline, or `None` when no
    /// matching policy entry exists.
    #[must_use]
    #[inline]
    pub fn requirement(&self, package: &str) -> Option<&DependencyRequirement> {
        self.requirements.get(package)
    }

    /// Iterates package names and their requirements in lexicographic order.
    ///
    /// # Returns
    ///
    /// Returns an iterator over package names and their parsed requirements.
    ///
    /// The iterator borrows this baseline and yields entries in lexicographic
    /// order.
    #[inline]
    pub fn iter(&self) -> impl Iterator<Item = (&str, &DependencyRequirement)> {
        self.requirements
            .iter()
            .map(|(name, requirement)| (name.as_str(), requirement))
    }

    /// Iterates minimum-version rules for resolved packages.
    ///
    /// # Parameters
    ///
    /// * `self` - Baseline whose resolved-package requirements are iterated.
    ///
    /// # Returns
    ///
    /// Returns an iterator over resolved package names and their requirements
    /// in lexicographic order. The iterator borrows this baseline.
    #[inline]
    pub fn resolved_iter(&self) -> impl Iterator<Item = (&str, &DependencyRequirement)> {
        self.resolved_requirements
            .iter()
            .map(|(name, requirement)| (name.as_str(), requirement))
    }

    /// Returns whether this baseline contains resolved-package rules.
    ///
    /// # Parameters
    ///
    /// * `self` - Baseline whose resolved-package rules are checked.
    ///
    /// # Returns
    ///
    /// Returns `true` when at least one resolved-package rule is present.
    #[must_use]
    #[inline]
    pub fn has_resolved_rules(&self) -> bool {
        !self.resolved_requirements.is_empty()
    }
}

/// Returns whether any comparator specifies a patch component.
///
/// # Parameters
///
/// * `requirement` - Parsed Cargo version requirement to inspect.
///
/// # Returns
///
/// Returns `true` if any comparator includes a patch component.
#[must_use]
#[inline]
pub(crate) fn has_patch_comparator(requirement: &VersionReq) -> bool {
    requirement
        .comparators
        .iter()
        .any(|comparator| comparator.patch.is_some())
}

/// Returns whether a requirement can be used as a direct baseline rule.
///
/// # Parameters
///
/// * `requirement` - Parsed Cargo requirement to validate.
///
/// A prerelease or explicit version range can require a patch component.
///
/// # Returns
///
/// Returns `true` when the requirement is valid for a direct baseline rule.
#[must_use]
#[inline]
pub(crate) fn allows_direct_requirement(requirement: &VersionReq) -> bool {
    !has_patch_comparator(requirement)
        || requirement.comparators.iter().any(|comparator| {
            !comparator.pre.is_empty()
                || matches!(
                    comparator.op,
                    semver::Op::Greater | semver::Op::GreaterEq | semver::Op::Less | semver::Op::LessEq
                )
        })
}

/// Parses and validates direct requirements or resolved-package minimums.
///
/// # Parameters
///
/// * `rules` - Raw package requirements keyed by Cargo package name.
/// * `resolved` - Whether each rule must be a stable lower bound.
///
/// # Returns
///
/// Returns the validated requirements keyed by package name.
///
/// # Errors
///
/// Returns [`PolicyError::InvalidBaseline`] for an invalid name or requirement.
fn parse_rules(
    rules: BTreeMap<String, String>,
    resolved: bool,
) -> Result<BTreeMap<String, DependencyRequirement>, PolicyError> {
    let mut parsed = BTreeMap::new();
    for (name, text) in rules {
        if !is_package_name(&name) {
            return Err(PolicyError::InvalidBaseline {
                message: format!("invalid package name {name:?}"),
            });
        }
        if resolved && !text.starts_with(">=") {
            return Err(PolicyError::InvalidBaseline {
                message: format!("resolved rule for {name:?} must use >=MAJOR.MINOR.PATCH"),
            });
        }
        let version = VersionReq::parse(&text).map_err(|error| PolicyError::InvalidBaseline {
            message: format!("invalid requirement {text:?} for {name:?}: {error}"),
        })?;
        if resolved {
            let version_text = text.trim_start_matches(">=").trim();
            let parsed_version =
                semver::Version::parse(version_text).map_err(|error| PolicyError::InvalidBaseline {
                    message: format!("resolved rule for {name:?} must use a complete version: {error}"),
                })?;
            if parsed_version.pre.is_empty()
                && parsed_version.build.is_empty()
                && text.trim() == format!(">={parsed_version}")
            {
                // The normalized form is intentionally limited to a stable
                // lower bound.
            } else {
                return Err(PolicyError::InvalidBaseline {
                    message: format!("resolved rule for {name:?} must use >=MAJOR.MINOR.PATCH"),
                });
            }
        }
        parsed.insert(name, DependencyRequirement { text, version });
    }
    Ok(parsed)
}

/// Creates the structured error for a malformed baseline line.
///
/// # Parameters
///
/// * `line_number` - One-based line number in the input.
/// * `line` - Malformed line contents.
///
/// # Returns
///
/// Returns an error identifying the expected fields and offending line.
#[must_use]
fn invalid_line(line_number: usize, line: &str) -> PolicyError {
    PolicyError::InvalidBaseline {
        message: format!("line {line_number}: expected `<package> <requirement>`, found {line:?}"),
    }
}

/// Checks the restricted package-name grammar accepted by baseline files.
///
/// # Parameters
///
/// * `name` - Candidate Cargo package name.
///
/// # Returns
///
/// Returns `true` when the name contains only ASCII letters, digits, `-`, or
/// `_`.
#[must_use]
#[inline]
fn is_package_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}
