use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use atomo_vfs::{BoxFuture, Entry, FileReader, Url, VfsError, VfsResult, MAX_READ};

use crate::meta::{entry_from, file_name};

pub struct LocalReader {
    entry: Entry,
    file: Option<File>,
    uri: Url,
}

impl LocalReader {
    pub fn open(path: &Path, uri: &Url) -> VfsResult<LocalReader> {
        let err = |e| VfsError::from_io(e, uri);
        if fs::symlink_metadata(path).map_err(err)?.is_dir() {
            return Err(VfsError::IsADirectory(uri.to_string()));
        }
        let file = File::open(path).map_err(err)?;
        Self::from_file(file, file_name(path), path, uri)
    }

    /// A reader over an already opened file (handle-relative opens). The
    /// file is checked again: a directory may have been swapped in.
    pub fn from_file(file: File, name: String, path: &Path, uri: &Url) -> VfsResult<LocalReader> {
        let meta = file.metadata().map_err(|e| VfsError::from_io(e, uri))?;
        if meta.is_dir() {
            return Err(VfsError::IsADirectory(uri.to_string()));
        }
        Ok(LocalReader {
            entry: entry_from(name, path, &meta),
            file: Some(file),
            uri: uri.clone(),
        })
    }
}

impl FileReader for LocalReader {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn read_at(&mut self, offset: u64, len: usize) -> BoxFuture<'_, VfsResult<Vec<u8>>> {
        let len = len.min(MAX_READ);
        Box::pin(super::on_file(&mut self.file, &self.uri, move |file| {
            read_up_to(file, offset, len)
        }))
    }
}

/// Up to `len` bytes from `offset`; fewer only at the end of the file.
fn read_up_to(file: &mut File, offset: u64, len: usize) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = Vec::with_capacity(len);
    file.take(len as u64).read_to_end(&mut buf)?;
    Ok(buf)
}
