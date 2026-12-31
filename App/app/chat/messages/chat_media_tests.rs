use super::*;

#[test]
fn chat_media_expects_direct_https_with_known_path_extension()
 {
    let (url, format) = direct_https(
        "https://cdn.example.com/file.MP4?token=abc",
    )
    .unwrap();
    assert_eq!(format, Format::Mp4);
    assert_eq!(url.query(), Some("token=abc"));
    for input in [
        "http://cdn.example.com/file.mp4",
        "//cdn.example.com/file.mp4",
        "/file.mp4",
        "file:///home/user/file.mp4",
        "data:video/mp4,abc",
        "blob:https://example.com/a.mp4",
        "javascript:alert(1)//file.mp4",
        "https:///cdn.example.com/file.mp4",
        "https://cdn.example.com\\file.mp4",
        "https://@cdn.example.com/file.mp4",
        "https://name:pw@cdn.example.com/file.mp4",
        "https://cdn.example.com:8443/file.mp4",
        "https://cdn.example.com/file.mp4#t=10",
        "https://cdn.example.com/a\tb.mp4",
        "https://cdn.example.com/watch?file=movie.mp4",
        "https://cdn.example.com/file.m3u8",
        "https://cdn.example.com/file.mp4.html",
        "https://localhost/file.mp4",
        "https://127.1/file.mp4",
        "https://[::1]/file.mp4",
        "https://printer.local/file.mp4",
        "https://cdn.example.com./file.mp4",
        "https://%63dn.example.com/file.mp4",
        "https://cdn..example.com/file.mp4",
    ] {
        assert!(direct_https(input).is_none(), "{input}");
    }
}

#[test]
fn chat_media_only_collects_deduplicated_markdown_links() {
    let source = r#"
<a href="https://cdn.example.com/raw.mp4">raw</a>
<video src="https://cdn.example.com/html.mp4" controls></video>

![not a link](https://cdn.example.com/image.mp4)
`[code](https://cdn.example.com/code.mp4)`

```md
[example](https://cdn.example.com/example.mp4)
```

[video][ref] [duplicate](https://cdn.example.com/movie.mp4)
<https://cdn.example.com/sound.ogg>
[local](file:///tmp/other.ogg)

[ref]: https://cdn.example.com/movie.mp4
"#;
    let result = markdown_media(source);
    assert_eq!(
        result
            .iter()
            .map(|(url, kind)| (url.path(), *kind))
            .collect::<Vec<_>>(),
        [
            ("/movie.mp4", Format::Mp4),
            ("/sound.ogg", Format::Ogg)
        ]
    );
    let many = (0..20)
        .map(|id| {
            format!(
                "[x](https://cdn.example.com/{id}.mp4)\n"
            )
        })
        .collect::<String>();
    assert_eq!(markdown_media(&many).len(), 8);
}

#[test]
fn chat_media_refuses_private_dns_answers_and_disguised_content()
 {
    for address in [
        "127.0.0.1",
        "192.168.1.1",
        "10.0.0.1",
        "100.64.0.1",
        "169.254.169.254",
        "198.19.0.1",
        "224.0.0.1",
        "::1",
        "::ffff:8.8.8.8",
        "fc00::1",
        "fe80::1",
        "2001:db8::1",
        "2002:7f00:1::1",
    ] {
        assert!(
            !public_ip(address.parse().unwrap()),
            "{address}"
        );
    }
    for address in ["1.1.1.1", "2606:4700:4700::1111"] {
        assert!(
            public_ip(address.parse().unwrap()),
            "{address}"
        );
    }
    assert!(
        Format::Mp4.accepts_mime("Video/MP4; codecs=avc1")
    );
    assert!(!Format::Mp4.accepts_mime("text/html"));
    assert!(
        !Format::Mp4
            .accepts_mime("application/octet-stream")
    );
    assert!(
        Format::Mp4
            .check_bytes(
                b"<!doctype html><script>alert(1)</script>"
            )
            .is_err()
    );
    assert!(
        Format::Mp4
            .check_bytes(b"\0\0\0\x10ftypisom\0\0\0\0")
            .is_ok()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn chat_media_reads_only_bounded_regular_saved_attachments()
{
    use std::{fs, os::unix::fs::symlink};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("materials");
    let folder =
        root.join(uuid::Uuid::new_v4().to_string());
    fs::create_dir_all(&folder).unwrap();
    let wave = b"RIFF\x04\0\0\0WAVE";
    let file = folder.join("sound.wav");
    let outside = dir.path().join("outside.wav");
    fs::write(&outside, wave).unwrap();
    fs::write(&file, wave).unwrap();
    assert_eq!(
        read_local(&root, "sound.wav", &file, Format::Wav)
            .unwrap(),
        wave
    );
    assert!(
        read_local(
            &root,
            "outside.wav",
            &outside,
            Format::Wav
        )
        .is_err()
    );
    assert!(
        read_local(&root, "other.wav", &file, Format::Wav)
            .is_err()
    );
    assert!(
        read_local(
            &root,
            "sounds.wav",
            &folder.join("sounds.wav"),
            Format::Wav
        )
        .is_err()
    );

    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_len(MAX_BYTES as u64 + 1)
        .unwrap();
    assert!(
        read_local(&root, "sound.wav", &file, Format::Wav)
            .is_err()
    );
    fs::remove_file(&file).unwrap();
    symlink(&outside, &file).unwrap();
    assert!(
        read_local(&root, "sound.wav", &file, Format::Wav)
            .is_err()
    );
    fs::remove_file(&file).unwrap();
    fs::hard_link(&outside, &file).unwrap();
    assert!(
        read_local(&root, "sound.wav", &file, Format::Wav)
            .is_err()
    );
    let linked_folder =
        root.join(uuid::Uuid::new_v4().to_string());
    symlink(dir.path(), &linked_folder).unwrap();
    assert!(
        read_local(
            &root,
            "outside.wav",
            &linked_folder.join("outside.wav"),
            Format::Wav
        )
        .is_err()
    );
}

#[cfg(all(target_os = "linux", feature = "desktop"))]
#[test]
fn chat_media_renders_native_controls_without_sources_or_autoplay()
 {
    use crate::app::state::AppState;
    use advanced_xopilot::db::StoredMessage;
    use dioxus::prelude::*;

    fn fixture() -> Element {
        use_context_provider(|| {
            Signal::new(AppState::default())
        });
        let message = StoredMessage {
            id: 1,
            role: "ai".into(),
            content:
                "[Ролик](https://cdn.example.com/movie.mp4)"
                    .into(),
            quote: None,
            reply_to: None,
            attachments: vec![(
                "song.wav".into(),
                "/private/path/song.wav".into(),
            )],
            created_at: 0,
            elapsed_seconds: None,
        };
        rsx! { super::super::message::build_message { message } }
    }

    let mut dom = VirtualDom::new(fixture);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    for tag in ["<audio", "<video"] {
        let attrs = html
            .split_once(tag)
            .unwrap()
            .1
            .split_once('>')
            .unwrap()
            .0;
        assert!(attrs.contains("controls"), "{attrs}");
        assert!(attrs.contains("hidden"), "{attrs}");
        assert!(
            !attrs.contains("src=")
                && !attrs.contains("autoplay"),
            "{attrs}"
        );
    }
    assert!(!html.contains("/private/path"));
    assert!(!html.contains("Подготовить плеер"));
    assert_eq!(
        html.matches("aria-label=\"Открыть внешне\"")
            .count(),
        2
    );
}

#[test]
fn chat_media_markdown_does_not_mount_raw_media_or_local_links()
 {
    let html = super::super::message::markdown_html(
        "<video controls autoplay src=\"https://example.com/a.mp4\"></video>\n\n<audio src=file:///tmp/a.wav onerror=alert(1)></audio>\n\n[x](file:///etc/passwd) [y](/etc/passwd) [z](blob:https://example.com/a) [ok](https://example.com/a.mp4)",
    );
    for forbidden in [
        "<video",
        "<audio",
        "autoplay",
        "file:",
        "blob:",
        "href=\"/etc/",
        "onerror",
    ] {
        assert!(!html.contains(forbidden), "{html}");
    }
    assert!(
        html.contains("href=\"https://example.com/a.mp4\"")
    );
}
