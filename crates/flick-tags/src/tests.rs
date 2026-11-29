use std::path::PathBuf;

use super::*;

fn wav() -> Vec<u8> {
    const RATE: u32 = 8_000;
    const DATA_LEN: u32 = 1_600; // 100 ms of 16-bit mono PCM
    let mut bytes = Vec::new();
    bytes.extend(b"RIFF");
    bytes.extend((36 + DATA_LEN).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16_u32.to_le_bytes());
    bytes.extend(1_u16.to_le_bytes()); // PCM
    bytes.extend(1_u16.to_le_bytes()); // channels
    bytes.extend(RATE.to_le_bytes());
    bytes.extend((RATE * 2).to_le_bytes());
    bytes.extend(2_u16.to_le_bytes()); // block alignment
    bytes.extend(16_u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(DATA_LEN.to_le_bytes());
    bytes.resize(bytes.len() + DATA_LEN as usize, 0);
    bytes
}

fn flac() -> Vec<u8> {
    // One 16-sample, 16-bit mono frame with a constant zero subframe and
    // precomputed FLAC header and frame CRCs.
    const FRAME: [u8; 12] = [0xff, 0xf8, 0x60, 0x08, 0, 0x0f, 0x96, 0, 0, 0, 0xae, 0x85];
    let mut bytes = b"fLaC\x80\x00\x00\x22".to_vec(); // last block, 34-byte STREAMINFO
    bytes.extend(16_u16.to_be_bytes()); // minimum block size
    bytes.extend(16_u16.to_be_bytes()); // maximum block size
    bytes.extend([0, 0, 12, 0, 0, 12]); // minimum and maximum frame sizes
    bytes.extend(((8_000_u64 << 44) | (15 << 36) | 16).to_be_bytes());
    bytes.extend([0; 16]); // unset MD5
    bytes.extend(FRAME);
    bytes
}

fn mp3() -> Vec<u8> {
    // Four 417-byte MPEG-1 Layer III frames at 128 kbps and 44.1 kHz.
    // Zero side information gives empty granules and therefore silence.
    let mut frame = [0; 417];
    frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0]);
    frame.repeat(4)
}

fn png() -> Cover {
    // A red 1x1 PNG with an eight-bit RGB sample and valid chunk CRCs.
    let bytes = vec![
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8,
        0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92, 0xef, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    Cover {
        mime: "image/png".into(),
        bytes,
    }
}

#[test]
fn recognizes_audio_extensions_case_insensitively() {
    for extension in AUDIO_EXTENSIONS {
        assert!(is_audio(Path::new(&format!(
            "song.{}",
            extension.to_ascii_uppercase()
        ))));
    }
    assert!(is_audio(Path::new("unsupported-by-lofty.wma")));
    assert!(!is_audio(Path::new("movie.mp4")));
    assert!(!is_audio(Path::new("no-extension")));
}

fn set_every_field() -> TagEdits {
    TagEdits {
        title: Some(Some("Café".into())),
        artist: Some(Some("Guest".into())),
        album: Some(Some("Album".into())),
        album_artist: Some(Some("Band".into())),
        year: Some(Some(2016)),
        genre: Some(Some("Jazz".into())),
        track: Some(Some(3)),
        track_total: Some(Some(12)),
        disc: Some(Some(1)),
        disc_total: Some(Some(2)),
        comment: Some(Some("Recorded live".into())),
        cover: Some(Some(png())),
    }
}

fn assert_edits_applied(tags: &Tags) {
    assert_eq!(tags.title.as_deref(), Some("Café"));
    assert_eq!(tags.artist.as_deref(), Some("Guest"));
    assert_eq!(tags.album.as_deref(), Some("Album"));
    assert_eq!(tags.album_artist.as_deref(), Some("Band"));
    assert_eq!(tags.year, Some(2016));
    assert_eq!(tags.genre.as_deref(), Some("Jazz"));
    assert_eq!(tags.track_number, Some(3));
    assert_eq!(tags.track_total, Some(12));
    assert_eq!(tags.disc_number, Some(1));
    assert_eq!(tags.disc_total, Some(2));
    assert_eq!(tags.comment.as_deref(), Some("Recorded live"));
    assert_eq!(tags.cover, Some(png()));
}

#[test]
fn wav_tags_round_trip_and_clear_without_changing_audio_or_other_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("silence.wav");
    let original = wav();
    fs::write(&path, &original).unwrap();

    let mut seed = Tag::new(TagType::Id3v2);
    assert!(seed.insert_text(ItemKey::Composer, "A Composer".into()));
    seed.save_to_path(&path, WriteOptions::default()).unwrap();
    write(&path, &set_every_field()).unwrap();
    let tags = read(&path).unwrap();
    assert_edits_applied(&tags);
    assert_eq!(tags.composer.as_deref(), Some("A Composer"));
    assert_eq!(tags.duration, Duration::from_millis(100));
    assert_eq!(tags.bitrate, Some(128));
    assert_eq!(tags.sample_rate, Some(8_000));
    assert_eq!(tags.channels, Some(1));
    assert_eq!(tags.bit_depth, Some(16));
    let output = fs::read(&path).unwrap();
    assert!(
        output
            .windows(original.len() - 12)
            .any(|chunk| chunk == &original[12..])
    );

    write(
        &path,
        &TagEdits {
            title: Some(None),
            artist: Some(None),
            album: Some(None),
            album_artist: Some(None),
            year: Some(None),
            genre: Some(None),
            track: Some(None),
            track_total: None,
            disc: Some(None),
            disc_total: Some(None),
            comment: Some(None),
            cover: Some(None),
        },
    )
    .unwrap();
    let cleared = read(&path).unwrap();
    assert_eq!(
        cleared,
        Tags {
            composer: Some("A Composer".into()),
            track_total: Some(12),
            duration: tags.duration,
            bitrate: tags.bitrate,
            sample_rate: tags.sample_rate,
            channels: tags.channels,
            bit_depth: tags.bit_depth,
            ..Tags::default()
        }
    );
}

#[test]
fn flac_and_mp3_round_trip_tags_without_decoding() {
    let dir = tempfile::tempdir().unwrap();
    for (extension, bytes, rate, channels) in
        [("flac", flac(), 8_000, 1), ("mp3", mp3(), 44_100, 2)]
    {
        let path = dir.path().join(format!("silence.{extension}"));
        fs::write(&path, &bytes).unwrap();
        let initial = read(&path).unwrap();
        assert!(initial.duration > Duration::ZERO);
        assert_eq!(initial.sample_rate, Some(rate));
        assert_eq!(initial.channels, Some(channels));
        assert_eq!(initial.title, None);

        write(&path, &set_every_field()).unwrap();
        let tags = read(&path).unwrap();
        assert_edits_applied(&tags);
        assert_eq!(tags.duration, initial.duration);
        assert_eq!(tags.sample_rate, initial.sample_rate);
        assert_eq!(tags.channels, initial.channels);
        assert!(fs::read(&path).unwrap().ends_with(if extension == "flac" {
            &bytes[42..]
        } else {
            &bytes
        }));
    }
}

#[test]
fn reads_legacy_tags_and_clears_fields_from_both_tag_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("info.wav");
    fs::write(&path, wav()).unwrap();
    let mut info = Tag::new(TagType::RiffInfo);
    assert!(info.insert_text(ItemKey::TrackTitle, "Legacy title".into()));
    assert!(info.insert_text(ItemKey::TrackArtist, "Legacy artist".into()));
    info.save_to_path(&path, WriteOptions::default()).unwrap();
    assert_eq!(read(&path).unwrap().title.as_deref(), Some("Legacy title"));

    write(
        &path,
        &TagEdits {
            title: Some(Some("Primary title".into())),
            ..TagEdits::default()
        },
    )
    .unwrap();
    let tags = read(&path).unwrap();
    assert_eq!(tags.title.as_deref(), Some("Primary title"));
    assert_eq!(tags.artist.as_deref(), Some("Legacy artist"));

    write(
        &path,
        &TagEdits {
            title: Some(None),
            ..TagEdits::default()
        },
    )
    .unwrap();
    let tags = read(&path).unwrap();
    assert_eq!(tags.title, None);
    assert_eq!(tags.artist.as_deref(), Some("Legacy artist"));
}

#[test]
fn cover_edits_preserve_non_cover_pictures() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pictures.wav");
    fs::write(&path, wav()).unwrap();
    let mut seed = Tag::new(TagType::Id3v2);
    let cover = png();
    let mut other = Picture::from_reader(&mut cover.bytes.as_slice()).unwrap();
    other.set_pic_type(PictureType::CoverBack);
    seed.push_picture(other);
    seed.save_to_path(&path, WriteOptions::default()).unwrap();
    assert_eq!(read(&path).unwrap().cover, Some(cover.clone()));

    write(
        &path,
        &TagEdits {
            cover: Some(Some(cover.clone())),
            ..TagEdits::default()
        },
    )
    .unwrap();
    let file = File::open(&path).unwrap();
    let tagged = Probe::new(file).guess_file_type().unwrap().read().unwrap();
    assert_eq!(tagged.primary_tag().unwrap().pictures().len(), 2);
    assert_eq!(
        preferred_picture(&tagged).unwrap().2.pic_type(),
        PictureType::CoverFront
    );

    write(
        &path,
        &TagEdits {
            cover: Some(None),
            ..TagEdits::default()
        },
    )
    .unwrap();
    let file = File::open(&path).unwrap();
    let tagged = Probe::new(file).guess_file_type().unwrap().read().unwrap();
    assert_eq!(tagged.primary_tag().unwrap().pictures().len(), 1);
    assert_eq!(
        preferred_picture(&tagged).unwrap().2.pic_type(),
        PictureType::CoverBack
    );
}

#[test]
fn failed_edit_leaves_source_and_directory_intact() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("original.wav");
    fs::write(&path, wav()).unwrap();
    write(&path, &set_every_field()).unwrap();
    let original = fs::read(&path).unwrap();
    let edit = TagEdits {
        title: Some(Some("Changed".into())),
        cover: Some(Some(Cover {
            mime: "image/png".into(),
            bytes: b"not a PNG".to_vec(),
        })),
        ..TagEdits::default()
    };
    assert!(write(&path, &edit).is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    assert_edits_applied(&read(&path).unwrap());
}

#[test]
fn malformed_audio_and_unsupported_files_return_errors() {
    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in [
        ("broken.wav", &b"RIFF\xff\xff\xff\xffWAVE"[..]),
        ("unsupported.wma", b"Unsupported"),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, bytes).unwrap();
        assert!(read(&path).is_err());
        assert!(write(&path, &set_every_field()).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}

#[cfg(unix)]
#[test]
fn editing_through_a_symlink_preserves_the_link_and_file_mode() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("song.wav");
    let link = dir.path().join("link.wav");
    fs::write(&path, wav()).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    symlink(&path, &link).unwrap();
    write(&link, &set_every_field()).unwrap();
    assert!(link.symlink_metadata().unwrap().is_symlink());
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o640);
    assert_edits_applied(&read(&path).unwrap());
}

#[test]
fn concurrent_edits_keep_both_field_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("song.wav");
    fs::write(&path, wav()).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            write(
                &path,
                &TagEdits {
                    title: Some(Some("Title".into())),
                    ..TagEdits::default()
                },
            )
            .unwrap();
        });
        scope.spawn(|| {
            write(
                &path,
                &TagEdits {
                    album: Some(Some("Album".into())),
                    ..TagEdits::default()
                },
            )
            .unwrap();
        });
    });
    let tags = read(&path).unwrap();
    assert_eq!(tags.title.as_deref(), Some("Title"));
    assert_eq!(tags.album.as_deref(), Some("Album"));
}

#[test]
fn groups_by_album_credit_and_sorts_by_disc_track_and_filename() {
    let compilation = |disc_number, track_number| Tags {
        album: Some("Compilation".into()),
        artist: Some("Guest".into()),
        album_artist: Some("Various".into()),
        disc_number,
        track_number,
        ..Tags::default()
    };
    let mut other = compilation(Some(1), Some(1));
    other.cover = Some(png());
    let albums = group_albums([
        (
            PathBuf::from("library/d2a.flac"),
            compilation(Some(2), Some(1)),
        ),
        (
            PathBuf::from("library/d1z.flac"),
            compilation(Some(1), Some(2)),
        ),
        (PathBuf::from("library/d1b.flac"), other),
        (
            PathBuf::from("library/d1a.flac"),
            compilation(None, Some(1)),
        ),
        (
            PathBuf::from("library/d1u.flac"),
            compilation(Some(1), None),
        ),
        (
            PathBuf::from("library/solo.flac"),
            Tags {
                album: Some("Compilation".into()),
                artist: Some("Guest".into()),
                ..Tags::default()
            },
        ),
        (
            PathBuf::from("untagged/Folder Album/File Title.wav"),
            Tags::default(),
        ),
    ]);
    assert_eq!(albums.len(), 3);
    assert_eq!(albums[0].title, "Folder Album");
    assert_eq!(albums[0].artist, None);
    assert_eq!(albums[0].tracks[0].title, "File Title");
    assert_eq!(artists(&albums), ["Guest", "Various"]);
    let album = albums_by_artist(&albums, "Various").next().unwrap();
    assert_eq!(album.title, "Compilation");
    assert_eq!(album.cover, Some(png()));
    assert_eq!(
        album
            .tracks
            .iter()
            .map(|track| track.title.as_str())
            .collect::<Vec<_>>(),
        ["d1a", "d1b", "d1z", "d1u", "d2a"]
    );
}

#[test]
#[ignore = "requires ffmpeg to generate AAC audio and MPEG-4 video"]
fn mp4_family_reads_and_writes_tags_with_or_without_audio() {
    use std::process::Command;

    fn stream_hash(path: &Path) -> Vec<u8> {
        let output = Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin", "-i"])
            .arg(path)
            .args([
                "-map",
                "0:V?",
                "-map",
                "0:a?",
                "-c",
                "copy",
                "-f",
                "streamhash",
                "-",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!output.stdout.is_empty());
        output.stdout
    }

    let dir = tempfile::tempdir().unwrap();
    for (name, audio, video, format) in [
        ("silence.m4a", true, false, "mp4"),
        ("clip.mp4", true, true, "mp4"),
        ("clip.m4v", false, true, "mp4"),
        ("clip.mov", false, true, "mov"),
    ] {
        let path = dir.path().join(name);
        let mut ffmpeg = Command::new("ffmpeg");
        ffmpeg.args(["-v", "error", "-nostdin"]);
        if video {
            ffmpeg.args(["-f", "lavfi", "-i", "color=c=blue:s=32x32:r=10:d=0.3"]);
        }
        if audio {
            ffmpeg.args(["-f", "lavfi", "-i", "anullsrc=r=8000:cl=mono:d=0.3"]);
        }
        if video {
            ffmpeg.args(["-c:v", "mpeg4"]);
        }
        if audio {
            ffmpeg.args(["-c:a", "aac"]);
        }
        let output = ffmpeg
            .args([
                "-movflags",
                "+faststart",
                "-metadata",
                "title=Original title",
                "-f",
                format,
            ])
            .arg(&path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let original_streams = stream_hash(&path);
        if format == "mov" {
            // FFmpeg writes MOV titles in a legacy QuickTime atom. Lofty
            // reads the iTunes-style ilst metadata it writes to MOV.
            let mut seed = Tag::new(TagType::Mp4Ilst);
            seed.set_title("Original title".into());
            seed.save_to_path(&path, WriteOptions::default()).unwrap();
        }
        let original = read(&path).unwrap();
        assert_eq!(original.title.as_deref(), Some("Original title"), "{name}");
        assert_eq!(original.sample_rate, audio.then_some(8_000), "{name}");
        assert_eq!(original.duration != Duration::ZERO, audio, "{name}");
        write(&path, &set_every_field()).unwrap();
        let updated = read(&path).unwrap();
        assert_edits_applied(&updated);
        assert_eq!(updated.duration, original.duration);
        assert_eq!(stream_hash(&path), original_streams, "{name}");

        write(
            &path,
            &TagEdits {
                track: Some(None),
                cover: Some(None),
                ..TagEdits::default()
            },
        )
        .unwrap();
        let cleared = read(&path).unwrap();
        assert_eq!(cleared.track_number, None);
        assert_eq!(cleared.track_total, Some(12));
        assert_eq!(cleared.cover, None);
        assert_eq!(stream_hash(&path), original_streams, "{name}");
        if format == "mov" {
            assert!(
                fs::read(&path)
                    .unwrap()
                    .windows(b"Original title".len())
                    .any(|bytes| bytes == b"Original title")
            );
        }
    }
}
