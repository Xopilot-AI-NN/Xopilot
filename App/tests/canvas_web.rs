use xopilot::services;

#[test]
fn canvas_web_https_only() {
    use services::canvases::site_url;
    for input in [
        "http://example.org",
        "//example.org",
        "https:example.org",
        "file:///tmp/test",
        "javascript:void(0)",
        "data:text/html,test",
        "https://user:pass@example.org",
        "https://exa\nmple.org",
        "https://example.org\\foo",
    ] {
        assert!(
            site_url(input).is_err(),
            "allowed {input:?}"
        );
    }
    assert_eq!(
        site_url(" HTTPS://example.org ").unwrap().as_str(),
        "https://example.org/"
    );
}

#[cfg(all(target_os = "linux", feature = "desktop"))]
#[allow(dead_code)]
mod linux {
    include!("../app/canvas/web_preview.rs");

    #[test]
    fn canvas_web_explicit_history() {
        assert!(!permits_navigation(
            false,
            "http://example.org"
        ));
        let a = site_url(" HTTPS://example.org ").unwrap();
        let b = site_url("https://example.org/b?x=1&y=2")
            .unwrap();
        let c = site_url("https://example.org/c").unwrap();
        assert!(site_page(&b).contains("x=1&amp;y=2"));
        assert!(!permits_navigation(true, a.as_str()));
        assert!(permits_navigation(true, "about:srcdoc"));
        let mut history = History::default();
        history.push(a.clone());
        history.back();
        assert_eq!(history.current(), Some(&a));
        history.push(b.clone());
        history.back();
        assert!(history.can_forward());
        history.forward();
        assert_eq!(history.current(), Some(&b));
        history.push(b.clone());
        history.back();
        history.push(c.clone());
        history.forward();
        assert_eq!(history.current(), Some(&c));
        history.back();
        assert_eq!(history.current(), Some(&a));
        assert!(history.can_forward());
    }

    #[test]
    fn canvas_web_local_document_is_attribute_data_not_wrapper_markup()
     {
        let html = local_page(
            r#"\"><iframe src=\"https://example.org\"></iframe><script>alert("test")</script>"#,
        );
        assert_eq!(html.matches("<iframe ").count(), 1);
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;"));
        for wrapper in [
            html,
            site_page(
                &site_url("https://example.org").unwrap(),
            ),
        ] {
            assert!(
                wrapper
                    .contains("sandbox=\"allow-scripts\"")
            );
            assert!(!wrapper.contains("allow-same-origin"));
            assert!(wrapper.contains(
                "referrerpolicy=\"no-referrer\""
            ));
            assert!(
                wrapper.contains("Content-Security-Policy")
            );
        }
    }

    #[test]
    #[ignore = "requires a Linux graphical session and WebKit with its system sandbox enabled"]
    fn canvas_web_local_webkit_enforces_csp_and_sandbox() {
        use std::{
            net::TcpListener,
            time::{Duration, Instant},
        };
        use webkit2gtk::{
            UserContentInjectedFrames,
            UserContentManagerExt, UserScript,
            UserScriptInjectionTime,
        };

        gtk::init().unwrap();
        let (view, manager) = isolated_view(true).unwrap();
        let window =
            gtk::Window::new(gtk::WindowType::Toplevel);
        window.add(&view);
        window.show_all();

        // Test instrumentation on the wrapper only. Production registers no script or message handler.
        manager.add_script(&UserScript::new(
        "addEventListener('message', e => { if (e.source === document.querySelector('iframe').contentWindow) document.title = e.origin + ':' + e.data; });",
        UserContentInjectedFrames::TopFrame, UserScriptInjectionTime::Start, &[], &[],
    ));
        let server =
            TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let endpoint = format!(
            "http://{}/",
            server.local_addr().unwrap()
        );
        let image =
            tempfile::NamedTempFile::with_suffix(".svg")
                .unwrap();
        std::fs::write(image.path(), r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#).unwrap();
        let file_url =
            reqwest::Url::from_file_path(image.path())
                .unwrap();
        let source = r#"
        <link rel="preconnect" href="ENDPOINT">
        <style>body { color: rgb(1, 2, 3) }</style>
        <body><script>
        (async () => {
            let parentBlocked = false, evalBlocked = false, fetchBlocked = false;
            try { void parent.document; } catch (_) { parentBlocked = true; }
            try { eval('1'); } catch (_) { evalBlocked = true; }
            try { await fetch('ENDPOINT'); } catch (_) { fetchBlocked = true; }
            const imageBlocked = new Promise(resolve => {
                const img = new Image(); img.onload = () => resolve(false); img.onerror = () => resolve(true);
                img.src = FILE_URL;
            });
            parent.postMessage([
                parentBlocked, evalBlocked, fetchBlocked, await imageBlocked,
                getComputedStyle(document.body).color === 'rgb(1, 2, 3)',
                !window.ipc && !window.__wry && !window.webkit?.messageHandlers?.ipc,
                !window.RTCPeerConnection
            ].every(Boolean) ? 'isolated' : 'failed', '*');
            location.href = 'ENDPOINT';
        })();
        </script>"#.replace("ENDPOINT", &endpoint)
            .replace("FILE_URL", &serde_json::to_string(file_url.as_str()).unwrap());
        let site_filter = Rc::new(RefCell::new(None));
        install_filter(UserContentManager::new(), false, {
            let site_filter = site_filter.clone();
            move |result| {
                site_filter.replace(Some(result));
            }
        })
        .unwrap();
        let start = Rc::new(RefCell::new(None));
        install_filter(manager, true, {
            let (start, view) =
                (start.clone(), view.clone());
            move |result| {
                if result.is_ok() {
                    view.load_html(
                        &local_page(&source),
                        None,
                    );
                }
                start.replace(Some(result));
            }
        })
        .unwrap();
        let context = glib::MainContext::default();
        let deadline =
            Instant::now() + Duration::from_secs(12);
        let mut ready_at = None;
        while Instant::now() < deadline {
            while context.pending() {
                context.iteration(false);
            }
            assert!(
                matches!(server.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock),
                "local preview contacted loopback"
            );
            if view.title().as_deref()
                == Some("null:isolated")
            {
                if ready_at
                    .get_or_insert_with(Instant::now)
                    .elapsed()
                    > Duration::from_millis(500)
                {
                    break;
                }
            }
            if start
                .borrow()
                .as_ref()
                .is_some_and(Result::is_err)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        site_filter
            .take()
            .expect("HTTPS filter did not load")
            .unwrap();
        start
            .take()
            .expect("offline filter did not load")
            .unwrap();
        assert_eq!(
            view.title().as_deref(),
            Some("null:isolated")
        );
        view.stop_loading();
        window.close();
        drop(window);
        drop(view);
        // WebKit tears down its child process asynchronously after the window closes.
        let shutdown =
            glib::MainLoop::new(Some(&context), false);
        let stop = shutdown.clone();
        glib::timeout_add_local_once(
            Duration::from_millis(150),
            move || stop.quit(),
        );
        shutdown.run();
    }
}
