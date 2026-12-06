use std::{str::FromStr, time::Instant};

use serde_json::{Value, json};

use crate::{AuthSet, Method, ParamLocation, Period, RateLimit, Spec, SpecError, merge_patch};

fn spec(paths: Value) -> Spec {
    Spec::from_value(json!({
        "servers": [{"url": "https://apis.roblox.com"}],
        "paths": paths
    }))
    .expect("fixture should be a spec")
}

/// The path-item keys that are operations. Any other key is not one.
const METHODS: [&str; 5] = ["get", "post", "put", "patch", "delete"];

/// Every operation object under `paths`, as the document spells it. The embedded test below
/// expects figures counted from this raw JSON, not from the index it tests and not from numbers
/// remembered from one snapshot, so it holds whichever snapshot is pinned.
fn raw_operations(document: &Value) -> Vec<&Value> {
    document["paths"]
        .as_object()
        .expect("the document should have a paths object")
        .values()
        .filter_map(Value::as_object)
        .flat_map(|item| METHODS.iter().filter_map(|method| item.get(*method)))
        .collect()
}

/// Whether any requirement of the operation's `security` list names `scheme`.
fn names_scheme(operation: &Value, scheme: &str) -> bool {
    operation["security"]
        .as_array()
        .is_some_and(|requirements| {
            requirements
                .iter()
                .any(|requirement| requirement.get(scheme).is_some())
        })
}

#[test]
fn embedded_counts_auth_aliases_and_load_time() {
    let start = Instant::now();
    let spec = Spec::embedded().expect("embedded spec should load");
    eprintln!("embedded parse + index: {:?}", start.elapsed());
    assert!(!spec.is_empty());
    assert_eq!(spec.warnings(), &[]);

    // What the document holds, counted from the raw JSON.
    let entries = raw_operations(spec.document());
    let count = |wanted: &dyn Fn(&Value) -> bool| entries.iter().filter(|op| wanted(op)).count();
    let with_key = count(&|op| names_scheme(op, "roblox-api-key"));
    let cookie_only = count(&|op| {
        names_scheme(op, "roblox-legacy-cookie")
            && !names_scheme(op, "roblox-api-key")
            && !names_scheme(op, "roblox-oauth2")
    });
    let public = count(&|op| {
        ["roblox-api-key", "roblox-legacy-cookie", "roblox-oauth2"]
            .iter()
            .all(|scheme| !names_scheme(op, scheme))
    });
    let with_alias = count(&|op| op.get("operationId").is_some());
    // The real document has operations of every kind, so each count below checks something.
    assert!(with_key > 0 && cookie_only > 0 && public > 0 && with_alias > 0);

    // The index agrees with the document: every method-on-path entry is one transport, and
    // merging twins only groups the transports. The document lists some endpoints on two hosts,
    // so there are fewer operations than entries.
    assert_eq!(spec.raw_operation_count(), entries.len());
    let transports: Vec<_> = spec.operations().flat_map(|op| &op.transports).collect();
    assert_eq!(transports.len(), entries.len());
    assert!(spec.len() < entries.len());
    assert_eq!(
        transports.iter().filter(|t| t.auth.api_key).count(),
        with_key
    );
    assert_eq!(
        transports
            .iter()
            .filter(|t| t.auth.cookie && !t.auth.api_key && !t.auth.oauth2)
            .count(),
        cookie_only
    );
    assert_eq!(
        transports.iter().filter(|t| t.auth.is_public()).count(),
        public
    );
    assert_eq!(
        transports
            .iter()
            .filter(|t| spec
                .pointer(&t.pointer)
                .unwrap()
                .get("operationId")
                .is_some())
            .count(),
        with_alias
    );
    let ids: Vec<_> = spec.operations().map(|op| op.id.as_str()).collect();
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
    for operation in spec.operations() {
        assert_eq!(spec.operation(&operation.id), Some(operation));
        for transport in &operation.transports {
            let raw = spec.pointer(&transport.pointer).unwrap();
            assert!(raw.is_object());
            if let Some(alias) = raw.get("operationId").and_then(Value::as_str) {
                assert_eq!(spec.operation(alias), Some(operation));
            }
        }
    }
}

#[test]
fn embedded_cloud_universe_and_datastore_entry() {
    let spec = Spec::embedded().unwrap();
    let universe = spec
        .operation("GET apis/cloud/v2/universes/{universeId}")
        .unwrap();
    assert_eq!(universe.alias.as_deref(), Some("Cloud_GetUniverse"));
    assert_eq!(universe.stability.as_deref(), Some("STABLE"));
    assert_eq!(universe.transports.len(), 1);
    let transport = &universe.transports[0];
    assert_eq!(transport.base_url, "https://apis.roblox.com");
    assert_eq!(
        transport.auth,
        AuthSet {
            api_key: true,
            cookie: false,
            oauth2: true
        }
    );
    assert!(transport.parameters.iter().any(|parameter| {
        parameter.name == "universeId"
            && parameter.location == ParamLocation::Path
            && parameter.required
    }));
    let entry = spec
        .operation(
            "PATCH apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/entries/{entry_id}",
        )
        .unwrap();
    assert!(entry.transports[0].parameters.iter().any(|parameter| {
        parameter.name == "allowMissing"
            && parameter.location == ParamLocation::Query
            && !parameter.required
    }));
    assert!(
        entry.transports[0]
            .scopes
            .contains(&"universe-datastores.objects:update".to_owned())
    );
}

#[test]
fn embedded_badge_twins_cookie_reads_and_public_thumbnails() {
    let spec = Spec::embedded().unwrap();
    let badge = spec
        .operation("POST badges/v1/universes/{universeId}/badges")
        .unwrap();
    assert_eq!(badge.transports.len(), 2);
    assert_eq!(badge.transports[0].base_url, "https://apis.roblox.com");
    assert_eq!(
        badge.transports[0].path,
        "/legacy-badges/v1/universes/{universeId}/badges"
    );
    assert!(badge.transports[0].auth.api_key);
    assert_eq!(badge.transports[1].base_url, "https://badges.roblox.com");
    assert_eq!(
        badge.transports[1].path,
        "/v1/universes/{universeId}/badges"
    );
    let cookie_only = AuthSet {
        cookie: true,
        ..AuthSet::default()
    };
    assert_eq!(badge.transports[1].auth, cookie_only);
    let read = spec.operation("GET badges/v1/badges/{badgeId}").unwrap();
    assert_eq!(read.transports.len(), 1);
    assert_eq!(read.transports[0].auth, cookie_only);
    let thumbnail = spec.operation("GET thumbnails/v1/badges/icons").unwrap();
    assert!(thumbnail.transports[0].auth.is_public());
    let icon = spec
        .operation("POST publish/v1/badges/{badgeId}/icon")
        .unwrap();
    assert_eq!(icon.transports.len(), 2);
    assert_eq!(icon.transports[0].base_url, "https://apis.roblox.com");
    assert_eq!(
        icon.transports[0].path,
        "/legacy-publish/v1/badges/{badgeId}/icon"
    );
    assert!(icon.transports[0].auth.api_key);
    assert_eq!(icon.transports[1].base_url, "https://publish.roblox.com");
    assert_eq!(icon.transports[1].path, "/v1/badges/{badgeId}/icon");
    assert_eq!(icon.transports[1].auth, cookie_only);
    assert_eq!(
        icon.transports[1].pointer,
        "/paths/~1v1~1badges~1{badgeId}~1icon#publish.roblox.com/post"
    );
}

#[test]
fn host_resolution_obeys_operation_path_document_precedence() {
    let spec = spec(json!({
        "/root": {"get": {}},
        "/override": {
            "servers": [{"url": "https://badges.roblox.com/"}],
            "get": {},
            "post": {"servers": [
                {"url": "https://publish.roblox.com///"},
                {"url": "https://ignored.roblox.com"}
            ]}
        },
        "/empty": {"servers": [], "get": {"servers": []}}
    }));
    assert!(spec.warnings().is_empty());
    assert_eq!(spec.len(), 4);
    assert_eq!(spec.operation("GET apis/root").unwrap().service, "apis");
    assert_eq!(
        spec.operation("GET badges/override").unwrap().transports[0].base_url,
        "https://badges.roblox.com"
    );
    assert_eq!(
        spec.operation("POST publish/override").unwrap().transports[0].base_url,
        "https://publish.roblox.com"
    );
    assert!(spec.operation("GET apis/empty").is_some());
}

#[test]
fn fragments_are_stripped_and_json_pointers_escape_slashes_and_tildes() {
    let spec = spec(json!({
        "/v1/~icons/{badgeId}#publish.roblox.com": {
            "post": {"servers": [{"url": "https://publish.roblox.com"}]}
        }
    }));
    let operation = spec.operation("POST publish/v1/~icons/{id}").unwrap();
    assert_eq!(operation.path, "/v1/~icons/{badgeId}");
    assert_eq!(operation.transports[0].path, operation.path);
    assert_eq!(
        operation.transports[0].pointer,
        "/paths/~1v1~1~0icons~1{badgeId}#publish.roblox.com/post"
    );
    assert_eq!(
        spec.pointer(&operation.transports[0].pointer).unwrap(),
        &json!({
            "servers": [{"url": "https://publish.roblox.com"}]
        })
    );
    assert_eq!(spec.pointer(""), Some(spec.document()));
    assert!(spec.pointer("not a pointer").is_none());
    assert!(spec.pointer("/paths/missing").is_none());
}

#[test]
fn legacy_prefix_requires_apis_host_and_the_exact_prefix_pattern() {
    let spec = spec(json!({
        "/legacy-game-internationalization/v1/badges/{badgeId}/icons": {"get": {}},
        "/legacy-service-2/": {"get": {}},
        "/legacy-badges/v1/items": {
            "get": {"servers": [{"url": "https://other.roblox.com"}]}
        },
        "/legacy-/v1/items": {"get": {}},
        "/legacy-Badges/v1/items": {"get": {}},
        "/legacy-badges": {"get": {}},
        "/prefix/legacy-badges/v1/items": {"get": {}}
    }));
    let operation = spec
        .operation("GET gameinternationalization/v1/badges/{id}/icons")
        .unwrap();
    assert_eq!(operation.service, "gameinternationalization");
    assert_eq!(operation.path, "/v1/badges/{badgeId}/icons");
    assert_eq!(
        operation.transports[0].path,
        "/legacy-game-internationalization/v1/badges/{badgeId}/icons"
    );
    assert!(spec.operation("GET service2/").is_some());
    assert!(spec.operation("GET other/legacy-badges/v1/items").is_some());
    for path in [
        "/legacy-/v1/items",
        "/legacy-Badges/v1/items",
        "/legacy-badges",
        "/prefix/legacy-badges/v1/items",
    ] {
        assert_eq!(
            spec.operation(&format!("GET apis{path}")).unwrap().path,
            path
        );
    }
}

#[test]
fn twins_prefer_api_key_then_public_then_cookie_and_keep_document_order() {
    // Parsing text makes intentional document order explicit in this fixture.
    let spec = Spec::from_json_str(
        r#"{
        "servers": [{"url": "https://badges.roblox.com"}],
        "paths": {
            "/V1/items/{cookieFirst}": {"get": {
                "security": [{"roblox-legacy-cookie": []}],
                "tags": ["cookie", "shared"], "operationId": "CookieAlias",
                "summary": "cookie summary", "deprecated": true
            }},
            "/v1/items/{publicFirst}#one": {"get": {"tags": ["public", "shared"]}},
            "/legacy-badges/v1/items/{apiFirst}": {"get": {
                "servers": [{"url": "https://apis.roblox.com"}],
                "security": [{"roblox-api-key": []}],
                "tags": ["api", "shared"], "operationId": "ApiAlias",
                "summary": "API summary", "x-roblox-stability": "STABLE"
            }},
            "/v1/items/{cookieSecond}#two": {"get": {
                "security": [{"roblox-legacy-cookie": []}]
            }},
            "/legacy-badges/V1/items/{apiSecond}": {"get": {
                "servers": [{"url": "https://apis.roblox.com"}],
                "security": [{"roblox-api-key": []}]
            }},
            "/v1/items/{publicSecond}#three": {"get": {}}
        }
    }"#,
    )
    .unwrap();
    assert_eq!(spec.len(), 1);
    assert_eq!(spec.raw_operation_count(), 6);
    let operation = spec.operations().next().unwrap();
    assert_eq!(operation.id, "GET badges/v1/items/{apiFirst}");
    assert_eq!(operation.path, "/v1/items/{apiFirst}");
    let paths: Vec<_> = operation
        .transports
        .iter()
        .map(|t| t.path.as_str())
        .collect();
    assert_eq!(
        paths,
        [
            "/legacy-badges/v1/items/{apiFirst}",
            "/legacy-badges/V1/items/{apiSecond}",
            "/v1/items/{publicFirst}",
            "/v1/items/{publicSecond}",
            "/V1/items/{cookieFirst}",
            "/v1/items/{cookieSecond}"
        ]
    );
    assert_eq!(operation.tags, ["cookie", "shared", "public", "api"]);
    assert_eq!(operation.alias.as_deref(), Some("ApiAlias"));
    assert_eq!(operation.summary.as_deref(), Some("API summary"));
    assert_eq!(operation.stability.as_deref(), Some("STABLE"));
    assert!(operation.deprecated);
    assert_eq!(spec.operation("CookieAlias"), Some(operation));
    assert_eq!(spec.operation("ApiAlias"), Some(operation));
    assert!(spec.warnings().is_empty());
}

#[test]
fn twins_do_not_merge_different_methods_services_or_path_shapes() {
    let spec = spec(json!({
        "/v1/items/{id}": {"get": {}, "post": {}},
        "/v1/items/{id}/icons": {"get": {}},
        "/v1/items/{id}#other": {
            "get": {"servers": [{"url": "https://other.roblox.com"}]}
        }
    }));
    assert_eq!(spec.raw_operation_count(), 4);
    assert_eq!(spec.len(), 4);
}

#[test]
fn twin_metadata_falls_back_to_another_transport() {
    let spec = spec(json!({
        "/legacy-badges/v1/items/{id}": {"get": {"security": [{"roblox-api-key": []}]}},
        "/v1/items/{id}": {"get": {
            "servers": [{"url": "https://badges.roblox.com"}],
            "security": [{"roblox-legacy-cookie": []}],
            "operationId": "LegacyAlias", "summary": "Legacy summary",
            "x-roblox-stability": "EXPERIMENTAL", "x-roblox-deprecated": null
        }}
    }));
    let operation = spec.operations().next().unwrap();
    assert_eq!(operation.alias.as_deref(), Some("LegacyAlias"));
    assert_eq!(operation.summary.as_deref(), Some("Legacy summary"));
    assert_eq!(operation.stability.as_deref(), Some("EXPERIMENTAL"));
    assert!(operation.deprecated);
}

#[test]
fn lookup_ignores_case_parameter_names_and_whitespace_but_aliases_are_exact() {
    let spec = spec(json!({
        "/cloud/v2/universes/{universeId}/places/{placeId}": {
            "get": {"operationId": "Cloud_GetPlace"}
        }
    }));
    let expected = spec.operations().next();
    for id in [
        "GET apis/cloud/v2/universes/{universeId}/places/{placeId}",
        "get  apis/cloud/v2/universes/{id}/places/{other}",
        " \t GeT\n APIS/CLOUD/V2/UNIVERSES/{ID}/PLACES/{} \r\n",
        "Cloud_GetPlace",
    ] {
        assert_eq!(spec.operation(id), expected, "lookup: {id}");
    }
    for id in [
        "",
        "cloud_getplace",
        "Cloud_GetPlace ",
        "POST apis/cloud/v2/universes/{id}/places/{id}",
        "GET apis/cloud/v2/universes/{id}/places/{id}/missing",
    ] {
        assert!(spec.operation(id).is_none(), "lookup: {id}");
    }
}

#[test]
fn parameters_resolve_refs_and_override_by_both_name_and_location() {
    let spec = Spec::from_value(json!({
        "servers": [{"url": "https://apis.roblox.com"}],
        "components": {"parameters": {
            "Id": {"name": "id", "in": "path", "required": true},
            "Alias": {"$ref": "#/components/parameters/Id"},
            "Header": {"name": "limit", "in": "header", "required": true}
        }},
        "paths": {"/v1/items/{id}": {
            "parameters": [
                {"$ref": "#/components/parameters/Alias"},
                {"name": "limit", "in": "query", "required": true},
                {"$ref": "#/components/parameters/Header"},
                {"name": "session", "in": "cookie"}
            ],
            "get": {"parameters": [
                {"name": "limit", "in": "query", "required": false},
                {"name": "extra", "in": "query"}
            ]}
        }}
    }))
    .unwrap();
    assert!(spec.warnings().is_empty());
    let parameters = &spec.operation("GET apis/v1/items/{id}").unwrap().transports[0].parameters;
    assert_eq!(parameters.len(), 5);
    assert_eq!(parameters[0].name, "limit");
    assert_eq!(parameters[0].location, ParamLocation::Query);
    assert!(!parameters[0].required);
    assert_eq!(parameters[1].name, "extra");
    assert_eq!(parameters[2].name, "id");
    assert_eq!(parameters[2].location, ParamLocation::Path);
    assert!(parameters[2].required);
    assert_eq!(parameters[3].location, ParamLocation::Header);
    assert!(parameters[3].required);
    assert_eq!(parameters[4].location, ParamLocation::Cookie);
    assert!(!parameters[4].required);
}

#[test]
fn malformed_operations_and_path_items_warn_without_blocking_good_operations() {
    let spec = spec(json!({
        "/good": {"get": {}},
        "/mixed": {"get": "not an operation", "post": {}},
        "/bad-security": {"get": {"security": "not an array"}},
        "/null": null
    }));
    assert_eq!(spec.raw_operation_count(), 4);
    assert_eq!(spec.len(), 2);
    assert!(spec.operation("GET apis/good").is_some());
    assert!(spec.operation("POST apis/mixed").is_some());
    assert!(spec.operation("GET apis/bad-security").is_none());
    assert_eq!(spec.warnings().len(), 3);
    for pointer in [
        "/paths/~1mixed/get",
        "/paths/~1bad-security/get",
        "/paths/~1null",
    ] {
        assert!(
            spec.warnings()
                .iter()
                .any(|warning| { warning.pointer == pointer && !warning.message.is_empty() })
        );
        assert!(spec.pointer(pointer).is_some());
    }
}

#[test]
fn missing_invalid_servers_paths_parameters_and_security_are_skipped() {
    let spec = spec(json!({
        "/good": {"get": {}},
        "bad-path": {"get": {}},
        "/bad-server": {"get": {"servers": [{"url": "not a URL"}]}},
        "/bad-security": {"get": {"security": [null]}},
        "/bad-scopes": {"get": {"security": [{"roblox-api-key": null}]}},
        "/bad-parameters": {"get": {"parameters": {}}},
        "/bad-name": {"get": {"parameters": [{"in": "path"}]}},
        "/bad-location": {"get": {"parameters": [{"name": "x", "in": "body"}]}},
        "/bad-ref": {"get": {"parameters": [{"$ref": "#/missing"}]}}
    }));
    assert_eq!(spec.len(), 1);
    assert_eq!(spec.warnings().len(), 8);
    let no_host = Spec::from_value(json!({"paths": {"/test": {"get": {}}}})).unwrap();
    assert!(no_host.is_empty());
    assert_eq!(no_host.warnings().len(), 1);
}

#[test]
fn only_supported_lowercase_methods_are_indexed() {
    let spec = spec(json!({"/test": {
        "get": {}, "post": {}, "put": {}, "patch": {}, "delete": {},
        "head": {}, "options": {}, "trace": {}, "GET": {},
        "summary": "a path", "description": "description", "parameters": [],
        "servers": [], "x-custom": {}
    }}));
    assert_eq!(spec.len(), 5);
    assert_eq!(spec.raw_operation_count(), 5);
    assert!(spec.warnings().is_empty());
}

#[test]
fn auth_is_operation_local_and_unknown_schemes_are_ignored() {
    let spec = Spec::from_value(json!({
        "servers": [{"url": "https://apis.roblox.com"}],
        "security": [{"roblox-api-key": []}],
        "paths": {
            "/missing": {"get": {}},
            "/empty": {"get": {"security": []}},
            "/unknown": {"get": {"security": [{"other": "ignored"}]}},
            "/known": {"get": {"security": [
                {"roblox-api-key": []}, {"roblox-legacy-cookie": []},
                {"roblox-oauth2": ["some:scope"]}
            ]}},
            "/oauth": {"get": {"security": [{"roblox-oauth2": []}]}}
        }
    }))
    .unwrap();
    assert!(spec.warnings().is_empty());
    for path in ["missing", "empty", "unknown"] {
        assert!(
            spec.operation(&format!("GET apis/{path}"))
                .unwrap()
                .transports[0]
                .auth
                .is_public()
        );
    }
    assert_eq!(
        spec.operation("GET apis/known").unwrap().transports[0].auth,
        AuthSet {
            api_key: true,
            cookie: true,
            oauth2: true
        }
    );
    assert!(
        !spec.operation("GET apis/oauth").unwrap().transports[0]
            .auth
            .is_public()
    );
}

#[test]
fn extensions_content_types_and_request_body_refs_are_read() {
    let spec = Spec::from_value(json!({
        "servers": [{"url": "https://apis.roblox.com"}],
        "components": {"requestBodies": {"Upload": {"content": {
            "application/json": {}, "multipart/form-data": {}
        }}}},
        "paths": {"/test": {"post": {
            "requestBody": {"$ref": "#/components/requestBodies/Upload"},
            "summary": "Upload", "tags": ["first", "second", "first"],
            "x-roblox-stability": "BETA",
            "x-roblox-scopes": [{"name": "objects:write"}, {}, {"name": 3}],
            "x-roblox-rate-limits": {
                "description": "additional limits",
                "perApiKeyOwner": {"period": "mInUtE", "maxInPeriod": 120}
            }
        }}}
    }))
    .unwrap();
    let operation = spec.operations().next().unwrap();
    assert_eq!(operation.summary.as_deref(), Some("Upload"));
    assert_eq!(operation.tags, ["first", "second"]);
    assert_eq!(operation.stability.as_deref(), Some("BETA"));
    assert!(!operation.deprecated);
    assert_eq!(
        operation.transports[0].request_content_types,
        ["application/json", "multipart/form-data"]
    );
    assert_eq!(operation.transports[0].scopes, ["objects:write"]);
    assert_eq!(
        operation.transports[0].rate_limit,
        Some(RateLimit {
            max: 120,
            period: Period::Minute
        })
    );
    assert!(spec.warnings().is_empty());
}

/// Decided in round 68: a scope the document marks `firstPartyOAuthOnly` is still a scope of the
/// transport, so rollout still asks API keys for it. Whether a key needs it cannot be read from
/// Open Cloud; asking for one too many is harmless, dropping one a key needs is a 403.
#[test]
fn a_first_party_oauth_only_scope_is_still_a_scope_of_the_transport() {
    let spec = spec(json!({"/test": {"get": {
        "security": [{"roblox-api-key": []}],
        "x-roblox-scopes": [
            {"name": "universe.localization:read", "targetResourceSpecifier": "games",
             "firstPartyOAuthOnly": true},
            {"name": "universe:read", "firstPartyOAuthOnly": false},
            {"name": "other:read"}
        ]
    }}}));
    let operation = spec.operations().next().unwrap();
    let transport = &operation.transports[0];
    assert!(transport.auth.api_key && !transport.auth.oauth2);
    assert_eq!(
        transport.scopes,
        ["universe.localization:read", "universe:read", "other:read"]
    );
    assert!(spec.warnings().is_empty());
}

#[test]
fn oddly_typed_optional_metadata_is_absent_without_warnings() {
    let spec = spec(json!({"/test": {"get": {
        "operationId": 1, "summary": [], "tags": "wrong", "deprecated": "true",
        "requestBody": {"content": []}, "x-roblox-stability": 2,
        "x-roblox-scopes": {}, "x-roblox-rate-limits": "wrong"
    }}}));
    let operation = spec.operations().next().unwrap();
    assert_eq!(operation.alias, None);
    assert_eq!(operation.summary, None);
    assert_eq!(operation.stability, None);
    assert!(operation.tags.is_empty());
    assert!(!operation.deprecated);
    assert!(operation.transports[0].scopes.is_empty());
    assert!(operation.transports[0].request_content_types.is_empty());
    assert_eq!(operation.transports[0].rate_limit, None);
    assert!(spec.warnings().is_empty());
}

#[test]
fn rate_limits_require_an_unsigned_integer_and_recognized_period() {
    for limit in [
        json!({}),
        json!({"period": "MINUTE"}),
        json!({"period": "WEEK", "maxInPeriod": 1}),
        json!({"period": "SECOND", "maxInPeriod": -1}),
        json!({"period": "HOUR", "maxInPeriod": 1.5}),
        json!({"period": "DAY", "maxInPeriod": "120"}),
        json!({"period": [], "maxInPeriod": 1}),
    ] {
        let spec = spec(json!({"/test": {"get": {
            "x-roblox-rate-limits": {"perApiKeyOwner": limit}
        }}}));
        assert_eq!(
            spec.operations().next().unwrap().transports[0].rate_limit,
            None
        );
        assert!(spec.warnings().is_empty());
    }
}

#[test]
fn deprecation_combines_standard_flag_and_extension_presence() {
    let spec = spec(json!({
        "/standard": {"get": {"deprecated": true}},
        "/extension": {"get": {"deprecated": false, "x-roblox-deprecated": false}},
        "/normal": {"get": {"deprecated": false}}
    }));
    assert!(spec.operation("GET apis/standard").unwrap().deprecated);
    assert!(spec.operation("GET apis/extension").unwrap().deprecated);
    assert!(!spec.operation("GET apis/normal").unwrap().deprecated);
}

#[test]
fn methods_parse_case_insensitively_and_display_uppercase() {
    for (text, expected) in [
        ("gEt", Method::Get),
        ("POST", Method::Post),
        ("put", Method::Put),
        ("PaTcH", Method::Patch),
        ("delete", Method::Delete),
    ] {
        let method = Method::from_str(text).unwrap();
        assert_eq!(method, expected);
        assert_eq!(method.as_str(), text.to_ascii_uppercase());
        assert_eq!(method.to_string(), method.as_str());
    }
    assert!(Method::from_str("HEAD").is_err());
    assert!(Method::from_str("").is_err());
}

#[test]
fn periods_parse_case_insensitively() {
    for (text, expected) in [
        ("SECOND", Period::Second),
        ("minute", Period::Minute),
        ("hOuR", Period::Hour),
        ("DAY", Period::Day),
    ] {
        assert_eq!(Period::from_str(text).unwrap(), expected);
    }
    assert!(Period::from_str("WEEK").is_err());
    assert!(Period::from_str("").is_err());
}

#[test]
fn resolve_follows_chains_and_leaves_non_refs_unchanged() {
    let spec = Spec::from_value(json!({
        "paths": {}, "components": {
            "A": {"$ref": "#/components/B"},
            "B": {"$ref": "#/components/C"},
            "C": {"type": "string"},
            "escaped~/name": {"type": "integer"}
        }
    }))
    .unwrap();
    assert_eq!(
        spec.resolve(spec.pointer("/components/A").unwrap()),
        &json!({"type": "string"})
    );
    let escaped = json!({"$ref": "#/components/escaped~0~1name"});
    assert_eq!(spec.resolve(&escaped), &json!({"type": "integer"}));
    for value in [
        json!({"$ref": "#/missing"}),
        json!({"$ref": "other.json#/test"}),
        json!({"$ref": "#"}),
        json!({"$ref": 3}),
        json!({"type": "string"}),
        json!(null),
        json!(3),
    ] {
        assert!(std::ptr::eq(spec.resolve(&value), &value));
    }
}

#[test]
fn resolve_cycles_stop_at_the_repeated_ref() {
    let spec = Spec::from_value(json!({
        "paths": {}, "A": {"$ref": "#/B"}, "B": {"$ref": "#/A"},
        "self": {"$ref": "#/self"}, "chain": {"$ref": "#/A"}
    }))
    .unwrap();
    let a = spec.pointer("/A").unwrap();
    assert!(std::ptr::eq(spec.resolve(a), a));
    let self_ref = spec.pointer("/self").unwrap();
    assert!(std::ptr::eq(spec.resolve(self_ref), self_ref));
    let resolved = spec.resolve(spec.pointer("/chain").unwrap());
    assert!(resolved.get("$ref").is_some());
    assert!(std::ptr::eq(resolved, spec.pointer("/B").unwrap()));
}

#[test]
fn apply_patch_rebuilds_additions_auth_changes_deletions_and_aliases() {
    let mut spec = spec(json!({}));
    assert!(spec.is_empty());
    spec.apply_patch(&json!({"paths": {"/test": {"get": {
        "operationId": "Before", "security": [{"roblox-legacy-cookie": []}]
    }}}}))
    .unwrap();
    assert_eq!(spec.len(), 1);
    assert_eq!(spec.raw_operation_count(), 1);
    assert!(spec.operation("Before").unwrap().transports[0].auth.cookie);
    spec.apply_patch(&json!({"paths": {"/test": {"get": {
        "operationId": "After", "security": [{"roblox-api-key": []}]
    }}}}))
    .unwrap();
    assert!(spec.operation("Before").is_none());
    assert_eq!(
        spec.operation("After").unwrap().transports[0].auth,
        AuthSet {
            api_key: true,
            ..AuthSet::default()
        }
    );
    spec.apply_patch(&json!({"paths": {"/test": {"get": null}}}))
        .unwrap();
    assert!(spec.is_empty());
    assert_eq!(spec.raw_operation_count(), 0);
    assert!(spec.operation("After").is_none());
    assert!(spec.pointer("/paths/~1test/get").is_none());
}

#[test]
fn apply_patch_reorders_twins_and_rebuilds_warnings() {
    let mut spec = spec(json!({
        "/v1/items/{old}": {"get": {"servers": [{"url": "https://badges.roblox.com"}]}},
        "/legacy-badges/v1/items/{new}": {"get": {"security": [{"roblox-legacy-cookie": []}]}},
        "/broken": {"get": false}
    }));
    assert_eq!(spec.warnings().len(), 1);
    assert_eq!(spec.operations().next().unwrap().path, "/v1/items/{old}");
    spec.apply_patch(&json!({"paths": {
        "/legacy-badges/v1/items/{new}": {"get": {"security": [{"roblox-api-key": []}]}},
        "/broken": null
    }}))
    .unwrap();
    assert!(spec.warnings().is_empty());
    assert_eq!(spec.raw_operation_count(), 2);
    assert_eq!(spec.len(), 1);
    assert_eq!(spec.operations().next().unwrap().path, "/v1/items/{new}");
    assert!(spec.operation("GET badges/v1/items/{old}").is_some());
}

#[test]
fn invalid_patch_does_not_mutate_document_or_index() {
    let mut spec = spec(json!({"/test": {"get": {}}}));
    let original = spec.clone();
    for patch in [
        json!(null),
        json!([]),
        json!({"paths": null}),
        json!({"paths": []}),
    ] {
        assert!(matches!(
            spec.apply_patch(&patch),
            Err(SpecError::InvalidPatch { .. })
        ));
        assert_eq!(spec, original);
    }
}

#[test]
fn errors_distinguish_invalid_json_root_and_paths() {
    assert!(matches!(
        Spec::from_json_str("{"),
        Err(SpecError::InvalidJson(_))
    ));
    for value in [json!(null), json!(2), json!([]), json!("spec")] {
        assert!(matches!(
            Spec::from_value(value),
            Err(SpecError::DocumentNotObject)
        ));
    }
    for value in [json!({}), json!({"paths": null}), json!({"paths": []})] {
        assert!(matches!(
            Spec::from_value(value),
            Err(SpecError::MissingPaths)
        ));
    }
    let empty = Spec::from_json_str(r#"{"paths": {}}"#).unwrap();
    assert!(empty.is_empty());
    assert!(empty.warnings().is_empty());
}

#[test]
fn merge_patch_rfc7386_section_three_example() {
    // https://www.rfc-editor.org/rfc/rfc7386#section-3
    let mut target = json!({
        "title": "Goodbye!", "author": {"givenName": "John", "familyName": "Doe"},
        "tags": ["example", "sample"], "content": "This will be unchanged"
    });
    merge_patch(
        &mut target,
        &json!({
            "title": "Hello!", "phoneNumber": "+01-123-456-7890",
            "author": {"familyName": null}, "tags": ["example"]
        }),
    );
    assert_eq!(
        target,
        json!({
            "title": "Hello!", "author": {"givenName": "John"}, "tags": ["example"],
            "content": "This will be unchanged", "phoneNumber": "+01-123-456-7890"
        })
    );
}

#[test]
fn merge_patch_all_fifteen_rfc7386_appendix_examples() {
    // https://www.rfc-editor.org/rfc/rfc7386#appendix-A
    let cases = [
        (json!({"a":"b"}), json!({"a":"c"}), json!({"a":"c"})),
        (json!({"a":"b"}), json!({"b":"c"}), json!({"a":"b","b":"c"})),
        (json!({"a":"b"}), json!({"a":null}), json!({})),
        (
            json!({"a":"b","b":"c"}),
            json!({"a":null}),
            json!({"b":"c"}),
        ),
        (json!({"a":["b"]}), json!({"a":"c"}), json!({"a":"c"})),
        (json!({"a":"c"}), json!({"a":["b"]}), json!({"a":["b"]})),
        (
            json!({"a":{"b":"c"}}),
            json!({"a":{"b":"d","c":null}}),
            json!({"a":{"b":"d"}}),
        ),
        (json!({"a":[{"b":"c"}]}), json!({"a":[1]}), json!({"a":[1]})),
        (json!(["a", "b"]), json!(["c", "d"]), json!(["c", "d"])),
        (json!({"a":"b"}), json!(["c"]), json!(["c"])),
        (json!({"a":"foo"}), json!(null), json!(null)),
        (json!({"a":"foo"}), json!("bar"), json!("bar")),
        (json!({"e":null}), json!({"a":1}), json!({"e":null,"a":1})),
        (json!([1, 2]), json!({"a":"b","c":null}), json!({"a":"b"})),
        (
            json!({}),
            json!({"a":{"bb":{"ccc":null}}}),
            json!({"a":{"bb":{}}}),
        ),
    ];
    for (mut target, patch, expected) in cases {
        merge_patch(&mut target, &patch);
        assert_eq!(target, expected, "patch: {patch}");
    }
}

#[test]
fn merge_patch_preserves_order_of_surviving_document_entries() {
    let mut target: Value = serde_json::from_str(r#"{"a":0,"b":1,"c":2,"d":3}"#).unwrap();
    merge_patch(&mut target, &json!({"b": null}));
    assert_eq!(
        target.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["a", "c", "d"]
    );
    merge_patch(&mut target, &json!({"c": 9, "e": 4}));
    assert_eq!(
        target.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["a", "c", "d", "e"]
    );
}

#[test]
fn merge_patch_replaces_scalars_and_builds_nested_objects() {
    let mut target = json!(false);
    merge_patch(
        &mut target,
        &json!({"outer": {"inner": true}, "absent": null}),
    );
    assert_eq!(target, json!({"outer": {"inner": true}}));
    merge_patch(&mut target, &json!(42));
    assert_eq!(target, json!(42));
}
