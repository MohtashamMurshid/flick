//! An authenticated HTTP remote for a Flick playback session.
//!
//! Start a [ControlServer] on a Tokio runtime. The player publishes snapshots
//! and drains commands through the [ControlHandle]. HTTP handlers use the
//! published state and return as soon as a command is queued.
//!
//! The server provides a browser remote, a JSON API, and a subset of VLC's HTTP
//! interface. Audio and video stay in the player. Use the HTTP listener on a
//! trusted network because both authentication schemes send the password in
//! the request.

mod http;
mod model;
mod vlc;

use std::{collections::HashMap, future::IntoFuture, net::SocketAddr, sync::Arc, time::Duration};

use anyhow::{Context, Result, ensure};
use axum::body::Bytes;
use tokio::{
    net::TcpListener,
    sync::{mpsc, watch},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

pub use model::{
    Chapter, ChapterDirection, Command, LibraryItem, PlaybackState, QueueItem, Status, Track,
};

const COMMAND_CAPACITY: usize = 64;
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

/// Settings for one HTTP listener.
pub struct ControlOptions {
    /// Socket to bind. Use port zero to let the operating system choose a port.
    pub bind: SocketAddr,
    /// Non-empty password for Basic and Bearer authentication.
    pub password: String,
    /// Name shown in the browser remote.
    pub name: String,
}

/// Starts the HTTP remote on the caller's Tokio runtime.
pub struct ControlServer;

impl ControlServer {
    /// Binds the socket and spawns the HTTP server on the current Tokio runtime
    /// with I/O and time enabled. An empty password or failed bind returns an
    /// error before the server starts.
    pub async fn start(options: ControlOptions) -> Result<ControlHandle> {
        ensure!(
            !options.password.is_empty(),
            "control password must not be empty"
        );
        let runtime =
            tokio::runtime::Handle::try_current().context("control server requires Tokio")?;
        let listener = TcpListener::bind(options.bind)
            .await
            .with_context(|| format!("bind control server to {}", options.bind))?;
        let addr = listener
            .local_addr()
            .context("read control server address")?;
        let (commands, receiver) = mpsc::channel(COMMAND_CAPACITY);
        let (snapshots, _) = watch::channel(Snapshots::default());
        let stopped = CancellationToken::new();
        let router = http::router(options, commands, snapshots.clone(), stopped.clone());
        let shutdown = stopped.clone();
        let task = runtime.spawn(async move {
            let server = axum::serve(listener, router)
                .with_graceful_shutdown(shutdown.clone().cancelled_owned())
                .into_future();
            tokio::pin!(server);
            tokio::select! {
                result = &mut server => result.context("serve playback control"),
                _ = shutdown.cancelled() => {
                    tokio::time::timeout(SHUTDOWN_GRACE, server)
                        .await
                        .context("timed out draining control connections")?
                        .context("stop control server")
                }
            }
        });

        Ok(ControlHandle {
            addr,
            receiver,
            snapshots,
            stopped,
            task: Some(task),
        })
    }
}

/// Publishes player snapshots and receives commands without waiting for HTTP.
///
/// The setters take a short snapshot lock. HTTP handlers release the lock
/// before serializing or sending responses. Dropping the handle signals
/// shutdown. Await [Self::shutdown] to confirm the listener has closed.
pub struct ControlHandle {
    addr: SocketAddr,
    receiver: mpsc::Receiver<Command>,
    snapshots: watch::Sender<Snapshots>,
    stopped: CancellationToken,
    task: Option<JoinHandle<Result<()>>>,
}

impl ControlHandle {
    /// Returns the bound socket address, including the assigned port.
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Stops serving requests and waits for the server to exit. A connection
    /// still draining after two seconds results in an error.
    pub async fn shutdown(mut self) -> Result<()> {
        self.stopped.cancel();
        if let Some(task) = self.task.take() {
            task.await.context("join control server")??;
        }
        Ok(())
    }

    /// Returns the oldest pending command, or `None` if the queue is empty.
    ///
    /// The queue holds 64 commands. Further requests receive HTTP 503 until
    /// the player drains some commands.
    pub fn try_recv(&mut self) -> Option<Command> {
        self.receiver.try_recv().ok()
    }

    /// Publishes playback state. The server assigns the revision.
    pub fn set_status(&self, status: Status) {
        let mut status = Arc::new(status);
        self.snapshots.send_modify(|snapshots| {
            Arc::make_mut(&mut status).revision = snapshots.next_revision();
            std::mem::swap(&mut snapshots.status, &mut status);
        });
    }

    /// Replaces the queue. Its zero-based order defines the control indexes.
    pub fn set_queue(&self, queue: Vec<QueueItem>) {
        let mut queue = Arc::new(queue);
        self.snapshots.send_modify(|snapshots| {
            std::mem::swap(&mut snapshots.queue, &mut queue);
            snapshots.queue_revision = snapshots.advance_revision();
        });
    }

    /// Replaces the library exposed to the browser and JSON API.
    pub fn set_library(&self, library: Vec<LibraryItem>) {
        let mut library = Arc::new(library);
        self.snapshots.send_modify(|snapshots| {
            std::mem::swap(&mut snapshots.library, &mut library);
            snapshots.library_revision = snapshots.advance_revision();
        });
    }

    /// Stores or replaces the PNG for an opaque ID, such as [Status::poster_id].
    ///
    /// An empty byte vector removes that poster.
    pub fn set_poster(&self, id: impl Into<String>, png_bytes: Vec<u8>) {
        let id = id.into();
        let png = Bytes::from(png_bytes);
        let mut retired = None;
        self.snapshots.send_modify(|snapshots| {
            retired = if png.is_empty() {
                snapshots.posters.remove(&id)
            } else {
                snapshots.posters.insert(id, png)
            };
            snapshots.poster_revision = snapshots.advance_revision();
        });
        drop(retired);
    }
}

impl Drop for ControlHandle {
    fn drop(&mut self) {
        self.stopped.cancel();
    }
}

#[derive(Default)]
struct Snapshots {
    status: Arc<Status>,
    queue: Arc<Vec<QueueItem>>,
    library: Arc<Vec<LibraryItem>>,
    posters: HashMap<String, Bytes>,
    queue_revision: u64,
    library_revision: u64,
    poster_revision: u64,
}

impl Snapshots {
    fn next_revision(&self) -> u64 {
        self.status.revision.saturating_add(1)
    }

    fn advance_revision(&mut self) -> u64 {
        let revision = self.next_revision();
        Arc::make_mut(&mut self.status).revision = revision;
        revision
    }
}
