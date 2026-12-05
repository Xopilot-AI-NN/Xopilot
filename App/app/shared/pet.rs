#[path = "pet_atlas.rs"]
pub(crate) mod atlas;
#[cfg(all(target_os = "linux", feature = "desktop"))]
#[path = "pet_desktop.rs"]
#[allow(
    dead_code,
    reason = "The desktop module also exposes a frame producer API for integration tests"
)]
mod desktop;

use atlas::{
    Clip, Layout, Manifest,
    library::{self, Load, Mode, Settings},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use dioxus::prelude::*;
use std::rc::Rc;

#[derive(Clone, Copy)]
pub(crate) struct PetContext {
    pub catalog: Signal<Option<Load>>,
    pub error: Signal<Option<String>>,
    pub working: Signal<bool>,
    pub desktop_running: Signal<bool>,
    pub desktop_error: Signal<Option<String>>,
    action: Signal<Option<(u64, bool)>>,
}

impl PetContext {
    pub fn new() -> Self {
        Self {
            catalog: Signal::new(None),
            error: Signal::new(None),
            working: Signal::new(false),
            desktop_running: Signal::new(false),
            desktop_error: Signal::new(None),
            action: Signal::new(None),
        }
    }

    fn rest(mut self, sleep: bool) {
        let nonce = self
            .action
            .peek()
            .map_or(0, |(n, _)| n.wrapping_add(1));
        self.action.set(Some((nonce, sleep)));
        document::eval(if sleep {
            "document.getElementById('xopilot-pet-layer')?.dispatchEvent(new Event('pet-sleep'));"
        } else {
            "document.getElementById('xopilot-pet-layer')?.dispatchEvent(new Event('pet-wake'));"
        });
    }

    pub fn update(
        mut self,
        action: impl FnOnce(&mut Settings),
    ) {
        let Some(mut settings) = self
            .catalog
            .peek()
            .as_ref()
            .map(|value| value.settings.clone())
        else {
            return;
        };
        if *self.working.peek() {
            return;
        }
        action(&mut settings);
        match library::save_settings(&settings) {
            Ok(()) => {
                if let Some(value) =
                    self.catalog.write().as_mut()
                {
                    value.settings = settings;
                }
                self.error.set(None);
            }
            Err(cause) => {
                self.error.set(Some(format!("{cause:#}")))
            }
        }
    }
}

#[derive(PartialEq)]
struct Atlas {
    layout: Layout,
    image: Vec<u8>,
    is_svg: bool,
}

impl Atlas {
    fn builtin() -> Self {
        Self {
            layout: Layout {
                width: 288,
                height: 48,
                manifest: Manifest {
                    frame_width: 48,
                    frame_height: 48,
                    walk: Clip {
                        fps: 8,
                        frames: vec![0, 1],
                    },
                    idle: Clip {
                        fps: 4,
                        frames: vec![2, 2, 2, 2, 3],
                    },
                    sleep: Clip {
                        fps: 2,
                        frames: vec![4, 5],
                    },
                },
            },
            image: include_bytes!("pet_builtin.svg")
                .to_vec(),
            is_svg: true,
        }
    }
}

#[component]
pub(super) fn build_pet(
    active: bool,
    ready: bool,
) -> Element {
    let mut context = use_context::<PetContext>();
    use_effect(use_reactive((&ready,), move |(ready,)| {
        if ready && context.catalog.peek().is_none() {
            spawn(async move {
                match crate::services::runtime::blocking(
                    library::load,
                )
                .await
                {
                    Ok(value) => {
                        context.catalog.set(Some(value))
                    }
                    Err(cause) => context
                        .error
                        .set(Some(format!("{cause:#}"))),
                }
            });
        }
    }));
    let mut open = use_signal(|| false);
    let desktop_running = context.desktop_running;
    let catalog = context.catalog.read();
    let options = catalog
        .as_ref()
        .map(|value| value.settings.clone())
        .unwrap_or_default();
    drop(catalog);
    let mut choice = use_signal(|| None::<uuid::Uuid>);
    use_effect(use_reactive(
        (&options.active_pet,),
        move |(id,)| {
            choice.set(id);
        },
    ));
    let bitmap = use_resource(move || async move {
        let id = (*choice.read())?;
        let record = context
            .catalog
            .peek()
            .as_ref()?
            .pets
            .iter()
            .find(|pet| pet.id == id)?
            .clone();
        let result =
            crate::services::runtime::blocking(move || {
                let image =
                    atlas::read_png(&record.png_path)?;
                Ok(Atlas {
                    layout: record.layout,
                    image,
                    is_svg: false,
                })
            })
            .await;
        match result {
            Ok(image) => Some((id, Rc::new(image))),
            Err(error) => {
                context.error.set(Some(format!("Не удалось загрузить питомца: {error:#}")));
                None
            }
        }
    });
    let builtin = use_hook(|| Rc::new(Atlas::builtin()));
    let custom = bitmap.read();
    let selected = match options.active_pet {
        None => Some(builtin.clone()),
        Some(id) => custom
            .as_ref()
            .and_then(|item| item.as_ref())
            .filter(|(loaded, _)| *loaded == id)
            .map(|(_, image)| image.clone()),
    };
    let shown = options.mode == Mode::Visible;
    let desktop_image = (ready && shown && options.desktop)
        .then(|| selected.clone())
        .flatten();
    use_native_pet(
        desktop_image,
        options.monitor,
        desktop_running,
        context.desktop_error,
        context.action,
    );
    rsx! {
        style { {include_str!("pet.css")} }
        if active {
            if options.mode != Mode::Disabled && !*desktop_running.read() && let Some(atlas) = selected {
                self::build_sprite { key: "{options.active_pet:?}", atlas, shown }
            }
            div { class: "xopilot-pet-controls",
                onkeydown: move |event| {
                    if *open.peek() && event.key() == Key::Escape {
                        event.stop_propagation();
                        open.set(false);
                        document::eval("document.getElementById('xopilot-pet-toggle')?.focus();");
                    }
                },
                button { id: "xopilot-pet-toggle", class: "brand-button tone-ai", r#type: "button", style:"--button-size:34px",
                    title:"Питомец", "aria-label":"Питомец", "aria-expanded": *open.read(),
                    "aria-controls": if *open.read() { Some("xopilot-pet-settings") } else { None },
                    onclick: move |_| open.toggle(), crate::app::shared::icons::build_icon { name:"auto_awesome" }
                }
                if *open.read() {
                    section { class: "xopilot-pet-panel", id: "xopilot-pet-settings", "aria-label":"Действия питомца",
                        strong { "Питомец" }
                        if shown {
                            div { class:"row",
                                button { class:"button", onclick:move |_| context.rest(false), "Разбудить" }
                                button { class:"button", onclick:move |_| context.rest(true), "Уложить спать" }
                            }
                            button { class:"button", onclick:move |_| context.update(|s| s.mode=Mode::Hidden), "Скрыть" }
                        } else {
                            button { class:"button primary", onclick:move |_| context.update(|s| s.mode=Mode::Visible), if options.mode==Mode::Disabled {"Включить"} else {"Показать"} }
                        }
                        button { class:"button pet-add", onclick:move |_| {
                            open.set(false);
                            if let Some(state) = try_consume_context::<Signal<crate::app::state::AppState>>() {
                                crate::app::state::navigate(state, crate::app::state::Screen::Settings);
                                crate::app::state::select_settings_section(state, Some(1));
                            }
                        }, "Настроить питомцев" }
                    }
                }
            }
        }
    }
}

#[cfg(all(target_os = "linux", feature = "desktop"))]
fn use_native_pet(
    image: Option<Rc<Atlas>>,
    monitor: u32,
    mut running: Signal<bool>,
    mut error: Signal<Option<String>>,
    action: Signal<Option<(u64, bool)>>,
) {
    let handle = use_hook(|| {
        Rc::new(std::cell::RefCell::new(
            None::<desktop::DesktopPet>,
        ))
    });
    let controller = handle.clone();
    use_effect(move || {
        if let Some((_, sleep)) = *action.read()
            && let Some(pet) = controller.borrow().as_ref()
        {
            pet.set_sleeping(sleep);
        }
    });
    let watched = handle.clone();
    use_resource(move || {
        let watching = *running.read();
        let watched = watched.clone();
        async move {
            if !watching {
                return;
            }
            loop {
                crate::services::runtime::background(async {
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }).await;
                if watched
                    .borrow()
                    .as_ref()
                    .is_some_and(|pet| !pet.is_running())
                {
                    watched.borrow_mut().take();
                    error.set(Some("Поверхность питомца закрылась. Питомец остаётся в Xopilot.".into()));
                    running.set(false);
                    break;
                }
            }
        }
    });
    use_effect(use_reactive(
        (&image, &monitor),
        move |(image, monitor)| {
            handle.borrow_mut().take();
            let result = image
                .as_deref()
                .map(|atlas| start_desktop(atlas, monitor))
                .transpose();
            match result {
                Ok(pet) => {
                    running.set(pet.is_some());
                    *handle.borrow_mut() = pet;
                    error.set(None);
                }
                Err(cause) => {
                    running.set(false);
                    error.set(Some(format!("{cause:#}. Питомец остаётся в Xopilot.")));
                }
            }
        },
    ));
}

#[cfg(not(all(target_os = "linux", feature = "desktop")))]
fn use_native_pet(
    _: Option<Rc<Atlas>>,
    _: u32,
    _: Signal<bool>,
    _: Signal<Option<String>>,
    _: Signal<Option<(u64, bool)>>,
) {
}

#[cfg(all(target_os = "linux", feature = "desktop"))]
fn start_desktop(
    atlas: &Atlas,
    monitor: u32,
) -> anyhow::Result<desktop::DesktopPet> {
    use anyhow::Context;
    use gtk::{gdk, gdk_pixbuf, prelude::*};
    desktop::available().map_err(|why| {
        anyhow::anyhow!("{}", desktop_reason(why))
    })?;
    let display = gdk::Display::default()
        .context("Дисплей недоступен")?;
    let monitor = display
        .monitor(monitor.try_into()?)
        .context("Выбранный монитор отключён")?;
    let sheet = if atlas.is_svg {
        let loader =
            gdk_pixbuf::PixbufLoader::with_type("svg")?;
        loader.write(&atlas.image)?;
        loader.close()?;
        loader
            .pixbuf()
            .context("Атлас не содержит изображения")?
    } else {
        desktop::png_frame(&atlas.image)?
    };
    let manifest = &atlas.layout.manifest;
    let (fw, fh) =
        (manifest.frame_width, manifest.frame_height);
    anyhow::ensure!(
        sheet.width() == atlas.layout.width as i32
            && sheet.height() == atlas.layout.height as i32,
        "Размер атласа изменился"
    );
    let columns = atlas.layout.width / fw;
    let expand = |clip: &Clip| {
        let source: Vec<_> = clip
            .frames
            .iter()
            .map(|index| {
                sheet.new_subpixbuf(
                    ((index % columns) * fw) as i32,
                    ((index / columns) * fh) as i32,
                    fw as i32,
                    fh as i32,
                )
            })
            .collect();
        let duration =
            (source.len() * 24).div_ceil(clip.fps as usize);
        (0..duration)
            .map(|tick| {
                source[(tick * clip.fps as usize / 24)
                    .min(source.len() - 1)]
                .clone()
            })
            .collect()
    };
    let animation = desktop::Animation {
        idle: expand(&manifest.idle),
        walk: expand(&manifest.walk),
        sleep: expand(&manifest.sleep),
    };
    let scale = 96.0 / f64::from(fw.max(fh));
    let placement = desktop::Placement {
        width: (f64::from(fw) * scale).round() as i32,
        height: (f64::from(fh) * scale).round() as i32,
        ..Default::default()
    };
    desktop::DesktopPet::start_animated(
        &monitor,
        placement,
        animation,
        |_| {},
    )
    .map_err(|why| {
        anyhow::anyhow!("{}", desktop_reason(why))
    })
}

#[cfg(all(target_os = "linux", feature = "desktop"))]
fn desktop_reason(
    why: desktop::Unavailable,
) -> &'static str {
    use desktop::Unavailable::*;
    match why {
        GtkThreadRequired => {
            "Нет активного графического окна GTK"
        }
        NotWayland => {
            "Для слоя рабочего стола требуется нативный Wayland (не XWayland)"
        }
        LayerShellLibrary => {
            "Не найдена системная библиотека gtk-layer-shell для GTK 3"
        }
        LayerShellProtocol => {
            "Композитор не поддерживает layer-shell"
        }
        MonitorUnavailable => "Монитор недоступен",
        NoRgbaVisual => {
            "Система не предоставляет прозрачную поверхность"
        }
    }
}

pub(crate) fn desktop_monitors()
-> anyhow::Result<Vec<String>> {
    #[cfg(all(target_os = "linux", feature = "desktop"))]
    {
        use anyhow::Context;
        use gtk::{gdk, prelude::*};
        desktop::available().map_err(|why| {
            anyhow::anyhow!("{}", desktop_reason(why))
        })?;
        let display = gdk::Display::default()
            .context("Дисплей недоступен")?;
        Ok((0..display.n_monitors())
            .filter_map(|index| {
                display.monitor(index).map(|monitor| {
                    let size = monitor.geometry();
                    let model =
                        monitor.model().unwrap_or_default();
                    format!(
                        "{} · {} · {}×{}",
                        index + 1,
                        model,
                        size.width(),
                        size.height()
                    )
                })
            })
            .collect())
    }
    #[cfg(not(all(
        target_os = "linux",
        feature = "desktop"
    )))]
    anyhow::bail!(
        "Слой рабочего стола доступен только на Linux Wayland"
    )
}

#[component]
fn build_sprite(atlas: Rc<Atlas>, shown: bool) -> Element {
    let Layout {
        width,
        height,
        manifest,
    } = &atlas.layout;
    let fw = manifest.frame_width;
    let fh = manifest.frame_height;
    let scale = 72.0 / f64::from(fw.max(fh));
    let w = (f64::from(fw) * scale).round();
    let h = (f64::from(fh) * scale).round();
    let columns = width / fw;
    let atlas_width = w * f64::from(columns);
    let atlas_height = h * f64::from(height / fh);
    let metadata = serde_json::json!({"columns":columns, "width":w, "height":h, "walk":(manifest.walk.fps, &manifest.walk.frames), "idle":(manifest.idle.fps, &manifest.idle.frames), "sleep":(manifest.sleep.fps, &manifest.sleep.frames)});
    let url =
        use_memo(use_reactive((&atlas,), |(atlas,)| {
            let kind = if atlas.is_svg {
                "svg+xml"
            } else {
                "png"
            };
            format!(
                "data:image/{kind};base64,{}",
                STANDARD.encode(&atlas.image)
            )
        }));
    rsx! {
        div { id: "xopilot-pet-layer", class: "xopilot-pet-layer", hidden: !shown, "data-atlas": metadata.to_string(),
            onmounted: move |_| { document::eval(concat!(include_str!("pet_motion.js"), "\nmountPet(document.getElementById('xopilot-pet-layer'));")); },
            button { class: "xopilot-pet-sprite", r#type: "button", "aria-label": "Погладить питомца", style: "width:{w}px;height:{h}px",
                span { style: "background-image:url('{url}');background-size:{atlas_width}px {atlas_height}px" }
            }
        }
    }
}
