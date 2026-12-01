// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

//! Dependency inventory scanning and report rendering.

use std::collections::BTreeMap;

use camino::Utf8PathBuf;
use cargo_metadata::DependencyKind;
use cargo_metadata::MetadataCommand;
use serde::Serialize;

use crate::PolicyError;
use crate::cargo::build_toolchain;

/// A dependency declared by a package in an inventory scan.
///
/// # Examples
///
/// ```
/// use qubit_infra_dependency::InventoryDependency;
///
/// let dependency = InventoryDependency {
///     package: "example".into(),
///     name: "serde".into(),
///     requirement: Some("1.0".into()),
///     source: "registry-or-git".into(),
///     kind: "normal".into(),
///     optional: false,
/// };
/// assert!(!dependency.optional);
/// ```
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct InventoryDependency {
    /// Package declaring the dependency.
    pub package: String,
    /// Dependency name as it appears in Cargo.toml.
    pub name: String,
    /// Declared Cargo version requirement, if this is a registry dependency.
    pub requirement: Option<String>,
    /// Dependency origin (`registry`, `git`, `path`, or `workspace`).
    pub source: String,
    /// Dependency kind (`normal`, `build`, or `dev`).
    pub kind: String,
    /// Whether the dependency is optional.
    pub optional: bool,
}

/// A package resolved while scanning one project root.
///
/// # Examples
///
/// ```
/// use camino::Utf8PathBuf;
/// use qubit_infra_dependency::InventoryProject;
///
/// let project = InventoryProject {
///     project: Utf8PathBuf::from("."),
///     packages: Vec::new(),
///     dependencies: Vec::new(),
///     resolved: Vec::new(),
/// };
/// assert!(project.packages.is_empty());
/// ```
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct InventoryProject {
    /// Project root.
    pub project: Utf8PathBuf,
    /// Packages belonging to this project/workspace.
    pub packages: Vec<String>,
    /// Direct dependency declarations found in the workspace.
    pub dependencies: Vec<InventoryDependency>,
    /// Resolved packages in Cargo's dependency graph.
    pub resolved: Vec<crate::ResolvedPackage>,
}

/// Complete result of a multi-project inventory scan.
///
/// # Examples
///
/// ```
/// use qubit_infra_dependency::Inventory;
///
/// let inventory = Inventory {
///     schema_version: 1,
///     projects: Vec::new(),
///     direct_requirements: Default::default(),
///     conflicts: Default::default(),
///     warnings: Vec::new(),
/// };
/// assert!(inventory.projects.is_empty());
/// ```
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Inventory {
    /// Inventory schema version.
    pub schema_version: u32,
    /// Scanned projects.
    pub projects: Vec<InventoryProject>,
    /// Requirements observed for each direct dependency.
    pub direct_requirements: BTreeMap<String, Vec<String>>,
    /// Names whose declarations disagree and therefore need a policy decision.
    pub conflicts: BTreeMap<String, Vec<String>>,
    /// Non-fatal Cargo metadata failures encountered while collecting the
    /// resolved dependency graph. Direct declarations are still collected
    /// when Cargo can parse manifests without resolving dependencies.
    pub warnings: Vec<String>,
}

/// Scan project roots without changing manifests, lockfiles, or the baseline.
///
/// Each root is first passed to Cargo metadata with `--no-deps`, so workspace
/// members and their direct declarations can be reported even when Cargo
/// cannot resolve one of their dependencies. A second metadata pass collects
/// resolved packages when possible. The input paths are not required to be
/// canonical, but each must identify a Cargo manifest.
///
/// # Errors
///
/// Returns [`PolicyError::Cargo`] when Cargo cannot parse a root's manifests.
/// Missing toolchain defaults and failures that occur only during dependency
/// resolution are recorded as warnings and do not prevent collecting direct
/// declarations.
///
/// # Parameters
///
/// * `projects` - Cargo project roots to scan.
///
/// # Returns
///
/// Returns the collected inventory and conflicts across all supplied roots.
pub fn scan_projects(projects: &[Utf8PathBuf]) -> Result<Inventory, PolicyError> {
    scan(projects, true)
}

/// Collects direct dependency declarations without resolving dependency graphs.
///
/// # Parameters
///
/// * `projects` - Cargo project roots to scan.
///
/// # Returns
///
/// Returns the direct inventory and conflicts across all supplied roots.
///
/// # Errors
///
/// Returns a Cargo error when a project manifest cannot be read by Cargo.
pub(crate) fn scan_direct_dependencies(projects: &[Utf8PathBuf]) -> Result<Inventory, PolicyError> {
    scan(projects, false)
}

fn scan(projects: &[Utf8PathBuf], resolve: bool) -> Result<Inventory, PolicyError> {
    let mut scanned = Vec::with_capacity(projects.len());
    let mut warnings = Vec::new();
    for project in projects {
        let toolchain = match build_toolchain(project) {
            Ok(toolchain) => Some(toolchain),
            Err(error) => {
                warnings.push(format!(
                    "{project}: could not load toolchain defaults; using Cargo's default toolchain: {error}"
                ));
                None
            }
        };
        let manifest = project.join("Cargo.toml");
        let mut command = MetadataCommand::new();
        command.manifest_path(manifest.as_std_path());
        command.no_deps();
        if let Some(toolchain) = &toolchain {
            command.env("RUSTUP_TOOLCHAIN", toolchain.clone());
        }
        let metadata = command.exec().map_err(|error| PolicyError::Cargo {
            code: "DP201",
            message: format!("{}: {}", project, error),
        })?;
        let members = metadata.workspace_packages();
        let packages = members.iter().map(|p| p.name.to_string()).collect::<Vec<_>>();
        let dependencies = members
            .iter()
            .flat_map(|package| {
                package.dependencies.iter().map(move |dependency| InventoryDependency {
                    package: package.name.to_string(),
                    name: dependency.name.to_string(),
                    requirement: Some(dependency.req.to_string()),
                    source: if dependency.path.is_some() {
                        "path"
                    } else if dependency.source.is_some() {
                        "registry-or-git"
                    } else {
                        "workspace"
                    }
                    .into(),
                    kind: match dependency.kind {
                        DependencyKind::Normal => "normal",
                        DependencyKind::Build => "build",
                        DependencyKind::Development => "dev",
                        _ => "other",
                    }
                    .into(),
                    optional: dependency.optional,
                })
            })
            .collect();
        let resolved = if resolve {
            let mut command = MetadataCommand::new();
            command.manifest_path(manifest.as_std_path());
            if let Some(toolchain) = toolchain {
                command.env("RUSTUP_TOOLCHAIN", toolchain);
            }
            match command.exec() {
                Ok(metadata) => crate::cargo::resolved_packages(&metadata),
                Err(error) => {
                    warnings.push(format!("{project}: dependency resolution failed: {error}"));
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };
        scanned.push(InventoryProject {
            project: project.clone(),
            packages,
            dependencies,
            resolved,
        });
    }

    let mut observed: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for project in &scanned {
        for dependency in &project.dependencies {
            if dependency.source != "workspace"
                && dependency.source != "path"
                && let Some(requirement) = &dependency.requirement
                && !observed
                    .entry(dependency.name.clone())
                    .or_default()
                    .contains(requirement)
            {
                observed.get_mut(&dependency.name).unwrap().push(requirement.clone());
            }
        }
    }
    let conflicts = observed
        .iter()
        .filter(|(_, values)| values.len() > 1)
        .map(|(name, values)| (name.clone(), values.clone()))
        .collect();
    Ok(Inventory {
        schema_version: 1,
        projects: scanned,
        direct_requirements: observed,
        conflicts,
        warnings,
    })
}

/// Render an inventory as stable, pretty-printed JSON.
///
/// # Errors
///
/// Returns [`PolicyError::Report`] if serialization fails.
///
/// # Parameters
///
/// * `inventory` - Inventory data to serialize.
///
/// # Returns
///
/// Returns pretty-printed JSON text on success.
pub fn render_inventory_json(inventory: &Inventory) -> Result<String, PolicyError> {
    serde_json::to_string_pretty(inventory).map_err(|error| PolicyError::Report {
        message: error.to_string(),
    })
}

/// Render an inventory as a concise Markdown review artifact.
///
/// Projects and dependency names retain the stable ordering produced by the
/// inventory scan, making the result suitable for review and comparison.
///
/// # Parameters
///
/// * `inventory` - Inventory data to render.
///
/// # Returns
///
/// Returns the rendered Markdown document.
pub fn render_inventory_markdown(inventory: &Inventory) -> String {
    let mut output = format!(
        "# Dependency Inventory\n\nProjects scanned: {}\n\n",
        inventory.projects.len()
    );
    output.push_str("| Dependency | Declared requirements |\n|---|---|\n");
    for (name, requirements) in &inventory.direct_requirements {
        output.push_str(&format!("| `{name}` | `{}` |\n", requirements.join("`, `")));
    }
    if !inventory.conflicts.is_empty() {
        output.push_str("\n## Conflicts requiring baseline decisions\n\n");
        for (name, requirements) in &inventory.conflicts {
            output.push_str(&format!("- `{name}`: {}\n", requirements.join(", ")));
        }
    }
    if !inventory.warnings.is_empty() {
        output.push_str("\n## Warnings\n\n");
        for warning in &inventory.warnings {
            output.push_str(&format!("- {warning}\n"));
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::Inventory;
    use super::render_inventory_json;
    use super::render_inventory_markdown;

    #[test]
    fn test_renders_inventory_json_and_markdown_from_the_library_target() {
        let inventory = Inventory {
            schema_version: 1,
            projects: Vec::new(),
            direct_requirements: BTreeMap::from([("serde".into(), vec!["^1.0".into()])]),
            conflicts: BTreeMap::new(),
            warnings: Vec::new(),
        };

        let json = render_inventory_json(&inventory).expect("inventory JSON");
        assert!(json.contains("serde"));
        assert!(render_inventory_markdown(&inventory).contains("`^1.0`"));
    }
}
