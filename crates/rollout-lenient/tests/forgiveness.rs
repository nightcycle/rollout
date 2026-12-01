use rollout_lenient::{
    BodyProblem, Lookup, Reader, Variant, Warnings, decode_error_body, parse_json_body,
};
use serde_json::{Value, json};

fn badge() -> Value {
    json!({"id": 1394438934, "name": "Meet the Creator!", "description": "You met the creator in game!",
     "enabled": true, "iconImageId": 1394438901, "created": "2018-02-06T04:07:23.82+00:00",
     "statistics": {"pastDayAwardedCount": 0, "awardedCount": 29, "winRatePercentage": 0.0},
     "awardingUniverse": {"id": 197125125, "name": "Example", "rootPlaceId": 508693446}})
}

#[derive(Debug)]
struct Read {
    id: Lookup<String>,
    name: Lookup<String>,
    description: Lookup<String>,
    enabled: Lookup<bool>,
    icon: Lookup<String>,
    awarded: Lookup<u64>,
    universe: Lookup<String>,
}

fn read_all(root: &Value, fallbacks: &[&str]) -> (Read, Warnings) {
    let mut ws = Warnings::new();
    let read = {
        let mut r = Reader::new(root, "GET badges/v1/badges/{badgeId}", &mut ws)
            .with_fallback_roots(fallbacks);
        Read {
            id: r.id("/id"),
            name: r.string("/name"),
            description: r.string("/description"),
            enabled: r.first_known(&["/enabled", "/isEnabled"], |r, p| r.boolean(p)),
            icon: r.id("/iconImageId"),
            awarded: r.unsigned("/statistics/awardedCount"),
            universe: r.id("/awardingUniverse/id"),
        }
    };
    (read, ws)
}

fn assert_intact(r: &Read, skip: &[&str]) {
    let s = |n: &str| skip.contains(&n);
    if !s("id") {
        assert_eq!(r.id, Lookup::Known("1394438934".into()));
    }
    if !s("name") {
        assert_eq!(r.name, Lookup::Known("Meet the Creator!".into()));
    }
    if !s("description") {
        assert_eq!(
            r.description,
            Lookup::Known("You met the creator in game!".into())
        );
    }
    if !s("enabled") {
        assert_eq!(r.enabled, Lookup::Known(true));
    }
    if !s("icon") {
        assert_eq!(r.icon, Lookup::Known("1394438901".into()));
    }
    if !s("awarded") {
        assert_eq!(r.awarded, Lookup::Known(29));
    }
    if !s("universe") {
        assert_eq!(r.universe, Lookup::Known("197125125".into()));
    }
}

#[test]
fn baseline_reads_everything_without_warnings() {
    let (r, ws) = read_all(&badge(), &[]);
    assert_intact(&r, &[]);
    assert!(ws.is_empty());
}

#[test]
fn field_removed() {
    let mut v = badge();
    v.as_object_mut().map(|o| o.remove("enabled"));
    let (r, ws) = read_all(&v, &[]);
    assert!(!r.enabled.is_known());
    assert_intact(&r, &["enabled"]);
    // Removal is "absent", not a warning, until the caller requires it.
    assert!(ws.is_empty());
}

#[test]
fn field_removed_and_required() {
    let mut v = badge();
    v.as_object_mut().map(|o| o.remove("enabled"));
    let mut ws = Warnings::new();
    let mut r = Reader::new(&v, "ctx", &mut ws);
    let l = r.boolean("/enabled");
    assert!(r.require("/enabled", "boolean", l).is_unknown());
    assert_eq!(ws.len(), 1);
}

#[test]
fn field_renamed_recovered_with_first_known() {
    let mut v = badge();
    if let Some(e) = v.as_object_mut().and_then(|o| o.remove("enabled")) {
        v["isEnabled"] = e;
    }
    let (r, ws) = read_all(&v, &[]);
    assert_intact(&r, &[]);
    assert!(ws.is_empty());
    // Without the alternate, the property is not known.
    let mut ws = Warnings::new();
    let mut rd = Reader::new(&v, "ctx", &mut ws);
    assert!(rd.boolean("/enabled").is_absent());
}

#[test]
fn numbers_turned_into_strings() {
    let mut v = badge();
    v["id"] = json!("1394438934");
    v["statistics"]["awardedCount"] = json!("29");
    v["iconImageId"] = json!("1394438901");
    let (r, ws) = read_all(&v, &[]);
    assert_intact(&r, &[]);
    assert!(ws.is_empty());
}

#[test]
fn strings_turned_into_numbers_or_booleans() {
    let mut v = badge();
    v["name"] = json!(12345);
    v["description"] = json!(true);
    let (r, ws) = read_all(&v, &[]);
    assert_eq!(r.name, Lookup::Known("12345".into()));
    assert_eq!(r.description, Lookup::Known("true".into()));
    assert_intact(&r, &["name", "description"]);
    assert!(ws.is_empty());
}

#[test]
fn strings_turned_into_objects_are_unknown() {
    let mut v = badge();
    v["name"] = json!({"x": 1});
    v["description"] = json!(["a"]);
    let (r, ws) = read_all(&v, &[]);
    assert!(r.name.is_unknown() && r.description.is_unknown());
    assert_intact(&r, &["name", "description"]);
    assert_eq!(ws.len(), 2);
}

#[test]
fn wrong_types_affect_only_their_property() {
    let mut v = badge();
    v["enabled"] = json!("maybe");
    v["statistics"] = json!("gone");
    v["awardingUniverse"]["id"] = json!([]);
    let (r, ws) = read_all(&v, &[]);
    assert!(r.enabled.is_unknown());
    assert!(r.awarded.is_unknown());
    assert!(r.universe.is_unknown());
    assert_intact(&r, &["enabled", "awarded", "universe"]);
    assert_eq!(ws.len(), 3);
}

#[test]
fn enum_given_as_number() {
    let variants = [
        Variant {
            name: "Public",
            number: Some(0),
        },
        Variant {
            name: "Private",
            number: Some(1),
        },
    ];
    for (value, want) in [
        (json!("Private"), "Private"),
        (json!(1), "Private"),
        (json!("0"), "Public"),
    ] {
        let v = json!({"visibility": value, "other": 1});
        let mut ws = Warnings::new();
        let mut r = Reader::new(&v, "ctx", &mut ws);
        assert_eq!(
            r.enumeration("/visibility", &variants),
            Lookup::Known(want.into())
        );
        assert_eq!(r.integer("/other"), Lookup::Known(1));
        assert!(ws.is_empty());
    }
    let v = json!({"visibility": 9});
    let mut ws = Warnings::new();
    let mut r = Reader::new(&v, "ctx", &mut ws);
    assert!(r.enumeration("/visibility", &variants).is_unknown());
    assert_eq!(ws.len(), 1);
}

fn add_extras(v: &mut Value) {
    match v {
        Value::Object(o) => {
            for child in o.values_mut() {
                add_extras(child);
            }
            o.insert(
                "zzNewField".into(),
                json!({"nested": [1, 2, {"deep": null}]}),
            );
            o.insert("zzOther".into(), json!("x"));
        }
        Value::Array(a) => a.iter_mut().for_each(add_extras),
        _ => {}
    }
}

#[test]
fn unknown_extra_fields_at_every_level() {
    let mut v = badge();
    add_extras(&mut v);
    let (r, ws) = read_all(&v, &[]);
    assert_intact(&r, &[]);
    assert!(ws.is_empty());
}

#[test]
fn whole_body_wrapped_in_data() {
    let v = json!({"data": badge()});
    let (r, ws) = read_all(&v, &["/data"]);
    assert_intact(&r, &[]);
    assert_eq!(ws.len(), 1);
    let w = ws.iter().next();
    assert_eq!(w.map(|w| w.pointer.as_str()), Some("/data"));
    // Without the fallback, nothing is found.
    let (r, _) = read_all(&v, &[]);
    assert!(r.id.is_absent() && r.name.is_absent());
}

#[test]
fn html_error_page_where_json_expected() {
    let body = b"<!DOCTYPE html><html><head><title>Service Unavailable</title></head></html>";
    let err = parse_json_body(Some("text/html"), body).err();
    assert_eq!(
        err,
        Some(BodyProblem::Html {
            title: Some("Service Unavailable".into())
        })
    );
    assert!(
        err.map(|e| e.to_string().contains("Service Unavailable"))
            .unwrap_or(false)
    );
    assert_eq!(
        decode_error_body(Some("text/html"), body).message,
        "Service Unavailable"
    );
}

fn samples() -> Vec<Value> {
    let mut out = vec![
        Value::Null,
        json!(true),
        json!(false),
        json!(0),
        json!(-1),
        json!(1.5),
        json!(1e308),
        json!(-1e308),
        json!(u64::MAX),
        json!(i64::MIN),
        json!(""),
        json!(" "),
        json!("nan"),
        json!("inf"),
        json!("-0"),
        json!("99999999999999999999999999999999"),
        json!("1e400"),
        json!("\u{0}\u{feff}é😀"),
        json!([]),
        json!({}),
        json!([[], [[]], [null]]),
        json!({"": {"": {}}}),
        json!({"a": [1, "2", null, {"b": [true]}]}),
        json!({"~": 1, "/": 2, "0": 3}),
        json!([1, 2, 3]),
        json!("x".repeat(10_000)),
    ];
    let mut deep = json!(1);
    for _ in 0..100 {
        deep = json!([deep]);
    }
    out.push(deep);
    let mut deep = json!(1);
    for _ in 0..100 {
        deep = json!({"a": deep});
    }
    out.push(deep);
    out
}

#[test]
fn nothing_panics_on_arbitrary_values() {
    let variants = [
        Variant {
            name: "A",
            number: Some(0),
        },
        Variant {
            name: "B",
            number: None,
        },
    ];
    let pointers = [
        "",
        "/",
        "//",
        "/a",
        "/0",
        "/a/0/b",
        "/-",
        "/~",
        "/~0~1",
        "a",
        "/a/a/a/a",
        "/99999999999999999999",
        "/é/😀",
    ];
    for v in samples() {
        for fallbacks in [&[][..], &["/a", "", "/0", "bad"][..]] {
            let mut ws = Warnings::new();
            let mut r = Reader::new(&v, "ctx", &mut ws).with_fallback_roots(fallbacks);
            for p in pointers {
                let _ = r.value(p);
                let _ = r.string(p);
                let _ = r.integer(p);
                let _ = r.unsigned(p);
                let _ = r.number(p);
                let _ = r.boolean(p);
                let _ = r.id(p);
                let _ = r.enumeration(p, &variants);
                let _ = r.enumeration(p, &[]);
                let _ = r.array(p);
                let _ = r.object(p);
                let l = r.string(p);
                let _ = r.require(p, "x", l);
                let _ = r.first_known(&[p, "/a"], |r, q| r.integer(q));
            }
            for w in ws.iter() {
                let _ = w.to_string();
            }
            let _ = ws.grouped();
        }
        let text = v.to_string();
        let _ = decode_error_body(None, text.as_bytes());
        let _ = decode_error_body(Some("text/html"), text.as_bytes());
        let _ = parse_json_body(None, text.as_bytes());
    }
    let raw: [&[u8]; 8] = [
        b"",
        &[0xff],
        &[0xc3],
        b"<",
        b"<title",
        b"<title>",
        b"</title><title>",
        "<title>é".as_bytes(),
    ];
    for b in raw {
        let _ = decode_error_body(None, b);
        let _ = decode_error_body(Some("text/html"), b);
        let _ = parse_json_body(None, b);
        let _ = parse_json_body(Some("text/html"), b);
    }
}
