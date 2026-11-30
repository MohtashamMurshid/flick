//! Discover Google Cast receivers advertised on the local network.

use std::{
    collections::{BTreeMap, HashMap},
    net::{SocketAddr, SocketAddrV6},
    time::Duration,
};

use anyhow::{Context, Result};
use mdns_sd::{ScopedIp, ServiceDaemon, ServiceEvent, TxtProperties};

const SERVICE: &str = "_googlecast._tcp.local.";

/// A Cast device and the TCP address advertised by mDNS.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Device {
    /// Stable device ID from the TXT record.
    pub id: String,
    /// Friendly name shown to the user.
    pub name: String,
    /// Advertised model name, or an empty string when unavailable.
    pub model: String,
    /// Cast V2 endpoint (normally TCP port 8009).
    pub address: SocketAddr,
    /// Cast capability bits, or zero when unavailable.
    pub capabilities: u32,
}

/// Browses for the given duration and returns one entry per device ID.
/// Prefers IPv4 when a receiver advertises both IPv4 and IPv6.
pub async fn discover(timeout: Duration) -> Result<Vec<Device>> {
    if timeout.is_zero() {
        return Ok(Vec::new());
    }
    let daemon = Discovery(ServiceDaemon::new().context("start Cast mDNS discovery")?);
    let events = daemon
        .0
        .browse(SERVICE)
        .context("browse for Cast devices")?;
    let mut records = BTreeMap::new();
    let browse = async {
        loop {
            match events
                .recv_async()
                .await
                .context("Cast mDNS event stream")?
            {
                ServiceEvent::ServiceResolved(service) => {
                    let address = service
                        .get_addresses()
                        .iter()
                        .filter_map(|ip| match ip {
                            ScopedIp::V4(ip) => Some(SocketAddr::from((*ip.addr(), service.port))),
                            ScopedIp::V6(ip) => Some(SocketAddr::V6(SocketAddrV6::new(
                                *ip.addr(),
                                service.port,
                                0,
                                ip.scope_id().index,
                            ))),
                            _ => None,
                        })
                        .min_by_key(|addr| (addr.is_ipv6(), *addr));
                    if let Some(device) = address.and_then(|address| {
                        from_record(service.get_properties(), &service.fullname, address)
                    }) {
                        records.insert(service.fullname, device);
                    }
                }
                ServiceEvent::ServiceRemoved(_, fullname) => {
                    records.remove(&fullname);
                }
                ServiceEvent::SearchStopped(_) => return Ok::<_, anyhow::Error>(()),
                _ => {}
            }
        }
    };
    if let Ok(result) = tokio::time::timeout(timeout, browse).await {
        result?;
    }

    let mut devices = HashMap::<_, Device>::new();
    for device in records.into_values() {
        let saved = devices
            .entry(device.id.clone())
            .or_insert_with(|| device.clone());
        if saved.address.is_ipv6() && device.address.is_ipv4() {
            *saved = device;
        }
    }
    let mut devices: Vec<_> = devices.into_values().collect();
    devices.sort_by(|left, right| left.name.cmp(&right.name).then(left.id.cmp(&right.id)));
    Ok(devices)
}

struct Discovery(ServiceDaemon);

impl Drop for Discovery {
    fn drop(&mut self) {
        let _ = self.0.shutdown();
    }
}

fn from_record(txt: &TxtProperties, fullname: &str, address: SocketAddr) -> Option<Device> {
    if address.port() == 0 || address.ip().is_unspecified() {
        return None;
    }
    let property = |key| {
        txt.get_property_val(key)
            .flatten()
            .and_then(|value| std::str::from_utf8(value).ok())
            .filter(|value| !value.trim().is_empty())
    };
    let id = property("id")?.to_owned();
    let name =
        property("fn").unwrap_or_else(|| fullname.trim_end_matches(SERVICE).trim_end_matches('.'));
    Some(Device {
        id,
        name: name.to_owned(),
        model: property("md").unwrap_or_default().to_owned(),
        address,
        capabilities: property("ca")
            .and_then(|value| value.parse().ok())
            .unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use mdns_sd::{IntoTxtProperties, TxtProperty};

    use super::*;

    #[test]
    fn parses_cast_txt_fields() {
        let address = "192.168.4.50:8009".parse().unwrap();
        let txt = [
            ("id", "ac58e17e"),
            ("FN", "Living Room"),
            ("md", "Chromecast Ultra"),
            ("ca", "4101"),
        ]
        .as_slice()
        .into_txt_properties();
        assert_eq!(
            from_record(&txt, "cast._googlecast._tcp.local.", address),
            Some(Device {
                id: "ac58e17e".into(),
                name: "Living Room".into(),
                model: "Chromecast Ultra".into(),
                address,
                capabilities: 4101,
            })
        );
    }

    #[test]
    fn handles_missing_and_invalid_txt_fields() {
        let address = "192.168.4.50:8009".parse().unwrap();
        let txt = vec![
            TxtProperty::from(("id", "abc")),
            TxtProperty::from(("fn", &[0xff][..])),
            TxtProperty::from(("ca", "unknown")),
        ]
        .into_txt_properties();
        let device = from_record(&txt, "Cast Player._googlecast._tcp.local.", address).unwrap();
        assert_eq!(device.name, "Cast Player");
        assert!(device.model.is_empty());
        assert_eq!(device.capabilities, 0);
        assert!(from_record(&TxtProperties::new(), "unknown", address).is_none());
        assert!(from_record(&txt, "unknown", "192.168.4.50:0".parse().unwrap()).is_none());
    }
}
