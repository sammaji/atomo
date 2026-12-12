//! Validation of entry names, with the rules of the platform Atomo runs on.

use crate::{VfsError, VfsResult};

/// Which platform's naming rules apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameRules {
    /// Rules every platform shares: non-empty, not `.`/`..`, no `/`, `\`,
    /// NUL or control characters.
    Portable,
    /// Portable plus Windows: no `<>:"|?*`, no trailing dot or space, no
    /// reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`,
    /// `LPT1`–`LPT9`, also with an extension: `nul.txt`).
    Windows,
}

impl NameRules {
    /// The rules of the platform Atomo runs on.
    pub const HOST: NameRules = if cfg!(windows) {
        NameRules::Windows
    } else {
        NameRules::Portable
    };
}

/// Why a name was refused by [`check_name`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NameError {
    #[error("is empty")]
    Empty,
    #[error("is `.` or `..`")]
    DotSegment,
    #[error("contains a path separator")]
    Separator,
    #[error("contains a control character")]
    ControlCharacter,
    #[error("contains a character Windows does not allow (<>:\"|?*)")]
    WindowsCharacter,
    #[error("ends with a dot or a space, which Windows does not allow")]
    WindowsTrailing,
    #[error("is a reserved device name on Windows")]
    WindowsReserved,
}

/// Checks `name` against `rules`.
///
/// Applied by the router to names coming *from* providers (invalid entries are
/// dropped from listings, so a hostile archive or server cannot smuggle `..`
/// or a separator into a path: the Zip Slip class, handled once for all
/// providers) and to names used to *create* entries (rejected with
/// [`VfsError::InvalidName`]).
pub fn check_name(name: &str, rules: NameRules) -> Result<(), NameError> {
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name == "." || name == ".." {
        return Err(NameError::DotSegment);
    }
    if name.contains(['/', '\\']) {
        return Err(NameError::Separator);
    }
    if name.chars().any(char::is_control) {
        return Err(NameError::ControlCharacter);
    }
    if rules == NameRules::Windows {
        if name.contains(['<', '>', ':', '"', '|', '?', '*']) {
            return Err(NameError::WindowsCharacter);
        }
        if name.ends_with(['.', ' ']) {
            return Err(NameError::WindowsTrailing);
        }
        let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
        if is_windows_reserved(stem) {
            return Err(NameError::WindowsReserved);
        }
    }
    Ok(())
}

fn is_windows_reserved(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    match upper.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" => true,
        _ => {
            let (Some(prefix), Some(digit)) = (upper.get(..3), upper.get(3..)) else {
                return false;
            };
            (prefix == "COM" || prefix == "LPT")
                && matches!(
                    digit,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
        }
    }
}

/// [`check_name`] with the host's rules, as a [`VfsError::InvalidName`].
pub fn validate_name(name: &str) -> VfsResult<()> {
    check_name(name, NameRules::HOST)
        .map_err(|why| VfsError::InvalidName(format!("{name:?} {why}")))
}

/// [`check_name`] with the host's rules.
pub fn is_valid_name(name: &str) -> bool {
    check_name(name, NameRules::HOST).is_ok()
}
