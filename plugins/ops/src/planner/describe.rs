//! Human-readable job descriptions ("Copy 3 items to Photos").

use atomo_vfs::uri;

use crate::model::{OpKind, OpRequest};

fn display_name(u: &str) -> String {
    uri::canonicalize(u)
        .ok()
        .and_then(|u| uri::file_name(&u))
        .unwrap_or_else(|| u.to_owned())
}

fn quoted(u: &str) -> String {
    format!("“{}”", display_name(u))
}

fn items_phrase(sources: &[String]) -> String {
    match sources {
        [one] => quoted(one),
        many => format!("{} items", many.len()),
    }
}

/// "Copy 3 items to Photos", "Rename “a” to “b”"…
pub(crate) fn describe(req: &OpRequest) -> String {
    let target = req.target.as_deref().map(display_name).unwrap_or_default();
    let what = items_phrase(&req.sources);
    match req.kind {
        OpKind::Copy => format!("Copy {what} to {target}"),
        OpKind::Move => format!("Move {what} to {target}"),
        OpKind::Rename => match (req.sources.as_slice(), req.options.names.first()) {
            ([one], Some(name)) => format!("Rename {} to “{name}”", quoted(one)),
            ([one], None) => format!(
                "Rename {} to “{}”",
                quoted(one),
                req.target.as_deref().map(display_name).unwrap_or_default()
            ),
            _ => format!("Rename {what}"),
        },
        OpKind::CreateDir => match req.options.names.first() {
            Some(n) => format!("New Folder “{n}”"),
            None => "New Folder".into(),
        },
        OpKind::CreateFile => match req.options.names.first() {
            Some(n) => format!("New File “{n}”"),
            None => "New File".into(),
        },
        OpKind::Trash => format!("Move {what} to the Trash"),
        OpKind::DeletePermanently => format!("Delete {what} permanently"),
        OpKind::Restore => match req.options.records.as_slice() {
            [one] => format!("Put Back {}", quoted(&one.original)),
            many => format!("Put Back {} items", many.len()),
        },
        OpKind::Undo => "Undo".into(),
        OpKind::Redo => "Redo".into(),
    }
}
