use crate::app::i18n::tr;
use std::path::PathBuf;

use dioxus::{core::spawn_forever, prelude::*};

use crate::app::main::pet::{
    PetContext,
    atlas::{
        Clip, Grid, PngLayout,
        library::{self, Import, Mode},
    },
};

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Grid8x11,
    Grid,
    Json,
}

fn numbers(value: &str) -> anyhow::Result<Vec<u32>> {
    Ok(value
        .split(|ch: char| ch == ',' || ch.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(str::parse)
        .collect::<Result<_, _>>()?)
}

fn finish(
    mut context: PetContext,
    result: anyhow::Result<library::Load>,
) {
    if let Ok(mut working) = context.working.try_write() {
        *working = false;
    }
    match result {
        Ok(value) => {
            if let Ok(mut catalog) =
                context.catalog.try_write()
            {
                *catalog = Some(value);
            }
            if let Ok(mut error) = context.error.try_write()
            {
                *error = None;
            }
        }
        Err(cause) => {
            if let Ok(mut error) = context.error.try_write()
            {
                *error = Some(format!("{cause:#}"));
            }
        }
    }
}

#[component]
pub(crate) fn build_pet_settings() -> Element {
    let Some(mut context) =
        try_consume_context::<PetContext>()
    else {
        return rsx! {};
    };
    let mut format = use_signal(|| Format::Grid8x11);
    let mut editing = use_signal(|| false);
    let mut png = use_signal(|| None::<PathBuf>);
    let mut json = use_signal(|| None::<PathBuf>);
    let mut name = use_signal(String::new);
    let mut rename = use_signal(|| None::<String>);
    let mut columns = use_signal(|| "8".to_owned());
    let mut rows = use_signal(|| "11".to_owned());
    let mut idle = use_signal(|| "0,1,2,3,4,5".to_owned());
    let mut walk =
        use_signal(|| "8,9,10,11,12,13,14,15".to_owned());
    let mut sleep = use_signal(|| "24,25,26,27".to_owned());
    let mut remove = use_signal(|| false);
    let monitors = use_hook(|| {
        super::super::main::pet::desktop_monitors()
            .map_err(|error| error.to_string())
    });
    let data = context.catalog.read();
    let error = context.error.read();
    let Some(data) = data.as_ref() else {
        return rsx! { p { role:"status", {error.as_deref().unwrap_or("Загружаю каталог питомцев…")} } };
    };
    let options = &data.settings;
    let selected = options
        .active_pet
        .map(|id| id.to_string())
        .unwrap_or_default();
    let custom = data
        .pets
        .iter()
        .find(|pet| Some(pet.id) == options.active_pet);
    let busy = *context.working.read();
    let current_format = *format.read();
    let mode_label = match options.mode {
        Mode::Disabled => "Отключён",
        Mode::Hidden => "Скрыт",
        Mode::Visible => tr("Активен"),
    };
    rsx! {
        div { class: "pet-preferences", "aria-label":tr("Настройки питомцев"),
            div { class:"pet-library-head",
                div { class:"pet-library-title",
                    strong { {tr("Мои питомцы")} }
                    small { {tr("Выберите персонажа или загрузите свой атлас.")} }
                }
                span { class:"pet-mode-badge", "data-active": options.mode == Mode::Visible, "{mode_label}" }
            }
            label { {tr("Персонаж")}
                crate::app::shared::select::build_select {
                    id: "pet-choice", label: tr("Выбрать питомца"), value: selected, disabled: busy,
                    options: std::iter::once((String::new(), "Лавандовый · встроенный".into())).chain(data.pets.iter().map(|pet| (pet.id.to_string(), pet.name.clone()))).collect::<Vec<_>>(),
                    onchange: move |value: String| { remove.set(false); rename.set(None); context.update(|settings| settings.active_pet = uuid::Uuid::parse_str(&value).ok()); },
                }
            }
            div { class:"row pet-library-actions",
                match options.mode {
                    Mode::Disabled => rsx! { button { class:"button primary", disabled:busy, onclick:move |_| context.update(|s| s.mode=Mode::Visible), {tr("Включить")} } },
                    Mode::Hidden => rsx! { button { class:"button primary", disabled:busy, onclick:move |_| context.update(|s| s.mode=Mode::Visible), {tr("Показать")} } },
                    Mode::Visible => rsx! { button { class:"button", disabled:busy, onclick:move |_| context.update(|s| s.mode=Mode::Hidden), {tr("Скрыть")} } },
                }
                if options.mode != Mode::Disabled { button { class:"button", disabled:busy, onclick:move |_| context.update(|s| s.mode=Mode::Disabled), {tr("Отключить")} } }
                button { class:"button pet-add", "aria-expanded": *editing.read(), "aria-controls":"pet-import-fields", onclick:move |_| editing.toggle(),
                    crate::app::shared::icons::build_icon { name: if *editing.read() { "close" } else { "add" } }
                    if *editing.read() { "Закрыть импорт" } else { {tr("Добавить питомца")} }
                }
                if let Some(pet) = custom {
                    button { class:"button", disabled:busy, onclick:{ let current = pet.name.clone(); move |_| { rename.set(Some(current.clone())); remove.set(false); } }, {tr("Переименовать")} }
                    button { class:"button", disabled:busy, onclick:{ let id = pet.id; move |_| {
                        if !*remove.peek() { remove.set(true); return; }
                        if *context.working.peek() { return; }
                        context.working.set(true);
                        spawn_forever(async move {
                            let result = crate::services::runtime::blocking(move || { library::remove(id)?; library::load() }).await;
                            if let Ok(mut flag) = remove.try_write() { *flag = false; }
                            finish(context, result);
                        });
                    }}, if *remove.read() { "Подтвердить удаление" } else { "Удалить из каталога" } }
                }
            }
            if let Some(value) = rename.read().as_ref() && let Some(id) = options.active_pet {
                div { class:"pet-import",
                    label { "Новое имя" input { value:"{value}", maxlength:80, oninput:move |event| rename.set(Some(event.value())) } }
                    div { class:"row",
                        button { class:"button", onclick:move |_| rename.set(None), {tr("Отмена")} }
                        button { class:"button primary", disabled:busy || value.trim().is_empty(), onclick:move |_| {
                            let Some(value) = rename.peek().clone() else { return; };
                            if *context.working.peek() { return; }
                            context.working.set(true);
                            spawn_forever(async move {
                                let result = crate::services::runtime::blocking(move || { library::rename(id, &value)?; library::load() }).await;
                                if result.is_ok() && let Ok(mut field) = rename.try_write() { *field = None; }
                                finish(context, result);
                            });
                        }, "Сохранить имя" }
                    }
                }
            }
            div { class:"pet-destination",
            match &monitors {
                Ok(items) if !items.is_empty() => rsx! {
                    label { class:"pet-placement", {tr("Где живёт")}
                        crate::app::shared::select::build_select { id:"pet-destination", label:"Расположение питомца", disabled:busy,
                            value: if options.desktop { "desktop" } else { "chat" },
                            options: vec![("chat".into(), tr("В чате Xopilot").into()), ("desktop".into(), tr("На рабочем столе").into())],
                            onchange:move |value: String| context.update(|s| s.desktop = value=="desktop"),
                        }
                    }
                    if options.desktop {
                        label { "Монитор"
                            crate::app::shared::select::build_select { id:"pet-monitor", label:"Монитор питомца", disabled:busy, value: options.monitor.to_string(),
                                options: items.iter().enumerate().map(|(index, label)| (index.to_string(),label.clone())).collect::<Vec<_>>(),
                                onchange:move |value: String| if let Ok(index) = value.parse() { context.update(|s| s.monitor = index); },
                            }
                        }
                    }
                },
                Err(reason) => rsx! { p { class:"pet-hint", "Режим рабочего стола недоступен: {reason}. Можно использовать режим в чате." } },
                _ => rsx! { p { class:"pet-hint", "Монитор не найден. Питомец доступен в чате." } },
            }
            }
            details { class:"pet-help", summary { {tr("Как взаимодействовать")} }
                p { "Щёлкните по питомцу, чтобы разбудить или успокоить. Чтобы переместить его, перетащите за фигурку. Спрайт — до 24 кадр/с, движение обновляется в такт экрану." }
            }
            if *editing.read() {
                div { class:"pet-import", id:"pet-import-fields",
                    strong { "Новый питомец" }
                    label { "Имя" input { placeholder:"Необязательно", value:"{name}", maxlength:80, oninput:move |event| name.set(event.value()) } }
                    label { "PNG-атлас" input { r#type:"file", accept:".png,image/png", disabled:busy,
                        onchange:move |event| png.set(event.files().first().map(|file| file.path())) } }
                    label { "Разметка кадров"
                        crate::app::shared::select::build_select { id:"pet-import-format", label:"Разметка кадров", disabled:busy,
                            value: match current_format { Format::Grid8x11 => "preset", Format::Grid => "grid", Format::Json => "json" },
                            options: vec![("preset".into(), "Готовая сетка 8 × 11".into()), ("grid".into(), "Своя сетка PNG".into()), ("json".into(), "PNG + манифест JSON".into())],
                            onchange:move |value: String| format.set(match value.as_str() { "grid"=>Format::Grid, "json"=>Format::Json, _=>Format::Grid8x11 }),
                        }
                    }
                    match current_format {
                        Format::Grid8x11 => rsx! { p { class:"pet-hint", "PNG 1536 × 2288, без JSON. Если размер или порядок кадров отличается, выберите свою сетку." } },
                        Format::Json => rsx! {
                            label { "JSON с анимациями" input { r#type:"file", accept:".json,application/json", disabled:busy,
                                onchange:move |event| json.set(event.files().first().map(|file| file.path())) } }
                            details { summary { "Пример манифеста" }
                                pre { {r#"{"frame_width":48,"frame_height":48,"idle":{"fps":4,"frames":[0]},"walk":{"fps":8,"frames":[1,2]},"sleep":{"fps":2,"frames":[3]}}"#} }
                            }
                        },
                        Format::Grid => rsx! {
                            div { class:"pet-grid",
                                label { "Столбцы" input { inputmode:"numeric", value:"{columns}", oninput:move |e| columns.set(e.value()) } }
                                label { "Строки" input { inputmode:"numeric", value:"{rows}", oninput:move |e| rows.set(e.value()) } }
                            }
                            label { "Покой" input { value:"{idle}", oninput:move |e| idle.set(e.value()) } }
                            label { "Ходьба" input { value:"{walk}", oninput:move |e| walk.set(e.value()) } }
                            label { "Сон" input { value:"{sleep}", oninput:move |e| sleep.set(e.value()) } }
                            small { "Номера кадров через запятую, с нуля, слева направо по строкам." }
                        },
                    }
                    button { class:"button primary", disabled:busy || png.read().is_none() || (current_format==Format::Json && json.read().is_none()),
                        onclick:move |_| {
                            if *context.working.peek() { return; }
                            let Some(png) = png.peek().clone() else { return; };
                            let json = json.peek().clone();
                            let grid = if current_format == Format::Grid {
                                let parse = || -> anyhow::Result<_> { Ok(Grid {
                                    columns: columns.peek().parse()?, rows: rows.peek().parse()?,
                                    idle:Clip {fps:4,frames:numbers(&idle.peek())?}, walk:Clip {fps:8,frames:numbers(&walk.peek())?}, sleep:Clip {fps:2,frames:numbers(&sleep.peek())?},
                                }) };
                                match parse() { Ok(grid)=>Some(grid), Err(_)=> { context.error.set(Some("Введите целые номера кадров и размеры сетки".into())); return; } }
                            } else {None};
                            let name = name.peek().trim().to_owned();
                            context.working.set(true);
                            context.error.set(None);
                            spawn_forever(async move {
                                let result = crate::services::runtime::blocking(move || {
                                    let source = if let Some(grid)=grid { Import::Png(PngLayout::Manual(grid)) }
                                    else if current_format==Format::Json { Import::Json(json.as_deref().ok_or_else(|| anyhow::anyhow!("Выберите манифест JSON"))?) }
                                    else { Import::Png(PngLayout::Grid8x11) };
                                    let record = library::import(&png, (!name.is_empty()).then_some(name.as_str()), source)?;
                                    let mut catalog = library::load()?;
                                    catalog.settings.active_pet = Some(record.id);
                                    catalog.settings.mode = Mode::Visible;
                                    library::save_settings(&catalog.settings)?;
                                    Ok(catalog)
                                }).await;
                                if result.is_ok() && let Ok(mut flag) = editing.try_write() { *flag = false; }
                                finish(context, result);
                            });
                        }, if busy { "Импортируем…" } else { "Импортировать и выбрать" }
                    }
                }
            }
            if let Some(reason) = context.desktop_error.read().as_ref() { p { role:"status", "{reason}" } }
            else if *context.desktop_running.read() { p { role:"status", "Питомец на рабочем столе" } }
            if let Some(error) = error.as_ref() { p { role:"alert", "{error}" } }
            for warning in &data.warnings { p { class:"notice", "{warning}" } }
        }
    }
}
