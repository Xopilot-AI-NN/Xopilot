// Отдельный WebKit-контекст: никаких протоколов, скриптов или IPC Dioxus.
use crate::services::{canvases::site_url, platform_links};
use anyhow::{Context, Result, ensure};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use webkit2gtk::{
    DownloadExt, FileChooserRequestExt,
    NavigationPolicyDecision, NavigationPolicyDecisionExt,
    PermissionRequestExt, PolicyDecisionExt,
    PolicyDecisionType, Settings, SettingsExt,
    URIRequestExt, UserContentManager, WebContext,
    WebContextExt, WebView, WebViewExt, ffi,
};

// CSP не заменяет фильтр запросов: например, frame-src и политика навигации
// нужны отдельно от connect-src, а CSP iframe не управляет ресурсами сайта.
const OFFLINE_FILTER: &str = r#"[
  {"trigger":{"url-filter":".*"},"action":{"type":"block"}},
  {"trigger":{"url-filter":"^about:blank$"},"action":{"type":"ignore-previous-rules"}},
  {"trigger":{"url-filter":"^about:srcdoc$"},"action":{"type":"ignore-previous-rules"}},
  {"trigger":{"url-filter":"^data:"},"action":{"type":"ignore-previous-rules"}}
]"#;
const HTTPS_FILTER: &str = r#"[
  {"trigger":{"url-filter":".*"},"action":{"type":"block"}},
  {"trigger":{"url-filter":"^https://"},"action":{"type":"ignore-previous-rules"}},
  {"trigger":{"url-filter":"^about:blank$"},"action":{"type":"ignore-previous-rules"}},
  {"trigger":{"url-filter":"^data:"},"action":{"type":"ignore-previous-rules"}},
  {"trigger":{"url-filter":"^blob:"},"action":{"type":"ignore-previous-rules"}}
]"#;
const INLINE: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:; base-uri 'none'; form-action 'none'";
const FRAME_STYLE: &str = "html,body,iframe{margin:0;width:100%;height:100%;border:0;display:block}";

fn attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\0', "\u{fffd}")
}

fn head(csp: &str) -> String {
    format!(
        "<!doctype html><meta charset=utf-8><meta http-equiv=\"Content-Security-Policy\" content=\"{csp}\">"
    )
}

fn local_page(source: &str) -> String {
    let outer =
        head(&format!("{INLINE}; frame-src about:"));
    let inner = head(INLINE);
    // srcdoc наследует CSP оболочки, но ужесточает её: вложенных фреймов нет.
    let srcdoc = attribute(&format!("{inner}{source}"));
    format!(
        "{outer}<style>{FRAME_STYLE}</style><iframe title=\"HTML Canvas\" sandbox=\"allow-scripts\" referrerpolicy=\"no-referrer\" srcdoc=\"{srcdoc}\"></iframe>"
    )
}

fn site_page(url: &reqwest::Url) -> String {
    let outer = head(
        "default-src 'none'; style-src 'unsafe-inline'; frame-src https:; base-uri 'none'; form-action 'none'",
    );
    let src = attribute(url.as_str());
    format!(
        "{outer}<style>{FRAME_STYLE}</style><iframe title=\"HTTPS Canvas\" sandbox=\"allow-scripts\" referrerpolicy=\"no-referrer\" src=\"{src}\"></iframe>"
    )
}

#[derive(Default)]
struct History {
    entries: Vec<reqwest::Url>,
    index: usize,
}

impl History {
    fn current(&self) -> Option<&reqwest::Url> {
        self.entries.get(self.index)
    }
    fn push(&mut self, url: reqwest::Url) {
        if self.current() == Some(&url) {
            return;
        }
        self.entries.truncate(self.index + 1);
        self.index = self.entries.len();
        self.entries.push(url);
    }
    fn back(&mut self) {
        self.index = self.index.saturating_sub(1);
    }
    fn forward(&mut self) {
        if self.can_forward() {
            self.index += 1;
        }
    }
    fn can_forward(&self) -> bool {
        self.index + 1 < self.entries.len()
    }
}

fn permits_navigation(offline: bool, uri: &str) -> bool {
    uri == "about:blank"
        || if offline {
            uri == "about:srcdoc"
        } else {
            site_url(uri).is_ok()
        }
}

fn isolated_view(
    offline: bool,
) -> Result<(WebView, UserContentManager)> {
    ensure!(
        gtk::is_initialized_main_thread(),
        "Недоступен отдельный WebKit Canvas"
    );
    let context = WebContext::new_ephemeral();
    context.set_sandbox_enabled(true);
    ensure!(
        context.is_sandbox_enabled(),
        "Системная песочница WebKit отключена; просмотр недоступен"
    );
    context.connect_download_started(|_, download| {
        download.cancel()
    });
    let settings = Settings::new();
    settings.set_allow_file_access_from_file_urls(false);
    settings
        .set_allow_universal_access_from_file_urls(false);
    settings.set_enable_webrtc(false);
    settings.set_enable_media_stream(false);
    settings.set_enable_dns_prefetching(false);

    settings.set_javascript_can_access_clipboard(false);
    settings.set_enable_html5_local_storage(false);
    settings.set_javascript_can_open_windows_automatically(
        false,
    );
    settings
        .set_enable_back_forward_navigation_gestures(false);
    let manager = UserContentManager::new();
    let view = WebView::builder()
        .web_context(&context)
        .user_content_manager(&manager)
        .settings(&settings)
        .build();
    view.connect_decide_policy(move |_, decision, kind| {
        let allow = match kind {
            PolicyDecisionType::Response => return false, // WebKit сохраняет CSP/XFO и TLS-проверки.
            PolicyDecisionType::NavigationAction => decision.downcast_ref::<NavigationPolicyDecision>()
                .and_then(|d| d.navigation_action())
                .and_then(|a| a.request())
                .and_then(|r| r.uri())
                .is_some_and(|uri| permits_navigation(offline, &uri)),
            _ => false, // Нет новых окон и передачи в обработчики сторонних схем.
        };
        if !allow { decision.ignore(); }
        !allow
    });
    view.connect_permission_request(|_, request| {
        request.deny();
        true
    });
    view.connect_run_file_chooser(|_, request| {
        request.cancel();
        true
    });
    view.connect_context_menu(|_, _, _, _| true);
    view.drag_dest_unset();
    Ok((view, manager))
}

// webkit2gtk 2.0.1 exposes the content-filter API only via its FFI module.
// The async store is a private temp directory with rules only, never Canvas data.
fn install_filter(
    manager: UserContentManager,
    offline: bool,
    ready: impl FnOnce(Result<()>) + 'static,
) -> Result<()> {
    use glib::translate::{ToGlibPtr, from_glib_full};
    use std::{ffi::CString, os::unix::ffi::OsStrExt, ptr};
    type Finish = Box<dyn FnOnce(Result<()>)>;
    struct Pending(
        UserContentManager,
        tempfile::TempDir,
        Finish,
    );
    unsafe extern "C" fn finished(
        source: *mut glib::gobject_ffi::GObject,
        result: *mut gio::ffi::GAsyncResult,
        data: glib::ffi::gpointer,
    ) {
        // GAsyncReadyCallback runs once on the initiating GTK main context.
        let Pending(manager, _dir, ready) = *unsafe {
            Box::from_raw(data.cast::<Pending>())
        };
        let mut error = ptr::null_mut();
        let filter = unsafe {
            ffi::webkit_user_content_filter_store_save_finish(source.cast(), result, &mut error)
        };
        if filter.is_null() {
            let error: glib::Error =
                unsafe { from_glib_full(error) };
            ready(Err(anyhow::anyhow!(
                "Не удалось включить фильтр Canvas: {error}"
            )));
        } else {
            unsafe {
                ffi::webkit_user_content_manager_add_filter(
                    manager.to_glib_none().0,
                    filter,
                );
                ffi::webkit_user_content_filter_unref(
                    filter,
                );
            }
            ready(Ok(()));
        }
    }
    let dir = tempfile::tempdir()
        .context("Не удалось подготовить фильтр Canvas")?;
    let path =
        CString::new(dir.path().as_os_str().as_bytes())?;
    let rules = glib::Bytes::from_static(if offline {
        OFFLINE_FILTER.as_bytes()
    } else {
        HTTPS_FILTER.as_bytes()
    });
    // WebKit retains the async source and rule bytes; add_filter retains the compiled rule list.
    unsafe {
        let store =
            ffi::webkit_user_content_filter_store_new(
                path.as_ptr(),
            );
        ensure!(
            !store.is_null(),
            "Не удалось создать фильтр Canvas"
        );
        let pending = Box::new(Pending(
            manager,
            dir,
            Box::new(ready),
        ));
        ffi::webkit_user_content_filter_store_save(
            store,
            c"canvas".as_ptr(),
            rules.to_glib_none().0,
            ptr::null_mut(),
            Some(finished),
            Box::into_raw(pending).cast(),
        );
        glib::gobject_ffi::g_object_unref(store.cast());
    }
    Ok(())
}

fn site_controls(
    layout: &gtk::Box,
    view: &WebView,
    initial: reqwest::Url,
) -> impl FnOnce() + use<> {
    let tools =
        gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let back = gtk::Button::with_label("Назад");
    let forward = gtk::Button::with_label("Вперёд");
    let reload = gtk::Button::with_label("Обновить");
    let address = gtk::Entry::new();
    address
        .set_placeholder_text(Some("https://example.org"));
    address.set_tooltip_text(Some("HTTPS-адрес"));
    address.set_hexpand(true);
    let go = gtk::Button::with_label("Перейти");
    let external =
        gtk::Button::with_label("В системном браузере");
    tools.pack_start(&back, false, false, 0);
    tools.pack_start(&forward, false, false, 0);
    tools.pack_start(&reload, false, false, 0);
    tools.pack_start(&address, true, true, 0);
    tools.pack_start(&go, false, false, 0);
    tools.pack_start(&external, false, false, 0);
    layout.pack_start(&tools, false, false, 0);
    let status = gtk::Label::new(None);
    status.set_line_wrap(true);
    status.set_xalign(0.0);
    layout.pack_start(&status, false, false, 0);
    const HINT: &str = "История учитывает только явные переходы по адресу, без ссылок и перенаправлений внутри сайта. Если сайт запретил встраивание (CSP/X-Frame-Options) или не работает в песочнице, откройте его в системном браузере.";
    let history = Rc::new(RefCell::new(History::default()));
    history.borrow_mut().push(initial);
    let render = Rc::new({
        let history = history.clone();
        let (view, address, back, forward, status) = (
            view.clone(),
            address.downgrade(),
            back.downgrade(),
            forward.downgrade(),
            status.clone(),
        );
        move || {
            let history = history.borrow();
            let Some(url) = history.current() else {
                return;
            };
            if let Some(address) = address.upgrade() {
                address.set_text(url.as_str());
            }
            if let Some(back) = back.upgrade() {
                back.set_sensitive(history.index != 0);
            }
            if let Some(forward) = forward.upgrade() {
                forward
                    .set_sensitive(history.can_forward());
            }
            status.set_text(HINT);
            view.load_html(&site_page(url), None);
        }
    });
    let navigate = {
        let (status, render, history) = (
            status.clone(),
            render.clone(),
            history.clone(),
        );
        move |input: &str| match site_url(input) {
            Ok(url) => {
                history.borrow_mut().push(url);
                render();
            }
            Err(error) => {
                status.set_text(&error.to_string())
            }
        }
    };
    address.connect_activate({
        let navigate = navigate.clone();
        move |entry| navigate(&entry.text())
    });
    let weak_address = address.downgrade();
    go.connect_clicked(move |_| {
        if let Some(address) = weak_address.upgrade() {
            navigate(&address.text());
        }
    });
    back.connect_clicked({
        let (history, render) =
            (history.clone(), render.clone());
        move |_| {
            history.borrow_mut().back();
            render();
        }
    });
    forward.connect_clicked({
        let (history, render) =
            (history.clone(), render.clone());
        move |_| {
            history.borrow_mut().forward();
            render();
        }
    });
    reload.connect_clicked({
        let render = render.clone();
        move |_| render()
    });
    external.connect_clicked(move |_| {
        let Some(url) = history.borrow().current().cloned()
        else {
            return;
        };
        status.set_text(&match platform_links::open(
            url.as_str(),
        ) {
            Ok(()) => "Адрес передан системному браузеру."
                .to_owned(),
            Err(error) => format!(
                "Не удалось открыть браузер: {error}"
            ),
        });
    });
    // Пока фильтр не установлен, даже Enter не должен загружать URL.
    tools.set_sensitive(false);
    move || {
        tools.set_sensitive(true);
        render();
    }
}

#[derive(Clone)]
pub(super) enum Source {
    Local(String),
    Site(reqwest::Url),
}

pub(super) struct Preview {
    window: gtk::Window,
    closed: Rc<Cell<bool>>,
}

impl Preview {
    pub(super) fn open(
        source: Source,
        parent: Option<&gtk::Window>,
    ) -> Result<Self> {
        let offline = matches!(source, Source::Local(_));
        let (view, manager) = isolated_view(offline)?;
        let window = gtk::Window::builder()
            .title("Canvas — изолированный просмотр")
            .default_width(900)
            .default_height(650)
            .build();
        if let Some(parent) = parent {
            window.set_transient_for(Some(parent));
            window.set_destroy_with_parent(true);
        }
        let closed = Rc::new(Cell::new(false));
        window.connect_destroy({
            let closed = closed.clone();
            move |_| closed.set(true)
        });
        let layout =
            gtk::Box::new(gtk::Orientation::Vertical, 6);
        layout.set_border_width(8);
        let loading = gtk::Label::new(Some(
            "Включаем фильтр Canvas…",
        ));
        loading.set_line_wrap(true);
        layout.pack_start(&loading, false, false, 0);
        view.connect_web_process_terminated({
            let loading = loading.clone();
            move |_, _| {
                loading.set_text("Процесс WebKit завершился. Проверьте системную песочницу или откройте сайт в системном браузере.");
                loading.show();
            }
        });
        let start: Box<dyn FnOnce()> = match source {
            Source::Site(url) => {
                Box::new(site_controls(&layout, &view, url))
            }
            Source::Local(source) => Box::new({
                let view = view.clone();
                move || {
                    view.load_html(
                        &local_page(&source),
                        None,
                    )
                }
            }),
        };
        layout.pack_start(&view, true, true, 0);
        window.add(&layout);
        let preview = Self {
            window,
            closed: closed.clone(),
        };
        install_filter(manager, offline, move |result| {
            if closed.get() {
                return;
            }
            match result {
                Ok(()) => {
                    loading.hide();
                    start();
                }
                Err(error) => {
                    loading.set_text(&error.to_string())
                }
            }
        })?;
        preview.window.show_all();
        Ok(preview)
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        if !self.closed.get() {
            self.window.close();
        }
    }
}
