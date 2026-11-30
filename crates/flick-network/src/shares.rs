//! Discover file-sharing hosts advertised over mDNS.

use std::collections::{BTreeSet, HashMap};
use std::net::IpAddr;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use mdns_sd::{ServiceDaemon, ServiceEvent};
use reqwest::Url;
use tokio::task::JoinSet;
use tokio::time::{Instant, timeout_at};

/// A file-sharing protocol with a supported DNS-SD service type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Protocol {
    /// Server Message Block.
    Smb,
    /// Apple Filing Protocol.
    Afp,
    /// Network File System.
    Nfs,
    /// WebDAV over HTTP.
    WebDav,
    /// SSH File Transfer Protocol.
    Sftp,
}

impl Protocol {
    const ALL: [Self; 5] = [Self::Smb, Self::Afp, Self::Nfs, Self::WebDav, Self::Sftp];

    /// The fully qualified DNS-SD service type for the protocol.
    pub const fn service_type(self) -> &'static str {
        match self {
            Self::Smb => "_smb._tcp.local.",
            Self::Afp => "_afpovertcp._tcp.local.",
            Self::Nfs => "_nfs._tcp.local.",
            Self::WebDav => "_webdav._tcp.local.",
            Self::Sftp => "_sftp-ssh._tcp.local.",
        }
    }

    fn scheme_and_port(self) -> (&'static str, u16) {
        match self {
            Self::Smb => ("smb", 445),
            Self::Afp => ("afp", 548),
            Self::Nfs => ("nfs", 2049),
            Self::WebDav => ("http", 80),
            Self::Sftp => ("sftp", 22),
        }
    }
}

/// A resolved file-sharing service and one of its addresses.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Share {
    /// Protocol advertised by the service.
    pub protocol: Protocol,
    /// DNS host name without the final root dot.
    pub host_name: String,
    /// Address advertised for the host.
    pub address: IpAddr,
    /// TCP port advertised by the service.
    pub port: u16,
    /// Root URL for opening the host, with the port if nonstandard.
    pub url: Url,
}

/// Convert a DNS-SD service type, SRV target and port, and A or AAAA address into a share.
///
/// The type may include the `.local.` suffix. A share URL uses the reported host
/// name so it also works for hosts advertising an IPv6 link-local address.
pub fn share_from_record(
    service_type: &str,
    host_name: &str,
    address: IpAddr,
    port: u16,
) -> Result<Share> {
    let service_type = service_type.trim_end_matches('.').to_ascii_lowercase();
    let service_type = service_type.strip_suffix(".local").unwrap_or(&service_type);
    let protocol = Protocol::ALL
        .into_iter()
        .find(|protocol| protocol.service_type().strip_suffix(".local.") == Some(service_type))
        .with_context(|| format!("unsupported file-sharing service {service_type}"))?;
    let host_name = host_name.trim_end_matches('.');
    ensure!(
        !host_name.is_empty()
            && !host_name.contains(['/', '\\', ':', '?', '#', '@', '[', ']', '%'])
            && !host_name
                .chars()
                .any(|c| c.is_whitespace() || c.is_control()),
        "invalid mDNS host name {host_name:?}"
    );
    ensure!(port != 0, "invalid mDNS service port {port}");
    let parsed_host =
        Url::parse(&format!("http://{host_name}/")).context("invalid mDNS host name")?;
    let domain = parsed_host
        .domain()
        .context("mDNS host name must be a DNS name")?;
    let host = if host_name.is_ascii() {
        host_name
    } else {
        domain
    };
    let (scheme, default_port) = protocol.scheme_and_port();
    let port_suffix = if port == default_port {
        String::new()
    } else {
        format!(":{port}")
    };
    let url = Url::parse(&format!("{scheme}://{host}{port_suffix}/"))
        .context("building file-sharing URL")?;
    Ok(Share {
        protocol,
        host_name: host_name.to_owned(),
        address,
        port,
        url,
    })
}

/// Browse for supported file-sharing services and return one result per address.
pub async fn discover(timeout: Duration) -> Result<Vec<Share>> {
    let deadline = Instant::now()
        .checked_add(timeout)
        .context("mDNS timeout is out of range")?;
    let daemon = DiscoveryDaemon(ServiceDaemon::new().context("starting mDNS discovery")?);
    let mut searches = JoinSet::new();
    for protocol in Protocol::ALL {
        let service_type = protocol.service_type();
        let events = daemon
            .0
            .browse(service_type)
            .with_context(|| format!("browsing for {service_type}"))?;
        searches.spawn(async move {
            let mut records = HashMap::new();
            while Instant::now() < deadline {
                let Ok(event) = timeout_at(deadline, events.recv_async()).await else {
                    break;
                };
                match event.with_context(|| format!("mDNS browse for {service_type} stopped"))? {
                    ServiceEvent::ServiceResolved(info) => {
                        let shares: Vec<_> = info
                            .get_addresses()
                            .iter()
                            .filter_map(|address| {
                                share_from_record(
                                    service_type,
                                    info.get_hostname(),
                                    address.to_ip_addr(),
                                    info.get_port(),
                                )
                                .ok()
                            })
                            .collect();
                        records.insert(info.get_fullname().to_owned(), shares);
                    }
                    ServiceEvent::ServiceRemoved(_, name) => {
                        records.remove(&name);
                    }
                    _ => {}
                }
            }
            Ok::<_, anyhow::Error>(records.into_values().flatten())
        });
    }

    let mut shares = BTreeSet::new();
    while let Some(result) = searches.join_next().await {
        shares.extend(result.context("mDNS browse task failed")??);
    }
    Ok(shares.into_iter().collect())
}

struct DiscoveryDaemon(ServiceDaemon);

impl Drop for DiscoveryDaemon {
    fn drop(&mut self) {
        let _ = self.0.shutdown();
    }
}
