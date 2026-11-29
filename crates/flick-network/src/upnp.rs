//! Read UPnP device descriptions, browse media, and control DLNA renderers.

mod content;
mod device;
mod renderer;

pub use content::{Container, Entry, Item, Resource, parse_didl_lite};
pub use device::{Device, Icon, Service, parse_device_description};
pub use renderer::{PositionInfo, TransportInfo};

use std::fmt;

use anyhow::{Context, Result, ensure};
use reqwest::{Client, Url, header::CONTENT_TYPE};
use roxmltree::{Document, Node};

use crate::http::{client_builder, read_body, require_http};
use crate::xml::{child, escape, field, valid_character};

/// Service type for browsing media on a UPnP server.
pub const CONTENT_DIRECTORY: &str = "urn:schemas-upnp-org:service:ContentDirectory:1";
/// Service type for playback on a UPnP renderer.
pub const AV_TRANSPORT: &str = "urn:schemas-upnp-org:service:AVTransport:1";
/// Service type for volume and mute on a UPnP renderer.
pub const RENDERING_CONTROL: &str = "urn:schemas-upnp-org:service:RenderingControl:1";

const SOAP_NS: &str = "http://schemas.xmlsoap.org/soap/envelope/";
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

/// A SOAP fault returned by a UPnP device. Available through `anyhow::Error::downcast_ref`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoapFault {
    /// Numeric UPnP error code, if supplied.
    pub code: Option<u32>,
    /// UPnP error description or SOAP fault string.
    pub description: String,
}

impl fmt::Display for SoapFault {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.code {
            Some(code) => write!(formatter, "UPnP error {code}: {}", self.description),
            None => write!(formatter, "UPnP SOAP fault: {}", self.description),
        }
    }
}

impl std::error::Error for SoapFault {}

/// A client for UPnP devices on the local network.
#[derive(Clone)]
pub struct UpnpClient {
    http: Client,
}

impl UpnpClient {
    /// Create a client with HTTP request timeouts and no system proxy.
    pub fn new() -> Result<Self> {
        Ok(Self {
            http: client_builder()
                .no_proxy()
                .build()
                .context("creating UPnP client")?,
        })
    }

    /// Fetch the device description at an SSDP LOCATION URL.
    pub async fn fetch_device(&self, location: &Url) -> Result<Device> {
        require_http(location)?;
        let response = self
            .http
            .get(location.clone())
            .send()
            .await
            .with_context(|| format!("fetching UPnP description from {location}"))?
            .error_for_status()?;
        let (url, bytes) = read_body(response, MAX_RESPONSE_BYTES).await?;
        let xml = std::str::from_utf8(&bytes).context("UPnP description is not UTF-8")?;
        parse_device_description(xml, &url)
    }

    async fn action<T>(
        &self,
        service: &Service,
        action: &str,
        arguments: &[(&str, &str)],
        parse: impl FnOnce(Node<'_, '_>, &Url) -> Result<T>,
    ) -> Result<T> {
        use std::fmt::Write;

        require_http(&service.control_url)?;
        let service_type = &service.service_type;
        let mut body = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="{SOAP_NS}" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action} xmlns:u="{}">"#,
            escape(service_type)
        );
        for (name, value) in arguments {
            ensure!(
                value.chars().all(valid_character),
                "{action} argument {name} contains a character forbidden in XML"
            );
            write!(body, "<{name}>{}</{name}>", escape(value))?;
        }
        write!(body, "</u:{action}></s:Body></s:Envelope>")?;
        let response = self
            .http
            .post(service.control_url.clone())
            .header("SOAPAction", format!("\"{service_type}#{action}\""))
            .header(CONTENT_TYPE, "text/xml; charset=\"utf-8\"")
            .body(body)
            .send()
            .await
            .with_context(|| format!("sending UPnP {action} to {}", service.control_url))?;
        let status = response.status();
        let (url, bytes) = read_body(response, MAX_RESPONSE_BYTES).await?;
        let result = (|| {
            let xml = std::str::from_utf8(&bytes).context("SOAP response is not UTF-8")?;
            let doc = Document::parse(xml).context("invalid SOAP XML")?;
            let envelope = doc.root_element();
            ensure!(
                envelope.has_tag_name((SOAP_NS, "Envelope")),
                "missing SOAP Envelope"
            );
            let body = envelope
                .children()
                .find(|node| node.has_tag_name((SOAP_NS, "Body")))
                .context("missing SOAP Body")?;
            if let Some(fault) = child(body, "Fault") {
                let upnp_error =
                    child(fault, "detail").and_then(|detail| child(detail, "UPnPError"));
                return Err(SoapFault {
                    code: upnp_error
                        .and_then(|error| field(error, "errorCode"))
                        .and_then(|value| value.parse().ok()),
                    description: upnp_error
                        .and_then(|error| field(error, "errorDescription"))
                        .or_else(|| field(fault, "faultstring"))
                        .unwrap_or_else(|| "device supplied no description".to_owned()),
                }
                .into());
            }
            ensure!(status.is_success(), "unexpected HTTP status");
            let name = format!("{action}Response");
            let reply = child(body, &name).with_context(|| format!("missing {name}"))?;
            parse(reply, &url)
        })();
        if result.as_ref().is_err_and(|error| error.is::<SoapFault>()) {
            return result;
        }
        result.with_context(|| format!("UPnP {action} response from {url} (HTTP {status})"))
    }
}

fn check_service(service: &Service, required: &str) -> Result<()> {
    ensure!(
        service.supports(required),
        "expected {required}, got {}",
        service.service_type
    );
    Ok(())
}
