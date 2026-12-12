//! Readers and writers over in-memory files.

use std::sync::Arc;

use atomo_vfs::{BoxFuture, Entry, FileReader, FileWriter, VfsResult, WriteMode, MAX_READ};

use crate::MemFs;

pub(crate) struct MemReader {
    pub(crate) entry: Entry,
    pub(crate) data: Arc<Vec<u8>>,
}

impl FileReader for MemReader {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn read_at(&mut self, offset: u64, len: usize) -> BoxFuture<'_, VfsResult<Vec<u8>>> {
        let start = (offset.min(self.data.len() as u64)) as usize;
        let end = start.saturating_add(len.min(MAX_READ)).min(self.data.len());
        let out = self.data[start..end].to_vec();
        Box::pin(async move { Ok(out) })
    }
}

pub(crate) struct MemWriter {
    pub(crate) fs: MemFs,
    pub(crate) path: Vec<String>,
    pub(crate) mode: WriteMode,
    pub(crate) buf: Vec<u8>,
}

impl FileWriter for MemWriter {
    fn write(&mut self, data: Vec<u8>) -> BoxFuture<'_, VfsResult<()>> {
        if self.buf.is_empty() {
            self.buf = data;
        } else {
            self.buf.extend_from_slice(&data);
        }
        Box::pin(async { Ok(()) })
    }

    fn commit(self: Box<Self>) -> BoxFuture<'static, VfsResult<Entry>> {
        let this = *self;
        Box::pin(async move { this.fs.write_file(&this.path, this.buf, this.mode) })
    }

    fn abort(self: Box<Self>) -> BoxFuture<'static, VfsResult<()>> {
        Box::pin(async { Ok(()) })
    }
}
