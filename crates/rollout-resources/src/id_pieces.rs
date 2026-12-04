//! An ID made of pieces: how the pieces are joined, and taken apart again ("An ID made of pieces" in
//! `docs/13`).
//!
//! A kind with `id: pieces` makes the ID of an item of several texts joined by `/`. Any text can be a
//! piece, a `/` included, so each piece is written with `%` as `%25` and `/` as `%2F` before the pieces
//! are joined. Two different sets of pieces then never make one ID, and an ID can be split at each `/`
//! and every piece unescaped to give the pieces back. Without `id: pieces` pieces are joined as they
//! are, and nothing here applies.

/// A piece as it stands in an ID: `%` becomes `%25` and `/` becomes `%2F`.
pub fn escape_piece(piece: &str) -> String {
    let mut out = String::with_capacity(piece.len());
    for ch in piece.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '/' => out.push_str("%2F"),
            other => out.push(other),
        }
    }
    out
}

/// A piece as the ID wrote it: `%25` is `%` and `%2F` is `/`, in either case. A `%` that does not start
/// one of those two is itself, so an ID typed by hand with a stray `%` still gives its piece.
fn unescape_piece(piece: &str) -> String {
    let mut out = String::with_capacity(piece.len());
    let mut rest = piece;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        if let Some(tail) = after.strip_prefix("%25") {
            out.push('%');
            rest = tail;
        } else if let Some(tail) = after
            .strip_prefix("%2F")
            .or_else(|| after.strip_prefix("%2f"))
        {
            out.push('/');
            rest = tail;
        } else {
            out.push('%');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}

/// The ID these pieces make: the pieces joined by `/`, each one written with `escape_piece` first when
/// `escape` is true (a kind with `id: pieces`), and as it is when not.
pub fn join_pieces(pieces: &[String], escape: bool) -> String {
    if escape {
        pieces
            .iter()
            .map(|piece| escape_piece(piece))
            .collect::<Vec<_>>()
            .join("/")
    } else {
        pieces.join("/")
    }
}

/// The pieces of an ID made with `join_pieces` and `escape`: split at each `/`, each piece unescaped. An
/// ID with no `/` is one piece, and the empty ID is one empty piece.
pub fn split_pieces(id: &str) -> Vec<String> {
    id.split('/').map(unescape_piece).collect()
}

/// The piece of the ID at `index`, counted from 0, or why there is none.
pub fn id_piece(id: &str, index: usize) -> Result<String, String> {
    let pieces = split_pieces(id);
    let count = pieces.len();
    pieces.into_iter().nth(index).ok_or_else(|| {
        format!(
            "the ID `{id}` has {count} {} and `$id.{index}` needs at least {}",
            if count == 1 { "piece" } else { "pieces" },
            index + 1
        )
    })
}

/// Why the ID cannot be taken apart as this kind's ID is made, or `None` when it can: the number of its
/// pieces is not the number the kind's ID has. A `/` inside a part is written `%2F`, so an ID with more
/// pieces than the list's `id` has names another item with `$id.<n>`, and one with fewer has no piece
/// for each. `None` too for a kind whose ID is not made of pieces.
pub fn id_pieces_problem(definition: &crate::Definition, id: &str) -> Option<String> {
    let expected = definition.id_piece_count()?;
    let found = split_pieces(id).len();
    (found != expected).then(|| {
        let noun = |n: usize| if n == 1 { "piece" } else { "pieces" };
        format!(
            "the ID `{id}` has {found} {}, and the ID of a {} has {expected}: a `/` inside a part is written `%2F`, and an ID with another number of pieces would name another item",
            noun(found),
            definition.kind
        )
    })
}

/// The ID with the piece that holds the list's scope in the one form its type keeps (a `uuid` in lower
/// case), or `None` when it is that already, or the kind has no such piece. Only that piece is touched.
pub fn canonical_id(definition: &crate::Definition, id: &str) -> Option<String> {
    let list = definition.list.as_ref()?;
    if !list.scope.as_ref().is_some_and(|scope| scope.uuid) {
        return None;
    }
    let index = list.scope_index()?;
    let mut raw: Vec<&str> = id.split('/').collect();
    let piece = *raw.get(index)?;
    let canonical = crate::desired::canonical_uuid(piece)?;
    if canonical == piece {
        return None;
    }
    raw[index] = &canonical;
    Some(raw.join("/"))
}
