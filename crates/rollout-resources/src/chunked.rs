//! A file sent in chunks: the typed form of the `chunked` key of a write target and its parser ("A file sent in
//! chunks" in `docs/13`).
//!
//! Every name here that Roblox knows (the operations, the fields of the start call's body and answer, the fields of
//! an upload URL) is read from the definition. None is in Rust.

use serde_json::{Map, Value};

use crate::definition::{Obj, ParamValue, Parsed, describe, invalid, parse_params_with};
use crate::writes::{WRITE, is_position, segments};

/// How the MD5 checksum of the file is written in the start call: the digest is 16 bytes, and the document does not say
/// how Roblox wants them as text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Md5Encoding {
    /// Standard base64, with padding.
    Base64,
    /// Lower-case hexadecimal.
    Hex,
}

impl Md5Encoding {
    /// The word a definition writes: `base64` or `hex`.
    pub fn name(self) -> &'static str {
        match self {
            Md5Encoding::Base64 => "base64",
            Md5Encoding::Hex => "hex",
        }
    }
}

/// `chunked`, on `create` or an update target: a file larger than `above` bytes is sent through five calls instead of
/// one.
#[derive(Debug, Clone, PartialEq)]
pub struct ChunkedDef {
    /// Files of more bytes than this go in chunks; a file of this size or less goes in the target's one call.
    pub above: u64,
    /// The size of every chunk but the last, in bytes.
    pub chunk_size: u64,
    pub start: ChunkStart,
    pub url: ChunkUrl,
    pub chunk_done: ChunkDone,
    pub done: OperationCall,
    pub abort: OperationCall,
}

/// The call that starts the upload and names the URLs the chunks go to.
#[derive(Debug, Clone, PartialEq)]
pub struct ChunkStart {
    pub op: String,
    pub params: Vec<(String, ParamValue)>,
    /// The form field of the target's own call whose JSON document is the asset: the start body carries the same
    /// document at `asset`.
    pub form_field: String,
    /// Where in the start body the asset document goes.
    pub asset: String,
    /// Where in the start body the file's content type goes.
    pub content_type: String,
    /// Where the file's size in bytes goes, as a JSON number.
    pub size: String,
    /// Where the file's MD5 checksum goes, as text, and how it is written. `None`: the checksum is not sent.
    pub md5: Option<(String, Md5Encoding)>,
    /// Where the chunk plan goes: a list of the chunks' sizes in bytes, as JSON numbers.
    pub chunk_plan: String,
    /// Pointer, in the start call's answer, to the ID of the operation.
    pub operation: String,
    /// A prefix the answer may put before the ID, which is taken off (`operations/`).
    pub operation_prefix: Option<String>,
    /// Pointer, in the answer, to the list of upload URLs.
    pub urls: String,
}

/// Where the fields of one upload URL are, in an element of the start call's list of them.
#[derive(Debug, Clone, PartialEq)]
pub struct ChunkUrl {
    pub verb: String,
    pub url: String,
    pub chunk: String,
    /// The position of the chunk's first byte in the file.
    pub offset: String,
    /// The chunk's size in bytes.
    pub length: String,
    /// When the URL stops working. Not acted on: only said, in the reason a refused chunk gives.
    pub expires: Option<String>,
    /// The number fields (`chunk`, `offset`, `length`) the answer leaves out when they are zero (proto3 JSON does):
    /// one named here that is absent reads as 0. A null or mistyped value is still refused.
    pub omitted_when_zero: Vec<String>,
}

/// The call that records one chunk as uploaded.
#[derive(Debug, Clone, PartialEq)]
pub struct ChunkDone {
    pub op: String,
    /// The parameter that takes the operation's ID.
    pub param: String,
    /// Where in the body the chunk's number goes, as a JSON number.
    pub chunk: String,
    /// Where in the body the `ETag` the storage answered goes, as text, as it was received.
    pub etag: String,
}

/// A call with the operation's ID as its one parameter and no body: the call that completes the upload, and the one
/// that aborts it.
#[derive(Debug, Clone, PartialEq)]
pub struct OperationCall {
    pub op: String,
    pub param: String,
}

/// The facts of a file, as the start body carries them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartFile {
    pub content_type: String,
    pub size: u64,
    /// The checksum as the definition's encoding writes it; `None` when the definition sends none.
    pub md5: Option<String>,
    pub chunk_plan: Vec<u64>,
}

/// A chunked upload as one call carries it: the definition, the start call's resolved parameters and the asset document
/// the start body carries.
#[derive(Debug, Clone, PartialEq)]
pub struct ChunkedCall {
    pub def: ChunkedDef,
    /// The resolved parameters of the start call.
    pub start_params: Map<String, Value>,
    /// The JSON document the start body carries at `start.asset`. For a create, what the ordinary call carries in its
    /// form field `start.form-field`; for an update target, only what the target's `fixed` puts there, since the start
    /// call has no mask and so cannot say which fields change.
    pub asset: Value,
    /// The target is an update target: the start body carries only what identifies the asset, and every other property
    /// the call writes goes in the ordinary call, made first and without the file.
    pub content_only: bool,
}

/// The most chunks rollout plans for one file. A guard against a plan that would ask for millions of entries (a
/// chunk size of one byte), not a number from Roblox's document.
pub const MAX_CHUNKS: u64 = 10_000;

/// The sizes of the chunks of a file of `size` bytes: every one `chunk_size` but the last, which holds what is left.
/// `Err` when the file has no bytes, `chunk_size` is zero, or the file would need more than [`MAX_CHUNKS`].
pub fn chunk_plan(size: u64, chunk_size: u64) -> Result<Vec<u64>, String> {
    if chunk_size == 0 {
        return Err("the chunk size is zero".to_owned());
    }
    if size == 0 {
        return Err("the file has no bytes".to_owned());
    }
    let count = size.div_ceil(chunk_size);
    if count > MAX_CHUNKS {
        return Err(format!(
            "a file of {size} bytes in chunks of {chunk_size} would be {count} chunks, and rollout plans for at most {MAX_CHUNKS}"
        ));
    }
    let mut plan = Vec::new();
    let mut left = size;
    while left > 0 {
        let take = left.min(chunk_size);
        plan.push(take);
        left -= take;
    }
    Ok(plan)
}

impl ChunkedCall {
    /// The start call's body: the asset document, and the file's facts, each at the pointer the definition names.
    pub fn start_body(&self, file: &StartFile) -> Result<Value, String> {
        let start = &self.def.start;
        let mut body = Value::Object(Map::new());
        put(&mut body, &start.asset, self.asset.clone())?;
        put(
            &mut body,
            &start.content_type,
            Value::String(file.content_type.clone()),
        )?;
        put(&mut body, &start.size, Value::from(file.size))?;
        if let (Some((pointer, _)), Some(md5)) = (&start.md5, &file.md5) {
            put(&mut body, pointer, Value::String(md5.clone()))?;
        }
        put(
            &mut body,
            &start.chunk_plan,
            Value::Array(file.chunk_plan.iter().map(|n| Value::from(*n)).collect()),
        )?;
        Ok(body)
    }

    /// The body of the call that records one chunk.
    pub fn chunk_done_body(&self, chunk: u64, etag: &str) -> Result<Value, String> {
        let done = &self.def.chunk_done;
        let mut body = Value::Object(Map::new());
        put(&mut body, &done.chunk, Value::from(chunk))?;
        put(&mut body, &done.etag, Value::String(etag.to_owned()))?;
        Ok(body)
    }
}

/// Set `value` at `pointer` in `root`, making the objects on the way.
fn put(root: &mut Value, pointer: &str, value: Value) -> Result<(), String> {
    let path = segments(pointer);
    let Some((last, parents)) = path.split_last() else {
        return Err("a pointer here must name a field".to_owned());
    };
    let mut at = root;
    for segment in parents {
        let Value::Object(map) = at else {
            return Err(format!(
                "`{pointer}` goes through something that is not an object"
            ));
        };
        at = map
            .entry(segment.clone())
            .or_insert_with(|| Value::Object(Map::new()));
    }
    let Value::Object(map) = at else {
        return Err(format!(
            "`{pointer}` goes through something that is not an object"
        ));
    };
    if map.insert(last.clone(), value).is_some() {
        return Err(format!("`{pointer}` is set twice"));
    }
    Ok(())
}

/// A whole number of at least `min` bytes.
fn count(o: &mut Obj<'_>, key: &'static str, min: u64) -> Parsed<u64> {
    let loc = o.at(key);
    match o.raw(key) {
        None => invalid(loc, "required key is missing"),
        Some(Value::Number(n)) => match n.as_u64() {
            Some(found) if found >= min => Ok(found),
            _ => invalid(
                loc,
                format!("expected a whole number of bytes, {min} or more, found {n}"),
            ),
        },
        Some(other) => invalid(
            loc,
            format!(
                "expected a whole number of bytes, found {}",
                describe(other)
            ),
        ),
    }
}

/// A pointer that names a field of a body: not the whole body, and no position in a list.
fn field(o: &mut Obj<'_>, key: &'static str) -> Parsed<String> {
    let loc = o.at(key);
    let pointer = o.required_pointer(key)?;
    check_field(&pointer, &loc)?;
    Ok(pointer)
}

fn check_field(pointer: &str, loc: &str) -> Parsed<()> {
    if pointer.is_empty() {
        return invalid(
            loc.to_owned(),
            "a pointer here must name a field, not the whole body",
        );
    }
    if segments(pointer).iter().any(|s| is_position(s)) {
        return invalid(
            loc.to_owned(),
            "a pointer here must name fields, not a position in a list",
        );
    }
    Ok(())
}

/// A call that has an operation and the parameter that takes the operation's ID.
fn operation_call(value: Option<&Value>, loc: &str) -> Parsed<OperationCall> {
    let Some(value) = value else {
        return invalid(loc.to_owned(), "required key is missing");
    };
    let mut o = Obj::new(value, loc)?;
    let op = o.required_string("op")?;
    let param = o.required_string("param")?;
    o.finish()?;
    Ok(OperationCall { op, param })
}

/// Parse `chunked` ("A file sent in chunks" in `docs/13`).
pub(crate) fn parse_chunked(value: &Value, loc: &str) -> Parsed<ChunkedDef> {
    let mut o = Obj::new(value, loc)?;
    let above = count(&mut o, "above", 0)?;
    let chunk_size = count(&mut o, "chunk-size", 1)?;
    let start_loc = o.at("start");
    let start = match o.raw("start") {
        Some(value) => parse_start(value, &start_loc)?,
        None => return invalid(start_loc, "required key is missing"),
    };
    let url_loc = o.at("url");
    let url = match o.raw("url") {
        Some(value) => parse_url(value, &url_loc)?,
        None => return invalid(url_loc, "required key is missing"),
    };
    let done_loc = o.at("chunk-done");
    let chunk_done = match o.raw("chunk-done") {
        Some(value) => parse_chunk_done(value, &done_loc)?,
        None => return invalid(done_loc, "required key is missing"),
    };
    let complete_loc = o.at("done");
    let done = operation_call(o.raw("done"), &complete_loc)?;
    let abort_loc = o.at("abort");
    let abort = operation_call(o.raw("abort"), &abort_loc)?;
    o.finish()?;
    Ok(ChunkedDef {
        above,
        chunk_size,
        start,
        url,
        chunk_done,
        done,
        abort,
    })
}

fn parse_start(value: &Value, loc: &str) -> Parsed<ChunkStart> {
    let mut o = Obj::new(value, loc)?;
    let op = o.required_string("op")?;
    let params = parse_params_with(o.raw("params"), &o.at("params"), WRITE)?;
    let form_field = o.required_string("form-field")?;
    let mut places: Vec<(&'static str, String)> = Vec::new();
    let asset = field(&mut o, "asset")?;
    places.push(("asset", asset.clone()));
    let content_type = field(&mut o, "content-type")?;
    places.push(("content-type", content_type.clone()));
    let size = field(&mut o, "size")?;
    places.push(("size", size.clone()));
    let md5_loc = o.at("md5");
    let md5_pointer = match o.raw("md5") {
        None => None,
        Some(_) => Some(field(&mut o, "md5")?),
    };
    let encoding_loc = o.at("md5-encoding");
    let encoding = match o.raw("md5-encoding") {
        None => None,
        Some(Value::String(text)) if text == "base64" => Some(Md5Encoding::Base64),
        Some(Value::String(text)) if text == "hex" => Some(Md5Encoding::Hex),
        Some(other) => {
            return invalid(
                encoding_loc,
                format!("expected `base64` or `hex`, found {}", describe(other)),
            );
        }
    };
    let md5 = match (md5_pointer, encoding) {
        (Some(pointer), Some(encoding)) => {
            places.push(("md5", pointer.clone()));
            Some((pointer, encoding))
        }
        (Some(_), None) => {
            return invalid(
                encoding_loc,
                "`md5` needs `md5-encoding`: `base64` or `hex`; the document does not say which Roblox takes",
            );
        }
        (None, Some(_)) => {
            return invalid(
                md5_loc,
                "`md5-encoding` needs `md5`, the place the checksum goes",
            );
        }
        (None, None) => None,
    };
    let chunk_plan = field(&mut o, "chunk-plan")?;
    places.push(("chunk-plan", chunk_plan.clone()));
    for (i, (name, pointer)) in places.iter().enumerate() {
        for (other, other_pointer) in places.iter().take(i) {
            if crate::contract::is_pointer_prefix(pointer, other_pointer)
                || crate::contract::is_pointer_prefix(other_pointer, pointer)
            {
                return invalid(
                    o.at(name),
                    format!(
                        "`{pointer}` is the same place as, or inside, `{other}`'s `{other_pointer}`: each of these goes to a place of its own in the start body"
                    ),
                );
            }
        }
    }
    let operation = o.required_pointer("operation")?;
    let operation_prefix = o.string("operation-prefix")?;
    let urls = o.required_pointer("urls")?;
    if urls.is_empty() {
        return invalid(o.at("urls"), "a pointer here must name a field");
    }
    o.finish()?;
    Ok(ChunkStart {
        op,
        params,
        form_field,
        asset,
        content_type,
        size,
        md5,
        chunk_plan,
        operation,
        operation_prefix,
        urls,
    })
}

fn parse_url(value: &Value, loc: &str) -> Parsed<ChunkUrl> {
    let mut o = Obj::new(value, loc)?;
    let verb = field(&mut o, "verb")?;
    let url = field(&mut o, "url")?;
    let chunk = field(&mut o, "chunk")?;
    let offset = field(&mut o, "offset")?;
    let length = field(&mut o, "length")?;
    let expires = match o.raw("expires") {
        None => None,
        Some(_) => Some(field(&mut o, "expires")?),
    };
    let zero_loc = o.at("omitted-when-zero");
    let omitted_when_zero = match o.raw("omitted-when-zero") {
        None => Vec::new(),
        Some(Value::Array(items)) => {
            let mut names: Vec<String> = Vec::new();
            for item in items {
                match item.as_str() {
                    Some(name @ ("chunk" | "offset" | "length")) => {
                        if names.iter().any(|n| n == name) {
                            return invalid(zero_loc, format!("`{name}` is named twice"));
                        }
                        names.push(name.to_owned());
                    }
                    _ => {
                        return invalid(
                            zero_loc,
                            format!(
                                "expected `chunk`, `offset` or `length`, found {}",
                                describe(item)
                            ),
                        );
                    }
                }
            }
            names
        }
        Some(other) => {
            return invalid(
                zero_loc,
                format!("expected a list of names, found {}", describe(other)),
            );
        }
    };
    o.finish()?;
    Ok(ChunkUrl {
        verb,
        url,
        chunk,
        offset,
        length,
        expires,
        omitted_when_zero,
    })
}

fn parse_chunk_done(value: &Value, loc: &str) -> Parsed<ChunkDone> {
    let mut o = Obj::new(value, loc)?;
    let op = o.required_string("op")?;
    let param = o.required_string("param")?;
    let chunk = field(&mut o, "chunk")?;
    let etag = field(&mut o, "etag")?;
    if crate::contract::is_pointer_prefix(&chunk, &etag)
        || crate::contract::is_pointer_prefix(&etag, &chunk)
    {
        return invalid(
            o.at("etag"),
            format!(
                "`{etag}` is the same place as, or inside, `chunk`'s `{chunk}`: each goes to a place of its own in the body"
            ),
        );
    }
    o.finish()?;
    Ok(ChunkDone {
        op,
        param,
        chunk,
        etag,
    })
}
