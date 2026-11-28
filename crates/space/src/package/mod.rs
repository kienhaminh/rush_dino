//! Declarative folder-based Space packages (`space.toml`, `migrations/*.sql`, `skills/<name>/SKILL.md`).

mod bundled;
mod install;
mod manifest;

pub use bundled::{bundled_space_catalog, sync_bundled_space_packages, BundledSpaceSpec};
pub use install::{
    install_package_from_source, load_package, load_packages_from_dir, remove_package_dir,
};
pub use manifest::{FolderSpace, SpaceManifest, SpaceQueryParamSpec, SpaceQuerySpec};

#[cfg(test)]
#[path = "package_tests.rs"]
mod tests;
