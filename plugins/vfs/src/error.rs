//! The closed VFS error model. The UI and the operations engine react to
//! categories ([`VfsError::code`]), never to provider-specific strings.

use std::io;

use atomo_kernel::KernelError;

pub type VfsResult<T> = Result<T, VfsError>;

/// Every VFS failure. The string in each variant is context for humans (usually
/// the URI involved); match on the variant or on [`VfsError::code`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VfsError {
    /// Router level: the string does not parse as a URI the VFS accepts.
    #[error("invalid URI: {0}")]
    InvalidUri(String),
    /// Router level: a name used to create or rename an entry is not allowed
    /// (separators, `..`, control characters, platform-reserved names…).
    #[error("invalid name: {0}")]
    InvalidName(String),
    /// Router level: no provider is registered for the scheme.
    #[error("no provider for scheme `{0}`")]
    NoProvider(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("already exists: {0}")]
    AlreadyExists(String),
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    #[error("not a directory: {0}")]
    NotADirectory(String),
    #[error("is a directory: {0}")]
    IsADirectory(String),
    #[error("directory not empty: {0}")]
    NotEmpty(String),
    /// The provider (or this volume) lacks the capability, or the operation
    /// crosses providers or devices. Callers fall back (e.g. copy + delete).
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("cancelled")]
    Cancelled,
    /// The resource is locked or in use; retrying later may succeed.
    #[error("busy: {0}")]
    Busy(String),
    /// The resource changed since the caller last saw it (an optimistic
    /// write's expected version no longer matches).
    #[error("conflict: {0}")]
    Conflict(String),
    /// More data than the call allows (a read or write size cap).
    #[error("too large: {0}")]
    TooLarge(String),
    /// Transient: offline, timed out, server unreachable. Retry with backoff.
    #[error("unavailable: {0}")]
    Unavailable(String),
    /// Anything else, with detail.
    #[error("I/O error: {0}")]
    Io(String),
}

impl VfsError {
    /// The stable camelCase category, shared with [`KernelError::code`].
    pub fn code(&self) -> &'static str {
        match self {
            VfsError::InvalidUri(_) => "invalidUri",
            VfsError::InvalidName(_) => "invalidName",
            VfsError::NoProvider(_) => "noProvider",
            VfsError::NotFound(_) => "not_found",
            VfsError::AlreadyExists(_) => "alreadyExists",
            VfsError::PermissionDenied(_) => "permissionDenied",
            VfsError::NotADirectory(_) => "notADirectory",
            VfsError::IsADirectory(_) => "isADirectory",
            VfsError::NotEmpty(_) => "notEmpty",
            VfsError::Unsupported(_) => "unsupported",
            VfsError::Cancelled => "cancelled",
            VfsError::Busy(_) => "busy",
            VfsError::Conflict(_) => "conflict",
            VfsError::TooLarge(_) => "tooLarge",
            VfsError::Unavailable(_) => "unavailable",
            VfsError::Io(_) => "io",
        }
    }

    /// Worth retrying with backoff.
    pub fn is_transient(&self) -> bool {
        matches!(self, VfsError::Busy(_) | VfsError::Unavailable(_))
    }

    pub fn unsupported(what: impl std::fmt::Display) -> Self {
        VfsError::Unsupported(what.to_string())
    }

    /// Map an I/O error, with `context` (usually the URI or path) as the detail.
    pub fn from_io(e: io::Error, context: impl std::fmt::Display) -> Self {
        use io::ErrorKind as K;
        let detail = || format!("{context}: {e}");
        match e.kind() {
            K::NotFound => VfsError::NotFound(context.to_string()),
            K::PermissionDenied | K::ReadOnlyFilesystem => VfsError::PermissionDenied(detail()),
            K::AlreadyExists => VfsError::AlreadyExists(context.to_string()),
            K::NotADirectory => VfsError::NotADirectory(context.to_string()),
            K::IsADirectory => VfsError::IsADirectory(context.to_string()),
            K::DirectoryNotEmpty => VfsError::NotEmpty(context.to_string()),
            K::Unsupported | K::CrossesDevices => VfsError::Unsupported(detail()),
            K::InvalidFilename => VfsError::InvalidName(detail()),
            K::ResourceBusy | K::WouldBlock | K::Deadlock | K::ExecutableFileBusy => {
                VfsError::Busy(detail())
            }
            K::Interrupted => VfsError::Cancelled,
            K::TimedOut
            | K::ConnectionRefused
            | K::ConnectionReset
            | K::ConnectionAborted
            | K::NotConnected
            | K::BrokenPipe
            | K::HostUnreachable
            | K::NetworkUnreachable
            | K::NetworkDown
            | K::StaleNetworkFileHandle
            | K::AddrNotAvailable => VfsError::Unavailable(detail()),
            _ => Self::from_raw_os(&e).unwrap_or_else(|| VfsError::Io(detail())),
        }
    }

    /// errno values std does not classify (yet) but the VFS must.
    fn from_raw_os(e: &io::Error) -> Option<Self> {
        #[cfg(unix)]
        {
            let code = e.raw_os_error()?;
            // ELOOP: a symlink where a directory was expected (O_NOFOLLOW, loops).
            if code == libc_eloop() {
                return Some(VfsError::NotADirectory(e.to_string()));
            }
            None
        }
        #[cfg(not(unix))]
        {
            let _ = e;
            None
        }
    }
}

#[cfg(unix)]
const fn libc_eloop() -> i32 {
    // Linux 40, the BSDs and macOS 62.
    if cfg!(any(target_os = "linux", target_os = "android")) {
        40
    } else {
        62
    }
}

impl From<io::Error> for VfsError {
    fn from(e: io::Error) -> Self {
        VfsError::from_io(e, "I/O")
    }
}

impl From<VfsError> for KernelError {
    fn from(e: VfsError) -> Self {
        KernelError::new(e.code(), e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_kinds_map_to_categories() {
        let cases = [
            (io::ErrorKind::NotFound, "not_found"),
            (io::ErrorKind::PermissionDenied, "permissionDenied"),
            (io::ErrorKind::AlreadyExists, "alreadyExists"),
            (io::ErrorKind::DirectoryNotEmpty, "notEmpty"),
            (io::ErrorKind::IsADirectory, "isADirectory"),
            (io::ErrorKind::NotADirectory, "notADirectory"),
            (io::ErrorKind::CrossesDevices, "unsupported"),
            (io::ErrorKind::ResourceBusy, "busy"),
            (io::ErrorKind::TimedOut, "unavailable"),
            (io::ErrorKind::StorageFull, "io"),
        ];
        for (kind, code) in cases {
            assert_eq!(
                VfsError::from_io(io::Error::from(kind), "x").code(),
                code,
                "{kind:?}"
            );
        }
        let k: KernelError = VfsError::NotEmpty("file:///a".into()).into();
        assert_eq!(k.code, "notEmpty");
        assert!(k.message.contains("file:///a"));
    }
}
