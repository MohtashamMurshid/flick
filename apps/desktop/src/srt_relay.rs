//! SRT streams, as VLC opens them. This libmpv's FFmpeg has no `srt://`,
//! so Flick takes the SRT connection itself with `srt-tokio`, as a caller
//! (the default) or a listener (`?mode=listener`), with a stream ID,
//! passphrase, and latency from the URL as libsrt reads them, and passes
//! each MPEG-TS payload on to libmpv over a local UDP port.

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use srt_tokio::SrtSocket;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::Duration;

/// What an `srt://` URL asks for.
#[derive(Debug, PartialEq)]
pub struct Request {
    /// The peer to call, or the local address to listen on.
    pub address: SocketAddr,
    pub listen: bool,
    pub stream_id: Option<String>,
    pub passphrase: Option<String>,
    pub latency: Option<Duration>,
}

/// Reads `srt://host:port?mode=…&streamid=…&passphrase=…&latency=…`.
/// libsrt's latency is in milliseconds.
pub fn parse(url: &str) -> Result<Request> {
    // libsrt reads `srt://:port` as listening on every address.
    let url = match url.strip_prefix("srt://:") {
        Some(rest) => format!("srt://0.0.0.0:{rest}"),
        None => url.to_owned(),
    };
    let parsed = reqwest::Url::parse(&url).context("This SRT address isn't valid")?;
    if parsed.scheme() != "srt" {
        bail!("Not an SRT address");
    }
    let port = parsed.port().context("An SRT address needs a port")?;
    let mut listen = false;
    let mut stream_id = None;
    let mut passphrase = None;
    let mut latency = None;
    for (key, value) in parsed.query_pairs() {
        match key.as_ref() {
            "mode" => listen = value == "listener" || value == "server",
            "streamid" => stream_id = Some(value.into_owned()),
            "passphrase" => passphrase = Some(value.into_owned()),
            "latency" => {
                latency = value.parse::<u64>().ok().map(Duration::from_millis);
            }
            _ => {}
        }
    }
    let host = parsed.host_str().unwrap_or_default();
    let address = if host.is_empty() || host == "0.0.0.0" {
        listen = true;
        SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))
    } else {
        std::net::ToSocketAddrs::to_socket_addrs(&(host, port))
            .context("Could not find the SRT host")?
            .next()
            .context("The SRT host has no address")?
    };
    Ok(Request {
        address,
        listen,
        stream_id,
        passphrase,
        latency,
    })
}

/// An SRT stream passed on to libmpv until dropped.
pub struct SrtRelay {
    runtime: Option<tokio::runtime::Runtime>,
    /// What libmpv opens.
    pub local: String,
}

impl SrtRelay {
    pub fn start(url: &str) -> Result<Self> {
        let request = parse(url)?;
        // A free local port for libmpv to listen on.
        let port = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?
            .local_addr()?
            .port();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("flick-srt")
            .enable_all()
            .build()
            .context("Start the SRT runtime")?;
        runtime.spawn(async move {
            if let Err(error) = relay(request, port).await {
                tracing::warn!(error = %format!("{error:#}"), "SRT stream ended");
            }
        });
        Ok(Self {
            runtime: Some(runtime),
            // Bursts can outrun libmpv for a moment; let them queue.
            local: format!(
                "udp://127.0.0.1:{port}?buffer_size=8388608&fifo_size=262144&overrun_nonfatal=1"
            ),
        })
    }
}

impl Drop for SrtRelay {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

async fn relay(request: Request, port: u16) -> Result<()> {
    let mut builder = SrtSocket::builder();
    if let Some(latency) = request.latency {
        builder = builder.latency(latency);
    }
    if let Some(passphrase) = &request.passphrase {
        builder = builder.encryption(16, passphrase.as_str());
    }
    let mut socket = if request.listen {
        builder
            .listen_on(request.address)
            .await
            .context("Could not listen for the SRT stream")?
    } else {
        builder
            .call(request.address, request.stream_id.as_deref())
            .await
            .context("Could not connect to the SRT stream")?
    };
    tracing::info!(listen = request.listen, "SRT stream connected");
    let udp = tokio::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let target = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    while let Some(packet) = socket.next().await {
        let (_, data) = packet.context("SRT stream failed")?;
        udp.send_to(&data, target).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::SinkExt;
    use std::time::Instant;

    #[test]
    fn srt_addresses_read_as_libsrt_does() {
        let request =
            parse("srt://127.0.0.1:9000?streamid=live/cam&passphrase=0123456789&latency=200")
                .unwrap();
        assert_eq!(request.address, "127.0.0.1:9000".parse().unwrap());
        assert!(!request.listen);
        assert_eq!(request.stream_id.as_deref(), Some("live/cam"));
        assert_eq!(request.passphrase.as_deref(), Some("0123456789"));
        assert_eq!(request.latency, Some(Duration::from_millis(200)));
        assert!(parse("srt://:9001").unwrap().listen);
        assert!(parse("srt://127.0.0.1:9002?mode=listener").unwrap().listen);
        assert!(parse("srt://127.0.0.1").is_err());
        assert!(parse("udp://127.0.0.1:9000").is_err());
    }

    /// Serves `FLICK_SRT_FILE` (MPEG-TS) as an SRT listener on
    /// `FLICK_SRT_PORT` at `FLICK_SRT_BPS` bits a second, for checking
    /// playback in the app.
    #[test]
    #[ignore = "a sender for manual checks"]
    fn serve_a_file_over_srt() {
        let file = std::fs::read(std::env::var("FLICK_SRT_FILE").unwrap()).unwrap();
        let port: u16 = std::env::var("FLICK_SRT_PORT").unwrap().parse().unwrap();
        let bps: f64 = std::env::var("FLICK_SRT_BPS").unwrap().parse().unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async move {
            let mut socket = SrtSocket::builder()
                .listen_on(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
                .await
                .unwrap();
            eprintln!("SRT sender connected");
            let started = Instant::now();
            for (index, chunk) in file.chunks(1316).enumerate() {
                let due = Duration::from_secs_f64((index * 1316 * 8) as f64 / bps);
                tokio::time::sleep_until((started + due).into()).await;
                socket
                    .send((Instant::now(), chunk.to_vec().into()))
                    .await
                    .unwrap();
            }
            eprintln!("SRT sender sent {} bytes", file.len());
            socket.close().await.unwrap();
        });
    }

    /// An SRT sender's packets arrive, in order, at libmpv's UDP port.
    #[test]
    fn packets_from_an_srt_sender_reach_the_local_port() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        // A sender listening on a local port, as an encoder or relay would.
        let port = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let sender = runtime.spawn(async move {
            let mut socket = SrtSocket::builder()
                .listen_on(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
                .await
                .unwrap();
            for index in 0u8..20 {
                socket
                    .send((Instant::now(), vec![index; 1316].into()))
                    .await
                    .unwrap();
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            socket.close().await.unwrap();
        });
        let relay = SrtRelay::start(&format!("srt://127.0.0.1:{port}")).unwrap();
        let local: u16 = relay
            .local
            .trim_start_matches("udp://127.0.0.1:")
            .split('?')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let receiver = UdpSocket::bind((Ipv4Addr::LOCALHOST, local)).unwrap();
        receiver
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut buffer = [0u8; 2048];
        for index in 0u8..20 {
            let (size, _) = receiver.recv_from(&mut buffer).unwrap();
            assert_eq!(size, 1316);
            assert_eq!(buffer[0], index);
        }
        runtime.block_on(sender).unwrap();
        drop(relay);
    }
}
