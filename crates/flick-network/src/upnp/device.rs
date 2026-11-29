use anyhow::{Context, Result, ensure};
use reqwest::Url;
use roxmltree::{Document, Node};

use crate::http::require_http;
use crate::xml::{child, field};

/// A UPnP device and the services and embedded devices it describes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// Display name.
    pub friendly_name: String,
    /// Device manufacturer, if advertised.
    pub manufacturer: Option<String>,
    /// Device model name, if advertised.
    pub model_name: Option<String>,
    /// Unique Device Name, usually prefixed with `uuid:`.
    pub udn: String,
    /// Device type URN, if advertised.
    pub device_type: Option<String>,
    /// Icons advertised by the device.
    pub icons: Vec<Icon>,
    /// Services attached directly to this device.
    pub services: Vec<Service>,
    /// Devices nested underneath this device.
    pub embedded_devices: Vec<Device>,
}

impl Device {
    /// Find a service of the requested type and version in this device or its children.
    ///
    /// UPnP service versions are backward compatible. A higher version can satisfy
    /// a request for the same service at a lower version.
    pub fn service(&self, service_type: &str) -> Option<&Service> {
        self.services
            .iter()
            .find(|service| service.supports(service_type))
            .or_else(|| {
                self.embedded_devices
                    .iter()
                    .find_map(|device| device.service(service_type))
            })
    }
}

/// An icon advertised by a UPnP device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon {
    /// Resolved icon URL.
    pub url: Url,
    /// Icon MIME type, if advertised.
    pub mime_type: Option<String>,
    /// Width in pixels, if advertised.
    pub width: Option<u32>,
    /// Height in pixels, if advertised.
    pub height: Option<u32>,
    /// Color depth in bits, if advertised.
    pub depth: Option<u32>,
}

/// A UPnP service with resolved endpoint URLs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    /// Advertised service type URN, including its version.
    pub service_type: String,
    /// Advertised service ID, if present.
    pub service_id: Option<String>,
    /// URL that accepts SOAP actions.
    pub control_url: Url,
    /// URL for event subscriptions, if advertised.
    pub event_sub_url: Option<Url>,
}

impl Service {
    /// Whether this service implements the requested UPnP service type and version.
    pub fn supports(&self, service_type: &str) -> bool {
        let Some((name, version)) = service_version(&self.service_type) else {
            return false;
        };
        service_version(service_type).is_some_and(|(required_name, required_version)| {
            name == required_name && version >= required_version
        })
    }
}

fn service_version(service_type: &str) -> Option<(&str, u32)> {
    let (name, version) = service_type.rsplit_once(':')?;
    Some((name, version.parse().ok()?))
}

/// Parse a device description, resolving URLs using URLBase or the description URL.
pub fn parse_device_description(xml: &str, location: &Url) -> Result<Device> {
    require_http(location)?;
    let doc = Document::parse(xml).context("invalid UPnP device description XML")?;
    let root = doc.root_element();
    ensure!(root.has_tag_name("root"), "missing UPnP description root");
    let base = resolve_field(root, "URLBase", location)?.unwrap_or_else(|| location.clone());
    require_http(&base)?;
    let node = child(root, "device").context("UPnP description has no device")?;
    parse_device(node, &base, 0)
}

fn parse_device(node: Node<'_, '_>, base: &Url, depth: u8) -> Result<Device> {
    ensure!(
        depth < 32,
        "UPnP description contains too many nested devices"
    );
    Ok(Device {
        friendly_name: field(node, "friendlyName").context("UPnP device has no friendlyName")?,
        manufacturer: field(node, "manufacturer"),
        model_name: field(node, "modelName"),
        udn: field(node, "UDN").context("UPnP device has no UDN")?,
        device_type: field(node, "deviceType"),
        icons: list(node, "iconList", "icon")
            .map(|icon| {
                Ok(Icon {
                    url: resolve_field(icon, "url", base)?.context("UPnP icon has no URL")?,
                    mime_type: field(icon, "mimetype"),
                    width: field(icon, "width").and_then(|value| value.parse().ok()),
                    height: field(icon, "height").and_then(|value| value.parse().ok()),
                    depth: field(icon, "depth").and_then(|value| value.parse().ok()),
                })
            })
            .collect::<Result<_>>()?,
        services: list(node, "serviceList", "service")
            .map(|service| {
                let control_url = resolve_field(service, "controlURL", base)?
                    .context("UPnP service has no controlURL")?;
                require_http(&control_url)?;
                Ok(Service {
                    service_type: field(service, "serviceType")
                        .context("UPnP service has no serviceType")?,
                    service_id: field(service, "serviceId"),
                    control_url,
                    event_sub_url: resolve_field(service, "eventSubURL", base)?,
                })
            })
            .collect::<Result<_>>()?,
        embedded_devices: list(node, "deviceList", "device")
            .map(|device| parse_device(device, base, depth + 1))
            .collect::<Result<_>>()?,
    })
}

fn list<'a, 'input>(
    node: Node<'a, 'input>,
    parent: &str,
    name: &'a str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    child(node, parent)
        .into_iter()
        .flat_map(|parent| parent.children())
        .filter(move |node| node.has_tag_name(name))
}

fn resolve_field(node: Node<'_, '_>, name: &str, base: &Url) -> Result<Option<Url>> {
    field(node, name)
        .map(|value| {
            base.join(&value)
                .with_context(|| format!("invalid UPnP {name} URL {value:?}"))
        })
        .transpose()
}
