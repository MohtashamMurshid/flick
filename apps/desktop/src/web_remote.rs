//! Controlling Flick from a phone's browser, or from a VLC remote app, on
//! the same network, as VLC's web interface does. `flick-control` serves
//! the page and the API; this runs it on its own small Tokio runtime, gives
//! it snapshots of the player when they change, and hands the player the
//! commands it receives. Off by default; Settings › Remote Control.

use anyhow::{Context, Result};
use flick_control::{
    Command, ControlHandle, ControlOptions, ControlServer, LibraryItem, QueueItem, Status,
};
use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, SocketAddr};

/// VLC's web interface port, so VLC remote apps find Flick where they look.
pub const DEFAULT_PORT: u16 = 8080;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct WebRemoteSettings {
    pub enabled: bool,
    pub port: u16,
    /// Sent with every request; made when the remote is first turned on.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub password: String,
}

impl Default for WebRemoteSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_PORT,
            password: String::new(),
        }
    }
}

/// A running remote control server.
pub struct WebRemote {
    handle: ControlHandle,
    runtime: Option<tokio::runtime::Runtime>,
    status: Option<Status>,
    queue: Option<Vec<QueueItem>>,
    library: Option<Vec<LibraryItem>>,
}

impl WebRemote {
    /// Listens on every IPv4 address at the settings' port.
    pub fn start(settings: &WebRemoteSettings, name: &str) -> Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("flick-web-remote")
            .enable_all()
            .build()
            .context("Start the remote control's runtime")?;
        let handle = runtime
            .block_on(ControlServer::start(ControlOptions {
                bind: SocketAddr::from((Ipv4Addr::UNSPECIFIED, settings.port)),
                password: settings.password.clone(),
                name: name.to_owned(),
            }))
            .with_context(|| {
                format!(
                    "Port {} is in use by another program; choose another",
                    settings.port
                )
            })?;
        tracing::info!(address = %handle.local_addr(), "Remote control listening");
        Ok(Self {
            handle,
            runtime: Some(runtime),
            status: None,
            queue: None,
            library: None,
        })
    }

    pub fn port(&self) -> u16 {
        self.handle.local_addr().port()
    }

    /// The oldest command a remote sent, if any.
    pub fn next_command(&mut self) -> Option<Command> {
        self.handle.try_recv()
    }

    /// Publishes the player's state when it differs from what remotes
    /// have; every publication wakes the remotes that are waiting.
    pub fn publish(
        &mut self,
        status: Status,
        queue: Vec<QueueItem>,
        library: impl FnOnce() -> Vec<LibraryItem>,
        library_changed: bool,
    ) {
        if self.queue.as_ref() != Some(&queue) {
            self.handle.set_queue(queue.clone());
            self.queue = Some(queue);
        }
        if library_changed || self.library.is_none() {
            let library = library();
            if self.library.as_ref() != Some(&library) {
                self.handle.set_library(library.clone());
                self.library = Some(library);
            }
        }
        let unchanged = self.status.as_ref().is_some_and(|old| {
            Status {
                revision: old.revision,
                ..status.clone()
            } == *old
        });
        if !unchanged {
            self.handle.set_status(status.clone());
            self.status = Some(status);
        }
    }

    #[expect(
        dead_code,
        reason = "The desktop does not publish web remote posters yet"
    )]
    pub fn set_poster(&self, id: &str, png: Vec<u8>) {
        self.handle.set_poster(id, png);
    }
}

impl Drop for WebRemote {
    fn drop(&mut self) {
        // Dropping the handle stops the server; the runtime's worker goes
        // without the interface waiting for open connections to drain.
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

/// A password that is easy to type on a phone: 12 letters and digits,
/// without ones that look alike.
pub fn new_password() -> String {
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut bytes = [0u8; 12];
    if getrandom::fill(&mut bytes).is_err() {
        // Without randomness there is no safe password; an unusable one
        // keeps the remote closed.
        return String::new();
    }
    bytes
        .iter()
        .map(|byte| ALPHABET[usize::from(*byte) % ALPHABET.len()] as char)
        .collect()
}

/// This computer's IPv4 addresses other than loopback, where remotes on the
/// network reach it: Wi-Fi, Ethernet, and Tailscale among them.
pub fn addresses() -> Vec<Ipv4Addr> {
    let mut found = Vec::new();
    #[cfg(unix)]
    // SAFETY: getifaddrs returns a list freed with freeifaddrs; each entry's
    // address is read only when it is an AF_INET sockaddr_in.
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) == 0 {
            let mut entry = list;
            while !entry.is_null() {
                let address = (*entry).ifa_addr;
                if !address.is_null() && i32::from((*address).sa_family) == libc::AF_INET {
                    let ipv4 = &*(address.cast::<libc::sockaddr_in>());
                    let ip = Ipv4Addr::from(u32::from_be(ipv4.sin_addr.s_addr));
                    if !ip.is_loopback() && !ip.is_link_local() && !found.contains(&ip) {
                        found.push(ip);
                    }
                }
                entry = (*entry).ifa_next;
            }
            libc::freeifaddrs(list);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_are_long_and_typeable() {
        let password = new_password();
        assert_eq!(password.len(), 12);
        assert!(password.chars().all(|c| c.is_ascii_alphanumeric()));
        assert!(!password.contains(['0', 'o', '1', 'l', 'i']));
        assert_ne!(password, new_password());
    }

    #[test]
    fn the_remote_starts_on_loopback_and_takes_commands() -> Result<()> {
        let settings = WebRemoteSettings {
            enabled: true,
            port: 0,
            password: new_password(),
        };
        let mut remote = WebRemote::start(&settings, "Test")?;
        let port = remote.port();
        assert_ne!(port, 0);
        remote.publish(
            Status {
                title: "Sintel".into(),
                ..Default::default()
            },
            Vec::new(),
            Vec::new,
            false,
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let status = runtime.block_on(async {
            let client = reqwest::Client::new();
            client
                .post(format!("http://127.0.0.1:{port}/api/command"))
                .bearer_auth(&settings.password)
                .json(&serde_json::json!({"command": "seek_relative", "value": 10}))
                .send()
                .await?
                .error_for_status()?;
            client
                .get(format!("http://127.0.0.1:{port}/api/status"))
                .bearer_auth(&settings.password)
                .send()
                .await?
                .error_for_status()?
                .json::<serde_json::Value>()
                .await
        })?;
        assert_eq!(status["title"], "Sintel");
        assert_eq!(remote.next_command(), Some(Command::SeekRelative(10.)));
        assert!(!addresses().iter().any(Ipv4Addr::is_loopback));
        Ok(())
    }
}
