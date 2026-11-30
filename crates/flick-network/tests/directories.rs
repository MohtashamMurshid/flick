mod common;

use std::collections::HashMap;
use std::convert::Infallible;

use axum::body::Body;
use axum::extract::{Path, Query};
use axum::http::{HeaderMap, header};
use axum::response::Redirect;
use axum::routing::get;
use axum::{Json, Router};
use flick_network::podcast::{PodcastClient, parse_feed};
use flick_network::radio::{RadioClient, StationSearch};
use futures_util::stream;
use serde_json::{Value, json};

use common::Server;

const RSS: &str = r#"
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"
     xmlns:pc="https://podcastindex.org/namespace/1.0" xmlns:content="http://purl.org/rss/1.0/modules/content/"
     xmlns:atom="http://www.w3.org/2005/Atom">
  <channel>
    <title>Short &amp; Sweet</title>
    <atom:link rel="self" href="/feeds/short.xml"/>
    <link>../show/</link>
    <description><![CDATA[<p>An <strong>independent</strong> show.</p><p>New &nbsp; episodes.</p>]]></description>
    <itunes:author>Mo &amp; Team</itunes:author>
    <itunes:image href="images/show.jpg"/>
    <item xml:base="../assets/">
      <guid isPermaLink="false">abc&amp;123</guid>
      <title>First &amp; foremost</title>
      <description>&lt;p&gt;An &amp;ldquo;episode&amp;rdquo; about &lt;b&gt;radio&lt;/b&gt;.&lt;/p&gt;&lt;p&gt;More.&lt;/p&gt;&lt;script&gt;bad()&lt;/script&gt;</description>
      <pubDate>Tue, 14 Nov 2023 22:13:20 +0000</pubDate>
      <enclosure url="one.mp3?a=1&amp;b=2" length="12345" type="audio/mpeg"/>
      <itunes:duration>95</itunes:duration>
      <itunes:episode>2</itunes:episode>
      <pc:episode display="Bonus 2.5">2.5</pc:episode>
      <pc:season name="News">3</pc:season>
      <itunes:image href="one.png"/>
    </item>
    <item>
      <title>Second</title>
      <content:encoded><![CDATA[<div>Show notes<br />and pod<em>cast</em> links.</div>]]></content:encoded>
      <itunes:duration>1:02:03</itunes:duration>
      <pc:alternateEnclosure type="audio/ogg" length="5678"><pc:source uri="media/two.ogg"/></pc:alternateEnclosure>
    </item>
    <item><title>Third</title><itunes:duration>12:34</itunes:duration></item>
    <item>
      <title>Short trailer</title>
      <itunes:duration>00:99</itunes:duration>
      <itunes:season>1</itunes:season><itunes:episode>0</itunes:episode>
      <pubDate>Someday</pubDate>
      <enclosure url="trailer.mp3" length="bad length"/>
    </item>
  </channel>
</rss>"#;

const ATOM: &str = r#"
<feed xmlns="http://www.w3.org/2005/Atom" xml:base="../audio/"
      xmlns:podcast="https://podcastindex.org/namespace/1.0">
  <title type="text">Sound &lt;check&gt;</title>
  <author><name>Fallback Host</name></author>
  <podcast:person role="editor">Editor</podcast:person>
  <podcast:person role="host">Atom &amp; Crew</podcast:person>
  <subtitle type="html">&lt;b&gt;Every week&lt;/b&gt; &amp; forever.</subtitle>
  <link rel="self" href="/feeds/atom.xml"/>
  <link href="../atom-home/"/>
  <logo>cover.png</logo>
  <entry xml:base="episodes/">
    <id>urn:local:episode:1</id>
    <title type="html">First &lt;b&gt;Atom&lt;/b&gt;</title>
    <published>2023-11-14T17:13:20-05:00</published>
    <updated>2023-11-15T22:13:20Z</updated>
    <summary type="xhtml"><div xmlns="http://www.w3.org/1999/xhtml"><p>One &amp; two</p><p>Three</p></div></summary>
    <link rel="alternate" href="one.html"/>
    <link rel="enclosure" href="one.mp3" type="audio/mpeg" length="999"/>
    <podcast:images srcset="episode-small.jpg 200w, episode-large.jpg 600w"/>
  </entry>
  <entry>
    <id>urn:local:episode:2</id>
    <title>Second</title>
    <content type="text">Literal &lt;title&gt;</content>
    <updated>2023-11-14T22:13:20Z</updated>
  </entry>
</feed>"#;

#[tokio::test]
async fn fetches_rss_after_redirect_and_resolves_episode_metadata() {
    let server = Server::start(
        Router::new()
            .route(
                "/subscribe",
                get(|| async { Redirect::temporary("/feeds/short.xml") }),
            )
            .route("/feeds/short.xml", get(|| async { RSS })),
    )
    .await;
    let client = PodcastClient::with_base_url(server.url("/")).unwrap();
    let feed = client.fetch_feed(&server.url("/subscribe")).await.unwrap();
    assert_eq!(feed.title, "Short & Sweet");
    assert_eq!(feed.author.as_deref(), Some("Mo & Team"));
    assert_eq!(
        feed.description.as_deref(),
        Some("An independent show. New episodes.")
    );
    assert_eq!(feed.link, Some(server.url("/show/")));
    assert_eq!(feed.image, Some(server.url("/feeds/images/show.jpg")));

    let [first, second, third, trailer] = feed.episodes.as_slice() else {
        panic!("expected four RSS episodes");
    };
    assert_eq!(first.guid.as_deref(), Some("abc&123"));
    assert_eq!(first.title, "First & foremost");
    assert_eq!(
        first.description.as_deref(),
        Some("An “episode” about radio. More.")
    );
    assert_eq!(first.published_at, Some(1_700_000_000));
    assert_eq!(first.duration_seconds, Some(95));
    assert_eq!(first.episode_number, Some(2.5));
    assert_eq!(first.season_number, Some(3));
    assert_eq!(first.image, Some(server.url("/assets/one.png")));
    let enclosure = first.enclosure.as_ref().unwrap();
    assert_eq!(enclosure.url, server.url("/assets/one.mp3?a=1&b=2"));
    assert_eq!(enclosure.length, Some(12345));
    assert_eq!(enclosure.mime_type.as_deref(), Some("audio/mpeg"));

    assert_eq!(second.duration_seconds, Some(3723));
    assert_eq!(
        second.description.as_deref(),
        Some("Show notes and podcast links.")
    );
    let alternate = second.enclosure.as_ref().unwrap();
    assert_eq!(alternate.url, server.url("/feeds/media/two.ogg"));
    assert_eq!(alternate.mime_type.as_deref(), Some("audio/ogg"));
    assert_eq!(alternate.length, Some(5678));
    assert_eq!(third.duration_seconds, Some(754));
    assert_eq!(third.guid, None);
    assert_eq!(third.enclosure, None);
    assert_eq!(third.image, None);
    assert_eq!(trailer.duration_seconds, None);
    assert_eq!(trailer.published_at, None);
    assert_eq!(trailer.episode_number, Some(0.0));
    assert_eq!(trailer.season_number, Some(1));
    assert_eq!(trailer.enclosure.as_ref().unwrap().mime_type, None);
    assert_eq!(trailer.enclosure.as_ref().unwrap().length, None);
}

#[tokio::test]
async fn fetches_atom_with_xhtml_and_relative_urls() {
    let server =
        Server::start(Router::new().route("/feeds/atom.xml", get(|| async { ATOM }))).await;
    let client = PodcastClient::with_base_url(server.url("/")).unwrap();
    let feed = client
        .fetch_feed(&server.url("/feeds/atom.xml"))
        .await
        .unwrap();
    assert_eq!(feed.title, "Sound <check>");
    assert_eq!(feed.author.as_deref(), Some("Atom & Crew"));
    assert_eq!(feed.description.as_deref(), Some("Every week & forever."));
    assert_eq!(feed.image, Some(server.url("/audio/cover.png")));
    assert_eq!(feed.link, Some(server.url("/atom-home/")));
    let [first, second] = feed.episodes.as_slice() else {
        panic!("expected two Atom entries");
    };
    assert_eq!(first.guid.as_deref(), Some("urn:local:episode:1"));
    assert_eq!(first.title, "First Atom");
    assert_eq!(first.description.as_deref(), Some("One & two Three"));
    assert_eq!(first.published_at, Some(1_700_000_000));
    assert_eq!(
        first.image,
        Some(server.url("/audio/episodes/episode-small.jpg"))
    );
    assert_eq!(
        first.enclosure.as_ref().unwrap().url,
        server.url("/audio/episodes/one.mp3")
    );
    assert_eq!(first.enclosure.as_ref().unwrap().length, Some(999));
    assert_eq!(second.description.as_deref(), Some("Literal <title>"));
    assert_eq!(second.published_at, Some(1_700_000_000));
    assert_eq!(second.enclosure, None);
}

#[tokio::test]
async fn rejects_oversize_feeds_with_and_without_content_length() {
    let server = Server::start(Router::new().route("/length", get(|| async { RSS })).route(
        "/chunked",
        get(|| async {
            Body::from_stream(stream::iter([
                Ok::<_, Infallible>("<rss><"),
                Ok("channel>"),
                Ok("</channel></rss>"),
            ]))
        }),
    ))
    .await;
    let client = PodcastClient::with_base_url(server.url("/"))
        .unwrap()
        .with_feed_size_limit(12);
    for path in ["/length", "/chunked"] {
        assert!(
            client
                .fetch_feed(&server.url(path))
                .await
                .unwrap_err()
                .to_string()
                .contains("exceeds 12 bytes")
        );
    }
}

#[test]
fn rejects_malformed_or_unsupported_feed_xml() {
    let base = reqwest::Url::parse("http://127.0.0.1/feeds/test").unwrap();
    for xml in ["<rss>", "<rss/>", "<not-a-feed/>", "<feed><entry/></feed>"] {
        assert!(parse_feed(xml, &base).is_err());
    }
}

#[tokio::test]
async fn searches_itunes_with_encoded_query_and_selects_usable_results() {
    let server = Server::start(Router::new().route("/apple/search", get(itunes_search))).await;
    let client = PodcastClient::with_base_url(server.url("/apple/")).unwrap();
    let results = client.search("Film & 音楽", 3).await.unwrap();
    let [first, second] = results.as_slice() else {
        panic!("expected two results with valid feed URLs");
    };
    assert_eq!(first.name, "Film & Music");
    assert_eq!(first.artist.as_deref(), Some("Team"));
    assert_eq!(first.artwork, Some(server.url("/art/large.jpg")));
    assert_eq!(first.feed_url, server.url("/feeds/film.rss"));
    assert_eq!(second.name, "Minimal");
    assert_eq!(second.artwork, None);
    assert_eq!(second.artist, None);
    assert!(client.search("Film", 0).await.is_err());
}

async fn itunes_search(
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    check_user_agent(&headers);
    assert_eq!(query["media"], "podcast");
    assert_eq!(query["term"], "Film & 音楽");
    assert_eq!(query["limit"], "3");
    let base = format!("http://{}", headers[header::HOST].to_str().unwrap());
    Json(json!({
        "resultCount": 3,
        "results": [
            {
                "collectionName": "Film & Music",
                "artistName": "Team",
                "artworkUrl100": format!("{base}/art/small.jpg"),
                "artworkUrl600": format!("{base}/art/large.jpg"),
                "feedUrl": format!("{base}/feeds/film.rss")
            },
            {"trackName": "Minimal", "feedUrl": format!("{base}/feeds/minimal.atom")},
            {"collectionName": "Missing feed"}
        ]
    }))
}

#[tokio::test]
async fn queries_radio_browser_and_reports_station_clicks() {
    let server = Server::start(
        Router::new()
            .route("/radio/json/stations/search", get(radio_search))
            .route("/radio/json/stations/topvote/{limit}", get(radio_top))
            .route("/radio/json/stations/topclick/{limit}", get(radio_top))
            .route("/radio/json/url/{station}", get(radio_click)),
    )
    .await;
    let client = RadioClient::with_base_url(server.url("/radio")).unwrap();
    let stations = client
        .search(StationSearch {
            name: Some("Radio & 音"),
            tag: Some("jazz & blues"),
            country_code: Some("my"),
            limit: Some(2),
        })
        .await
        .unwrap();
    let [first, second] = stations.as_slice() else {
        panic!("expected two stations");
    };
    assert_eq!(first.station_uuid, "station-1");
    assert_eq!(first.name, "Fictional FM");
    assert_eq!(first.url_resolved, server.url("/streams/one.m3u8").as_str());
    assert_eq!(first.homepage.as_deref(), Some(server.url("/").as_str()));
    assert_eq!(
        first.favicon.as_deref(),
        Some(server.url("/favicon.png").as_str())
    );
    assert_eq!(first.tags, ["jazz", "blues"]);
    assert_eq!(first.country_code.as_deref(), Some("MY"));
    assert_eq!(first.codec.as_deref(), Some("AAC"));
    assert_eq!(first.bitrate, 96);
    assert!(first.hls);
    assert_eq!(second.homepage, None);
    assert_eq!(second.codec, None);
    assert!(!second.hls);
    assert_eq!(client.top_voted(2).await.unwrap(), stations);
    assert_eq!(client.top_clicked(2).await.unwrap(), stations);
    client.count_click(&first.station_uuid).await.unwrap();
    let error = client.count_click("missing/station").await.unwrap_err();
    assert!(error.to_string().contains("no such station"));
}

async fn radio_search(
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    assert_eq!(query["name"], "Radio & 音");
    assert_eq!(query["tag"], "jazz & blues");
    assert_eq!(query["countrycode"], "MY");
    assert_eq!(query["limit"], "2");
    stations(&headers)
}

async fn radio_top(headers: HeaderMap, Path(limit): Path<u32>) -> Json<Value> {
    assert_eq!(limit, 2);
    stations(&headers)
}

async fn radio_click(headers: HeaderMap, Path(station): Path<String>) -> Json<Value> {
    check_user_agent(&headers);
    match station.as_str() {
        "station-1" => Json(json!({"ok": true, "stationuuid": station})),
        "missing/station" => Json(json!({"ok": false, "message": "no such station"})),
        _ => panic!("unexpected radio click {station}"),
    }
}

fn stations(headers: &HeaderMap) -> Json<Value> {
    check_user_agent(headers);
    let base = format!("http://{}", headers[header::HOST].to_str().unwrap());
    Json(json!([
        {
            "stationuuid": "station-1",
            "name": "Fictional FM",
            "url_resolved": format!("{base}/streams/one.m3u8"),
            "homepage": format!("{base}/"),
            "favicon": format!("{base}/favicon.png"),
            "tags": " jazz,blues,, ",
            "countrycode": "MY",
            "codec": "AAC",
            "bitrate": 96,
            "hls": 1
        },
        {
            "stationuuid": "station-2",
            "name": "Minimal FM",
            "url_resolved": format!("{base}/streams/two"),
            "tags": null
        }
    ]))
}

fn check_user_agent(headers: &HeaderMap) {
    assert_eq!(
        headers[header::USER_AGENT],
        concat!("Flick/", env!("CARGO_PKG_VERSION"))
    );
}
