use crate::app::i18n::tr;
use crate::{
    app::{
        shared::icons,
        state::{self, AppState},
    },
    services::{
        self,
        live::{Client, Phase},
    },
};
use anyhow::{Context, Result};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use dioxus::prelude::*;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    #[default]
    Off,
    Camera,
    Screen,
}

impl Source {
    fn filename(self) -> Option<&'static str> {
        match self {
            Self::Off => None,
            Self::Camera => Some("Кадр камеры.jpg"),
            Self::Screen => Some("Кадр экрана.jpg"),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum MediaEvent {
    Capabilities {
        camera: bool,
        screen: bool,
    },
    Source {
        source: Source,
        pending: bool,
    },
    Error {
        message: String,
    },
    Frame {
        id: u64,
        source: Source,
        data: Option<String>,
    },
    Hidden,
    Dismiss,
}

type Frame = (Source, Option<String>);
type Capture = Option<(u64, oneshot::Sender<Frame>)>;

#[derive(Clone, Copy)]
struct Media {
    bridge: Signal<Option<document::Eval>>,
    source: Signal<(Source, bool)>,
    frame: Signal<Capture>,
    sequence: Signal<u64>,
}

impl Media {
    fn clear(mut self) {
        if let Some(bridge) = *self.bridge.peek() {
            let _ = bridge.send(json!({"kind":"off"}));
        }
        self.source.set((Source::Off, false));
        self.frame.set(None);
    }

    async fn capture(
        mut self,
        token: &CancellationToken,
    ) -> Option<(&'static str, Vec<u8>)> {
        let bridge = (*self.bridge.peek())?;
        let (source, pending) = *self.source.peek();
        let filename = source.filename()?;
        if pending {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        let id = self.sequence.peek().wrapping_add(1);
        self.sequence.set(id);
        self.frame.set(Some((id, tx)));
        let reply = if bridge
            .send(json!({"kind":"frame", "id": id}))
            .is_ok()
        {
            tokio::select! { biased;
                _ = token.cancelled() => None,
                reply = rx => reply.ok(),
            }
        } else {
            None
        };
        self.frame.set(None);
        let (received, Some(data)) = reply? else {
            return None;
        };
        if received != source
            || *self.source.peek() != (source, false)
            || data.len() > 1_000_000
        {
            return None;
        }
        let bytes = BASE64_STANDARD.decode(data).ok()?;
        (bytes.starts_with(&[0xff, 0xd8, 0xff])
            && bytes.ends_with(&[0xff, 0xd9]))
        .then_some((filename, bytes))
    }
}

struct Recording {
    heard: CancellationToken,
    audio: oneshot::Receiver<Result<Vec<u8>>>,
}

// Keep one microphone stream across generation, speech and the next listening phase.
// Only the final transcript enters the database. A slow preview never queues another request.
async fn record_turn(
    mut state: Signal<AppState>,
    chat: i64,
    store: services::db::Store,
    config: services::generation::Configuration,
    stop: CancellationToken,
    heard: CancellationToken,
) -> Result<Vec<u8>> {
    let (preview, mut snapshots) =
        tokio::sync::mpsc::channel(1);
    let recording = services::voice::record_live(
        stop.clone(),
        services::voice::Progress {
            heard: heard.clone(),
            preview,
        },
    );
    tokio::pin!(recording);
    let previews = async {
        heard.cancelled().await;
        if !stop.is_cancelled()
            && state.peek().active == Some(chat)
        {
            state.write().live_transcript =
                Some((chat, "…".into()));
        }
        while let Some(bytes) = snapshots.recv().await {
            if stop.is_cancelled() {
                break;
            }
            let token = stop.child_token();
            let _guard = token.clone().drop_guard();
            let partial = services::runtime::background(
                services::api_chat::REQUEST_STORE.scope(
                    store.clone(),
                    services::voice::transcribe(
                        config.clone(),
                        bytes,
                        token,
                    ),
                ),
            )
            .await;
            if let Ok(text) = partial
                && !text.is_empty()
                && !stop.is_cancelled()
                && state.peek().active == Some(chat)
            {
                state.write().live_transcript =
                    Some((chat, text));
            }
        }
    };
    tokio::pin!(previews);
    tokio::select! { biased;
        audio = &mut recording => audio,
        _ = &mut previews => recording.await,
    }
}

struct LiveClient {
    store: services::db::Store,
    state: Signal<AppState>,
    phase: Signal<Option<Phase>>,
    muted: Signal<bool>,
    session: CancellationToken,
    next: Option<Recording>,
    duplex: Signal<bool>,
    media: Media,
    config: services::generation::Configuration,
    chat: i64,
}

impl LiveClient {
    fn start_recording(&mut self) -> CancellationToken {
        let heard = CancellationToken::new();
        let (tx, audio) = oneshot::channel();
        let recording = record_turn(
            self.state,
            self.chat,
            self.store.clone(),
            self.config.clone(),
            self.session.child_token(),
            heard.clone(),
        );
        spawn(async move {
            let _ = tx.send(recording.await);
        });
        self.next = Some(Recording {
            heard: heard.clone(),
            audio,
        });
        heard
    }
}

impl Client for LiveClient {
    fn interrupted(&self) -> bool {
        self.next
            .as_ref()
            .is_some_and(|next| next.heard.is_cancelled())
    }

    fn active(&self) -> bool {
        let state = self.state.peek();
        state.live_active
            && state.active == Some(self.chat)
            && !state.changing_chat
            && !state.busy
    }

    fn phase(&mut self, phase: Phase) {
        self.phase.set(Some(phase));
        self.state.write().uploading = matches!(
            phase,
            Phase::Listening | Phase::Recognizing
        );
    }

    async fn listen(
        &mut self,
        token: CancellationToken,
    ) -> Result<Vec<u8>> {
        if self.next.is_none() {
            self.start_recording();
        }
        let next =
            self.next.take().context("Нет записи Live")?;
        tokio::select! {
            result = next.audio => result.context("Запись прервана")?.context("Микрофон Live"),
            _ = token.cancelled()=>Ok(Vec::new()),
        }
    }

    async fn recognize(
        &mut self,
        audio: Vec<u8>,
        token: CancellationToken,
    ) -> Result<String> {
        services::runtime::background(
            services::api_chat::REQUEST_STORE.scope(
                self.store.clone(),
                services::voice::transcribe(
                    self.config.clone(),
                    audio,
                    token,
                ),
            ),
        )
        .await
        .context("Модель не смогла распознать речь")
    }

    async fn answer(
        &mut self,
        text: String,
        token: CancellationToken,
    ) -> Result<String> {
        self.state.write().live_transcript =
            Some((self.chat, text.clone()));
        let frame = self.media.capture(&token).await;
        if token.is_cancelled() || !self.active() {
            return Ok(String::new());
        }
        self.state.write().live_transcript = None;
        let heard = if *self.duplex.peek() {
            self.start_recording()
        } else {
            CancellationToken::new()
        };
        let sending = state::send_live(
            self.state,
            self.chat,
            text,
            frame,
            self.config.clone(),
        );
        tokio::pin!(sending);
        tokio::select! {
            result = &mut sending => result,
            _ = heard.cancelled() => {
                if self.state.peek().active == Some(self.chat) { state::cancel(self.state); }
                let _ = sending.await;
                Ok(String::new())
            }
            _ = token.cancelled() => {
                state::cancel(self.state);
                sending.await
            }
        }
    }

    async fn speak(
        &mut self,
        text: String,
        token: CancellationToken,
    ) -> Result<()> {
        if *self.muted.peek()
            || services::speech::chunks(&text).is_empty()
        {
            return Ok(());
        }
        let heard = self
            .next
            .as_ref()
            .map(|next| next.heard.clone())
            .unwrap_or_default();
        let voice_token = services::speech::begin();
        let speaking = services::speech::speak(
            text,
            voice_token.clone(),
        );
        tokio::pin!(speaking);
        let result = tokio::select! {
            result = &mut speaking => result,
            _ = heard.cancelled() => {
                voice_token.cancel();
                let _ = speaking.await;
                return Ok(());
            }
            _ = token.cancelled() => {
                voice_token.cancel();
                let _ = speaking.await;
                return Ok(());
            }
        };
        if voice_token.is_cancelled() && *self.muted.peek()
        {
            return Ok(());
        }
        if voice_token.is_cancelled() {
            self.state.write().live_active = false;
            return Ok(());
        }
        result.context("Озвучивание Live (можно отключить голос и продолжить текстом)")
    }
}

#[component]
fn LiveSymbol(screen: bool) -> Element {
    rsx! {
        svg { class: "live-symbol", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.7", stroke_linecap: "round", "aria-hidden": "true",
            if screen {
                rect { x: "3", y: "4", width: "18", height: "13", rx: "2" }
                path { d: "M12 17v4m-4 0h8M9 10l3-3 3 3m-3-3v7" }
            } else {
                rect { x: "2.5", y: "5", width: "19", height: "14", rx: "2.5" }
                path { d: "M6 10h4m-4 4h6m4-4h2m-4 4h4" }
            }
        }
    }
}

fn focus_live_toggle() {
    document::eval(
        "requestAnimationFrame(() => requestAnimationFrame(() => document.querySelector('.live-toggle')?.focus({preventScroll: true}))); ",
    );
}

#[component]
pub fn LiveButton(visible: bool) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut open = use_signal(|| false);
    let mut panel_chat = use_signal(|| None::<i64>);
    let mut phase = use_signal(|| None::<Phase>);
    let mut muted = use_signal(|| false);
    let mut avatar = use_signal(|| true);
    let mut library_loaded = use_signal(|| false);
    let mut duplex = use_signal(|| true);
    let mut cancellation =
        use_signal(|| None::<CancellationToken>);
    let mut error = use_signal(String::new);
    let mut pinned_label = use_signal(String::new);
    let mut capabilities =
        use_signal(|| None::<(bool, bool)>);
    let mut media = Media {
        bridge: use_signal(|| None::<document::Eval>),
        source: use_signal(|| (Source::Off, false)),
        frame: use_signal(|| {
            None::<(u64, oneshot::Sender<Frame>)>
        }),
        sequence: use_signal(|| 0u64),
    };
    let stop = move || {
        if let Some(token) = cancellation.peek().as_ref() {
            token.cancel();
            services::speech::stop();
        }
        media.clear();
    };
    let mut close = move || {
        stop();
        open.set(false);
    };
    use_drop(move || {
        let active = cancellation
            .try_peek()
            .ok()
            .is_some_and(|value| {
                if let Some(token) = value.as_ref() {
                    token.cancel();
                    true
                } else {
                    false
                }
            });
        if let Ok(bridge) = media.bridge.try_peek()
            && let Some(bridge) = *bridge
        {
            let _ = bridge.send(json!({"kind":"close"}));
        }
        if active {
            services::speech::stop();
            if let Ok(mut value) = state.try_write() {
                value.live_active = false;
                value.live_transcript = None;
                value.uploading = false;
                if phase.try_peek().ok().is_some_and(
                    |phase| {
                        *phase == Some(Phase::Answering)
                    },
                ) && let Some(request) =
                    value.cancelled.as_ref()
                {
                    request.cancel();
                }
            }
        }
    });
    use_effect(move || {
        let value = state.read();
        let left_chat = !(value.screen
            == state::Screen::Chat
            || (value.panel_docked
                && matches!(
                    value.screen,
                    state::Screen::Canvas
                        | state::Screen::Workspaces
                )))
            || value.active != *panel_chat.peek();
        drop(value);
        if *open.peek() && left_chat {
            close();
        }
    });
    use_future(move || async move {
        let mut bridge =
            document::eval(include_str!("live_media.js"));
        media.bridge.set(Some(bridge));
        while let Ok(event) =
            bridge.recv::<MediaEvent>().await
        {
            match event {
                MediaEvent::Capabilities {
                    camera,
                    screen,
                } => {
                    capabilities.set(Some((camera, screen)))
                }
                MediaEvent::Source { source, pending } => {
                    media.source.set((source, pending));
                    if pending {
                        error.set(String::new());
                    }
                }
                MediaEvent::Error { message } => error.set(
                    services::app_log::sanitize(&message),
                ),
                MediaEvent::Frame { id, source, data } => {
                    let expected = media
                        .frame
                        .peek()
                        .as_ref()
                        .is_some_and(|(expected, _)| {
                            *expected == id
                        });
                    if expected
                        && let Some((_, tx)) =
                            media.frame.write().take()
                    {
                        let _ = tx.send((source, data));
                    }
                }
                MediaEvent::Hidden => {
                    services::speech::stop_hidden();
                    close();
                }
                MediaEvent::Dismiss => {
                    close();
                    focus_live_toggle();
                }
            }
        }
        media.bridge.set(None);
        media.frame.set(None);
        media.source.set((Source::Off, false));
        capabilities.set(Some((false, false)));
    });

    let opened = *open.read();
    let stage = *phase.read();
    let running = stage.is_some();
    let stopping = cancellation
        .read()
        .as_ref()
        .is_some_and(CancellationToken::is_cancelled);
    let (source, pending) = *media.source.read();
    let support = *capabilities.read();
    let (camera, screen) = support.unwrap_or_default();
    let label = if opened {
        tr("Закрыть Live")
    } else {
        tr("Live — голосовой разговор")
    };
    let status = if stopping {
        "Останавливаю…"
    } else {
        match stage {
            None => "Микрофон выключен",
            Some(Phase::Listening) => "Слушаю…",
            Some(Phase::Recognizing) => "Распознаю речь…",
            Some(Phase::Answering) => "ИИ отвечает…",
            Some(Phase::Speaking) => "Озвучиваю ответ…",
        }
    };
    let voice_on = !*muted.read();
    let speaking =
        stage == Some(Phase::Speaking) && voice_on;
    use_effect(use_reactive((&speaking,), |_| {
        document::eval(
            "document.querySelector('.live-avatar')?.dispatchEvent(new Event('live-phase'));",
        );
    }));

    rsx! {
        style { {include_str!("live_panel.css")} }
        if visible {
        button {
            class: "brand-button tone-ai live-toggle",
            style: "--button-size:40px",
            title: label,
            "aria-label": label,
            "aria-expanded": opened,
            "aria-controls": "chat-live-panel",
            onclick: move |_| {
                if *open.peek() { close(); } else {
                    error.set(String::new());

                    panel_chat.set(state.peek().active);
                    open.set(true);
                }
            },
            icons::build_icon { name: "graphic_eq" }
        }
        }
        if opened {
            section { class: "live-panel", id: "chat-live-panel", "aria-label": tr("Управление Live"),
                onmounted: move |_| { document::eval("document.querySelector('.live-start')?.focus({preventScroll: true});"); },
                header { class: "live-header",
                    div { class: "live-identity",
                        span { class: "live-mark", icons::build_icon { name: "graphic_eq" } }
                        div { class: "live-heading",
                            h2 { {tr("Голосовой разговор")} }
                            span { class: "live-stage", "data-running": running, role: "status", {tr(status)} }
                        }
                    }
                    div { class: "live-header-actions",
                        button { class:"live-tool", disabled:running, "aria-pressed":*avatar.read(), title:tr("3D-питомец"), "aria-label":tr("3D-питомец"), onclick:move |_| avatar.toggle(), "3D" }
                        button {
                            class: "message-action",
                            title: tr("Открыть Canvas рядом"),
                            "aria-label": tr("Открыть Canvas рядом"),
                            onclick: move |_| {
                                let mut app = state.write();
                                app.panel_docked = true;
                                drop(app);
                                state::navigate(state, crate::app::state::Screen::Canvas);
                            },
                            icons::build_icon { name: "draw" }
                        }
                        button { class: "message-action live-close", title: tr("Закрыть панель"), "aria-label": tr("Закрыть панель Live"),
                            onclick: move |_| {
                                close();
                                focus_live_toggle();
                            },
                            icons::build_icon { name: "close" }
                        }
                    }
                }
                div { class: "live-visual", hidden: source == Source::Off,
                    video { class: "live-preview", autoplay: true, muted: true, playsinline: true, hidden: source == Source::Off || pending, "aria-label": tr("Предпросмотр захвата") }
                    div { class: "live-visual-bar",
                        span { role: "status", if pending { {tr("Запрашиваю доступ…")} } else if source == Source::Camera { {tr("Камера включена")} } else { {tr("Экран демонстрируется")} } }
                        button { class: "live-source-stop", "data-live-source": "off", {tr("Отключить захват")} }
                    }
                }
                div { class:"live-avatar", hidden: source != Source::Off, "data-speaking": speaking.to_string(),
                    "data-listening": (stage==Some(Phase::Listening)).to_string(),
                    "data-thinking": matches!(stage,Some(Phase::Recognizing | Phase::Answering)).to_string(),
                    if *avatar.read() {
                        canvas { "aria-label":tr("3D-питомец Live"),
                            onmounted:move |_| {
                                if !*library_loaded.peek() {
                                    document::eval(concat!(include_str!("../../../assets/live-avatar.js"), "\nwindow.xopilotAvatar = XopilotLiveAvatar;"));
                                    library_loaded.set(true);
                                }
                                document::eval("requestAnimationFrame(()=>window.xopilotAvatar?.mount(document.querySelector('.live-avatar:has(canvas)')));");
                            }
                        }
                        output { role:"status" }
                        div { class:"live-avatar-tools", role:"group", "aria-label":tr("3D-питомец"),
                            button { class:"live-tool", "data-wave":"", {tr("Помахать")} }
                            label { class:"live-tool", {tr("Загрузить VRM")} input { r#type:"file",accept:".vrm", "aria-label":tr("Загрузить VRM") } }
                            button { class:"live-tool", "data-reset":"", title:tr("Вернуть встроенного питомца"), {tr("Рыжик")} }
                        }
                    } else { span { class:"live-orb", icons::build_icon { name:"graphic_eq" } } }
                }
                div { class:"live-model",
                    span { class:"live-model-label", {tr("Модель Live")} }
                    if running {
                        span { class:"live-model-name", title:"{pinned_label}", "{pinned_label}" }
                    } else {
                        crate::app::shared::live_model::LiveModelChoice { id:"call-model-choice" }
                    }
                }
                if !error.read().is_empty() { p { class: "live-error", role: "alert", "{error}" } }
                div { class: "live-actions",
                    button { class: "live-start", "data-running": running, disabled: stopping || (!running && (state.read().saving_live_model || state.read().busy || state.read().uploading || !state.read().message_queue.is_empty())),
                        onclick: move |_| {
                            if cancellation.peek().is_some() { stop(); return; }
                            error.set(String::new());
                            let config = (|| -> Result<_> {
                                let chat = state.peek().active.context("Сначала откройте чат")?;
                                let store = state::store(state)?;
                                anyhow::ensure!(services::pc_session::find(&store, chat).is_none(), "Остановите управление ПК перед запуском Live");
                                let pinned = services::generation::audio_configuration(&store).context("Для Live выберите модель с поддержкой аудио")?;
                                Ok((chat, pinned, store))
                            })();
                            let (chat, pinned_config, store) = match config {
                                Ok(value) => value,
                                Err(cause) => { error.set(services::app_log::sanitize(&format!("{cause:#}"))); return; }
                            };
                            services::speech::stop();

                            pinned_label.set(match &pinned_config {
                                services::generation::Configuration::Api(api)=>services::generation::live_api_label("", &api.model, &api.url),
                                services::generation::Configuration::Local{path,..}=>format!("LiteRT · {}",path.file_stem().unwrap_or_default().to_string_lossy()),
                            });
                            let token = CancellationToken::new();
                            cancellation.set(Some(token.clone()));
                            state.write().live_avatar = *avatar.peek();
                            state.write().live_active = true;
                            phase.set(Some(Phase::Listening));
                            spawn(async move {
                                let session = token.child_token();
                                let mut client = LiveClient { store, state, phase, muted, duplex, next:None,session:session.clone(), media, config: pinned_config, chat };
                                let result = services::live::run(&mut client, token.clone()).await;
                                session.cancel();
                                { let mut value = state.write();
                                    value.uploading = false;
                                    value.live_active = false; value.live_transcript = None;
                                }
                                phase.set(None);
                                cancellation.set(None);
                                media.clear();
                                if !token.is_cancelled() && let Err(cause) = result {
                                    error.set(services::app_log::sanitize(&format!("{cause:#}")));
                                }
                            });
                        },
                        icons::build_icon { name: if running { "stop" } else { "mic" } }
                        if running { {tr("Остановить")} } else { {tr("Начать разговор")} }
                    }
                    div { class: "live-tools", role: "group", "aria-label": tr("Звук и захват"),
                        button { class: "live-tool", "aria-pressed": voice_on, "aria-label": tr("Голос"), title: if voice_on { tr("Голос включён") } else { tr("Голос выключен") },
                            onclick: move |_| {
                                let next = !*muted.peek();
                                muted.set(next);
                                if next && *phase.peek() == Some(Phase::Speaking) { services::speech::stop(); }
                            },
                            icons::build_icon { name: if voice_on { "volume_up" } else { "volume_off" } }
                            span { {tr("Голос")} }
                        }
                        button { class:"live-tool", "aria-pressed": *duplex.read(), disabled: running, title:tr("Слушать во время ответа. При эхо используйте наушники."), onclick:move |_| duplex.toggle(),
                            icons::build_icon {name:"mic"}
                            span { {tr("Перебивать")} }
                        }
                        button { class: "live-tool", "data-live-source": "camera", disabled: !camera || stopping, "aria-pressed": source == Source::Camera,
                            title: if camera { tr("Камера") } else { tr("Камера недоступна в этой версии WebView") },
                            icons::build_icon { name: "photo_camera" }
                            span { {tr("Камера")} }
                        }
                        button { class: "live-tool", "data-live-source": "screen", disabled: !screen || stopping, "aria-pressed": source == Source::Screen,
                            title: if screen { tr("Демонстрация экрана") } else { tr("Захват экрана недоступен в этой версии WebView") },
                            LiveSymbol { screen: true }
                            span { {tr("Экран")} }
                        }
                    }
                }
                div { class:"live-privacy",
                    small { {tr("Промежуточная расшифровка требует дополнительных запросов к аудиомодели. Для перебивания лучше использовать наушники.")} }
                    if camera || screen {
                        small { {tr("Кадр с камеры или экрана сохраняется в чате. Видео и звук экрана не передаются.")} }
                    } else if support.is_some() {
                        small { {tr("Камера и захват экрана недоступны в этой версии WebView.")} }
                    }
                }
            }
        }
    }
}
