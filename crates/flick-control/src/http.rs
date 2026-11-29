use std::{sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{
        DefaultBodyLimit, Path, Query, Request, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use crate::{Command, ControlOptions, Snapshots, Status, vlc};

const PAGE: &str = include_str!("remote.html");
const BODY_LIMIT: usize = 4096;
const MAX_WAIT: u64 = 25;
const PAGE_POLICY: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src blob:; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";

#[derive(Clone)]
pub(crate) struct ServerState {
    name: Arc<str>,
    password_digest: [u8; 32],
    snapshots: watch::Sender<Snapshots>,
    commands: mpsc::Sender<Command>,
    stopped: CancellationToken,
}

pub(crate) fn router(
    options: ControlOptions,
    commands: mpsc::Sender<Command>,
    snapshots: watch::Sender<Snapshots>,
    stopped: CancellationToken,
) -> Router {
    let state = ServerState {
        name: options.name.into(),
        password_digest: Sha256::digest(options.password).into(),
        snapshots,
        commands,
        stopped,
    };
    Router::new()
        .route("/", get(page))
        .route("/api/status", get(status))
        .route("/api/queue", get(queue))
        .route("/api/library", get(library))
        .route("/api/poster/{id}", get(poster))
        .route("/api/command", post(command))
        .route("/requests/status.json", get(vlc::status))
        .route("/requests/playlist.json", get(vlc::playlist))
        .fallback(|| async { ApiError(StatusCode::NOT_FOUND, "Route not found") })
        .method_not_allowed_fallback(|| async {
            ApiError(StatusCode::METHOD_NOT_ALLOWED, "Method not allowed")
        })
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(middleware::from_fn_with_state(state.clone(), authenticate))
        .route("/health", get(|| async { "ok" }))
        .layer(middleware::from_fn(response_headers))
        .with_state(state)
}

async fn authenticate(State(state): State<ServerState>, request: Request, next: Next) -> Response {
    if authorized(request.headers(), &state.password_digest) {
        return tokio::select! {
            _ = state.stopped.cancelled() => {
                ApiError::unavailable("Control server is stopping").into_response()
            }
            response = next.run(request) => response,
        };
    }
    if request.method() == Method::GET
        && request.uri().path() == "/"
        && request.headers().get(header::ACCEPT).is_some_and(|value| {
            value
                .to_str()
                .is_ok_and(|accept| accept.contains("text/html"))
        })
    {
        // Let a browser show the password form with an HTTP 401.
        return html(StatusCode::UNAUTHORIZED);
    }
    (
        [(header::WWW_AUTHENTICATE, "Basic realm=\"Flick\"")],
        ApiError(StatusCode::UNAUTHORIZED, "Invalid or missing password"),
    )
        .into_response()
}

fn authorized(headers: &HeaderMap, expected: &[u8; 32]) -> bool {
    let Some(header) = headers.get(header::AUTHORIZATION) else {
        return false;
    };
    let mut parts = header.as_bytes().splitn(2, |&byte| byte == b' ');
    let (Some(scheme), Some(credential)) = (parts.next(), parts.next()) else {
        return false;
    };
    let matches = |password: &[u8]| {
        let digest: [u8; 32] = Sha256::digest(password).into();
        bool::from(expected.ct_eq(&digest))
    };
    if scheme.eq_ignore_ascii_case(b"Bearer") {
        return matches(credential);
    }
    if scheme.eq_ignore_ascii_case(b"Basic")
        && let Ok(decoded) = STANDARD.decode(credential)
        && let Some(separator) = decoded.iter().position(|&byte| byte == b':')
    {
        return matches(&decoded[separator + 1..]);
    }
    false
}

async fn response_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

async fn page() -> Response {
    html(StatusCode::OK)
}

fn html(status: StatusCode) -> Response {
    (
        status,
        [(header::CONTENT_SECURITY_POLICY, PAGE_POLICY)],
        Html(PAGE),
    )
        .into_response()
}

async fn command(
    State(state): State<ServerState>,
    headers: HeaderMap,
    body: Result<Json<Command>, JsonRejection>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let Json(command) =
        body.map_err(|rejection| ApiError(rejection.status(), "Invalid command JSON"))?;
    state.dispatch(&headers, command)?;
    Ok((StatusCode::ACCEPTED, Json(json!({"accepted": true}))))
}

#[derive(Deserialize)]
struct StatusQuery {
    since: Option<u64>,
    wait: Option<u64>,
}

#[derive(Serialize)]
struct StatusResponse<'a> {
    name: &'a str,
    #[serde(flatten)]
    status: &'a Status,
    queue_revision: u64,
    library_revision: u64,
    poster_revision: u64,
}

async fn status(
    State(state): State<ServerState>,
    query: Result<Query<StatusQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Query(query) = query.map_err(|_| ApiError::bad_request("Invalid status query"))?;
    let mut updates = state.snapshots.subscribe();
    let revision = updates.borrow_and_update().status.revision;
    let wait = query.wait.unwrap_or(0).min(MAX_WAIT);
    if wait > 0 && query.since == Some(revision) {
        let _ = tokio::time::timeout(Duration::from_secs(wait), updates.changed()).await;
    }
    let (status, queue_revision, library_revision, poster_revision) = {
        let snapshots = updates.borrow();
        (
            snapshots.status.clone(),
            snapshots.queue_revision,
            snapshots.library_revision,
            snapshots.poster_revision,
        )
    };
    Ok(Json(StatusResponse {
        name: &state.name,
        status: &status,
        queue_revision,
        library_revision,
        poster_revision,
    })
    .into_response())
}

async fn queue(State(state): State<ServerState>) -> Response {
    let queue = state.snapshots.borrow().queue.clone();
    Json(&*queue).into_response()
}

#[derive(Deserialize)]
struct LibraryQuery {
    q: Option<String>,
}

async fn library(
    State(state): State<ServerState>,
    query: Result<Query<LibraryQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Query(query) = query.map_err(|_| ApiError::bad_request("Invalid library query"))?;
    let library = state.snapshots.borrow().library.clone();
    let search = query.q.unwrap_or_default().trim().to_lowercase();
    if search.is_empty() {
        return Ok(Json(&*library).into_response());
    }
    let matches: Vec<_> = library
        .iter()
        .filter(|item| item.title.to_lowercase().contains(&search))
        .collect();
    Ok(Json(matches).into_response())
}

async fn poster(
    State(state): State<ServerState>,
    path: Result<Path<String>, PathRejection>,
) -> Result<Response, ApiError> {
    let Path(id) = path.map_err(|_| ApiError::bad_request("Invalid poster ID"))?;
    let png = state.snapshots.borrow().posters.get(&id).cloned();
    let png = png.ok_or(ApiError(StatusCode::NOT_FOUND, "Poster not found"))?;
    Ok(([(header::CONTENT_TYPE, "image/png")], png).into_response())
}

impl ServerState {
    pub(crate) fn playback(&self) -> Arc<Status> {
        self.snapshots.borrow().status.clone()
    }

    pub(crate) fn playlist(&self) -> (Arc<Status>, Arc<Vec<crate::QueueItem>>) {
        let snapshots = self.snapshots.borrow();
        (snapshots.status.clone(), snapshots.queue.clone())
    }

    pub(crate) fn dispatch(&self, headers: &HeaderMap, command: Command) -> Result<(), ApiError> {
        // VLC changes playback over GET. Block cross-origin browser requests
        // even when the browser has cached Basic credentials.
        if headers
            .get("sec-fetch-site")
            .is_some_and(|site| site == "cross-site" || site == "same-site")
        {
            return Err(ApiError(StatusCode::FORBIDDEN, "Cross-origin command"));
        }
        match &command {
            Command::Seek(seconds) if !seconds.is_finite() || *seconds < 0.0 => {
                return Err(ApiError::bad_request(
                    "Seek time must be finite and nonnegative",
                ));
            }
            Command::SeekRelative(seconds) if !seconds.is_finite() => {
                return Err(ApiError::bad_request("Seek offset must be finite"));
            }
            Command::SetVolume(volume) if *volume > 200 => {
                return Err(ApiError::bad_request("Volume must be between 0 and 200"));
            }
            Command::SetSpeed(speed) if !speed.is_finite() || *speed <= 0.0 => {
                return Err(ApiError::bad_request("Speed must be finite and positive"));
            }
            Command::PlayLibraryItem(id) | Command::Enqueue(id) if id.is_empty() => {
                return Err(ApiError::bad_request("Library ID must not be empty"));
            }
            _ => {}
        }
        if self.stopped.is_cancelled() {
            return Err(ApiError::unavailable("Control server is stopping"));
        }
        self.commands
            .try_send(command)
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => {
                    ApiError::unavailable("Command queue is full")
                }
                mpsc::error::TrySendError::Closed(_) => {
                    ApiError::unavailable("Player is unavailable")
                }
            })
    }
}

pub(crate) struct ApiError(StatusCode, &'static str);

impl ApiError {
    pub(crate) fn bad_request(message: &'static str) -> Self {
        Self(StatusCode::BAD_REQUEST, message)
    }

    fn unavailable(message: &'static str) -> Self {
        Self(StatusCode::SERVICE_UNAVAILABLE, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}
