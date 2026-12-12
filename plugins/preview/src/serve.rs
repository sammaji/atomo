//! Serving capability URLs: token lookup, `Range` handling and the security headers.

use atomo_vfs::{Url, Vfs, VfsError};

use crate::grants::is_token;
use crate::http::{self, Served};
use crate::{Preview, CONTENT_CSP, SCHEME};

impl Preview {
    /// Serve a protocol request URL (either platform form, see [`http`]).
    pub async fn handle(&self, request_uri: &str, range: Option<&str>, head: bool) -> Served {
        match http::request_path(SCHEME, request_uri) {
            // `/<token>/<name>`: the name is cosmetic (extensions help players).
            Some(path) if !path.is_empty() => self.serve(&path[0], range, head).await,
            _ => Served::error(404),
        }
    }

    /// The response for `token` with an optional `Range` header. `head`
    /// computes headers without a body.
    pub async fn serve(&self, token: &str, range: Option<&str>, head: bool) -> Served {
        if !is_token(token) {
            return Served::error(404);
        }
        let Some(grant) = self.grants.get(token, true) else {
            return Served::error(404);
        };
        match read_range(&self.vfs, &grant.uri, &grant.mime, range, head).await {
            Ok(served) => served,
            Err(e) => {
                if matches!(
                    e,
                    VfsError::NotFound(_)
                        | VfsError::PermissionDenied(_)
                        | VfsError::IsADirectory(_)
                ) {
                    // Not readable anymore: the capability dies with it.
                    self.close(token);
                    Served::error(404)
                } else if e.is_transient() {
                    Served::error(503)
                } else {
                    Served::error(500)
                }
            }
        }
    }
}

async fn read_range(
    vfs: &Vfs,
    uri: &Url,
    mime: &str,
    range: Option<&str>,
    head: bool,
) -> Result<Served, VfsError> {
    let mut reader = vfs.open_reader(uri).await?;
    let total = reader.entry().size;
    let mut headers = vec![
        ("Content-Type", mime.to_owned()),
        ("Accept-Ranges", "bytes".to_owned()),
        ("Cache-Control", "no-store".to_owned()),
        ("X-Content-Type-Options", "nosniff".to_owned()),
        ("Content-Security-Policy", CONTENT_CSP.to_owned()),
    ];
    let requested = match range.map(http::parse_range) {
        None if total <= http::MAX_WHOLE => None,
        // Too big to buffer whole: hand out the first chunk, players continue with Range.
        None => Some(http::ByteRange::From(0, None)),
        Some(Ok(r)) => Some(r),
        Some(Err(_)) => {
            return Ok(unsatisfiable(headers, total));
        }
    };
    let (status, start, end) = match requested {
        None => (200, 0, total.checked_sub(1)),
        Some(r) => match r.resolve(total, http::MAX_CHUNK) {
            Some((s, e)) => (206, s, Some(e)),
            None => return Ok(unsatisfiable(headers, total)),
        },
    };
    let len = end.map_or(0, |e| e - start + 1);
    let body = if head || len == 0 {
        Vec::new()
    } else {
        let mut body = Vec::with_capacity(len as usize);
        while (body.len() as u64) < len {
            let want = (len - body.len() as u64) as usize;
            let chunk = reader
                .read_at(start + body.len() as u64, want.min(atomo_vfs::MAX_READ))
                .await?;
            if chunk.is_empty() {
                break; // shrank since opening
            }
            body.extend_from_slice(&chunk);
        }
        body.truncate(len as usize);
        body
    };
    let served = if head { len } else { body.len() as u64 };
    if status == 206 {
        if served == 0 {
            return Ok(unsatisfiable(headers, total)); // shrank since the range was resolved
        }
        let last = start + served - 1;
        headers.push(("Content-Range", format!("bytes {start}-{last}/{total}")));
    }
    headers.push(("Content-Length", served.to_string()));
    Ok(Served {
        status,
        headers,
        body,
    })
}

fn unsatisfiable(mut headers: Vec<(&'static str, String)>, total: u64) -> Served {
    headers.push(("Content-Range", format!("bytes */{total}")));
    headers.push(("Content-Length", "0".into()));
    Served {
        status: 416,
        headers,
        body: Vec::new(),
    }
}
