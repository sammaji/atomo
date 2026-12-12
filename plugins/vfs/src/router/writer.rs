//! Streaming writes through the router.

use tokio::sync::broadcast;
use url::Url;

use crate::provider::{FileWriter, VfsChange, WriteMode, WriteOptions};
use crate::{Capabilities, ChangeKind, Entry, Vfs, VfsResult};

impl Vfs {
    /// Start a streaming write; the content appears at `uri` on commit.
    pub async fn open_writer(
        &self,
        uri: impl AsRef<str>,
        options: WriteOptions,
    ) -> VfsResult<VfsWriter> {
        let (p, url) = self.resolve(uri.as_ref())?;
        Self::require(&*p, Capabilities::WRITE, "writing")?;
        Self::validate_target(&url)?;
        let inner = p.open_writer(&url, options).await?;
        let kind = match options.mode {
            WriteMode::CreateNew => ChangeKind::Created,
            WriteMode::Overwrite => ChangeKind::Modified,
        };
        Ok(VfsWriter {
            inner,
            change: self.change_for(&url, kind),
            tx: self.changes.clone(),
            uri: url,
        })
    }

    /// Write `data` to `uri` in one go (atomically, per [`WriteOptions`]).
    pub async fn write(
        &self,
        uri: impl AsRef<str>,
        data: Vec<u8>,
        options: WriteOptions,
    ) -> VfsResult<Entry> {
        let mut w = self.open_writer(uri, options).await?;
        w.write(data).await?;
        w.commit().await
    }
}

/// A streaming write through the router; publishes the change on commit.
pub struct VfsWriter {
    inner: Box<dyn FileWriter>,
    change: Option<VfsChange>,
    tx: broadcast::Sender<VfsChange>,
    uri: Url,
}

impl VfsWriter {
    /// The target (canonical).
    pub fn uri(&self) -> &Url {
        &self.uri
    }

    pub async fn write(&mut self, data: Vec<u8>) -> VfsResult<()> {
        self.inner.write(data).await
    }

    pub async fn commit(self) -> VfsResult<Entry> {
        let entry = self.inner.commit().await?;
        if let Some(c) = self.change {
            let _ = self.tx.send(c);
        }
        Ok(entry)
    }

    pub async fn abort(self) -> VfsResult<()> {
        self.inner.abort().await
    }
}
