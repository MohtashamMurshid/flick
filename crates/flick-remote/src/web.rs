//! Browsers: pages on an allowed web origin, such as
//! `https://flick.mohtasham.dev/watch`, use the server straight from the
//! viewer's browser. The video never passes through the web host.
//!
//! - **CORS.** Responses carry `Access-Control-Allow-Origin` for the allowed
//!   origins only. Preflights from those origins are answered here, before
//!   the token check, because a browser sends them without the
//!   `Authorization` header.
//! - **Watch tickets.** A `<video>` or `<img>` element, and Safari's own HLS
//!   player, cannot send a bearer token. `POST /v1/watch` (with the token)
//!   answers a ticket that works as a path prefix for a while:
//!   `/v1/w/<ticket>/media/<id>` reads `/v1/media/<id>`, and the same goes
//!   for posters, HLS, and subtitles. Relative segment names in an HLS
//!   playlist stay under the prefix. A ticket only reads: any other method
//!   or route under `/v1/w/` answers 404.
//!
//! A ticket is its expiry and an HMAC-SHA256 of that expiry keyed with the
//! pairing token, so the server keeps no state for it, and a new token ends
//! every ticket at once.

use crate::protocol::ErrorBody;
use axum::{
    Json,
    body::Body,
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};

/// The page that lists and plays a Flick library in a browser.
pub const WATCH_PAGE: &str = "https://flick.mohtasham.dev/watch";

/// Origins allowed by default: the site that hosts [`WATCH_PAGE`].
pub const DEFAULT_ORIGINS: [&str; 1] = ["https://flick.mohtasham.dev"];

/// How long a watch ticket works. A page asks for a new one well before.
pub const TICKET_LIFETIME: Duration = Duration::from_secs(12 * 60 * 60);

/// Requests under this prefix carry a ticket instead of the token.
pub const TICKET_PREFIX: &str = "/v1/w/";

/// What a ticket may read, as the path after `/v1/`.
const READABLE: [&str; 4] = ["media/", "poster/", "hls/", "subtitles/"];

/// Hex digits of the expiry, then of the truncated HMAC.
const EXPIRY_DIGITS: usize = 16;
const MAC_BYTES: usize = 16;

/// Keeps tickets apart from any other use of the token as a key.
const TICKET_CONTEXT: &[u8] = b"flick watch ticket v1\0";

/// How long a browser may reuse a preflight answer.
const PREFLIGHT_MAX_AGE: &str = "600";

/// Headers a page may send, besides the CORS-safelisted ones.
const ALLOWED_HEADERS: &str = "authorization, content-type, range";

/// Headers a page may read from a response, besides the safelisted ones.
const EXPOSED_HEADERS: &str = "content-range, accept-ranges, content-length, retry-after";

/// Which origins may use the server from a browser. Each is a scheme, a
/// host, and an optional port, such as `https://flick.mohtasham.dev`,
/// without a path or a trailing slash.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebAccess {
    pub origins: Vec<String>,
}

impl WebAccess {
    /// [`DEFAULT_ORIGINS`] and these extra origins.
    pub fn with_origins(extra: impl IntoIterator<Item = String>) -> anyhow::Result<Self> {
        let mut origins: Vec<String> = DEFAULT_ORIGINS.map(str::to_owned).into();
        for origin in extra {
            let origin = origin.trim().trim_end_matches('/').to_owned();
            anyhow::ensure!(
                is_origin(&origin),
                "{origin} is not a web origin. Give a scheme and host, like https://example.com or http://localhost:4321."
            );
            if !origins.contains(&origin) {
                origins.push(origin);
            }
        }
        Ok(Self { origins })
    }
}

/// `http://` or `https://`, a host, and an optional port; nothing else.
fn is_origin(text: &str) -> bool {
    let Some(rest) = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
    else {
        return false;
    };
    !rest.is_empty()
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']'))
}

/// State for [`gate`].
pub(crate) struct Gate {
    token: String,
    origins: Vec<String>,
}

impl Gate {
    pub(crate) fn new(token: String, access: Option<&WebAccess>) -> Self {
        Self {
            token,
            origins: access
                .map(|access| access.origins.clone())
                .unwrap_or_default(),
        }
    }

    fn allowed_origin(&self, headers: &HeaderMap) -> Option<HeaderValue> {
        let origin = headers.get(header::ORIGIN)?;
        let text = origin.to_str().ok()?;
        self.origins
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(text))
            .then(|| origin.clone())
    }
}

/// Marks a request let in by a watch ticket rather than the token.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ticketed;

/// Runs before routing: answers preflights from allowed origins, turns a
/// ticket path into the route it stands for, and adds the CORS headers to
/// every response for an allowed origin.
pub(crate) async fn gate(
    State(gate): State<Arc<Gate>>,
    mut request: Request,
    next: Next,
) -> Response {
    let origin = gate.allowed_origin(request.headers());
    if let Some(origin) = &origin
        && request.method() == Method::OPTIONS
        && request
            .headers()
            .contains_key(header::ACCESS_CONTROL_REQUEST_METHOD)
    {
        return preflight(origin.clone(), request.headers());
    }
    if request.uri().path().starts_with(TICKET_PREFIX) {
        match admit(&gate.token, request.method(), request.uri(), now()) {
            Some(uri) => {
                *request.uri_mut() = uri;
                request.extensions_mut().insert(Ticketed);
            }
            None => {
                let mut response = (
                    StatusCode::NOT_FOUND,
                    Json(ErrorBody {
                        message: "This link has expired or is not valid. Reload the page.".into(),
                    }),
                )
                    .into_response();
                allow(&mut response, origin);
                return response;
            }
        }
    }
    let mut response = next.run(request).await;
    allow(&mut response, origin);
    response
}

fn preflight(origin: HeaderValue, request: &HeaderMap) -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::NO_CONTENT;
    let headers = response.headers_mut();
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, HEAD, POST, PUT, DELETE"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static(ALLOWED_HEADERS),
    );
    headers.insert(
        header::ACCESS_CONTROL_MAX_AGE,
        HeaderValue::from_static(PREFLIGHT_MAX_AGE),
    );
    headers.append(header::VARY, HeaderValue::from_static("Origin"));
    // Chrome's Private Network Access preflight for a public page that
    // reaches a private address, such as a Tailscale one.
    if request
        .get("access-control-request-private-network")
        .is_some_and(|value| value == "true")
    {
        headers.insert(
            "access-control-allow-private-network",
            HeaderValue::from_static("true"),
        );
    }
    response
}

fn allow(response: &mut Response, origin: Option<HeaderValue>) {
    let headers = response.headers_mut();
    headers.append(header::VARY, HeaderValue::from_static("Origin"));
    if let Some(origin) = origin {
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        headers.insert(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            HeaderValue::from_static(EXPOSED_HEADERS),
        );
    }
}

/// The route a ticket path stands for, if the ticket is valid at `now`, the
/// method only reads, and the route is one a ticket may read.
fn admit(token: &str, method: &Method, uri: &Uri, now: u64) -> Option<Uri> {
    if method != Method::GET && method != Method::HEAD {
        return None;
    }
    let rest = uri.path().strip_prefix(TICKET_PREFIX)?;
    let (ticket, route) = rest.split_once('/')?;
    if !verify(token, ticket, now) || !READABLE.iter().any(|prefix| route.starts_with(prefix)) {
        return None;
    }
    let path = format!("/v1/{route}");
    let rewritten = match uri.query() {
        Some(query) => format!("{path}?{query}"),
        None => path,
    };
    rewritten.parse().ok()
}

/// Seconds since the Unix epoch.
pub(crate) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// A ticket that works until `now` plus [`TICKET_LIFETIME`].
pub(crate) fn issue(token: &str, now: u64) -> String {
    let expiry = now.saturating_add(TICKET_LIFETIME.as_secs());
    format!(
        "{expiry:0width$x}{}",
        crate::ids::encode_hex(&mac(token, expiry)),
        width = EXPIRY_DIGITS
    )
}

/// Whether `ticket` came from [`issue`] with this token and has not expired.
pub(crate) fn verify(token: &str, ticket: &str, now: u64) -> bool {
    if ticket.len() != EXPIRY_DIGITS + MAC_BYTES * 2
        || !ticket
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return false;
    }
    let (expiry, presented) = ticket.split_at(EXPIRY_DIGITS);
    let Ok(expiry) = u64::from_str_radix(expiry, 16) else {
        return false;
    };
    let expected = crate::ids::encode_hex(&mac(token, expiry));
    // Compared in constant time first, so timing says nothing about the MAC.
    crate::auth::token_matches(&expected, presented) && expiry > now
}

fn mac(token: &str, expiry: u64) -> [u8; MAC_BYTES] {
    let mut message = TICKET_CONTEXT.to_vec();
    message.extend_from_slice(&expiry.to_be_bytes());
    let full = hmac_sha256(token.as_bytes(), &message);
    let mut out = [0u8; MAC_BYTES];
    out.copy_from_slice(&full[..MAC_BYTES]);
    out
}

/// HMAC-SHA256 (RFC 2104).
fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block.map(|b| b ^ byte);
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(message)
        .finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "3f1c0000000000000000000000000000000000000000000000000000000000aa";

    #[test]
    fn hmac_matches_rfc_4231() {
        // Test case 2.
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            crate::ids::encode_hex(&mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // Test case 6: a key longer than the block is hashed first.
        let mac = hmac_sha256(
            &[0xaa; 131],
            b"Test Using Larger Than Block-Size Key - Hash Key First",
        );
        assert_eq!(
            crate::ids::encode_hex(&mac),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn tickets_work_until_they_expire_and_only_with_their_token() {
        let ticket = issue(TOKEN, 1_000);
        assert_eq!(ticket.len(), 48);
        assert!(verify(TOKEN, &ticket, 1_000));
        assert!(verify(
            TOKEN,
            &ticket,
            1_000 + TICKET_LIFETIME.as_secs() - 1
        ));
        assert!(!verify(TOKEN, &ticket, 1_000 + TICKET_LIFETIME.as_secs()));
        let other = TOKEN.replace("aa", "ab");
        assert!(!verify(&other, &ticket, 1_000), "a new token ends tickets");
        // A later expiry with the old MAC is refused.
        let forged = format!("{:016x}{}", u64::MAX, &ticket[16..]);
        assert!(!verify(TOKEN, &forged, 1_000));
        for bad in ["", "zz", &ticket[..47], &ticket.to_uppercase()] {
            assert!(!verify(TOKEN, bad, 1_000), "{bad}");
        }
    }

    #[test]
    fn a_ticket_only_reads_media_posters_hls_and_subtitles() {
        let ticket = issue(TOKEN, 1_000);
        let uri = |path: &str| -> Uri { format!("/v1/w/{ticket}/{path}").parse().unwrap() };
        assert_eq!(
            admit(TOKEN, &Method::GET, &uri("media/abc"), 1_000).unwrap(),
            "/v1/media/abc"
        );
        assert_eq!(
            admit(TOKEN, &Method::HEAD, &uri("poster/abc"), 1_000).unwrap(),
            "/v1/poster/abc"
        );
        assert_eq!(
            admit(
                TOKEN,
                &Method::GET,
                &uri("hls/abc/1080p/3.m4s?audio=1"),
                1_000
            )
            .unwrap(),
            "/v1/hls/abc/1080p/3.m4s?audio=1",
            "the query is kept"
        );
        assert_eq!(
            admit(TOKEN, &Method::GET, &uri("subtitles/abc/0"), 1_000).unwrap(),
            "/v1/subtitles/abc/0"
        );
        for path in [
            "library",
            "progress/abc",
            "transfers",
            "watch",
            "hash/abc",
            "local/pair-code",
        ] {
            assert!(
                admit(TOKEN, &Method::GET, &uri(path), 1_000).is_none(),
                "{path}"
            );
        }
        assert!(admit(TOKEN, &Method::PUT, &uri("media/abc"), 1_000).is_none());
        assert!(admit(TOKEN, &Method::POST, &uri("media/abc"), 1_000).is_none());
        let expired = 1_000 + TICKET_LIFETIME.as_secs();
        assert!(admit(TOKEN, &Method::GET, &uri("media/abc"), expired).is_none());
        let forged: Uri = "/v1/w/00000000000000000000000000000000000000000000000/media/abc"
            .parse()
            .unwrap();
        assert!(admit(TOKEN, &Method::GET, &forged, 1_000).is_none());
    }

    #[test]
    fn origins_are_checked() {
        let access = WebAccess::with_origins(["http://localhost:4321/".to_owned()]).unwrap();
        assert_eq!(
            access.origins,
            ["https://flick.mohtasham.dev", "http://localhost:4321"]
        );
        for bad in [
            "flick.mohtasham.dev",
            "https://",
            "https://a.b/watch",
            "ftp://a.b",
            "*",
        ] {
            assert!(WebAccess::with_origins([bad.to_owned()]).is_err(), "{bad}");
        }
        let gate = Gate::new(TOKEN.into(), Some(&access));
        let with = |origin: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::ORIGIN, HeaderValue::from_str(origin).unwrap());
            gate.allowed_origin(&headers)
        };
        assert!(with("https://flick.mohtasham.dev").is_some());
        assert!(with("https://evil.example").is_none());
        assert!(with("https://flick.mohtasham.dev.evil.example").is_none());
        assert!(
            Gate::new(TOKEN.into(), None)
                .allowed_origin(&HeaderMap::new())
                .is_none()
        );
    }
}
