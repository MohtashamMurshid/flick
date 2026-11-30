use super::*;

fn parse_in_folder(extension: &str, bytes: &[u8]) -> Playlist {
    parse(&Path::new("mixes").join(format!("set.{extension}")), bytes).unwrap()
}

fn file(path: impl Into<PathBuf>) -> Location {
    Location::File(path.into())
}

fn url(text: &str) -> Location {
    Location::Url(text.to_owned())
}

#[test]
fn recognizes_extensions_and_content_headers() {
    for extension in EXTENSIONS {
        assert!(
            Format::from_path(Path::new(&format!(
                "mix.{}",
                extension.to_ascii_uppercase()
            )))
            .is_some()
        );
    }
    assert_eq!(Format::from_path(Path::new("mix.mp4")), None);

    let m3u = parse(Path::new("set.pls"), b"#EXTM3U\nsong.mp3").unwrap();
    assert_eq!(m3u.entries[0].location, file("song.mp3"));
    let pls = parse(Path::new("set.xspf"), b"[playlist]\nFile1=song.wav").unwrap();
    assert_eq!(pls.entries[0].location, file("song.wav"));
    let asx = parse(
        Path::new("list"),
        b"<AsX><Entry><Ref href='song.wav'/></Entry></AsX>",
    )
    .unwrap();
    assert_eq!(asx.entries[0].location, file("song.wav"));
    assert!(parse(Path::new("mix.ogg"), b"OggS").is_err());
}

#[test]
fn m3u8_handles_bom_crlf_metadata_and_paths() {
    let playlist = parse_in_folder(
        "m3u8",
        b"\xef\xbb\xbf#EXTM3U\r\n#PLAYLIST:Summer\r\n\r\n#EXTINF:12.5,Ada - First, live\r\n# comment\r\nMusic\\First.mp3\r\nC:\\Library\\Title.mp4\r\n#EXTINF:-1,Radio\r\nhttps://example.test/radio?s=a%20b&x=1#now\r\nfile://localhost/D:/a%20b%23c.ogg\r\n",
    );
    assert_eq!(playlist.title.as_deref(), Some("Summer"));
    assert_eq!(playlist.entries.len(), 4);
    assert_eq!(
        playlist.entries[0],
        Entry {
            title: Some("First, live".into()),
            artist: Some("Ada".into()),
            duration: Some(12.5),
            ..Entry::new(file(Path::new("mixes").join("Music").join("First.mp3")))
        }
    );
    assert_eq!(
        playlist.entries[1],
        Entry::new(file("C:/Library/Title.mp4"))
    );
    assert_eq!(
        playlist.entries[2],
        Entry {
            title: Some("Radio".into()),
            ..Entry::new(url("https://example.test/radio?s=a%20b&x=1#now"))
        }
    );
    assert_eq!(playlist.entries[3].location, file("D:/a b#c.ogg"));
}

#[test]
fn legacy_m3u_prefers_utf8_and_accepts_windows_1252() {
    let utf8 = parse_in_folder("m3u", "Café.flac".as_bytes());
    let windows_1252 =
        parse_in_folder("m3u", b"#EXTM3U\n#EXTINF:0,Caf\xe9 \x96 live\nCaf\xe9.flac");
    assert_eq!(
        windows_1252.entries[0].title.as_deref(),
        Some("Café – live")
    );
    assert_eq!(windows_1252.entries[0].duration, Some(0.0));
    assert_eq!(windows_1252.entries[0].location, utf8.entries[0].location);
    assert!(parse(Path::new("mix.m3u8"), b"Caf\xe9.flac").is_err());
}

#[test]
fn keeps_remote_urls_and_leaves_absolute_paths_unbased() {
    let text = [
        "http",
        "https",
        "rtsp",
        "rtmp",
        "mms",
        "udp",
        "rtp",
        "srt",
        "ftp",
        "smb",
        "x",
        "custom+live.v2",
    ]
    .map(|scheme| format!("{scheme}://example.test:5830/a?x=1&y=%23"))
    .join("\n");
    let playlist = parse_in_folder("m3u", text.as_bytes());
    assert_eq!(
        playlist
            .entries
            .into_iter()
            .map(|entry| entry.location)
            .collect::<Vec<_>>(),
        text.lines().map(url).collect::<Vec<_>>()
    );

    let dir = tempfile::tempdir().unwrap();
    let absolute = dir.path().join("outside.wav");
    let playlist = parse_in_folder("m3u", absolute.to_str().unwrap().as_bytes());
    assert_eq!(playlist.entries[0].location, file(absolute));
}

#[test]
fn pls_uses_numbering_and_skips_incomplete_entries() {
    let playlist = parse_in_folder(
        "pls",
        b"\xef\xbb\xbf[PlAyLiSt]\r\nTitle3=Local\r\nFile3=../music/local.ogg\r\nLength3=17\r\nfIlE1=rtsp://example.test/s?one=1&two=2\r\nLength1=-1\r\nFile0=ignored\r\nTitle2=missing location\r\nFile7=\r\nFile100=last.wav\r\nNumberOfEntries=2\r\nVersion=2",
    );
    assert_eq!(playlist.entries.len(), 3);
    assert_eq!(
        playlist.entries[0],
        Entry::new(url("rtsp://example.test/s?one=1&two=2"))
    );
    assert_eq!(
        playlist.entries[1],
        Entry {
            title: Some("Local".into()),
            duration: Some(17.0),
            ..Entry::new(file("mixes/../music/local.ogg"))
        }
    );
    assert_eq!(playlist.entries[2].location, file("mixes/last.wav"));
}

#[test]
fn xspf_decodes_entities_file_urls_and_relative_references() {
    let playlist = parse_in_folder(
        "xspf",
        br#"<?xml version="1.0"?>
<x:playlist xmlns:x="http://xspf.org/ns/0/">
  <x:title>Jazz &amp; <![CDATA[<Blues>]]></x:title>
  <x:trackList>
    <x:track><x:location>file:///C:/Sound%20%26%20Vision%23.flac</x:location>
      <x:title>Live &quot;Mix&quot;</x:title><x:creator>A &amp; B</x:creator><x:duration>10512</x:duration></x:track>
    <x:track><x:location>https://example.test/live?a=1&amp;b=2</x:location></x:track>
    <x:track><x:location>relative%20path%2B%25.wav</x:location><x:duration>-1</x:duration></x:track>
    <x:track><x:title>missing location</x:title></x:track>
  </x:trackList>
</x:playlist>"#,
    );
    assert_eq!(playlist.title.as_deref(), Some("Jazz & <Blues>"));
    assert_eq!(playlist.entries.len(), 3);
    assert_eq!(
        playlist.entries[0],
        Entry {
            title: Some("Live \"Mix\"".into()),
            artist: Some("A & B".into()),
            duration: Some(10.512),
            ..Entry::new(file("C:/Sound & Vision#.flac"))
        }
    );
    assert_eq!(
        playlist.entries[1],
        Entry::new(url("https://example.test/live?a=1&b=2"))
    );
    assert_eq!(
        playlist.entries[2],
        Entry::new(file("mixes/relative path+%.wav"))
    );
}

#[test]
fn asx_and_wpl_handle_mixed_case_entities_and_missing_locations() {
    let asx = parse_in_folder(
        "asx",
        br#"<aSx version="3.0"><titLE>Mix &amp; More</titLE>
          <ENTRY><TITLE>Stream</TITLE><reF/><REF HRef="mms://example.test/live?a=1&amp;b=2"/></ENTRY>
          <EnTrY><ref href="file://server/share/My%20Mix.wma"/></EnTrY>
          <ENTRY><title>Skip</title></ENTRY></aSx>"#,
    );
    assert_eq!(asx.title.as_deref(), Some("Mix & More"));
    assert_eq!(
        asx.entries,
        [
            Entry {
                title: Some("Stream".into()),
                ..Entry::new(url("mms://example.test/live?a=1&b=2"))
            },
            Entry::new(file("//server/share/My Mix.wma")),
        ]
    );

    let wpl = r#"<?wpl version="1.0"?>
<smil><head><title>Local &amp; Remote</title></head>
<body><seq><media src="Library\One &amp; Two.mp3"/><media src="smb://media/three.mp3"/><media/></seq></body></smil>"#;
    let utf16le: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain(wpl.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    let wpl = parse_in_folder("wpl", &utf16le);
    assert_eq!(wpl.title.as_deref(), Some("Local & Remote"));
    assert_eq!(
        wpl.entries,
        [
            Entry::new(file("mixes/Library/One & Two.mp3")),
            Entry::new(url("smb://media/three.mp3"))
        ]
    );
}

#[test]
fn cue_tracks_use_index_01_and_stop_at_file_boundaries() {
    let cue = parse_in_folder(
        "unknown",
        br#"REM DATE 2007
PERFORMER "Album Artist"
TITLE "Two Discs"
FILE "First side.flac" WAVE
  TRACK 01 AUDIO
    TITLE "Intro"
    INDEX 00 00:00:00
    INDEX 01 00:02:10
  TRACK 02 AUDIO
    PERFORMER "Guest"
    INDEX 00 01:00:00
    INDEX 01 01:03:25
  TRACK 03 MODE1/2352
    INDEX 01 03:00:00
FILE "Second side.flac" WAVE
  TRACK 04 AUDIO
    INDEX 00 00:00:00
    INDEX 01 00:00:00
  TRACK 05 AUDIO
    INDEX 01 00:20:75
  TRACK 06 AUDIO
    PREGAP 00:02:00
    INDEX 01 00:21:00
FILE "Third side.flac" WAVE
  TRACK 07 AUDIO
    INDEX 01 00:15:00"#,
    );
    assert_eq!(cue.title.as_deref(), Some("Two Discs"));
    assert_eq!(cue.entries.len(), 5);
    let first = &cue.entries[0];
    assert_eq!(first.location, file("mixes/First side.flac"));
    assert_eq!(first.title.as_deref(), Some("Intro"));
    assert_eq!(first.artist.as_deref(), Some("Album Artist"));
    let start = 2.0 + 10.0 / 75.0;
    let end = 63.0 + 25.0 / 75.0;
    assert_eq!(first.start, Some(start));
    assert_eq!(first.end, Some(end));
    assert_eq!(first.duration, Some(end - start));
    assert_eq!(cue.entries[1].artist.as_deref(), Some("Guest"));
    assert_eq!(cue.entries[1].end, Some(180.0));
    assert_eq!(cue.entries[2].location, file("mixes/Second side.flac"));
    assert_eq!(cue.entries[2].start, Some(0.0));
    assert_eq!(cue.entries[2].end, Some(21.0));
    assert_eq!(cue.entries[3].end, None);
    assert_eq!(cue.entries[4].location, file("mixes/Third side.flac"));
    assert_eq!(cue.entries[4].end, None);
}

#[test]
fn malformed_playlist_values_are_errors_or_missing_fields() {
    assert!(parse(Path::new("broken.xspf"), b"<playlist>").is_err());
    assert!(
        parse(
            Path::new("broken.asx"),
            b"<!DOCTYPE asx [<!ENTITY e 'x'>]><asx>&e;</asx>"
        )
        .is_err()
    );
    assert!(parse(Path::new("broken.m3u"), b"file:///z%00.wav").is_err());
    assert!(parse(Path::new("broken.m3u"), b"file://host").is_err());
    assert!(parse(Path::new("broken.wpl"), b"\xff\xfe<").is_err());
    let playlist = parse_in_folder(
        "m3u",
        b"#EXTINF:NaN,Label\nfile.wav\n#EXTINF:inf,\nother.wav\n#EXTINF:999,Trailing",
    );
    assert_eq!(playlist.entries.len(), 2);
    assert_eq!(playlist.entries[0].title.as_deref(), Some("Label"));
    assert!(
        playlist
            .entries
            .iter()
            .all(|entry| entry.duration.is_none())
    );
}

#[test]
fn m3u8_and_pls_export_relative_paths_and_metadata() {
    let listing = Path::new("library/playlists/mix.m3u8");
    let folder = listing.parent().unwrap();
    let playlist = Playlist {
        title: Some("Mix\nLive".into()),
        entries: vec![
            Entry {
                title: Some("A".into()),
                artist: Some("B".into()),
                duration: Some(23.75),
                ..Entry::new(file("library/music/A.flac"))
            },
            Entry {
                artist: Some("Artist only".into()),
                ..Entry::new(file("library/playlists/#single.flac"))
            },
            Entry::new(url("srt://example.test/live?a=1&b=2")),
        ],
    };
    let m3u = write_m3u8(&playlist, Some(folder));
    assert!(
        m3u.contains(
            &Path::new("../music/A.flac")
                .to_string_lossy()
                .replace('/', std::path::MAIN_SEPARATOR_STR)
        )
    );
    assert!(m3u.contains("./#single.flac"));
    let m3u = parse(listing, m3u.as_bytes()).unwrap();
    assert_eq!(m3u.title.as_deref(), Some("Mix Live"));
    assert_eq!(
        m3u.entries[0].location,
        file(folder.join("../music/A.flac"))
    );
    assert_eq!(m3u.entries[0].artist.as_deref(), Some("B"));
    assert_eq!(m3u.entries[0].duration, Some(23.75));
    assert_eq!(m3u.entries[1].artist.as_deref(), Some("Artist only"));
    assert_eq!(m3u.entries[1].title, None);
    assert_eq!(m3u.entries[1].location, playlist.entries[1].location);
    assert_eq!(m3u.entries[2], playlist.entries[2]);

    let pls = write_pls(&playlist, Some(folder));
    assert!(pls.contains("NumberOfEntries=3\nVersion=2\n"));
    let pls = parse(&listing.with_extension("pls"), pls.as_bytes()).unwrap();
    assert_eq!(pls.entries[0].title.as_deref(), Some("A"));
    assert_eq!(pls.entries[0].duration, Some(24.0));
    assert_eq!(pls.entries[1].location, playlist.entries[1].location);
    assert_eq!(pls.entries[2], playlist.entries[2]);
}

#[test]
fn xspf_round_trips_absolute_and_relative_files_and_xml_characters() {
    let dir = tempfile::tempdir().unwrap();
    let absolute = dir.path().join("Song #1 + 100% é.flac");
    let playlist = Playlist {
        title: Some("<Favorite> & \"Best\" 'Hits'".into()),
        entries: vec![
            Entry {
                title: Some("Song #1".into()),
                artist: Some("A & B".into()),
                duration: Some(24.001),
                ..Entry::new(file(absolute))
            },
            Entry::new(url("https://example.test/a?x=1&y=2")),
            Entry::new(file("D:/Other + song.wav")),
        ],
    };
    let listing = dir.path().join("mix.xspf");
    let xspf = write_xspf(&playlist, None);
    assert!(xspf.contains("file:///"));
    assert!(xspf.contains("Song%20%231%20%2B%20100%25%20%C3%A9.flac"));
    assert!(xspf.contains("file:///D:/Other%20%2B%20song.wav"));
    assert!(xspf.contains("&lt;Favorite&gt; &amp; &quot;Best&quot; &apos;Hits&apos;"));
    assert_eq!(parse(&listing, xspf.as_bytes()).unwrap(), playlist);

    let xspf = write_xspf(&playlist, Some(dir.path()));
    assert!(xspf.contains("<location>Song%20%231%20%2B%20100%25%20%C3%A9.flac</location>"));
    assert_eq!(parse(&listing, xspf.as_bytes()).unwrap(), playlist);
}

#[test]
fn windows_drive_and_share_paths_use_portable_file_urls() {
    let parsed = parse_in_folder(
        "m3u",
        b"file:///C%3A/Music/one.wav\nfile://D:/Music/two.wav",
    );
    assert_eq!(parsed.entries[0].location, file("C:/Music/one.wav"));
    assert_eq!(parsed.entries[1].location, file("D:/Music/two.wav"));

    let playlist = Playlist {
        title: None,
        entries: vec![
            Entry::new(file(r"\\?\C:\Music\one.wav")),
            Entry::new(file(r"\\?\UNC\server\share\Music\two.wav")),
        ],
    };
    let xspf = write_xspf(&playlist, None);
    assert!(xspf.contains("file:///C:/Music/one.wav"));
    assert!(xspf.contains("file://server/share/Music/two.wav"));
    let parsed = parse_in_folder("xspf", xspf.as_bytes());
    assert_eq!(parsed.entries[0].location, file("C:/Music/one.wav"));
    assert_eq!(
        parsed.entries[1].location,
        file("//server/share/Music/two.wav")
    );
}

#[cfg(unix)]
#[test]
fn xspf_round_trips_non_utf8_paths() {
    use std::os::unix::ffi::OsStringExt;

    let path = Path::new("/music").join(std::ffi::OsString::from_vec(b"raw\xff.wav".to_vec()));
    let playlist = Playlist {
        title: None,
        entries: vec![Entry::new(file(path))],
    };
    let xspf = write_xspf(&playlist, None);
    assert!(xspf.contains("file:///music/raw%FF.wav"));
    assert_eq!(
        parse(Path::new("mix.xspf"), xspf.as_bytes()).unwrap(),
        playlist
    );
}
