//! Forgiveness tests for two more realistic response shapes: a Cloud v2 experience and the
//! legacy experience configuration. See `forgiveness.rs` for the badge shape.

use rollout_lenient::{Lookup, Reader, Variant, Warnings};
use serde_json::{Value, json};
use std::fmt::Debug;

type Rows = Vec<(&'static str, String)>;

fn row<T: Debug>(key: &'static str, lookup: &Lookup<T>) -> (&'static str, String) {
    (key, format!("{lookup:?}"))
}

// ---------------------------------------------------------------------------------------------
// Shape A: Cloud v2 experience
// ---------------------------------------------------------------------------------------------

// Field names observed in live Roblox responses on 2026-12-01. The values are invented.
fn universe() -> Value {
    json!({
        "path": "universes/1234567890",
        "createTime": "2024-03-01T12:00:00.000Z",
        "updateTime": "2026-11-20T08:30:00.000Z",
        "displayName": "Sandbox Experience",
        "description": "A place for testing.",
        "user": "users/987654321",
        "visibility": "PRIVATE",
        "voiceChatEnabled": false,
        "ageRating": "AGE_RATING_UNSPECIFIED",
        "desktopEnabled": true,
        "mobileEnabled": true,
        "tabletEnabled": true,
        "consoleEnabled": false,
        "vrEnabled": false,
        "rootPlace": "universes/1234567890/places/555000111222333"
    })
}

const VISIBILITY: [Variant<'static>; 2] = [
    Variant {
        name: "PUBLIC",
        number: None,
    },
    Variant {
        name: "PRIVATE",
        number: None,
    },
];

const VISIBILITY_NUMBERED: [Variant<'static>; 2] = [
    Variant {
        name: "PUBLIC",
        number: Some(1),
    },
    Variant {
        name: "PRIVATE",
        number: Some(2),
    },
];

const AGE_RATING: [Variant<'static>; 2] = [
    Variant {
        name: "AGE_RATING_UNSPECIFIED",
        number: None,
    },
    Variant {
        name: "AGE_RATING_ALL",
        number: None,
    },
];

#[derive(Debug)]
struct ReadA {
    path: Lookup<String>,
    create_time: Lookup<String>,
    update_time: Lookup<String>,
    display_name: Lookup<String>,
    description: Lookup<String>,
    user: Lookup<String>,
    visibility: Lookup<String>,
    voice: Lookup<bool>,
    age: Lookup<String>,
    desktop: Lookup<bool>,
    mobile: Lookup<bool>,
    tablet: Lookup<bool>,
    console: Lookup<bool>,
    vr: Lookup<bool>,
    root_place: Lookup<String>,
    price: Lookup<u64>,
    social_uri: Lookup<String>,
    social_title: Lookup<String>,
}

impl ReadA {
    fn rows(&self) -> Rows {
        vec![
            row("path", &self.path),
            row("createTime", &self.create_time),
            row("updateTime", &self.update_time),
            row("displayName", &self.display_name),
            row("description", &self.description),
            row("user", &self.user),
            row("visibility", &self.visibility),
            row("voiceChatEnabled", &self.voice),
            row("ageRating", &self.age),
            row("desktopEnabled", &self.desktop),
            row("mobileEnabled", &self.mobile),
            row("tabletEnabled", &self.tablet),
            row("consoleEnabled", &self.console),
            row("vrEnabled", &self.vr),
            row("rootPlace", &self.root_place),
            row("privateServerPriceRobux", &self.price),
            row("discordSocialLink", &self.social_uri),
            row("discordSocialLink", &self.social_title),
        ]
    }
}

fn read_a(root: &Value, fallbacks: &[&str]) -> (ReadA, Warnings) {
    let mut ws = Warnings::new();
    let read = {
        let mut r = Reader::new(root, "GET apis/cloud/v2/universes/{universeId}", &mut ws)
            .with_fallback_roots(fallbacks);
        ReadA {
            path: r.string("/path"),
            create_time: r.string("/createTime"),
            update_time: r.string("/updateTime"),
            display_name: r.first_known(&["/displayName", "/name"], |r, p| r.string(p)),
            description: r.string("/description"),
            user: r.string("/user"),
            visibility: r.enumeration("/visibility", &VISIBILITY),
            voice: r.boolean("/voiceChatEnabled"),
            age: r.enumeration("/ageRating", &AGE_RATING),
            desktop: r.boolean("/desktopEnabled"),
            mobile: r.boolean("/mobileEnabled"),
            tablet: r.boolean("/tabletEnabled"),
            console: r.boolean("/consoleEnabled"),
            vr: r.boolean("/vrEnabled"),
            root_place: r.string("/rootPlace"),
            price: r.unsigned("/privateServerPriceRobux"),
            social_uri: r.string("/discordSocialLink/uri"),
            social_title: r.string("/discordSocialLink/title"),
        }
    };
    (read, ws)
}

/// Assert every field matches the clean universe, except the named ones.
fn assert_a_intact(r: &ReadA, skip: &[&str]) {
    let s = |n: &str| skip.contains(&n);
    let k = |t: &str| Lookup::Known(t.to_string());
    if !s("path") {
        assert_eq!(r.path, k("universes/1234567890"));
    }
    if !s("createTime") {
        assert_eq!(r.create_time, k("2024-03-01T12:00:00.000Z"));
    }
    if !s("updateTime") {
        assert_eq!(r.update_time, k("2026-11-20T08:30:00.000Z"));
    }
    if !s("displayName") {
        assert_eq!(r.display_name, k("Sandbox Experience"));
    }
    if !s("description") {
        assert_eq!(r.description, k("A place for testing."));
    }
    if !s("user") {
        assert_eq!(r.user, k("users/987654321"));
    }
    if !s("visibility") {
        assert_eq!(r.visibility, k("PRIVATE"));
    }
    if !s("voiceChatEnabled") {
        assert_eq!(r.voice, Lookup::Known(false));
    }
    if !s("ageRating") {
        assert_eq!(r.age, k("AGE_RATING_UNSPECIFIED"));
    }
    if !s("desktopEnabled") {
        assert_eq!(r.desktop, Lookup::Known(true));
    }
    if !s("mobileEnabled") {
        assert_eq!(r.mobile, Lookup::Known(true));
    }
    if !s("tabletEnabled") {
        assert_eq!(r.tablet, Lookup::Known(true));
    }
    if !s("consoleEnabled") {
        assert_eq!(r.console, Lookup::Known(false));
    }
    if !s("vrEnabled") {
        assert_eq!(r.vr, Lookup::Known(false));
    }
    if !s("rootPlace") {
        assert_eq!(
            r.root_place,
            k("universes/1234567890/places/555000111222333")
        );
    }
}

#[test]
fn universe_clean_read() {
    let (r, ws) = read_a(&universe(), &[]);
    assert_a_intact(&r, &[]);
    assert!(ws.is_empty());
}

#[test]
fn universe_unset_fields_are_absent_then_required() {
    let (r, ws) = read_a(&universe(), &[]);
    assert!(r.price.is_absent());
    assert!(r.social_uri.is_absent());
    assert!(r.social_title.is_absent());
    assert!(ws.is_empty());

    let v = universe();
    let mut ws = Warnings::new();
    let mut rd = Reader::new(&v, "ctx", &mut ws);
    let l = rd.unsigned("/privateServerPriceRobux");
    let required = rd.require("/privateServerPriceRobux", "unsigned integer", l);
    assert!(required.is_unknown());
    assert_eq!(ws.len(), 1);
    let w = ws.iter().next();
    assert_eq!(w.map(|w| w.found.as_str()), Some("missing"));
    assert_eq!(
        w.map(|w| w.pointer.as_str()),
        Some("/privateServerPriceRobux")
    );
}

#[test]
fn universe_social_link_present() {
    let mut v = universe();
    v["discordSocialLink"] = json!({"title": "Join us", "uri": "https://discord.gg/example"});
    let (r, ws) = read_a(&v, &[]);
    assert_eq!(
        r.social_uri,
        Lookup::Known("https://discord.gg/example".into())
    );
    assert_eq!(r.social_title, Lookup::Known("Join us".into()));
    assert_a_intact(&r, &[]);
    assert!(ws.is_empty());
}

#[test]
fn universe_social_link_as_bare_string() {
    let mut v = universe();
    v["discordSocialLink"] = json!("https://discord.gg/example");
    let (r, ws) = read_a(&v, &[]);
    assert!(r.social_uri.is_unknown());
    assert!(r.social_title.is_unknown());
    assert_a_intact(&r, &[]);
    assert!(ws.iter().all(|w| w.pointer == "/discordSocialLink"));

    // Reading only the uri records exactly one warning, at the offending parent.
    let mut ws = Warnings::new();
    let mut rd = Reader::new(&v, "ctx", &mut ws);
    assert!(rd.string("/discordSocialLink/uri").is_unknown());
    assert_eq!(ws.len(), 1);
    let w = ws.iter().next();
    assert_eq!(w.map(|w| w.pointer.as_str()), Some("/discordSocialLink"));
    assert_eq!(w.map(|w| w.expected.as_str()), Some("object or array"));
}

#[test]
fn universe_booleans_as_strings() {
    let mut v = universe();
    v["desktopEnabled"] = json!("true");
    v["vrEnabled"] = json!("FALSE");
    let (r, ws) = read_a(&v, &[]);
    assert_eq!(r.desktop, Lookup::Known(true));
    assert_eq!(r.vr, Lookup::Known(false));
    assert_a_intact(&r, &[]);
    assert!(ws.is_empty());
}

#[test]
fn universe_visibility_in_lower_case_or_as_number() {
    let mut v = universe();
    v["visibility"] = json!("private");
    let (r, ws) = read_a(&v, &[]);
    assert_eq!(r.visibility, Lookup::Known("PRIVATE".into()));
    assert_a_intact(&r, &[]);
    assert!(ws.is_empty());

    v["visibility"] = json!("public");
    let (r, _) = read_a(&v, &[]);
    assert_eq!(r.visibility, Lookup::Known("PUBLIC".into()));

    // Variants that have numbers: the name comes back as declared.
    for (value, want) in [
        (json!(1), "PUBLIC"),
        (json!(2), "PRIVATE"),
        (json!("2"), "PRIVATE"),
        (json!("private"), "PRIVATE"),
    ] {
        let mut v = universe();
        v["visibility"] = value;
        let mut ws = Warnings::new();
        let mut rd = Reader::new(&v, "ctx", &mut ws);
        assert_eq!(
            rd.enumeration("/visibility", &VISIBILITY_NUMBERED),
            Lookup::Known(want.into())
        );
        assert!(ws.is_empty());
    }
}

#[test]
fn universe_visibility_matches_no_variant() {
    let mut v = universe();
    v["visibility"] = json!("FRIENDS_ONLY");
    let (r, ws) = read_a(&v, &[]);
    assert!(r.visibility.is_unknown());
    assert_a_intact(&r, &["visibility"]);
    assert_eq!(ws.len(), 1);
    let w = ws.iter().next();
    assert_eq!(w.map(|w| w.pointer.as_str()), Some("/visibility"));
    assert_eq!(
        w.map(|w| w.expected.as_str()),
        Some("one of PUBLIC, PRIVATE")
    );
    assert_eq!(w.map(|w| w.found.as_str()), Some("string \"FRIENDS_ONLY\""));
}

#[test]
fn universe_price_in_other_shapes() {
    for (value, want) in [
        (json!("250"), Some(250)),
        (json!(250.0), Some(250)),
        (json!(-5), None),
    ] {
        let mut v = universe();
        v["privateServerPriceRobux"] = value;
        let (r, ws) = read_a(&v, &[]);
        assert_a_intact(&r, &[]);
        match want {
            Some(n) => {
                assert_eq!(r.price, Lookup::Known(n));
                assert!(ws.is_empty());
            }
            None => {
                assert!(r.price.is_unknown());
                assert_eq!(ws.len(), 1);
                let w = ws.iter().next();
                assert_eq!(
                    w.map(|w| w.pointer.as_str()),
                    Some("/privateServerPriceRobux")
                );
                assert_eq!(w.map(|w| w.expected.as_str()), Some("unsigned integer"));
            }
        }
    }
}

#[test]
fn universe_wrapped_in_envelope() {
    let v = json!({"universe": universe()});
    let (r, ws) = read_a(&v, &["/universe"]);
    assert_a_intact(&r, &[]);
    assert_eq!(ws.len(), 1);
    let w = ws.iter().next();
    assert_eq!(w.map(|w| w.pointer.as_str()), Some("/universe"));
    // Without the fallback nothing is found.
    let (r, _) = read_a(&v, &[]);
    assert!(r.path.is_absent() && r.display_name.is_absent());
}

#[test]
fn universe_field_renamed() {
    let mut v = universe();
    if let Some(name) = v.as_object_mut().and_then(|o| o.remove("displayName")) {
        v["name"] = name;
    }
    let (r, ws) = read_a(&v, &[]);
    assert_a_intact(&r, &[]);
    assert!(ws.is_empty());
    let mut ws = Warnings::new();
    let mut rd = Reader::new(&v, "ctx", &mut ws);
    assert!(rd.string("/displayName").is_absent());
    assert!(ws.is_empty());
}

// ---------------------------------------------------------------------------------------------
// Shape B: legacy experience configuration
// ---------------------------------------------------------------------------------------------

// Field names observed in live Roblox responses on 2026-12-01. The values are invented.
fn config() -> Value {
    json!({
        "id": 1234567890,
        "name": "Sandbox Experience",
        "universeAvatarType": 1,
        "universeAnimationType": 2,
        "universeCollisionType": 1,
        "genre": 0,
        "playableDevices": [1, 2, 3],
        "isFriendsOnly": false,
        "isForSale": false,
        "price": null,
        "allowPrivateServers": true,
        "privateServerPrice": 0,
        "isStudioAccessToApisAllowed": true,
        "isArchived": false,
        "privacyType": "Private",
        "audiences": []
    })
}

// The numbers in these tables are placeholders for the tests, not Roblox's real mapping.
const AVATAR: [Variant<'static>; 3] = [
    Variant {
        name: "MorphToR6",
        number: Some(1),
    },
    Variant {
        name: "PlayerChoice",
        number: Some(2),
    },
    Variant {
        name: "MorphToR15",
        number: Some(3),
    },
];

const GENRE: [Variant<'static>; 3] = [
    Variant {
        name: "All",
        number: Some(0),
    },
    Variant {
        name: "Adventure",
        number: Some(1),
    },
    Variant {
        name: "Fighting",
        number: Some(2),
    },
];

const DEVICE: [Variant<'static>; 4] = [
    Variant {
        name: "Computer",
        number: Some(1),
    },
    Variant {
        name: "Phone",
        number: Some(2),
    },
    Variant {
        name: "Tablet",
        number: Some(3),
    },
    Variant {
        name: "Console",
        number: Some(4),
    },
];

#[derive(Debug)]
struct ReadB {
    id: Lookup<String>,
    name: Lookup<String>,
    avatar: Lookup<String>,
    animation: Lookup<i64>,
    collision: Lookup<i64>,
    genre: Lookup<String>,
    devices_len: Lookup<usize>,
    devices: [Lookup<String>; 4],
    friends_only: Lookup<bool>,
    for_sale: Lookup<bool>,
    price: Lookup<u64>,
    allow_private: Lookup<bool>,
    private_price: Lookup<u64>,
    studio: Lookup<bool>,
    archived: Lookup<bool>,
    privacy: Lookup<String>,
    audiences_len: Lookup<usize>,
}

impl ReadB {
    fn rows(&self) -> Rows {
        let mut rows = vec![
            row("id", &self.id),
            row("name", &self.name),
            row("universeAvatarType", &self.avatar),
            row("universeAnimationType", &self.animation),
            row("universeCollisionType", &self.collision),
            row("genre", &self.genre),
            row("playableDevices", &self.devices_len),
        ];
        for d in &self.devices {
            rows.push(row("playableDevices", d));
        }
        rows.extend([
            row("isFriendsOnly", &self.friends_only),
            row("isForSale", &self.for_sale),
            row("price", &self.price),
            row("allowPrivateServers", &self.allow_private),
            row("privateServerPrice", &self.private_price),
            row("isStudioAccessToApisAllowed", &self.studio),
            row("isArchived", &self.archived),
            row("privacyType", &self.privacy),
            row("audiences", &self.audiences_len),
        ]);
        rows
    }
}

fn read_b(root: &Value) -> (ReadB, Warnings) {
    let mut ws = Warnings::new();
    let read = {
        let mut r = Reader::new(
            root,
            "GET develop/v1/universes/{universeId}/configuration",
            &mut ws,
        );
        ReadB {
            id: r.id("/id"),
            name: r.string("/name"),
            avatar: r.enumeration("/universeAvatarType", &AVATAR),
            animation: r.integer("/universeAnimationType"),
            collision: r.integer("/universeCollisionType"),
            genre: r.enumeration("/genre", &GENRE),
            devices_len: r.array("/playableDevices").map(|a| a.len()),
            devices: [
                r.enumeration("/playableDevices/0", &DEVICE),
                r.enumeration("/playableDevices/1", &DEVICE),
                r.enumeration("/playableDevices/2", &DEVICE),
                r.enumeration("/playableDevices/3", &DEVICE),
            ],
            friends_only: r.boolean("/isFriendsOnly"),
            for_sale: r.boolean("/isForSale"),
            price: r.unsigned("/price"),
            allow_private: r.boolean("/allowPrivateServers"),
            private_price: r.unsigned("/privateServerPrice"),
            studio: r.boolean("/isStudioAccessToApisAllowed"),
            archived: r.boolean("/isArchived"),
            privacy: r.string("/privacyType"),
            audiences_len: r.array("/audiences").map(|a| a.len()),
        }
    };
    (read, ws)
}

fn name(n: &str) -> Lookup<String> {
    Lookup::Known(n.to_string())
}

/// Assert every field matches the clean configuration, except the named ones.
fn assert_b_intact(r: &ReadB, skip: &[&str]) {
    let s = |n: &str| skip.contains(&n);
    if !s("id") {
        assert_eq!(r.id, name("1234567890"));
    }
    if !s("name") {
        assert_eq!(r.name, name("Sandbox Experience"));
    }
    if !s("universeAvatarType") {
        assert_eq!(r.avatar, name("MorphToR6"));
    }
    if !s("universeAnimationType") {
        assert_eq!(r.animation, Lookup::Known(2));
    }
    if !s("universeCollisionType") {
        assert_eq!(r.collision, Lookup::Known(1));
    }
    if !s("genre") {
        assert_eq!(r.genre, name("All"));
    }
    if !s("playableDevices") {
        assert_eq!(r.devices_len, Lookup::Known(3));
        assert_eq!(r.devices[0], name("Computer"));
        assert_eq!(r.devices[1], name("Phone"));
        assert_eq!(r.devices[2], name("Tablet"));
        assert!(r.devices[3].is_absent());
    }
    if !s("isFriendsOnly") {
        assert_eq!(r.friends_only, Lookup::Known(false));
    }
    if !s("isForSale") {
        assert_eq!(r.for_sale, Lookup::Known(false));
    }
    if !s("price") {
        assert!(r.price.is_absent());
    }
    if !s("allowPrivateServers") {
        assert_eq!(r.allow_private, Lookup::Known(true));
    }
    if !s("privateServerPrice") {
        assert_eq!(r.private_price, Lookup::Known(0));
    }
    if !s("isStudioAccessToApisAllowed") {
        assert_eq!(r.studio, Lookup::Known(true));
    }
    if !s("isArchived") {
        assert_eq!(r.archived, Lookup::Known(false));
    }
    if !s("privacyType") {
        assert_eq!(r.privacy, name("Private"));
    }
    if !s("audiences") {
        assert_eq!(r.audiences_len, Lookup::Known(0));
    }
}

#[test]
fn config_clean_read() {
    let (r, ws) = read_b(&config());
    assert_b_intact(&r, &[]);
    assert!(ws.is_empty());
}

#[test]
fn config_null_is_absent_and_zero_is_known() {
    let (r, ws) = read_b(&config());
    assert!(r.price.is_absent());
    assert_eq!(r.private_price, Lookup::Known(0));
    assert_ne!(r.private_price, Lookup::Absent);
    assert!(ws.is_empty());
}

#[test]
fn config_device_list_by_element() {
    let v = config();
    let mut ws = Warnings::new();
    let mut r = Reader::new(&v, "ctx", &mut ws);
    let devices = r.array("/playableDevices").known();
    assert_eq!(devices.map(|a| a.len()), Some(3));
    let want = ["Computer", "Phone", "Tablet"];
    for (i, w) in want.iter().enumerate() {
        assert_eq!(
            r.enumeration(&format!("/playableDevices/{i}"), &DEVICE),
            name(w)
        );
    }
    assert!(r.enumeration("/playableDevices/3", &DEVICE).is_absent());
    assert!(r.enumeration("/playableDevices/100", &DEVICE).is_absent());
    assert!(ws.is_empty());
}

#[test]
fn config_names_instead_of_numbers() {
    let mut v = config();
    v["genre"] = json!("Adventure");
    v["universeAvatarType"] = json!("PlayerChoice");
    v["playableDevices"] = json!(["Computer", "Phone"]);
    let (r, ws) = read_b(&v);
    assert_eq!(r.genre, name("Adventure"));
    assert_eq!(r.avatar, name("PlayerChoice"));
    assert_eq!(r.devices_len, Lookup::Known(2));
    assert_eq!(r.devices[0], name("Computer"));
    assert_eq!(r.devices[1], name("Phone"));
    assert!(r.devices[2].is_absent());
    assert_b_intact(&r, &["genre", "universeAvatarType", "playableDevices"]);
    assert!(ws.is_empty());
}

#[test]
fn config_numbers_as_numeric_strings() {
    let mut v = config();
    v["genre"] = json!("1");
    v["id"] = json!("1234567890");
    let (r, ws) = read_b(&v);
    assert_eq!(r.genre, name("Adventure"));
    assert_eq!(r.id, name("1234567890"));
    assert_b_intact(&r, &["genre"]);
    assert!(ws.is_empty());
}

#[test]
fn config_enumeration_number_without_variant() {
    let mut v = config();
    v["genre"] = json!(99);
    let (r, ws) = read_b(&v);
    assert!(r.genre.is_unknown());
    assert_b_intact(&r, &["genre"]);
    assert_eq!(ws.len(), 1);
    let w = ws.iter().next();
    assert_eq!(w.map(|w| w.pointer.as_str()), Some("/genre"));
    assert_eq!(
        w.map(|w| w.expected.as_str()),
        Some("one of All, Adventure, Fighting")
    );
    assert_eq!(w.map(|w| w.found.as_str()), Some("number 99"));
}

#[test]
fn config_list_replaced_by_single_value() {
    let mut v = config();
    v["playableDevices"] = json!(1);
    let (r, ws) = read_b(&v);
    assert!(r.devices_len.is_unknown());
    assert!(r.devices.iter().all(Lookup::is_unknown));
    assert_b_intact(&r, &["playableDevices"]);
    // One warning for the array read, one for each of the four element reads.
    assert_eq!(ws.len(), 5);
    let first = ws.iter().next();
    assert_eq!(first.map(|w| w.pointer.as_str()), Some("/playableDevices"));
    assert_eq!(first.map(|w| w.expected.as_str()), Some("array"));

    let mut ws = Warnings::new();
    let mut rd = Reader::new(&v, "ctx", &mut ws);
    assert!(rd.enumeration("/playableDevices/0", &DEVICE).is_unknown());
    assert_eq!(ws.len(), 1);
    let w = ws.iter().next();
    assert_eq!(w.map(|w| w.pointer.as_str()), Some("/playableDevices"));
    assert_eq!(w.map(|w| w.expected.as_str()), Some("object or array"));
}

#[test]
fn config_id_as_fraction_or_empty_string() {
    for bad in [json!(12.5), json!("")] {
        let mut v = config();
        v["id"] = bad;
        let (r, ws) = read_b(&v);
        assert!(r.id.is_unknown());
        assert_b_intact(&r, &["id"]);
        assert_eq!(ws.len(), 1);
    }
}

#[test]
fn config_unknown_extra_fields() {
    let mut v = config();
    v["zzNewField"] = json!("x");
    v["zzNewObject"] = json!({"nested": [1, 2, {"deep": null}], "genre": 99, "id": "bad"});
    let (r, ws) = read_b(&v);
    assert_b_intact(&r, &[]);
    assert!(ws.is_empty());
}

#[test]
fn config_booleans_as_zero_and_one() {
    let mut v = config();
    v["isFriendsOnly"] = json!(0);
    v["isArchived"] = json!(1);
    let (r, ws) = read_b(&v);
    assert_eq!(r.friends_only, Lookup::Known(false));
    assert_eq!(r.archived, Lookup::Known(true));
    assert_b_intact(&r, &["isFriendsOnly", "isArchived"]);
    assert!(ws.is_empty());

    v["isArchived"] = json!(2);
    let (r, ws) = read_b(&v);
    assert!(r.archived.is_unknown());
    assert_b_intact(&r, &["isFriendsOnly", "isArchived"]);
    assert_eq!(ws.len(), 1);
}

// ---------------------------------------------------------------------------------------------
// Replace every top-level value with awkward values
// ---------------------------------------------------------------------------------------------

fn replacements() -> Vec<Value> {
    vec![
        Value::Null,
        json!(true),
        json!(-1),
        json!("1e400"),
        json!(""),
        json!([]),
        json!({}),
        json!("x".repeat(10_000)),
    ]
}

fn check_replacements(clean: &Value, read: impl Fn(&Value) -> Rows) {
    let baseline = read(clean);
    let keys: Vec<String> = clean
        .as_object()
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default();
    assert!(!keys.is_empty());
    for key in &keys {
        for replacement in replacements() {
            let mut doc = clean.clone();
            doc[key.as_str()] = replacement.clone();
            let rows = read(&doc);
            assert_eq!(rows.len(), baseline.len());
            for (got, want) in rows.iter().zip(&baseline) {
                if got.0 != key.as_str() {
                    assert_eq!(
                        got, want,
                        "replacing {key} with {replacement:.40} changed {}",
                        got.0
                    );
                }
            }
        }
    }
}

#[test]
fn replacing_any_top_level_value_only_affects_that_field() {
    check_replacements(&universe(), |v| read_a(v, &[]).0.rows());
    check_replacements(&config(), |v| read_b(v).0.rows());
}
