//! The typed form of a resource definition and its strict parser.

use serde_json::{Map, Value};
use thiserror::Error;

use crate::desired::{canonical_json, normalize_desired, normalize_observed};
use crate::helpers::context_text;
use crate::member::{ID_SEGMENT, ONLY_SEGMENT, id_segments, split_id_segment};
use crate::writes::{
    BodyKind, OrderDef, RemoveDef, TargetDef, Targets, WriteRef, check_bodies, parse_create,
    parse_order, parse_remove, parse_update, parse_write, parse_write_ref, parse_write_when,
};

/// One resource kind, as written in a file under `resources/`.
#[derive(Debug, Clone, PartialEq)]
pub struct Definition {
    pub kind: String,
    pub section: Option<String>,
    pub singleton: bool,
    pub parent: Option<String>,
    pub label: Option<LabelRule>,
    pub list: Option<ListDef>,
    /// Values read once and used to address other calls, in file order. See "Context values" in
    /// `docs/13`.
    pub context: Vec<(String, ReadRef)>,
    /// For the context values written `{ read, strip-prefix }`: the fixed text the value starts with and the
    /// value is taken without (name, prefix), in file order. See "Context values" in `docs/13`.
    pub context_strip: Vec<(String, String)>,
    /// Named sources, in file order. Empty for a kind that is only listed and has every
    /// property read from `item`.
    pub read: Vec<(String, SourceDef)>,
    /// Properties, in file order.
    pub properties: Vec<(String, PropertyDef)>,
    /// The call that creates the resource, if Roblox allows it.
    pub create: Option<TargetDef>,
    /// Update targets, in file order.
    pub update: Vec<(String, TargetDef)>,
    /// What removing the resource does. `RemoveDef::None` when the key is absent or `none`.
    pub remove: RemoveDef,
    /// How the order of the kind's items is written, when that order is a setting.
    pub order: Option<OrderDef>,
    /// The top-level `id` key as written. `label` means an item's Roblox ID is its label. Any
    /// other value is kept so the contract check can say what is wrong with it.
    pub id: Option<String>,
    /// A valid label for the generated reference, only for a kind with `id: label`.
    /// Whole numbers in YAML are stored as text. This does not affect resource behaviour.
    pub example_label: Option<String>,
    /// The kind is a report: Roblox's record of something, shown by the plan and by import and never
    /// written ("A kind that is only observed" in `docs/13`).
    pub observed: Option<ObservedDef>,
    /// The conditions an existing item must meet for any call on it to be made ("A write that waits
    /// for the item's state" in `docs/13`): every update and removal of an item that fails one, or
    /// whose property cannot be read, is held with a note and nothing is sent for it. Empty when the
    /// kind has no guard; when it has several, all of them must be met.
    pub only_when: Vec<WriteGuard>,
    /// A read value that says the item is no longer on Roblox ("An item that is gone" in `docs/13`).
    pub gone_when: Option<GoneWhen>,
    /// A read value that says a finished item is one Roblox keeps and rollout stops managing: taken out of the
    /// project, it is only forgotten, with nothing sent ("An item that is finished" in `docs/13`). A condition as
    /// `only-when`'s are; `unset-passes` is not used.
    pub forget_when: Option<WriteGuard>,
    /// What Roblox refuses a whole write of this kind while it holds, and how the kind is changed in part meanwhile
    /// ("A write that is refused while another item runs" in `docs/13`).
    pub blocked_by: Option<BlockedBy>,
}

/// One thing the draft is compared with the published config by: the draft holds it as `draft` says, the published
/// config as `published` says, and they are equal when the values are (an absent or null one, `{}` and `[]` are the
/// same: nothing).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftCompare {
    /// Pointer in the draft's read.
    pub draft: String,
    /// Pointer in the published read.
    pub published: String,
    /// The draft wraps each member of a map in an object, and the value is at this pointer in it (`/value`).
    pub each: Option<String>,
    /// A property of the kind whose partial call changes this: the draft after the call is the published config with
    /// those changes.
    pub property: Option<String>,
}

/// What a kind's `blocked-by` says: which items of another kind block a whole write of this kind's items, which
/// entries they use, which call is made in part instead, and what to check before it ("A write that is refused while
/// another item runs" in `docs/13`).
#[derive(Debug, Clone, PartialEq)]
pub struct BlockedBy {
    /// The kind whose items block (`experiment`). Its definition is the project's: its list, its reads.
    pub kind: String,
    /// The IDs of this kind's items it applies to (`InExperienceConfig`); no other item is ever blocked.
    pub repositories: Vec<String>,
    /// A row of the other kind's list is a blocker when the value at `at` is one of `is` (the wire form).
    pub running_at: String,
    pub running_is: Vec<String>,
    /// The properties of the other kind that hold the elements which use an entry, and the pointer in an element to the
    /// key of the entry it uses.
    pub uses_from: Vec<String>,
    pub uses_key: String,
    /// The map property of this kind whose keys a blocker uses (`entries`).
    pub property: String,
    /// The update target a blocked item is not written by (`overwrite`), and the one that is called in its place (`patch`).
    pub whole: String,
    pub partial: String,
    /// What the partial call merges into: the source read for it, and the sentence.
    pub draft_source: String,
    pub draft_text: String,
    /// The statuses of the draft's read that mean there is no draft, which is a draft with nothing pending (`404`).
    pub draft_absent_on: Vec<u16>,
    /// The body fields of the partial call that are left out when there is no draft (the draft's hash, which there is
    /// none to quote).
    pub draft_omit_when_absent: Vec<String>,
    /// The source the draft is compared with (the published config), and what is compared.
    pub draft_against: String,
    pub draft_compare: Vec<DraftCompare>,
    /// A property of the other kind and the values a plan's change to it ends the block with (`state`: `completed`): the
    /// other kind's item goes before this kind's updates, and no longer blocks them.
    pub freed_property: String,
    pub freed_is: Vec<Value>,
    /// What keeps a winner (`kept`): the state of an item of the other kind that a completion has rolled out, and where
    /// the variants name the key and the value that was published. `None` for a kind that does not say.
    pub kept: Option<KeptWinner>,
    /// How many seconds a whole call waits before it reads again to confirm a carried value that reads empty
    /// (`confirm-empty-after`, "A carried value that reads empty" in `docs/13`).
    pub confirm_empty_after: u64,
    /// Roblox's own words for the refusal, and what is not known of the rest (a property the partial call does not carry).
    pub text: String,
    pub doubt: String,
}

/// What `blocked-by.kept` says ("A winner a completion rolled out" in `docs/13`): an item of the other kind that Roblox
/// reports in one of these states has rolled out the winning variant's entry, and the project's own value for that key
/// does not undo it without a person saying so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptWinner {
    /// A row of the other kind's list is a finished one when the value at `completed_at` is one of `completed_is` (the
    /// wire form).
    pub completed_at: String,
    pub completed_is: Vec<String>,
    /// Pointer, inside a variant (an element of `uses.from`), to the flag that says it is the baseline: a baseline
    /// publishes nothing.
    pub baseline: String,
    /// Pointer, inside a variant, to the value it publishes at its key (`uses.key`).
    pub value: String,
    /// One sentence saying why rollout keeps it, shown after the hold.
    pub text: String,
}

/// One condition of a kind's `only-when`: a property read from Roblox, the values it may have for a
/// call on an existing item to be made, whether an unset value passes, and the sentence that says
/// why ("A write that waits for the item's state" in `docs/13`).
#[derive(Debug, Clone, PartialEq)]
pub struct WriteGuard {
    /// The property whose live value is read, before the plan and again before the call.
    pub property: String,
    /// The values it may read, in the form the project uses (an enum value's name): the item passes
    /// when it reads any one of them.
    pub is: Vec<Value>,
    /// Whether a value that is not set on Roblox (missing or null) passes. A value that cannot be
    /// read never does.
    pub unset_passes: bool,
    /// One sentence saying why nothing else is written, shown in the hold's note.
    pub text: String,
}

/// What a kind's `gone-when` says: a property read from Roblox, and the value that says the item is
/// no longer on Roblox, as an answer of 404 does ("An item that is gone" in `docs/13`).
#[derive(Debug, Clone, PartialEq)]
pub struct GoneWhen {
    /// The property whose live value is read.
    pub property: String,
    /// The value that says the item is gone, in the form the project uses (an enum value's name).
    pub is: Value,
}

/// What a kind's `observed` key says: how much of the report a person is shown ("A kind that is only
/// observed" in `docs/13`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedDef {
    /// Pointer, within an item, to the time that orders the items, newest first: an RFC 3339 text. An item
    /// with no time that can be read comes after every item that has one, in the order Roblox listed them.
    /// Without it the items are shown in the order Roblox listed them.
    pub sort: Option<String>,
    /// How many items the plan and import show for each value of the list's scope (or for the whole list,
    /// when it has none), the first ones after sorting. The rest are counted.
    pub show: usize,
    /// The most pages of the list one value of its scope (or the whole list, with none) reads: a report is
    /// bounded, and when more remain the count is "at least" what was read ([`DEFAULT_OBSERVED_PAGES`] when
    /// the definition does not say).
    pub pages: usize,
    /// Roblox lists the newest items first, so the first rows a read gets are the newest there are, however many
    /// more there are behind them (`observed.newest-first`). Then a read that stopped short only because a page was
    /// full or the page bound was reached still holds the newest items, and state may keep exactly the ones shown.
    /// It is set only for a list whose order was seen to be newest first.
    pub newest_first: bool,
    /// The kind is read only when the project asks for it: `plan` and `import` read it when the project's top-level
    /// `observe` list names its section (`observed.on-request: true`). Otherwise it is neither read nor shown, and
    /// nothing is said of it. It is for a kind whose list has no scope, which every plan would read.
    pub on_request: bool,
}

/// How many pages of its list an observed kind reads for each value of its scope when its definition does not
/// say (`observed.pages`). Five pages bound a report at five calls for each item of the parent, whatever the
/// size of a page; a kind whose pages are large, or whose items are many, says its own.
pub const DEFAULT_OBSERVED_PAGES: usize = 5;

impl Definition {
    /// The prefix the context value `name` is taken without (`strip-prefix`), when it names one.
    pub fn context_strip_of(&self, name: &str) -> Option<&str> {
        self.context_strip
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, prefix)| prefix.as_str())
    }

    /// Parse a definition strictly. Unknown keys and wrong types are errors.
    pub fn from_yaml_str(text: &str) -> Result<Definition, DefinitionError> {
        let value: Value =
            serde_yaml_ng::from_str(text).map_err(|e| DefinitionError::Yaml(e.to_string()))?;
        parse_definition(&value)
    }

    /// For a list made once for each item of the kind's `parent` that state binds (`list.scope.of-parent`): the
    /// key of the section the parent's items are in, which state's addresses begin with. `None` for any other
    /// kind, when `definitions` has no kind of the parent's name, and when that kind is a singleton.
    pub fn parent_section<'a>(&self, definitions: &'a [Definition]) -> Option<&'a str> {
        if !self.list.as_ref()?.scope.as_ref()?.of_parent {
            return None;
        }
        let parent = self.parent.as_deref()?;
        let found = definitions.iter().find(|d| d.kind == parent)?;
        // A singleton has no items under its address ([`parent_problems`] refuses such a parent).
        if found.singleton {
            return None;
        }
        Some(found.section.as_deref().unwrap_or(found.kind.as_str()))
    }

    /// Whether an item's Roblox ID is the name it has in the project (`id: label`).
    pub fn id_is_label(&self) -> bool {
        self.id.as_deref() == Some("label")
    }

    /// Whether an item's ID is made of pieces that can be taken apart again (`id: pieces`, "An ID made
    /// of pieces" in `docs/13`): escaped and joined by `/`, a piece may be empty, and `$id.<n>` is the
    /// n-th piece.
    pub fn id_is_pieces(&self) -> bool {
        self.id.as_deref() == Some(PIECES_ID)
    }

    /// How many pieces an item's ID has, for a kind with `id: pieces`: those of the list's `id`, or, with no
    /// list, of the ID the create makes. `None` for a kind whose ID is not made of pieces.
    pub fn id_piece_count(&self) -> Option<usize> {
        if !self.id_is_pieces() {
            return None;
        }
        match (&self.list, &self.create) {
            (Some(list), _) => Some(list.id.parts().len()),
            (None, Some(create)) if !create.id_from.is_empty() => Some(create.id_from.len()),
            _ => None,
        }
    }

    pub fn property(&self, name: &str) -> Option<&PropertyDef> {
        self.properties
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, p)| p)
    }

    pub fn source(&self, name: &str) -> Option<&SourceDef> {
        self.read.iter().find(|(n, _)| n == name).map(|(_, s)| s)
    }

    /// True when the source answers the same for every item of the kind: its `params` do not use
    /// `$id`, and the kind is not a singleton. Within one plan, import or check it is called once.
    pub fn source_is_shared(&self, name: &str) -> bool {
        !self.singleton
            && self
                .source(name)
                .is_some_and(|s| !s.params.iter().any(|(_, p)| matches!(p, ParamValue::Id)))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceDef {
    pub op: String,
    pub params: Vec<(String, ParamValue)>,
    pub anonymous: bool,
    pub optional: bool,
    /// Where in the response the version of what it describes is (`version-at`, "A read whose version goes backwards" in
    /// `docs/13`): a whole number that never goes down. A response with none there, or a lower one than the run has
    /// already seen for the same item, is not read.
    pub version_at: Option<String>,
    /// A response that answers with nothing at every one of these pointers is read once more after a wait, and the later
    /// read is the one used (`confirm-empty`, "A read that answers empty" in `docs/13`).
    pub confirm_empty: Option<ConfirmEmpty>,
    /// A second call that has to agree before this read's 404 is believed (`absent-only-if`, "An item that is never gone" in
    /// `docs/13`): the answer 404 says the item is not there only when this call says so too. A kind whose items cannot be
    /// removed (a config) has one, so that a 404 Roblox gives for an item it has is not taken for a gap to fill.
    pub absent_only_if: Option<AbsentOnlyIf>,
}

/// `read.<source>.absent-only-if`: `{ op, params, items }`. When the source answers 404, `op` is called, and `items` points
/// at the list in its response. The 404 is believed when `op` answers 404 or its list is empty or missing; it is not when
/// the list has a member; and when `op` cannot be read, nothing is known. Of the config, the revision list of its repository.
#[derive(Debug, Clone, PartialEq)]
pub struct AbsentOnlyIf {
    pub op: String,
    pub params: Vec<(String, ParamValue)>,
    pub items: String,
}

/// `read.<source>.confirm-empty`: `{ at: [pointers], after: seconds }`. A response is *empty* when the value at every
/// pointer is absent, `null`, an empty map or an empty list. One answer of that kind was seen live on 2026-12-04 (a 200
/// with `entries: {}` and `conditionalRules: null`), so rollout never uses it before it has read again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmEmpty {
    pub at: Vec<String>,
    pub after: u64,
}

impl ConfirmEmpty {
    /// Whether `response` has nothing at any of the pointers: absent, `null`, `{}` or `[]`.
    pub fn is_empty(&self, response: &Value) -> bool {
        self.at
            .iter()
            .all(|pointer| match response.pointer(pointer) {
                None | Some(Value::Null) => true,
                Some(Value::Object(map)) => map.is_empty(),
                Some(Value::Array(list)) => list.is_empty(),
                Some(_) => false,
            })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListDef {
    pub op: String,
    pub params: Vec<(String, ParamValue)>,
    pub anonymous: bool,
    /// Pointer to the array of groups, when the response holds its items inside groups ("A list in
    /// groups" in `docs/13`). With it, `items` is a pointer inside one group.
    pub groups: Option<String>,
    pub items: String,
    /// What an item keeps of the group it sits in, in file order: the name the kept member has in
    /// the item, and where in the group its value is. Only with `groups`.
    pub keep: Vec<(String, String)>,
    /// How an item's ID is made: a pointer to it in the item, the key of the member the item is, or
    /// several of those joined ("A list over a map's members" in `docs/13`).
    pub id: ListId,
    pub page: Option<PageDef>,
    /// The list pages by offset, not by cursor (`page: { offset, size }`; "A list that pages by offset" in
    /// `docs/13`). Never set together with `page`: a definition writes one form of `page`.
    pub offset: Option<OffsetPage>,
    /// The list is one call that asks for `size` rows and reads no more (`page: { size }`; "A list that is one
    /// page" in `docs/13`). Never set together with `page` or `offset`.
    pub one_page: Option<OnePage>,
    /// Pointer within an item to the value it must have, in file order (`where`). Only items that
    /// match every entry belong to the kind. A string `$context.<name>` stands for that context
    /// value (the parser accepts no other string that starts with `$`). See `list_item_matches`.
    pub filters: Vec<(String, Value)>,
    /// Pointer within an item to a value that leaves the item out, in file order (`except`), as
    /// `filters` are written. An item that matches any entry is not an item of the kind.
    pub except: Vec<(String, Value)>,
    /// The list is made once for each value of a property, not once ("A list made for each value" in
    /// `docs/13`).
    pub scope: Option<ScopeDef>,
    /// The kind's `id` is `pieces`: the ID is the pieces escaped and joined, a piece may be empty, and
    /// the ID can be taken apart again. Set when the definition is loaded, from the top-level key.
    pub pieces: bool,
    /// A list that yields no item at all is read once more after a wait where a blocked write's survey needs a winner to be
    /// seen (`list.confirm-empty`, "A read that answers empty" in `docs/13`). `at` is the list's `items`.
    pub confirm_empty: Option<ConfirmEmpty>,
}

/// What `list.scope` says ("A list made for each value" in `docs/13`): the list is made once for each
/// value the project gives a property, and for each value the IDs state holds carry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeDef {
    /// The request parameter that takes the value, in the path or the query of the list's operation.
    pub param: String,
    /// The property of the kind whose values the list is made for. Each item a call lists keeps the
    /// value as a member of the item, named like the property, so that `read: item:/<name>` and a
    /// piece of `id` can use it.
    pub property: String,
    /// The property is a `uuid`: the values are kept in one form (lower case), wherever they come from, so
    /// that a table written two ways is one table. Set when the definition is loaded.
    pub uuid: bool,
    /// The values are the IDs of the items of the kind's `parent` that state binds (`of-parent`), not the
    /// project's values of a property: Roblox has no list of the parent's items, and the kind's own
    /// items are never named by the project. The kind then needs no `id: pieces`.
    pub of_parent: bool,
}

impl ListDef {
    /// The piece of an item's ID that is its scope: the one whose pointer is the member the list keeps
    /// the scope in, taken out of the ID and unescaped. `None` when the list has no scope, its ID is
    /// not made of pieces, or the ID has no piece there.
    pub fn scope_of_id(&self, id: &str) -> Option<String> {
        let index = self.scope_index()?;
        crate::id_pieces::split_pieces(id).into_iter().nth(index)
    }

    /// The position of the scope's value among the pieces of an ID. `None` when the list has no scope or
    /// its ID is not made of pieces.
    pub fn scope_index(&self) -> Option<usize> {
        let scope = self.scope.as_ref()?;
        if !self.pieces {
            return None;
        }
        let member = format!("/{}", scope.property);
        self.id
            .parts()
            .iter()
            .position(|part| matches!(part, IdPart::Pointer(pointer) if *pointer == member))
    }

    /// Whether the items are the members of an object, each with its key (`$key` in `id`, "A list over
    /// a map's members" in `docs/13`), and not the elements of an array.
    pub fn over_members(&self) -> bool {
        self.id.uses_key()
    }
}

/// What `list.id` and `list.keep` say for the key of the member an item is.
pub(crate) const KEY_ID: &str = "$key";

/// What the top-level `id` says when an item's ID is made of pieces that can be taken apart again.
pub(crate) const PIECES_ID: &str = "pieces";

/// One piece of an item's ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdPart {
    /// A pointer to it in the item, which includes what the item keeps of its group.
    Pointer(String),
    /// The key of the member the item is, in a list over a map's members.
    Key,
}

impl IdPart {
    fn text(&self) -> &str {
        match self {
            IdPart::Pointer(pointer) => pointer,
            IdPart::Key => KEY_ID,
        }
    }
}

/// How the ID of an item of a list is made: one piece, or several joined by `/`. A list gives the
/// pieces; the ID is their texts in the order written ("A list over a map's members" in `docs/13`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListId {
    parts: Vec<IdPart>,
}

impl ListId {
    /// An ID that is the pointer's value in the item.
    pub fn pointer(pointer: impl Into<String>) -> Self {
        Self {
            parts: vec![IdPart::Pointer(pointer.into())],
        }
    }

    /// An ID that is the key of the member the item is.
    pub fn key() -> Self {
        Self {
            parts: vec![IdPart::Key],
        }
    }

    /// An ID joined from these pieces, in order. At least one.
    pub fn joined(parts: Vec<IdPart>) -> Option<Self> {
        (!parts.is_empty()).then_some(Self { parts })
    }

    /// The pieces, in order.
    pub fn parts(&self) -> &[IdPart] {
        &self.parts
    }

    /// Whether the ID uses the key of a member: the items are then the members of an object.
    pub fn uses_key(&self) -> bool {
        self.parts.contains(&IdPart::Key)
    }

    /// The pointer, when the ID is one pointer into the item and nothing else.
    pub fn as_pointer(&self) -> Option<&str> {
        match self.parts.as_slice() {
            [IdPart::Pointer(pointer)] => Some(pointer),
            _ => None,
        }
    }
}

impl std::fmt::Display for ListId {
    /// As the definition writes it: the piece, or the pieces in a list.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.parts.as_slice() {
            [only] => write!(f, "{}", only.text()),
            several => write!(
                f,
                "[{}]",
                several
                    .iter()
                    .map(IdPart::text)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

impl ListId {
    /// Whether `text` is the ID as the definition writes it (what `Display` shows), without making the
    /// text to compare it with.
    fn is_written_as(&self, text: &str) -> bool {
        if let [only] = self.parts.as_slice() {
            return only.text() == text;
        }
        let Some(inner) = text
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        else {
            return false;
        };
        let mut pieces = inner.split(", ");
        self.parts
            .iter()
            .all(|part| pieces.next() == Some(part.text()))
            && pieces.next().is_none()
    }
}

impl PartialEq<&str> for ListId {
    fn eq(&self, other: &&str) -> bool {
        self.is_written_as(other)
    }
}

impl PartialEq<str> for ListId {
    fn eq(&self, other: &str) -> bool {
        self.is_written_as(other)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PageDef {
    pub param: String,
    pub next: String,
}

/// A list that pages by offset: each call asks for `size` rows, and a later call skips the rows already read. The
/// response says how many rows there are in all, and that is what tells the list is whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OffsetPage {
    /// The request parameter that carries the number of rows to skip (sent from the second page on).
    pub param: String,
    /// The request parameter that carries the page size; the list's `params` give it a literal value.
    pub size_param: String,
    /// The page size asked for, the literal the list's `params` give `size_param`. At least 1.
    pub size: u64,
    /// Pointer in a page's response to the total number of rows the list has. The list is whole only when the
    /// rows read reach it.
    pub total: String,
}

/// A list that is one page: one call asks for `size` rows, and a page with that many rows or more is not known to
/// be the whole list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnePage {
    /// The request parameter that carries the page size; the list's `params` give it a literal value.
    pub size_param: String,
    /// The page size asked for. At least 1.
    pub size: u64,
}

/// A request parameter: a literal, or an expression the engine fills in.
#[derive(Debug, Clone, PartialEq)]
pub enum ParamValue {
    Literal(Value),
    /// `$id`
    Id,
    /// `$id.<n>`, in a call on an existing item of a kind with `id: pieces`: the n-th piece of the
    /// item's ID, from 0, unescaped ("An ID made of pieces" in `docs/13`).
    IdPiece(usize),
    /// `$experience.id`
    ExperienceId,
    /// `$parent.id`
    ParentId,
    /// `$value`
    Value,
    /// `$context.<name>`
    Context(String),
    /// `$response:/pointer`, in a follow-up call only: a value from the response of the call it
    /// follows.
    Response(String),
    /// `$read.<source>:/pointer`, in a write: a value read from one of the item's own sources
    /// just before the call is made.
    Read(ReadRef),
    /// `$idempotency`, in a create's `fixed`: a UUID the engine makes from the request.
    Idempotency,
    /// `$property.<name>`, in the `params` of `create`, an update target or `remove`: the value of
    /// one of the kind's properties ("A property's value in a parameter" in `docs/13`). For a
    /// create it is the value the project sets; for a call on an existing item it is the value
    /// the item has. The engine gives it in `ParamContext::context` under `property.<name>`.
    Property(String),
}

/// Which of the expressions that are not allowed everywhere a place accepts.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Expressions {
    pub(crate) response: bool,
    pub(crate) read: bool,
    /// `$idempotency`: only in the `fixed` of a write call, where the contract check says that only
    /// a create's is allowed.
    pub(crate) idempotency: bool,
    /// `$property.<name>`: in the `params` of a write call (`create`, an update target and
    /// `remove`), and in the `fixed` of an update target ("A property's value in a parameter" in
    /// `docs/13`).
    pub(crate) property: bool,
    /// `$id.<n>`: in the `params` and `fixed` of a call on an existing item ("An ID made of pieces" in
    /// `docs/13`). The contract check says that a create is not one.
    pub(crate) id_piece: bool,
}

/// What a refusal of `$id.<n>` says of where it is allowed.
pub(crate) const ID_PIECE_PLACES: &str = "`$id.<n>` is only allowed in the `params` and `fixed` of a call on an existing item: an update target and `remove`";

/// What a refusal of `$property.<name>` says of where it is allowed.
pub(crate) const PROPERTY_PLACES: &str = "`$property.<name>` is only allowed in the `params` of `create`, an update target and `remove`, and in the `fixed` of an update target";

/// `main:/name`. `source` is `item` or a name under `read`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadRef {
    pub source: String,
    pub pointer: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PropertyDef {
    pub kind: PropertyKind,
    /// Alternatives, in order; empty when not readable (or, for flags, read through members).
    pub read: Vec<ReadRef>,
    pub default: Option<Value>,
    pub read_only: bool,
    /// What a project that sets this read-only value is told besides that it cannot: one sentence on
    /// where the value is set instead (`read-only: <sentence>`, "Properties" in `docs/13`). It changes
    /// nothing else, and is only ever set when `read_only` is.
    pub read_only_note: Option<String>,
    pub undocumented: bool,
    /// Roblox leaves the field out of the response while it is not set, so a missing field
    /// reads as "not set" and not as unknown.
    pub omitted_when_unset: bool,
    /// The pointer form of `omitted-when-unset`: the field Roblox leaves out while the property is
    /// not set, a prefix of the property's read pointer. The property is not set when the field's
    /// parent is there, as an object, and the field is missing from it or null. Anything else
    /// that reaches nothing is unknown.
    pub omitted_at: Option<String>,
    /// For a `json` property: a pointer applied to every value of the map the property reads (or
    /// every element, if it reads a list). The property's value is what each pointer finds.
    pub each: Option<String>,
    pub verified: Verified,
    /// Where the value is written; empty when the property is not written.
    pub write: Vec<WriteRef>,
    /// For a property whose value selects the call: value to the call it chooses, in file order.
    /// An entry's `pointer` is empty when the call itself is the write (a target with `body:
    /// none`), and is where the value goes in the call's `json` body otherwise, when this value is
    /// the one that chose it ("A property's `write`" in `docs/13`).
    pub write_when: Vec<(Value, WriteRef)>,
    /// For `flags`: member name to where its boolean is written.
    pub flag_writes: Vec<(String, WriteRef)>,
    /// The update target whose call takes the value away when the project sets the property to
    /// `null` and Roblox has one ("Taking a value away with another call" in `docs/13`). The call
    /// has `body: none`: the call itself is the write. The change is made by it and by no call of
    /// `write`.
    pub unset: Option<String>,
    /// Roblox cannot change this property of an existing item, so a change replaces the item.
    pub recreate: bool,
    /// The create call takes this property's value in one of its parameters (`$property.<name>`):
    /// the create carries the project's value in its path, or its query, and not in its body.
    pub in_create_params: bool,
    /// One sentence saying why the write may be refused. Shown, and changes nothing else.
    pub doubt: Option<String>,
    /// One sentence from Roblox's document on what else a change to this property does. Shown,
    /// and changes nothing else.
    pub caution: Option<String>,
    /// Other properties that must travel in the same call whenever this one is written.
    pub sent_with: Vec<String>,
    /// Changing this property commits money (a budget, an automatic reload of credit): the call
    /// that carries it is skipped unless `--allow-spending` is given. See [`Money`].
    pub money: Money,
    /// The value is a list that Roblox can only add to ("A list that can only be added to" in
    /// `docs/13`): the project's list is compared as "the live list contains every element it
    /// lists", and a write sends only the elements the live list lacks.
    pub add_only: bool,
    /// The value is a list of text ("A list of text" in `docs/13`): a whole number the project
    /// writes in it is turned into its decimal text when the project is loaded, anything else that
    /// is not text is refused, and what Roblox returns is read the same way.
    pub text_elements: bool,
    /// The values Roblox gives for a member of this `json` value that the project leaves out
    /// ("Empty values Roblox adds" in `docs/13`): a member the project leaves out and Roblox gives
    /// with one of these is no change.
    pub unset_is: Vec<Value>,
    /// The members of each item of this `json` list that Roblox assigns and the project never writes ("Members
    /// Roblox assigns" in `docs/13`), as paths within an item (`variantMeta/variantId`): when the project leaves one
    /// out of an item, what Roblox has for it, whatever it is, is no change.
    pub assigned: Vec<String>,
    /// A `json` list of names whose elements are kept only while the same read still has what they name ("A name with
    /// nothing behind it" in `docs/13`): an element that names no member of the object at this pointer (of a source the
    /// property reads, so the same response) is left out of what is read, as Roblox's own publish leaves it out.
    pub names_in: Option<ReadRef>,
    /// What each member of this `json` map must have to be sent ("A rule with nothing in it" in `docs/13`): a project
    /// value with a member that lacks it is not sent, and neither is any property it names.
    pub members_need: Option<MembersNeed>,
    /// What the value must be before it is sent ("A rule a value must meet" in `docs/13`), judged
    /// for a value the plan would send (a create, or a value that differs from Roblox's), not for one equal to what Roblox has.
    pub check: Option<ValueRule>,
    /// The value is a map that Roblox merges an update into ("A map that Roblox merges into" in
    /// `docs/13`): it sets the entries the update names and keeps the others. The project's map is
    /// compared as "the live map has every entry it sets, at that value", and a write sends the
    /// entries that differ.
    pub merge: bool,
    /// Where Roblox reports the value this property is queued to take, when a change to it takes
    /// effect later ("A change Roblox applies later" in `docs/13`). Read from a source the property
    /// reads from.
    pub scheduled: Option<ReadRef>,
    /// Where Roblox reports the time that queued change takes effect, read as text.
    pub scheduled_at: Option<ReadRef>,
    /// The map is kept by Roblox as a list of objects, one for each entry ("A map kept as a list" in
    /// `docs/13`): what it reads is turned into a map, and what it writes into a list.
    pub as_list: Option<AsList>,
    /// Values of a property that chooses its call with `write-when` for which no call is made: each is held,
    /// with the sentence that says why (`write-when: { draft: { hold: "..." } }`, "A value that no call writes"
    /// in `docs/13`). Empty for any other property.
    pub write_hold: Vec<(Value, String)>,
    /// `input-for: <property>`: this property is a value for the call that the named property's `write-when`
    /// chooses, never a change of its own ("A value for the call another property chooses" in `docs/13`).
    pub input_for: Option<String>,
    /// `optional: true`, with `input-for`: the call is made without it when the project does not set it.
    pub optional: bool,
    /// `translate`, with `input-for`: the value the project writes names something Roblox's own read shows, and the
    /// call carries what that read pairs it with.
    pub translate: Option<Translate>,
    /// `when-left-out`, with `input-for` and `optional`: what the plan says of the call when the project leaves the
    /// value out (`stopped with no winner: no variant is rolled out`).
    pub when_left_out: Option<String>,
    /// `held-when-changed`, with `input-for` and a `read`: the sentence that holds the project's value when the
    /// property that chooses the call already reads the value the project asks for and this one differs from what
    /// Roblox has ("A value that is held once the call is made" in `docs/13`).
    pub held_when_changed: Option<String>,
    /// `moves-on`: the order the values of the property move in on Roblox, each step a list of values that are the
    /// same step (`draft`, `scheduled`, `running`, then `completed` and `cancelled` together). A value that Roblox
    /// has reached in a later step than the project's is nothing to write, and the plan says so as information
    /// ("A value the item has moved past" in `docs/13`). Empty for a property that does not say.
    pub moves_on: Vec<Vec<Value>>,
    /// `refused-when`: the writes of this property that Roblox refuses for some value of another property of the
    /// same item ("A write Roblox refuses for some values of another property" in `docs/13`). The plan refuses
    /// them, with the reason and where it comes from, before anything is sent.
    pub refused_when: Vec<Refusal>,
}

/// One entry of a property's `refused-when`: Roblox refuses a write of the property while another property of the
/// item has one of the values `is` lists (or any value but those, with `is_not`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The other property: an `enum` of the same kind.
    pub property: String,
    /// Names (as `rollout.yml` spells them) of values of that property.
    pub is: Vec<String>,
    /// The refusal is for every value of the other property except those in `is`.
    pub is_not: bool,
    /// Only a write of this value of the property is refused (a name of one of its values, when it is an `enum`).
    pub value: Option<String>,
    /// Only a change to an item that exists is refused: a create may still send the value.
    pub updates_only: bool,
    /// What the user is told. Written for them.
    pub reason: String,
    pub source: RefusalSource,
}

/// Where a refusal comes from. Nothing is refused on a guess: each says which.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefusalSource {
    /// Roblox refused such a write on this date (`YYYY-MM-DD`).
    Seen(String),
    /// Roblox's documents say so, and this says where.
    Documented(String),
}

impl RefusalSource {
    /// `seen live on 2026-12-05`, or `documented: <where>`.
    pub fn describe(&self) -> String {
        match self {
            RefusalSource::Seen(date) => format!("seen live on {date}"),
            RefusalSource::Documented(place) => format!("documented: {place}"),
        }
    }
}

impl Refusal {
    /// Whether `other` (the value of the other property, by name) is one this refusal is for.
    pub fn applies_to(&self, other: &str) -> bool {
        self.is.iter().any(|name| name == other) != self.is_not
    }
}

/// What a property's `translate` says ("A value for the call another property chooses" in `docs/13`): the project
/// writes a label, and the call carries the ID that Roblox's read of the item pairs with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Translate {
    /// The properties, of the same kind, whose live values are lists of objects: the label is looked for in each,
    /// in this order (an in-game experiment's variants, then a matchmaking experiment's).
    pub from: Vec<String>,
    /// Pointer, inside one object of the list, to the text the project's value is matched with.
    pub label: String,
    /// Pointer, inside the same object, to the value the call carries.
    pub take: String,
    /// What the value is called, for the plan to show it beside the label (`variant`: `other (variant 9002)`).
    pub called: Option<String>,
    /// What the call does with the entry the label names, besides what it carries (`publishes`).
    pub publishes: Option<Publishes>,
}

/// What a `translate` says the call does with the entry the label names: Roblox writes the entry's value to a map
/// of another kind of the project, as a completion publishes the winning variant's config entry ("A call that
/// publishes an entry" in `docs/13`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Publishes {
    /// Pointer, inside the entry, to the key the call writes.
    pub key: String,
    /// Pointer, inside the entry, to the value it writes at the key. An entry with no value there publishes none.
    pub value: String,
    /// The kind of the item that holds the map, and the label the project gives that item (`config`,
    /// `InExperienceConfig`).
    pub kind: String,
    pub label: String,
    /// The property of that kind that is the map.
    pub property: String,
    /// One sentence saying why rollout says this, shown after what the plan says.
    pub text: String,
}

/// What a property's `as-list` says ("A map kept as a list" in `docs/13`): where each object of the
/// list holds the key and the value of the entry it stands for, and where a flag goes that takes an
/// entry away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsList {
    /// Pointer, inside one object of the list, to the entry's key.
    pub key: String,
    /// Pointer, inside one object, to the entry's value, which is text.
    pub value: String,
    /// Pointer, inside one object, to the flag that takes the entry away when it is `true`. A project's
    /// `null` for an entry is written as an object with the key and this flag. Without it an entry
    /// cannot be taken away, and a `null` is refused.
    pub delete: Option<String>,
    /// The update target whose call takes the entries away, apart from the call that sets the others
    /// ("Taking entries away in a call of their own" in `docs/13`). Without it one call carries both.
    pub delete_in: Option<String>,
}

impl AsList {
    /// Whether the property takes an entry away when the project sets it to `null`.
    pub fn deletes(&self) -> bool {
        self.delete.is_some()
    }
}

/// What a property's `money` key says ("A guard on spending" in `docs/13`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Money {
    /// Not marked: changing the property commits no money.
    #[default]
    No,
    /// `money: true`: a change to the property commits money, whichever way it goes.
    Always,
    /// `money: [active]`: a change to one of these values (names of the values of an `enum`
    /// property) commits money, and a change to any other value does not. A campaign's `status`
    /// is one: setting it to `active` runs the campaign and raises its spend, and pausing it saves
    /// money.
    To(Vec<String>),
}

impl Money {
    /// Whether the property is marked at all, `true` or a list.
    pub fn is_marked(&self) -> bool {
        !matches!(self, Money::No)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PropertyKind {
    String,
    Integer,
    Number,
    Boolean,
    /// An RFC 3339 date and time, written as the project wrote it and compared as an instant.
    Time,
    /// A UUID (`3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10`), kept in lower case: text that is not one is an error
    /// where the project writes it, and two spellings of one UUID are one value.
    Uuid,
    /// A whole JSON value, with no schema for its contents.
    Json,
    /// A value Roblox takes only encrypted, such as a secret's. The project names the environment
    /// variable that holds it (`{ env: NAME }`); `seal` is the expression that gives the public
    /// key it is encrypted to. It has a `write` and no `read`, and is never compared or imported.
    Sealed {
        seal: ParamValue,
    },
    Enum {
        values: Vec<EnumValue>,
    },
    Flags {
        members: Vec<(String, ReadRef)>,
    },
    File {
        extension: Option<String>,
        import: Vec<ImportSource>,
        /// `content-types`: the extensions (lower case, no dot) the property's file may have, each with the content type
        /// sent for it ("Files" in `docs/13`). Empty when the property does not say: the file is then sent with the
        /// type its extension usually has, and any extension is allowed.
        content_types: Vec<(String, String)>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumValue {
    pub name: String,
    pub wire: String,
    pub number: Option<i64>,
    /// Roblox sets this value and refuses it when written. It is read and shown like any other.
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportSource {
    /// The operation that is called. Empty for an entry that gives `url`, which makes no call.
    pub op: String,
    pub params: Vec<(String, ParamValue)>,
    pub anonymous: bool,
    pub location: Option<String>,
    pub body: bool,
    pub lossy: bool,
    /// A URL the listed item (or a source) already carries: download it directly, with no call.
    /// Set instead of `op`.
    pub url: Option<ReadRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Verified {
    #[default]
    Documented,
    Probed,
    Verified,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LabelRule {
    pub fixed: Vec<FixedLabel>,
    /// The first value the label is made from (`from`), or the only one.
    pub from: Option<ReadRef>,
    /// The values after the first, when `from` is a list: the label is made of all of them, in order ("A label from
    /// several fields" in `docs/13`).
    pub also: Vec<ReadRef>,
}

impl LabelRule {
    /// Every value the label is made from, in order: `from`, then the rest of its list.
    pub fn sources(&self) -> impl Iterator<Item = &ReadRef> {
        self.from.iter().chain(self.also.iter())
    }
}

/// `{ when: main:/root, equals: true, use: start }`
#[derive(Debug, Clone, PartialEq)]
pub struct FixedLabel {
    pub when: ReadRef,
    pub equals: Value,
    pub label: String,
}

/// How much of a property rollout can compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grade {
    Full,
    Identity,
    None,
}

impl PropertyDef {
    pub fn grade(&self) -> Grade {
        match &self.kind {
            PropertyKind::File { .. } => Grade::Identity,
            PropertyKind::Flags { .. } => Grade::Full,
            _ if self.read.is_empty() => Grade::None,
            _ => Grade::Full,
        }
    }

    /// The step of the property's `moves-on` order that `value` is in, counted from 0, or `None` when the property
    /// has no order or the value is not in it.
    pub fn step_of(&self, value: &Value) -> Option<usize> {
        self.moves_on.iter().position(|step| {
            step.iter()
                .any(|listed| crate::desired::value_eq(listed, value))
        })
    }

    /// Whether anything writes this property: a `write`, a `write-when` or a flag member's write,
    /// or the create takes its value in a parameter.
    pub fn is_written(&self) -> bool {
        !self.write.is_empty()
            || !self.write_when.is_empty()
            || !self.flag_writes.is_empty()
            || self.in_create_params
    }

    /// Whether the create carries this property: it writes to `create`, in the body or a form, or
    /// the create takes its value in a parameter.
    pub fn written_to_create(&self) -> bool {
        self.in_create_params
            || self
                .write
                .iter()
                .chain(self.flag_writes.iter().map(|(_, r)| r))
                .any(|r| r.target == "create")
    }

    /// Whether a change of this property to `to` (the project's value, as `normalize_desired` makes
    /// it: an enum's value is its name) commits money ("A guard on spending" in `docs/13`).
    ///
    /// A property marked `money: true` always does. One marked with a list of values does when the
    /// wire value the change would send is the wire value of a value the list names: what is judged
    /// is what is sent, and not the name the project gave it, since two values of an enum may
    /// share a wire value in a definition that was built another way (loading refuses one). The
    /// wire values are compared without regard to case, as a read compares them. A list on a
    /// property that is not an enum (the contract check refuses one) cannot be judged, and a guard
    /// that cannot judge holds.
    pub fn commits_money(&self, to: &Value) -> bool {
        match &self.money {
            Money::No => false,
            Money::Always => true,
            Money::To(names) => {
                let PropertyKind::Enum { values } = &self.kind else {
                    return true;
                };
                let Value::String(sent) = crate::plan::wire_value(self, to) else {
                    return false;
                };
                values
                    .iter()
                    .filter(|value| names.contains(&value.name))
                    .any(|value| value.wire.eq_ignore_ascii_case(&sent))
            }
        }
    }

    /// The names of the write targets this property writes to, a `write-when` choice and the call
    /// that takes its value away (`unset`) included, and `create` when the create takes the
    /// property's value in a parameter.
    pub fn write_targets(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        let names = self
            .write
            .iter()
            .chain(self.flag_writes.iter().map(|(_, r)| r))
            .chain(self.write_when.iter().map(|(_, r)| r))
            .map(|r| r.target.as_str())
            .chain(self.unset.as_deref())
            .chain(self.in_create_params.then_some("create"));
        for name in names {
            if !out.contains(&name) {
                out.push(name);
            }
        }
        out
    }

    /// Every read reference of this property, including flag members.
    pub fn read_refs(&self) -> impl Iterator<Item = &ReadRef> {
        let members: &[(String, ReadRef)] = match &self.kind {
            PropertyKind::Flags { members } => members,
            _ => &[],
        };
        self.read.iter().chain(members.iter().map(|(_, r)| r))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DefinitionError {
    #[error("invalid YAML: {0}")]
    Yaml(String),
    #[error("{location}: {message}")]
    Invalid { location: String, message: String },
}

// ---------------------------------------------------------------- parsing

pub(crate) type Parsed<T> = Result<T, DefinitionError>;

pub(crate) fn invalid<T>(location: impl Into<String>, message: impl Into<String>) -> Parsed<T> {
    Err(DefinitionError::Invalid {
        location: location.into(),
        message: message.into(),
    })
}

pub(crate) fn join(parent: &str, key: &str) -> String {
    if parent.is_empty() {
        key.to_owned()
    } else {
        format!("{parent}.{key}")
    }
}

pub(crate) fn describe(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() > 40 {
        let short: String = text.chars().take(40).collect();
        format!("{short}...")
    } else {
        text
    }
}

/// The `money` key of a property: `true`, `false`, or the names of the values whose change commits
/// money. Whether the names are values of the property is for the contract to say, once the
/// property's kind is known.
fn parse_money(value: Option<&Value>, location: &str) -> Parsed<Money> {
    match value {
        None | Some(Value::Bool(false)) => Ok(Money::No),
        Some(Value::Bool(true)) => Ok(Money::Always),
        Some(Value::Array(items)) => {
            let mut names = Vec::new();
            for item in items {
                match item {
                    Value::String(name) if !name.is_empty() => names.push(name.clone()),
                    other => {
                        return invalid(
                            location.to_owned(),
                            format!(
                                "expected true or false, or a list of value names, found {} in the list",
                                describe(other)
                            ),
                        );
                    }
                }
            }
            if names.is_empty() {
                return invalid(
                    location.to_owned(),
                    "the list of values that commit money is empty; name them, or leave `money` out",
                );
            }
            Ok(Money::To(names))
        }
        Some(other) => invalid(
            location.to_owned(),
            format!(
                "expected true or false, or a list of value names, found {}",
                describe(other)
            ),
        ),
    }
}

/// One thing wrong with how a create makes the new item's ID, set against the list's `id`: where it is
/// (`create.id`, or `create.id[<i>]` when the ID has several pieces) and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CreateIdProblem {
    pub(crate) location: String,
    pub(crate) message: String,
}

/// What is wrong with a create that makes the new item's ID of the project's values (`id:
/// [$property.a, $property.b]`, "A create the list shows under another ID" in `docs/13`) when the kind has a
/// `list`: the ID the create records must be the ID the list gives the item, or every create binds an ID that
/// no list ever shows. The two are made of the same pieces, in the same number and order: at each place the
/// create names the property that reads the field the list's piece is, and for the key of a member that field
/// is the one the list keeps it as. `create_id` is the properties the create's `id` names. Nothing when it
/// names none.
///
/// The contract check says each of these of a definition that was built another way, and loading a
/// definition says the first of them before the definition is used, patch files applied: only the contract
/// check looked before, which `plan` and `apply` do not run, so a project patch that changed one side loaded.
pub(crate) fn create_id_problems(
    create_id: &[String],
    list: &ListDef,
    properties: &[(String, PropertyDef)],
) -> Vec<CreateIdProblem> {
    if create_id.is_empty() {
        return Vec::new();
    }
    let parts = list.id.parts();
    if parts.len() != create_id.len() {
        return vec![CreateIdProblem {
            location: "create.id".to_owned(),
            message: format!(
                "the new item's ID is made of {} properties and the list's `id` of {} pieces: they are one ID, so they have as many pieces",
                create_id.len(),
                parts.len()
            ),
        }];
    }
    let place = |index: usize| {
        if create_id.len() > 1 {
            format!("create.id[{index}]")
        } else {
            "create.id".to_owned()
        }
    };
    let mut problems = Vec::new();
    for (index, (part, name)) in parts.iter().zip(create_id).enumerate() {
        let location = place(index);
        let piece = match part {
            IdPart::Pointer(pointer) => Some(pointer.clone()),
            // The key is a field of the item only where the list keeps it.
            IdPart::Key => list
                .keep
                .iter()
                .find(|(_, pointer)| pointer == KEY_ID)
                .map(|(kept, _)| format!("/{kept}")),
        };
        let Some(piece) = piece else {
            problems.push(CreateIdProblem {
                location,
                message: "the list's `id` uses `$key` here, and the list keeps no field for the key, so no property reads it".to_owned(),
            });
            continue;
        };
        let message = match properties.iter().find(|(n, _)| n == name) {
            None => format!(
                "`{name}` is not a property of the kind, so nothing reads `{piece}` from the item, which is the piece of the list's `id` at this place, and the ID the create records may not be the ID the list gives the item"
            ),
            Some((_, property))
                if !property
                    .read
                    .iter()
                    .any(|r| r.source == "item" && r.pointer == piece) =>
            {
                format!(
                    "`{name}` does not read `{piece}` from the item, which is the piece of the list's `id` at this place, so the ID the create records may not be the ID the list gives the item"
                )
            }
            Some(_) => continue,
        };
        problems.push(CreateIdProblem { location, message });
    }
    problems
}

/// What is wrong with how a kind makes an ID of pieces ("An ID made of pieces" and "A list made for each
/// value" in `docs/13`), as `(location, message)`: `id: pieces` and what depends on it, the list's
/// `scope` and the `$id.<n>` expressions of a call on an existing item.
///
/// The contract check says each of these of a definition built another way, and loading a definition
/// says the first of them, patch files applied: a scope whose value is no piece of the ID could not be
/// taken back out of an ID state holds, and a `$id.<n>` beyond the ID's pieces would make a call fail
/// only when it was made.
pub(crate) fn pieces_problems(definition: &Definition) -> Vec<CreateIdProblem> {
    let mut out = Vec::new();
    let mut say = |location: &str, message: String| {
        out.push(CreateIdProblem {
            location: location.to_owned(),
            message,
        });
    };
    let pieces = definition.id_is_pieces();
    let joined = definition
        .list
        .as_ref()
        .map_or(0, |list| list.id.parts().len());
    if pieces {
        if definition.singleton {
            say(
                "id",
                "a singleton has no ID to be made of pieces".to_owned(),
            );
        } else if definition.list.is_none() {
            say(
                "id",
                "`id: pieces` makes the ID of the pieces the list's `id` names, so the kind needs a `list`"
                    .to_owned(),
            );
        } else if joined < 2 {
            say(
                "list.id",
                "with `id: pieces` the list's `id` is two or more pieces, such as [/table, /key]"
                    .to_owned(),
            );
        }
        if let Some(create) = &definition.create
            && create.id_from.is_empty()
        {
            say(
                "create.id",
                "with `id: pieces` the new item's ID is made of its pieces, so the create's `id` names them: `id: [$property.<name>, ...]`"
                    .to_owned(),
            );
        }
    }
    if let Some(list) = &definition.list
        && let Some(scope) = &list.scope
    {
        let member = format!("/{}", scope.property);
        let at = "list.scope.property";
        if scope.of_parent {
            if definition.parent.is_none() {
                say(
                    "list.scope.of-parent",
                    "a list made for each item of the parent needs a `parent`".to_owned(),
                );
            }
            if definition.observed.is_none() {
                say(
                    "list.scope.of-parent",
                    "a list made for each item of the parent is for a kind that is only observed: its values are the parent's IDs, and a kind that is written is listed for its own, so the kind needs `observed`".to_owned(),
                );
            }
        } else if !pieces {
            say(
                "list.scope",
                "a list made for each value takes the value back out of the IDs state holds, so the kind has `id: pieces`"
                    .to_owned(),
            );
        } else if !list
            .id
            .parts()
            .iter()
            .any(|part| matches!(part, IdPart::Pointer(pointer) if *pointer == member))
        {
            say(
                at,
                format!(
                    "`{member}`, the member each item keeps the value in, is not a piece of the list's `id`, so the value could not be taken out of an ID"
                ),
            );
        }
        match definition.property(&scope.property) {
            None => say(at, format!("there is no property `{}`", scope.property)),
            Some(property) => {
                if !property
                    .read
                    .iter()
                    .any(|r| r.source == "item" && r.pointer == member)
                {
                    say(
                        at,
                        format!(
                            "`{}` does not read `{member}` from the item, which is where the list keeps the value, so the value of an item and the value the list was made for could differ",
                            scope.property
                        ),
                    );
                }
                if !matches!(property.kind, PropertyKind::String | PropertyKind::Uuid) {
                    say(
                        at,
                        format!(
                            "a list is made for each value of `{}`, which is text, as a parameter takes it",
                            scope.property
                        ),
                    );
                }
            }
        }
    }
    let calls = definition
        .create
        .iter()
        .map(|target| ("create".to_owned(), target))
        .chain(
            definition
                .update
                .iter()
                .map(|(name, target)| (format!("update.{name}"), target)),
        )
        .chain(match &definition.remove {
            RemoveDef::Call(target) => Some(("remove".to_owned(), &**target)),
            _ => None,
        });
    for (place, target) in calls {
        let params = target
            .params
            .iter()
            .map(|(name, value)| (format!("{place}.params.{name}"), value));
        let fixed = target
            .fixed
            .iter()
            .map(|(pointer, fixed)| (format!("{place}.fixed.{pointer}"), &fixed.value));
        for (here, value) in params.chain(fixed) {
            let ParamValue::IdPiece(index) = value else {
                continue;
            };
            if place == "create" {
                say(
                    &here,
                    format!(
                        "`$id.{index}` is a piece of the item's ID, and a create has no ID yet: the pieces it makes the ID of are the properties its `id` names"
                    ),
                );
            } else if !pieces {
                say(
                    &here,
                    format!(
                        "`$id.{index}` is a piece of an ID, and the kind's ID is not made of pieces: it needs `id: pieces`"
                    ),
                );
            } else if *index >= joined && joined > 0 {
                say(
                    &here,
                    format!(
                        "`$id.{index}` is the piece at position {index}, and the ID has {joined} pieces (the first is `$id.0`)"
                    ),
                );
            }
        }
    }
    out
}

/// What is wrong with the names a property's `money` list gives, one message for each wrong name,
/// or nothing when every name is a value of the property ("A guard on spending" in `docs/13`). A
/// list of names is about the values of an `enum`: on any other kind of property it has none to
/// name. The contract check says it of a definition, and loading a definition says it before the
/// definition is used, patch files applied: a name that names no value would hold nothing, and a
/// guard on a resume that holds nothing is no guard.
pub(crate) fn money_name_problems(
    property_name: &str,
    kind: &PropertyKind,
    listed: &[String],
) -> Vec<String> {
    let PropertyKind::Enum { values } = kind else {
        return vec![format!(
            "a list of values after `money` needs an `enum` property, and `{property_name}` is not one"
        )];
    };
    let known: Vec<&str> = values.iter().map(|value| value.name.as_str()).collect();
    listed
        .iter()
        .filter(|name| !values.iter().any(|value| value.name == **name))
        .map(|name| {
            let mut message = format!(
                "`{name}` is not a value of `{property_name}`; its values are {}",
                known.join(", ")
            );
            // The API's spelling of a value is the usual slip.
            if let Some(value) = values.iter().find(|value| value.wire == *name) {
                message.push_str(&format!(
                    ". `{name}` is how the API spells `{}`: `money` names a value as rollout.yml does",
                    value.name
                ));
            }
            message
        })
        .collect()
}

/// A mapping being read key by key. `finish` rejects keys nobody asked for.
pub(crate) struct Obj<'a> {
    pub(crate) map: &'a Map<String, Value>,
    loc: String,
    asked: Vec<&'static str>,
}

impl<'a> Obj<'a> {
    pub(crate) fn new(value: &'a Value, loc: &str) -> Parsed<Self> {
        match value {
            Value::Object(map) => Ok(Self {
                map,
                loc: loc.to_owned(),
                asked: Vec::new(),
            }),
            other => invalid(
                loc,
                format!("expected a mapping, found {}", describe(other)),
            ),
        }
    }

    pub(crate) fn at(&self, key: &str) -> String {
        join(&self.loc, key)
    }

    pub(crate) fn raw(&mut self, key: &'static str) -> Option<&'a Value> {
        self.asked.push(key);
        self.map.get(key)
    }

    pub(crate) fn string(&mut self, key: &'static str) -> Parsed<Option<String>> {
        let loc = self.at(key);
        match self.raw(key) {
            None => Ok(None),
            Some(Value::String(s)) if !s.is_empty() => Ok(Some(s.clone())),
            Some(Value::String(_)) => invalid(loc, "must not be empty"),
            Some(other) => invalid(loc, format!("expected text, found {}", describe(other))),
        }
    }

    pub(crate) fn required_string(&mut self, key: &'static str) -> Parsed<String> {
        let loc = self.at(key);
        match self.string(key)? {
            Some(s) => Ok(s),
            None => invalid(loc, "required key is missing"),
        }
    }

    pub(crate) fn boolean(&mut self, key: &'static str) -> Parsed<Option<bool>> {
        let loc = self.at(key);
        match self.raw(key) {
            None => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            Some(other) => invalid(
                loc,
                format!("expected true or false, found {}", describe(other)),
            ),
        }
    }

    pub(crate) fn pointer(&mut self, key: &'static str) -> Parsed<Option<String>> {
        self.pointer_with(key, false)
    }

    /// A pointer in which a selection step is allowed.
    pub(crate) fn pointer_selecting(&mut self, key: &'static str) -> Parsed<Option<String>> {
        self.pointer_with(key, true)
    }

    fn pointer_with(&mut self, key: &'static str, select: bool) -> Parsed<Option<String>> {
        let loc = self.at(key);
        match self.raw(key) {
            None => Ok(None),
            Some(Value::String(s)) => match pointer_problem(s, select) {
                None => Ok(Some(s.clone())),
                Some(message) => invalid(loc, message),
            },
            Some(other) => invalid(
                loc,
                format!(
                    "expected a JSON pointer such as /name, found {}",
                    describe(other)
                ),
            ),
        }
    }

    pub(crate) fn required_pointer(&mut self, key: &'static str) -> Parsed<String> {
        let loc = self.at(key);
        match self.pointer(key)? {
            Some(p) => Ok(p),
            None => invalid(loc, "required key is missing"),
        }
    }

    pub(crate) fn finish(self) -> Parsed<()> {
        for key in self.map.keys() {
            if !self.asked.contains(&key.as_str()) {
                return invalid(join(&self.loc, key), format!("unknown key `{key}`"));
            }
        }
        Ok(())
    }
}

/// A valid context value name: letters, digits, `_` and `-`, starting with a letter.
pub(crate) fn valid_context_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// What is wrong with a pointer (RFC 6901: empty, or `/` segments in which `~` is followed by `0`
/// or `1`), or `None` when it is fine. With `select`, a selection step
/// `[name=value]` is allowed, and its value may be `$context.<name>` or `$id`, and so is a `$id`
/// segment, the member of an object that the item's ID names ("Reading a member of a map" in
/// `docs/13`). A pointer that is not read may not hold one: it would name a member called `$id`.
pub(crate) fn pointer_problem(text: &str, select: bool) -> Option<String> {
    pointer_problem_with(text, select, select)
}

/// As `pointer_problem`, with `ids` saying whether a `$id` segment is allowed, apart from `select`.
pub(crate) fn pointer_problem_with(text: &str, select: bool, ids: bool) -> Option<String> {
    let generic = |found: &str| format!("expected a JSON pointer such as /name, found \"{found}\"");
    if text.is_empty() {
        return None;
    }
    if !text.starts_with('/') {
        return Some(generic(text));
    }
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '~' && !matches!(chars.next(), Some('0' | '1')) {
            return Some(generic(text));
        }
    }
    for segment in text.split('/').skip(1) {
        if !segment.starts_with('[') {
            continue;
        }
        if !select {
            return Some(format!(
                "a selection step (`{segment}`) is not allowed here"
            ));
        }
        let well_formed = segment
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .and_then(|s| s.split_once('='))
            .filter(|(name, _)| !name.is_empty());
        let Some((_, value)) = well_formed else {
            return Some(format!(
                "a selection step is written [name=value], found `{segment}`"
            ));
        };
        if let Some(name) = value.strip_prefix("$context.")
            && !valid_context_name(name)
        {
            return Some(format!(
                "`$context.{name}` in `{segment}` is not a context value name"
            ));
        }
    }
    if text
        .split('/')
        .skip(1)
        .any(|segment| segment == ONLY_SEGMENT)
    {
        return Some(format!(
            "`{ONLY_SEGMENT}` as a segment stands for the one member of an object, and only `wait.operation` may use it"
        ));
    }
    match id_segments(text) {
        0 => None,
        _ if !ids => Some(format!(
            "`{ID_SEGMENT}` as a segment stands for the item's own ID, and only a property's read may use it"
        )),
        1 => None,
        _ => Some(format!("a pointer has one `{ID_SEGMENT}` segment at most")),
    }
}

/// True when a pointer has a selection step whose value is `$id`.
pub(crate) fn selects_by_id(pointer: &str) -> bool {
    pointer.split('/').skip(1).any(|segment| {
        segment
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .and_then(|s| s.split_once('='))
            .is_some_and(|(_, value)| value == "$id")
    })
}

/// An error when `pointer` selects by `$id` in a place where the item has no ID. `why` says so.
fn forbid_id_selection(pointer: &str, loc: &str, why: &str) -> Parsed<()> {
    if selects_by_id(pointer) {
        return invalid(
            loc,
            format!("`$id` cannot be used in a selection here: {why}"),
        );
    }
    Ok(())
}

/// An error when `pointer` names a member by a `$id` segment in a place where the item has no ID, or
/// where the pointer is not read in the way that segment needs. `why` says so.
fn forbid_id_segment(pointer: &str, loc: &str, why: &str) -> Parsed<()> {
    if split_id_segment(pointer).is_some() {
        return invalid(
            loc,
            format!("`{ID_SEGMENT}` cannot be used as a segment here: {why}"),
        );
    }
    Ok(())
}

/// Both of the above: the pointer neither selects by `$id` nor names a member by it.
fn forbid_id(pointer: &str, loc: &str, why: &str) -> Parsed<()> {
    forbid_id_selection(pointer, loc, why)?;
    forbid_id_segment(pointer, loc, why)
}

fn forbid_id_in_singleton(pointer: &str, loc: &str, singleton: bool) -> Parsed<()> {
    if singleton {
        forbid_id(pointer, loc, "a singleton has no `list` to pick a row for")?;
    }
    Ok(())
}

/// `source:/pointer`. A selection step in the pointer is accepted only when `select` is true.
pub(crate) fn parse_read_ref(text: &str, loc: &str, select: bool) -> Parsed<ReadRef> {
    let Some((source, pointer)) = text.split_once(':') else {
        return invalid(loc, format!("expected `source:/pointer`, found \"{text}\""));
    };
    if source.is_empty() || source.contains('/') {
        return invalid(loc, format!("expected `source:/pointer`, found \"{text}\""));
    }
    if let Some(message) = pointer_problem(pointer, select) {
        if message.starts_with("expected a JSON pointer") {
            return invalid(loc, format!("expected `source:/pointer`, found \"{text}\""));
        }
        return invalid(loc, message);
    }
    Ok(ReadRef {
        source: source.to_owned(),
        pointer: pointer.to_owned(),
    })
}

pub(crate) fn read_ref_value(value: &Value, loc: &str, select: bool) -> Parsed<ReadRef> {
    match value {
        Value::String(s) => parse_read_ref(s, loc, select),
        other => invalid(
            loc,
            format!("expected `source:/pointer`, found {}", describe(other)),
        ),
    }
}

pub(crate) fn parse_params(value: Option<&Value>, loc: &str) -> Parsed<Vec<(String, ParamValue)>> {
    parse_params_with(value, loc, Expressions::default())
}

/// As `parse_params`, for a place that also accepts `$response` or `$read`.
pub(crate) fn parse_params_with(
    value: Option<&Value>,
    loc: &str,
    allow: Expressions,
) -> Parsed<Vec<(String, ParamValue)>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let Value::Object(map) = value else {
        return invalid(
            loc,
            format!("expected a mapping, found {}", describe(value)),
        );
    };
    let mut out = Vec::new();
    for (name, value) in map {
        out.push((
            name.clone(),
            parse_param_value_with(value, &join(loc, name), allow)?,
        ));
    }
    Ok(out)
}

/// One parameter value: `$id` and the other expressions, or a constant.
/// Where `$response` or `$read` is not accepted (`allow`), it is an unknown expression like any
/// other.
pub(crate) fn parse_param_value_with(
    value: &Value,
    loc: &str,
    allow: Expressions,
) -> Parsed<ParamValue> {
    Ok(match value {
        Value::String(s) if s.starts_with('$') => match s.as_str() {
            "$id" => ParamValue::Id,
            "$experience.id" => ParamValue::ExperienceId,
            "$parent.id" => ParamValue::ParentId,
            "$value" => ParamValue::Value,
            other => {
                if let Some(name) = other.strip_prefix("$context.")
                    && valid_context_name(name)
                {
                    ParamValue::Context(name.to_owned())
                } else if let Some(digits) = other.strip_prefix("$id.") {
                    if !allow.id_piece {
                        return invalid(loc, ID_PIECE_PLACES);
                    }
                    // A position is digits with no sign and no leading zero, as in a body.
                    let valid = !digits.is_empty()
                        && digits.bytes().all(|b| b.is_ascii_digit())
                        && (digits.len() == 1 || !digits.starts_with('0'));
                    match digits.parse::<usize>() {
                        Ok(index) if valid => ParamValue::IdPiece(index),
                        _ => {
                            return invalid(
                                loc,
                                format!(
                                    "`{other}` is not a piece of an ID: write $id.0 for the first piece, $id.1 for the second, and so on"
                                ),
                            );
                        }
                    }
                } else if allow.response && other.starts_with("$response") {
                    parse_response(other, loc)?
                } else if allow.read && other.starts_with("$read") {
                    parse_read(other, loc)?
                } else if other == "$idempotency" {
                    if !allow.idempotency {
                        return invalid(
                            loc,
                            "`$idempotency` is only allowed in a create's `fixed`",
                        );
                    }
                    ParamValue::Idempotency
                } else if let Some(name) = other.strip_prefix("$property.") {
                    if !allow.property {
                        return invalid(loc, PROPERTY_PLACES);
                    }
                    if name.is_empty() {
                        return invalid(
                            loc,
                            "`$property.` must name a property of the kind, such as $property.language",
                        );
                    }
                    ParamValue::Property(name.to_owned())
                } else {
                    return invalid(
                        loc,
                        format!(
                            "unknown expression `{other}`; expected $id, $experience.id, $parent.id, $value or $context.<name>"
                        ),
                    );
                }
            }
        },
        other => ParamValue::Literal(other.clone()),
    })
}

/// `$response:/pointer`.
fn parse_response(text: &str, loc: &str) -> Parsed<ParamValue> {
    let Some(pointer) = text.strip_prefix("$response:") else {
        return invalid(
            loc,
            format!("`{text}` is not an expression; write $response:/pointer"),
        );
    };
    if pointer.is_empty() || !pointer.starts_with('/') {
        return invalid(
            loc,
            format!(
                "`$response:` must name a field of the response, such as $response:/draftHash, found `{text}`"
            ),
        );
    }
    if let Some(message) = pointer_problem(pointer, false) {
        return invalid(loc, message);
    }
    Ok(ParamValue::Response(pointer.to_owned()))
}

/// `$read.<source>:/pointer`.
fn parse_read(text: &str, loc: &str) -> Parsed<ParamValue> {
    let Some(rest) = text.strip_prefix("$read.") else {
        return invalid(
            loc,
            format!("`{text}` is not an expression; write $read.<source>:/pointer"),
        );
    };
    let reference = match parse_read_ref(rest, loc, false) {
        Ok(reference) => reference,
        Err(_) => {
            return invalid(
                loc,
                format!("expected $read.<source>:/pointer, found `{text}`"),
            );
        }
    };
    if reference.pointer.is_empty() {
        return invalid(
            loc,
            format!("`{text}` must name a field of the source, such as $read.draft:/draftHash"),
        );
    }
    Ok(ParamValue::Read(reference))
}

pub(crate) fn example_label_problem(id: Option<&str>, label: Option<&str>) -> Option<&'static str> {
    let label = label?;
    if id != Some("label") {
        Some(
            "the label of this kind is the developer's choice; `example-label` requires `id: label`",
        )
    } else if label.is_empty() {
        Some("must not be empty")
    } else {
        None
    }
}

fn parse_definition(value: &Value) -> Parsed<Definition> {
    let mut o = Obj::new(value, "")?;
    let kind = o.required_string("kind")?;
    let singleton = o.boolean("singleton")?.unwrap_or(false);
    let section = o.string("section")?;
    let parent = o.string("parent")?;
    let label_value = o.raw("label");
    let list_value = o.raw("list");
    let context_value = o.raw("context");
    let read_value = o.raw("read");
    let properties_value = o.raw("properties");
    let create_value = o.raw("create");
    let update_value = o.raw("update");
    let remove_value = o.raw("remove");
    let order_value = o.raw("order");
    let id_value = o.raw("id");
    let observed_value = o.raw("observed");
    let only_when_value = o.raw("only-when");
    let gone_when_value = o.raw("gone-when");
    let forget_when_value = o.raw("forget-when");
    let blocked_by_value = o.raw("blocked-by");
    let example_label = match o.raw("example-label") {
        None => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(Value::Number(number)) if number.is_i64() || number.is_u64() => {
            Some(number.to_string())
        }
        Some(other) => {
            return invalid(
                "example-label",
                format!("expected text or a whole number, found {}", describe(other)),
            );
        }
    };
    o.finish()?;

    if let Some(message) =
        example_label_problem(id_value.and_then(Value::as_str), example_label.as_deref())
    {
        return invalid("example-label", message);
    }

    if singleton {
        for (key, present) in [
            ("section", section.is_some()),
            ("list", list_value.is_some()),
            ("label", label_value.is_some()),
        ] {
            if present {
                return invalid(key, "not allowed when `singleton` is true");
            }
        }
    } else {
        // A kind without a `list` cannot be enumerated: rollout manages only the items in its
        // state, so it needs no `label` rules either.
        if section.is_none() {
            return invalid("section", "required unless `singleton` is true");
        }
        let names_by_label = matches!(id_value, Some(Value::String(s)) if s == "label");
        if list_value.is_some() && label_value.is_none() && !names_by_label {
            return invalid("label", "required for a kind with a `list`");
        }
    }

    let label = label_value.map(parse_label).transpose()?;
    let list = list_value.map(parse_list).transpose()?;

    let read = match read_value {
        Some(v) => parse_sources(v)?,
        None => Vec::new(),
    };
    if read.is_empty() && list.is_none() {
        return invalid(
            "read",
            "needs at least one source, or a `list` to read from",
        );
    }
    let (context, context_strip) = match context_value {
        Some(v) => parse_context(v)?,
        None => (Vec::new(), Vec::new()),
    };
    let mut create = create_value.map(parse_create).transpose()?;
    let mut update = update_value
        .map(parse_update)
        .transpose()?
        .unwrap_or_default();
    let properties = match properties_value {
        None => return invalid("properties", "required key is missing"),
        Some(v) => parse_properties(
            v,
            &Targets {
                create: create.as_ref(),
                update: &update,
            },
            singleton,
        )?,
    };
    check_sent_with(&properties)?;
    parse_target_guards(update_value, &mut update, &properties)?;
    parse_starts_as(create_value, create.as_mut(), &properties)?;
    check_inputs(&properties, &update)?;
    // A create that makes the new item's ID of the project's values makes the ID the list gives it, or
    // every create would bind an ID that no list shows.
    if let (Some(create), Some(list)) = (&create, &list)
        && let Some(problem) = create_id_problems(&create.id_from, list, &properties)
            .into_iter()
            .next()
    {
        return invalid(problem.location, problem.message);
    }
    let remove = match remove_value {
        None => RemoveDef::None,
        Some(v) => parse_remove(v, &properties)?,
    };
    let order = order_value.map(parse_order).transpose()?;
    check_bodies(
        create.as_ref(),
        &update,
        &remove,
        order.as_ref(),
        &properties,
    )?;
    // Any value is kept, so the contract check can say what is wrong with it.
    let id = id_value.map(|v| match v {
        Value::String(s) => s.clone(),
        other => describe(other),
    });
    // The list's pieces are escaped when the kind's ID is made of pieces: it is the top-level key that
    // says so, and the list does not see it.
    let mut list = list;
    if let Some(list) = &mut list {
        list.pieces = id.as_deref() == Some(PIECES_ID);
        if let Some(scope) = &mut list.scope {
            scope.uuid = properties
                .iter()
                .any(|(name, p)| *name == scope.property && matches!(p.kind, PropertyKind::Uuid));
        }
    }

    let observed = observed_value.map(parse_observed).transpose()?;
    let only_when = only_when_value
        .map(|v| parse_only_when(v, &properties))
        .transpose()?
        .unwrap_or_default();
    let gone_when = gone_when_value
        .map(|v| parse_gone_when(v, &properties))
        .transpose()?;
    let forget_when = forget_when_value
        .map(|v| parse_condition(v, &properties, "forget-when"))
        .transpose()?;
    if let Some(forget) = &forget_when
        && forget.unset_passes
    {
        return invalid(
            "forget-when.unset-passes",
            "a finished item is told by a value Roblox gives, so `unset-passes` has no meaning here",
        );
    }
    let blocked_by = blocked_by_value
        .map(|v| parse_blocked_by(v, &properties, &update, &read))
        .transpose()?;
    let definition = Definition {
        kind,
        section,
        singleton,
        parent,
        label,
        list,
        context,
        context_strip,
        read,
        properties,
        create,
        update,
        remove,
        order,
        id,
        example_label,
        observed,
        only_when,
        gone_when,
        forget_when,
        blocked_by,
    };
    if let Some((name, _)) = definition
        .read
        .iter()
        .find(|(_, source)| source.absent_only_if.is_some())
        && (definition.create.is_none()
            || definition.singleton
            || definition.read.iter().any(|(n, s)| n == name && s.optional))
    {
        return invalid(
            join(&join("read", name), "absent-only-if"),
            "is for a kind whose items are made by a `create`, found by a read that is not `optional`, and not a singleton: it says a 404 for the item is believed only when a second call agrees, and a create is sent only then",
        );
    }
    if let Some(problem) = write_guard_problems(&definition).into_iter().next() {
        return invalid(problem.location, problem.message);
    }
    if let Some(problem) = blocked_writes_problems(&definition).into_iter().next() {
        return invalid(problem.location, problem.message);
    }
    if let Some(problem) = observed_problems(&definition).into_iter().next() {
        return invalid(problem.location, problem.message);
    }
    if let Some(problem) = refusal_problems(&definition).into_iter().next() {
        return invalid(problem.location, problem.message);
    }
    // An ID of pieces, a list made for each value and `$id.<n>` agree with each other, or a call would
    // be made with a piece that is not there.
    if let Some(problem) = pieces_problems(&definition).into_iter().next() {
        return invalid(problem.location, problem.message);
    }
    Ok(definition)
}

/// The context values, and for those written `{ read: source:/pointer, strip-prefix: text }` the prefix each is
/// taken without.
type ContextEntries = (Vec<(String, ReadRef)>, Vec<(String, String)>);

fn parse_context(value: &Value) -> Parsed<ContextEntries> {
    let Value::Object(map) = value else {
        return invalid(
            "context",
            format!("expected a mapping, found {}", describe(value)),
        );
    };
    if map.is_empty() {
        return invalid("context", "needs at least one value");
    }
    let mut out = Vec::new();
    let mut strip = Vec::new();
    for (name, read) in map {
        let loc = join("context", name);
        if !valid_context_name(name) {
            return invalid(
                loc,
                "a context name has letters, digits, `_` and `-`, and starts with a letter",
            );
        }
        if let Value::Object(_) = read {
            let mut o = Obj::new(read, &loc)?;
            let read_loc = o.at("read");
            let reference = match o.raw("read") {
                Some(v) => read_ref_value(v, &read_loc, false)?,
                None => return invalid(read_loc, "required key is missing"),
            };
            let prefix_loc = o.at("strip-prefix");
            let prefix = o.string("strip-prefix")?;
            if prefix.as_deref().is_some_and(|text| text.trim().is_empty()) {
                return invalid(prefix_loc, "must not be only whitespace");
            }
            o.finish()?;
            out.push((name.clone(), reference));
            if let Some(prefix) = prefix {
                strip.push((name.clone(), prefix));
            }
        } else {
            out.push((name.clone(), read_ref_value(read, &loc, false)?));
        }
    }
    Ok((out, strip))
}

fn parse_label(value: &Value) -> Parsed<LabelRule> {
    let mut o = Obj::new(value, "label")?;
    let fixed_value = o.raw("fixed");
    let from_loc = o.at("from");
    // `from` is one `source:/pointer`, or a list of them: the label is made of every one.
    let mut references = Vec::new();
    match o.raw("from") {
        None => {}
        Some(Value::Array(list)) => {
            if list.is_empty() {
                return invalid(
                    from_loc,
                    "a list of fields to make a label from is not empty",
                );
            }
            for (i, v) in list.iter().enumerate() {
                references.push(label_reference(v, &format!("{from_loc}[{i}]"))?);
            }
        }
        Some(v) => references.push(label_reference(v, &from_loc)?),
    }
    let mut references = references.into_iter();
    let from = references.next();
    let also: Vec<ReadRef> = references.collect();
    o.finish()?;
    let mut fixed = Vec::new();
    if let Some(v) = fixed_value {
        let Value::Array(items) = v else {
            return invalid(
                "label.fixed",
                format!("expected a list, found {}", describe(v)),
            );
        };
        for (i, item) in items.iter().enumerate() {
            let loc = format!("label.fixed[{i}]");
            let mut f = Obj::new(item, &loc)?;
            let when_loc = f.at("when");
            let when = match f.raw("when") {
                Some(v) => {
                    let reference = read_ref_value(v, &when_loc, true)?;
                    forbid_id(
                        &reference.pointer,
                        &when_loc,
                        "a label names the item before it has an ID",
                    )?;
                    reference
                }
                None => return invalid(when_loc, "required key is missing"),
            };
            let equals_loc = f.at("equals");
            let Some(equals) = f.raw("equals").cloned() else {
                return invalid(equals_loc, "required key is missing");
            };
            let label = f.required_string("use")?;
            f.finish()?;
            fixed.push(FixedLabel {
                when,
                equals,
                label,
            });
        }
    }
    if fixed.is_empty() && from.is_none() {
        return invalid("label", "needs `fixed` rules, `from`, or both");
    }
    Ok(LabelRule { fixed, from, also })
}

fn label_reference(value: &Value, loc: &str) -> Parsed<ReadRef> {
    let reference = read_ref_value(value, loc, true)?;
    forbid_id(
        &reference.pointer,
        loc,
        "a label names the item before it has an ID",
    )?;
    Ok(reference)
}

fn parse_list(value: &Value) -> Parsed<ListDef> {
    let mut o = Obj::new(value, "list")?;
    let op = o.required_string("op")?;
    let params_loc = o.at("params");
    let params = parse_params(o.raw("params"), &params_loc)?;
    let anonymous = o.boolean("anonymous")?.unwrap_or(false);
    let groups_loc = o.at("groups");
    let groups = o.pointer_selecting("groups")?;
    let items_loc = o.at("items");
    let items = match o.pointer_selecting("items")? {
        Some(p) => p,
        None => return invalid(items_loc, "required key is missing"),
    };
    for (pointer, loc) in [
        (groups.as_deref(), &groups_loc),
        (Some(&items[..]), &items_loc),
    ] {
        if let Some(pointer) = pointer {
            forbid_id(pointer, loc, "the item has no ID yet when the list is read")?;
        }
    }
    // With groups, the items are inside a group: an empty pointer would make the group the item.
    if groups.is_some() && items.is_empty() {
        return invalid(
            items_loc,
            "with `groups`, `items` is a pointer inside one group and must name a field of the group",
        );
    }
    let keep_loc = o.at("keep");
    let keep_value = o.raw("keep");
    // The ID is a field of each item, or the key of each member of an object, or several of those
    // joined ("A list over a map's members" in `docs/13`).
    let id_loc = o.at("id");
    let id = match o.map.get("id") {
        Some(Value::String(text)) if text == KEY_ID => {
            o.raw("id");
            ListId::key()
        }
        Some(Value::Array(parts)) => {
            let parts = parts.clone();
            o.raw("id");
            parse_id_parts(&parts, &id_loc)?
        }
        _ => ListId::pointer(o.required_pointer("id")?),
    };
    let page_value = o.raw("page");
    let where_loc = o.at("where");
    let where_value = o.raw("where");
    let except_loc = o.at("except");
    let except_value = o.raw("except");
    let scope_loc = o.at("scope");
    let scope_value = o.raw("scope");
    let confirm_loc = o.at("confirm-empty");
    let confirm_value = o.raw("confirm-empty");
    o.finish()?;
    let confirm_empty = confirm_value
        .map(|value| parse_confirm_empty(value, &confirm_loc))
        .transpose()?;
    if let Some(confirm) = &confirm_empty
        && confirm.at.iter().any(|pointer| *pointer != items)
    {
        return invalid(
            join(&confirm_loc, "at"),
            "a list's `confirm-empty` is read at the list's `items` pointer: the list is empty when it yields no item",
        );
    }
    let scope = scope_value
        .map(|v| parse_scope(v, &scope_loc))
        .transpose()?;
    if let Some(scope) = &scope {
        if groups.is_some() {
            return invalid(
                scope_loc,
                "`scope` and `groups` cannot be used together: a list made for each value has no groups in its response",
            );
        }
        if let Some((name, _)) = params.iter().find(|(name, _)| *name == scope.param) {
            return invalid(
                join(&params_loc, name),
                "the parameter is the scope's: `scope` gives it a value for each call, so `params` does not",
            );
        }
    }
    let filters = match where_value {
        None => Vec::new(),
        Some(v) => parse_where(v, &where_loc)?,
    };
    let except = match except_value {
        None => Vec::new(),
        Some(v) => parse_where(v, &except_loc)?,
    };
    // Three forms of `page`: a cursor (`param`, `next`), an offset with the total the response gives (`offset`,
    // `size`, `total`), or one page of a size (`size` alone).
    let (page, offset, one_page) = match page_value {
        None => (None, None, None),
        Some(v) if v.get("offset").is_some() || v.get("total").is_some() => {
            let mut p = Obj::new(v, "list.page")?;
            let size_loc = p.at("size");
            let param = p.required_string("offset")?;
            let size_param = p.required_string("size")?;
            let total_loc = p.at("total");
            let total = p.required_pointer("total")?;
            p.finish()?;
            if total.is_empty() {
                return invalid(
                    total_loc,
                    "the total is a value inside the response, so its pointer names a member",
                );
            }
            if param == size_param {
                return invalid(
                    size_loc,
                    "the page size and the offset are two request parameters",
                );
            }
            if groups.is_some() {
                return invalid(
                    "list.page".to_owned(),
                    "an offset is counted in rows, and a list in groups has rows in more than one place: `page` as an offset cannot be used with `groups`",
                );
            }
            let size = page_size(&params, &params_loc, &size_param, &size_loc)?;
            if params.iter().any(|(name, _)| *name == param) {
                return invalid(
                    join(&params_loc, &param),
                    "the parameter is the offset's: each call after the first sets it, so `params` does not",
                );
            }
            if scope
                .as_ref()
                .is_some_and(|scope| scope.param == param || scope.param == size_param)
            {
                return invalid(
                    size_loc,
                    "the scope's parameter is not the offset or the page size",
                );
            }
            (
                None,
                Some(OffsetPage {
                    param,
                    size_param,
                    size,
                    total,
                }),
                None,
            )
        }
        Some(v)
            if v.get("size").is_some() && v.get("param").is_none() && v.get("next").is_none() =>
        {
            let mut p = Obj::new(v, "list.page")?;
            let size_loc = p.at("size");
            let size_param = p.required_string("size")?;
            p.finish()?;
            if groups.is_some() {
                return invalid(
                    "list.page".to_owned(),
                    "a list in groups has rows in more than one place: `page` as a size cannot be used with `groups`",
                );
            }
            let size = page_size(&params, &params_loc, &size_param, &size_loc)?;
            (None, None, Some(OnePage { size_param, size }))
        }
        Some(v) => {
            let mut p = Obj::new(v, "list.page")?;
            let param = p.required_string("param")?;
            let next = p.required_pointer("next")?;
            p.finish()?;
            (Some(PageDef { param, next }), None, None)
        }
    };
    let keep = match keep_value {
        None => Vec::new(),
        Some(value) => parse_keep(value, &keep_loc, groups.is_some())?,
    };
    // The key of a member is kept only where the items are members.
    if let Some((name, _)) = keep.iter().find(|(_, pointer)| pointer == KEY_ID)
        && !id.uses_key()
    {
        return invalid(
            join(&keep_loc, name),
            "`$key` keeps the key of the member an item is, and the items are members only when `id` uses `$key`",
        );
    }
    Ok(ListDef {
        op,
        params,
        anonymous,
        groups,
        items,
        keep,
        id,
        page,
        offset,
        one_page,
        filters,
        except,
        scope,
        // The definition sets it from its top-level `id`, which the list does not know.
        pieces: false,
        confirm_empty,
    })
}

/// The page size a list asks for, the whole number of one or more that `params` gives the parameter `size_param`
/// names: a page with as many rows as that is not known to be the last, so rollout must know the number.
fn page_size(
    params: &[(String, ParamValue)],
    params_loc: &str,
    size_param: &str,
    size_loc: &str,
) -> Parsed<u64> {
    match params.iter().find(|(name, _)| name == size_param) {
        Some((_, ParamValue::Literal(Value::Number(n)))) => match n.as_u64() {
            Some(size) if size >= 1 => Ok(size),
            _ => invalid(
                join(params_loc, size_param),
                "the page size is a whole number of one or more",
            ),
        },
        _ => invalid(
            size_loc.to_owned(),
            "`size` names a parameter of the list that `params` gives a whole number: a page with as many rows as that may not be the last, so rollout must know it",
        ),
    }
}

/// `list.scope`: `{ param: tableId, property: table }` ("A list made for each value" in `docs/13`).
fn parse_scope(value: &Value, loc: &str) -> Parsed<ScopeDef> {
    let mut o = Obj::new(value, loc)?;
    let param = o.required_string("param")?;
    let property_loc = o.at("property");
    let property = o.required_string("property")?;
    let of_parent = o.boolean("of-parent")?.unwrap_or(false);
    o.finish()?;
    if !valid_context_name(&property) {
        return invalid(
            property_loc,
            "the property a list is made for has letters, digits, `_` and `-`, and starts with a letter: each item keeps its value as a member of that name",
        );
    }
    Ok(ScopeDef {
        param,
        property,
        uuid: false,
        of_parent,
    })
}

/// `observed`: `{ sort: /createTime, show: 5, pages: 3, newest-first: true, on-request: true }` ("A kind that is only observed" in `docs/13`).
fn parse_observed(value: &Value) -> Parsed<ObservedDef> {
    let mut o = Obj::new(value, "observed")?;
    let sort = o.pointer("sort")?;
    let show_loc = o.at("show");
    let show = match o.raw("show") {
        Some(Value::Number(number)) => match number.as_u64() {
            Some(n) if n >= 1 => n as usize,
            _ => {
                return invalid(show_loc, "expected a whole number of one or more");
            }
        },
        Some(other) => {
            return invalid(
                show_loc,
                format!("expected a whole number, found {}", describe(other)),
            );
        }
        None => return invalid(show_loc, "required key is missing"),
    };
    let pages_loc = o.at("pages");
    let pages = match o.raw("pages") {
        Some(Value::Number(number)) => match number.as_u64() {
            Some(n) if n >= 1 => n as usize,
            _ => {
                return invalid(pages_loc, "expected a whole number of one or more");
            }
        },
        Some(other) => {
            return invalid(
                pages_loc,
                format!("expected a whole number, found {}", describe(other)),
            );
        }
        None => DEFAULT_OBSERVED_PAGES,
    };
    let newest_first = o.boolean("newest-first")?.unwrap_or(false);
    let on_request = o.boolean("on-request")?.unwrap_or(false);
    o.finish()?;
    Ok(ObservedDef {
        sort,
        show,
        pages,
        newest_first,
        on_request,
    })
}

impl WriteGuard {
    /// The values that pass, as the hold's words give them: `draft`, or `ready or starting` for several.
    fn wanted(&self) -> String {
        self.is
            .iter()
            .map(|value| match value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join(" or ")
    }

    /// Why a call on an item is held, given what its `property` reads as, or `None` when the item meets
    /// the condition. A value that is another one, and a value that cannot be read, both hold the call:
    /// rollout writes only what it can judge (read before write). A value that is not set holds it too,
    /// unless the condition says an unset value passes.
    pub fn hold_reason(&self, observed: &crate::observe::Observed) -> Option<String> {
        use crate::observe::Observed;
        let wanted = self.wanted();
        match observed {
            Observed::Known(value)
                if self
                    .is
                    .iter()
                    .any(|allowed| crate::desired::value_eq(value, allowed)) =>
            {
                None
            }
            Observed::Known(Value::Null) | Observed::Absent if self.unset_passes => None,
            // A sentence that says `{found}` is the whole hold, worded as the call it holds ("rollout starts an
            // experiment only from a draft, and this one is completed: ..."): the guard's own words come first
            // only for a sentence that does not.
            Observed::Known(Value::Null) | Observed::Absent if self.speaks_for_itself() => {
                Some(format!("held: {}", self.said("not set on Roblox")))
            }
            Observed::Known(Value::Null) | Observed::Absent => Some(format!(
                "held: {} is not set on Roblox, and rollout writes only while it is {wanted}: {}",
                self.property, self.text
            )),
            Observed::Known(value) => {
                let found = match value {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                };
                if self.speaks_for_itself() {
                    return Some(format!("held: {}", self.said(&found)));
                }
                Some(format!(
                    "held: {} is {found}, and rollout writes only while it is {wanted}: {}",
                    self.property, self.text
                ))
            }
            Observed::Unknown => Some(format!(
                "held: {} could not be read, so rollout cannot tell whether it is {wanted}, and it writes nothing it cannot judge: {}",
                self.property,
                self.said("unreadable")
            )),
        }
    }

    /// Whether the sentence says where the value read goes in it (`{found}`).
    fn speaks_for_itself(&self) -> bool {
        self.text.contains(FOUND)
    }

    /// The sentence, with the value read put where it says `{found}`.
    fn said(&self, found: &str) -> String {
        self.text.replace(FOUND, found)
    }
}

/// Where a condition's sentence says the value the property was read as goes.
const FOUND: &str = "{found}";

/// What is wrong with the braces of a condition's sentence: `{found}` is the one place it may name, and a brace that
/// is not part of it would be shown as it stands.
pub(crate) fn placeholder_problem(text: &str) -> Option<String> {
    let stripped = text.replace(FOUND, "");
    if stripped.contains('{') || stripped.contains('}') {
        return Some(
            "a sentence may use `{found}` for the value Roblox has, and no other brace".to_owned(),
        );
    }
    None
}

impl GoneWhen {
    /// Whether what the property reads as says the item is gone.
    pub fn says_gone(&self, observed: &crate::observe::Observed) -> bool {
        matches!(observed, crate::observe::Observed::Known(value) if crate::desired::value_eq(value, &self.is))
    }

    /// The sentence the plan gives for an item that reads as gone.
    pub fn reason(&self) -> String {
        let found = match &self.is {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        format!("{} reads {found}", self.property)
    }
}

/// One condition of `only-when`: `{ property: state, is: draft, text: "..." }`, with `is` a value or a list of
/// values, and `unset-passes: true` for a condition an unset value meets ("A write that waits for the item's
/// state" in `docs/13`). Each value goes through the check the project's own values do, so a value the property
/// cannot have is refused here, with the property's own message.
fn parse_condition(
    value: &Value,
    properties: &[(String, PropertyDef)],
    loc: &str,
) -> Parsed<WriteGuard> {
    let mut o = Obj::new(value, loc)?;
    let property = o.required_string("property")?;
    let is_loc = o.at("is");
    let is = o.raw("is").cloned();
    let unset_passes = o.boolean("unset-passes")?.unwrap_or(false);
    let text_loc = o.at("text");
    let text = o.required_string("text")?;
    o.finish()?;
    if text.trim().is_empty() {
        return invalid(text_loc, "the sentence that says why is empty");
    }
    if let Some(message) = placeholder_problem(&text) {
        return invalid(text_loc, message);
    }
    let Some(is) = is else {
        return invalid(is_loc, "required key is missing");
    };
    let Some((_, def)) = properties.iter().find(|(name, _)| *name == property) else {
        return invalid(
            join(loc, "property"),
            format!("there is no property `{property}`"),
        );
    };
    let listed: Vec<&Value> = match &is {
        Value::Array(items) if items.is_empty() => {
            return invalid(is_loc, "a condition needs a value, and the list is empty");
        }
        Value::Array(items) => items.iter().collect(),
        single => vec![single],
    };
    let mut allowed: Vec<Value> = Vec::new();
    for item in listed {
        match normalize_observed(&property, def, item) {
            Ok(Value::Null) => {
                return invalid(is_loc, "a guard needs a value, and `null` is none");
            }
            Ok(canonical) => {
                if !allowed.contains(&canonical) {
                    allowed.push(canonical);
                }
            }
            Err(message) => return invalid(is_loc, message),
        }
    }
    Ok(WriteGuard {
        property,
        is: allowed,
        unset_passes,
        text,
    })
}

/// `only-when`: one condition as a mapping, or a list of conditions that must all be met.
fn parse_only_when(value: &Value, properties: &[(String, PropertyDef)]) -> Parsed<Vec<WriteGuard>> {
    parse_only_when_at(value, properties, "only-when")
}

/// `only-when` of the kind, or of one update target (`update.<target>.only-when`): `loc` is where it stands.
fn parse_only_when_at(
    value: &Value,
    properties: &[(String, PropertyDef)],
    loc: &str,
) -> Parsed<Vec<WriteGuard>> {
    match value {
        Value::Array(items) if items.is_empty() => {
            invalid(loc, "a guard needs a condition, and the list is empty")
        }
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(index, item)| parse_condition(item, properties, &format!("{loc}[{index}]")))
            .collect(),
        single => Ok(vec![parse_condition(single, properties, loc)?]),
    }
}

/// The `only-when` of each update target that has one, parsed once the kind's properties are known.
fn parse_target_guards(
    update_value: Option<&Value>,
    update: &mut [(String, crate::writes::TargetDef)],
    properties: &[(String, PropertyDef)],
) -> Parsed<()> {
    let Some(Value::Object(targets)) = update_value else {
        return Ok(());
    };
    for (name, target) in targets {
        let Some(raw) = target.get("only-when") else {
            continue;
        };
        let guards = parse_only_when_at(raw, properties, &format!("update.{name}.only-when"))?;
        if let Some((_, call)) = update.iter_mut().find(|(n, _)| n == name) {
            call.only_when = guards;
        }
    }
    Ok(())
}

/// `create.starts-as`, parsed once the kind's properties are known: a mapping from a property of the kind to the value a
/// new item reads as for it ("What a new item reads as" in `docs/13`). Each property is one the kind reads (a new item's
/// read is what the value stands for), not a file or a sealed value, and each value goes through the check the project's
/// own values do.
fn parse_starts_as(
    create_value: Option<&Value>,
    create: Option<&mut crate::writes::TargetDef>,
    properties: &[(String, PropertyDef)],
) -> Parsed<()> {
    let (Some(Value::Object(target)), Some(create)) = (create_value, create) else {
        return Ok(());
    };
    let Some(raw) = target.get("starts-as") else {
        return Ok(());
    };
    let loc = "create.starts-as";
    let Value::Object(map) = raw else {
        return invalid(loc, format!("expected a mapping, found {}", describe(raw)));
    };
    if map.is_empty() {
        return invalid(loc, "needs a property, and the mapping is empty");
    }
    let mut out: Vec<(String, Value)> = Vec::new();
    for (name, value) in map {
        let here = join(loc, name);
        let Some((_, def)) = properties.iter().find(|(n, _)| n == name) else {
            return invalid(here, format!("there is no property `{name}`"));
        };
        if def.read.is_empty()
            || matches!(
                def.kind,
                PropertyKind::File { .. } | PropertyKind::Sealed { .. }
            )
        {
            return invalid(
                here,
                format!(
                    "`{name}` has no `read`, or is a file or a sealed value: a new item reads as a value only for a property Roblox reports"
                ),
            );
        }
        match normalize_desired(name, def, value) {
            Ok(Value::Null) => return invalid(here, "a value is needed, and `null` is none"),
            Ok(canonical) => out.push((name.clone(), canonical)),
            Err(message) => return invalid(here, message),
        }
    }
    create.starts_as = out;
    Ok(())
}

/// What is wrong with the properties that are values for another property's call (`input-for`, "A value for the
/// call another property chooses" in `docs/13`): the property they are for chooses a call with `write-when`, each
/// call the value is written to is one of those, and a `translate` reads a property of the kind that holds a list.
fn check_inputs(
    properties: &[(String, PropertyDef)],
    update: &[(String, crate::writes::TargetDef)],
) -> Parsed<()> {
    for (name, property) in properties {
        let Some(owner) = &property.input_for else {
            continue;
        };
        let here = format!("properties.{name}.input-for");
        let Some((_, chooser)) = properties.iter().find(|(n, _)| n == owner) else {
            return invalid(here, format!("there is no property `{owner}`"));
        };
        if chooser.write_when.is_empty() {
            return invalid(
                here,
                format!(
                    "`{owner}` chooses no call with `write-when`, so there is no call for this value"
                ),
            );
        }
        if chooser.input_for.is_some() {
            return invalid(
                here,
                format!("`{owner}` is itself a value for another call"),
            );
        }
        for reference in &property.write {
            let chosen = chooser
                .write_when
                .iter()
                .any(|(_, r)| r.target == reference.target && r.pointer.is_empty());
            if !chosen {
                return invalid(
                    format!("properties.{name}.write"),
                    format!(
                        "`{}` is not a call that `{owner}` chooses by name in `write-when`: a value for a call is written only into one",
                        reference.target
                    ),
                );
            }
            let json = update
                .iter()
                .any(|(n, t)| *n == reference.target && t.body == crate::writes::BodyKind::Json);
            if !json {
                return invalid(
                    format!("properties.{name}.write"),
                    format!(
                        "`{}` has no `body: json` for the value to go in",
                        reference.target
                    ),
                );
            }
        }
        if property.held_when_changed.is_some() && property.read.is_empty() {
            return invalid(
                format!("properties.{name}.held-when-changed"),
                "`held-when-changed` compares the project's value with what Roblox has, so the property needs a `read`",
            );
        }
        if property.when_left_out.is_some() && !property.optional {
            return invalid(
                format!("properties.{name}.when-left-out"),
                "`when-left-out` says what the call does without the value, so the value is `optional: true`",
            );
        }
        if let Some(translate) = &property.translate {
            if let Some(publishes) = &translate.publishes {
                for (key, pointer) in [("key", &publishes.key), ("value", &publishes.value)] {
                    if pointer.is_empty() || pointer_problem(pointer, false).is_some() {
                        return invalid(
                            format!("properties.{name}.translate.publishes.{key}"),
                            "a pointer here must name a field",
                        );
                    }
                }
            }
            for from_name in &translate.from {
                let there = properties
                    .iter()
                    .find(|(n, _)| n == from_name)
                    .map(|(_, p)| p);
                match there {
                    None => {
                        return invalid(
                            format!("properties.{name}.translate.from"),
                            format!("there is no property `{from_name}`"),
                        );
                    }
                    Some(from)
                        if from.read.is_empty() || !matches!(from.kind, PropertyKind::Json) =>
                    {
                        return invalid(
                            format!("properties.{name}.translate.from"),
                            format!(
                                "`{from_name}` must be a `json` property with a `read`: its live value is the list the label is looked up in"
                            ),
                        );
                    }
                    Some(_) => {}
                }
            }
        }
    }
    Ok(())
}

/// A text or a list of texts, as `blocked-by` takes them (`is: EXPERIMENT_STATE_RUNNING`).
fn texts_of(value: Option<&Value>, loc: &str) -> Parsed<Vec<String>> {
    let items: Vec<&Value> = match value {
        None => return invalid(loc, "required key is missing"),
        Some(Value::Array(items)) => items.iter().collect(),
        Some(single) => vec![single],
    };
    if items.is_empty() {
        return invalid(loc, "needs a value, and the list is empty");
    }
    items
        .into_iter()
        .map(|item| match item {
            Value::String(text) if !text.is_empty() => Ok(text.clone()),
            other => invalid(loc, format!("expected text, found {}", describe(other))),
        })
        .collect()
}

/// `blocked-by` ("A write that is refused while another item runs" in `docs/13`). The other kind is the project's, so
/// what is checked here is this definition's own half: the property is a map it reads, the two calls are different
/// update targets, the partial one carries the property and not as a whole call, and the draft is a source it reads.
fn parse_blocked_by(
    value: &Value,
    properties: &[(String, PropertyDef)],
    update: &[(String, TargetDef)],
    read: &[(String, SourceDef)],
) -> Parsed<BlockedBy> {
    let mut o = Obj::new(value, "blocked-by")?;
    let kind = o.required_string("kind")?;
    let repositories_loc = o.at("repositories");
    let repositories = texts_of(o.raw("repositories"), &repositories_loc)?;
    let running_loc = o.at("running");
    let running_value = o.raw("running");
    let uses_loc = o.at("uses");
    let uses_value = o.raw("uses");
    let property_loc = o.at("property");
    let property = o.required_string("property")?;
    let confirm_loc = o.at("confirm-empty-after");
    let confirm_value = o.raw("confirm-empty-after");
    let call_loc = o.at("call");
    let call_value = o.raw("call");
    let draft_loc = o.at("draft");
    let draft_value = o.raw("draft");
    let freed_loc = o.at("freed-by");
    let freed_value = o.raw("freed-by");
    let kept_loc = o.at("kept");
    let kept_value = o.raw("kept");
    let text_loc = o.at("text");
    let text = o.required_string("text")?;
    let doubt = o.required_string("doubt")?;
    o.finish()?;
    if text.trim().is_empty() {
        return invalid(text_loc, "the sentence is empty");
    }
    let confirm_empty_after = match confirm_value {
        Some(Value::Number(number)) => match number.as_u64() {
            Some(n) if (1..=MAX_CONFIRM_EMPTY_AFTER).contains(&n) => n,
            _ => {
                return invalid(
                    confirm_loc,
                    format!(
                        "expected a whole number of seconds from 1 to {MAX_CONFIRM_EMPTY_AFTER}"
                    ),
                );
            }
        },
        Some(other) => {
            return invalid(
                confirm_loc,
                format!("expected a whole number, found {}", describe(other)),
            );
        }
        None => return invalid(confirm_loc, "required key is missing"),
    };
    fn need<'v>(value: Option<&'v Value>, loc: &str) -> Parsed<&'v Value> {
        value.map_or_else(|| invalid(loc.to_owned(), "required key is missing"), Ok)
    }
    let mut running = Obj::new(need(running_value, &running_loc)?, &running_loc)?;
    let running_at = running.required_pointer("at")?;
    let running_is_loc = running.at("is");
    let running_is = texts_of(running.raw("is"), &running_is_loc)?;
    running.finish()?;
    let mut uses = Obj::new(need(uses_value, &uses_loc)?, &uses_loc)?;
    let uses_from_loc = uses.at("from");
    let uses_from = texts_of(uses.raw("from"), &uses_from_loc)?;
    let uses_key = uses.required_pointer("key")?;
    uses.finish()?;
    let mut call = Obj::new(need(call_value, &call_loc)?, &call_loc)?;
    let whole = call.required_string("whole")?;
    let partial = call.required_string("partial")?;
    call.finish()?;
    let mut draft = Obj::new(need(draft_value, &draft_loc)?, &draft_loc)?;
    let draft_source = draft.required_string("source")?;
    let absent_loc = draft.at("absent-on");
    let absent_value = draft.raw("absent-on");
    let omit_loc = draft.at("omit-when-absent");
    let omit_value = draft.raw("omit-when-absent");
    let draft_against = draft.required_string("against")?;
    let compare_loc = draft.at("compare");
    let compare_value = draft.raw("compare");
    let draft_text = draft.required_string("text")?;
    draft.finish()?;
    let draft_absent_on = match absent_value {
        None => return invalid(absent_loc, "required key is missing"),
        Some(Value::Array(items)) if !items.is_empty() => items
            .iter()
            .map(
                |item| match item.as_u64().and_then(|n| u16::try_from(n).ok()) {
                    Some(status) if (400..600).contains(&status) => Ok(status),
                    _ => invalid(
                        absent_loc.clone(),
                        format!("expected an HTTP error status such as 404, found {item}"),
                    ),
                },
            )
            .collect::<Parsed<Vec<u16>>>()?,
        Some(_) => return invalid(absent_loc, "expected a list of statuses, such as [404]"),
    };
    let draft_omit_when_absent = match omit_value {
        None => Vec::new(),
        Some(_) => texts_of(omit_value, &omit_loc)?,
    };
    let draft_compare = parse_draft_compare(compare_value, &compare_loc)?;
    let mut freed = Obj::new(need(freed_value, &freed_loc)?, &freed_loc)?;
    let freed_property = freed.required_string("property")?;
    let freed_is_loc = freed.at("is");
    let freed_is: Vec<Value> = texts_of(freed.raw("is"), &freed_is_loc)?
        .into_iter()
        .map(Value::String)
        .collect();
    freed.finish()?;
    let kept = kept_value
        .map(|value| parse_kept(value, &kept_loc))
        .transpose()?;
    for pointer in draft_omit_when_absent
        .iter()
        .chain([&running_at, &uses_key])
        .chain(
            draft_compare
                .iter()
                .flat_map(|c| [&c.draft, &c.published].into_iter().chain(c.each.as_ref())),
        )
    {
        if let Some(message) = pointer_problem(pointer, false) {
            return invalid(draft_loc, message);
        }
    }
    for compare in &draft_compare {
        if let Some(name) = &compare.property
            && !properties.iter().any(|(property, _)| property == name)
        {
            return invalid(
                join(&compare_loc, "property"),
                format!("there is no property `{name}`"),
            );
        }
    }
    match properties.iter().find(|(name, _)| *name == property) {
        Some((_, def)) if matches!(def.kind, PropertyKind::Json) && !def.read.is_empty() => {}
        _ => {
            return invalid(
                property_loc,
                format!("`{property}` must be a `json` property of the kind that reads a map"),
            );
        }
    }
    let target = |name: &str| update.iter().find(|(n, _)| n == name).map(|(_, t)| t);
    if whole == partial {
        return invalid(call_loc, "`whole` and `partial` name the same call");
    }
    for (key, name) in [("whole", &whole), ("partial", &partial)] {
        if target(name).is_none() {
            return invalid(
                join(&call_loc, key),
                format!("`{name}` is not an update target"),
            );
        }
    }
    if target(&partial).is_some_and(|t| t.whole) {
        return invalid(
            join(&call_loc, "partial"),
            "the partial call is not `whole`: it carries only the entries that change",
        );
    }
    if !properties
        .iter()
        .any(|(name, def)| *name == property && def.write.iter().any(|w| w.target == partial))
    {
        return invalid(
            join(&call_loc, "partial"),
            format!(
                "`{property}` is not written to `{partial}`: the partial call would carry nothing"
            ),
        );
    }
    for (key, name) in [("source", &draft_source), ("against", &draft_against)] {
        if !read.iter().any(|(source, _)| source == name) {
            return invalid(
                join(&draft_loc, key),
                format!("there is no source `{name}` under `read`"),
            );
        }
    }
    Ok(BlockedBy {
        kind,
        repositories,
        running_at,
        running_is,
        uses_from,
        uses_key,
        property,
        whole,
        partial,
        draft_source,
        draft_text,
        draft_absent_on,
        draft_omit_when_absent,
        draft_against,
        draft_compare,
        freed_property,
        freed_is,
        kept,
        confirm_empty_after,
        text,
        doubt,
    })
}

/// The most seconds `blocked-by.confirm-empty-after` may ask a whole call to wait: a longer wait would outlast the lock's
/// lease for no gain.
const MAX_CONFIRM_EMPTY_AFTER: u64 = 60;

/// `blocked-by.kept`: `{ completed: { at, is }, baseline, value, text }` ("A winner a completion rolled out" in `docs/13`).
fn parse_kept(value: &Value, loc: &str) -> Parsed<KeptWinner> {
    let mut o = Obj::new(value, loc)?;
    let completed_loc = o.at("completed");
    let completed_value = o.raw("completed");
    let baseline_loc = o.at("baseline");
    let baseline = o.required_pointer("baseline")?;
    let value_loc = o.at("value");
    let entry_value = o.required_pointer("value")?;
    let text_loc = o.at("text");
    let text = o.required_string("text")?;
    o.finish()?;
    let Some(completed_value) = completed_value else {
        return invalid(completed_loc, "required key is missing");
    };
    let mut completed = Obj::new(completed_value, &completed_loc)?;
    let completed_at = completed.required_pointer("at")?;
    let is_loc = completed.at("is");
    let completed_is = texts_of(completed.raw("is"), &is_loc)?;
    completed.finish()?;
    for (here, pointer) in [
        (&join(&completed_loc, "at"), &completed_at),
        (&baseline_loc, &baseline),
        (&value_loc, &entry_value),
    ] {
        if let Some(message) = pointer_problem(pointer, false) {
            return invalid(here.clone(), message);
        }
        if pointer.is_empty() {
            return invalid(here.clone(), "a pointer here must name a field");
        }
    }
    if text.trim().is_empty() {
        return invalid(text_loc, "the sentence is empty");
    }
    Ok(KeptWinner {
        completed_at,
        completed_is,
        baseline,
        value: entry_value,
        text,
    })
}

/// `blocked-by.draft.compare`: a list of `{ draft, published, each?, property? }`.
fn parse_draft_compare(value: Option<&Value>, loc: &str) -> Parsed<Vec<DraftCompare>> {
    let Some(Value::Array(items)) = value else {
        return invalid(
            loc.to_owned(),
            "expected a list of what the draft is compared by",
        );
    };
    if items.is_empty() {
        return invalid(loc.to_owned(), "needs a value, and the list is empty");
    }
    let mut out = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let here = format!("{loc}[{index}]");
        let mut o = Obj::new(item, &here)?;
        let draft = o.required_pointer("draft")?;
        let published = o.required_pointer("published")?;
        let each = o.pointer("each")?;
        let property = o.string("property")?;
        o.finish()?;
        out.push(DraftCompare {
            draft,
            published,
            each,
            property,
        });
    }
    Ok(out)
}

/// `gone-when`: `{ property: state, is: deleted }`. `is` goes through the check the project's own values do.
fn parse_gone_when(value: &Value, properties: &[(String, PropertyDef)]) -> Parsed<GoneWhen> {
    let mut o = Obj::new(value, "gone-when")?;
    let property = o.required_string("property")?;
    let is_loc = o.at("is");
    let is = o.raw("is").cloned();
    o.finish()?;
    let Some(is) = is else {
        return invalid(is_loc, "required key is missing");
    };
    let Some((_, def)) = properties.iter().find(|(name, _)| *name == property) else {
        return invalid(
            "gone-when.property",
            format!("there is no property `{property}`"),
        );
    };
    let is = match normalize_desired(&property, def, &is) {
        Ok(Value::Null) => return invalid(is_loc, "`null` is none, not a value that says gone"),
        Ok(canonical) => canonical,
        Err(message) => return invalid(is_loc, message),
    };
    Ok(GoneWhen { property, is })
}

/// What is wrong with the property a condition of `only-when` or `gone-when` names: the kind reads it from a
/// source (not from `item`, the list's row, which the call's own read does not see), and it is not a file or a
/// sealed value, which is never compared.
fn guard_property_problems(
    definition: &Definition,
    property: &str,
    location: &str,
    say: &mut impl FnMut(&str, String),
) {
    match definition.property(property) {
        None => say(location, format!("there is no property `{property}`")),
        Some(found) => {
            if found.read.is_empty() || matches!(found.kind, PropertyKind::Flags { .. }) {
                say(
                    location,
                    format!("`{property}` has no `read`: a guard is the value Roblox has now"),
                );
            } else if found.read.iter().any(|read| read.source == "item") {
                say(
                    location,
                    format!(
                        "`{property}` is read from `item`, the list's row, and a guard is read again before the call: read it from a source"
                    ),
                );
            }
            if matches!(
                found.kind,
                PropertyKind::File { .. } | PropertyKind::Sealed { .. }
            ) {
                say(
                    location,
                    format!("`{property}` is a file or a sealed value, which is never compared"),
                );
            }
        }
    }
}

/// What is wrong with a kind that says `only-when` or `gone-when`: the property is one the kind reads (not from a
/// list row, which the call's own read does not see), the kind has something to hold, and no property
/// replaces an item, since the old item of a replacement is removed without a read of its state.
pub(crate) fn write_guard_problems(definition: &Definition) -> Vec<CreateIdProblem> {
    let mut out = Vec::new();
    let mut say = |location: &str, message: String| {
        out.push(CreateIdProblem {
            location: location.to_owned(),
            message,
        });
    };
    let several = definition.only_when.len() > 1;
    for (index, guard) in definition.only_when.iter().enumerate() {
        let location = if several {
            format!("only-when[{index}].property")
        } else {
            "only-when.property".to_owned()
        };
        guard_property_problems(definition, &guard.property, &location, &mut say);
        if let Some(message) = placeholder_problem(&guard.text) {
            say(&location.replace(".property", ".text"), message);
        }
    }
    for (target, call) in &definition.update {
        let several = call.only_when.len() > 1;
        for (index, guard) in call.only_when.iter().enumerate() {
            let location = if several {
                format!("update.{target}.only-when[{index}].property")
            } else {
                format!("update.{target}.only-when.property")
            };
            guard_property_problems(definition, &guard.property, &location, &mut say);
            if let Some(message) = placeholder_problem(&guard.text) {
                say(&location.replace(".property", ".text"), message);
            }
        }
    }
    if let Some(gone) = &definition.gone_when {
        guard_property_problems(definition, &gone.property, "gone-when.property", &mut say);
    }
    if let Some(forget) = &definition.forget_when {
        guard_property_problems(
            definition,
            &forget.property,
            "forget-when.property",
            &mut say,
        );
        if forget.is.is_empty() {
            say("forget-when.is", "a condition needs a value".to_owned());
        }
        if forget.text.trim().is_empty() {
            say(
                "forget-when.text",
                "the sentence that says why is empty".to_owned(),
            );
        }
        if definition.remove == RemoveDef::None {
            say(
                "forget-when",
                "the kind has no `remove` call, so there is no removal for the condition to turn into a forgetting".to_owned(),
            );
        }
    }
    for (name, property) in &definition.properties {
        if property.moves_on.is_empty() {
            continue;
        }
        let here = format!("properties.{name}.moves-on");
        if property.read.is_empty() {
            say(
                &here,
                "`moves-on` is the order Roblox moves a value through, so the property needs a `read`"
                    .to_owned(),
            );
        }
        let mut seen: Vec<&Value> = Vec::new();
        for value in property.moves_on.iter().flatten() {
            if seen.contains(&value) {
                say(&here, format!("{value} is in the order twice"));
            }
            seen.push(value);
            if !matches!(normalize_observed(name, property, value), Ok(ref v) if v == value) {
                say(
                    &here,
                    format!("{value} is not a value the property can have"),
                );
            }
        }
        if property.moves_on.len() < 2 {
            say(&here, "an order needs two steps at least".to_owned());
        }
    }
    if !definition.only_when.is_empty()
        && definition.update.is_empty()
        && matches!(definition.remove, RemoveDef::None)
    {
        say(
            "only-when",
            "the kind has no `update` and no `remove`, so there is no call for the guard to hold"
                .to_owned(),
        );
    }
    let target_guarded = definition
        .update
        .iter()
        .any(|(_, call)| !call.only_when.is_empty());
    if !definition.only_when.is_empty()
        || definition.gone_when.is_some()
        || definition.forget_when.is_some()
        || target_guarded
    {
        for (name, property) in &definition.properties {
            if property.recreate {
                say(
                    &format!("properties.{name}.recreate"),
                    "a kind with `only-when` or `gone-when` has no `recreate` property: a replacement removes the old item without reading its state".to_owned(),
                );
            }
        }
    }
    out
}

/// What is wrong with a kind that says `blocked-by` and writes in a way the guard does not see ("A kind whose writes
/// the guard sees" in `docs/13`): every update target is written by the blocked property (the entries the guard judges),
/// and a removal is never a call, which carries no entries to judge.
pub(crate) fn blocked_writes_problems(definition: &Definition) -> Vec<CreateIdProblem> {
    let mut out = Vec::new();
    let Some(blocked) = &definition.blocked_by else {
        return out;
    };
    if let Some(property) = definition.property(&blocked.property) {
        for (name, _) in &definition.update {
            let written = property
                .write
                .iter()
                .chain(property.write_when.iter().map(|(_, write)| write))
                .chain(property.flag_writes.iter().map(|(_, write)| write))
                .any(|write| write.target == *name);
            if !written {
                out.push(CreateIdProblem {
                    location: format!("update.{name}"),
                    message: format!(
                        "the kind has `blocked-by`, so every update target must be written by `{}`, whose entries the guard judges before the call; `{name}` is not, and a write the guard cannot see could change a repository it holds",
                        blocked.property
                    ),
                });
            }
        }
    }
    if matches!(definition.remove, RemoveDef::Call(_)) {
        out.push(CreateIdProblem {
            location: "remove".to_owned(),
            message: "the kind has `blocked-by`, so a `remove` that is a call is refused: it carries no entries for the guard to judge".to_owned(),
        });
    }
    out
}

/// What the contract check says of the properties that are values for another property's call
/// ([`check_inputs`]), for a definition built another way: loading says the first of these.
pub(crate) fn input_problems(definition: &Definition) -> Vec<CreateIdProblem> {
    match check_inputs(&definition.properties, &definition.update) {
        Ok(()) => Vec::new(),
        Err(DefinitionError::Invalid { location, message }) => {
            vec![CreateIdProblem { location, message }]
        }
        Err(DefinitionError::Yaml(message)) => vec![CreateIdProblem {
            location: "properties".to_owned(),
            message,
        }],
    }
}

/// What is wrong with a kind that says `observed` ("A kind that is only observed" in `docs/13`): it is a report
/// of what Roblox lists, so it has a `list` to read from and nothing that writes, and a value in it that a
/// project could set would be a way to write to what the report shows.
pub(crate) fn observed_problems(definition: &Definition) -> Vec<CreateIdProblem> {
    let mut out = Vec::new();
    let Some(observed) = &definition.observed else {
        return out;
    };
    let mut say = |location: &str, message: String| {
        out.push(CreateIdProblem {
            location: location.to_owned(),
            message,
        });
    };
    if definition.singleton {
        say("observed", "a singleton is not a list to report".to_owned());
    }
    if definition.list.is_none() {
        say(
            "observed",
            "a report is made of what the `list` returns, so the kind needs a `list`".to_owned(),
        );
    }
    // A report reads, and plan and import read it every time, so its list is a GET: an operation that writes
    // would be sent on every plan. The method is the first word of the operation, as every definition writes it.
    if let Some(list) = &definition.list
        && let Some(method) = list.op.split_whitespace().next()
        && !method.eq_ignore_ascii_case("GET")
        && ["POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"]
            .iter()
            .any(|known| method.eq_ignore_ascii_case(known))
    {
        say(
            "list.op",
            format!(
                "an observed kind's list is read by every plan and import, so it must be a GET, and `{}` is not: a call that changes something would be sent each time",
                list.op
            ),
        );
    }
    if let Some(list) = &definition.list
        && let Some(scope) = &list.scope
        && !scope.of_parent
    {
        say(
            "list.scope",
            "an observed kind is listed for each item of its parent, so a scope it has says `of-parent: true`: a value the project names would be a way to ask for a write".to_owned(),
        );
    }
    if definition.create.is_some() {
        say(
            "create",
            "an observed kind is never written, so it has no `create`".to_owned(),
        );
    }
    if !definition.update.is_empty() {
        say(
            "update",
            "an observed kind is never written, so it has no `update`".to_owned(),
        );
    }
    if !matches!(definition.remove, RemoveDef::None) {
        say(
            "remove",
            "an observed kind is never written, so it has no `remove` call".to_owned(),
        );
    }
    if definition.order.is_some() {
        say(
            "order",
            "an observed kind is never written, so it has no `order`".to_owned(),
        );
    }
    if definition.id_is_label() {
        say(
            "id",
            "an observed kind is not named by the project, so it has no `id: label`".to_owned(),
        );
    }
    for (name, property) in &definition.properties {
        let writes = !property.write.is_empty()
            || !property.write_when.is_empty()
            || !property.flag_writes.is_empty();
        if writes {
            say(
                &format!("properties.{name}.write"),
                "an observed kind is never written, so no property of it has a `write`".to_owned(),
            );
        } else if !property.read_only {
            say(
                &format!("properties.{name}.read-only"),
                "every property of an observed kind is `read-only: true`: nothing in the project may set one".to_owned(),
            );
        }
    }
    if let Some(sort) = &observed.sort
        && !sort.starts_with('/')
    {
        say("observed.sort", "a pointer starts with `/`".to_owned());
    }
    out
}

/// `list.keep`: what an item keeps of the group it sits in, as a mapping from the name the kept
/// member has in the item to the pointer, within the group, of its value ("A list in groups" in
/// `docs/13`).
fn parse_keep(value: &Value, loc: &str, in_groups: bool) -> Parsed<Vec<(String, String)>> {
    if !in_groups {
        return invalid(
            loc,
            "`keep` needs `groups`: it keeps fields of the group an item sits in",
        );
    }
    let Value::Object(map) = value else {
        return invalid(
            loc,
            format!("expected a mapping, found {}", describe(value)),
        );
    };
    if map.is_empty() {
        return invalid(loc, "needs at least one entry");
    }
    let mut out = Vec::new();
    for (name, pointer) in map {
        let here = join(loc, name);
        if !valid_context_name(name) {
            return invalid(
                here,
                "a kept name has letters, digits, `_` and `-`, and starts with a letter",
            );
        }
        let Value::String(pointer) = pointer else {
            return invalid(
                here,
                format!(
                    "expected a JSON pointer such as /languageCode, or `$key`, found {}",
                    describe(pointer)
                ),
            );
        };
        // The key of the member the item is, kept as a field of it ("A list over a map's members" in
        // `docs/13`). Whether the list has members is for `parse_list` to say, once it has the ID.
        if pointer == KEY_ID {
            out.push((name.clone(), pointer.clone()));
            continue;
        }
        if pointer.is_empty() {
            return invalid(here, "a pointer here must name a field of the group");
        }
        if let Some(message) = pointer_problem(pointer, false) {
            return invalid(here, message);
        }
        out.push((name.clone(), pointer.clone()));
    }
    Ok(out)
}

/// `list.id` written as a list: two or more pieces, each a pointer into the item or `$key`, at most one
/// of them `$key`. The ID is the pieces joined by `/` ("A list over a map's members" in `docs/13`).
fn parse_id_parts(parts: &[Value], loc: &str) -> Parsed<ListId> {
    if parts.len() < 2 {
        return invalid(
            loc,
            "an `id` written as a list joins two or more pieces; write one piece alone",
        );
    }
    let mut out: Vec<IdPart> = Vec::with_capacity(parts.len());
    for (index, part) in parts.iter().enumerate() {
        let here = format!("{loc}[{index}]");
        let Value::String(text) = part else {
            return invalid(
                here,
                format!(
                    "expected a JSON pointer such as /id, or `$key`, found {}",
                    describe(part)
                ),
            );
        };
        if text == KEY_ID {
            if out.contains(&IdPart::Key) {
                return invalid(
                    here,
                    "`$key` is the key of the member, and is one piece of an `id` at most",
                );
            }
            out.push(IdPart::Key);
            continue;
        }
        if let Some(message) = pointer_problem(text, false) {
            return invalid(here, message);
        }
        out.push(IdPart::Pointer(text.clone()));
    }
    match ListId::joined(out) {
        Some(id) => Ok(id),
        None => invalid(loc, "an `id` needs a piece"),
    }
}

/// `list.where` and `list.except`: a mapping from a pointer to a scalar or to `$context.<name>`.
fn parse_where(value: &Value, loc: &str) -> Parsed<Vec<(String, Value)>> {
    let Value::Object(map) = value else {
        return invalid(
            loc,
            format!("expected a mapping, found {}", describe(value)),
        );
    };
    if map.is_empty() {
        return invalid(loc, "needs at least one entry");
    }
    let mut out = Vec::new();
    for (pointer, wanted) in map {
        let here = join(loc, pointer);
        if pointer.is_empty() {
            return invalid(here, "a pointer here must name a field of the item");
        }
        if let Some(message) = pointer_problem(pointer, false) {
            return invalid(here, message);
        }
        if !matches!(wanted, Value::String(_) | Value::Number(_) | Value::Bool(_)) {
            return invalid(
                here,
                format!(
                    "expected text, a number or a boolean, found {}",
                    describe(wanted)
                ),
            );
        }
        if let Value::String(text) = wanted
            && text.starts_with('$')
            && !context_name(text).is_some_and(valid_context_name)
        {
            return invalid(
                here,
                format!("unknown expression `{text}`; only $context.<name> is accepted here"),
            );
        }
        out.push((pointer.clone(), wanted.clone()));
    }
    Ok(out)
}

/// The text a `list.where` comparison uses: a string by itself, a number by its plain decimal
/// text, a boolean as `true` or `false`. Anything else never matches.
fn filter_text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// The context value a filter value names, when it is `$context.<name>`.
pub(crate) fn context_name(wanted: &str) -> Option<&str> {
    wanted.strip_prefix("$context.")
}

/// The text one filter entry compares with: the constant as text, or the context value's text.
/// `Err` says which context value has no text, and why.
fn wanted_text(
    wanted: &Value,
    context: &[(String, Result<String, String>)],
) -> Result<Option<String>, String> {
    match wanted.as_str().and_then(context_name) {
        Some(name) => context_text(context, name).map(Some),
        None => Ok(filter_text(wanted)),
    }
}

/// Whether every context value the list's filters name has text. `Err` names the first that has
/// none, and why: a list whose filters cannot be resolved cannot be listed, and no item may be
/// taken to pass or fail.
pub fn list_filters_resolve(
    list: &ListDef,
    context: &[(String, Result<String, String>)],
) -> Result<(), String> {
    for (_, wanted) in list.filters.iter().chain(list.except.iter()) {
        wanted_text(wanted, context)?;
    }
    Ok(())
}

/// Whether a list item belongs to the kind: the field at every `where` pointer, read as text as a
/// selection step compares (`5` equals `"5"`, case matters), equals its value, and the field at no
/// `except` pointer does. A missing or null field matches neither, so it fails a `where` and passes
/// an `except`. A list with neither admits every item. `context` gives the text of a
/// `$context.<name>` value; `Err` when one that is named has none.
pub fn list_item_matches(
    list: &ListDef,
    item: &Value,
    context: &[(String, Result<String, String>)],
) -> Result<bool, String> {
    let equal = |pointer: &str, wanted: &Value| -> Result<bool, String> {
        // The value is resolved first, so that one that cannot be is an error however the item
        // looks.
        let wanted = wanted_text(wanted, context)?;
        let found = item.pointer(pointer).and_then(filter_text);
        Ok(found.is_some() && found == wanted)
    };
    let mut belongs = true;
    for (pointer, wanted) in &list.filters {
        belongs &= equal(pointer, wanted)?;
    }
    for (pointer, wanted) in &list.except {
        belongs &= !equal(pointer, wanted)?;
    }
    Ok(belongs)
}

/// Whether a filter of the list positively leaves the item out, which is more than [`list_item_matches`] saying it
/// does not belong: some `where` pointer holds a field that is there and reads as text (as a selection step compares
/// it) and differs from its value, or some `except` pointer holds one that is there, reads as text and equals its
/// value. An item that fails the filters only because a `where` field is missing, null or not text (an object, an
/// array) is of unknown membership: it may be an item of the kind whose fields Roblox renamed or garbled, so this says
/// `false` for it, and a reader that finds it has no usable ID must not take it for no row. An item that passes is
/// not left out either. `Err` as for [`list_item_matches`].
pub fn list_item_left_out(
    list: &ListDef,
    item: &Value,
    context: &[(String, Result<String, String>)],
) -> Result<bool, String> {
    let mut left_out = false;
    for (pointer, wanted) in &list.filters {
        let wanted = wanted_text(wanted, context)?;
        if let Some(found) = item.pointer(pointer).and_then(filter_text) {
            left_out |= Some(found) != wanted;
        }
    }
    for (pointer, wanted) in &list.except {
        let wanted = wanted_text(wanted, context)?;
        if let Some(found) = item.pointer(pointer).and_then(filter_text) {
            left_out |= Some(found) == wanted;
        }
    }
    Ok(left_out)
}

/// A value the project sets for a new item that the kind's list would leave out ("A create the
/// list would not show" in `docs/13`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unlisted {
    /// The property the project sets.
    pub property: String,
    /// What the project sets it to, as text, spelled as the list spells it (an enum by its wire
    /// value).
    pub value: String,
    /// The pointer, within an item, that the list's filter tests.
    pub pointer: String,
    /// The filter is `where`, which keeps only the items whose field equals the value, and not
    /// `except`, which leaves out the items whose field does.
    pub only: bool,
    /// The value the filter compares the field with, as text.
    pub wanted: String,
    /// The context value that value is, when it is one.
    pub context: Option<String>,
}

impl Unlisted {
    /// Why a create (or a replacement) of `address`, an item of `kind`, is not made.
    pub fn reason(&self, kind: &str, address: &str) -> String {
        let (filter, verdict) = if self.only {
            ("where", "does not keep")
        } else {
            ("except", "leaves out")
        };
        let wanted = match &self.context {
            Some(name) => format!("the context value `{name}`, {}", self.wanted),
            None => self.wanted.clone(),
        };
        format!(
            "{property} is {value}, which the list of this kind {verdict} ({filter} {pointer}: {wanted}), so the {kind} would never be listed and every run would create it again: set {address}.{property} to another value",
            property = self.property,
            value = self.value,
            pointer = self.pointer,
        )
    }
}

/// Each entry of the list's `where` and `except`: whether it is a `where`, its pointer and its
/// value.
fn list_filter_entries(list: &ListDef) -> impl Iterator<Item = (bool, &String, &Value)> {
    list.filters
        .iter()
        .map(|(pointer, wanted)| (true, pointer, wanted))
        .chain(
            list.except
                .iter()
                .map(|(pointer, wanted)| (false, pointer, wanted)),
        )
}

/// Whether the property reads the field of an item at `pointer` from the list.
fn reads_item_pointer(property: &PropertyDef, pointer: &str) -> bool {
    property
        .read
        .iter()
        .any(|reference| reference.source == "item" && reference.pointer == pointer)
}

/// Whether the kind's list tests, with `where` or `except`, a field the property `name` reads from the
/// item: an item the project makes with some value of it is not one the list would show ("A create
/// the list would not show" in `docs/13`).
pub fn filtered_by_list(definition: &Definition, name: &str) -> bool {
    let (Some(list), Some(property)) = (&definition.list, definition.property(name)) else {
        return false;
    };
    list_filter_entries(list).any(|(_, pointer, _)| reads_item_pointer(property, pointer))
}

/// Whether the project sets a property that reads a field the list's `where` or `except` tests.
/// When it does not, nothing the project sets can be one the list leaves out, and there is nothing
/// to read to find out.
pub fn filters_the_project_sets(definition: &Definition, desired: &[(String, Value)]) -> bool {
    let Some(list) = &definition.list else {
        return false;
    };
    list_filter_entries(list).any(|(_, pointer, _)| {
        definition.properties.iter().any(|(name, property)| {
            reads_item_pointer(property, pointer) && desired.iter().any(|(n, _)| n == name)
        })
    })
}

/// The values the project sets for a new item that the kind's list would leave out ("A create the
/// list would not show" in `docs/13`). A property whose `read` is a field of the item that the
/// list's `where` or `except` tests is held to it: an item made with such a value would not be an
/// item of the kind, rollout would never find it again, and every run would create it. A property
/// the project does not set, and one that reads another field, is not judged. `context` gives the
/// text of a `$context.<name>` value; `Err` when one a filter needs has none: nothing is guessed.
pub fn unlisted_values(
    definition: &Definition,
    desired: &[(String, Value)],
    context: &[(String, Result<String, String>)],
) -> Result<Vec<Unlisted>, String> {
    let Some(list) = &definition.list else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (only, pointer, wanted) in list_filter_entries(list) {
        for (name, property) in &definition.properties {
            if !reads_item_pointer(property, pointer) {
                continue;
            }
            let Some((_, value)) = desired.iter().find(|(n, _)| n == name) else {
                continue;
            };
            // The value is resolved first, so that one that cannot be is an error however the
            // project sets the property.
            let wanted_text = wanted_text(wanted, context)?;
            let Some(found) = filter_text(&crate::plan::wire_value(property, value)) else {
                continue;
            };
            let equal = Some(&found) == wanted_text.as_ref();
            // `where` keeps the items that are equal, and `except` leaves them out.
            if equal != only {
                out.push(Unlisted {
                    property: name.clone(),
                    value: found,
                    pointer: pointer.clone(),
                    only,
                    wanted: wanted_text.unwrap_or_default(),
                    context: wanted.as_str().and_then(context_name).map(str::to_owned),
                });
            }
        }
    }
    Ok(out)
}

/// `read.<source>.confirm-empty`: `{ at: [pointer, ...], after: seconds }` ("A read that answers empty" in `docs/13`).
fn parse_confirm_empty(value: &Value, loc: &str) -> Parsed<ConfirmEmpty> {
    let mut o = Obj::new(value, loc)?;
    let at_loc = o.at("at");
    let at_value = o.raw("at");
    let after_loc = o.at("after");
    let after_value = o.raw("after");
    o.finish()?;
    let items: Vec<&Value> = match at_value {
        None => return invalid(at_loc, "required key is missing"),
        Some(Value::Array(items)) => items.iter().collect(),
        Some(single) => vec![single],
    };
    if items.is_empty() {
        return invalid(at_loc, "needs a pointer, and the list is empty");
    }
    let mut at = Vec::new();
    for item in items {
        match item {
            Value::String(pointer) => {
                if let Some(message) = pointer_problem(pointer, false) {
                    return invalid(at_loc, message);
                }
                if pointer.is_empty() {
                    return invalid(at_loc, "a pointer here must name a field of the response");
                }
                at.push(pointer.clone());
            }
            other => {
                return invalid(
                    at_loc,
                    format!(
                        "expected a JSON pointer such as /entries, found {}",
                        describe(other)
                    ),
                );
            }
        }
    }
    let after = match after_value {
        Some(Value::Number(number)) => match number.as_u64() {
            Some(n) if (1..=MAX_CONFIRM_EMPTY_AFTER).contains(&n) => n,
            _ => {
                return invalid(
                    after_loc,
                    format!(
                        "expected a whole number of seconds from 1 to {MAX_CONFIRM_EMPTY_AFTER}"
                    ),
                );
            }
        },
        Some(other) => {
            return invalid(
                after_loc,
                format!("expected a whole number, found {}", describe(other)),
            );
        }
        None => return invalid(after_loc, "required key is missing"),
    };
    Ok(ConfirmEmpty { at, after })
}

/// `read.<source>.absent-only-if`: `{ op, params, items }` ("An item that is never gone" in `docs/13`).
fn parse_absent_only_if(value: &Value, loc: &str) -> Parsed<AbsentOnlyIf> {
    let mut o = Obj::new(value, loc)?;
    let op = o.required_string("op")?;
    let params_loc = o.at("params");
    let params = parse_params(o.raw("params"), &params_loc)?;
    let items_loc = o.at("items");
    let items = o.required_pointer("items")?;
    o.finish()?;
    if items.is_empty() {
        return invalid(
            items_loc,
            "a pointer here must name a field of the response",
        );
    }
    forbid_id(
        &items,
        &items_loc,
        "the response of this call holds no item with an ID",
    )?;
    Ok(AbsentOnlyIf { op, params, items })
}

fn parse_sources(value: &Value) -> Parsed<Vec<(String, SourceDef)>> {
    let Value::Object(map) = value else {
        return invalid(
            "read",
            format!("expected a mapping, found {}", describe(value)),
        );
    };
    let mut out = Vec::new();
    for (name, source) in map {
        let loc = join("read", name);
        if name == "item" {
            return invalid(loc, "`item` is built in and cannot be redefined");
        }
        let mut o = Obj::new(source, &loc)?;
        let op = o.required_string("op")?;
        let params = parse_params(o.raw("params"), &o.at("params"))?;
        let anonymous = o.boolean("anonymous")?.unwrap_or(false);
        let optional = o.boolean("optional")?.unwrap_or(false);
        let version_at = o.pointer("version-at")?;
        if version_at.as_deref().is_some_and(str::is_empty) {
            return invalid(
                o.at("version-at"),
                "a pointer here must name a field of the response",
            );
        }
        let confirm_loc = o.at("confirm-empty");
        let confirm_empty = o
            .raw("confirm-empty")
            .map(|value| parse_confirm_empty(value, &confirm_loc))
            .transpose()?;
        let absent_loc = o.at("absent-only-if");
        let absent_only_if = o
            .raw("absent-only-if")
            .map(|value| parse_absent_only_if(value, &absent_loc))
            .transpose()?;
        o.finish()?;
        out.push((
            name.clone(),
            SourceDef {
                op,
                params,
                anonymous,
                optional,
                version_at,
                confirm_empty,
                absent_only_if,
            },
        ));
    }
    Ok(out)
}

fn parse_properties(
    value: &Value,
    targets: &Targets<'_>,
    singleton: bool,
) -> Parsed<Vec<(String, PropertyDef)>> {
    let Value::Object(map) = value else {
        return invalid(
            "properties",
            format!("expected a mapping, found {}", describe(value)),
        );
    };
    let mut out = Vec::new();
    for (name, property) in map {
        let loc = join("properties", name);
        if name.is_empty() {
            return invalid(loc, "a property name must not be empty");
        }
        out.push((
            name.clone(),
            parse_property(property, (name, &loc), targets, singleton)?,
        ));
    }
    Ok(out)
}

/// `(name, loc)` is the property's name and where it is in the definition (`properties.<name>`).
fn parse_property(
    value: &Value,
    (name, loc): (&str, &str),
    targets: &Targets<'_>,
    singleton: bool,
) -> Parsed<PropertyDef> {
    let mut o = Obj::new(value, loc)?;
    let type_loc = o.at("type");
    let type_name = o.required_string("type")?;
    let read_loc = o.at("read");
    let read_value = o.raw("read");
    let default_key_loc = o.at("default");
    let default = o.raw("default").cloned();
    let read_only_loc = o.at("read-only");
    // `true`, or a sentence that says where the value is set instead, which also makes it read-only.
    let (read_only, read_only_note) = match o.raw("read-only") {
        None => (false, None),
        Some(Value::Bool(b)) => (*b, None),
        Some(Value::String(s)) if !s.is_empty() => (true, Some(s.clone())),
        Some(Value::String(_)) => return invalid(read_only_loc, "must not be empty"),
        Some(other) => {
            return invalid(
                read_only_loc,
                format!(
                    "expected true, false or a sentence saying where the value is set instead, found {}",
                    describe(other)
                ),
            );
        }
    };
    let undocumented = o.boolean("undocumented")?.unwrap_or(false);
    let omitted_loc = o.at("omitted-when-unset");
    let (omitted_when_unset, omitted_at) = match o.raw("omitted-when-unset") {
        None => (false, None),
        Some(Value::Bool(b)) => (*b, None),
        Some(Value::String(s)) => match pointer_problem_with(s, false, true) {
            None if !s.is_empty() => (false, Some(s.clone())),
            None => {
                return invalid(
                    omitted_loc,
                    "the field a pointer names must not be the whole response",
                );
            }
            Some(message) => return invalid(omitted_loc, message),
        },
        Some(other) => {
            return invalid(
                omitted_loc,
                format!(
                    "expected true, false or a JSON pointer such as /a/b, found {}",
                    describe(other)
                ),
            );
        }
    };
    let verified_loc = o.at("verified");
    let verified = match o.raw("verified") {
        None => Verified::Documented,
        Some(Value::String(s)) => match s.as_str() {
            "documented" => Verified::Documented,
            "probed" => Verified::Probed,
            "verified" => Verified::Verified,
            other => {
                return invalid(
                    verified_loc,
                    format!("expected documented, probed or verified, found \"{other}\""),
                );
            }
        },
        Some(other) => {
            return invalid(
                verified_loc,
                format!("expected text, found {}", describe(other)),
            );
        }
    };
    let write_loc = o.at("write");
    let write_value = o.raw("write");
    let write_when_loc = o.at("write-when");
    let write_when_value = o.raw("write-when");
    let unset_loc = o.at("unset");
    let unset = o.string("unset")?;
    let recreate_loc = o.at("recreate");
    let recreate = o.boolean("recreate")?.unwrap_or(false);
    let doubt_loc = o.at("doubt");
    let doubt = o.string("doubt")?;
    let caution_loc = o.at("caution");
    let caution = o.string("caution")?;
    let sent_with_loc = o.at("sent-with");
    let sent_with_value = o.raw("sent-with");
    let money_loc = o.at("money");
    let money = parse_money(o.raw("money"), &money_loc)?;
    let add_only_loc = o.at("add-only");
    let add_only = o.boolean("add-only")?.unwrap_or(false);
    let text_elements_loc = o.at("text-elements");
    let text_elements = o.boolean("text-elements")?.unwrap_or(false);
    let unset_is_loc = o.at("unset-is");
    let unset_is_value = o.raw("unset-is");
    let assigned_loc = o.at("assigned");
    let assigned_value = o.raw("assigned");
    let members_need_loc = o.at("members-need");
    let members_need_value = o.raw("members-need");
    let names_in_loc = o.at("names-in");
    let names_in_value = o.raw("names-in");
    let check_loc = o.at("check");
    let check_value = o.raw("check");
    let merge_loc = o.at("merge");
    let merge = o.boolean("merge")?.unwrap_or(false);
    let as_list_loc = o.at("as-list");
    let as_list_value = o.raw("as-list");
    let scheduled_loc = o.at("scheduled");
    let scheduled_value = o.raw("scheduled");
    let scheduled_at_loc = o.at("scheduled-at");
    let scheduled_at_value = o.raw("scheduled-at");
    let input_for_loc = o.at("input-for");
    let input_for = o.string("input-for")?;
    let optional_loc = o.at("optional");
    let optional = o.boolean("optional")?.unwrap_or(false);
    let translate_loc = o.at("translate");
    let translate_value = o.raw("translate");
    let when_left_out_loc = o.at("when-left-out");
    let when_left_out = o.string("when-left-out")?;
    let held_changed_loc = o.at("held-when-changed");
    let held_when_changed = o.string("held-when-changed")?;
    let moves_on_loc = o.at("moves-on");
    let moves_on_value = o.raw("moves-on");
    let refused_loc = o.at("refused-when");
    let refused_value = o.raw("refused-when");

    let mut flag_writes = Vec::new();
    let mut each: Option<String> = None;
    let kind = match type_name.as_str() {
        "string" => PropertyKind::String,
        "integer" => PropertyKind::Integer,
        "number" => PropertyKind::Number,
        "boolean" => PropertyKind::Boolean,
        "time" => PropertyKind::Time,
        "uuid" => PropertyKind::Uuid,
        "json" => {
            each = o.pointer("each")?;
            PropertyKind::Json
        }
        "sealed" => {
            let seal_loc = o.at("seal");
            let Some(seal) = o.raw("seal") else {
                return invalid(seal_loc, "required key is missing");
            };
            match parse_param_value_with(seal, &seal_loc, Expressions::default())? {
                seal @ ParamValue::Context(_) => PropertyKind::Sealed { seal },
                _ => {
                    return invalid(
                        seal_loc,
                        "expected the public key as `$context.<name>`: a sealed value is encrypted to a key that a context value reads",
                    );
                }
            }
        }
        "enum" => {
            let values_loc = o.at("values");
            let Some(values) = o.raw("values") else {
                return invalid(values_loc, "required key is missing");
            };
            PropertyKind::Enum {
                values: parse_enum_values(values, &values_loc)?,
            }
        }
        "flags" => {
            let members_loc = o.at("members");
            let Some(members) = o.raw("members") else {
                return invalid(members_loc, "required key is missing");
            };
            let (members, writes) = parse_members(members, &members_loc, targets, singleton)?;
            flag_writes = writes;
            PropertyKind::Flags { members }
        }
        "file" => {
            let extension = o.string("extension")?;
            let import_loc = o.at("import");
            let import = match o.raw("import") {
                None => Vec::new(),
                Some(v) => parse_imports(v, &import_loc, singleton)?,
            };
            let types_loc = o.at("content-types");
            let content_types = match o.raw("content-types") {
                None => Vec::new(),
                Some(v) => parse_content_types(v, &types_loc)?,
            };
            PropertyKind::File {
                extension,
                import,
                content_types,
            }
        }
        other => {
            return invalid(
                type_loc,
                format!(
                    "unknown type \"{other}\"; expected string, integer, number, boolean, time, enum, flags, file, json or sealed"
                ),
            );
        }
    };
    o.finish()?;

    let read = match read_value {
        None => Vec::new(),
        Some(Value::String(s)) => vec![parse_read_ref(s, &read_loc, true)?],
        Some(Value::Array(items)) => {
            if items.is_empty() {
                return invalid(read_loc, "a list of alternatives must not be empty");
            }
            let mut refs = Vec::new();
            for (i, item) in items.iter().enumerate() {
                refs.push(read_ref_value(item, &format!("{read_loc}[{i}]"), true)?);
            }
            refs
        }
        Some(other) => {
            return invalid(
                read_loc,
                format!(
                    "expected `source:/pointer` or a list of them, found {}",
                    describe(other)
                ),
            );
        }
    };
    for (i, reference) in read.iter().enumerate() {
        let here = if matches!(read_value, Some(Value::Array(_))) {
            format!("{read_loc}[{i}]")
        } else {
            read_loc.clone()
        };
        forbid_id_in_singleton(&reference.pointer, &here, singleton)?;
    }
    if matches!(kind, PropertyKind::Flags { .. }) && !read.is_empty() {
        return invalid(read_loc, "a flags property is read through its `members`");
    }
    if (omitted_when_unset || omitted_at.is_some())
        && read.is_empty()
        && !matches!(kind, PropertyKind::Flags { .. })
    {
        return invalid(
            omitted_loc,
            "only a property with a `read` can be omitted when unset",
        );
    }

    let is_flags = matches!(kind, PropertyKind::Flags { .. });
    if is_flags && write_value.is_some() {
        return invalid(
            write_loc,
            "a flags property is written through its `members`",
        );
    }
    if write_value.is_some() && write_when_value.is_some() {
        return invalid(
            write_when_loc,
            "a property has `write` or `write-when`, not both",
        );
    }
    let write = match write_value {
        Some(v) => parse_write(v, &write_loc, targets)?,
        None => Vec::new(),
    };
    if matches!(kind, PropertyKind::File { .. }) {
        for reference in &write {
            let nested = reference
                .pointer
                .get(1..)
                .is_some_and(|rest| rest.contains('/'));
            if nested && targets.body(&reference.target) == Some(BodyKind::Multipart) {
                return invalid(
                    write_loc,
                    format!(
                        "a file is one form field, so its pointer has one segment, found \"{}\"",
                        reference.pointer
                    ),
                );
            }
        }
    }
    let (write_when, write_hold) = match write_when_value {
        Some(v) => parse_write_when(v, &write_when_loc, targets)?,
        None => (Vec::new(), Vec::new()),
    };
    // The create takes the project's value of this property in a parameter: it carries it too.
    let in_create_params = targets.create.is_some_and(|create| {
        create
            .params
            .iter()
            .any(|(_, value)| matches!(value, ParamValue::Property(named) if named == name))
    });
    if read_only && recreate {
        return invalid(
            recreate_loc,
            "a read-only property is never written, so it cannot be recreated",
        );
    }
    if read_only {
        // What Roblox wants in a call that replaces the item whole, and rollout does not manage,
        // is carried with the value Roblox has: such a write is the only one a read-only property
        // may have ("A read-only value a whole call carries" in `docs/13`).
        for reference in &write {
            let carried = targets
                .update_target(&reference.target)
                .is_some_and(|call| call.whole);
            if !carried {
                return invalid(
                    write_loc.clone(),
                    format!(
                        "a read-only property cannot be written, except to a `whole` update target, which carries the value Roblox has: `{}` is not one",
                        reference.target
                    ),
                );
            }
        }
        if !write_when.is_empty() {
            return invalid(
                write_when_loc.clone(),
                "a read-only property cannot be written",
            );
        }
        if let Some((member, _)) = flag_writes.first() {
            return invalid(
                join(&join(&join(loc, "members"), member), "write"),
                "a read-only property cannot be written",
            );
        }
    }

    if let Some(target) = &unset {
        check_unset(
            target,
            (&unset_loc, &kind),
            (read_only, !read.is_empty(), !write.is_empty()),
            targets,
        )?;
    }

    if doubt.is_some() && write.is_empty() && write_when.is_empty() && !in_create_params {
        return invalid(
            doubt_loc,
            "a doubt is about a write, and this property has none",
        );
    }

    if caution.is_some() && write.is_empty() && write_when.is_empty() && !in_create_params {
        return invalid(
            caution_loc,
            "a caution is about a write, and this property has none",
        );
    }
    if money.is_marked()
        && write.is_empty()
        && write_when.is_empty()
        && flag_writes.is_empty()
        && !in_create_params
    {
        return invalid(
            money_loc,
            "`money` is about a write, and this property has none",
        );
    }
    // The names are checked here, once the property's values are known and any patch file has been
    // merged in: a name that is not a value would turn the guard off without a word.
    if let Money::To(listed) = &money
        && let Some(message) = money_name_problems(name, &kind, listed).into_iter().next()
    {
        return invalid(money_loc, message);
    }
    let scheduled = scheduled_value
        .map(|v| read_ref_value(v, &scheduled_loc, true))
        .transpose()?;
    let scheduled_at = scheduled_at_value
        .map(|v| read_ref_value(v, &scheduled_at_loc, true))
        .transpose()?;
    if let Some(reference) = &scheduled {
        if read.is_empty() {
            return invalid(
                scheduled_loc,
                "`scheduled` is about a read, and this property has none",
            );
        }
        if matches!(kind, PropertyKind::File { .. }) {
            return invalid(
                scheduled_loc,
                "a file's identity is not something Roblox schedules",
            );
        }
        forbid_id_in_singleton(&reference.pointer, &scheduled_loc, singleton)?;
    }
    match (&scheduled, &scheduled_at) {
        (None, Some(_)) => {
            return invalid(scheduled_at_loc, "`scheduled-at` needs `scheduled`");
        }
        (_, Some(reference)) => {
            forbid_id_in_singleton(&reference.pointer, &scheduled_at_loc, singleton)?;
        }
        _ => {}
    }
    // What is queued is reported by a source the property is read from, so that one read has it.
    for (key, reference, here) in [
        ("scheduled", &scheduled, &scheduled_loc),
        ("scheduled-at", &scheduled_at, &scheduled_at_loc),
    ] {
        if let Some(reference) = reference
            && !read.iter().any(|r| r.source == reference.source)
        {
            return invalid(
                here.clone(),
                format!(
                    "`{key}` reads from `{}`, which is not a source this property reads",
                    reference.source
                ),
            );
        }
    }
    if merge {
        if !matches!(kind, PropertyKind::Json) {
            return invalid(merge_loc, "`merge` is only allowed on a `json` property");
        }
        if write.is_empty() && write_when.is_empty() {
            return invalid(
                merge_loc,
                "`merge` is about a write, and this property has none",
            );
        }
        if add_only {
            return invalid(
                merge_loc,
                "`merge` is for a map and `add-only` is for a list: a property is one or the other",
            );
        }
        if text_elements {
            return invalid(
                merge_loc,
                "`merge` is for a map and `text-elements` is for a list of text: a property is one or the other",
            );
        }
    }
    let unset_is = match unset_is_value {
        None => Vec::new(),
        Some(v) => {
            if !matches!(kind, PropertyKind::Json) {
                return invalid(
                    unset_is_loc,
                    "`unset-is` is only allowed on a `json` property",
                );
            }
            if merge || add_only {
                return invalid(
                    unset_is_loc,
                    "`unset-is` is for a value compared whole: a property that is `merge` or `add-only` is compared another way",
                );
            }
            parse_unset_is(v, &unset_is_loc)?
        }
    };
    let assigned = match assigned_value {
        None => Vec::new(),
        Some(v) => {
            if !matches!(kind, PropertyKind::Json) {
                return invalid(
                    assigned_loc,
                    "`assigned` is only allowed on a `json` property",
                );
            }
            if merge || add_only {
                return invalid(
                    assigned_loc,
                    "`assigned` is for a value compared whole: a property that is `merge` or `add-only` is compared another way",
                );
            }
            parse_assigned(v, &assigned_loc)?
        }
    };
    let names_in = match names_in_value {
        None => None,
        Some(v) => {
            if !matches!(kind, PropertyKind::Json) {
                return invalid(
                    names_in_loc,
                    "`names-in` is only allowed on a `json` property",
                );
            }
            if merge || add_only {
                return invalid(
                    names_in_loc,
                    "`names-in` is for a value compared whole: a property that is `merge` or `add-only` is compared another way",
                );
            }
            let reference = read_ref_value(v, &names_in_loc, false)?;
            if !read.iter().any(|r| r.source == reference.source) {
                return invalid(
                    names_in_loc,
                    format!(
                        "`names-in` is the object in the same read as the list, and `{}` is not a source this property reads",
                        reference.source
                    ),
                );
            }
            Some(reference)
        }
    };
    let members_need = match members_need_value {
        None => None,
        Some(v) => {
            if !matches!(kind, PropertyKind::Json) {
                return invalid(
                    members_need_loc,
                    "`members-need` is only allowed on a `json` property",
                );
            }
            if write.is_empty() {
                return invalid(
                    members_need_loc,
                    "`members-need` is about a value the project writes, and this property has no write",
                );
            }
            Some(parse_members_need(v, &members_need_loc)?)
        }
    };
    let check = match check_value {
        None => None,
        Some(v) => {
            if write.is_empty() && write_when.is_empty() {
                return invalid(
                    check_loc,
                    "`check` is a rule about a value the project writes, and this property has no write",
                );
            }
            Some(parse_check(v, &check_loc, &kind)?)
        }
    };
    let as_list = as_list_value
        .map(|v| parse_as_list(v, &as_list_loc))
        .transpose()?;
    if as_list.is_some() {
        if !matches!(kind, PropertyKind::Json) {
            return invalid(
                as_list_loc,
                "`as-list` is only allowed on a `json` property",
            );
        }
        if !merge {
            return invalid(
                as_list_loc,
                "`as-list` keeps a map that Roblox merges into, as a list of objects: write `merge: true` too, or a list that left an entry out would be compared as different from the map Roblox has",
            );
        }
        if each.is_some() {
            return invalid(
                as_list_loc,
                "`as-list` takes the value of each entry at its own pointer, so the property has no `each`",
            );
        }
        if let Some(target) = as_list.as_ref().and_then(|form| form.delete_in.as_deref()) {
            let delete_in_loc = join(&as_list_loc, "delete-in");
            if targets.update_target(target).is_none() {
                return invalid(
                    delete_in_loc,
                    format!("there is no update target `{target}`"),
                );
            }
            if !write.iter().any(|reference| reference.target == target) {
                return invalid(
                    delete_in_loc,
                    format!(
                        "`{target}` takes the entries away, so the property must be written to it: add `{target}:/<pointer>` to `write`"
                    ),
                );
            }
            if !write
                .iter()
                .any(|reference| reference.target != target && reference.target != "create")
            {
                return invalid(
                    delete_in_loc,
                    format!(
                        "the entries with a text go to another update target than `{target}`: write the property to one"
                    ),
                );
            }
        }
    }
    if add_only {
        if !matches!(kind, PropertyKind::Json) {
            return invalid(
                add_only_loc,
                "`add-only` is only allowed on a `json` property",
            );
        }
        if write.is_empty() && write_when.is_empty() {
            return invalid(
                add_only_loc,
                "`add-only` is about a write, and this property has none",
            );
        }
        if default.is_some() {
            return invalid(
                default_key_loc,
                "an add-only list has no default: a list Roblox leaves out reads as empty",
            );
        }
    }
    if text_elements && !matches!(kind, PropertyKind::Json) {
        return invalid(
            text_elements_loc,
            "`text-elements` is only allowed on a `json` property",
        );
    }
    let sent_with = match sent_with_value {
        None => Vec::new(),
        Some(v) => parse_sent_with(v, &sent_with_loc)?,
    };
    if !sent_with.is_empty() && write.is_empty() && write_when.is_empty() && !in_create_params {
        return invalid(
            sent_with_loc,
            "`sent-with` is about a write, and this property has none",
        );
    }
    if matches!(kind, PropertyKind::Sealed { .. }) {
        for (here, present, what) in [
            (recreate_loc.clone(), recreate, "recreated"),
            (
                sent_with_loc.clone(),
                !sent_with.is_empty(),
                "sent with another property",
            ),
            (
                default_key_loc.clone(),
                default.is_some(),
                "given a default",
            ),
        ] {
            if present {
                return invalid(
                    here,
                    format!(
                        "a sealed property is sent only when its item is created or rewritten, so it cannot be {what}"
                    ),
                );
            }
        }
    }
    if let PropertyKind::Enum { values } = &kind
        && values.iter().all(|v| v.read_only)
        && (!write.is_empty() || !write_when.is_empty())
    {
        return invalid(
            join(loc, "values"),
            "every value is read-only, so nothing can be written to this property",
        );
    }

    if write_when.is_empty() && !write_hold.is_empty() {
        return invalid(
            write_when_loc,
            "a value that no call writes needs at least one value that a call does",
        );
    }
    let translate = match translate_value {
        None => None,
        Some(v) => Some(parse_translate(v, &translate_loc)?),
    };
    for (here, text, key) in [
        (&when_left_out_loc, &when_left_out, "when-left-out"),
        (&held_changed_loc, &held_when_changed, "held-when-changed"),
    ] {
        if text.as_ref().is_some_and(|t| t.trim().is_empty()) {
            return invalid(
                here.clone(),
                format!("`{key}` is a sentence, and it is empty"),
            );
        }
    }
    if input_for.is_none() {
        for (here, present, key) in [
            (optional_loc.clone(), optional, "optional"),
            (translate_loc.clone(), translate.is_some(), "translate"),
            (
                when_left_out_loc.clone(),
                when_left_out.is_some(),
                "when-left-out",
            ),
            (
                held_changed_loc.clone(),
                held_when_changed.is_some(),
                "held-when-changed",
            ),
        ] {
            if present {
                return invalid(here, format!("`{key}` is only allowed with `input-for`"));
            }
        }
    } else {
        for (here, present, what) in [
            (
                write_when_loc.clone(),
                !write_when.is_empty(),
                "choose a call with `write-when`",
            ),
            (recreate_loc.clone(), recreate, "be recreated"),
            (default_key_loc.clone(), default.is_some(), "have a default"),
            (
                sent_with_loc.clone(),
                !sent_with.is_empty(),
                "be sent with another property",
            ),
            (
                unset_loc.clone(),
                unset.is_some(),
                "be taken away by a call",
            ),
        ] {
            if present {
                return invalid(
                    here,
                    format!("a property that is a value for another property's call cannot {what}"),
                );
            }
        }
        if write.is_empty() {
            return invalid(
                input_for_loc,
                "`input-for` is about a write: the property is written into the call, so it needs a `write`",
            );
        }
        if read_only || money.is_marked() || is_flags {
            return invalid(
                input_for_loc,
                "a property that is a value for another property's call is a plain value the project sets: it is not read-only, not `money` and not `flags`",
            );
        }
        if translate.is_some() && !matches!(kind, PropertyKind::String) {
            return invalid(
                translate_loc,
                "`translate` turns a label into a value, so the property is a string",
            );
        }
        if when_left_out.is_some() && !optional {
            return invalid(
                when_left_out_loc,
                "`when-left-out` says what the call does without the value, so the value is `optional: true`",
            );
        }
        if held_when_changed.is_some() && read.is_empty() {
            return invalid(
                held_changed_loc,
                "`held-when-changed` compares the project's value with what Roblox has, so the property needs a `read`",
            );
        }
    }

    let mut property = PropertyDef {
        kind,
        read,
        default: None,
        read_only,
        read_only_note,
        undocumented,
        omitted_when_unset,
        omitted_at,
        each,
        verified,
        write,
        write_when,
        flag_writes,
        unset,
        recreate,
        in_create_params,
        doubt,
        caution,
        sent_with,
        money,
        add_only,
        text_elements,
        unset_is,
        assigned,
        names_in,
        members_need,
        check,
        merge,
        scheduled,
        scheduled_at,
        as_list,
        write_hold,
        input_for,
        optional,
        translate,
        when_left_out,
        held_when_changed,
        moves_on: Vec::new(),
        refused_when: Vec::new(),
    };
    if let Some(default) = default {
        let default_loc = join(loc, "default");
        if matches!(property.kind, PropertyKind::Json) && property.text_elements {
            // A default of a list of text is text too, whatever YAML made of its digits.
            match normalize_desired("default", &property, &default) {
                Ok(canonical) => property.default = Some(canonical),
                Err(message) => return invalid(default_loc, message),
            }
        } else if matches!(property.kind, PropertyKind::Json) {
            if property.merge && !default.is_object() {
                return invalid(
                    default_loc,
                    "a map that Roblox merges into has a map for its default",
                );
            }
            property.default = Some(canonical_json(&default));
        } else if default.is_null() {
            return invalid(default_loc, "a default must not be null");
        } else if !matches!(property.kind, PropertyKind::File { .. }) {
            match normalize_desired("default", &property, &default) {
                Ok(canonical) => property.default = Some(canonical),
                Err(message) => return invalid(default_loc, message),
            }
        } else {
            return invalid(default_loc, "a file property cannot have a default");
        }
    }
    if let Some(raw) = moves_on_value {
        property.moves_on = parse_moves_on(&property, raw, &moves_on_loc)?;
    }
    if let Some(raw) = refused_value {
        if property.write.is_empty()
            && property.write_when.is_empty()
            && property.flag_writes.is_empty()
            && !property.in_create_params
        {
            return invalid(
                refused_loc,
                "`refused-when` is about a write, and this property has none",
            );
        }
        property.refused_when = parse_refused_when(&property, raw, &refused_loc)?;
    }
    Ok(property)
}

/// What is wrong with a content type: it is `type/subtype`, as the `Content-Type` of a part is, with no space, no
/// parameter and no second slash.
pub(crate) fn content_type_problem(text: &str) -> Option<String> {
    let token = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "!#$&^_.+-".contains(c))
    };
    match text.split_once('/') {
        Some((kind, subtype)) if token(kind) && token(subtype) => None,
        _ => Some(format!(
            "\"{text}\" is not a content type: expected `type/subtype`, such as `image/png`"
        )),
    }
}

/// What is wrong with an extension a `content-types` map names: lower case, no dot, not empty.
pub(crate) fn extension_problem(text: &str) -> Option<String> {
    if text.is_empty() {
        Some("an extension is empty".to_owned())
    } else if text.contains('.') {
        Some(format!(
            "\"{text}\" has a dot: name the extension alone (`png`, not `.png`)"
        ))
    } else if text.chars().any(|c| c.is_uppercase()) {
        Some(format!(
            "\"{text}\" has upper case: name the extension in lower case (a project's file is matched with its case ignored)"
        ))
    } else if text.chars().any(|c| c.is_whitespace() || c == '/') {
        Some(format!("\"{text}\" is not an extension"))
    } else {
        None
    }
}

/// `content-types`: a map from extension to the content type sent for a file of that extension.
fn parse_content_types(value: &Value, loc: &str) -> Parsed<Vec<(String, String)>> {
    let Value::Object(map) = value else {
        return invalid(
            loc,
            format!(
                "expected a map from extension to content type, found {}",
                describe(value)
            ),
        );
    };
    if map.is_empty() {
        return invalid(
            loc,
            "the map is empty: name the extensions the file may have, or leave `content-types` out",
        );
    }
    let mut out = Vec::new();
    for (extension, content_type) in map {
        let here = join(loc, extension);
        if let Some(message) = extension_problem(extension) {
            return invalid(here, message);
        }
        let Value::String(content_type) = content_type else {
            return invalid(
                here,
                format!("expected text, found {}", describe(content_type)),
            );
        };
        if let Some(message) = content_type_problem(content_type) {
            return invalid(here, message);
        }
        out.push((extension.clone(), content_type.clone()));
    }
    Ok(out)
}

/// A date written `YYYY-MM-DD`.
fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(i, b)| match i {
            4 | 7 => *b == b'-',
            _ => b.is_ascii_digit(),
        })
}

/// The names of a refusal's values, as a list in text, for a message.
fn quoted_names(values: &[EnumValue]) -> String {
    values
        .iter()
        .map(|v| format!("`{}`", v.name))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `refused-when`: a list of entries, each `{ property, is | is-not, value, on, reason, seen | documented }`
/// ("A write Roblox refuses for some values of another property" in `docs/13`). What is checked here is what
/// the property alone shows: the shape, and that `value` is one of its own values. That the other property exists
/// and that the names are its values is checked with the whole definition ([`refusal_problems`]).
fn parse_refused_when(property: &PropertyDef, raw: &Value, loc: &str) -> Parsed<Vec<Refusal>> {
    let Value::Array(entries) = raw else {
        return invalid(
            loc,
            format!("expected a list of refusals, found {}", describe(raw)),
        );
    };
    if entries.is_empty() {
        return invalid(
            loc,
            "the list is empty: give a refusal, or leave `refused-when` out",
        );
    }
    let mut out = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let here = format!("{loc}[{index}]");
        let mut o = Obj::new(entry, &here)?;
        let other = o.required_string("property")?;
        let is_loc = o.at("is");
        let is_value = o.raw("is");
        let is_not_loc = o.at("is-not");
        let is_not_value = o.raw("is-not");
        let value_loc = o.at("value");
        let value = o.string("value")?;
        let on_loc = o.at("on");
        let on = o.string("on")?;
        let reason = o.required_string("reason")?;
        let seen_loc = o.at("seen");
        let seen = o.string("seen")?;
        let source_loc = o.at("documented");
        let documented = o.string("documented")?;
        o.finish()?;
        let (list, is_not, list_loc) = match (is_value, is_not_value) {
            (Some(list), None) => (list, false, is_loc),
            (None, Some(list)) => (list, true, is_not_loc),
            (Some(_), Some(_)) => {
                return invalid(is_not_loc, "give `is` or `is-not`, not both");
            }
            (None, None) => {
                return invalid(
                    here,
                    "give `is` (the values it is refused for) or `is-not` (it is refused for every value but these)",
                );
            }
        };
        let names: Vec<String> = match list {
            Value::Array(items) if !items.is_empty() => {
                let mut names = Vec::new();
                for item in items {
                    match item {
                        Value::String(name) if !name.is_empty() => names.push(name.clone()),
                        other => {
                            return invalid(
                                list_loc,
                                format!("expected the name of a value, found {}", describe(other)),
                            );
                        }
                    }
                }
                names
            }
            other => {
                return invalid(
                    list_loc,
                    format!(
                        "expected a list of one value name or more, found {}",
                        describe(other)
                    ),
                );
            }
        };
        if let Some(value) = &value {
            match &property.kind {
                PropertyKind::Enum { values } if values.iter().any(|v| v.name == *value) => {}
                PropertyKind::Enum { values } => {
                    return invalid(
                        value_loc,
                        format!(
                            "`{value}` is not a value of this property; its values are {}",
                            quoted_names(values)
                        ),
                    );
                }
                _ => {
                    return invalid(
                        value_loc,
                        "`value` names a value of an `enum`, and this property is not one",
                    );
                }
            }
        }
        let updates_only = match on.as_deref() {
            None => false,
            Some("update") => true,
            Some(other) => {
                return invalid(
                    on_loc,
                    format!(
                        "expected `update`, found \"{other}\": a refusal is for every write, or for updates only"
                    ),
                );
            }
        };
        let source = match (seen, documented) {
            (Some(date), None) if is_date(&date) => RefusalSource::Seen(date),
            (Some(date), None) => {
                return invalid(
                    seen_loc,
                    format!("\"{date}\" is not a date: write it `YYYY-MM-DD`"),
                );
            }
            (None, Some(place)) => RefusalSource::Documented(place),
            (Some(_), Some(_)) => {
                return invalid(source_loc, "give `seen` or `documented`, not both");
            }
            (None, None) => {
                return invalid(
                    here,
                    "say where the refusal comes from: `seen: <date>` for a live refusal, or `documented: <where>`",
                );
            }
        };
        out.push(Refusal {
            property: other,
            is: names,
            is_not,
            value,
            updates_only,
            reason,
            source,
        });
    }
    Ok(out)
}

/// What is wrong with the `refused-when` of the properties, with the whole definition in view: the other property
/// is there, is an `enum`, and the values named are its values; and a property does not name itself. Loading says
/// the first of these of a definition made from text, and the contract all of them for one built another way.
pub(crate) fn refusal_problems(definition: &Definition) -> Vec<CreateIdProblem> {
    let mut out = Vec::new();
    for (name, property) in &definition.properties {
        for (index, refusal) in property.refused_when.iter().enumerate() {
            let here = format!("properties.{name}.refused-when[{index}]");
            let mut say = |key: &str, message: String| {
                out.push(CreateIdProblem {
                    location: format!("{here}.{key}"),
                    message,
                });
            };
            let list_key = if refusal.is_not { "is-not" } else { "is" };
            if refusal.reason.trim().is_empty() {
                say("reason", "the reason is empty".to_owned());
            }
            if refusal.is.is_empty() {
                say(list_key, "names no value".to_owned());
            }
            if refusal.property == *name {
                say(
                    "property",
                    "a write is refused for a value of another property of the item, not of itself"
                        .to_owned(),
                );
                continue;
            }
            let Some(other) = definition.property(&refusal.property) else {
                say(
                    "property",
                    format!("there is no property `{}`", refusal.property),
                );
                continue;
            };
            let PropertyKind::Enum { values } = &other.kind else {
                say(
                    "property",
                    format!(
                        "`{}` is not an `enum`, and a refusal names its values",
                        refusal.property
                    ),
                );
                continue;
            };
            for listed in &refusal.is {
                if !values.iter().any(|v| v.name == *listed) {
                    say(
                        list_key,
                        format!(
                            "`{listed}` is not a value of `{}`; its values are {}",
                            refusal.property,
                            quoted_names(values)
                        ),
                    );
                }
            }
            if let Some(value) = &refusal.value {
                match &property.kind {
                    PropertyKind::Enum { values } if values.iter().any(|v| v.name == *value) => {}
                    _ => say(
                        "value",
                        format!("`{value}` is not a value of this property"),
                    ),
                }
            }
        }
    }
    out
}

/// What is wrong with the `content-types` of the file properties, for a definition built another way: an extension
/// with a dot or upper case, a value that is not `type/subtype`. (Loading refuses an empty map; one that is empty
/// here is a property that says nothing.)
pub(crate) fn content_type_problems(definition: &Definition) -> Vec<CreateIdProblem> {
    let mut out = Vec::new();
    for (name, property) in &definition.properties {
        let PropertyKind::File { content_types, .. } = &property.kind else {
            continue;
        };
        let here = format!("properties.{name}.content-types");
        for (extension, content_type) in content_types {
            if let Some(message) = extension_problem(extension) {
                out.push(CreateIdProblem {
                    location: here.clone(),
                    message,
                });
            }
            if let Some(message) = content_type_problem(content_type) {
                out.push(CreateIdProblem {
                    location: format!("{here}.{extension}"),
                    message,
                });
            }
        }
    }
    out
}

/// `moves-on`: a list of the steps the values of a property move through on Roblox, each a value or a list of values
/// that are the same step (`[draft, scheduled, running, [completed, cancelled]]`). Each goes through the check the
/// project's own values do, none comes twice, and the property is one Roblox reports.
fn parse_moves_on(property: &PropertyDef, raw: &Value, loc: &str) -> Parsed<Vec<Vec<Value>>> {
    let Value::Array(steps) = raw else {
        return invalid(
            loc,
            format!("expected a list of steps, found {}", describe(raw)),
        );
    };
    if steps.len() < 2 {
        return invalid(loc, "an order needs two steps at least");
    }
    if property.read.is_empty() {
        return invalid(
            loc,
            "`moves-on` is the order Roblox moves a value through, so the property needs a `read`",
        );
    }
    let mut out: Vec<Vec<Value>> = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let here = format!("{loc}[{index}]");
        let listed: Vec<&Value> = match step {
            Value::Array(items) if items.is_empty() => {
                return invalid(here, "a step needs a value, and the list is empty");
            }
            Value::Array(items) => items.iter().collect(),
            single => vec![single],
        };
        let mut values: Vec<Value> = Vec::new();
        for item in listed {
            match normalize_observed("moves-on", property, item) {
                Ok(Value::Null) => {
                    return invalid(here, "a step needs a value, and `null` is none");
                }
                Ok(canonical) => {
                    if out
                        .iter()
                        .flatten()
                        .chain(values.iter())
                        .any(|v| *v == canonical)
                    {
                        return invalid(here, format!("{canonical} is in the order twice"));
                    }
                    values.push(canonical);
                }
                Err(message) => return invalid(here, message),
            }
        }
        out.push(values);
    }
    Ok(out)
}

/// `translate`: `{ from: inGameConfigVariants, label: /variantMeta/label, take: /variantMeta/variantId }`
/// ("A value for the call another property chooses" in `docs/13`). The pointers are inside one object of the
/// list the property `from` reads.
fn parse_translate(value: &Value, loc: &str) -> Parsed<Translate> {
    let mut o = Obj::new(value, loc)?;
    let from_loc = o.at("from");
    let from: Vec<String> = match o.raw("from") {
        Some(Value::String(one)) => vec![one.clone()],
        Some(Value::Array(items)) if !items.is_empty() => {
            let mut names = Vec::new();
            for item in items {
                match item {
                    Value::String(name) => names.push(name.clone()),
                    other => {
                        return invalid(
                            from_loc,
                            format!("expected a property name, found {}", describe(other)),
                        );
                    }
                }
            }
            names
        }
        Some(other) => {
            return invalid(
                from_loc,
                format!(
                    "expected a property name or a list of them, found {}",
                    describe(other)
                ),
            );
        }
        None => return invalid(from_loc, "required key is missing"),
    };
    let label_loc = o.at("label");
    let label = o.required_string("label")?;
    let take_loc = o.at("take");
    let take = o.required_string("take")?;
    let called_loc = o.at("called");
    let called = o.string("called")?;
    let publishes_loc = o.at("publishes");
    let publishes_value = o.raw("publishes");
    o.finish()?;
    for (here, pointer) in [(&label_loc, &label), (&take_loc, &take)] {
        if let Some(message) = pointer_problem(pointer, false) {
            return invalid(here.clone(), message);
        }
        if pointer.is_empty() {
            return invalid(here.clone(), "a pointer here must name a field");
        }
    }
    if called.as_ref().is_some_and(|c| c.trim().is_empty()) {
        return invalid(
            called_loc,
            "what the value is called is a word, and it is empty",
        );
    }
    let publishes = publishes_value
        .map(|v| parse_publishes(v, &publishes_loc))
        .transpose()?;
    Ok(Translate {
        from,
        label,
        take,
        called,
        publishes,
    })
}

/// `publishes`: `{ key: /configEntry/key, value: /configEntry/entryValue, into: { kind: config, label: InExperienceConfig,
/// property: entries }, text: "..." }` ("A call that publishes an entry" in `docs/13`).
fn parse_publishes(value: &Value, loc: &str) -> Parsed<Publishes> {
    let mut o = Obj::new(value, loc)?;
    let key_loc = o.at("key");
    let key = o.required_string("key")?;
    let value_loc = o.at("value");
    let entry_value = o.required_string("value")?;
    let into_loc = o.at("into");
    let into = o.raw("into");
    let text_loc = o.at("text");
    let text = o.required_string("text")?;
    o.finish()?;
    for (here, pointer) in [(&key_loc, &key), (&value_loc, &entry_value)] {
        if let Some(message) = pointer_problem(pointer, false) {
            return invalid(here.clone(), message);
        }
        if pointer.is_empty() {
            return invalid(here.clone(), "a pointer here must name a field");
        }
    }
    if text.trim().is_empty() {
        return invalid(text_loc, "the sentence that says why is empty");
    }
    let Some(into) = into else {
        return invalid(into_loc, "required key is missing");
    };
    let mut i = Obj::new(into, &into_loc)?;
    let kind = i.required_string("kind")?;
    let label = i.required_string("label")?;
    let property = i.required_string("property")?;
    i.finish()?;
    for (what, found) in [("kind", &kind), ("label", &label), ("property", &property)] {
        if found.trim().is_empty() {
            return invalid(join(&into_loc, what), "a name is needed, and it is empty");
        }
    }
    Ok(Publishes {
        key,
        value: entry_value,
        kind,
        label,
        property,
        text,
    })
}

/// `as-list`: `{ key: /locale, value: /translationText, delete: /delete }` ("A map kept as a list" in
/// `docs/13`). The pointers are inside one object of the list, and no two are the same field.
fn parse_as_list(value: &Value, loc: &str) -> Parsed<AsList> {
    let mut o = Obj::new(value, loc)?;
    let key_loc = o.at("key");
    let value_loc = o.at("value");
    let delete_loc = o.at("delete");
    let key = o.required_pointer("key")?;
    let item = o.required_pointer("value")?;
    let delete = o.pointer("delete")?;
    let delete_in_loc = o.at("delete-in");
    let delete_in = o.string("delete-in")?;
    o.finish()?;
    for (pointer, here) in [
        (Some(&key), &key_loc),
        (Some(&item), &value_loc),
        (delete.as_ref(), &delete_loc),
    ] {
        if let Some(pointer) = pointer
            && pointer.is_empty()
        {
            return invalid(
                here.clone(),
                "a pointer here must name a field of one object of the list",
            );
        }
    }
    // The key, the value and the flag are three fields of an object: no two are the same.
    let named: Vec<(&String, &String)> = [
        (&key, &key_loc),
        (&item, &value_loc),
        (delete.as_ref().unwrap_or(&key), &delete_loc),
    ]
    .into_iter()
    .take(if delete.is_some() { 3 } else { 2 })
    .collect();
    for (index, (pointer, here)) in named.iter().enumerate() {
        if let Some((earlier, _)) = named[..index].iter().find(|(earlier, _)| {
            earlier == pointer
                || pointer.starts_with(&format!("{earlier}/"))
                || earlier.starts_with(&format!("{pointer}/"))
        }) {
            return invalid(
                (*here).clone(),
                format!(
                    "`{pointer}` is the same field as `{earlier}`, or one inside it: the key, the value and the flag are three fields of an object, none inside another"
                ),
            );
        }
    }
    if let Some(target) = &delete_in {
        if delete.is_none() {
            return invalid(
                delete_in_loc,
                "`delete-in` says which call takes the entries away, and this `as-list` has no `delete` flag that takes one away",
            );
        }
        if target.is_empty() || target == "create" {
            return invalid(
                delete_in_loc,
                "`delete-in` names an update target, not `create`: a new item has nothing to take away",
            );
        }
    }
    Ok(AsList {
        key,
        value: item,
        delete,
        delete_in,
    })
}

/// What `unset` needs ("Taking a value away with another call" in `docs/13`): a property whose value
/// can be null, that is read and written, and an update target with no body, where the call itself
/// takes the value away. `(read_only, read, write)` say what the property has.
fn check_unset(
    target: &str,
    (loc, kind): (&str, &PropertyKind),
    (read_only, read, write): (bool, bool, bool),
    targets: &Targets<'_>,
) -> Parsed<()> {
    let kind_name = match kind {
        PropertyKind::Json => Some("json"),
        PropertyKind::File { .. } => Some("file"),
        PropertyKind::Flags { .. } => Some("flags"),
        PropertyKind::Sealed { .. } => Some("sealed"),
        _ => None,
    };
    if let Some(kind_name) = kind_name {
        return invalid(
            loc,
            format!(
                "`unset` takes away a value that the project sets to null, and a {kind_name} property has no such value: use it on a string, a number, a boolean, a time or an enum"
            ),
        );
    }
    if read_only {
        return invalid(
            loc,
            "a read-only property is never changed, so no call takes its value away",
        );
    }
    if !write {
        return invalid(
            loc,
            "`unset` is the call that takes away what `write` sets, and this property has no `write`",
        );
    }
    if !read {
        return invalid(
            loc,
            "`unset` takes away a value Roblox has, and this property has no `read` to tell whether it does",
        );
    }
    if target == "create" {
        return invalid(
            loc,
            "`unset` names an update target, not `create`: there is no value to take away from an item that is not made yet",
        );
    }
    match targets.update_target(target) {
        None => invalid(loc, format!("there is no update target `{target}`")),
        Some(call) if call.body != BodyKind::None => invalid(
            loc,
            format!(
                "`{target}` must have `body: none` to take a value away: the call itself is the write"
            ),
        ),
        Some(_) => Ok(()),
    }
}

fn parse_sent_with(value: &Value, loc: &str) -> Parsed<Vec<String>> {
    let Value::Array(items) = value else {
        return invalid(loc, format!("expected a list, found {}", describe(value)));
    };
    if items.is_empty() {
        return invalid(loc, "needs at least one property name");
    }
    let mut out: Vec<String> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let here = format!("{loc}[{i}]");
        match item {
            Value::String(name) if !name.is_empty() => {
                if out.contains(name) {
                    return invalid(here, format!("`{name}` is listed more than once"));
                }
                out.push(name.clone());
            }
            Value::String(_) => return invalid(here, "must not be empty"),
            other => {
                return invalid(here, format!("expected text, found {}", describe(other)));
            }
        }
    }
    Ok(out)
}

/// Each name in a `sent-with` is another property of the kind that writes to a target the
/// listing property writes to.
fn check_sent_with(properties: &[(String, PropertyDef)]) -> Parsed<()> {
    for (name, property) in properties {
        for (i, listed) in property.sent_with.iter().enumerate() {
            let here = format!("properties.{name}.sent-with[{i}]");
            if listed == name {
                return invalid(here, "a property cannot list itself");
            }
            let Some((_, other)) = properties.iter().find(|(n, _)| n == listed) else {
                return invalid(here, format!("there is no property `{listed}`"));
            };
            let mine = property.write_targets();
            if !other.write_targets().iter().any(|t| mine.contains(t)) {
                return invalid(
                    here,
                    format!("`{listed}` writes to no target that `{name}` writes to"),
                );
            }
        }
    }
    Ok(())
}

fn parse_enum_values(value: &Value, loc: &str) -> Parsed<Vec<EnumValue>> {
    let Value::Array(items) = value else {
        return invalid(loc, format!("expected a list, found {}", describe(value)));
    };
    if items.is_empty() {
        return invalid(loc, "an enum needs at least one value");
    }
    let mut out = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let here = format!("{loc}[{i}]");
        let mut o = Obj::new(item, &here)?;
        let name = o.required_string("name")?;
        let wire = o.string("wire")?.unwrap_or_else(|| name.clone());
        let number_loc = o.at("number");
        let number = match o.raw("number") {
            None => None,
            Some(v) => match v.as_i64() {
                Some(n) => Some(n),
                None => {
                    return invalid(
                        number_loc,
                        format!("expected a whole number, found {}", describe(v)),
                    );
                }
            },
        };
        let read_only = o.boolean("read-only")?.unwrap_or(false);
        o.finish()?;
        out.push(EnumValue {
            name,
            wire,
            number,
            read_only,
        });
    }
    // A wire value is all that tells two values apart once they are sent or read, so two values of
    // one enum may not share one. A read compares wire values without regard to case, so a value
    // whose wire value differs only in case is the same wire value.
    for (i, later) in out.iter().enumerate() {
        if let Some(earlier) = out[..i]
            .iter()
            .find(|earlier| earlier.wire.eq_ignore_ascii_case(&later.wire))
        {
            return invalid(
                format!("{loc}[{i}].wire"),
                shared_wire_message(earlier, later),
            );
        }
    }
    Ok(out)
}

/// What is said of two values of one enum that share a wire value, with the names of both.
fn shared_wire_message(earlier: &EnumValue, later: &EnumValue) -> String {
    let said = if earlier.wire == later.wire {
        format!(
            "`{}` and `{}` share the wire value `{}`",
            earlier.name, later.name, later.wire
        )
    } else {
        format!(
            "`{}` and `{}` share a wire value, as `{}` and `{}` read without regard to case",
            earlier.name, later.name, earlier.wire, later.wire
        )
    };
    format!(
        "{said}; a wire value names one value of an enum, since it is all that tells two values apart"
    )
}

type Members = (Vec<(String, ReadRef)>, Vec<(String, WriteRef)>);

fn parse_members(
    value: &Value,
    loc: &str,
    targets: &Targets<'_>,
    singleton: bool,
) -> Parsed<Members> {
    let Value::Object(map) = value else {
        return invalid(
            loc,
            format!("expected a mapping, found {}", describe(value)),
        );
    };
    if map.is_empty() {
        return invalid(loc, "flags need at least one member");
    }
    let mut reads = Vec::new();
    let mut writes = Vec::new();
    for (name, member) in map {
        let here = join(loc, name);
        if matches!(member, Value::Object(_)) {
            let mut o = Obj::new(member, &here)?;
            let read_loc = o.at("read");
            let write_loc = o.at("write");
            let read = o.raw("read");
            let write = o.raw("write");
            o.finish()?;
            let Some(read) = read else {
                return invalid(read_loc, "required key is missing");
            };
            let Some(write) = write else {
                return invalid(write_loc, "required key is missing");
            };
            let reference = read_ref_value(read, &read_loc, true)?;
            forbid_id_in_singleton(&reference.pointer, &read_loc, singleton)?;
            reads.push((name.clone(), reference));
            writes.push((name.clone(), parse_write_ref(write, &write_loc, targets)?));
        } else {
            let reference = read_ref_value(member, &here, true)?;
            forbid_id_in_singleton(&reference.pointer, &here, singleton)?;
            reads.push((name.clone(), reference));
        }
    }
    Ok((reads, writes))
}

fn parse_imports(value: &Value, loc: &str, singleton: bool) -> Parsed<Vec<ImportSource>> {
    let Value::Array(items) = value else {
        return invalid(loc, format!("expected a list, found {}", describe(value)));
    };
    let mut out = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let here = format!("{loc}[{i}]");
        let mut o = Obj::new(item, &here)?;
        let url_loc = o.at("url");
        let url_value = o.raw("url");
        let op_loc = o.at("op");
        let op = o.string("op")?;
        let params_loc = o.at("params");
        let params_value = o.raw("params");
        let anonymous_loc = o.at("anonymous");
        let anonymous_value = o.boolean("anonymous")?;
        let location_loc = o.at("location");
        let location = o.pointer_selecting("location")?;
        if let Some(pointer) = &location {
            forbid_id_in_singleton(pointer, &location_loc, singleton)?;
            forbid_id_segment(
                pointer,
                &location_loc,
                "an import reads the response with the pointer as written, and only a property's read can name a member by it",
            )?;
        }
        let body_loc = o.at("body");
        let body = o.boolean("body")?;
        let lossy = o.boolean("lossy")?.unwrap_or(false);
        o.finish()?;
        if let Some(url_value) = url_value {
            if op.is_some() {
                return invalid(here, "has either `op` or `url`, not both");
            }
            for (loc, present) in [
                (params_loc, params_value.is_some()),
                (anonymous_loc, anonymous_value.is_some()),
                (location_loc, location.is_some()),
                (body_loc, body.is_some()),
            ] {
                if present {
                    return invalid(loc, "not allowed with `url`, which makes no call");
                }
            }
            let url_ref = read_ref_value(url_value, &url_loc, true)?;
            forbid_id_selection(
                &url_ref.pointer,
                &url_loc,
                "only a file's `location` may select by it",
            )?;
            forbid_id_segment(
                &url_ref.pointer,
                &url_loc,
                "only a property's read can name a member by it",
            )?;
            out.push(ImportSource {
                op: String::new(),
                params: Vec::new(),
                anonymous: false,
                location: None,
                body: false,
                lossy,
                url: Some(url_ref),
            });
            continue;
        }
        let Some(op) = op else {
            return invalid(op_loc, "required key is missing (or give `url` instead)");
        };
        let params = parse_params(params_value, &params_loc)?;
        let anonymous = anonymous_value.unwrap_or(false);
        let body = body.unwrap_or(false);
        if location.is_some() == body {
            return invalid(here, "needs exactly one of `location` and `body: true`");
        }
        out.push(ImportSource {
            op,
            params,
            anonymous,
            location,
            body,
            lossy,
            url: None,
        });
    }
    Ok(out)
}

/// What is wrong with a set of definitions taken together: a list made for each item of the parent
/// (`list.scope.of-parent`) takes the parent's IDs from the addresses state holds under the parent's section,
/// and state binds a singleton at its bare key (`experience`), with nothing under it to find. Loading the
/// built-in set says the first of these ([`crate::builtin_with_patches`]).
pub(crate) fn parent_problems(definitions: &[Definition]) -> Vec<CreateIdProblem> {
    let mut out = Vec::new();
    for definition in definitions {
        let of_parent = definition
            .list
            .as_ref()
            .and_then(|list| list.scope.as_ref())
            .is_some_and(|scope| scope.of_parent);
        let Some(parent) = definition.parent.as_deref().filter(|_| of_parent) else {
            continue;
        };
        if definitions
            .iter()
            .any(|other| other.kind == parent && other.singleton)
        {
            out.push(CreateIdProblem {
                location: "list.scope.of-parent".to_owned(),
                message: format!(
                    "`{}`: the parent `{parent}` is a singleton, and state binds it at one address with no items under it, so the list would never be made for anything",
                    definition.kind
                ),
            });
        }
    }
    out
}

/// What a `json` property says of the empty values Roblox gives for a member the project leaves out
/// ("Empty values Roblox adds" in `docs/13`): a list of scalars.
fn parse_unset_is(value: &Value, loc: &str) -> Parsed<Vec<Value>> {
    let Value::Array(items) = value else {
        return invalid(
            loc,
            format!(
                "expected a list of the values Roblox gives for an unset member, such as [\"\", null]; found {}",
                describe(value)
            ),
        );
    };
    for item in items {
        if matches!(item, Value::Array(_) | Value::Object(_)) {
            return invalid(
                loc,
                format!(
                    "expected scalar values (text, a number, true, false or null); found {}",
                    describe(item)
                ),
            );
        }
    }
    Ok(items.clone())
}

/// What each member of a `json` map must have to be sent ("A rule with nothing in it" in `docs/13`).
#[derive(Debug, Clone, PartialEq)]
pub struct MembersNeed {
    /// Where in each member the value must be, a pointer: a missing, `null` or empty value there is nothing.
    pub at: String,
    /// Why Roblox drops such a member, in the words of whoever saw it: the reason of the skip.
    pub text: String,
    /// The other properties that are not sent while this one is not (the names that refer to the members).
    pub with: Vec<String>,
}

fn parse_members_need(value: &Value, loc: &str) -> Parsed<MembersNeed> {
    let mut o = Obj::new(value, loc)?;
    let at_loc = o.at("at");
    let at = o.required_pointer("at")?;
    let text = o.required_string("text")?;
    let with_loc = o.at("with");
    let with_value = o.raw("with");
    o.finish()?;
    if at.is_empty() {
        return invalid(
            at_loc,
            "`at` must name a field of each member, not the member itself",
        );
    }
    let mut with = Vec::new();
    match with_value {
        None => {}
        Some(Value::Array(items)) => {
            for item in items {
                match item {
                    Value::String(name) if !name.is_empty() => with.push(name.clone()),
                    other => {
                        return invalid(
                            with_loc,
                            format!(
                                "expected a property name as text; found {}",
                                describe(other)
                            ),
                        );
                    }
                }
            }
        }
        Some(other) => {
            return invalid(
                with_loc,
                format!(
                    "expected a list of property names; found {}",
                    describe(other)
                ),
            );
        }
    }
    Ok(MembersNeed { at, text, with })
}

/// The members of each item of a `json` list that Roblox assigns ("Members Roblox assigns" in `docs/13`): a list of
/// paths within an item, each of names joined by `/`.
fn parse_assigned(value: &Value, loc: &str) -> Parsed<Vec<String>> {
    let Value::Array(items) = value else {
        return invalid(
            loc,
            format!(
                "expected a list of paths within an item, such as [variantMeta/variantId]; found {}",
                describe(value)
            ),
        );
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Value::String(path) = item else {
            return invalid(
                loc,
                format!("expected a path as text; found {}", describe(item)),
            );
        };
        if !is_member_path(path) {
            return invalid(
                loc,
                format!(
                    "`{path}` is not a path within an item: it is names joined by `/`, none of them empty, such as `variantMeta/variantId`"
                ),
            );
        }
        out.push(path.clone());
    }
    Ok(out)
}

/// Whether `path` is names joined by `/`, none of them empty.
pub(crate) fn is_member_path(path: &str) -> bool {
    path.split('/').all(|name| !name.is_empty())
}

/// One kind of character a rule names: `letters`, `digits`, or one character written out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharClass {
    /// A letter, of any script.
    Letter,
    /// A digit, of any script.
    Digit,
    /// This character.
    Char(char),
}

impl CharClass {
    /// Whether `c` is of this class.
    pub fn holds(self, c: char) -> bool {
        match self {
            CharClass::Letter => c.is_alphabetic(),
            CharClass::Digit => c.is_numeric(),
            CharClass::Char(only) => c == only,
        }
    }

    /// The class in words, in the singular (`a letter`) or the plural (`letters`).
    pub fn words(self, plural: bool) -> String {
        match (self, plural) {
            (CharClass::Letter, false) => "a letter".to_owned(),
            (CharClass::Letter, true) => "letters".to_owned(),
            (CharClass::Digit, false) => "a digit".to_owned(),
            (CharClass::Digit, true) => "digits".to_owned(),
            (CharClass::Char(c), _) => format!("`{c}`"),
        }
    }
}

/// What a property's `check` says its value must be before it is sent ("A rule a value must meet" in
/// `docs/13`). Each part is optional, and `text` is the reason, in the words of whoever found the rule.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueRule {
    /// For text: the first character is one of these.
    pub first: Vec<CharClass>,
    /// For text: every character is one of these.
    pub only: Vec<CharClass>,
    /// For text: at least this many characters.
    pub min_length: Option<u64>,
    /// For text: at most this many characters.
    pub max_length: Option<u64>,
    /// For a number: at least this.
    pub min: Option<f64>,
    /// For a number: at most this.
    pub max: Option<f64>,
    /// Why Roblox refuses what the rule refuses, quoted or cited.
    pub text: String,
}

fn parse_char_classes(o: &mut Obj<'_>, key: &'static str, loc: &str) -> Parsed<Vec<CharClass>> {
    let here = join(loc, key);
    let Some(value) = o.raw(key) else {
        return Ok(Vec::new());
    };
    let Value::Array(items) = value else {
        return invalid(
            here,
            format!(
                "expected a list of `letters`, `digits` and single characters; found {}",
                describe(value)
            ),
        );
    };
    if items.is_empty() {
        return invalid(here, "the list is empty, so no character would be allowed");
    }
    let mut classes = Vec::new();
    for item in items {
        let Value::String(text) = item else {
            return invalid(
                here,
                format!(
                    "expected `letters`, `digits` or one character; found {}",
                    describe(item)
                ),
            );
        };
        let mut chars = text.chars();
        classes.push(match (text.as_str(), chars.next(), chars.next()) {
            ("letters", _, _) => CharClass::Letter,
            ("digits", _, _) => CharClass::Digit,
            (_, Some(c), None) => CharClass::Char(c),
            _ => {
                return invalid(
                    here,
                    format!("expected `letters`, `digits` or one character; found {text:?}"),
                );
            }
        });
    }
    Ok(classes)
}

fn parse_count(o: &mut Obj<'_>, key: &'static str) -> Parsed<Option<u64>> {
    let loc = o.at(key);
    match o.raw(key) {
        None => Ok(None),
        Some(Value::Number(n)) => match n.as_u64() {
            Some(count) => Ok(Some(count)),
            None => invalid(loc, "expected a whole number of characters, not below 0"),
        },
        Some(other) => invalid(
            loc,
            format!("expected a whole number, found {}", describe(other)),
        ),
    }
}

fn parse_limit(o: &mut Obj<'_>, key: &'static str) -> Parsed<Option<f64>> {
    let loc = o.at(key);
    match o.raw(key) {
        None => Ok(None),
        Some(Value::Number(n)) => Ok(n.as_f64()),
        Some(other) => invalid(loc, format!("expected a number, found {}", describe(other))),
    }
}

fn parse_check(value: &Value, loc: &str, kind: &PropertyKind) -> Parsed<ValueRule> {
    let mut o = Obj::new(value, loc)?;
    let first = parse_char_classes(&mut o, "first", loc)?;
    let only = parse_char_classes(&mut o, "only", loc)?;
    let min_length = parse_count(&mut o, "min-length")?;
    let max_length = parse_count(&mut o, "max-length")?;
    let min = parse_limit(&mut o, "min")?;
    let max = parse_limit(&mut o, "max")?;
    let text = o.required_string("text")?;
    o.finish()?;
    let is_text = matches!(kind, PropertyKind::String);
    let is_number = matches!(kind, PropertyKind::Integer | PropertyKind::Number);
    let textual = [
        ("first", !first.is_empty()),
        ("only", !only.is_empty()),
        ("min-length", min_length.is_some()),
        ("max-length", max_length.is_some()),
    ];
    for (key, present) in textual {
        if present && !is_text {
            return invalid(
                join(loc, key),
                format!("`{key}` is for text, and this property is not a string"),
            );
        }
    }
    for (key, present) in [("min", min.is_some()), ("max", max.is_some())] {
        if present && !is_number {
            return invalid(
                join(loc, key),
                format!("`{key}` is for a number, and this property is not an integer or a number"),
            );
        }
    }
    if !is_text && !is_number {
        return invalid(
            loc,
            "`check` is for a string, an integer or a number property",
        );
    }
    if textual.iter().all(|(_, present)| !present) && min.is_none() && max.is_none() {
        return invalid(
            loc,
            "the rule states nothing: give `first`, `only`, `min-length`, `max-length`, `min` or `max`",
        );
    }
    if let (Some(low), Some(high)) = (min, max)
        && low > high
    {
        return invalid(
            join(loc, "min"),
            "`min` is above `max`, so no value would pass",
        );
    }
    if let (Some(low), Some(high)) = (min_length, max_length)
        && low > high
    {
        return invalid(
            join(loc, "min-length"),
            "`min-length` is above `max-length`, so no value would pass",
        );
    }
    Ok(ValueRule {
        first,
        only,
        min_length,
        max_length,
        min,
        max,
        text,
    })
}

/// What the contract check says of `create.starts-as` ([`parse_starts_as`]), for a definition built another way:
/// loading says the first of these.
pub(crate) fn starts_as_problems(definition: &Definition) -> Vec<CreateIdProblem> {
    let mut out = Vec::new();
    let Some(create) = &definition.create else {
        return out;
    };
    for (name, value) in &create.starts_as {
        let here = format!("create.starts-as.{name}");
        let Some(property) = definition.property(name) else {
            out.push(CreateIdProblem {
                location: here,
                message: format!("there is no property `{name}`"),
            });
            continue;
        };
        if property.read.is_empty()
            || matches!(
                property.kind,
                PropertyKind::File { .. } | PropertyKind::Sealed { .. }
            )
        {
            out.push(CreateIdProblem {
                location: here,
                message: format!(
                    "`{name}` has no `read`, or is a file or a sealed value: a new item reads as a value only for a property Roblox reports"
                ),
            });
            continue;
        }
        if let Err(message) = normalize_desired(name, property, value) {
            out.push(CreateIdProblem {
                location: here,
                message,
            });
        }
    }
    out
}
