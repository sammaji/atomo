//! Drive API failures as file-system errors.
//!
//! Google answers errors with a JSON body naming a `reason`
//! (`{"error": {"code": 403, "errors": [{"reason": "rateLimitExceeded"}], …}}`);
//! the status alone is ambiguous (403 is a rate limit or a refusal).

use atomo_plugin::provider::FsError;
use serde::Deserialize;

/// What to do about a failed request.
#[derive(Debug, Clone)]
pub enum Failure {
    /// Transient (rate limit, server error): retry after a pause; `FsError`
    /// is the answer once retries are exhausted.
    Retry(FsError),
    Fatal(FsError),
}

/// The message shown when Google does not accept the sign-in.
pub const SIGN_IN_AGAIN: &str =
    "not signed in to Google Drive: sign in from the plugin's settings or run “Google Drive: Connect”";

#[derive(Debug, Default, Deserialize)]
struct Body {
    #[serde(default)]
    error: Option<ErrorObject>,
}

#[derive(Debug, Default, Deserialize)]
struct ErrorObject {
    #[serde(default)]
    message: String,
    #[serde(default)]
    errors: Vec<ErrorItem>,
}

#[derive(Debug, Deserialize)]
struct ErrorItem {
    #[serde(default)]
    reason: String,
}

/// Classify a non-2xx response.
pub fn classify(status: u16, body: &[u8]) -> Failure {
    let parsed: Body = serde_json::from_slice(body).unwrap_or_default();
    let error = parsed.error.unwrap_or_default();
    let reason = error.errors.first().map_or("", |e| e.reason.as_str());
    let detail = || {
        let message = if error.message.is_empty() {
            String::from_utf8_lossy(body).chars().take(200).collect()
        } else {
            error.message.clone()
        };
        format!("Google Drive: HTTP {status}: {message}")
    };
    match (status, reason) {
        (401, _) => Failure::Fatal(FsError::Unavailable(SIGN_IN_AGAIN.into())),
        (403 | 429, "rateLimitExceeded" | "userRateLimitExceeded" | "sharingRateLimitExceeded")
        | (429, _) => Failure::Retry(FsError::Busy),
        (403, "downloadQuotaExceeded") => Failure::Fatal(FsError::Unavailable(detail())),
        (403, "fileNotDownloadable") => Failure::Fatal(FsError::Unsupported),
        (403, "exportSizeLimitExceeded") => Failure::Fatal(FsError::Io(detail())),
        // The usual first-run problem: the OAuth client's project doesn't have
        // the Drive API enabled. Google's message says how to enable it.
        (403, "accessNotConfigured" | "SERVICE_DISABLED") => Failure::Fatal(FsError::Unavailable(format!(
            "{}. Enable the Google Drive API for the Google Cloud project of your OAuth client, then try again.",
            detail()
        ))),
        (403, "insufficientFilePermissions" | "forbidden" | "domainPolicy") => {
            Failure::Fatal(FsError::PermissionDenied)
        }
        // Anything else (scopes, project setup…) is not a per-file refusal:
        // show what Google said instead of a bare "permission denied".
        (403, _) => Failure::Fatal(FsError::Unavailable(detail())),
        (404 | 410, _) => Failure::Fatal(FsError::NotFound),
        (500..=599, _) => Failure::Retry(FsError::Unavailable(detail())),
        _ => Failure::Fatal(FsError::Io(detail())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn google(code: u16, reason: &str) -> Vec<u8> {
        format!(
            r#"{{"error":{{"code":{code},"message":"m","errors":[{{"domain":"usageLimits","reason":"{reason}"}}]}}}}"#
        )
        .into_bytes()
    }

    #[test]
    fn explains_a_disabled_drive_api() {
        let body = br#"{"error":{"code":403,"message":"Google Drive API has not been used in project 123 before or it is disabled.","errors":[{"reason":"accessNotConfigured"}]}}"#;
        match classify(403, body) {
            Failure::Fatal(FsError::Unavailable(m)) => {
                assert!(m.contains("has not been used in project 123"), "{m}");
                assert!(m.contains("Enable the Google Drive API"), "{m}");
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            classify(403, &google(403, "insufficientScopes")),
            Failure::Fatal(FsError::Unavailable(_))
        ));
    }

    #[test]
    fn maps_statuses_and_reasons() {
        use FsError::*;
        assert!(matches!(
            classify(401, b""),
            Failure::Fatal(Unavailable(m)) if m == SIGN_IN_AGAIN
        ));
        for reason in ["userRateLimitExceeded", "rateLimitExceeded"] {
            assert!(matches!(
                classify(403, &google(403, reason)),
                Failure::Retry(Busy)
            ));
        }
        assert!(matches!(classify(429, b"slow down"), Failure::Retry(Busy)));
        assert!(matches!(
            classify(403, &google(403, "insufficientFilePermissions")),
            Failure::Fatal(PermissionDenied)
        ));
        assert!(matches!(
            classify(403, &google(403, "fileNotDownloadable")),
            Failure::Fatal(Unsupported)
        ));
        assert!(matches!(
            classify(404, &google(404, "notFound")),
            Failure::Fatal(NotFound)
        ));
        assert!(matches!(
            classify(503, &google(503, "backendError")),
            Failure::Retry(Unavailable(m)) if m == "Google Drive: HTTP 503: m"
        ));
        assert!(matches!(
            classify(400, b"bad query"),
            Failure::Fatal(Io(m)) if m == "Google Drive: HTTP 400: bad query"
        ));
    }
}
