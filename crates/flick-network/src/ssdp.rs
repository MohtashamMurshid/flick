//! Discover UPnP devices over IPv4 SSDP.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddrV4};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use reqwest::Url;
use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;
use tokio::task::JoinSet;
use tokio::time::{Instant, timeout_at};

use crate::http::require_http;

/// Search target for UPnP media servers.
pub const MEDIA_SERVER: &str = "urn:schemas-upnp-org:device:MediaServer:1";
/// Search target for UPnP media renderers.
pub const MEDIA_RENDERER: &str = "urn:schemas-upnp-org:device:MediaRenderer:1";

const MULTICAST: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900);

/// An SSDP search response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    /// URL of the UPnP device description.
    pub location: Url,
    /// Search target advertised in the ST header.
    pub search_target: String,
    /// Unique Service Name advertised in the USN header.
    pub usn: String,
    /// Server identification, when advertised.
    pub server: Option<String>,
}

/// Parse the headers of one SSDP search response datagram.
pub fn parse_response(datagram: &[u8]) -> Result<Response> {
    let message = std::str::from_utf8(datagram).context("SSDP response is not UTF-8")?;
    let mut lines = message.lines();
    let mut status = lines
        .next()
        .context("missing SSDP status line")?
        .split_whitespace();
    ensure!(
        matches!(status.next(), Some("HTTP/1.0" | "HTTP/1.1")) && status.next() == Some("200"),
        "expected an HTTP 200 SSDP response"
    );

    let mut location = None;
    let mut search_target = None;
    let mut usn = None;
    let mut server = None;
    for line in lines.take_while(|line| !line.trim().is_empty()) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        let header = match name.trim().to_ascii_lowercase().as_str() {
            "location" => &mut location,
            "st" => &mut search_target,
            "usn" => &mut usn,
            "server" => &mut server,
            _ => continue,
        };
        header.get_or_insert(value);
    }

    let location = Url::parse(location.context("missing SSDP LOCATION header")?)
        .context("invalid SSDP LOCATION header")?;
    require_http(&location)?;
    Ok(Response {
        location,
        search_target: search_target.context("missing SSDP ST header")?.to_owned(),
        usn: usn.context("missing SSDP USN header")?.to_owned(),
        server: server.map(str::to_owned),
    })
}

/// Send an M-SEARCH from each local IPv4 address and collect replies by USN.
///
/// The timeout includes interface enumeration. A response from any usable
/// interface is included even if another interface cannot send multicast.
pub async fn discover(search_target: &str, timeout: Duration) -> Result<Vec<Response>> {
    ensure!(
        !search_target.is_empty() && search_target.bytes().all(|byte| byte.is_ascii_graphic()),
        "invalid SSDP search target"
    );
    let deadline = Instant::now()
        .checked_add(timeout)
        .context("SSDP timeout is out of range")?;
    let interfaces = timeout_at(
        deadline,
        tokio::task::spawn_blocking(if_addrs::get_if_addrs),
    )
    .await
    .context("timed out enumerating IPv4 interfaces")?
    .context("IPv4 interface enumeration task failed")?
    .context("enumerating IPv4 interfaces")?;
    let addresses: BTreeSet<_> = interfaces
        .into_iter()
        .filter_map(|interface| match interface.ip() {
            IpAddr::V4(address) if !address.is_unspecified() => Some(address),
            _ => None,
        })
        .collect();
    ensure!(
        !addresses.is_empty(),
        "no local IPv4 addresses for SSDP discovery"
    );

    let mx = timeout
        .as_secs()
        .saturating_add(u64::from(timeout.subsec_nanos() > 0))
        .clamp(1, 5);
    let request = format!(
        "M-SEARCH * HTTP/1.1\r\nHOST: {MULTICAST}\r\nMAN: \"ssdp:discover\"\r\nMX: {mx}\r\nST: {search_target}\r\n\r\n"
    );
    let mut searches = JoinSet::new();
    for address in addresses {
        searches.spawn(search_interface(address, request.clone(), deadline));
    }

    let mut succeeded = false;
    let mut last_error = None;
    let mut responses = BTreeMap::new();
    while let Some(result) = searches.join_next().await {
        match result.context("SSDP search task failed")? {
            Ok(replies) => {
                succeeded = true;
                responses.extend(replies);
            }
            Err(error) => last_error = Some(error),
        }
    }
    if !succeeded {
        return Err(last_error.context("no SSDP searches ran")?)
            .context("SSDP failed on every interface");
    }
    Ok(responses.into_values().collect())
}

async fn search_interface(
    address: Ipv4Addr,
    request: String,
    deadline: Instant,
) -> Result<BTreeMap<String, Response>> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket
        .bind(&SocketAddrV4::new(address, 0).into())
        .with_context(|| format!("binding SSDP socket to {address}"))?;
    socket.set_multicast_if_v4(&address)?;
    socket.set_multicast_ttl_v4(2)?;
    socket.set_nonblocking(true)?;
    let socket = UdpSocket::from_std(socket.into())?;
    timeout_at(deadline, socket.send_to(request.as_bytes(), MULTICAST))
        .await
        .with_context(|| format!("SSDP send timed out on {address}"))?
        .with_context(|| format!("sending SSDP search from {address}"))?;

    let mut buffer = vec![0; 65_535];
    let mut responses = BTreeMap::new();
    while Instant::now() < deadline {
        let Ok(result) = timeout_at(deadline, socket.recv_from(&mut buffer)).await else {
            break;
        };
        let (length, _) = result.with_context(|| format!("receiving SSDP replies on {address}"))?;
        if let Ok(response) = parse_response(&buffer[..length]) {
            responses.entry(response.usn.clone()).or_insert(response);
        }
    }
    Ok(responses)
}
