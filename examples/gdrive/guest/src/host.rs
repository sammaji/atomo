//! The plugin's side of the host: requests go through the brokered HTTPS
//! import with a token from the host's sign-in, and the provider's exports
//! run against one [`Drive`] kept for the instance's lifetime.

use std::cell::RefCell;
use std::time::Duration;

use atomo_plugin::provider::http::{Request, Response};
use atomo_plugin::provider::{
    auth, log, settings, uri, Entries, EntriesImpl, Entry, FsError, NoWriter, Provider,
    ProviderCaps, WriteMode, Writer,
};

use crate::api::{DriveApi, Transport, DEFAULT_BASE};
use crate::drive::Drive;
use crate::errors::SIGN_IN_AGAIN;
use crate::model::ExportStyle;

/// The `atomo.auth/providers` ID in the manifest.
pub const SIGN_IN_PROVIDER: &str = "google";
/// How Google documents are exported (`"office"` or `"pdf"`).
pub const DOCS_AS_SETTING: &str = "example.gdrive.googleDocsAs";
/// Where the API is. Not declared in the shipped manifest (so it always
/// reads as unset there); tests declare it to point at a local fake.
pub const API_BASE_SETTING: &str = "example.gdrive.apiBase";

struct HostTransport;

impl Transport for HostTransport {
    fn send(&self, req: Request) -> Result<Response, FsError> {
        let token = auth::token(SIGN_IN_PROVIDER).map_err(|e| match e {
            auth::AuthError::NotSignedIn => FsError::Unavailable(SIGN_IN_AGAIN.into()),
            other => FsError::from(other),
        })?;
        req.bearer(&token).send().map_err(|e| {
            log::warn(&format!("Google Drive request failed: {e}"));
            FsError::from(e)
        })
    }

    fn pause(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

thread_local! {
    static DRIVE: RefCell<Option<Drive<HostTransport>>> = const { RefCell::new(None) };
}

/// Run `f` on the instance's drive, created on first use. Settings changes
/// reload the plugin, so reading them once per instance is enough.
fn with_drive<R>(f: impl FnOnce(&mut Drive<HostTransport>) -> R) -> R {
    DRIVE.with(|cell| {
        let mut drive = cell.borrow_mut();
        let drive = drive.get_or_insert_with(|| {
            let base = settings::string(API_BASE_SETTING)
                .filter(|b| !b.is_empty())
                .unwrap_or_else(|| DEFAULT_BASE.to_owned());
            let style = settings::string(DOCS_AS_SETTING)
                .map_or_else(ExportStyle::default, |s| ExportStyle::parse(&s));
            Drive::new(DriveApi::new(HostTransport, &base), style)
        });
        f(drive)
    })
}

fn segments(target: &str) -> Result<Vec<String>, FsError> {
    uri::path_segments(target).map_err(|e| FsError::Io(e.to_string()))
}

/// A listing fetched whole by `list`, handed out in pages.
pub struct Listing(RefCell<std::vec::IntoIter<Entry>>);

impl EntriesImpl for Listing {
    fn next(&self, max: u32) -> Result<Vec<Entry>, FsError> {
        Ok(self.0.borrow_mut().by_ref().take(max as usize).collect())
    }
}

pub struct GoogleDrive;

impl Provider for GoogleDrive {
    type Entries = Listing;
    type Writer = NoWriter;

    fn capabilities() -> ProviderCaps {
        ProviderCaps::RANDOM_ACCESS
    }

    fn stat(target: String) -> Result<Entry, FsError> {
        let path = segments(&target)?;
        with_drive(|d| d.stat(&path))
    }

    fn list(dir: String) -> Result<Entries, FsError> {
        let path = segments(&dir)?;
        let entries = with_drive(|d| d.list(&path))?;
        Ok(Entries::new(Listing(RefCell::new(entries.into_iter()))))
    }

    fn read(target: String, offset: u64, len: u32) -> Result<Vec<u8>, FsError> {
        let path = segments(&target)?;
        with_drive(|d| d.read(&path, offset, len))
    }

    fn write(_: String, _: WriteMode) -> Result<Writer, FsError> {
        Err(FsError::Unsupported)
    }

    fn create_dir(_: String) -> Result<Entry, FsError> {
        Err(FsError::Unsupported)
    }

    fn rename(_: String, _: String, _: bool) -> Result<Entry, FsError> {
        Err(FsError::Unsupported)
    }

    fn delete(_: String, _: bool) -> Result<(), FsError> {
        Err(FsError::Unsupported)
    }
}
