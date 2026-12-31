//! Tests for the Creator Store product definition, loaded from its file.
//!
//! A product is adopted by its ID: it has no parent and no list, and the project supplies the
//! label. There is no create, since Roblox answers one with a resource path
//! (`creator-store-products/<id>`) and the format cannot take the ID out of it. Whether a product
//! is published and its base price are written by the update call with a field mask; the asset it
//! sells, whether it can be bought, who sells it and what restricts it are reported. A product is
//! not part of the sandbox experience, so nothing here has been run against Roblox.

use std::collections::BTreeSet;

use rbx_web::lenient::Warnings;
use rbx_web::spec::{AuthSet, ParamLocation, Period, RateLimit, Spec};
use serde_json::{Value, json};

use super::*;

const READ: &str = "GET apis/cloud/v2/creator-store-products/{creator_store_product_id}";
const UPDATE: &str = "PATCH apis/cloud/v2/creator-store-products/{creator_store_product_id}";
const CREATE: &str = "POST apis/cloud/v2/creator-store-products";

fn product() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/creator-store-product.yml")).unwrap()
}

fn context() -> ParamContext<'static> {
    ParamContext {
        id: Some("123456"),
        ..ParamContext::default()
    }
}

fn desired(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

fn names(definition: &Definition) -> Vec<&str> {
    definition
        .properties
        .iter()
        .map(|(name, _)| name.as_str())
        .collect()
}

fn keys(value: &Value) -> BTreeSet<String> {
    value.as_object().unwrap().keys().cloned().collect()
}

fn operation_document<'a>(spec: &'a Spec, id: &str) -> &'a Value {
    let operation = spec.operation(id).unwrap();
    assert_eq!(operation.id, id);
    assert_eq!(operation.transports.len(), 1);
    spec.pointer(&operation.transports[0].pointer).unwrap()
}

/// The schema of an operation's 200 response body, or of its request body when `request`.
fn product_schema<'a>(spec: &'a Spec, id: &str, request: bool) -> &'a Value {
    let raw = operation_document(spec, id);
    let schema = if request {
        &raw["requestBody"]["content"]["application/json"]["schema"]
    } else {
        &raw["responses"]["200"]["content"]["application/json"]["schema"]
    };
    spec.resolve(schema)
}

fn json_body(call: &WriteCall) -> &Value {
    match &call.body {
        WriteBody::Json(value) => value,
        other => panic!("expected a JSON body, got {other:?}"),
    }
}

/// A product as Roblox answers for one, with every field of the spec's `CreatorStoreProduct`.
/// A plugin sold by a user for $4.99.
fn plugin_product() -> Value {
    json!({
        "path": "creator-store-products/123456",
        "basePrice": {
            "currencyCode": "USD",
            "quantity": {"significand": 4_990_000_000u64, "exponent": -9}
        },
        "purchasePrice": {
            "currencyCode": "USD",
            "quantity": {"significand": 5_190_000_000u64, "exponent": -9}
        },
        "published": true,
        "restrictions": [],
        "purchasable": true,
        "userSeller": "users/1",
        "groupSeller": null,
        "modelAssetId": null,
        "pluginAssetId": "7001",
        "audioAssetId": null,
        "decalAssetId": null,
        "meshPartAssetId": null,
        "videoAssetId": null,
        "fontFamilyAssetId": null
    })
}

fn read_product(definition: &Definition, body: Value) -> (Vec<(String, Observed)>, Warnings) {
    let mut sources = Sources::new();
    sources.insert("product", body);
    let mut warnings = Warnings::new();
    let out = observe(
        definition,
        &sources,
        "creatorStoreProducts.p",
        &mut warnings,
    );
    (out, warnings)
}

fn value_of(out: &[(String, Observed)], name: &str) -> Observed {
    out.iter()
        .find(|(n, _)| n == name)
        .map(|(_, o)| o.clone())
        .unwrap_or_else(|| panic!("no property {name}"))
}

// ------------------------------------------------------------------ the spec

#[test]
fn it_matches_the_pinned_spec_including_required_fields() {
    assert_eq!(validate(&product(), &Spec::embedded().unwrap()), []);
}

#[test]
fn it_is_built_in_after_the_homepage_kinds_and_is_this_file() {
    let all = builtin().unwrap();
    let at = |kind: &str| all.iter().position(|d| d.kind == kind).unwrap();
    assert!(at("creatorStoreProduct") > at("homepagePersonalization"));
    assert_eq!(all[at("creatorStoreProduct")], product());
    assert_eq!(
        builtin_definition("creatorStoreProduct").unwrap().unwrap(),
        product()
    );
}

#[test]
fn every_operation_accepts_a_key_and_oauth_and_no_cookie() {
    let spec = Spec::embedded().unwrap();
    for (id, scope) in [
        (READ, "creator-store-product:read"),
        (UPDATE, "creator-store-product:write"),
        (CREATE, "creator-store-product:write"),
    ] {
        let operation = spec.operation(id).unwrap();
        assert_eq!(operation.stability.as_deref(), Some("BETA"), "{id}");
        assert_eq!(operation.transports.len(), 1, "{id}");
        let transport = &operation.transports[0];
        assert_eq!(transport.base_url, "https://apis.roblox.com", "{id}");
        // Only the key and OAuth: nothing here is a cookie, so nothing here is marked as one.
        assert_eq!(
            transport.auth,
            AuthSet {
                api_key: true,
                cookie: false,
                oauth2: true,
            },
            "{id}"
        );
        assert_eq!(transport.scopes, [scope], "{id}");
        assert_eq!(
            transport.rate_limit,
            Some(RateLimit {
                max: 30,
                period: Period::Minute,
            }),
            "{id}"
        );
    }
}

#[test]
fn the_read_and_the_update_take_the_product_id_as_text_in_the_path() {
    let spec = Spec::embedded().unwrap();
    for (id, extra) in [
        (READ, vec![]),
        (
            UPDATE,
            vec![
                ("updateMask", ParamLocation::Query, false),
                ("allowMissing", ParamLocation::Query, false),
            ],
        ),
    ] {
        let transport = &spec.operation(id).unwrap().transports[0];
        let parameters: Vec<(&str, ParamLocation, bool)> = transport
            .parameters
            .iter()
            .map(|p| (p.name.as_str(), p.location, p.required))
            .collect();
        let mut expected = vec![("creator_store_product_id", ParamLocation::Path, true)];
        expected.extend(extra);
        assert_eq!(parameters, expected, "{id}");
        let raw = operation_document(&spec, id);
        let parameter = spec.resolve(&raw["parameters"][0]);
        assert_eq!(parameter["schema"]["type"], "string", "{id}");
    }
    // `allowMissing` would create a product that is not found. The document does not say that the
    // ID may be chosen, or what it means, so it is not used.
    let raw = operation_document(&spec, UPDATE);
    let allow_missing = spec.resolve(&raw["parameters"][2]);
    assert_eq!(allow_missing["name"], "allowMissing");
    assert!(
        allow_missing["description"]
            .as_str()
            .unwrap()
            .starts_with("If set to true, and the creator store product is not found")
    );
}

// ------------------------------------------------------------------ the shape

#[test]
fn it_is_adopted_by_id_without_a_parent_list_label_or_create() {
    let d = product();
    assert_eq!(d.kind, "creatorStoreProduct");
    assert_eq!(d.section.as_deref(), Some("creatorStoreProducts"));
    assert!(!d.singleton);
    assert!(d.parent.is_none());
    assert!(d.list.is_none());
    assert!(d.label.is_none());
    assert!(d.id.is_none());
    assert!(d.example_label.is_none());
    assert!(d.order.is_none());
    assert!(d.context.is_empty());
    assert_eq!(
        d.read
            .iter()
            .map(|(name, source)| (name.as_str(), source.op.as_str()))
            .collect::<Vec<_>>(),
        [("product", READ)]
    );
    let source = d.source("product").unwrap();
    assert_eq!(
        source.params,
        [("creator_store_product_id".to_owned(), ParamValue::Id)]
    );
    assert!(!source.anonymous && !source.optional);
    assert!(!reads_item(&d, None));
    assert_eq!(
        sources_needed(&d, None),
        ["product"],
        "every property reads from the one source"
    );
    assert!(!d.source_is_shared("product"));
    assert_eq!(
        resolve_params(&source.params, &context()).unwrap(),
        json!({"creator_store_product_id": "123456"})
            .as_object()
            .unwrap()
            .clone()
    );
}

#[test]
fn it_has_no_create_because_roblox_answers_one_with_a_resource_path() {
    let d = product();
    assert!(d.create.is_none());
    assert!(
        plan_create(&d, &[], &context())
            .unwrap_err()
            .contains("no `create`")
    );
    // The create's answer is the product, whose only name for itself is `path`.
    let spec = Spec::embedded().unwrap();
    let transport = &spec.operation(CREATE).unwrap().transports[0];
    let fields = rbx_web::spec::response_fields(&spec, transport);
    assert!(fields.contains_key("/path"));
    assert!(!fields.keys().any(|pointer| pointer.to_lowercase() == "/id"));
    let schema = product_schema(&spec, CREATE, false);
    // The document words the rest of the description (and the example's number) as it likes;
    // what matters is that it names the resource path and its format.
    let description = schema["properties"]["path"]["description"]
        .as_str()
        .unwrap();
    assert!(description.starts_with("The resource path of the creator store product."));
    assert!(description.contains("Format: `creator-store-products/{creator_store_product_id}`"));
    assert!(
        schema["properties"]["path"]["example"]
            .as_str()
            .unwrap()
            .starts_with("creator-store-products/")
    );
    // So no create is defined, and no property writes to one.
    for (name, property) in &d.properties {
        assert!(
            property.write.iter().all(|write| write.target != "create"),
            "{name}"
        );
    }
}

#[test]
fn the_update_takes_its_fields_in_a_json_body_and_names_them_in_a_mask() {
    let d = product();
    assert_eq!(
        d.update
            .iter()
            .map(|(name, target)| (name.as_str(), target.op.as_str()))
            .collect::<Vec<_>>(),
        [("main", UPDATE)]
    );
    let target = &d.update[0].1;
    assert_eq!(
        target.params,
        [("creator_store_product_id".to_owned(), ParamValue::Id)]
    );
    assert_eq!(target.body, BodyKind::Json);
    assert_eq!(target.mask.as_deref(), Some("updateMask"));
    assert!(target.fixed.is_empty());
    assert!(!target.whole && !target.costs_robux && !target.spends_money);
    assert!(target.wait.is_none() && target.then.is_none() && target.failed.is_none());
    assert!(target.id.is_none() && target.identity.is_none());
}

#[test]
fn removing_a_product_from_the_project_unpublishes_it() {
    let d = product();
    assert_eq!(
        d.remove,
        RemoveDef::Set(vec![("published".into(), json!(false))])
    );
    // The named property is one an update target writes.
    let RemoveDef::Set(values) = &d.remove else {
        panic!("removal sets values");
    };
    assert!(plan_remove(&d, &context()).unwrap().is_none());
    let (calls, left) = plan_update(&d, values, &context()).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target, "main");
    assert_eq!(calls[0].op, UPDATE);
    assert_eq!(
        calls[0].params,
        json!({"creator_store_product_id": "123456", "updateMask": "published"})
            .as_object()
            .unwrap()
            .clone()
    );
    assert_eq!(json_body(&calls[0]), &json!({"published": false}));
    // The spec has no delete of a product.
    let spec = Spec::embedded().unwrap();
    assert!(
        spec.operations()
            .filter(|op| op.path.contains("creator-store-products"))
            .all(|op| op.method != rbx_web::spec::Method::Delete)
    );
}

// ------------------------------------------------------------------ the properties

#[test]
fn it_has_the_properties_the_brief_names_and_nothing_is_marked_run() {
    let d = product();
    assert_eq!(
        names(&d),
        [
            "published",
            "basePrice.currencyCode",
            "basePrice.quantity.significand",
            "basePrice.quantity.exponent",
            "assetId",
            "purchasable",
            "seller.user",
            "seller.group",
            "restrictions",
        ]
    );
    for (name, property) in &d.properties {
        // Nothing has been run against Roblox, and which fields it leaves out is known only from
        // a live response.
        assert_eq!(property.verified, Verified::Documented, "{name}");
        assert!(!property.omitted_when_unset, "{name}");
        assert!(property.omitted_at.is_none(), "{name}");
        assert!(!property.undocumented, "{name}");
        assert!(property.default.is_none(), "{name}");
        assert!(property.caution.is_none(), "{name}");
        assert!(property.sent_with.is_empty(), "{name}");
        assert!(!property.recreate && !property.add_only, "{name}");
        assert_eq!(property.money, Money::No, "{name}");
        // Every property that is not read-only has a write: none needs an exemption.
        assert!(property.read_only || !property.write.is_empty(), "{name}");
        assert!(!property.read_only || property.write.is_empty(), "{name}");
    }
    let kinds = [
        ("published", PropertyKind::Boolean, false),
        ("basePrice.currencyCode", PropertyKind::String, false),
        (
            "basePrice.quantity.significand",
            PropertyKind::Integer,
            false,
        ),
        ("basePrice.quantity.exponent", PropertyKind::Integer, false),
        ("assetId", PropertyKind::String, true),
        ("purchasable", PropertyKind::Boolean, true),
        ("seller.user", PropertyKind::String, true),
        ("seller.group", PropertyKind::String, true),
        ("restrictions", PropertyKind::Json, true),
    ];
    for (name, kind, read_only) in kinds {
        let property = d.property(name).unwrap();
        assert_eq!(property.kind, kind, "{name}");
        assert_eq!(property.read_only, read_only, "{name}");
    }
}

#[test]
fn each_property_reads_and_writes_the_field_the_spec_names() {
    let spec = Spec::embedded().unwrap();
    let d = product();
    let response = product_schema(&spec, READ, false);
    let request = product_schema(&spec, UPDATE, true);
    for (name, field, writable) in [
        ("published", "/published", true),
        ("basePrice.currencyCode", "/basePrice/currencyCode", true),
        (
            "basePrice.quantity.significand",
            "/basePrice/quantity/significand",
            true,
        ),
        (
            "basePrice.quantity.exponent",
            "/basePrice/quantity/exponent",
            true,
        ),
        ("purchasable", "/purchasable", false),
        ("seller.user", "/userSeller", false),
        ("seller.group", "/groupSeller", false),
        ("restrictions", "/restrictions", false),
    ] {
        let property = d.property(name).unwrap();
        assert_eq!(
            property.read,
            [ReadRef {
                source: "product".to_owned(),
                pointer: field.to_owned(),
            }],
            "{name}"
        );
        if writable {
            assert_eq!(
                property.write,
                [WriteRef {
                    target: "main".to_owned(),
                    pointer: field.to_owned(),
                }],
                "{name}"
            );
        }
    }
    // The asset is read from whichever typed field is set: one of the seven the schema has.
    let typed: Vec<String> = d
        .property("assetId")
        .unwrap()
        .read
        .iter()
        .map(|reference| {
            assert_eq!(reference.source, "product");
            reference.pointer.trim_start_matches('/').to_owned()
        })
        .collect();
    assert_eq!(
        typed,
        [
            "modelAssetId",
            "pluginAssetId",
            "audioAssetId",
            "decalAssetId",
            "meshPartAssetId",
            "videoAssetId",
            "fontFamilyAssetId",
        ]
    );
    for field in &typed {
        assert_eq!(response["properties"][field]["type"], "string", "{field}");
        assert_eq!(request["properties"][field]["type"], "string", "{field}");
    }
    // The price is an exact decimal: a 64-bit significand and a 32-bit exponent, not a float.
    let quantity = spec.resolve(
        &spec.resolve(&response["properties"]["basePrice"]["allOf"][0])["properties"]["quantity"]
            ["allOf"][0],
    );
    assert_eq!(quantity["properties"]["significand"]["type"], "integer");
    assert_eq!(quantity["properties"]["significand"]["format"], "int64");
    assert_eq!(quantity["properties"]["exponent"]["type"], "integer");
    assert_eq!(quantity["properties"]["exponent"]["format"], "int32");
    // What the schema marks read-only is what the definition does not write; `purchasePrice` is the
    // one field the document describes as derived that the schema does not mark.
    for field in ["restrictions", "purchasable", "userSeller", "groupSeller"] {
        let readonly = response["properties"][field]["readOnly"] == true;
        assert!(readonly, "{field}");
    }
    assert!(
        response["properties"]["purchasePrice"]
            .get("readOnly")
            .is_none()
    );
    assert!(
        response["properties"]["purchasePrice"]["description"]
            .as_str()
            .unwrap()
            .starts_with("The effective purchase price for the user")
    );
}

#[test]
fn every_field_of_a_product_the_definition_leaves_out_is_named_here() {
    let spec = Spec::embedded().unwrap();
    let response = product_schema(&spec, READ, false);
    let fields = keys(&response["properties"]);
    assert_eq!(fields.len(), 15);
    // The same fields are in the update's body, which is the whole product.
    assert_eq!(
        keys(&product_schema(&spec, UPDATE, true)["properties"]),
        fields
    );
    // The fake product of these tests has exactly the fields the spec describes.
    assert_eq!(keys(&plugin_product()), fields);
    let d = product();
    let read: BTreeSet<String> = d
        .properties
        .iter()
        .flat_map(|(_, property)| property.read.iter())
        .map(|reference| {
            reference
                .pointer
                .trim_start_matches('/')
                .split('/')
                .next()
                .unwrap()
                .to_owned()
        })
        .collect();
    let mut left_out = fields;
    left_out.retain(|field| !read.contains(field));
    // `path` is the product's own address, and `purchasePrice` the price a user pays in their own
    // locale, which differs from caller to caller and is not a setting.
    assert_eq!(
        left_out,
        ["path", "purchasePrice"]
            .iter()
            .map(|field| (*field).to_owned())
            .collect::<BTreeSet<String>>()
    );
}

#[test]
fn the_doubts_say_what_the_document_says_and_only_where_a_write_bears_on_them() {
    let d = product();
    let doubts: Vec<(&str, &str)> = d
        .properties
        .iter()
        .filter_map(|(name, property)| {
            property
                .doubt
                .as_deref()
                .map(|doubt| (name.as_str(), doubt))
        })
        .collect();
    assert_eq!(
        doubts,
        [
            (
                "published",
                "Roblox's document lists a rate limit on distributing an asset on the Creator Store, and does not say whether publishing a product counts against it or what the update answers when it is used up."
            ),
            (
                "basePrice.currencyCode",
                "Roblox's document says only a base price in USD can be set, and that a free product must still set the currency code to USD."
            ),
            (
                "basePrice.quantity.significand",
                "Roblox's document says each product type supports only a fixed set of prices, lists them for a plugin alone ($0, then $4.99 to $249.99), and refers to a `productType` attribute that its schema does not have."
            ),
            (
                "basePrice.quantity.exponent",
                "Roblox's document says the exponent must be -9, but its example of a free product uses an exponent of 0."
            ),
        ]
    );
    // The three facts are in the document's own words.
    let spec = Spec::embedded().unwrap();
    let schema = product_schema(&spec, UPDATE, true);
    let price = schema["properties"]["basePrice"]["description"]
        .as_str()
        .unwrap();
    assert!(price.contains("The exponent **must** be -9"));
    assert!(price.contains("\"exponent\": 0"));
    assert!(price.contains("Currently, only setting\na base price in USD is supported."));
    assert!(
        price.contains("You must still set the `currencyCode` to USD, even for\nfree products.")
    );
    assert!(price.contains("see the `productType` attribute for the full list"));
    assert!(
        !schema["properties"]
            .as_object()
            .unwrap()
            .contains_key("productType")
    );
    let plugin = schema["properties"]["pluginAssetId"]["description"]
        .as_str()
        .unwrap();
    assert!(plugin.contains("Supported base prices in USD: $0, $4.99, $5.99,"));
    assert!(plugin.contains("$249.99"));
    // The rate limit the first doubt names is in the asset quota's document, as a quota type.
    let quota = spec
        .operation("GET apis/cloud/v2/users/{user_id}/asset-quotas")
        .unwrap();
    let raw = spec.pointer(&quota.transports[0].pointer).unwrap();
    let response = spec.resolve(&raw["responses"]["200"]["content"]["application/json"]["schema"]);
    let item = spec.resolve(&response["properties"]["assetQuotas"]["items"]);
    let kind = spec.resolve(&item["properties"]["quotaType"]);
    let text = serde_json::to_string(kind).unwrap();
    assert!(
        text.contains("RATE_LIMIT_CREATOR_STORE_DISTRIBUTE"),
        "{text}"
    );
    assert!(
        text.contains("Rate limit on how often one can distribute an asset on the Creator Store."),
        "{text}"
    );
}

#[test]
fn the_price_is_one_field_to_roblox_so_its_three_parts_are_written_together() {
    let d = product();
    for (name, others) in [
        (
            "basePrice.currencyCode",
            [
                "basePrice.quantity.significand",
                "basePrice.quantity.exponent",
            ],
        ),
        (
            "basePrice.quantity.significand",
            ["basePrice.currencyCode", "basePrice.quantity.exponent"],
        ),
        (
            "basePrice.quantity.exponent",
            ["basePrice.currencyCode", "basePrice.quantity.significand"],
        ),
    ] {
        assert_eq!(written_together(&d, name), others, "{name}");
    }
    assert!(written_together(&d, "published").is_empty());
    for read_only in [
        "assetId",
        "purchasable",
        "seller.user",
        "seller.group",
        "restrictions",
    ] {
        assert!(written_together(&d, read_only).is_empty(), "{read_only}");
    }
}

// ------------------------------------------------------------------ reading

#[test]
fn observe_reads_every_property_of_a_published_plugin() {
    let d = product();
    let (out, warnings) = read_product(&d, plugin_product());
    // `groupSeller` is null: the product is a user's, so the group is not set.
    assert_eq!(
        warnings.iter().map(|w| w.to_string()).collect::<Vec<_>>(),
        Vec::<String>::new()
    );
    assert_eq!(out.len(), 9);
    for (name, expected) in [
        ("published", Observed::Known(json!(true))),
        ("basePrice.currencyCode", Observed::Known(json!("USD"))),
        (
            "basePrice.quantity.significand",
            Observed::Known(json!(4_990_000_000u64)),
        ),
        ("basePrice.quantity.exponent", Observed::Known(json!(-9))),
        ("assetId", Observed::Known(json!("7001"))),
        ("purchasable", Observed::Known(json!(true))),
        ("seller.user", Observed::Known(json!("users/1"))),
        ("seller.group", Observed::Absent),
        ("restrictions", Observed::Known(json!([]))),
    ] {
        assert_eq!(value_of(&out, name), expected, "{name}");
    }
}

#[test]
fn the_price_is_read_as_integers_and_never_as_a_float() {
    let d = product();
    for (significand, exponent) in [
        (4_990_000_000i64, -9i64),
        (0, 0),
        (0, -9),
        // Past the largest integer a float holds exactly.
        (9_007_199_254_740_993, -9),
        (i64::MAX, 0),
    ] {
        let mut body = plugin_product();
        body["basePrice"]["quantity"] = json!({"significand": significand, "exponent": exponent});
        let (out, warnings) = read_product(&d, body);
        assert!(warnings.is_empty(), "{warnings:?}");
        let Observed::Known(read) = value_of(&out, "basePrice.quantity.significand") else {
            panic!("the significand is known");
        };
        assert_eq!(read.as_i64(), Some(significand));
        assert!(read.is_i64() || read.is_u64());
        let Observed::Known(read) = value_of(&out, "basePrice.quantity.exponent") else {
            panic!("the exponent is known");
        };
        assert_eq!(read.as_i64(), Some(exponent));
    }
    // A price with a fraction is not an integer: the property is unknown and says so.
    let mut body = plugin_product();
    body["basePrice"]["quantity"]["significand"] = json!(4.99);
    let (out, warnings) = read_product(&d, body);
    assert_eq!(
        value_of(&out, "basePrice.quantity.significand"),
        Observed::Unknown
    );
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(
        warnings.iter().next().unwrap().pointer,
        "/basePrice/quantity/significand"
    );
}

#[test]
fn the_asset_is_whichever_typed_field_is_set() {
    let d = product();
    for field in [
        "modelAssetId",
        "pluginAssetId",
        "audioAssetId",
        "decalAssetId",
        "meshPartAssetId",
        "videoAssetId",
        "fontFamilyAssetId",
    ] {
        let mut body = plugin_product();
        body["pluginAssetId"] = Value::Null;
        body[field] = json!("555");
        let (out, warnings) = read_product(&d, body);
        assert!(warnings.is_empty(), "{field}: {warnings:?}");
        assert_eq!(
            value_of(&out, "assetId"),
            Observed::Known(json!("555")),
            "{field}"
        );
    }
    // Every typed field null: the product sells nothing Roblox names, and that is "not set".
    let mut body = plugin_product();
    body["pluginAssetId"] = Value::Null;
    let (out, warnings) = read_product(&d, body);
    assert_eq!(value_of(&out, "assetId"), Observed::Absent);
    assert!(warnings.is_empty(), "{warnings:?}");
    // Fields Roblox leaves out are not null: with every one missing the asset is unknown, and the
    // warning names the first. With one present, the others missing is no matter.
    let mut body = plugin_product();
    for field in [
        "modelAssetId",
        "pluginAssetId",
        "audioAssetId",
        "decalAssetId",
        "meshPartAssetId",
        "videoAssetId",
        "fontFamilyAssetId",
    ] {
        body.as_object_mut().unwrap().remove(field);
    }
    let (out, warnings) = read_product(&d, body.clone());
    assert_eq!(value_of(&out, "assetId"), Observed::Unknown);
    assert!(
        warnings.iter().any(|w| w.pointer == "/modelAssetId"),
        "{warnings:?}"
    );
    body["audioAssetId"] = json!("42");
    let (out, _) = read_product(&d, body);
    assert_eq!(value_of(&out, "assetId"), Observed::Known(json!("42")));
}

#[test]
fn the_restrictions_are_listed_as_roblox_spells_them_and_the_seller_may_be_a_group() {
    let d = product();
    let mut body = plugin_product();
    body["published"] = json!(true);
    body["purchasable"] = json!(false);
    body["restrictions"] = json!(["SELLER_TEMPORARILY_RESTRICTED", "SOLD_ITEM_RESTRICTED"]);
    body["userSeller"] = Value::Null;
    body["groupSeller"] = json!("groups/9");
    let (out, warnings) = read_product(&d, body);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(value_of(&out, "purchasable"), Observed::Known(json!(false)));
    assert_eq!(
        value_of(&out, "restrictions"),
        Observed::Known(json!([
            "SELLER_TEMPORARILY_RESTRICTED",
            "SOLD_ITEM_RESTRICTED"
        ]))
    );
    assert_eq!(value_of(&out, "seller.user"), Observed::Absent);
    assert_eq!(
        value_of(&out, "seller.group"),
        Observed::Known(json!("groups/9"))
    );
    // The spec's restrictions are the five the document lists.
    let spec = Spec::embedded().unwrap();
    let schema = product_schema(&spec, READ, false);
    assert_eq!(
        schema["properties"]["restrictions"]["items"]["enum"],
        json!([
            "RESTRICTION_UNSPECIFIED",
            "SOLD_ITEM_RESTRICTED",
            "SELLER_TEMPORARILY_RESTRICTED",
            "SELLER_PERMANENTLY_RESTRICTED",
            "SELLER_NO_LONGER_ACTIVE"
        ])
    );
}

#[test]
fn a_missing_or_mistyped_field_only_makes_that_property_unknown() {
    let d = product();
    for (field, property) in [
        ("published", "published"),
        ("purchasable", "purchasable"),
        ("userSeller", "seller.user"),
        ("groupSeller", "seller.group"),
    ] {
        for how in ["missing", "object"] {
            let mut body = plugin_product();
            if how == "missing" {
                body.as_object_mut().unwrap().remove(field);
            } else {
                body[field] = json!({"unexpected": true});
            }
            let (out, warnings) = read_product(&d, body);
            assert_eq!(value_of(&out, property), Observed::Unknown, "{field} {how}");
            assert_eq!(warnings.len(), 1, "{field} {how}: {warnings:?}");
            assert_eq!(
                warnings.iter().next().unwrap().pointer,
                format!("/{field}"),
                "{field} {how}"
            );
            for (name, observed) in &out {
                if name != property {
                    assert!(
                        matches!(observed, Observed::Known(_) | Observed::Absent),
                        "{name}: {field} {how}"
                    );
                }
            }
        }
    }
    // `restrictions` is a whole value, so whatever shape Roblox gives it is what is read.
    let mut body = plugin_product();
    body["restrictions"] = json!("not a list");
    let (out, warnings) = read_product(&d, body);
    assert_eq!(
        value_of(&out, "restrictions"),
        Observed::Known(json!("not a list"))
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    // A price without its currency leaves the other two parts readable.
    let mut body = plugin_product();
    body["basePrice"]
        .as_object_mut()
        .unwrap()
        .remove("currencyCode");
    let (out, _) = read_product(&d, body);
    assert_eq!(value_of(&out, "basePrice.currencyCode"), Observed::Unknown);
    assert_eq!(
        value_of(&out, "basePrice.quantity.exponent"),
        Observed::Known(json!(-9))
    );
    // A body that is not a product at all reads nothing.
    for body in [json!({}), json!([]), json!("gone")] {
        let (out, warnings) = read_product(&d, body);
        assert!(
            out.iter()
                .all(|(name, observed)| !matches!(observed, Observed::Known(_))
                    || name == "restrictions"),
            "{out:?}"
        );
        assert!(!warnings.is_empty());
    }
}

// ------------------------------------------------------------------ writing

#[test]
fn publishing_sends_the_flag_and_names_it_in_the_mask() {
    let d = product();
    let spec = Spec::embedded().unwrap();
    for published in [true, false] {
        let (calls, left) =
            plan_update(&d, &desired(&[("published", json!(published))]), &context()).unwrap();
        assert!(left.is_empty());
        assert_eq!(calls.len(), 1);
        let call = &calls[0];
        assert_eq!(call.target, "main");
        assert_eq!(call.op, UPDATE);
        assert_eq!(
            call.params,
            json!({"creator_store_product_id": "123456", "updateMask": "published"})
                .as_object()
                .unwrap()
                .clone()
        );
        assert_eq!(json_body(call), &json!({"published": published}));
        assert_eq!(call.properties, ["published"]);
        assert!(!call.costs_robux && !call.spends_money);
        assert!(call.masked);
        assert!(call.wait.is_none() && call.then.is_none());
        assert!(call.id_pointer.is_none() && call.identity_pointer.is_none());
        assert!(missing_required(call, &spec).is_empty());
    }
}

#[test]
fn a_base_price_is_sent_as_one_nested_field_with_integers_and_one_mask_name() {
    let d = product();
    let spec = Spec::embedded().unwrap();
    for (currency, significand, exponent) in [
        ("USD", json!(4_990_000_000u64), json!(-9)),
        // The document's own example of a free product, with the exponent it uses.
        ("USD", json!(0), json!(0)),
        ("USD", json!(0), json!(-9)),
        ("USD", json!(249_990_000_000u64), json!(-9)),
    ] {
        let values = desired(&[
            ("basePrice.quantity.exponent", exponent.clone()),
            ("basePrice.currencyCode", json!(currency)),
            ("basePrice.quantity.significand", significand.clone()),
        ]);
        let (calls, left) = plan_update(&d, &values, &context()).unwrap();
        assert!(left.is_empty());
        assert_eq!(calls.len(), 1);
        let call = &calls[0];
        assert_eq!(
            call.params,
            json!({"creator_store_product_id": "123456", "updateMask": "basePrice"})
                .as_object()
                .unwrap()
                .clone()
        );
        let body = json_body(call);
        assert_eq!(
            body,
            &json!({"basePrice": {
                "currencyCode": currency,
                "quantity": {"significand": significand, "exponent": exponent}
            }})
        );
        assert!(body["basePrice"]["quantity"]["significand"].is_u64());
        assert!(body["basePrice"]["quantity"]["exponent"].is_i64());
        // In the order the definition lists them, whatever order they were given in.
        assert_eq!(
            call.properties,
            [
                "basePrice.currencyCode",
                "basePrice.quantity.significand",
                "basePrice.quantity.exponent"
            ]
        );
        assert!(call.masked);
        assert!(missing_required(call, &spec).is_empty());
    }
}

#[test]
fn each_writable_property_alone_builds_the_call_for_its_own_field() {
    // The builder sends what it is given. That the other two parts of the price must go with one
    // of them is the engine's rule, and the engine's test shows the change skipped without them.
    let d = product();
    let spec = Spec::embedded().unwrap();
    for (name, value, mask, body) in [
        (
            "published",
            json!(true),
            "published",
            json!({"published": true}),
        ),
        (
            "basePrice.currencyCode",
            json!("USD"),
            "basePrice",
            json!({"basePrice": {"currencyCode": "USD"}}),
        ),
        (
            "basePrice.quantity.significand",
            json!(4_990_000_000u64),
            "basePrice",
            json!({"basePrice": {"quantity": {"significand": 4_990_000_000u64}}}),
        ),
        (
            "basePrice.quantity.exponent",
            json!(-9),
            "basePrice",
            json!({"basePrice": {"quantity": {"exponent": -9}}}),
        ),
    ] {
        let (calls, left) = plan_update(&d, &desired(&[(name, value)]), &context()).unwrap();
        assert!(left.is_empty(), "{name}");
        assert_eq!(calls.len(), 1, "{name}");
        let call = &calls[0];
        assert_eq!(call.target, "main", "{name}");
        assert_eq!(call.op, UPDATE, "{name}");
        assert_eq!(
            call.params,
            json!({"creator_store_product_id": "123456", "updateMask": mask})
                .as_object()
                .unwrap()
                .clone(),
            "{name}"
        );
        assert_eq!(json_body(call), &body, "{name}");
        assert_eq!(call.properties, [name], "{name}");
        assert!(missing_required(call, &spec).is_empty(), "{name}");
    }
}

#[test]
fn the_flag_and_the_price_go_in_one_call_with_both_names_in_the_mask() {
    let d = product();
    let values = desired(&[
        ("published", json!(true)),
        ("basePrice.currencyCode", json!("USD")),
        ("basePrice.quantity.significand", json!(9_990_000_000u64)),
        ("basePrice.quantity.exponent", json!(-9)),
    ]);
    let (calls, left) = plan_update(&d, &values, &context()).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].params["updateMask"], "published,basePrice");
    assert_eq!(
        json_body(&calls[0]),
        &json!({
            "published": true,
            "basePrice": {
                "currencyCode": "USD",
                "quantity": {"significand": 9_990_000_000u64, "exponent": -9}
            }
        })
    );
    assert_eq!(calls[0].properties.len(), 4);
}

#[test]
fn the_asset_the_seller_and_what_restricts_a_product_cannot_be_written() {
    let d = product();
    for (name, value) in [
        ("assetId", json!("7001")),
        ("purchasable", json!(true)),
        ("seller.user", json!("users/2")),
        ("seller.group", json!("groups/2")),
        ("restrictions", json!([])),
    ] {
        let (calls, left) =
            plan_update(&d, &desired(&[(name, value.clone())]), &context()).unwrap();
        assert!(calls.is_empty(), "{name}");
        assert_eq!(left, [name], "{name}");
        // A property can be named in a project that cannot write it only as an error: the
        // parser and the project say so before anything is read.
        assert!(d.property(name).unwrap().read_only, "{name}");
    }
}
