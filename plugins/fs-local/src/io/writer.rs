use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use atomo_vfs::{blocking, BoxFuture, Entry, FileWriter, Url, VfsError, VfsResult, WriteMode};

use super::{check_parent, on_file, rename_noreplace, take_file, temp_path};
use crate::meta::stat_path;

/// Writes to a hidden temp file next to the target; `commit` fsyncs it and
/// renames it into place, so readers never see a half-written file.
/// `CreateNew` commits never clobber something created meanwhile.
pub struct LocalWriter {
    file: Option<File>,
    temp: PathBuf,
    target: PathBuf,
    mode: WriteMode,
    uri: Url,
    finished: bool,
}

impl LocalWriter {
    pub fn open(target: &Path, uri: &Url, mode: WriteMode) -> VfsResult<LocalWriter> {
        check_parent(target, uri)?;
        match fs::symlink_metadata(target) {
            Ok(_) if mode == WriteMode::CreateNew => {
                return Err(VfsError::AlreadyExists(uri.to_string()))
            }
            Ok(m) if m.is_dir() => return Err(VfsError::IsADirectory(uri.to_string())),
            Ok(m) if m.permissions().readonly() => {
                return Err(VfsError::PermissionDenied(uri.to_string()))
            }
            _ => {}
        }
        let temp = temp_path(target);
        let file = File::options()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| VfsError::from_io(e, uri))?;
        Ok(LocalWriter {
            file: Some(file),
            temp,
            target: target.to_owned(),
            mode,
            uri: uri.clone(),
            finished: false,
        })
    }

    fn commit_blocking(&mut self) -> VfsResult<Entry> {
        let err = |e| VfsError::from_io(e, &self.uri);
        let file = take_file(&mut self.file, &self.uri)?;
        file.sync_all().map_err(err)?;
        drop(file);
        match self.mode {
            WriteMode::CreateNew => rename_noreplace(&self.temp, &self.target).map_err(err)?,
            WriteMode::Overwrite => {
                if let Ok(m) = fs::symlink_metadata(&self.target) {
                    if m.is_dir() {
                        return Err(VfsError::IsADirectory(self.uri.to_string()));
                    }
                    // Keep the replaced file's permissions (e.g. an executable script).
                    if m.is_file() {
                        let _ = fs::set_permissions(&self.temp, m.permissions());
                    }
                }
                fs::rename(&self.temp, &self.target).map_err(err)?;
            }
        }
        self.finished = true;
        stat_path(&self.target, &self.uri)
    }

    fn discard(&mut self) -> io::Result<()> {
        self.file = None;
        self.finished = true;
        match fs::remove_file(&self.temp) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

impl FileWriter for LocalWriter {
    fn write(&mut self, data: Vec<u8>) -> BoxFuture<'_, VfsResult<()>> {
        Box::pin(on_file(&mut self.file, &self.uri, move |f| {
            f.write_all(&data)
        }))
    }

    fn commit(mut self: Box<Self>) -> BoxFuture<'static, VfsResult<Entry>> {
        Box::pin(blocking(move || self.commit_blocking()))
    }

    fn abort(mut self: Box<Self>) -> BoxFuture<'static, VfsResult<()>> {
        Box::pin(blocking(move || {
            self.discard().map_err(|e| VfsError::from_io(e, &self.uri))
        }))
    }
}

impl Drop for LocalWriter {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.discard();
        }
    }
}
