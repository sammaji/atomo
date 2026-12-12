//! Proof Key for Code Exchange (RFC 7636, `S256`) and the `state` nonce.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use sha2::{Digest, Sha256};

/// A fresh verifier, its challenge and a `state` value for one sign-in.
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
    pub state: String,
}

impl Pkce {
    pub fn new() -> std::io::Result<Pkce> {
        let verifier = random_token(32)?;
        Ok(Pkce {
            challenge: challenge(&verifier),
            verifier,
            state: random_token(16)?,
        })
    }
}

/// `BASE64URL(SHA256(verifier))`, unpadded.
pub fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// `bytes` of OS randomness, base64url-encoded (43 characters for 32 bytes,
/// within the verifier's 43–128 character range).
fn random_token(bytes: usize) -> std::io::Result<String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc7636_example() {
        // RFC 7636, appendix B.
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let p = Pkce::new().unwrap();
        assert_eq!(p.verifier.len(), 43);
        assert_ne!(p.verifier, Pkce::new().unwrap().verifier);
        assert_eq!(p.challenge, challenge(&p.verifier));
    }
}
