//! The one-shot loopback listener the browser is redirected to after the
//! user signs in (`http://127.0.0.1:<port>/callback?code=…&state=…`).
//!
//! It binds a random port on `127.0.0.1` only, answers each request with a
//! small page, and returns the first callback carrying the expected `state`.
//! Anything else on the port (a favicon request) gets a 404; a callback with
//! a wrong `state` ends the sign-in, since it can only come from someone
//! other than the provider.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use url::Url;

/// How long one connection may take to send its request line.
const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest request line accepted.
const MAX_REQUEST_LINE: usize = 8 << 10;
/// How often the accept loop wakes to check the deadline.
const POLL: Duration = Duration::from_millis(25);

/// What the callback brought back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Callback {
    Code(String),
    /// The provider reported an error (`error=access_denied`…).
    Refused(String),
}

pub struct Loopback {
    listener: TcpListener,
    port: u16,
}

impl Loopback {
    pub fn bind() -> std::io::Result<Loopback> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        Ok(Loopback { listener, port })
    }

    /// The `redirect_uri` to register with the authorization request.
    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}/callback", self.port)
    }

    /// Wait for the callback until `deadline`; `title` names the service on
    /// the page the browser shows.
    pub fn wait(&self, state: &str, title: &str, deadline: Instant) -> Result<Callback, String> {
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(result) = handle(stream, state, title) {
                        return result;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return Err("the sign-in timed out".into());
                    }
                    std::thread::sleep(POLL);
                }
                Err(e) => return Err(format!("the sign-in listener failed: {e}")),
            }
        }
    }
}

/// Serve one connection. `None`: not the callback, keep waiting.
fn handle(mut stream: TcpStream, state: &str, title: &str) -> Option<Result<Callback, String>> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let mut line = String::new();
    BufReader::new((&stream).take(MAX_REQUEST_LINE as u64))
        .read_line(&mut line)
        .ok()?;
    let target = line
        .strip_prefix("GET ")
        .and_then(|rest| rest.split(' ').next())
        .unwrap_or("");
    let Some(url) = Url::parse("http://127.0.0.1")
        .ok()
        .and_then(|base| base.join(target).ok())
        .filter(|u| u.path() == "/callback")
    else {
        respond(&mut stream, "404 Not Found", "Not found.");
        return None;
    };
    let param = |key: &str| {
        url.query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
    };
    if param("state").as_deref() != Some(state) {
        respond(
            &mut stream,
            "400 Bad Request",
            "This sign-in link is not the one Atomo is waiting for. You can close this tab.",
        );
        return Some(Err("the sign-in callback had the wrong state".into()));
    }
    let result = match (param("code"), param("error")) {
        (_, Some(error)) => {
            let detail = param("error_description").unwrap_or(error);
            respond(
                &mut stream,
                "200 OK",
                &format!(
                    "Signing in to {title} did not complete ({detail}). You can close this tab."
                ),
            );
            Ok(Callback::Refused(detail))
        }
        (Some(code), None) => {
            respond(
                &mut stream,
                "200 OK",
                &format!("Signed in to {title}. You can close this tab and return to Atomo."),
            );
            Ok(Callback::Code(code))
        }
        (None, None) => {
            respond(
                &mut stream,
                "400 Bad Request",
                "The sign-in response had no code.",
            );
            Err("the sign-in callback had no code".into())
        }
    };
    Some(result)
}

fn respond(stream: &mut TcpStream, status: &str, message: &str) {
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Atomo</title>\
         <body style=\"font:16px system-ui,sans-serif;margin:4em auto;max-width:32em;text-align:center\">\
         <p>{}</p></body>",
        escape(message)
    );
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\n\
         cache-control: no-store\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.flush();
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(port: u16, target: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET {target} HTTP/1.1\r\nhost: x\r\n\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn returns_the_code_for_the_right_state() {
        let lb = Loopback::bind().unwrap();
        let port = lb.port;
        let client = std::thread::spawn(move || {
            let favicon = get(port, "/favicon.ico");
            let page = get(port, "/callback?code=abc&state=s1");
            (favicon, page)
        });
        let got = lb
            .wait("s1", "Drive <x>", Instant::now() + Duration::from_secs(5))
            .unwrap();
        assert_eq!(got, Callback::Code("abc".into()));
        let (favicon, page) = client.join().unwrap();
        assert!(favicon.starts_with("HTTP/1.1 404"));
        assert!(page.contains("Signed in to Drive &lt;x&gt;. You can close this tab"));
    }

    #[test]
    fn wrong_state_and_timeouts_fail() {
        let lb = Loopback::bind().unwrap();
        let port = lb.port;
        let client = std::thread::spawn(move || get(port, "/callback?code=abc&state=evil"));
        let err = lb
            .wait("s1", "x", Instant::now() + Duration::from_secs(5))
            .unwrap_err();
        assert!(err.contains("wrong state"));
        assert!(client.join().unwrap().starts_with("HTTP/1.1 400"));

        let lb = Loopback::bind().unwrap();
        let err = lb
            .wait("s1", "x", Instant::now() + Duration::from_millis(50))
            .unwrap_err();
        assert!(err.contains("timed out"));

        let lb = Loopback::bind().unwrap();
        let port = lb.port;
        let client = std::thread::spawn(move || {
            get(
                port,
                "/callback?error=access_denied&error_description=nope&state=s1",
            )
        });
        let got = lb
            .wait("s1", "x", Instant::now() + Duration::from_secs(5))
            .unwrap();
        assert_eq!(got, Callback::Refused("nope".into()));
        client.join().unwrap();
    }
}
