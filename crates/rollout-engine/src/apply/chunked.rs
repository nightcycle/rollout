//! A file sent in chunks ("A file sent in chunks" in `docs/13`): the five calls of Roblox's multipart upload, and the
//! requests to the storage URLs between them.
//!
//! What Roblox calls things is in the definition (`ChunkedCall`); nothing of it is here. The request that carries a
//! chunk to the storage is made by `Client::put_chunk`, which sends nothing that identifies the caller.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use base64::Engine as _;
use md5::Md5;
use rollout_resources::{ChunkedCall, ChunkedDef, FilePart, Md5Encoding, StartFile, chunk_plan};

use super::*;

/// A call whose file goes in chunks: the file is larger than the target's `above`.
pub(super) struct Chunking<'c> {
    pub(super) chunked: &'c ChunkedCall,
    pub(super) part: &'c FilePart,
}

impl Chunking<'_> {
    /// The ordinary call to make before the chunked one, without the file: an update that also writes something the
    /// start call cannot carry (it has no mask, so it carries only the file and what names the asset).
    pub(super) fn ordinary_first(&self, call: &WriteCall) -> Option<WriteCall> {
        if !self.chunked.content_only || !call.properties.iter().any(|p| *p != self.part.property) {
            return None;
        }
        let WriteBody::Multipart { fields, .. } = &call.body else {
            return None;
        };
        let mut ordinary = call.clone();
        ordinary.chunked = None;
        ordinary.body = WriteBody::Multipart {
            fields: fields.clone(),
            files: Vec::new(),
        };
        Some(ordinary)
    }
}

/// What reading the file through once found.
pub(super) struct ChunkFacts {
    content_type: String,
    size: u64,
    pub(super) sha256: String,
    md5: [u8; 16],
    plan: Vec<u64>,
}

/// One upload URL of the start call's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UrlEntry {
    chunk: u64,
    verb: String,
    url: String,
    offset: u64,
    length: u64,
    /// The URL's expiry as the answer gave it, for the reason a refused chunk gives. Not acted on.
    expires: Option<String>,
}

/// The size, SHA-256 and MD5 of a file, read through once a block at a time.
fn read_through(path: &Path) -> std::io::Result<(u64, String, [u8; 16])> {
    let mut file = File::open(path)?;
    let mut sha = Sha256::new();
    let mut md5 = Md5::new();
    let mut block = vec![0_u8; 1 << 20];
    let mut size: u64 = 0;
    loop {
        let read = file.read(&mut block)?;
        if read == 0 {
            break;
        }
        sha.update(&block[..read]);
        md5.update(&block[..read]);
        size += u64::try_from(read).unwrap_or(0);
    }
    let sha256 = sha.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let mut digest = [0_u8; 16];
    digest.copy_from_slice(&md5.finalize());
    Ok((size, sha256, digest))
}

fn encode_md5(digest: &[u8; 16], encoding: Md5Encoding) -> String {
    match encoding {
        Md5Encoding::Base64 => base64::engine::general_purpose::STANDARD.encode(digest),
        Md5Encoding::Hex => digest.iter().map(|b| format!("{b:02x}")).collect(),
    }
}

/// The bytes `[offset, offset + length)` of the file.
fn read_chunk(file: &mut File, offset: u64, length: u64) -> std::io::Result<Vec<u8>> {
    let length = usize::try_from(length)
        .map_err(|_| std::io::Error::other("the chunk is larger than this machine can hold"))?;
    file.seek(SeekFrom::Start(offset))?;
    let mut data = vec![0_u8; length];
    file.read_exact(&mut data)?;
    Ok(data)
}

/// A failure that happened before the upload was completed: nothing was made, whatever the call that failed was.
fn nothing_made(sent: Sent) -> Sent {
    match sent {
        Sent::Failed(message, status, _) => Sent::Failed(message, status, Fate::Refused),
        other => other,
    }
}

fn refused(message: String) -> Sent {
    Sent::Failed(message, None, Fate::Refused)
}

/// The upload URLs of a start answer, checked: each is `https://` and `PUT`, each chunk number is there once, and
/// together the ranges are the chunks of the plan that was sent, in order, with no gap and no overlap. In the order of
/// the file.
fn check_urls(
    mut entries: Vec<UrlEntry>,
    plan: &[u64],
    start_op: &str,
) -> Result<Vec<UrlEntry>, String> {
    if entries.is_empty() {
        return Err(format!("{start_op}: the answer gave no upload URLs"));
    }
    for entry in &entries {
        if !entry
            .url
            .get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
        {
            return Err(format!(
                "{start_op}: the upload URL for chunk {} is not an https:// URL, and rollout sends a chunk only to one",
                entry.chunk
            ));
        }
        if !entry.verb.eq_ignore_ascii_case("PUT") {
            return Err(format!(
                "{start_op}: the upload URL for chunk {} names the verb {}, and rollout sends a chunk only with PUT",
                entry.chunk, entry.verb
            ));
        }
    }
    entries.sort_by_key(|entry| (entry.offset, entry.chunk));
    for pair in entries.windows(2) {
        if pair[0].chunk == pair[1].chunk {
            return Err(format!(
                "{start_op}: the answer gave two upload URLs for chunk {}",
                pair[0].chunk
            ));
        }
    }
    if entries.len() != plan.len() {
        return Err(format!(
            "{start_op}: the answer gave {} upload URLs for a file sent as {} chunks",
            entries.len(),
            plan.len()
        ));
    }
    let mut expected_offset: u64 = 0;
    for (entry, planned) in entries.iter().zip(plan) {
        if entry.offset != expected_offset {
            return Err(format!(
                "{start_op}: the upload URLs do not tile the file: chunk {} starts at byte {} where byte {expected_offset} should start",
                entry.chunk, entry.offset
            ));
        }
        if entry.length != *planned {
            return Err(format!(
                "{start_op}: the upload URLs do not match the chunk plan: chunk {} is {} bytes where the plan sent has {planned}",
                entry.chunk, entry.length
            ));
        }
        expected_offset = expected_offset.saturating_add(entry.length);
    }
    Ok(entries)
}

impl<T: Transport, C: Clock, S: StateStore> Applier<'_, '_, T, C, S> {
    /// Whether the call's file goes in chunks: the target has a `chunked` block, the call carries exactly one file, and
    /// the file has more bytes than `above`. A file that cannot be measured is left to the ordinary call, which says why.
    pub(super) fn chunking<'c>(&self, call: &'c WriteCall) -> Option<Chunking<'c>> {
        let chunked = call.chunked.as_ref()?;
        let WriteBody::Multipart { files, .. } = &call.body else {
            return None;
        };
        let [part] = files.as_slice() else {
            return None;
        };
        let size = std::fs::metadata(self.input.project_dir.join(&part.path))
            .ok()?
            .len();
        (size > chunked.def.above).then_some(Chunking { chunked, part })
    }

    /// Read the file through once for its size, hash and checksum, and check it is the file the plan saw.
    pub(super) fn chunk_facts(
        &self,
        call: &WriteCall,
        chunking: &Chunking<'_>,
    ) -> Result<ChunkFacts, String> {
        let part = chunking.part;
        let file_name = file_name_of(&part.path);
        let content_type = match call.content_type_of(&part.property, &file_name) {
            Ok(Some(content_type)) => content_type,
            Ok(None) => content_type_for(&file_name).to_owned(),
            Err(accepted) => {
                return Err(format!(
                    "not sent: {file_name} is not a file `{}` accepts; Roblox accepts only {accepted}",
                    part.property
                ));
            }
        };
        let (size, sha256, md5) = read_through(&self.input.project_dir.join(&part.path))
            .map_err(|e| format!("{}: could not read the file: {e}", part.path))?;
        self.matches_plan(&part.property, &part.path, &sha256)?;
        let plan = chunk_plan(size, chunking.chunked.def.chunk_size)
            .map_err(|reason| format!("not sent: {} {reason}", part.path))?;
        Ok(ChunkFacts {
            content_type,
            size,
            sha256,
            md5,
            plan,
        })
    }

    /// Send the file through the five calls. If anything fails once the start call has answered, the upload is aborted,
    /// once; the abort's own failure is a warning. The failure that is returned is the first.
    pub(super) async fn send_in_chunks(
        &mut self,
        call: &WriteCall,
        chunking: &Chunking<'_>,
        facts: ChunkFacts,
        hashes: Vec<(String, String)>,
        tolerate: bool,
    ) -> Sent {
        let mut operation: Option<String> = None;
        match self
            .upload_in_chunks(call, chunking, &facts, &mut operation)
            .await
        {
            Ok(outcome) => self.made(call, outcome, hashes, tolerate),
            Err(sent) => {
                if let Some(operation) = operation {
                    self.abort_upload(&chunking.chunked.def, &operation).await;
                }
                sent
            }
        }
    }

    /// The lock held, time enough, and the options a request is sent with.
    async fn go(&mut self) -> Result<CallOptions, Sent> {
        if !self.keep_lock().await {
            return Err(Sent::Failed(self.lost_message(), None, Fate::NotSent));
        }
        if self.out_of_time {
            return Err(Sent::Failed(OUT_OF_TIME.to_owned(), None, Fate::NotSent));
        }
        match self.dispatch_by() {
            Dispatch::Go(held) => Ok(held),
            Dispatch::Lost => Err(Sent::Failed(self.lost_message(), None, Fate::NotSent)),
            Dispatch::TooShort => Err(Sent::Failed(OUT_OF_TIME.to_owned(), None, Fate::NotSent)),
        }
    }

    /// Start the upload, send each chunk and record it, complete the upload and wait for its operation. `operation`
    /// is set as soon as the start call has named it: from then on a failure aborts the upload, until the completion is accepted.
    async fn upload_in_chunks(
        &mut self,
        call: &WriteCall,
        chunking: &Chunking<'_>,
        facts: &ChunkFacts,
        operation: &mut Option<String>,
    ) -> Result<CallOutcome, Sent> {
        let chunked = chunking.chunked;
        let def = &chunked.def;
        let body = chunked
            .start_body(&StartFile {
                content_type: facts.content_type.clone(),
                size: facts.size,
                md5: def
                    .start
                    .md5
                    .as_ref()
                    .map(|(_, encoding)| encode_md5(&facts.md5, *encoding)),
                chunk_plan: facts.plan.clone(),
            })
            .map_err(|reason| {
                Sent::Failed(
                    format!(
                        "{}: the start body could not be built: {reason}",
                        def.start.op
                    ),
                    None,
                    Fate::NotSent,
                )
            })?;

        // 1. Start: Roblox names the operation and the URLs.
        let held = self.go().await?;
        let started = match self
            .client
            .call(
                &def.start.op,
                &chunked.start_params,
                CallBody::Json(body),
                &held,
            )
            .await
        {
            Ok(started) => started,
            Err(error) => return Err(nothing_made(self.failure_of(error))),
        };
        if self.lease_ended() {
            return Err(refused(LEASE_ENDED_IN_FLIGHT.to_owned()));
        }
        let named = self.read_operation(&started, def).map_err(refused)?;
        *operation = Some(named.clone());
        let entries = self
            .read_urls(&started, def)
            .and_then(|entries| check_urls(entries, &facts.plan, &def.start.op))
            .map_err(refused)?;

        // 2. Each chunk: its bytes to the storage, then its record to Roblox.
        let path = self.input.project_dir.join(&chunking.part.path);
        let mut file = File::open(&path).map_err(|e| {
            refused(format!(
                "{}: could not read the file: {e}",
                chunking.part.path
            ))
        })?;
        let total = entries.len();
        for entry in &entries {
            let held = self.go().await.map_err(nothing_made)?;
            let data = read_chunk(&mut file, entry.offset, entry.length).map_err(|e| {
                refused(format!(
                    "{}: could not read bytes {} to {} for chunk {}: {e}; the file may have changed since the plan",
                    chunking.part.path,
                    entry.offset,
                    entry.offset.saturating_add(entry.length),
                    entry.chunk
                ))
            })?;
            let answer = match self
                .client
                .put_chunk(&entry.url, &entry.verb, data, &held)
                .await
            {
                Ok(answer) => answer,
                Err(error) if error.ran_out_of_time().is_some() => {
                    return Err(nothing_made(self.failure_of(error)));
                }
                Err(error) => {
                    return Err(refused(format!(
                        "chunk {} of {total} could not be sent: {error}",
                        entry.chunk
                    )));
                }
            };
            if self.lease_ended() {
                return Err(refused(LEASE_ENDED_IN_FLIGHT.to_owned()));
            }
            if !answer.is_success() {
                let expiry = match (&entry.expires, &def.url.expires) {
                    (Some(value), Some(pointer)) => {
                        format!(" (the upload URL's `{pointer}` was {value})")
                    }
                    _ => String::new(),
                };
                return Err(refused(format!(
                    "chunk {} of {total} was refused by the storage: HTTP {}{expiry}",
                    entry.chunk, answer.status
                )));
            }
            let Some(etag) = answer.etag else {
                return Err(refused(format!(
                    "chunk {} of {total}: the storage answered without an ETag header, which the call that records the chunk needs",
                    entry.chunk
                )));
            };
            let body = chunked
                .chunk_done_body(entry.chunk, &etag)
                .map_err(|reason| {
                    refused(format!(
                        "{}: the body could not be built: {reason}",
                        def.chunk_done.op
                    ))
                })?;
            let mut params = Map::new();
            params.insert(def.chunk_done.param.clone(), Value::String(named.clone()));
            let held = self.go().await.map_err(nothing_made)?;
            if let Err(error) = self
                .client
                .call(&def.chunk_done.op, &params, CallBody::Json(body), &held)
                .await
            {
                return Err(nothing_made(self.failure_of(error)));
            }
            if self.lease_ended() {
                return Err(refused(LEASE_ENDED_IN_FLIGHT.to_owned()));
            }
        }

        // 3. Done: the answer is an operation, waited for as the one call's is.
        let mut params = Map::new();
        params.insert(def.done.param.clone(), Value::String(named));
        let held = self.go().await.map_err(nothing_made)?;
        let completed = match self
            .client
            .call(&def.done.op, &params, CallBody::None, &held)
            .await
        {
            Ok(completed) => completed,
            Err(error) => return Err(self.failure_of(error)),
        };
        // The completion was accepted: the upload is complete on the storage's side, and Roblox documents nothing about
        // aborting it now. From here a failure is the ordinary upload's wait failure, with its fate, and no abort is sent.
        *operation = None;
        if self.lease_ended() {
            self.note_late_create_id(call, &completed);
            return Err(Sent::Failed(
                LEASE_ENDED_IN_FLIGHT.to_owned(),
                None,
                Fate::Unknown,
            ));
        }
        match &call.wait {
            Some(wait) => match Box::pin(self.wait_for(call, wait, completed)).await {
                Ok(finished) if self.lease_ended() => {
                    self.note_late_create_id(call, &finished);
                    Err(Sent::Failed(
                        LEASE_ENDED_IN_FLIGHT.to_owned(),
                        None,
                        Fate::Unknown,
                    ))
                }
                Ok(finished) => Ok(finished),
                Err((message, fate)) => Err(Sent::Failed(message, None, fate)),
            },
            None => Ok(completed),
        }
    }

    /// The ID of the upload's operation, from the start call's answer.
    fn read_operation(
        &mut self,
        started: &CallOutcome,
        def: &ChunkedDef,
    ) -> Result<String, String> {
        let nothing = || {
            format!(
                "{}: the answer named no operation at `{}`, so the upload cannot be continued",
                def.start.op, def.start.operation
            )
        };
        let Some(json) = &started.json else {
            return Err(nothing());
        };
        let found = Reader::new(json, def.start.op.clone(), &mut self.warnings)
            .id(&def.start.operation)
            .known()
            .ok_or_else(nothing)?;
        let id = def
            .start
            .operation_prefix
            .as_deref()
            .and_then(|prefix| found.strip_prefix(prefix))
            .unwrap_or(&found)
            .to_owned();
        if id.is_empty() {
            Err(nothing())
        } else {
            Ok(id)
        }
    }

    /// The upload URLs of the start call's answer, each read one field at a time.
    fn read_urls(
        &mut self,
        started: &CallOutcome,
        def: &ChunkedDef,
    ) -> Result<Vec<UrlEntry>, String> {
        let none = || format!("{}: the answer gave no upload URLs", def.start.op);
        let Some(json) = &started.json else {
            return Err(none());
        };
        let list = Reader::new(json, def.start.op.clone(), &mut self.warnings)
            .array(&def.start.urls)
            .known()
            .ok_or_else(none)?;
        let names = &def.url;
        let mut entries = Vec::with_capacity(list.len());
        for (index, element) in list.iter().enumerate() {
            let mut reader = Reader::new(element, def.start.op.clone(), &mut self.warnings);
            let unusable = |what: &str, pointer: &str| {
                format!(
                    "{}: upload URL {} of the answer has no usable {what} (`{pointer}`)",
                    def.start.op,
                    index + 1
                )
            };
            // A number the answer leaves out when it is zero, where the definition says so: absent is 0. A null or a
            // mistyped value is still unusable.
            let zero = |name: &str, pointer: &str| {
                names.omitted_when_zero.iter().any(|n| n == name)
                    && element.pointer(pointer).is_none()
            };
            let chunk = if zero("chunk", &names.chunk) {
                0
            } else {
                reader
                    .unsigned(&names.chunk)
                    .known()
                    .ok_or_else(|| unusable("chunk number", &names.chunk))?
            };
            let verb = reader
                .string(&names.verb)
                .known()
                .filter(|verb| !verb.trim().is_empty())
                .ok_or_else(|| {
                    format!(
                        "{}: the upload URL for chunk {chunk} names no verb, and rollout sends a chunk only with PUT",
                        def.start.op
                    )
                })?;
            let url = reader
                .string(&names.url)
                .known()
                .filter(|url| !url.trim().is_empty())
                .ok_or_else(|| unusable("URL", &names.url))?;
            let offset = if zero("offset", &names.offset) {
                0
            } else {
                reader
                    .unsigned(&names.offset)
                    .known()
                    .ok_or_else(|| unusable("start position", &names.offset))?
            };
            let length = if zero("length", &names.length) {
                0
            } else {
                reader
                    .unsigned(&names.length)
                    .known()
                    .ok_or_else(|| unusable("length", &names.length))?
            };
            let expires = names
                .expires
                .as_deref()
                .and_then(|pointer| reader.string(pointer).known());
            entries.push(UrlEntry {
                chunk,
                verb,
                url,
                offset,
                length,
                expires,
            });
        }
        Ok(entries)
    }

    /// Abort the upload, once. A failure to abort is a warning: the resource has failed already, with its first reason.
    async fn abort_upload(&mut self, def: &ChunkedDef, operation: &str) {
        let held = match self.go().await {
            Ok(held) => held,
            Err(sent) => {
                let why = match sent {
                    Sent::Failed(message, ..) | Sent::NotMade(message) => message,
                    Sent::Made(..) => String::new(),
                };
                self.abort_warning(def, format!("the abort was not sent: {why}"));
                return;
            }
        };
        let mut params = Map::new();
        params.insert(def.abort.param.clone(), Value::String(operation.to_owned()));
        if let Err(error) = self
            .client
            .call(&def.abort.op, &params, CallBody::None, &held)
            .await
        {
            self.abort_warning(def, error.to_string());
        }
    }

    fn abort_warning(&mut self, def: &ChunkedDef, found: String) {
        self.warnings.push(Warning {
            context: def.abort.op.clone(),
            pointer: "(the call)".to_owned(),
            expected: "the abort of the upload to be accepted".to_owned(),
            found,
        });
    }
}
