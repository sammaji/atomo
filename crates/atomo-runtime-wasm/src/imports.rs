//! The host side of the imports every world may use: blobs, logging and
//! types, for both API versions (`atomo:host@0.1` and `@0.2` share one
//! implementation). The networked imports are in [`crate::net`].

use std::sync::Arc;
use std::time::Instant;

use atomo_vfs::{FileReader, VfsError};
use wasmtime::component::Resource;

use crate::bindings::container::atomo::host::{blobs as blobs02, log as log02};
use crate::bindings::thumbnailer::atomo::host::{blobs, log};
use crate::bindings::{FsError, Level};
use crate::store::StoreData;

/// A blob handed to a guest: one resource, readable within a budget.
pub struct BlobState {
    reader: Arc<tokio::sync::Mutex<Box<dyn FileReader>>>,
    size: Option<u64>,
    /// Reads at or beyond this offset fail (`reads.prefixBytes`, `maxSize`).
    budget: Option<u64>,
}

impl BlobState {
    pub fn new(reader: Box<dyn FileReader>, size: Option<u64>, budget: Option<u64>) -> Self {
        BlobState {
            reader: Arc::new(tokio::sync::Mutex::new(reader)),
            size,
            budget,
        }
    }
}

fn vfs_to_wit(e: VfsError) -> FsError {
    match e {
        VfsError::NotFound(_) => FsError::NotFound,
        VfsError::AlreadyExists(_) => FsError::AlreadyExists,
        VfsError::PermissionDenied(_) => FsError::PermissionDenied,
        VfsError::NotADirectory(_) => FsError::NotADirectory,
        VfsError::IsADirectory(_) => FsError::IsADirectory,
        VfsError::NotEmpty(_) => FsError::NotEmpty,
        VfsError::Unsupported(_) => FsError::Unsupported,
        VfsError::Cancelled => FsError::Cancelled,
        VfsError::Busy(_) => FsError::Busy,
        VfsError::Unavailable(m) => FsError::Unavailable(m),
        other => FsError::Io(other.to_string()),
    }
}

impl StoreData {
    fn blob_size(&mut self, blob: &Resource<BlobState>) -> Option<u64> {
        let b = self.table.get(blob).ok()?;
        match (b.size, b.budget) {
            (Some(s), Some(budget)) => Some(s.min(budget)),
            (s, _) => s,
        }
    }

    fn blob_read(
        &mut self,
        blob: &Resource<BlobState>,
        offset: u64,
        len: u32,
    ) -> Result<Vec<u8>, FsError> {
        let (reader, budget) = match self.table.get(blob) {
            Ok(b) => (b.reader.clone(), b.budget),
            Err(_) => return Err(FsError::Io("stale blob handle".into())),
        };
        let mut len = len.min(self.quotas.max_read_len) as u64;
        if let Some(budget) = budget {
            if offset >= budget && len > 0 {
                return Err(FsError::PermissionDenied);
            }
            len = len.min(budget - offset.min(budget));
        }
        if self.call.bytes_read + len > self.quotas.max_read_per_call {
            let msg = format!(
                "read quota of {} MiB per call exceeded",
                self.quotas.max_read_per_call >> 20
            );
            self.quota_fault = Some(msg.clone());
            return Err(FsError::Io(msg));
        }
        let started = Instant::now();
        let result = self.rt.block_on(async move {
            let mut r = reader.lock().await;
            r.read_at(offset, len as usize).await
        });
        self.call.in_host += started.elapsed();
        let bytes = result.map_err(vfs_to_wit)?;
        self.call.bytes_read += bytes.len() as u64;
        Ok(bytes)
    }

    fn log_line(&mut self, level: Level, message: String, fields: Vec<(String, String)>) {
        self.call.log_lines += 1;
        let max = self.quotas.max_log_lines_per_call;
        if self.call.log_lines > max {
            if self.call.log_lines == max + 1 {
                (self.log)(
                    &self.plugin,
                    Level::Warn,
                    "log rate limit reached; dropping lines",
                );
            }
            return;
        }
        let mut text: String = message.chars().take(self.quotas.max_log_message).collect();
        for (k, v) in fields.iter().take(16) {
            text.push_str(&format!(" {k}={v}"));
        }
        let text: String = text.chars().take(self.quotas.max_log_message).collect();
        (self.log)(&self.plugin, level, &text);
    }
}

impl blobs::Host for StoreData {}

impl blobs::HostBlob for StoreData {
    fn size(&mut self, blob: Resource<BlobState>) -> Option<u64> {
        self.blob_size(&blob)
    }

    fn read_at(
        &mut self,
        blob: Resource<BlobState>,
        offset: u64,
        len: u32,
    ) -> Result<Vec<u8>, FsError> {
        self.blob_read(&blob, offset, len)
    }

    fn drop(&mut self, blob: Resource<BlobState>) -> wasmtime::Result<()> {
        self.drop_blob(blob);
        Ok(())
    }
}

impl blobs02::Host for StoreData {}

impl blobs02::HostBlob for StoreData {
    fn size(&mut self, blob: Resource<BlobState>) -> Option<u64> {
        self.blob_size(&blob)
    }

    fn read_at(
        &mut self,
        blob: Resource<BlobState>,
        offset: u64,
        len: u32,
    ) -> Result<Vec<u8>, FsError> {
        self.blob_read(&blob, offset, len)
    }

    fn drop(&mut self, blob: Resource<BlobState>) -> wasmtime::Result<()> {
        self.drop_blob(blob);
        Ok(())
    }
}

impl crate::bindings::thumbnailer::atomo::core::types::Host for StoreData {}

impl log::Host for StoreData {
    fn log(&mut self, level: Level, message: String, fields: Vec<(String, String)>) {
        self.log_line(level, message, fields);
    }
}

impl log02::Host for StoreData {
    fn log(&mut self, level: log02::Level, message: String, fields: Vec<(String, String)>) {
        let level = match level {
            log02::Level::Trace => Level::Trace,
            log02::Level::Debug => Level::Debug,
            log02::Level::Info => Level::Info,
            log02::Level::Warn => Level::Warn,
            log02::Level::Error => Level::Error,
        };
        self.log_line(level, message, fields);
    }
}
