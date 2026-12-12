use gtk::{gio, glib, prelude::*};
use javascriptcore::ValueExt;
use std::{env, fs, path::PathBuf};
use webkit2gtk::{
    SecurityManagerExt, URISchemeRequestExt,
    URISchemeResponse, URISchemeResponseExt,
    UserContentManager, UserContentManagerExt, WebContext,
    WebContextExt, WebView, WebViewExt, ffi,
};

fn main() {
    let mut args = env::args().skip(1);
    let url = args
        .next()
        .expect("loopback URL or dioxus://index.html/");
    let assets = args.next().map(PathBuf::from);
    gtk::init()
        .expect("a visible Linux GTK session is required");
    let context = WebContext::new_ephemeral();
    if let Some(assets) = assets {
        // Match Wry's Linux registration (secure, not CORS-enabled), without starting Xopilot.
        context
            .security_manager()
            .unwrap()
            .register_uri_scheme_as_secure("dioxus");
        context.register_uri_scheme(
            "dioxus",
            move |request| {
                let path =
                    request.path().unwrap_or_default();
                let (file, mime) = match path.as_str() {
                    "/" => (
                        "probe.html",
                        "text/html; charset=utf-8",
                    ),
                    "/probe.js" => {
                        ("probe.js", "text/javascript")
                    }
                    "/worker-probe.js" => (
                        "worker-probe.js",
                        "text/javascript",
                    ),
                    "/monaco.js" => {
                        ("monaco.js", "text/javascript")
                    }
                    "/monaco.css" => {
                        ("monaco.css", "text/css")
                    }
                    "/monaco.worker.js" => (
                        "monaco.worker.js",
                        "text/javascript",
                    ),
                    "/workspace-codemirror.js" => (
                        "workspace-codemirror.js",
                        "text/javascript",
                    ),
                    _ => ("", "text/plain"),
                };
                let data = (!file.is_empty())
                    .then(|| fs::read(assets.join(file)))
                    .transpose();
                let (status, data) = match data {
                    Ok(Some(data)) => (200, data),
                    _ => (404, Vec::new()),
                };
                let len = data.len() as i64;
                let input =
                    gio::MemoryInputStream::from_bytes(
                        &glib::Bytes::from_owned(data),
                    );
                let response =
                    URISchemeResponse::new(&input, len);
                response.set_content_type(mime);
                response.set_status(status, None);
                request.finish_with_response(&response);
            },
        );
    }

    let messages = UserContentManager::new();
    messages.connect_script_message_received(
        Some("bench"),
        |_, message| {
            if let Some(value) = message.js_value() {
                println!("RESULT {}", value.to_str());
                gtk::main_quit();
            }
        },
    );
    assert!(
        messages.register_script_message_handler("bench")
    );
    let view = WebView::builder()
        .web_context(&context)
        .user_content_manager(&messages)
        .build();
    let window =
        gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title(
        "Workspace editor benchmark — WebKitGTK",
    );
    window.set_default_size(1100, 720);
    window.add(&view);
    window.connect_destroy(|_| gtk::main_quit());

    view.connect_load_failed(|_, _, uri, error| {
        eprintln!("WebKit failed to load {uri}: {error}");
        gtk::main_quit();
        false
    });
    let display =
        gtk::gdk::Display::default().expect("GDK display");
    // These are runtime version getters (not the pkg-config/header versions).
    unsafe {
        println!(
            "HOST {{\"webkit\":\"{}.{}.{}\",\"gtk\":\"{}.{}.{}\",\"displayType\":\"{}\"}}",
            ffi::webkit_get_major_version(),
            ffi::webkit_get_minor_version(),
            ffi::webkit_get_micro_version(),
            gtk::major_version(),
            gtk::minor_version(),
            gtk::micro_version(),
            display.type_().name(),
        );
    }
    window.show_all();
    view.load_uri(&url);
    gtk::main();
}
