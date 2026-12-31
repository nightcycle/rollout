//! What is rollout's own about calling Roblox: the names of its credentials, and its patch files.
//!
//! Everything else about Roblox's web APIs is in the `rbx-web` library
//! (<https://github.com/nightcycle/rbx-web-cli>), which other programs use too. Use `rbx_web` for the
//! document, requests and calls, and this crate for loading patches and reading credentials: with the
//! library's own functions for those two, rollout's files and variables are not found.

use std::path::Path;

use rbx_web::client::{CredentialNames, Credentials};
pub use rbx_web::overlay::{
    Applied, Dialect, LoadedSpec, Origin, Overlay, OverlayError, apply_to_spec, builtin,
};
use serde_json::Value;

const RESOURCES: &str = "resources";

/// A project's patch files: they start with `rollout-patch`, and can patch rollout's definitions.
pub const DIALECT: Dialect = Dialect {
    header: "rollout-patch",
    source_marker: "x-rollout-source",
    sections: &[RESOURCES],
};

/// The variables rollout reads its credentials from, and what it calls a project without the cookie.
pub const CREDENTIAL_NAMES: CredentialNames = CredentialNames {
    api_key: std::borrow::Cow::Borrowed("ROLLOUT_API_KEY"),
    cookie: std::borrow::Cow::Borrowed("ROBLOSECURITY"),
    key_only: std::borrow::Cow::Borrowed("the project is set to key-only"),
};

/// rollout's credentials, from a lookup of a variable by its exact name.
pub fn credentials(get: impl Fn(&str) -> Option<String>) -> Credentials {
    Credentials::from_lookup_as(CREDENTIAL_NAMES, get)
}

/// No credentials, under rollout's names: what a message says to set is what rollout reads.
pub fn no_credentials() -> Credentials {
    Credentials::none().with_names(CREDENTIAL_NAMES)
}

/// The patches in a project's folder, in file-name order. None when there is no such folder.
pub fn load_dir(directory: &Path, origin: Origin) -> Result<Vec<Overlay>, OverlayError> {
    rbx_web::overlay::load_dir(directory, origin, &DIALECT)
}

/// The pinned document with the built-in patches, and then the project's.
pub fn load_spec(project_patches: Option<&Path>) -> Result<LoadedSpec, OverlayError> {
    rbx_web::overlay::load_spec(project_patches, &DIALECT)
}

/// One patch file of a project, from its text.
pub fn parse(name: &str, origin: Origin, text: &str) -> Result<Overlay, OverlayError> {
    Overlay::from_yaml_str(name, origin, text, &DIALECT)
}

/// What a patch changes in the definition of `kind`, if anything.
pub fn resource_patch<'a>(overlay: &'a Overlay, kind: &str) -> Option<&'a Value> {
    overlay.section(RESOURCES, kind)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn a_projects_patch_file_is_read_as_it_always_was() {
        let overlay = parse(
            "p",
            Origin::Project,
            "rollout-patch: {reason: Moved, verified: 2026-12-01}\nresources:\n  badge: {properties: {enabled: {read: 'main:/isEnabled'}}}\noperations:\n  'GET badges/v1/badges/{badgeId}': {summary: S}\nspec:\n  paths:\n    /v1/new:\n      get:\n        servers: [{url: https://badges.roblox.com}]\n        x-rollout-source: undocumented",
        )
        .unwrap();
        assert!(resource_patch(&overlay, "badge").is_some());
        assert!(resource_patch(&overlay, "pass").is_none());
        let mut spec = load_spec(None).unwrap().spec;
        let applied = apply_to_spec(&mut spec, &[overlay]).unwrap();
        assert_eq!(applied[0].added_operations, ["GET badges/v1/new"]);
        let added = spec.operation("GET badges/v1/new").unwrap();
        assert!(DIALECT.is_undocumented(&spec, added));
        let known = spec.operation("GET badges/v1/badges/{badgeId}").unwrap();
        assert!(!DIALECT.is_undocumented(&spec, known));
    }

    #[test]
    fn a_patch_file_of_another_program_is_refused_by_name() {
        let error = parse(
            "other",
            Origin::Project,
            "rbx-web-patch: {reason: x}\nspec: {}",
        )
        .unwrap_err();
        assert!(error.to_string().contains("other"), "{error}");
        assert!(error.to_string().contains("rbx-web-patch"), "{error}");
    }

    #[test]
    fn credentials_are_read_from_rollouts_variables_only() {
        let all = credentials(|name| Some(name.to_owned()));
        assert_eq!(all.api_key.unwrap().expose(), "ROLLOUT_API_KEY");
        assert_eq!(all.cookie.unwrap().expose(), "ROBLOSECURITY");
        let library = credentials(|name| (name == "ROBLOX_API_KEY").then(|| "x".to_owned()));
        assert!(library.api_key.is_none());
    }
}
