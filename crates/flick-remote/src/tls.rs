//! HTTPS beside plain HTTP on the server's one port, for browsers.
//!
//! A page served over HTTPS, such as `https://flick.mohtasham.dev/watch`, may
//! only call HTTPS servers. Flick's own clients keep speaking plain HTTP on
//! the same port; WireGuard already encrypts the tailnet. Each connection's
//! first byte decides: a TLS handshake starts with `0x16`, which no HTTP
//! request does.
//!
//! The certificate is the machine's Tailscale one, for
//! `<machine>.<tailnet>.ts.net`, from `tailscale cert`. It needs HTTPS
//! certificates turned on for the tailnet, and, like any certificate from
//! Let's Encrypt, it puts that name in the public Certificate Transparency
//! logs. That is why browsers are off until the owner turns them on.

use anyhow::{Context, Result, bail};
use rustls::{
    ServerConfig,
    crypto::ring as provider,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    server::{ClientHello, ResolvesServerCert},
    sign::CertifiedKey,
};
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    sync::mpsc,
};
use tokio_rustls::{TlsAcceptor, server::TlsStream};

/// Where the certificate comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Certificate {
    /// `tailscale cert` for this machine's Tailscale name, renewed daily.
    Tailscale,
    /// PEM files, for tests. `name` is the host the certificate is for.
    Files {
        cert: PathBuf,
        key: PathBuf,
        name: String,
    },
}

/// Kept in the state folder; `tailscale cert` rewrites them.
const TLS_DIR: &str = "tls";
/// How often the Tailscale certificate is fetched again. `tailscale cert`
/// answers from its cache until the certificate nears expiry.
const RENEW_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// How long `tailscale` may take, including a new certificate from Let's
/// Encrypt.
const TAILSCALE_WAIT: Duration = Duration::from_secs(90);
/// How long a new connection has to send its first byte and finish the
/// TLS handshake.
const HANDSHAKE_WAIT: Duration = Duration::from_secs(10);
/// Connections waiting for their first byte or handshake at once; more are
/// closed.
const MAX_PENDING: usize = 128;

/// A certificate ready to serve, and the name it is for.
pub(crate) struct Https {
    pub(crate) name: String,
    pub(crate) acceptor: TlsAcceptor,
    /// Renews the Tailscale certificate; aborted when dropped.
    _renew: Option<AbortOnDrop>,
}

/// Loads or fetches the certificate. A Tailscale one is fetched again every
/// day while the server runs.
pub(crate) async fn prepare(source: &Certificate, state_dir: &Path) -> Result<Https> {
    let (name, key, renew) = match source {
        Certificate::Files { cert, key, name } => (name.clone(), load(cert, key)?, None),
        Certificate::Tailscale => {
            let name = tailscale_name().await?;
            let dir = state_dir.join(TLS_DIR);
            let key = fetch(&name, &dir).await?;
            (name, key, Some(dir))
        }
    };
    let resolver = Arc::new(Resolver(RwLock::new(key)));
    let renew = renew.map(|dir| {
        let resolver = resolver.clone();
        let name = name.clone();
        AbortOnDrop(tokio::spawn(async move {
            loop {
                tokio::time::sleep(RENEW_EVERY).await;
                match fetch(&name, &dir).await {
                    Ok(key) => {
                        *resolver.0.write().unwrap_or_else(|p| p.into_inner()) = key;
                        tracing::debug!("Renewed the HTTPS certificate");
                    }
                    Err(problem) => {
                        tracing::warn!("Could not renew the HTTPS certificate: {problem:#}");
                    }
                }
            }
        }))
    });
    let mut config = ServerConfig::builder_with_provider(Arc::new(provider::default_provider()))
        .with_safe_default_protocol_versions()
        .context("TLS setup")?
        .with_no_client_auth()
        .with_cert_resolver(resolver);
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Https {
        name,
        acceptor: TlsAcceptor::from(Arc::new(config)),
        _renew: renew,
    })
}

#[derive(Debug)]
struct Resolver(RwLock<Arc<CertifiedKey>>);

impl ResolvesServerCert for Resolver {
    fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.0.read().unwrap_or_else(|p| p.into_inner()).clone())
    }
}

fn load(cert: &Path, key: &Path) -> Result<Arc<CertifiedKey>> {
    let chain = CertificateDer::pem_file_iter(cert)
        .with_context(|| format!("Read {}", cert.display()))?
        .collect::<Result<Vec<_>, _>>()
        .with_context(|| format!("Read the certificates in {}", cert.display()))?;
    if chain.is_empty() {
        bail!("{} has no certificate", cert.display());
    }
    let key = PrivateKeyDer::from_pem_file(key)
        .with_context(|| format!("Read the private key in {}", key.display()))?;
    let signing = provider::sign::any_supported_type(&key).context("Unsupported private key")?;
    Ok(Arc::new(CertifiedKey::new(chain, signing)))
}

/// This machine's Tailscale name, such as `mac-mini.tail1234.ts.net`, if the
/// tailnet can issue certificates for it.
async fn tailscale_name() -> Result<String> {
    let output = crate::bind::run_tailscale(&["status", "--json"], TAILSCALE_WAIT).await?;
    parse_status(&output)
}

fn parse_status(json: &str) -> Result<String> {
    let status: serde_json::Value =
        serde_json::from_str(json).context("tailscale status returned invalid JSON")?;
    let name = status
        .pointer("/Self/DNSName")
        .and_then(serde_json::Value::as_str)
        .map(|name| name.trim_end_matches('.').to_ascii_lowercase())
        .filter(|name| !name.is_empty())
        .context(
            "Tailscale did not give this machine a name. Turn on MagicDNS for your tailnet.",
        )?;
    let issuable = status
        .get("CertDomains")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|domains| {
            domains
                .iter()
                .filter_map(serde_json::Value::as_str)
                .any(|domain| domain.trim_end_matches('.').eq_ignore_ascii_case(&name))
        });
    if !issuable {
        bail!(
            "Your tailnet does not issue HTTPS certificates. Turn on HTTPS Certificates in the DNS page of the Tailscale admin console."
        );
    }
    Ok(name)
}

/// `tailscale cert` into `dir`, then loads the result.
async fn fetch(name: &str, dir: &Path) -> Result<Arc<CertifiedKey>> {
    std::fs::create_dir_all(dir).with_context(|| format!("Create {}", dir.display()))?;
    let cert = dir.join("cert.pem");
    let key = dir.join("key.pem");
    let (cert_arg, key_arg) = (cert.to_string_lossy(), key.to_string_lossy());
    crate::bind::run_tailscale(
        &[
            "cert",
            "--cert-file",
            &cert_arg,
            "--key-file",
            &key_arg,
            name,
        ],
        TAILSCALE_WAIT,
    )
    .await
    .context("Tailscale could not issue an HTTPS certificate")?;
    load(&cert, &key)
}

/// A connection after its first byte: plain HTTP or HTTPS.
pub(crate) enum Conn {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

/// Accepts connections on `listener`, sorts each by its first byte, and
/// sends it on once it is ready, so a slow handshake never holds up the
/// next connection. Stops when the receiver is dropped.
pub(crate) fn sniff(
    mut listener: TcpListener,
    acceptor: TlsAcceptor,
) -> (mpsc::Receiver<(Conn, SocketAddr)>, AbortOnDrop) {
    let (send, receive) = mpsc::channel(MAX_PENDING);
    let task = tokio::spawn(async move {
        let pending = Arc::new(tokio::sync::Semaphore::new(MAX_PENDING));
        loop {
            // axum's accept retries errors such as running out of files.
            let (stream, addr) = axum::serve::Listener::accept(&mut listener).await;
            let Ok(permit) = pending.clone().try_acquire_owned() else {
                tracing::debug!(%addr, "Too many connections waiting for a handshake; closing one");
                continue;
            };
            let (acceptor, send) = (acceptor.clone(), send.clone());
            tokio::spawn(async move {
                let _permit = permit;
                let ready = tokio::time::timeout(HANDSHAKE_WAIT, async {
                    let mut first = [0u8; 1];
                    match stream.peek(&mut first).await {
                        Ok(1) if first[0] == 0x16 => match acceptor.accept(stream).await {
                            Ok(tls) => Some(Conn::Tls(Box::new(tls))),
                            Err(problem) => {
                                tracing::debug!(%addr, "TLS handshake failed: {problem}");
                                None
                            }
                        },
                        Ok(_) => Some(Conn::Plain(stream)),
                        Err(_) => None,
                    }
                })
                .await;
                if let Ok(Some(conn)) = ready {
                    let _ = send.send((conn, addr)).await;
                }
            });
        }
    });
    (receive, AbortOnDrop(task))
}

/// Aborts its task when dropped.
pub(crate) struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl AsyncRead for Conn {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        match self.get_mut() {
            Conn::Plain(stream) => std::pin::Pin::new(stream).poll_read(cx, buf),
            Conn::Tls(stream) => std::pin::Pin::new(stream.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Conn {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Conn::Plain(stream) => std::pin::Pin::new(stream).poll_write(cx, buf),
            Conn::Tls(stream) => std::pin::Pin::new(stream.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_write_vectored(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        bufs: &[std::io::IoSlice<'_>],
    ) -> std::task::Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Conn::Plain(stream) => std::pin::Pin::new(stream).poll_write_vectored(cx, bufs),
            Conn::Tls(stream) => std::pin::Pin::new(stream.as_mut()).poll_write_vectored(cx, bufs),
        }
    }

    fn is_write_vectored(&self) -> bool {
        match self {
            Conn::Plain(stream) => stream.is_write_vectored(),
            Conn::Tls(stream) => stream.is_write_vectored(),
        }
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        match self.get_mut() {
            Conn::Plain(stream) => std::pin::Pin::new(stream).poll_flush(cx),
            Conn::Tls(stream) => std::pin::Pin::new(stream.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        match self.get_mut() {
            Conn::Plain(stream) => std::pin::Pin::new(stream).poll_shutdown(cx),
            Conn::Tls(stream) => std::pin::Pin::new(stream.as_mut()).poll_shutdown(cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_comes_from_status_when_the_tailnet_issues_certificates() {
        let status = r#"{"Self":{"DNSName":"Mac-Mini.tail1234.ts.net."},
            "CertDomains":["mac-mini.tail1234.ts.net"]}"#;
        assert_eq!(parse_status(status).unwrap(), "mac-mini.tail1234.ts.net");
        let off = r#"{"Self":{"DNSName":"mac-mini.tail1234.ts.net."},"CertDomains":null}"#;
        assert!(
            parse_status(off)
                .unwrap_err()
                .to_string()
                .contains("HTTPS Certificates")
        );
        let nameless = r#"{"Self":{"DNSName":""},"CertDomains":["x.ts.net"]}"#;
        assert!(
            parse_status(nameless)
                .unwrap_err()
                .to_string()
                .contains("MagicDNS")
        );
        assert!(parse_status("nope").is_err());
    }
}
