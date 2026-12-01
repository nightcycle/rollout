use serde_json::json;

use super::*;
use crate::Period;

fn spec(paths: Value) -> Spec {
    Spec::from_value(json!({"servers": [{"url": "https://apis.roblox.com"}], "paths": paths}))
        .unwrap()
}

fn single(operation: Value) -> Spec {
    spec(json!({"/test": {"get": operation}}))
}

fn changes(before: Value, after: Value) -> Vec<Change> {
    diff(&single(before), &single(after))
        .changed
        .into_iter()
        .flat_map(|op| op.changes)
        .collect()
}

fn schema_fields(schema: Value, components: Value) -> Fields {
    let spec = Spec::from_value(json!({
        "servers": [{"url": "https://apis.roblox.com"}],
        "components": components,
        "paths": {"/test": {"get": {"requestBody": {"content": {"application/json": {"schema": schema}}}}}}
    })).unwrap();
    fields(&spec, spec.operations().next().unwrap(), false)
}

fn body(properties: Value) -> Value {
    json!({"content": {"application/json": {"schema": {"type": "object", "properties": properties}}}})
}

fn api_key() -> AuthSet {
    AuthSet {
        api_key: true,
        ..AuthSet::default()
    }
}

#[test]
fn added_removed_unchanged_are_sorted_with_summary_metadata() {
    let old =
        spec(json!({"/z": {"get": {}}, "/a": {"get": {}}, "/same": {"get": {"summary": "Same"}}}));
    let new = spec(json!({
        "/y": {"get": {"summary": "New", "x-roblox-stability": "BETA", "security": [{"roblox-api-key": []}]}},
        "/b": {"get": {}}, "/same": {"get": {"summary": "Same"}}
    }));
    let report = diff(&old, &new);
    assert_eq!(
        report
            .removed
            .iter()
            .map(|s| s.id.as_str())
            .collect::<Vec<_>>(),
        ["GET apis/a", "GET apis/z"]
    );
    assert_eq!(
        report
            .added
            .iter()
            .map(|s| s.id.as_str())
            .collect::<Vec<_>>(),
        ["GET apis/b", "GET apis/y"]
    );
    assert_eq!(
        report.added[1],
        OperationSummary {
            id: "GET apis/y".to_owned(),
            auth: api_key(),
            stability: Some("BETA".to_owned()),
            summary: Some("New".to_owned())
        }
    );
    assert!(report.changed.is_empty());
    assert_eq!(report.text_only, 0);
    assert!(!report.is_empty());
}

#[test]
fn auth_union_includes_all_transports_and_all_schemes() {
    let old = spec(json!({
        "/v1/test": {"get": {"servers": [{"url": "https://badges.roblox.com"}], "security": [{"roblox-legacy-cookie": []}]}},
        "/legacy-badges/v1/test": {"get": {"security": [{"roblox-api-key": []}]}}
    }));
    let mut new = old.clone();
    new.apply_patch(&json!({"paths": {"/legacy-badges/v1/test": {"get": {"security": [{"roblox-oauth2": []}]}}}})).unwrap();
    assert_eq!(
        diff(&old, &new).changed[0].changes,
        [Change::Auth {
            before: AuthSet {
                api_key: true,
                cookie: true,
                oauth2: false
            },
            after: AuthSet {
                api_key: false,
                cookie: true,
                oauth2: true
            },
        }]
    );
    assert_eq!(
        diff(&spec(json!({})), &old).added[0].auth,
        AuthSet {
            api_key: true,
            cookie: true,
            oauth2: false
        }
    );
}

#[test]
fn transports_are_added_removed_and_matched_by_base_url_and_normalized_path() {
    let old = single(json!({}));
    let new = spec(
        json!({"/test": {"get": {}}, "/test#alternate": {"get": {"servers": [{"url": "https://apis.example.com"}]}}}),
    );
    assert_eq!(
        diff(&old, &new).changed[0].changes,
        [Change::TransportAdded {
            base_url: "https://apis.example.com".to_owned(),
            path: "/test".to_owned()
        }]
    );
    assert_eq!(
        diff(&new, &old).changed[0].changes,
        [Change::TransportRemoved {
            base_url: "https://apis.example.com".to_owned(),
            path: "/test".to_owned()
        }]
    );
    let replacement = single(json!({"servers": [{"url": "https://apis.example.com"}]}));
    assert_eq!(diff(&old, &replacement).changed[0].changes.len(), 2);
}

#[test]
fn renamed_path_parameters_are_not_structural_changes() {
    let old = spec(json!({"/items/{id}/{child}": {"get": {"parameters": [
        {"name": "id", "in": "path", "required": true}, {"name": "child", "in": "path", "required": true}
    ]}}}));
    let new = spec(json!({"/items/{itemId}/{childId}": {"get": {"parameters": [
        {"name": "itemId", "in": "path", "required": true}, {"name": "childId", "in": "path", "required": true}
    ]}}}));
    let report = diff(&old, &new);
    assert!(report.is_empty());
    assert_eq!(report.text_only, 1); // The raw parameter objects did change.
    let old = spec(json!({"/items/{old}": {"get": {}}}));
    let new = spec(json!({"/items/{new}": {"get": {}}}));
    assert_eq!(diff(&old, &new), SpecDiff::default());
}

#[test]
fn identities_do_not_match_by_alias_and_changes_sort_by_display_id() {
    let old =
        spec(json!({"/b": {"get": {"operationId": "same", "summary": "old"}}, "/A": {"get": {}}}));
    let new = spec(
        json!({"/b": {"get": {"deprecated": true}}, "/A": {"get": {"deprecated": true}}, "/c": {"get": {"operationId": "same"}}}),
    );
    let report = diff(&old, &new);
    assert_eq!(
        report
            .changed
            .iter()
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        ["GET apis/A", "GET apis/b"]
    );
    assert_eq!(report.added[0].id, "GET apis/c");
}

#[test]
fn stability_deprecation_and_undeprecation() {
    let before = json!({"x-roblox-stability": "BETA"});
    let after = json!({"x-roblox-stability": "STABLE", "x-roblox-deprecated": {
        "deprecatedDate": "2026-09-21T00:00:00.0000000+00:00", "description": "Please use GET v4/avatar"
    }});
    assert_eq!(
        changes(before.clone(), after.clone()),
        [
            Change::Stability {
                before: Some("BETA".to_owned()),
                after: Some("STABLE".to_owned())
            },
            Change::Deprecated {
                date: Some("2026-09-21T00:00:00.0000000+00:00".to_owned()),
                note: Some("Please use GET v4/avatar".to_owned())
            },
        ]
    );
    assert_eq!(
        changes(after, before),
        [
            Change::Stability {
                before: Some("STABLE".to_owned()),
                after: Some("BETA".to_owned())
            },
            Change::Undeprecated
        ]
    );
    for flag in [
        json!({"deprecated": true}),
        json!({"x-roblox-deprecated": false}),
        json!({"x-roblox-deprecated": {"deprecatedDate": 2, "description": []}}),
    ] {
        assert_eq!(
            changes(json!({}), flag),
            [Change::Deprecated {
                date: None,
                note: None
            }]
        );
    }
    assert_eq!(
        changes(json!({}), json!({"x-roblox-stability": "BETA"})),
        [Change::Stability {
            before: None,
            after: Some("BETA".to_owned())
        }]
    );
}

#[test]
fn deprecation_metadata_can_come_from_a_secondary_transport() {
    let old = spec(json!({
        "/test": {"get": {"security": [{"roblox-api-key": []}]}},
        "/test#other": {"get": {"servers": [{"url": "https://apis.example.com"}]}}
    }));
    let mut new = old.clone();
    new.apply_patch(&json!({"paths": {"/test#other": {"get": {"x-roblox-deprecated": {"description": "Use v2"}}}}})).unwrap();
    assert_eq!(
        diff(&old, &new).changed[0].changes,
        [Change::Deprecated {
            date: None,
            note: Some("Use v2".to_owned())
        }]
    );
}

#[test]
fn parameter_add_remove_required_and_location_changes() {
    let before = json!({"parameters": [
        {"name": "limit", "in": "query"}, {"name": "token", "in": "header"},
        {"name": "session", "in": "cookie", "required": true}
    ]});
    let after = json!({"parameters": [
        {"name": "limit", "in": "query", "required": true}, {"name": "token", "in": "query"},
        {"name": "session", "in": "cookie", "required": false}
    ]});
    assert_eq!(
        changes(before, after),
        [
            Change::ParameterRemoved {
                name: "token".to_owned(),
                location: ParamLocation::Header
            },
            Change::ParameterRequiredChanged {
                name: "limit".to_owned(),
                location: ParamLocation::Query,
                required: true
            },
            Change::ParameterRequiredChanged {
                name: "session".to_owned(),
                location: ParamLocation::Cookie,
                required: false
            },
            Change::ParameterAdded {
                name: "token".to_owned(),
                location: ParamLocation::Query,
                required: false
            },
        ]
    );
}

#[test]
fn parameter_union_is_required_if_any_transport_requires_it() {
    let old = spec(json!({
        "/test": {"get": {"parameters": [{"name": "q", "in": "query"}]}},
        "/test#other": {"get": {"servers": [{"url": "https://apis.example.com"}], "parameters": [{"name": "q", "in": "query", "required": true}]}}
    }));
    let mut new = old.clone();
    new.apply_patch(&json!({"paths": {"/test": {"get": {"parameters": []}}}}))
        .unwrap();
    assert!(diff(&old, &new).is_empty());
    new.apply_patch(&json!({"paths": {"/test#other": {"get": {"parameters": []}}}}))
        .unwrap();
    assert_eq!(
        diff(&old, &new).changed[0].changes,
        [Change::ParameterRemoved {
            name: "q".to_owned(),
            location: ParamLocation::Query
        }]
    );
}

#[test]
fn scopes_and_rate_limit_use_the_first_api_key_transport() {
    let old = spec(json!({
        "/test": {"get": {"security": [{"roblox-api-key": []}], "x-roblox-scopes": [{"name": "read"}], "x-roblox-rate-limits": {"perApiKeyOwner": {"period": "MINUTE", "maxInPeriod": 10}}}},
        "/test#other": {"get": {"servers": [{"url": "https://apis.example.com"}], "security": [{"roblox-api-key": []}], "x-roblox-scopes": [{"name": "ignored"}]}}
    }));
    let mut new = old.clone();
    new.apply_patch(&json!({"paths": {"/test": {"get": {
        "x-roblox-scopes": [{"name": "write"}], "x-roblox-rate-limits": {"perApiKeyOwner": {"period": "HOUR", "maxInPeriod": 50}}
    }}}})).unwrap();
    assert_eq!(
        diff(&old, &new).changed[0].changes,
        [
            Change::Scopes {
                before: vec!["read".to_owned()],
                after: vec!["write".to_owned()]
            },
            Change::RateLimit {
                before: Some(RateLimit {
                    max: 10,
                    period: Period::Minute
                }),
                after: Some(RateLimit {
                    max: 50,
                    period: Period::Hour
                })
            }
        ]
    );
    let extensions = json!({"x-roblox-scopes": [{"name": "read"}], "x-roblox-rate-limits": {"perApiKeyOwner": {"maxInPeriod": 5, "period": "SECOND"}}});
    assert!(changes(json!({}), extensions.clone()).is_empty());
    let mut keyed = extensions.clone();
    keyed["security"] = json!([{"roblox-api-key": []}]);
    let gained = changes(extensions.clone(), keyed.clone());
    assert_eq!(
        gained[1],
        Change::Scopes {
            before: vec![],
            after: vec!["read".to_owned()]
        }
    );
    assert_eq!(
        gained[2],
        Change::RateLimit {
            before: None,
            after: Some(RateLimit {
                max: 5,
                period: Period::Second
            })
        }
    );
    let lost = changes(keyed, extensions);
    assert_eq!(
        lost[1],
        Change::Scopes {
            before: vec!["read".to_owned()],
            after: vec![]
        }
    );
    assert_eq!(
        lost[2],
        Change::RateLimit {
            before: Some(RateLimit {
                max: 5,
                period: Period::Second
            }),
            after: None
        }
    );
}

#[test]
fn request_and_response_added_removed_and_retyped() {
    let before_body = body(json!({"gone": {"type": "string"}, "changed": {"type": "integer"}}));
    let after_body = body(json!({"new": {"type": "boolean"}, "changed": {"type": "string"}}));
    let before = json!({"requestBody": before_body, "responses": {"200": before_body}});
    let after = json!({"requestBody": after_body, "responses": {"200": after_body}});
    assert_eq!(
        changes(before, after),
        [
            Change::RequestFieldRemoved {
                field: "/gone".to_owned(),
                kind: "string".to_owned()
            },
            Change::RequestFieldRetyped {
                field: "/changed".to_owned(),
                before: "integer".to_owned(),
                after: "string".to_owned()
            },
            Change::RequestFieldAdded {
                field: "/new".to_owned(),
                kind: "boolean".to_owned()
            },
            Change::ResponseFieldRemoved {
                field: "/gone".to_owned(),
                kind: "string".to_owned()
            },
            Change::ResponseFieldRetyped {
                field: "/changed".to_owned(),
                before: "integer".to_owned(),
                after: "string".to_owned()
            },
            Change::ResponseFieldAdded {
                field: "/new".to_owned(),
                kind: "boolean".to_owned()
            },
        ]
    );
}

#[test]
fn nested_objects_arrays_formats_enums_and_unknown_kinds() {
    let result = schema_fields(
        json!({"properties": {
            "outer": {"properties": {"inner": {"type": "string"}}},
            "list": {"items": {"type": "object", "properties": {"id": {"type": "integer", "format": "int64"}}}},
            "enum": {"type": "integer", "format": "int32", "enum": ["a", "b", 3, true, null, "f", "g", "h", "i"]},
            "eight": {"enum": [0, 1, 2, 3, 4, 5, 6, 7]}, "mystery": {}, "a/b~c": {"type": "boolean"}
        }}),
        json!({}),
    );
    assert_eq!(
        result,
        BTreeMap::from(
            [
                ("/outer", "object"),
                ("/outer/inner", "string"),
                ("/list", "array"),
                ("/list/[]", "object"),
                ("/list/[]/id", "integer(int64)"),
                ("/enum", "enum(a|b|3|true|null|f|g|h|…)"),
                ("/eight", "enum(0|1|2|3|4|5|6|7)"),
                ("/mystery", "unknown"),
                ("/a~1b~0c", "boolean")
            ]
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
        )
    );
}

#[test]
fn reference_chains_cycles_and_shared_references_terminate() {
    let result = schema_fields(
        json!({"properties": {
            "a": {"$ref": "#/components/A"}, "b": {"$ref": "#/components/A"},
            "cycle": {"$ref": "#/components/Cycle"}, "tree": {"$ref": "#/components/Tree"}
        }}),
        json!({
            "A": {"$ref": "#/components/B"}, "B": {"type": "string"},
            "Cycle": {"$ref": "#/components/Cycle2"}, "Cycle2": {"$ref": "#/components/Cycle"},
            "Tree": {"type": "object", "properties": {"id": {"type": "integer"}, "child": {"$ref": "#/components/Tree"}}}
        }),
    );
    assert_eq!(
        result,
        BTreeMap::from(
            [
                ("/a", "string"),
                ("/b", "string"),
                ("/tree", "object"),
                ("/tree/id", "integer"),
                ("/tree/child", "object")
            ]
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
        )
    );
}

#[test]
fn all_composition_branches_are_merged_and_conflicting_kinds_are_stable() {
    for keyword in ["allOf", "oneOf", "anyOf"] {
        let schema = json!({keyword: [
            {"properties": {"a": {"type": "string"}, "common": {"type": "integer"}}},
            {"properties": {"b": {"type": "boolean"}, "common": {"type": "string"}}}, null
        ]});
        let result = schema_fields(schema.clone(), json!({}));
        assert_eq!(result["/a"], "string");
        assert_eq!(result["/b"], "boolean");
        assert_eq!(result["/common"], "integer | string");
        let mut reordered = schema;
        reordered[keyword].as_array_mut().unwrap().reverse();
        assert_eq!(result, schema_fields(reordered, json!({})));
    }
}

#[test]
fn depth_limit_includes_level_eight_but_not_nine() {
    let mut schema = json!({"type": "string"});
    for _ in 0..10 {
        schema = json!({"properties": {"next": schema}});
    }
    let result = schema_fields(schema, json!({}));
    assert_eq!(result.len(), 8);
    assert!(result.contains_key(&"/next".repeat(8)));
    assert!(!result.contains_key(&"/next".repeat(9)));
    let mut branch = json!({"properties": {"hidden": {"type": "string"}}});
    for _ in 0..9 {
        branch = json!({"allOf": [branch]});
    }
    assert!(schema_fields(branch, json!({})).is_empty());
}

#[test]
fn malformed_schemas_are_skipped_without_losing_valid_siblings() {
    for malformed in [
        json!(null),
        json!(false),
        json!(4),
        json!([]),
        json!("schema"),
    ] {
        assert!(schema_fields(malformed, json!({})).is_empty());
    }
    let result = schema_fields(
        json!({"properties": {
        "null": null, "array": [], "wrong": 5,
        "missing": {"$ref": "#/absent"}, "external": {"$ref": "https://example.com/schema"}, "badRef": {"$ref": 42},
        "good": {"type": "boolean"}, "brokenChildren": {"type": "object", "properties": [], "items": 42, "allOf": "bad"}
    }, "oneOf": false, "anyOf": [null, 8]}),
        json!({}),
    );
    assert_eq!(result.len(), 2);
    assert_eq!(result["/good"], "boolean");
    assert_eq!(result["/brokenChildren"], "object");
}

#[test]
fn field_union_includes_all_transports_media_and_success_responses_and_resolves_wrappers() {
    let source = Spec::from_value(json!({
        "servers": [{"url": "https://apis.roblox.com"}],
        "components": {"bodies": {"body": {"content": {
            "application/json": {"schema": {"properties": {"json": {"type": "string"}}}},
            "application/xml": {"schema": {"properties": {"xml": {"type": "string"}}}}, "bad": false
        }}}},
        "paths": {
            "/test": {"get": {
                "requestBody": {"$ref": "#/components/bodies/body"},
                "responses": {
                    "200": {"$ref": "#/components/bodies/body"},
                    "201": body(json!({"created": {"type": "boolean"}})),
                    "299": body(json!({"last": {"type": "boolean"}})),
                    "2XX": body(json!({"range": {"type": "boolean"}})),
                    "199": body(json!({"excluded": {"type": "boolean"}})),
                    "300": body(json!({"excluded": {"type": "boolean"}})),
                    "400": body(json!({"excluded": {"type": "boolean"}})),
                    "default": body(json!({"excluded": {"type": "boolean"}})),
                    "0200": body(json!({"excluded": {"type": "boolean"}})),
                    "+200": body(json!({"excluded": {"type": "boolean"}})),
                    "202": {"content": []}, "203": {"content": {"json": {"schema": null}}}
                }
            }},
            "/test#other": {"get": {
                "servers": [{"url": "https://apis.example.com"}],
                "requestBody": body(json!({"secondary": {"type": "integer"}})),
                "responses": {"204": body(json!({"secondary": {"type": "integer"}}))}
            }}
        }
    }))
    .unwrap();
    let op = source.operations().next().unwrap();
    assert_eq!(
        fields(&source, op, false)
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["/json", "/secondary", "/xml"]
    );
    assert_eq!(
        fields(&source, op, true)
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["/created", "/json", "/last", "/range", "/secondary", "/xml"]
    );
}

#[test]
fn text_only_is_counted_but_not_listed_and_self_diff_is_empty() {
    let old = single(json!({"summary": "Old", "description": "Before"}));
    let new = single(json!({"summary": "New", "description": "After"}));
    let report = diff(&old, &new);
    assert!(report.is_empty());
    assert_eq!(report.text_only, 1);
    assert!(report.changed.is_empty());
    assert_eq!(
        report.to_markdown(),
        "0 added, 0 removed, 0 changed, 1 with text-only edits."
    );
    assert_eq!(diff(&old, &old), SpecDiff::default());
    assert_eq!(diff(&old, &old).to_markdown(), "No differences.");
    let changed = single(json!({"summary": "New", "deprecated": true}));
    assert_eq!(diff(&old, &changed).text_only, 0);
}

#[test]
fn whitespace_object_key_order_and_transport_order_are_not_changes() {
    let old = Spec::from_json_str(r#"{"servers":[{"url":"https://apis.roblox.com"}],"paths":{"/test":{"get":{"summary":"a","description":"b"}}}}"#).unwrap();
    let new = Spec::from_json_str(
        r#"{
        "paths": {"/test": {"get": {"description": "b", "summary": "a"}}},
        "servers": [{"url": "https://apis.roblox.com"}]
    }"#,
    )
    .unwrap();
    assert_eq!(diff(&old, &new), SpecDiff::default());
    let a = json!({"get": {"servers": [{"url": "https://apis.example.com"}]}});
    let b = json!({"get": {}});
    assert_eq!(
        diff(
            &spec(json!({"/test": a, "/test#b": b})),
            &spec(json!({"/test#b": b, "/test": a}))
        ),
        SpecDiff::default()
    );
}

#[test]
fn component_schema_changes_are_found_without_operation_object_changes() {
    let mut old = single(
        json!({"responses": {"200": {"content": {"application/json": {"schema": {"$ref": "#/components/Thing"}}}}}}),
    );
    old.apply_patch(&json!({"components": {"Thing": {"properties": {"id": {"type": "integer"}}}}}))
        .unwrap();
    let mut new = old.clone();
    new.apply_patch(&json!({"components": {"Thing": {"properties": {"id": {"type": "string"}}}}}))
        .unwrap();
    assert_eq!(
        diff(&old, &new).changed[0].changes,
        [Change::ResponseFieldRetyped {
            field: "/id".to_owned(),
            before: "integer".to_owned(),
            after: "string".to_owned()
        }]
    );
}

#[test]
fn text_changes_in_duplicate_transport_entries_are_not_lost() {
    let old = spec(json!({
        "/test": {"get": {"description": "first"}},
        "/test#duplicate": {"get": {"description": "second"}}
    }));
    let reordered = spec(json!({
        "/test#duplicate": {"get": {"description": "second"}},
        "/test": {"get": {"description": "first"}}
    }));
    assert_eq!(diff(&old, &reordered), SpecDiff::default());
    let mut new = old.clone();
    new.apply_patch(&json!({"paths": {"/test": {"get": {"description": "updated"}}}}))
        .unwrap();
    assert_eq!(
        diff(&old, &new),
        SpecDiff {
            text_only: 1,
            ..SpecDiff::default()
        }
    );
}

#[test]
fn likely_rename_fires_for_request_and_response_only_when_unambiguous() {
    for response in [false, true] {
        let operation = |props| {
            if response {
                json!({"responses": {"200": body(props)}})
            } else {
                json!({"requestBody": body(props)})
            }
        };
        let old = single(operation(
            json!({"outer": {"properties": {"enabled": {"type": "boolean"}}}}),
        ));
        let new = single(operation(
            json!({"outer": {"properties": {"isEnabled": {"type": "boolean"}}}}),
        ));
        assert!(
            diff(&old, &new)
                .to_markdown()
                .contains("- Likely rename: `/outer/enabled` → `/outer/isEnabled`")
        );
        for props in [
            json!({"outer": {"properties": {"isEnabled": {"type": "string"}}}}),
            json!({"outer": {"properties": {"isEnabled": {"type": "boolean"}, "second": {"type": "boolean"}}}}),
            json!({"outer": {"properties": {}}, "other": {"properties": {"isEnabled": {"type": "boolean"}}}}),
        ] {
            let new = single(operation(props));
            assert!(!diff(&old, &new).to_markdown().contains("Likely rename"));
            assert!(!diff(&new, &old).to_markdown().contains("Likely rename"));
        }
    }
}

#[test]
fn rename_requires_same_parent_even_with_exactly_one_added_and_removed() {
    let old = single(
        json!({"requestBody": body(json!({"a": {"properties": {"old": {"type": "boolean"}}}, "b": {"properties": {}}}))}),
    );
    let new = single(
        json!({"requestBody": body(json!({"a": {"properties": {}}, "b": {"properties": {"new": {"type": "boolean"}}}}))}),
    );
    assert_eq!(diff(&old, &new).changed[0].changes.len(), 2);
    assert!(!diff(&old, &new).to_markdown().contains("Likely rename"));
}

#[test]
fn markdown_mixed_report_exact_lines() {
    let old = spec(json!({
        "/removed": {"get": {}},
        "/changed": {"get": {"responses": {"200": body(json!({"enabled": {"type": "boolean"}}))}}},
        "/text": {"get": {"summary": "Before"}}
    }));
    let new = spec(json!({
        "/changed": {"get": {"responses": {"200": body(json!({"isEnabled": {"type": "boolean"}}))}}},
        "/added": {"get": {"security": [{"roblox-api-key": []}], "x-roblox-stability": "BETA", "summary": "List widgets"}},
        "/text": {"get": {"summary": "After"}}
    }));
    assert_eq!(
        diff(&old, &new).to_markdown(),
        [
            "1 added, 1 removed, 1 changed, 1 with text-only edits.",
            "",
            "## Removed (1)",
            "- `GET apis/removed`",
            "",
            "## Changed (1)",
            "### `GET apis/changed`",
            "- Response field removed: `/enabled` (boolean)",
            "- Response field added: `/isEnabled` (boolean)",
            "- Likely rename: `/enabled` → `/isEnabled`",
            "",
            "## Added (1)",
            "- `GET apis/added`, API key, BETA: List widgets"
        ]
        .join("\n")
    );
}

#[test]
fn markdown_auth_uses_words_and_added_auth_is_accurate() {
    let public = AuthSet::default();
    let cookie = AuthSet {
        cookie: true,
        ..public
    };
    let keyed = AuthSet {
        api_key: true,
        cookie: true,
        oauth2: true,
    };
    let line = |before, after| {
        let report = SpecDiff {
            changed: vec![OperationChange {
                id: "GET apis/test".to_owned(),
                changes: vec![Change::Auth { before, after }],
            }],
            ..SpecDiff::default()
        };
        report.to_markdown().lines().last().unwrap().to_owned()
    };
    assert_eq!(
        line(cookie, keyed),
        "- Now accepts an API key; Now accepts OAuth 2"
    );
    assert_eq!(
        line(cookie, public),
        "- No longer accepts the cookie; Now public"
    );
    assert_eq!(
        line(public, api_key()),
        "- Now accepts an API key; No longer public"
    );
    let report = diff(
        &spec(json!({})),
        &spec(json!({
            "/a": {"get": {}}, "/b": {"get": {"security": [{"roblox-legacy-cookie": []}]}},
            "/c": {"get": {"security": [{"roblox-oauth2": []}]}}
        })),
    );
    assert!(report.to_markdown().contains("- `GET apis/a`, public"));
    assert!(report.to_markdown().contains("- `GET apis/b`, cookie only"));
    assert!(report.to_markdown().contains("- `GET apis/c`, OAuth 2"));
}

#[test]
fn embedded_self_diff_and_patch_report_exactly_three_operations() {
    let old = Spec::embedded().unwrap();
    assert_eq!(diff(&old, &old), SpecDiff::default());
    // Select two single-transport operations and derive their real path keys,
    // so this fixture remains useful when the pinned snapshot is updated.
    let mut ops = old.operations().filter(|op| op.transports.len() == 1);
    let removed = ops.next().unwrap();
    let changed = ops
        .find(|op| {
            let raw = old.pointer(&op.transports[0].pointer).unwrap();
            raw.get("responses")
                .and_then(Value::as_object)
                .is_some_and(|responses| responses.contains_key("200"))
        })
        .unwrap();
    let path_key = |op: &Operation| {
        op.transports[0]
            .pointer
            .strip_prefix("/paths/")
            .unwrap()
            .rsplit_once('/')
            .unwrap()
            .0
            .replace("~1", "/")
            .replace("~0", "~")
    };
    let changed_path = path_key(changed);
    let removed_path = path_key(removed);
    let mut patch = json!({"paths": {}});
    patch["paths"][&removed_path][removed.method.as_str().to_ascii_lowercase()] = Value::Null;
    patch["paths"]["/spec-diff-test-only"]["get"] =
        json!({"servers": [{"url": "https://apis.roblox.com"}]});
    patch["paths"][&changed_path][changed.method.as_str().to_ascii_lowercase()]["responses"]["200"]
        ["content"]["application/spec-diff-test"]["schema"] =
        json!({"properties": {"specDiffTestField": {"type": "boolean"}}});
    let mut new = old.clone();
    new.apply_patch(&patch).unwrap();
    let report = diff(&old, &new);
    assert_eq!(report.removed, [summary(removed)]);
    assert_eq!(report.added.len(), 1);
    assert_eq!(report.added[0].id, "GET apis/spec-diff-test-only");
    assert_eq!(
        report.changed,
        [OperationChange {
            id: changed.id.clone(),
            changes: vec![Change::ResponseFieldAdded {
                field: "/specDiffTestField".to_owned(),
                kind: "boolean".to_owned()
            }]
        }]
    );
    assert_eq!(report.text_only, 0);
}

#[test]
fn json_round_trip_preserves_every_change_and_payload_and_markdown_has_one_line_each() {
    let cases = vec![
        (
            Change::Auth {
                before: AuthSet::default(),
                after: api_key(),
            },
            json!({"type": "auth", "before": {"apiKey": false, "cookie": false, "oauth2": false}, "after": {"apiKey": true, "cookie": false, "oauth2": false}}),
            "Now accepts an API key; No longer public",
        ),
        (
            Change::TransportAdded {
                base_url: "https://apis.example.com".to_owned(),
                path: "/test".to_owned(),
            },
            json!({"type": "transportAdded", "baseUrl": "https://apis.example.com", "path": "/test"}),
            "Transport added: `https://apis.example.com` `/test`",
        ),
        (
            Change::TransportRemoved {
                base_url: "https://apis.roblox.com".to_owned(),
                path: "/test".to_owned(),
            },
            json!({"type": "transportRemoved", "baseUrl": "https://apis.roblox.com", "path": "/test"}),
            "Transport removed: `https://apis.roblox.com` `/test`",
        ),
        (
            Change::Stability {
                before: None,
                after: Some("BETA".to_owned()),
            },
            json!({"type": "stability", "before": null, "after": "BETA"}),
            "Stability: none → BETA",
        ),
        (
            Change::Deprecated {
                date: Some("2026-09-21".to_owned()),
                note: Some("Use v4".to_owned()),
            },
            json!({"type": "deprecated", "date": "2026-09-21", "note": "Use v4"}),
            "Deprecated (2026-09-21): Use v4",
        ),
        (
            Change::Undeprecated,
            json!({"type": "undeprecated"}),
            "No longer deprecated",
        ),
        (
            Change::ParameterAdded {
                name: "q".to_owned(),
                location: ParamLocation::Query,
                required: true,
            },
            json!({"type": "parameterAdded", "name": "q", "location": "query", "required": true}),
            "Parameter added: `q` (query, required)",
        ),
        (
            Change::ParameterRemoved {
                name: "id".to_owned(),
                location: ParamLocation::Path,
            },
            json!({"type": "parameterRemoved", "name": "id", "location": "path"}),
            "Parameter removed: `id` (path)",
        ),
        (
            Change::ParameterRequiredChanged {
                name: "key".to_owned(),
                location: ParamLocation::Header,
                required: false,
            },
            json!({"type": "parameterRequiredChanged", "name": "key", "location": "header", "required": false}),
            "Parameter now optional: `key` (header)",
        ),
        (
            Change::RequestFieldAdded {
                field: "/a".to_owned(),
                kind: "integer".to_owned(),
            },
            json!({"type": "requestFieldAdded", "field": "/a", "kind": "integer"}),
            "Request field added: `/a` (integer)",
        ),
        (
            Change::RequestFieldRemoved {
                field: "/b".to_owned(),
                kind: "boolean".to_owned(),
            },
            json!({"type": "requestFieldRemoved", "field": "/b", "kind": "boolean"}),
            "Request field removed: `/b` (boolean)",
        ),
        (
            Change::RequestFieldRetyped {
                field: "/c".to_owned(),
                before: "string".to_owned(),
                after: "integer".to_owned(),
            },
            json!({"type": "requestFieldRetyped", "field": "/c", "before": "string", "after": "integer"}),
            "Request field retyped: `/c` (string → integer)",
        ),
        (
            Change::ResponseFieldAdded {
                field: "/d".to_owned(),
                kind: "integer".to_owned(),
            },
            json!({"type": "responseFieldAdded", "field": "/d", "kind": "integer"}),
            "Response field added: `/d` (integer)",
        ),
        (
            Change::ResponseFieldRemoved {
                field: "/e".to_owned(),
                kind: "boolean".to_owned(),
            },
            json!({"type": "responseFieldRemoved", "field": "/e", "kind": "boolean"}),
            "Response field removed: `/e` (boolean)",
        ),
        (
            Change::ResponseFieldRetyped {
                field: "/f".to_owned(),
                before: "string".to_owned(),
                after: "integer".to_owned(),
            },
            json!({"type": "responseFieldRetyped", "field": "/f", "before": "string", "after": "integer"}),
            "Response field retyped: `/f` (string → integer)",
        ),
        (
            Change::Scopes {
                before: vec![],
                after: vec!["objects:read".to_owned()],
            },
            json!({"type": "scopes", "before": [], "after": ["objects:read"]}),
            "Scopes: none → `objects:read`",
        ),
        (
            Change::RateLimit {
                before: None,
                after: Some(RateLimit {
                    max: 120,
                    period: Period::Day,
                }),
            },
            json!({"type": "rateLimit", "before": null, "after": {"max": 120, "period": "day"}}),
            "Rate limit: none → 120/day",
        ),
    ];
    let summary = OperationSummary {
        id: "GET apis/summary".to_owned(),
        auth: api_key(),
        stability: None,
        summary: Some("Summary".to_owned()),
    };
    let report = SpecDiff {
        added: vec![summary.clone()],
        removed: vec![summary],
        text_only: 3,
        changed: vec![OperationChange {
            id: "GET apis/test".to_owned(),
            changes: cases.iter().map(|(change, _, _)| change.clone()).collect(),
        }],
    };
    let encoded = serde_json::to_string(&report.to_json()).unwrap();
    let decoded: Value = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, report.to_json());
    assert_eq!(decoded["textOnly"], 3);
    let expected_summary = json!({"id": "GET apis/summary", "auth": {"apiKey": true, "cookie": false, "oauth2": false}, "stability": null, "summary": "Summary"});
    assert_eq!(decoded["added"], json!([expected_summary]));
    assert_eq!(decoded["removed"], json!([expected_summary]));
    assert_eq!(decoded["changed"][0]["id"], "GET apis/test");
    assert_eq!(
        decoded["changed"][0]["changes"],
        Value::Array(
            cases
                .iter()
                .map(|(_, expected, _)| expected.clone())
                .collect()
        )
    );
    let markdown = report.to_markdown();
    for (_, _, line) in &cases {
        assert!(
            markdown.lines().any(|actual| actual == format!("- {line}")),
            "missing: {line}"
        );
    }
    assert_eq!(
        markdown
            .lines()
            .filter(|line| line.starts_with("- "))
            .count(),
        cases.len() + 2
    );
}

#[test]
fn markdown_keeps_untrusted_text_on_one_line_and_preserves_code_spans() {
    let report = SpecDiff {
        added: vec![OperationSummary {
            id: "GET apis/`odd`".to_owned(),
            auth: AuthSet::default(),
            stability: None,
            summary: Some("Line one\n## Injected <tag>".to_owned()),
        }],
        changed: vec![OperationChange {
            id: "GET apis/test".to_owned(),
            changes: vec![Change::Deprecated {
                date: None,
                note: Some("Use `v2`\n- more".to_owned()),
            }],
        }],
        ..SpecDiff::default()
    };
    let markdown = report.to_markdown();
    assert!(markdown.contains("- `` GET apis/`odd` ``, public: Line one ## Injected \\<tag\\>"));
    assert!(markdown.contains("- Deprecated: Use \\`v2\\` - more"));
    assert_eq!(
        markdown
            .lines()
            .filter(|line| line.starts_with("- "))
            .count(),
        2
    );
}

#[test]
fn response_and_request_fields_flatten_one_transport() {
    let spec = single(json!({
        "requestBody": body(json!({"name": {"type": "string"}})),
        "responses": {
            "200": body(json!({
                "data": {"type": "array", "items": {"type": "object", "properties": {"id": {"type": "integer"}}}},
                "enabled": {"type": "boolean"}
            })),
            "404": body(json!({"error": {"type": "string"}}))
        }
    }));
    let Some(operation) = spec.operations().next() else {
        panic!("no operation");
    };
    let response = response_fields(&spec, &operation.transports[0]);
    assert_eq!(
        response.get("/enabled").map(String::as_str),
        Some("boolean")
    );
    assert_eq!(
        response.get("/data/[]/id").map(String::as_str),
        Some("integer")
    );
    assert!(!response.contains_key("/error"));
    let request = request_fields(&spec, &operation.transports[0]);
    assert_eq!(request.get("/name").map(String::as_str), Some("string"));
    assert_eq!(request.len(), 1);
    let none = single(json!({}));
    let Some(operation) = none.operations().next() else {
        panic!("no operation");
    };
    assert!(response_fields(&none, &operation.transports[0]).is_empty());
}
