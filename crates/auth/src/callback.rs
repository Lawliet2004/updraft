//! A tiny loopback listener that accepts exactly one sign-in reply.

use std::{collections::HashMap, net::Ipv4Addr, time::Duration};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use url::Url;

use crate::{AuthError, Secret};

const PATH: &str = "/auth/callback";

pub(crate) struct CallbackListener {
    listener: TcpListener,
    pub redirect_uri: String,
}

#[derive(Debug)]
pub(crate) struct Callback {
    pub code: Secret,
    pub client_id: Option<String>,
}

impl CallbackListener {
    /// Only this computer can connect: the socket is bound to 127.0.0.1.
    pub async fn bind() -> Result<Self, AuthError> {
        let listener =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.map_err(AuthError::Listener)?;
        let port = listener.local_addr().map_err(AuthError::Listener)?.port();
        Ok(Self { listener, redirect_uri: format!("http://127.0.0.1:{port}{PATH}") })
    }

    pub async fn wait(
        self,
        state: &str,
        issuer: &str,
        limit: Duration,
    ) -> Result<Callback, AuthError> {
        tokio::time::timeout(limit, self.serve(state, issuer))
            .await
            .map_err(|_| AuthError::TimedOut)?
    }

    async fn serve(&self, state: &str, issuer: &str) -> Result<Callback, AuthError> {
        loop {
            let (mut stream, _) = self.listener.accept().await.map_err(AuthError::Listener)?;
            // One silent connection must not block the real reply for long.
            let target = match tokio::time::timeout(
                Duration::from_secs(5),
                read_target(&mut stream),
            )
            .await
            {
                Ok(Some(target)) => target,
                _ => continue,
            };
            match parse(&target, state, issuer) {
                Reply::NotOurs => {
                    respond(&mut stream, "404 Not Found", "Nothing here.").await;
                }
                // Another page on this computer may be guessing. Keep waiting.
                Reply::WrongState => {
                    respond(
                        &mut stream,
                        "400 Bad Request",
                        "This sign-in link is not valid any more.",
                    )
                    .await;
                }
                Reply::Done(result) => {
                    let text = match &result {
                        Ok(_) => "Signed in. You can close this tab and return to the app.",
                        Err(AuthError::Denied) => "Sign-in was cancelled. You can close this tab.",
                        Err(_) => "Sign-in did not work. Return to the app to try again.",
                    };
                    respond(&mut stream, "200 OK", text).await;
                    return result;
                }
            }
        }
    }
}

enum Reply {
    NotOurs,
    WrongState,
    Done(Result<Callback, AuthError>),
}

fn parse(target: &str, state: &str, issuer: &str) -> Reply {
    let Ok(url) = Url::parse("http://127.0.0.1").and_then(|base| base.join(target)) else {
        return Reply::NotOurs;
    };
    if url.path() != PATH || url.host_str() != Some("127.0.0.1") {
        return Reply::NotOurs;
    }
    let mut query = HashMap::new();
    for (key, value) in url.query_pairs() {
        // A repeated parameter is ambiguous, so the reply is not trusted.
        if query.insert(key.into_owned(), value.into_owned()).is_some() {
            return Reply::WrongState;
        }
    }
    // State comes first. Nothing else is believed until it matches.
    if query.get("state").map(String::as_str) != Some(state) {
        return Reply::WrongState;
    }
    if query.get("iss").is_some_and(|iss| iss != issuer) {
        return Reply::Done(Err(AuthError::Authorization("unexpected issuer".into())));
    }
    if let Some(error) = query.get("error") {
        return Reply::Done(Err(if error == "access_denied" {
            AuthError::Denied
        } else {
            let plain: String =
                error.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(64).collect();
            AuthError::Authorization(plain)
        }));
    }
    Reply::Done(match query.remove("code").filter(|c| !c.is_empty()) {
        Some(code) => Ok(Callback {
            code: Secret::new(code),
            client_id: query.remove("client_id").filter(|c| !c.is_empty()),
        }),
        None => Err(AuthError::Authorization("the reply had no code".into())),
    })
}

/// Reads the request head and returns the path and query of a `GET`.
async fn read_target(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 2048];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 || head.len() + n > 32 * 1024 {
            return None;
        }
        head.extend_from_slice(&chunk[..n]);
    }
    let line = std::str::from_utf8(&head).ok()?.lines().next()?;
    let mut parts = line.split(' ');
    (parts.next()? == "GET").then_some(())?;
    parts.next().map(str::to_owned)
}

async fn respond(stream: &mut TcpStream, status: &str, text: &str) {
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>Updraft</title>\
         <body style=\"font:18px system-ui;margin:20vh auto;max-width:28em;text-align:center\">\
         <p>{text}</p>"
    );
    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    // The browser page is a courtesy. The sign-in result does not depend on it.
    let _ = stream.write_all(reply.as_bytes()).await;
    let _ = stream.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    const ISS: &str = "https://auth.openai.com";

    #[test]
    fn state_is_checked_before_error_and_code() {
        for target in [
            "/auth/callback?error=access_denied",
            "/auth/callback?state=bad&code=c",
            "/auth/callback?state=good&state=bad&code=c",
        ] {
            assert!(matches!(parse(target, "good", ISS), Reply::WrongState), "{target}");
        }
        assert!(matches!(
            parse("/auth/callback?state=good&error=access_denied", "good", ISS),
            Reply::Done(Err(AuthError::Denied))
        ));
    }

    #[test]
    fn only_the_exact_path_counts() {
        for target in ["/callback?state=good&code=c", "/favicon.ico", "//evil.test/auth/callback"] {
            assert!(matches!(parse(target, "good", ISS), Reply::NotOurs), "{target}");
        }
    }

    #[test]
    fn a_foreign_issuer_is_refused() {
        assert!(matches!(
            parse("/auth/callback?state=good&code=c&iss=https://evil.test", "good", ISS),
            Reply::Done(Err(AuthError::Authorization(_)))
        ));
    }
}
