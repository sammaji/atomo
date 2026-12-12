use std::fs;
use std::path::{Path, PathBuf};

use atomo_vfs::{
    Batch, BatchSender, Entry, Url, VfsError, VfsResult, BATCH_SIZE, FIRST_BATCH_SIZE,
};
use rayon::prelude::*;
use tokio_util::sync::CancellationToken;

use crate::meta;

/// Stream a directory in batches. `readdir` is sequential; the per-entry
/// `lstat` of each batch runs in parallel, which keeps huge folders streaming.
pub fn list_dir(
    dir: &Path,
    uri: &Url,
    tx: &BatchSender,
    cancel: &CancellationToken,
) -> VfsResult<()> {
    let mut iter = fs::read_dir(dir)
        .map_err(|e| VfsError::from_io(e, uri))?
        .peekable();
    let mut batch_size = FIRST_BATCH_SIZE;
    loop {
        let mut chunk: Vec<(PathBuf, String)> = Vec::with_capacity(batch_size);
        while chunk.len() < batch_size {
            match iter.next() {
                Some(Ok(de)) => {
                    chunk.push((de.path(), de.file_name().to_string_lossy().into_owned()))
                }
                // An entry that vanished or can't be read mid-listing is skipped, not fatal.
                Some(Err(_)) => continue,
                None => break,
            }
        }
        let done = iter.peek().is_none();
        let entries: Vec<Entry> = chunk
            .into_par_iter()
            .filter_map(|(path, name)| {
                let meta = fs::symlink_metadata(&path).ok()?;
                Some(meta::entry_from(name, &path, &meta))
            })
            .collect();
        if cancel.is_cancelled() || tx.blocking_send(Ok(Batch { entries, done })).is_err() || done {
            return Ok(());
        }
        batch_size = BATCH_SIZE;
    }
}
