use std::net::IpAddr;

use flick_network::{shares, ssdp};

#[test]
fn parses_ssdp_headers_case_insensitively() {
    let datagram = concat!(
        "HTTP/1.1 200 OK\r\n",
        "lOcAtIoN: http://127.0.0.1:8754/description.xml\r\n",
        "St: urn:schemas-upnp-org:device:MediaServer:1\r\n",
        "Usn: uuid:local-media::urn:schemas-upnp-org:device:MediaServer:1\r\n",
        "eXt:\r\n",
        "SeRvEr: Local OS/1.0 UPnP/1.1 Test/1.0\r\n\r\n",
    );
    let response = ssdp::parse_response(datagram.as_bytes()).unwrap();
    assert_eq!(
        response.location.as_str(),
        "http://127.0.0.1:8754/description.xml"
    );
    assert_eq!(response.search_target, ssdp::MEDIA_SERVER);
    assert_eq!(
        response.usn,
        format!("uuid:local-media::{}", ssdp::MEDIA_SERVER)
    );
    assert_eq!(
        response.server.as_deref(),
        Some("Local OS/1.0 UPnP/1.1 Test/1.0")
    );
}

#[test]
fn parses_renderer_reply_without_a_server_header() {
    let datagram = format!(
        "HTTP/1.0 200 OK\nLOCATION: http://127.0.0.1/device.xml\nST: {}\nUSN: uuid:tv\n\n",
        ssdp::MEDIA_RENDERER
    );
    let response = ssdp::parse_response(datagram.as_bytes()).unwrap();
    assert_eq!(response.search_target, ssdp::MEDIA_RENDERER);
    assert_eq!(response.usn, "uuid:tv");
    assert_eq!(response.server, None);
}

#[test]
fn rejects_invalid_ssdp_responses() {
    for datagram in [
        &b"NOTIFY * HTTP/1.1\r\nLOCATION: http://127.0.0.1/\r\nST: upnp:rootdevice\r\nUSN: uuid:tv\r\n\r\n"[..],
        b"HTTP/1.1 404 Not Found\r\nLOCATION: http://127.0.0.1/\r\nST: upnp:rootdevice\r\nUSN: uuid:tv\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nLOCATION: file:///device.xml\r\nST: upnp:rootdevice\r\nUSN: uuid:tv\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nLOCATION: http://127.0.0.1/\r\nST: upnp:rootdevice\r\n\r\nUSN: uuid:tv",
        b"\xff",
    ] {
        assert!(ssdp::parse_response(datagram).is_err());
    }
}

#[test]
fn converts_all_supported_mdns_share_types() {
    use shares::Protocol;

    let address: IpAddr = "127.0.0.1".parse().unwrap();
    for (protocol, service, port, url) in [
        (
            Protocol::Smb,
            "_smb._tcp.local.",
            445,
            "smb://Host-Name.local/",
        ),
        (
            Protocol::Afp,
            "_afpovertcp._tcp.local.",
            548,
            "afp://Host-Name.local/",
        ),
        (
            Protocol::Nfs,
            "_nfs._tcp.local.",
            2049,
            "nfs://Host-Name.local/",
        ),
        (
            Protocol::WebDav,
            "_webdav._tcp.local.",
            80,
            "http://host-name.local/",
        ),
        (
            Protocol::Sftp,
            "_sftp-ssh._tcp.local.",
            22,
            "sftp://Host-Name.local/",
        ),
    ] {
        assert_eq!(protocol.service_type(), service);
        let share = shares::share_from_record(service, "Host-Name.local.", address, port).unwrap();
        assert_eq!(share.protocol, protocol);
        assert_eq!(share.host_name, "Host-Name.local");
        assert_eq!(share.address, address);
        assert_eq!(share.port, port);
        assert_eq!(share.url.as_str(), url);
    }
}

#[test]
fn retains_mdns_share_ports_and_rejects_invalid_records() {
    let address: IpAddr = "fe80::3".parse().unwrap();
    let share = shares::share_from_record("_SFTP-SSH._TCP", "nas.local.", address, 2222).unwrap();
    assert_eq!(share.url.as_str(), "sftp://nas.local:2222/");
    assert_eq!(share.address, address);
    assert!(shares::share_from_record("_ipp._tcp", "nas.local.", address, 631).is_err());
    assert!(shares::share_from_record("_smb._tcp", "nas.local/path", address, 445).is_err());
    assert!(shares::share_from_record("_smb._tcp", "nas.local.", address, 0).is_err());
}
