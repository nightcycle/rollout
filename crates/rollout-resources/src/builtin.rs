//! The built-in resource definitions, compiled in from `resources/`.

use crate::definition::{Definition, DefinitionError};

/// Each built-in file as `(kind, text)`, in the order `builtin` returns them.
const FILES: [(&str, &str); 40] = [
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
    (
        "secret",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/secret.yml"
        )),
    ),
    (
        "notification",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/notification.yml"
        )),
    ),
    (
        "event",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/event.yml"
        )),
    ),
    (
        "playerAttribute",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/player-attribute.yml"
        )),
    ),
    (
        "serverAttribute",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/server-attribute.yml"
        )),
    ),
    (
        "scoringConfiguration",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/scoring-configuration.yml"
        )),
    ),
    // After the scoring configuration it belongs to: a signal needs its configuration.
    (
        "customSignal",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/custom-signal.yml"
        )),
    ),
    (
        "analyticsAlert",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/analytics-alert.yml"
        )),
    ),
    (
        "logAttributeRule",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/log-attribute-rule.yml"
        )),
    ),
    (
        "thumbnail",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/thumbnail.yml"
        )),
    ),
    (
        "asset",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/asset.yml"
        )),
    ),
    // After the asset it belongs to: a version is listed for each asset state binds.
    (
        "assetVersion",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/asset-version.yml"
        )),
    ),
    (
        "config",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/config.yml"
        )),
    ),
    // After the config it belongs to: a revision is listed for each config state binds.
    (
        "configRevision",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/config-revision.yml"
        )),
    ),
    (
        "language",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/language.yml"
        )),
    ),
    (
        "translation",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/translation.yml"
        )),
    ),
    (
        "translator",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/translator.yml"
        )),
    ),
    (
        "translatorGroup",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/translator-group.yml"
        )),
    ),
    (
        "translatorGroupRole",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/translator-group-role.yml"
        )),
    ),
    (
        "plugin",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/plugin.yml"
        )),
    ),
    (
        "dashboard",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/dashboard.yml"
        )),
    ),
    (
        "icon",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/icon.yml"
        )),
    ),
    (
        "groupEvent",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/group-event.yml"
        )),
    ),
    // The creatives come before the campaigns that name them, so that one run registers a creative
    // before it creates the campaign that uses it.
    (
        "adCreative",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/ad-creative.yml"
        )),
    ),
    (
        "adCampaign",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/ad-campaign.yml"
        )),
    ),
    (
        "homepageThumbnail",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/homepage-thumbnail.yml"
        )),
    ),
    (
        "homepagePersonalization",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/homepage-personalization.yml"
        )),
    ),
    (
        "creatorStoreProduct",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/creator-store-product.yml"
        )),
    ),
    // After the supported languages: a thumbnail can only be uploaded for a language the
    // experience already supports.
    (
        "localizedThumbnail",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/localized-thumbnail.yml"
        )),
    ),
    // After the supported languages: an entry's translation is for a language the experience supports,
    // and removals run in the reverse of this order, so an entry is taken away before its language.
    (
        "localizationEntry",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/localization-entry.yml"
        )),
    ),
    // A draft experiment of the experience: nothing else of the experience depends on it.
    (
        "experiment",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/experiment.yml"
        )),
    ),
    // Reports only: the rules Roblox generated or the creator ignored, and the videos on the page.
    (
        "autoGeneratedLogRule",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/auto-generated-log-rule.yml"
        )),
    ),
    (
        "ignoredLogRule",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/ignored-log-rule.yml"
        )),
    ),
    (
        "videoThumbnail",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/video-thumbnail.yml"
        )),
    ),
    // The owner's asset upload quotas, a report read on request.
    (
        "assetQuota",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/asset-quota.yml"
        )),
    ),
];

/// The built-in definitions, in the order they are applied.
pub fn builtin() -> Result<Vec<Definition>, DefinitionError> {
    builtin_with_patches(&[])
}

/// The built-in definitions, each with the given merge patches applied, in order, before parsing.
/// `patches` pairs a kind with a patch. A patch for a kind that does not exist is an error naming the kind.
pub fn builtin_with_patches(
    patches: &[(&str, &serde_json::Value)],
) -> Result<Vec<Definition>, DefinitionError> {
    for (kind, _) in patches {
        if !FILES.iter().any(|(name, _)| name == kind) {
            return Err(DefinitionError::Invalid {
                location: format!("resources.{kind}"),
                message: format!("unknown built-in resource kind `{kind}`"),
            });
        }
    }
    let definitions = FILES
        .iter()
        .map(|(kind, text)| {
            let mut value: serde_json::Value = serde_yaml_ng::from_str(text)
                .map_err(|error| DefinitionError::Yaml(error.to_string()))?;
            for (_, patch) in patches.iter().filter(|(name, _)| name == kind) {
                rbx_web::spec::merge_patch(&mut value, patch);
            }
            let patched = serde_yaml_ng::to_string(&value)
                .map_err(|error| DefinitionError::Yaml(error.to_string()))?;
            Definition::from_yaml_str(&patched)
        })
        .collect::<Result<Vec<_>, _>>()?;
    // Rules that need the whole set: a kind listed for each item of its parent has a parent that has items.
    if let Some(problem) = crate::definition::parent_problems(&definitions)
        .into_iter()
        .next()
    {
        return Err(DefinitionError::Invalid {
            location: problem.location,
            message: problem.message,
        });
    }
    Ok(definitions)
}

/// The built-in definition of one kind, or `None` when there is no such kind.
pub fn builtin_definition(kind: &str) -> Result<Option<Definition>, DefinitionError> {
    FILES
        .iter()
        .find(|(name, _)| *name == kind)
        .map(|(_, text)| Definition::from_yaml_str(text))
        .transpose()
}

/// The first line of the opening comment of a built-in kind's file: what the kind is, in the words the
/// resource reference and the project schema use. `None` for a kind that is not built in, or a file that
/// opens with no comment.
pub fn builtin_description(kind: &str) -> Option<String> {
    let (_, text) = FILES.iter().find(|(name, _)| *name == kind)?;
    text.trim_start_matches('\u{feff}')
        .lines()
        .skip_while(|line| line.trim().is_empty())
        .map_while(|line| line.trim().strip_prefix('#').map(str::trim))
        .next()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
}
