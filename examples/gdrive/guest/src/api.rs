//! The Drive v3 REST API calls the provider makes: listing (all pages),
//! metadata, ranged downloads and exports, with retries for transient
//! failures.

use std::time::Duration;

use atomo_plugin::provider::http::{Request, Response};
use atomo_plugin::provider::FsError;
use serde::de::DeserializeOwned;
use serde::Deserialize;

use crate::errors::{classify, Failure};
use crate::model::{Corpus, DriveFile, SharedDrive, FILE_FIELDS};

/// Where the API is when no override is set.
pub const DEFAULT_BASE: &str = "https://www.googleapis.com";

/// Items per page (the API's maximum for files).
const PAGE_SIZE: u32 = 1000;
/// Pages fetched for one folder: the host caps requests per call, and a
/// folder this large is better searched than browsed.
pub const MAX_PAGES: usize = 40;
/// Attempts for a transiently failing request, and the pause before each
/// retry.
const BACKOFF: [Duration; 2] = [Duration::from_millis(500), Duration::from_millis(1500)];

/// How requests reach Google: the host's brokered HTTPS with the user's
/// token in the plugin, a scripted fake in tests.
pub trait Transport {
    /// Send `req` with the user's credentials.
    fn send(&self, req: Request) -> Result<Response, FsError>;
    /// Wait before a retry.
    fn pause(&self, duration: Duration);
}

/// One page of a list call.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FilePage {
    #[serde(default)]
    files: Vec<DriveFile>,
    #[serde(default)]
    next_page_token: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DrivePage {
    #[serde(default)]
    drives: Vec<SharedDrive>,
    #[serde(default)]
    next_page_token: Option<String>,
}

/// A paged response.
trait Page: DeserializeOwned {
    type Item;
    fn into_parts(self) -> (Vec<Self::Item>, Option<String>);
}

impl Page for FilePage {
    type Item = DriveFile;
    fn into_parts(self) -> (Vec<DriveFile>, Option<String>) {
        (self.files, self.next_page_token)
    }
}

impl Page for DrivePage {
    type Item = SharedDrive;
    fn into_parts(self) -> (Vec<SharedDrive>, Option<String>) {
        (self.drives, self.next_page_token)
    }
}

/// Which items a file listing returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Query {
    /// The children of a folder.
    Children { folder: String, corpus: Corpus },
    /// Items others shared with the user.
    SharedWithMe,
}

pub struct DriveApi<T> {
    transport: T,
    base: String,
}

impl<T: Transport> DriveApi<T> {
    pub fn new(transport: T, base: &str) -> DriveApi<T> {
        DriveApi {
            transport,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    /// Every item `query` matches, all pages merged.
    pub fn list_files(&self, query: &Query) -> Result<Vec<DriveFile>, FsError> {
        let mut params = vec![
            ("q", query_text(query)),
            ("fields", format!("nextPageToken,files({FILE_FIELDS})")),
            ("pageSize", PAGE_SIZE.to_string()),
            ("supportsAllDrives", "true".into()),
            ("includeItemsFromAllDrives", "true".into()),
        ];
        match query {
            Query::Children {
                corpus: Corpus::Drive(drive),
                ..
            } => {
                params.push(("corpora", "drive".into()));
                params.push(("driveId", drive.clone()));
            }
            Query::Children {
                corpus: Corpus::All,
                ..
            } => params.push(("corpora", "allDrives".into())),
            _ => {}
        }
        self.all_pages::<FilePage>("/drive/v3/files", params)
    }

    /// The shared drives the user is a member of.
    pub fn shared_drives(&self) -> Result<Vec<SharedDrive>, FsError> {
        let params = vec![
            ("fields", "nextPageToken,drives(id,name,createdTime)".into()),
            ("pageSize", "100".into()),
        ];
        self.all_pages::<DrivePage>("/drive/v3/drives", params)
    }

    /// One file's metadata.
    pub fn file(&self, id: &str) -> Result<DriveFile, FsError> {
        let url = self.url(
            &format!("/drive/v3/files/{}", encode(id)),
            &[
                ("fields", FILE_FIELDS.into()),
                ("supportsAllDrives", "true".into()),
            ],
        );
        let res = self.get(Request::new("GET", &url))?;
        parse(&res)
    }

    /// Up to `len` bytes of a file's content at `offset`; empty at or past
    /// the end.
    pub fn download(&self, id: &str, offset: u64, len: u32) -> Result<Vec<u8>, FsError> {
        if len == 0 {
            return Ok(Vec::new());
        }
        let url = self.url(
            &format!("/drive/v3/files/{}", encode(id)),
            &[
                ("alt", "media".into()),
                ("supportsAllDrives", "true".into()),
            ],
        );
        let range = format!("bytes={offset}-{}", offset + u64::from(len) - 1);
        let req = Request::new("GET", &url).header("range", &range);
        let res = match self.get(req) {
            Ok(res) => res,
            Err(RangeError::PastEnd) => return Ok(Vec::new()),
            Err(RangeError::Fs(e)) => return Err(e),
        };
        let mut body = res.body;
        // A server that ignores `range` sends everything from the start.
        if res.status == 200 && offset > 0 {
            body.drain(..(offset as usize).min(body.len()));
        }
        body.truncate(len as usize);
        Ok(body)
    }

    /// A Google document exported as `mime` (Google caps exports at 10 MB).
    pub fn export(&self, id: &str, mime: &str) -> Result<Vec<u8>, FsError> {
        let url = self.url(
            &format!("/drive/v3/files/{}/export", encode(id)),
            &[("mimeType", mime.into())],
        );
        Ok(self.get(Request::new("GET", &url))?.body)
    }

    fn all_pages<P: Page>(
        &self,
        path: &str,
        params: Vec<(&str, String)>,
    ) -> Result<Vec<P::Item>, FsError> {
        let mut items = Vec::new();
        let mut token: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut page_params = params.clone();
            if let Some(t) = token.take() {
                page_params.push(("pageToken", t));
            }
            let res = self.get(Request::new("GET", &self.url(path, &page_params)))?;
            let (page, next) = parse::<P>(&res)?.into_parts();
            items.extend(page);
            match next.filter(|t| !t.is_empty()) {
                Some(t) => token = Some(t),
                None => return Ok(items),
            }
        }
        Err(FsError::Io(format!(
            "Google Drive: more than {} items in one folder",
            MAX_PAGES * PAGE_SIZE as usize
        )))
    }

    /// Send with retries; a 2xx response, or the failure mapped to an error.
    fn get(&self, req: Request) -> Result<Response, RangeError> {
        let mut pauses = BACKOFF.iter();
        loop {
            let res = self.transport.send(req.clone())?;
            if res.ok() {
                return Ok(res);
            }
            if res.status == 416 {
                return Err(RangeError::PastEnd);
            }
            match classify(res.status, &res.body) {
                Failure::Retry(e) => match pauses.next() {
                    Some(pause) => self.transport.pause(*pause),
                    None => return Err(e.into()),
                },
                Failure::Fatal(e) => return Err(e.into()),
            }
        }
    }

    fn url(&self, path: &str, params: &[(&str, String)]) -> String {
        let query: Vec<String> = params
            .iter()
            .map(|(k, v)| format!("{k}={}", encode(v)))
            .collect();
        format!("{}{path}?{}", self.base, query.join("&"))
    }
}

/// A failed `get`: a range past the end is an empty read, not an error.
enum RangeError {
    PastEnd,
    Fs(FsError),
}

impl From<FsError> for RangeError {
    fn from(e: FsError) -> Self {
        RangeError::Fs(e)
    }
}

impl From<RangeError> for FsError {
    fn from(e: RangeError) -> Self {
        match e {
            RangeError::PastEnd => FsError::Io("Google Drive: HTTP 416".into()),
            RangeError::Fs(e) => e,
        }
    }
}

fn parse<P: DeserializeOwned>(res: &Response) -> Result<P, FsError> {
    serde_json::from_slice(&res.body)
        .map_err(|e| FsError::Io(format!("Google Drive: unexpected response ({e})")))
}

/// The `q` parameter: IDs are quoted string literals in Drive's query
/// language.
fn query_text(query: &Query) -> String {
    match query {
        Query::Children { folder, .. } => {
            format!("'{}' in parents and trashed = false", quote(folder))
        }
        Query::SharedWithMe => "sharedWithMe = true and trashed = false".into(),
    }
}

fn quote(literal: &str) -> String {
    literal.replace('\\', "\\\\").replace('\'', "\\'")
}

/// Percent-encode a query value or path segment (RFC 3986 unreserved
/// characters stay).
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod fake {
    //! A scripted [`Transport`]: answers by URL, records requests.

    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;
    use std::time::Duration;

    use atomo_plugin::provider::http::{Request, Response};
    use atomo_plugin::provider::FsError;

    use super::Transport;

    /// A URL pattern and the responses it gets.
    type Rule = (String, VecDeque<Response>);

    /// Answers the first rule whose pattern the URL contains; a rule with
    /// several responses hands them out in turn (the last one repeats).
    #[derive(Clone, Default)]
    pub struct Fake {
        rules: Rc<RefCell<Vec<Rule>>>,
        pub requests: Rc<RefCell<Vec<Request>>>,
        pub pauses: Rc<RefCell<Vec<Duration>>>,
    }

    pub fn response(status: u16, body: impl Into<Vec<u8>>) -> Response {
        Response {
            status,
            headers: Vec::new(),
            body: body.into(),
        }
    }

    impl Fake {
        pub fn on(&self, pattern: &str, responses: Vec<Response>) -> &Self {
            self.rules
                .borrow_mut()
                .push((pattern.to_owned(), responses.into()));
            self
        }

        pub fn json(&self, pattern: &str, body: serde_json::Value) -> &Self {
            self.on(pattern, vec![response(200, body.to_string())])
        }

        pub fn urls(&self) -> Vec<String> {
            self.requests
                .borrow()
                .iter()
                .map(|r| r.url.clone())
                .collect()
        }

        pub fn count(&self, pattern: &str) -> usize {
            self.urls().iter().filter(|u| u.contains(pattern)).count()
        }
    }

    impl Transport for Fake {
        fn send(&self, req: Request) -> Result<Response, FsError> {
            self.requests.borrow_mut().push(req.clone());
            let mut rules = self.rules.borrow_mut();
            let Some((_, queue)) = rules.iter_mut().find(|(p, _)| req.url.contains(p.as_str()))
            else {
                return Ok(response(
                    404,
                    r#"{"error":{"errors":[{"reason":"notFound"}]}}"#,
                ));
            };
            let res = if queue.len() > 1 {
                queue.pop_front()
            } else {
                queue.front().cloned()
            };
            Ok(res.expect("a rule has at least one response"))
        }

        fn pause(&self, duration: Duration) {
            self.pauses.borrow_mut().push(duration);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::fake::{response, Fake};
    use super::*;

    fn api(fake: &Fake) -> DriveApi<Fake> {
        DriveApi::new(fake.clone(), "https://drive.test/")
    }

    #[test]
    fn merges_pages() {
        let fake = Fake::default();
        fake.json(
            "pageToken=p2",
            json!({ "files": [{ "id": "c", "name": "c", "mimeType": "text/plain" }] }),
        )
        .json(
            "/drive/v3/files?",
            json!({
                "nextPageToken": "p2",
                "files": [
                    { "id": "a", "name": "a", "mimeType": "text/plain" },
                    { "id": "b", "name": "b", "mimeType": "text/plain" }
                ]
            }),
        );
        let query = Query::Children {
            folder: "root".into(),
            corpus: Corpus::User,
        };
        let files = api(&fake).list_files(&query).unwrap();
        let ids: Vec<&str> = files.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
        let urls = fake.urls();
        assert_eq!(urls.len(), 2);
        assert!(urls[0].starts_with("https://drive.test/drive/v3/files?q=%27root%27%20in%20parents%20and%20trashed%20%3D%20false&"), "{}", urls[0]);
        assert!(urls[0].contains("pageSize=1000"));
        assert!(urls[0].contains("supportsAllDrives=true&includeItemsFromAllDrives=true"));
        assert!(!urls[0].contains("pageToken"));
        assert!(urls[1].ends_with("&pageToken=p2"));
    }

    #[test]
    fn scopes_listings_to_a_shared_drive() {
        let fake = Fake::default();
        fake.json("/drive/v3/files?", json!({ "files": [] }));
        let query = Query::Children {
            folder: "F".into(),
            corpus: Corpus::Drive("0AB".into()),
        };
        api(&fake).list_files(&query).unwrap();
        assert!(fake.urls()[0].contains("corpora=drive&driveId=0AB"));
    }

    #[test]
    fn caps_runaway_pagination() {
        let fake = Fake::default();
        fake.json(
            "/drive/v3/files?",
            json!({ "files": [], "nextPageToken": "again" }),
        );
        let query = Query::SharedWithMe;
        assert!(matches!(api(&fake).list_files(&query), Err(FsError::Io(_))));
        assert_eq!(fake.urls().len(), MAX_PAGES);
    }

    #[test]
    fn ranged_downloads() {
        let fake = Fake::default();
        fake.on("/files/f1?alt=media", vec![response(206, "wor")])
            .on("/files/f2?alt=media", vec![response(416, "")])
            .on("/files/f3?alt=media", vec![response(200, "hello world")]);
        let api = api(&fake);
        assert_eq!(api.download("f1", 6, 3).unwrap(), b"wor");
        let range = fake.requests.borrow()[0].headers.clone();
        assert_eq!(range, [("range".to_owned(), "bytes=6-8".to_owned())]);
        assert!(api.download("f2", 50, 3).unwrap().is_empty());
        assert_eq!(api.download("f3", 6, 3).unwrap(), b"wor");
        assert!(api.download("f1", 0, 0).unwrap().is_empty());
    }

    #[test]
    fn retries_rate_limits_then_reports_busy() {
        let limited = || {
            response(
                403,
                r#"{"error":{"code":403,"errors":[{"reason":"userRateLimitExceeded"}]}}"#,
            )
        };
        let fake = Fake::default();
        fake.on(
            "/files/ok",
            vec![
                limited(),
                response(200, r#"{"id":"ok","name":"n","mimeType":"text/plain"}"#),
            ],
        )
        .on("/files/never", vec![limited()]);
        let api = api(&fake);
        assert_eq!(api.file("ok").unwrap().name, "n");
        assert_eq!(fake.pauses.borrow().len(), 1);
        assert!(matches!(api.file("never"), Err(FsError::Busy)));
        assert_eq!(fake.count("/files/never"), 3);
        assert!(matches!(api.file("missing"), Err(FsError::NotFound)));
    }
}
