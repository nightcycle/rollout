//! The built-in resource definitions, compiled in from `resources/`.

use crate::definition::{Definition, DefinitionError};

/// Each built-in file as `(kind, text)`, in the order `builtin` returns them.
const FILES: [(&str, &str); 5] = [
    (
        "experience",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/experience.yml"
        )),
    ),
    (
        "place",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/place.yml"
        )),
    ),
    (
        "pass",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/pass.yml"
        )),
    ),
    (
        "product",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/product.yml"
        )),
    ),
    (
        "badge",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/badge.yml"
        )),
    ),
];

/// The five built-in definitions: experience, place, pass, product, badge.
pub fn builtin() -> Result<Vec<Definition>, DefinitionError> {
    FILES
        .iter()
        .map(|(_, text)| Definition::from_yaml_str(text))
        .collect()
}

/// The built-in definition of one kind, or `None` when there is no such kind.
pub fn builtin_definition(kind: &str) -> Result<Option<Definition>, DefinitionError> {
    FILES
        .iter()
        .find(|(name, _)| *name == kind)
        .map(|(_, text)| Definition::from_yaml_str(text))
        .transpose()
}
