// Файл: App/app/menu/buttons/brand.rs
// Описание: Геометрия и роли тональных кнопок навигации.
use crate::app::shared::icons;
use dioxus::prelude::*;

/// Применяет общую геометрию и цветовую роль к кнопке навигации.
#[component]
pub fn build_brand_button(
    icon: String,
    label: String,
    #[props(default)] shortcut: Option<&'static str>,
    #[props(default = "navigate".into())] role: String,
    #[props(default = 40)] size: u16,
    #[props(default)] disabled: bool,
    onclick: EventHandler<MouseEvent>,
) -> Element {
    let menu_trigger = icon == "menu";
    rsx! {
        button {
            class: "brand-button tone-{role}",
            style: "--button-size:{size}px",
            r#type: "button",
            "data-menu-trigger": menu_trigger.then_some(""),
            title: shortcut.map_or_else(|| label.clone(), |keys| format!("{label} ({keys})")),
            "aria-label": "{label}",
            "aria-keyshortcuts": shortcut.map(|keys| keys.replace("Ctrl+", "Control+")),
            disabled,
            onclick: move |event| onclick.call(event),
            icons::build_icon {
                name: icon,
            }
        }
    }
}
