//! A read-only provider over a tiny web API, for the runtime host's tests of
//! the networked imports: settings (where the API is, which sign-in to use),
//! brokered HTTP, and OAuth tokens. Rebuild the committed fixture with
//! `scripts/build-wasm-plugins.sh`
//! (→ `tests/fixtures/net-provider/backend/net_provider.wasm`).
//!
//! The API: `GET <base>/list` answers `name<TAB>size` lines; `GET
//! <base>/files/<name>` with a `range` header answers the bytes.

use std::cell::RefCell;

use atomo_plugin::provider::{
    auth, http, log, settings, uri, Entries, EntriesImpl, Entry, FsError, NoWriter, Provider,
    ProviderCaps, WriteMode, Writer,
};

const BASE_URL: &str = "acme.web.baseUrl";
const SIGN_IN: &str = "acme.web.signIn";

fn get(path: &str, headers: &[(&str, &str)]) -> Result<http::Response, FsError> {
    let base = settings::string(BASE_URL)
        .filter(|b| !b.is_empty())
        .ok_or(FsError::Unavailable("no base URL".into()))?;
    let mut req = http::Request::new("GET", &format!("{base}{path}")).headers(headers);
    if let Some(provider) = settings::string(SIGN_IN).filter(|p| !p.is_empty()) {
        req = req.bearer(&auth::token(&provider)?);
    }
    let res = req.send().map_err(|e| {
        log::warn(&format!("GET {path}: {e}"));
        FsError::from(e)
    })?;
    res.error_for_status()
}

fn listing() -> Result<Vec<Entry>, FsError> {
    let res = get("/list", &[])?;
    Ok(res
        .text()?
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(name, size)| Entry::file(name, size.parse().unwrap_or(0)))
        .collect())
}

pub struct Web;

pub struct Listing(RefCell<std::vec::IntoIter<Entry>>);

impl EntriesImpl for Listing {
    fn next(&self, max: u32) -> Result<Vec<Entry>, FsError> {
        Ok(self.0.borrow_mut().by_ref().take(max as usize).collect())
    }
}

fn segments(target: &str) -> Result<Vec<String>, FsError> {
    uri::path_segments(target).map_err(|e| FsError::Io(e.to_string()))
}

impl Provider for Web {
    type Entries = Listing;
    type Writer = NoWriter;

    fn capabilities() -> ProviderCaps {
        ProviderCaps::RANDOM_ACCESS
    }

    fn stat(target: String) -> Result<Entry, FsError> {
        match segments(&target)?.as_slice() {
            [] => Ok(Entry::dir("")),
            [name] => listing()?
                .into_iter()
                .find(|e| e.name == *name)
                .ok_or(FsError::NotFound),
            _ => Err(FsError::NotFound),
        }
    }

    fn list(dir: String) -> Result<Entries, FsError> {
        if !segments(&dir)?.is_empty() {
            return Err(FsError::NotADirectory);
        }
        Ok(Entries::new(Listing(RefCell::new(listing()?.into_iter()))))
    }

    fn read(target: String, offset: u64, len: u32) -> Result<Vec<u8>, FsError> {
        if len == 0 {
            return Ok(Vec::new());
        }
        let name = uri::encode(&uri::file_name(&target).map_err(|e| FsError::Io(e.to_string()))?);
        let range = format!("bytes={offset}-{}", offset + u64::from(len) - 1);
        let res = get(&format!("/files/{name}"), &[("range", &range)]);
        match res {
            Ok(r) => Ok(r.body.into_iter().take(len as usize).collect()),
            // Past the end.
            Err(FsError::Io(m)) if m.starts_with("HTTP 416") => Ok(Vec::new()),
            Err(e) => Err(e),
        }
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

#[cfg(target_arch = "wasm32")]
atomo_plugin::provider::export!(Web);
