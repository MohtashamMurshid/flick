mod common;

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::routing::{get, post};
use flick_network::upnp::{
    AV_TRANSPORT, CONTENT_DIRECTORY, Entry, RENDERING_CONTROL, SoapFault, UpnpClient,
    parse_device_description,
};
use roxmltree::{Document, Node};

use common::Server;

const CONTENT_V2: &str = "urn:schemas-upnp-org:service:ContentDirectory:2";
const SOAP_NS: &str = "http://schemas.xmlsoap.org/soap/envelope/";
const DIDL_NS: &str = "urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/";

const DESCRIPTION: &str = r#"
<root xmlns="urn:schemas-upnp-org:device-1-0">
  <URLBase>../services/</URLBase>
  <device>
    <friendlyName><![CDATA[Media <Box>]]> &amp; TV</friendlyName>
    <manufacturer>Example &amp; Co</manufacturer>
    <UDN>uuid:local-hub</UDN>
    <iconList>
      <icon><mimetype>image/png</mimetype><width>48</width><height>48</height><url>../art/icon.png</url></icon>
    </iconList>
    <serviceList>
      <service>
        <serviceType>urn:schemas-upnp-org:service:ContentDirectory:2</serviceType>
        <serviceId>urn:upnp-org:serviceId:ContentDirectory</serviceId>
        <controlURL>content</controlURL>
        <eventSubURL>../events/content</eventSubURL>
      </service>
    </serviceList>
    <deviceList>
      <device>
        <deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
        <friendlyName>Living Room</friendlyName><modelName>Screen</modelName><UDN>uuid:local-tv</UDN>
        <serviceList>
          <service>
            <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>av</controlURL>
          </service>
          <service>
            <serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><controlURL>/rc</controlURL>
          </service>
        </serviceList>
      </device>
    </deviceList>
  </device>
</root>"#;

const FOLDER: &str = r#"
<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <container id="folder" childCount="1"><dc:title>Films &amp; TV</dc:title></container>
</DIDL-Lite>"#;

const MOVIE: &str = r#"
<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/"
           xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/">
  <item id="item&amp;2">
    <dc:title><![CDATA[Clip <2>]]> &amp; credits</dc:title>
    <upnp:class>object.item.videoItem</upnp:class>
    <upnp:artist>Artist</upnp:artist><upnp:album>Shorts</upnp:album><dc:creator>Creator</dc:creator>
    <upnp:albumArtURI>/art/cover.png</upnp:albumArtURI>
    <res protocolInfo="http-get:*:video/mp4:DLNA.ORG_OP=01" size="1360" duration="0:01:02.500"
         resolution="1920x1080" xml:base="media/">clip.mp4?a=1&amp;b=2</res>
    <res>/media/alternate.mkv</res>
  </item>
</DIDL-Lite>"#;

type Calls = Arc<Mutex<Vec<String>>>;

async fn fixture() -> (Server, Calls) {
    let calls = Calls::default();
    let router = Router::new()
        .route("/description/device.xml", get(|| async { DESCRIPTION }))
        .route("/services/content", post(soap))
        .route("/services/av", post(soap))
        .route("/rc", post(soap))
        .with_state(calls.clone());
    (Server::start(router).await, calls)
}

async fn soap(
    State(calls): State<Calls>,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, String) {
    assert_eq!(headers[header::CONTENT_TYPE], "text/xml; charset=\"utf-8\"");
    let request = Document::parse(&body).unwrap();
    let envelope = request.root_element();
    assert!(envelope.has_tag_name((SOAP_NS, "Envelope")));
    let action = envelope
        .children()
        .find(|node| node.has_tag_name((SOAP_NS, "Body")))
        .unwrap()
        .first_element_child()
        .unwrap();
    let name = action.tag_name().name();
    let namespace = action.tag_name().namespace().unwrap();
    assert_eq!(headers["soapaction"], format!("\"{namespace}#{name}\""));

    let body = match name {
        "Browse" => {
            assert_eq!(namespace, CONTENT_V2);
            assert_eq!(field(action, "BrowseFlag"), "BrowseDirectChildren");
            assert_eq!(field(action, "Filter"), "*");
            assert!(field(action, "RequestedCount").parse::<u32>().unwrap() > 0);
            let index = field(action, "StartingIndex");
            calls.lock().unwrap().push(format!("Browse {index}"));
            let fields = |result, returned, total| {
                format!(
                    "<Result>{result}</Result><NumberReturned>{returned}</NumberReturned><TotalMatches>{total}</TotalMatches>"
                )
            };
            match (field(action, "ObjectID"), index) {
                ("root<&", "0") => {
                    let escaped = FOLDER
                        .replace('&', "&amp;")
                        .replace('<', "&lt;")
                        .replace('>', "&gt;");
                    fields(escaped, 1, 2)
                }
                ("root<&", "1") => fields(cdata(MOVIE), 1, 2),
                ("unknown total", "0") => fields(cdata(FOLDER), 1, 0),
                ("unknown total", "1") => fields(String::new(), 0, 0),
                ("stalled", "0") => fields(String::new(), 0, 12),
                ("missing", "0") => {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        envelope_xml(
                            "<s:Fault><faultstring>UPnPError</faultstring><detail><UPnPError xmlns=\"urn:schemas-upnp-org:control-1-0\"><errorCode>701</errorCode><errorDescription>No &amp; such object</errorDescription></UPnPError></detail></s:Fault>",
                        ),
                    );
                }
                _ => panic!("unexpected Browse request {body}"),
            }
        }
        _ => {
            calls.lock().unwrap().push(name.to_owned());
            assert_eq!(field(action, "InstanceID"), "0");
            if matches!(name, "SetVolume" | "GetVolume" | "SetMute") {
                assert_eq!(namespace, RENDERING_CONTROL);
                assert_eq!(field(action, "Channel"), "Master");
            } else {
                assert_eq!(namespace, AV_TRANSPORT);
            }
            renderer_fields(name, action).to_owned()
        }
    };
    (
        StatusCode::OK,
        envelope_xml(&format!(
            r#"<u:{name}Response xmlns:u="{namespace}">{body}</u:{name}Response>"#
        )),
    )
}

fn renderer_fields(name: &str, action: Node<'_, '_>) -> &'static str {
    match name {
        "SetAVTransportURI" => {
            let uri = field(action, "CurrentURI");
            assert!(uri.ends_with("/movie.mp4?a=1&b=2"));
            let metadata = Document::parse(field(action, "CurrentURIMetaData")).unwrap();
            let root = metadata.root_element();
            assert!(root.has_tag_name((DIDL_NS, "DIDL-Lite")));
            let item = root.first_element_child().unwrap();
            assert_eq!(field(item, "title"), "Rock & <Roll> \"'\r\n");
            assert_eq!(field(item, "class"), "object.item.videoItem");
            assert!(field(item, "albumArtURI").ends_with("/poster.png?a=1&b=2"));
            let resource = item
                .children()
                .find(|node| node.has_tag_name("res"))
                .unwrap();
            assert_eq!(
                resource.attribute("protocolInfo"),
                Some("http-get:*:video/mp4:*")
            );
            assert_eq!(resource.text(), Some(uri));
            ""
        }
        "Play" => {
            assert_eq!(field(action, "Speed"), "1");
            ""
        }
        "Pause" | "Stop" => "",
        "Seek" => {
            assert_eq!(field(action, "Unit"), "REL_TIME");
            assert_eq!(field(action, "Target"), "01:02:03");
            ""
        }
        "GetPositionInfo" => {
            "<Track>1</Track><TrackDuration>02:03:04</TrackDuration><RelTime>00:01:02.250</RelTime><AbsTime>NOT_IMPLEMENTED</AbsTime><TrackURI>../movie.mp4?a=1&amp;b=2</TrackURI><TrackMetaData>NOT_IMPLEMENTED</TrackMetaData><RelCount>10</RelCount><AbsCount>2147483647</AbsCount>"
        }
        "GetTransportInfo" => {
            "<CurrentTransportState>PLAYING</CurrentTransportState><CurrentTransportStatus>OK</CurrentTransportStatus><CurrentSpeed>1</CurrentSpeed>"
        }
        "SetVolume" => {
            assert_eq!(field(action, "DesiredVolume"), "37");
            ""
        }
        "GetVolume" => "<CurrentVolume>37</CurrentVolume>",
        "SetMute" => {
            assert_eq!(field(action, "DesiredMute"), "1");
            ""
        }
        _ => panic!("unexpected renderer action {name}"),
    }
}

fn field<'a>(node: Node<'a, '_>, name: &str) -> &'a str {
    node.children()
        .find(|child| child.has_tag_name(name))
        .and_then(|child| child.text())
        .unwrap_or_default()
}

fn envelope_xml(body: &str) -> String {
    format!(r#"<s:Envelope xmlns:s="{SOAP_NS}"><s:Body>{body}</s:Body></s:Envelope>"#)
}

fn cdata(value: &str) -> String {
    format!("<![CDATA[{}]]>", value.replace("]]>", "]]]]><![CDATA[>"))
}

#[tokio::test]
async fn fetches_device_description_and_browses_paged_didl_lite() {
    let (server, calls) = fixture().await;
    let client = UpnpClient::new().unwrap();
    let device = client
        .fetch_device(&server.url("/description/device.xml"))
        .await
        .unwrap();
    assert_eq!(device.friendly_name, "Media <Box> & TV");
    assert_eq!(device.manufacturer.as_deref(), Some("Example & Co"));
    assert_eq!(device.model_name, None);
    assert_eq!(device.udn, "uuid:local-hub");
    assert_eq!(device.icons[0].url, server.url("/art/icon.png"));
    assert_eq!(device.icons[0].width, Some(48));
    assert_eq!(device.icons[0].depth, None);
    assert_eq!(
        device.embedded_devices[0].model_name.as_deref(),
        Some("Screen")
    );

    let service = device.service(CONTENT_DIRECTORY).unwrap();
    assert_eq!(service.service_type, CONTENT_V2);
    assert_eq!(service.control_url, server.url("/services/content"));
    assert_eq!(service.event_sub_url, Some(server.url("/events/content")));
    assert_eq!(device.service(AV_TRANSPORT).unwrap().event_sub_url, None);

    let entries = client.browse(service, "root<&").await.unwrap();
    assert_eq!(*calls.lock().unwrap(), ["Browse 0", "Browse 1"]);
    assert_eq!(entries.len(), 2);
    let Entry::Container(folder) = &entries[0] else {
        panic!("expected folder")
    };
    assert_eq!(folder.id, "folder");
    assert_eq!(folder.title, "Films & TV");
    assert_eq!(folder.child_count, Some(1));
    let Entry::Item(movie) = &entries[1] else {
        panic!("expected movie")
    };
    assert_eq!(movie.id, "item&2");
    assert_eq!(movie.title, "Clip <2> & credits");
    assert_eq!(movie.class.as_deref(), Some("object.item.videoItem"));
    assert_eq!(movie.album_art_uri, Some(server.url("/art/cover.png")));
    assert_eq!(movie.artist.as_deref(), Some("Artist"));
    assert_eq!(movie.album.as_deref(), Some("Shorts"));
    assert_eq!(movie.creator.as_deref(), Some("Creator"));
    let [original, alternate] = movie.resources.as_slice() else {
        panic!("expected two resources")
    };
    assert_eq!(original.url, server.url("/services/media/clip.mp4?a=1&b=2"));
    assert_eq!(
        original.protocol_info.as_deref(),
        Some("http-get:*:video/mp4:DLNA.ORG_OP=01")
    );
    assert_eq!(original.mime_type.as_deref(), Some("video/mp4"));
    assert_eq!(original.size, Some(1360));
    assert_eq!(original.duration_seconds, Some(62.5));
    assert_eq!(original.resolution, Some((1920, 1080)));
    assert_eq!(alternate.url, server.url("/media/alternate.mkv"));
    assert_eq!(alternate.mime_type, None);
}

#[tokio::test]
async fn handles_unknown_totals_stalled_pages_and_soap_faults() {
    let (server, calls) = fixture().await;
    let client = UpnpClient::new().unwrap();
    let device = client
        .fetch_device(&server.url("/description/device.xml"))
        .await
        .unwrap();
    let service = device.service(CONTENT_DIRECTORY).unwrap();
    assert_eq!(
        client.browse(service, "unknown total").await.unwrap().len(),
        1
    );
    assert_eq!(*calls.lock().unwrap(), ["Browse 0", "Browse 1"]);
    let stalled = client.browse(service, "stalled").await.unwrap_err();
    assert!(format!("{stalled:#}").contains("before reaching 12 matches"));
    let error = client.browse(service, "missing").await.unwrap_err();
    assert_eq!(error.to_string(), "UPnP error 701: No & such object");
    assert_eq!(error.downcast_ref::<SoapFault>().unwrap().code, Some(701));
}

#[tokio::test]
async fn sends_renderer_actions_and_parses_transport_state() {
    let (server, calls) = fixture().await;
    let client = UpnpClient::new().unwrap();
    let device = client
        .fetch_device(&server.url("/description/device.xml"))
        .await
        .unwrap();
    let transport = device.service(AV_TRANSPORT).unwrap();
    let rendering = device.service(RENDERING_CONTROL).unwrap();
    let uri = server.url("/movie.mp4?a=1&b=2");
    client
        .set_av_transport_uri_with_art(
            transport,
            &uri,
            "Rock & <Roll> \"'\r\n",
            "video/mp4",
            Some(&server.url("/poster.png?a=1&b=2")),
        )
        .await
        .unwrap();
    client.play(transport).await.unwrap();
    client.pause(transport).await.unwrap();
    client.stop(transport).await.unwrap();
    client.seek(transport, 3723).await.unwrap();
    let position = client.get_position_info(transport).await.unwrap();
    assert_eq!(position.track, Some(1));
    assert_eq!(position.duration_seconds, Some(7384.0));
    assert_eq!(position.relative_time_seconds, Some(62.25));
    assert_eq!(position.absolute_time_seconds, None);
    assert_eq!(position.track_uri.as_ref(), Some(&uri));
    assert_eq!(position.track_metadata, None);
    assert_eq!(position.relative_count, Some(10));
    assert_eq!(position.absolute_count, None);
    let info = client.get_transport_info(transport).await.unwrap();
    assert_eq!(info.state, "PLAYING");
    assert_eq!(info.status.as_deref(), Some("OK"));
    assert_eq!(info.speed.as_deref(), Some("1"));
    client.set_volume(rendering, 37).await.unwrap();
    assert_eq!(client.get_volume(rendering).await.unwrap(), 37);
    client.set_mute(rendering, true).await.unwrap();
    assert!(client.play(rendering).await.is_err());
    assert!(
        client
            .set_av_transport_uri(transport, &uri, "bad\0title", "video/mp4")
            .await
            .is_err()
    );
    assert_eq!(
        *calls.lock().unwrap(),
        [
            "SetAVTransportURI",
            "Play",
            "Pause",
            "Stop",
            "Seek",
            "GetPositionInfo",
            "GetTransportInfo",
            "SetVolume",
            "GetVolume",
            "SetMute"
        ]
    );
}

#[test]
fn resolves_endpoints_from_location_without_url_base() {
    let location = reqwest::Url::parse("http://127.0.0.1:1234/desc/device.xml").unwrap();
    let xml = r#"<root><device><friendlyName>Player</friendlyName><UDN>uuid:local</UDN><serviceList>
      <service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
        <controlURL>control</controlURL><eventSubURL>/events</eventSubURL>
      </service></serviceList></device></root>"#;
    let device = parse_device_description(xml, &location).unwrap();
    let service = device.service(AV_TRANSPORT).unwrap();
    assert_eq!(
        service.control_url.as_str(),
        "http://127.0.0.1:1234/desc/control"
    );
    assert_eq!(
        service.event_sub_url.as_ref().unwrap().as_str(),
        "http://127.0.0.1:1234/events"
    );
    assert!(parse_device_description("<broken>", &location).is_err());
}
