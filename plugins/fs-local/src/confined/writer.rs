use std::ffi::CString;
use std::fs::File;
use std::io::{self, Write};

use atomo_vfs::{blocking, BoxFuture, Entry, FileWriter, Url, VfsError, VfsResult, WriteMode};

use super::sys::{self, file_type, FileType};
use super::unix::Located;
use crate::io::{on_file, take_file, temp_name};
use crate::meta::entry_from_stat;

/// The confined counterpart of [`crate::io::LocalWriter`]: the temp file is
/// created and renamed into place relative to the target's parent handle.
pub struct ConfinedWriter {
    file: Option<File>,
    temp: CString,
    at: Located,
    mode: WriteMode,
    uri: Url,
    finished: bool,
}

impl ConfinedWriter {
    pub fn create(at: Located, mode: WriteMode, uri: &Url) -> VfsResult<ConfinedWriter> {
        let temp = CString::new(temp_name("c")).expect("temp names have no NUL");
        let fd = sys::openat(
            at.fd(),
            &temp,
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
            0o666,
        )
        .map_err(|e| VfsError::from_io(e, uri))?;
        Ok(ConfinedWriter {
            file: Some(File::from(fd)),
            temp,
            at,
            mode,
            uri: uri.clone(),
            finished: false,
        })
    }

    fn commit_blocking(&mut self) -> VfsResult<Entry> {
        let uri = self.uri.clone();
        let err = |e| VfsError::from_io(e, &uri);
        let file = take_file(&mut self.file, &uri)?;
        let dir = self.at.fd();
        if self.mode == WriteMode::Overwrite {
            if let Ok(st) = self.at.stat() {
                match file_type(&st) {
                    FileType::Dir => return Err(VfsError::IsADirectory(uri.to_string())),
                    // Keep the replaced file's permissions (e.g. an executable script).
                    FileType::File => sys::fchmod(&file, st.st_mode),
                    _ => {}
                }
            }
        }
        file.sync_all().map_err(err)?;
        drop(file);
        match self.mode {
            WriteMode::CreateNew => {
                sys::renameat_noreplace(dir, &self.temp, dir, &self.at.name).map_err(err)?
            }
            WriteMode::Overwrite => {
                sys::renameat(dir, &self.temp, dir, &self.at.name).map_err(err)?
            }
        }
        self.finished = true;
        let st = self.at.stat().map_err(err)?;
        Ok(entry_from_stat(self.at.name_string(), &st, false))
    }

    fn discard(&mut self) -> io::Result<()> {
        self.file = None;
        self.finished = true;
        match sys::unlink_file_at(self.at.fd(), &self.temp) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

impl FileWriter for ConfinedWriter {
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

impl Drop for ConfinedWriter {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.discard();
        }
    }
}
