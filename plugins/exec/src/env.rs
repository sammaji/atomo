//! The environment a program starts with: the user's identity, locale and
//! temporary folder, and the trusted `PATH`. Nothing else of the app's
//! environment (tokens, proxies, `LD_PRELOAD`-style hooks) reaches it.

use std::ffi::OsString;

/// Variables passed through from the app's environment when set.
const PASSED: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "TMPDIR",
    "TZ",
    // The agent socket lets tools like git and ssh use the user's loaded keys
    // without a prompt. It grants nothing beyond what an exec grant already
    // means: the program runs with the user's full permissions.
    "SSH_AUTH_SOCK",
    // Windows needs these to start most programs at all.
    "SystemRoot",
    "windir",
    "USERPROFILE",
    "TEMP",
    "TMP",
    "APPDATA",
    "LOCALAPPDATA",
];

/// The scrubbed environment, with `PATH` set to `path`.
pub fn scrubbed(path: OsString) -> Vec<(OsString, OsString)> {
    scrub(std::env::vars_os(), path)
}

fn scrub(
    vars: impl Iterator<Item = (OsString, OsString)>,
    path: OsString,
) -> Vec<(OsString, OsString)> {
    let mut out: Vec<(OsString, OsString)> = vars
        .filter(|(k, _)| {
            let k = k.to_string_lossy();
            PASSED.contains(&k.as_ref()) || k.starts_with("LC_")
        })
        .collect();
    out.push(("PATH".into(), path));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_identity_locale_and_path_pass() {
        let vars = [
            ("HOME", "/home/me"),
            ("LC_ALL", "en_US.UTF-8"),
            ("PATH", "/tmp/evil"),
            ("GITHUB_TOKEN", "secret"),
            ("DYLD_INSERT_LIBRARIES", "/tmp/x.dylib"),
        ]
        .into_iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        let out = scrub(vars, "/usr/bin".into());
        let keys: Vec<_> = out
            .iter()
            .map(|(k, v)| (k.to_str().unwrap(), v.to_str().unwrap()))
            .collect();
        assert_eq!(
            keys,
            [
                ("HOME", "/home/me"),
                ("LC_ALL", "en_US.UTF-8"),
                ("PATH", "/usr/bin")
            ]
        );
    }
}
