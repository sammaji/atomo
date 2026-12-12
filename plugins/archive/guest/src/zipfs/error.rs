use std::io;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZipError {
    NotZip(String),
    Truncated(String),
    TooLarge(String),
    Encrypted,
    UnsupportedMethod(u16),
    NotFound,
    IsADirectory,
    NotADirectory,
    Io(String),
}

impl std::fmt::Display for ZipError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ZipError::NotZip(m) => write!(f, "not a ZIP archive: {m}"),
            ZipError::Truncated(m) => write!(f, "truncated or corrupt archive: {m}"),
            ZipError::TooLarge(m) => write!(f, "archive exceeds a limit: {m}"),
            ZipError::Encrypted => f.write_str("encrypted entries are not supported"),
            ZipError::UnsupportedMethod(m) => write!(f, "unsupported compression method {m}"),
            ZipError::NotFound => f.write_str("no such entry in the archive"),
            ZipError::IsADirectory => f.write_str("is a directory"),
            ZipError::NotADirectory => f.write_str("not a directory"),
            ZipError::Io(m) => write!(f, "I/O error: {m}"),
        }
    }
}

impl std::error::Error for ZipError {}

impl From<io::Error> for ZipError {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::UnexpectedEof => ZipError::Truncated(e.to_string()),
            _ => ZipError::Io(e.to_string()),
        }
    }
}

pub type Result<T> = std::result::Result<T, ZipError>;
