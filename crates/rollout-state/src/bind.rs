use crate::format::{FileBinding, ResourceState, State, UNREAD_FILE_IDENTITY, is_record_address};
use crate::lock::{acquire_lock, release_lock};
use crate::rollback::RollbackOptions;
use crate::store::{StateStore, StoreError};

/// Why a binding was not made or forgotten.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BindError {
    /// A singleton, such as `experience`, is always the experience: there is nothing to adopt.
    #[error(
        "`{0}` cannot be bound or unbound by hand: only labelled resources, such as assets.logo, can"
    )]
    NotLabelled(String),
    #[error("the ID to bind must not be empty")]
    EmptyId,
    /// The address already stands for an item, and the bind would have it stand for another: that
    /// replaces the binding, and the item `id` stays on Roblox with nothing to remember it by.
    #[error(
        "`{address}` is already bound to {id}; run `rollout state unbind {address}` first if it should stand for something else, or pass --force to replace the binding. Either way {id} stays on Roblox, unmanaged: rollout stops managing it, and nothing removes it."
    )]
    AlreadyBound { address: String, id: String },
    /// Another address of the same section is bound to the ID already (`other`, the first of them
    /// by address). Binding this one to it too makes two labels stand for one item, and taking the
    /// one out of the project removes the item the other still wants. `pending` is whether
    /// `address` has a create that was started and never recorded: that create may be the very
    /// item, which has its label already, and the record is what to clear. `in_project` is whether
    /// `address` is named in the project too, which only the caller can see (see
    /// [`BindError::with_address_in_project`]): the library says `false`. The record is then not
    /// what to clear first, since the next apply would create the label again.
    #[error("{}", bound_elsewhere_text(address, id, other, *pending, *in_project))]
    BoundElsewhere {
        address: String,
        id: String,
        other: String,
        pending: bool,
        in_project: bool,
    },
    /// State has no binding for the address.
    #[error("`{0}` is not bound in state, so there is nothing to forget")]
    NotBound(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// What a bind or an unbind did.
#[derive(Debug, Clone, PartialEq)]
pub struct Rebound {
    /// The ID the address was bound to (unbind) or is now bound to (bind).
    pub id: String,
    /// The version that was current before, or `None` when there was no state.
    pub replaced: Option<String>,
    /// The version the new state was saved as.
    pub version: String,
    /// The state as saved.
    pub state: State,
    /// The address had a pending create (a create whose outcome was never recorded), and that
    /// entry is gone now. For an unbind of an address that was only pending, `id` is empty.
    pub cleared_pending: bool,
    /// The ID the address was bound to, when the bind replaced that binding with another ID
    /// ([`rebind_binding`]). The item stays on Roblox, and nothing manages it any more. `None` for
    /// anything else: an address that was not bound, or one bound to the very ID it was given, and
    /// every unbind.
    pub previous_id: Option<String>,
    /// The other address of the same section that is bound to this very ID, when the bind made two
    /// addresses stand for one item ([`rebind_binding`] does, and [`bind_binding`] refuses). The
    /// first of them by address. `None` for anything else, and for every unbind.
    pub shared_with: Option<String>,
    /// The address that now records the item the address was bound to, when the bind settled a
    /// replacement a run started for a kind that keeps the old item until the new one is approved.
    pub kept_old: Option<String>,
    /// The file properties whose record the bind carried over from the create that was started.
    pub carried_files: Vec<String>,
    /// The file properties the bind recorded as the item's own because it was asked to (`rollout state
    /// bind --file-is-current`): each has the hash of the file the project names now, and the identity
    /// [`UNREAD_FILE_IDENTITY`], which the first apply that reads the item replaces with the live one.
    pub adopted_files: Vec<String>,
    /// The file properties whose record the bind put back on the label: the label was bound back to the
    /// old item of a replacement that a record keeps, and the record has the file record the old item had.
    pub restored_files: Vec<String>,
    /// The address that now records the item the label was bound to before, when the bind put the old item
    /// of a replacement back on the label: the item the replacement made is recorded there, and the next
    /// plan removes it, as it removes any item the project does not have.
    pub kept_new: Option<String>,
    /// The records of an item a label was bound back from (`~dropped`) that the bind forgot, because the
    /// label is bound to the item such a record holds: the record would have had the next plan remove the
    /// item the label stands for.
    pub settled_dropped: Vec<String>,
}

impl BindError {
    /// Say that the address the bind was for is, or is not, named in the project. The library reads
    /// no project, so it cannot tell, and leaves the refusal as it is for an address that is not;
    /// the caller that can see `rollout.yml` says so. It changes the advice of
    /// [`BindError::BoundElsewhere`] for an address with a create that was started and never
    /// recorded, and nothing else.
    #[must_use]
    pub fn with_address_in_project(self, named: bool) -> Self {
        match self {
            Self::BoundElsewhere {
                address,
                id,
                other,
                pending,
                ..
            } => Self::BoundElsewhere {
                address,
                id,
                other,
                pending,
                in_project: named,
            },
            other => other,
        }
    }
}

/// What `rollout state bind` says when another address of the section has the ID.
///
/// For an address with a create that was started and never recorded, the record is what to clear,
/// since the create may be the very item, which has a label already. But when the address is still
/// in the project, a record cleared first lets the next apply create it again: Roblox then answers
/// with the same item (a campaign's create is deduplicated by a key for a day), which apply refuses
/// to bind under a second label, or makes another, which most kinds cannot delete and a campaign
/// spends again. So the label is to leave the project first.
fn bound_elsewhere_text(
    address: &str,
    id: &str,
    other: &str,
    pending: bool,
    in_project: bool,
) -> String {
    // A record is not an item of the project: the plan removes it, or holds it, and taking it out of
    // rollout.yml is not a thing that can be done to it.
    if is_record_address(other) {
        return format!(
            "`{other}` is a record that holds {id} already (it was kept when a replacement left the item, see rollout plan), so binding `{address}` to it too would have a label and a record stand for one item. While a label is bound to {id} the plan holds the record and removes nothing; settle it with `rollout state unbind {other}` (the item stays on Roblox, and `{address}` keeps it), or pass --force to bind `{address}` to {id} all the same."
        );
    }
    let first = format!(
        "`{other}` is bound to {id} already, so binding `{address}` to it too would make two labels stand for one item, and taking either out of rollout.yml would remove the item the other still wants."
    );
    if pending && in_project {
        format!(
            "{first} The create of `{address}` that is waiting may be that item: it has a label already, so its record is what to clear, with `rollout state unbind {address}`. But `{address}` is still in rollout.yml, so take it out of the file first: with its record cleared and the label still there, the next apply creates it again, and Roblox either answers with this same item, which apply refuses to bind a second time, or makes another, which most kinds cannot delete and a campaign spends again. To give the item the label `{address}` instead of `{other}`, take `{address}` out of rollout.yml, clear the record, run `rollout state mv {other} {address}`, and rename the label in rollout.yml. To have both stand for it all the same, pass --force."
        )
    } else if pending {
        format!(
            "{first} The create of `{address}` that is waiting may be that item: it has a label already, so clear the record with `rollout state unbind {address}`. To have both stand for it all the same, pass --force."
        )
    } else {
        format!(
            "{first} To move the binding to `{address}`, run `rollout state mv {other} {address}`; to have both stand for it all the same, pass --force."
        )
    }
}

/// The section of an address: what is before its first dot.
fn section_of(address: &str) -> &str {
    address
        .split_once('.')
        .map_or(address, |(section, _)| section)
}

/// `section.label` with both parts non-empty.
fn labelled(address: &str) -> Result<(), BindError> {
    match address.split_once('.') {
        Some((section, label)) if !section.is_empty() && !label.is_empty() => Ok(()),
        _ => Err(BindError::NotLabelled(address.to_owned())),
    }
}

/// Whether the address has a section before its first dot.
fn has_section(address: &str) -> bool {
    matches!(address.split_once('.'), Some((section, _)) if !section.is_empty())
}

/// An address as a person types it for a command: a section, a dot and a label. A label that is
/// empty or only white space is not a label, and a project that has one is refused where it is
/// read; but an older run may have left such an address in state (a binding or a pending create,
/// under the address exactly as stored, `passes.` for the label ``), and it must be possible to
/// name it to settle it. So the address is accepted when state holds it as it is.
fn nameable(state: &State, address: &str) -> Result<(), BindError> {
    if state.resource(address).is_some() || state.is_pending(address) {
        // Only the section must be there, as for any other address.
        return match address.split_once('.') {
            Some((section, _)) if !section.is_empty() => Ok(()),
            _ => Err(BindError::NotLabelled(address.to_owned())),
        };
    }
    labelled(address)
}

/// Record that `address` stands for the existing Roblox item `id`, so rollout manages it from
/// then on without creating it, and save the result as a new revision. Makes no request. The
/// address must have a section and a label, the ID must not be empty, and the address must not
/// be bound already, to this ID or to another: binding it to another ID would replace the binding
/// and leave that item on Roblox with nothing to remember it by, which is [`rebind_binding`]'s
/// to do. The one exception is an address that is bound and has a pending create (a started
/// replacement), bound to the ID it already has: that settles the entry and replaces nothing. And no
/// other address of the same section may be bound to the ID: two labels for one item are what
/// [`rebind_binding`] makes, and this refuses with [`BindError::BoundElsewhere`]. With no saved
/// state yet, the binding starts one.
///
/// The state is read and written under the lock, and the lock is released whatever the result.
pub async fn bind_binding<S: StateStore>(
    store: &S,
    address: &str,
    id: &str,
    options: &RollbackOptions<'_>,
) -> Result<Rebound, BindError> {
    bind_with(store, address, id, options, false, &[]).await
}

/// As [`bind_binding`], and each of `files` (a file property and the SHA-256 of the file the project names
/// for it now) is recorded as the item's own, with the identity [`UNREAD_FILE_IDENTITY`]. This is what
/// `rollout state bind --file-is-current` does ("Adopting a thumbnail" in `docs/13`). An address that is
/// bound to this very ID already is not refused for it: it only has the files recorded.
pub async fn bind_binding_with_files<S: StateStore>(
    store: &S,
    address: &str,
    id: &str,
    files: &[(String, String)],
    options: &RollbackOptions<'_>,
) -> Result<Rebound, BindError> {
    bind_with(store, address, id, options, false, files).await
}

/// As [`bind_binding`], and an address that is bound to another ID is bound to this one instead:
/// the binding is replaced, with the file bindings that went with it, and the ID it had is in
/// [`Rebound::previous_id`]. The item with that ID stays on Roblox, and rollout no longer manages
/// it. An ID that another address of the section is bound to is bound again, and the other address
/// is in [`Rebound::shared_with`]. This is what `rollout state bind --force` does.
pub async fn rebind_binding<S: StateStore>(
    store: &S,
    address: &str,
    id: &str,
    options: &RollbackOptions<'_>,
) -> Result<Rebound, BindError> {
    bind_with(store, address, id, options, true, &[]).await
}

/// As [`rebind_binding`] and [`bind_binding_with_files`] together.
pub async fn rebind_binding_with_files<S: StateStore>(
    store: &S,
    address: &str,
    id: &str,
    files: &[(String, String)],
    options: &RollbackOptions<'_>,
) -> Result<Rebound, BindError> {
    bind_with(store, address, id, options, true, files).await
}

/// What the caller says of the kind a bind is for, which only it knows (the library reads no definition).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BindKind {
    /// Whether the kind's replacement keeps the old item as a record until the new one is approved
    /// (`replace-after-listed`), so that binding the label back to the old item settles the record, puts back
    /// the file record the old item had and records the item the replacement made for removal. For another
    /// kind (a localization entry) the record is left as it is, which the plan's advice to forget it relies on.
    pub settles_records: bool,
}

impl Default for BindKind {
    fn default() -> Self {
        Self {
            settles_records: true,
        }
    }
}

/// As [`rebind_binding_with_files`] (when `replace`) or [`bind_binding_with_files`] (when not), for a kind
/// the caller describes ([`BindKind`]). The functions above are this one for the default kind.
pub async fn bind_binding_as<S: StateStore>(
    store: &S,
    address: &str,
    id: &str,
    files: &[(String, String)],
    (replace, kind): (bool, BindKind),
    options: &RollbackOptions<'_>,
) -> Result<Rebound, BindError> {
    bind_for(store, address, id, options, replace, files, kind).await
}

async fn bind_with<S: StateStore>(
    store: &S,
    address: &str,
    id: &str,
    options: &RollbackOptions<'_>,
    replace: bool,
    files: &[(String, String)],
) -> Result<Rebound, BindError> {
    bind_for(
        store,
        address,
        id,
        options,
        replace,
        files,
        BindKind::default(),
    )
    .await
}

async fn bind_for<S: StateStore>(
    store: &S,
    address: &str,
    id: &str,
    options: &RollbackOptions<'_>,
    replace: bool,
    files: &[(String, String)],
    kind: BindKind,
) -> Result<Rebound, BindError> {
    // Whether the label may be blank depends on state, which is read under the lock.
    if !has_section(address) {
        return Err(BindError::NotLabelled(address.to_owned()));
    }
    let id = id.trim();
    if id.is_empty() {
        return Err(BindError::EmptyId);
    }
    acquire_lock(
        store,
        options.lock_owner,
        options.now,
        options.lock_seconds,
        Some("state bind"),
    )
    .await?;
    let result = bind_locked(store, address, id, options, replace, files, kind).await;
    let _ = release_lock(store, options.lock_owner).await;
    result
}

async fn bind_locked<S: StateStore>(
    store: &S,
    address: &str,
    id: &str,
    options: &RollbackOptions<'_>,
    replace: bool,
    files: &[(String, String)],
    kind: BindKind,
) -> Result<Rebound, BindError> {
    let current = store.read().await?;
    let (mut state, replaced) = match current {
        Some(current) => (current.value, Some(current.version)),
        None => (State::new(), None),
    };
    nameable(&state, address)?;
    // An address with a pending create may be bound already: a replacement started creating the
    // new item while the old one was bound. Binding it to the old ID again settles the entry and
    // replaces nothing. Binding it to another ID replaces the binding, and the old item stays on
    // Roblox with nothing to remember it by, so that is for `rebind_binding` alone.
    let cleared_pending = state.is_pending(address);
    let previous_id = match state.resource(address) {
        None => None,
        Some(bound) if bound.id == id && cleared_pending => None,
        // Recording the files the project names for an item the label stands for already replaces nothing.
        Some(bound) if bound.id == id && !files.is_empty() => None,
        Some(bound) if bound.id != id && replace => Some(bound.id.clone()),
        Some(bound) => {
            return Err(BindError::AlreadyBound {
                address: address.to_owned(),
                id: bound.id.clone(),
            });
        }
    };
    // The label is bound back to the old item of a replacement that a record keeps (the record is bound to
    // that item, and says the item the label is bound to now made the replacement): the record is settled
    // by it, and what it holds is the label's again.
    let settled: Option<(String, String, ResourceState)> = if kind.settles_records {
        state
            .kept_old_records(address)
            .into_iter()
            .find_map(|(record, new)| {
                state
                    .resource(&record)
                    .filter(|bound| bound.id == id)
                    .map(|bound| (record.clone(), new, bound.clone()))
            })
    } else {
        None
    };
    // A record of an item a label was bound back from (`~dropped`) that holds this ID: the label is bound to
    // it now, so the record has nothing left to wait for, and it is forgotten rather than left to have the next
    // plan remove the item the label stands for.
    let dropped = state.dropped_records(address, id);
    // Another address of the section that stands for this item already: binding this one too makes
    // two labels for one item, and taking one out of the project removes the item the other still
    // wants. Only `--force` does it.
    let shared_with = state
        .resources
        .iter()
        .find(|(other, bound)| {
            other.as_str() != address
                && settled
                    .as_ref()
                    .is_none_or(|(record, _, _)| record.as_str() != other.as_str())
                && !dropped.contains(other)
                && section_of(other) == section_of(address)
                && bound.id == id
        })
        .map(|(other, _)| other.clone());
    if let Some(other) = &shared_with
        && !replace
    {
        return Err(BindError::BoundElsewhere {
            address: address.to_owned(),
            id: id.to_owned(),
            other: other.clone(),
            pending: cleared_pending,
            in_project: false,
        });
    }
    let pending = state.pending.get(address).cloned();
    let before = state.resource(address).map(|bound| bound.id.clone());
    // What the label had for the item it is bound to now: kept by the record of a replacement a run started.
    let before_files = state
        .resource(address)
        .map(|bound| bound.files.clone())
        .unwrap_or_default();
    state.bind(address, id);
    // The person has said which item the address stands for: that settles a pending create even
    // when the ID is the one the address already had.
    state.clear_pending(address);
    let mut kept_old = None;
    let mut carried_files = Vec::new();
    // The item the started create made is the one the address stands for now, so the files the create
    // sent are the files of that item: the next plan finds the hashes of the files it has, and
    // uploads nothing a second time. The record has no identity yet (the item was not read here), which
    // a plan takes as the item being the one the file made. The ID the address was bound to is not
    // carried, whatever the create was: an ID the person gave that is the old one again is no new item.
    if let Some(pending) = pending
        && before.as_deref() != Some(id)
    {
        for (property, sha256) in &pending.files {
            if state.bind_file(
                address,
                property,
                FileBinding::new(sha256, UNREAD_FILE_IDENTITY, false),
            ) {
                carried_files.push(property.clone());
            }
        }
        // A replacement of a kind that keeps the old item until the new one is approved: the old item
        // is recorded for removal, as the run would have recorded it had it seen the new item.
        if let Some(old) = pending.replaces
            && before.as_deref() == Some(old.as_str())
        {
            let record = state.kept_old_address(address, id);
            state.bind(&record, &old);
            // The old item keeps the file records the label had for it, as a run that kept it would have
            // recorded them, so that binding the label back to it puts them back and uploads nothing.
            for (property, binding) in &before_files {
                state.bind_file(&record, property, binding.clone());
            }
            kept_old = Some(record);
        }
    }
    // The old item the label is bound back to has the file record it had when the replacement kept it, so the
    // label is not planned a replacement of its own image; the item the replacement made is not left without a
    // record: it is recorded under an address of its own, and the next plan removes it, saying so.
    let mut restored_files = Vec::new();
    let mut kept_new = None;
    if let Some((record, new, kept)) = settled {
        for (property, binding) in &kept.files {
            if state.bind_file(address, property, binding.clone()) {
                restored_files.push(property.clone());
            }
        }
        state.unbind(&record);
        // The item the label was bound to is the one the replacement made: it is not left unrecorded.
        if previous_id.as_deref() == Some(new.as_str()) {
            let dropped = state.dropped_address(address, &new);
            state.bind(&dropped, &new);
            kept_new = Some(dropped);
        }
    }
    let mut settled_dropped = Vec::new();
    for record in dropped {
        if state.unbind(&record).is_some() {
            settled_dropped.push(record);
        }
    }
    // What the person asked to be recorded as the item's files: the files the project names now.
    let mut adopted_files = Vec::new();
    for (property, sha256) in files {
        if state.bind_file(
            address,
            property,
            FileBinding::new(sha256, UNREAD_FILE_IDENTITY, false),
        ) {
            adopted_files.push(property.clone());
        }
    }
    state.stamp(options.written_by, options.written_at);
    let version = store.write(&state, replaced.as_deref()).await?;
    Ok(Rebound {
        id: id.to_owned(),
        replaced,
        version,
        state,
        cleared_pending,
        previous_id,
        shared_with,
        kept_old,
        carried_files,
        adopted_files,
        restored_files,
        kept_new,
        settled_dropped,
    })
}

/// Forget the binding of `address`, with its file bindings, and save the result as a new
/// revision. Changes nothing on Roblox and makes no request. The address must be bound, or have a
/// pending create (a create whose outcome was never recorded), which this clears.
///
/// The state is read and written under the lock, and the lock is released whatever the result.
pub async fn unbind_binding<S: StateStore>(
    store: &S,
    address: &str,
    options: &RollbackOptions<'_>,
) -> Result<Rebound, BindError> {
    if !has_section(address) {
        return Err(BindError::NotLabelled(address.to_owned()));
    }
    acquire_lock(
        store,
        options.lock_owner,
        options.now,
        options.lock_seconds,
        Some("state unbind"),
    )
    .await?;
    let result = unbind_locked(store, address, options).await;
    let _ = release_lock(store, options.lock_owner).await;
    result
}

async fn unbind_locked<S: StateStore>(
    store: &S,
    address: &str,
    options: &RollbackOptions<'_>,
) -> Result<Rebound, BindError> {
    let Some(current) = store.read().await? else {
        return Err(BindError::NotBound(address.to_owned()));
    };
    let mut state = current.value;
    // An address that is not held in state is unbound, whatever its label looks like, so the
    // answer for it is the one for any address that is not bound.
    if state.resource(address).is_some() || state.is_pending(address) {
        nameable(&state, address)?;
    } else {
        labelled(address)?;
    }
    let cleared_pending = state.clear_pending(address);
    let id = match state.unbind(address) {
        Some(forgotten) => forgotten.id,
        None if cleared_pending => String::new(),
        None => return Err(BindError::NotBound(address.to_owned())),
    };
    state.stamp(options.written_by, options.written_at);
    let version = store.write(&state, Some(&current.version)).await?;
    Ok(Rebound {
        id,
        replaced: Some(current.version),
        version,
        state,
        cleared_pending,
        previous_id: None,
        shared_with: None,
        kept_old: None,
        carried_files: Vec::new(),
        adopted_files: Vec::new(),
        restored_files: Vec::new(),
        kept_new: None,
        settled_dropped: Vec::new(),
    })
}
