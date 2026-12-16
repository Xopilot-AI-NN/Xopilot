// Описание: Прежние цвета Аква и дополнительные палитры.
pub const STYLES: &str = concat!(
    include_str!("styles/01_tokens_themes.css"),
    "\n",
    include_str!("styles/02_layout_chat.css"),
    "\n",
    include_str!("styles/03_composer_attachments.css"),
    "\n",
    include_str!("styles/04_dialogs_settings.css"),
    "\n",
    include_str!("styles/05_models_profile.css"),
    "\n",
    include_str!("styles/06_motion_activity.css"),
    "\n",
    include_str!("styles/07_android_mobile.css"),
    "\n",
    include_str!("styles/08_account_api.css"),
    "\n",
    include_str!("../chat/messages/code_block.css"),
    "\n",
    include_str!("../tasks/work_log.css"),
    "\n",
    include_str!("../tasks/team_card.css")
);
pub const THEMES: &[(&str, &str)] = &[
    ("system", "Системная · динамическая"),
    ("light", "Аква · светлая"),
    ("dark", "Аква · тёмная"),
    ("midnight", "Полночь"),
    ("ocean", "Океан"),
    ("forest", "Лес"),
    ("lavender", "Лаванда"),
    ("sunset", "Закат"),
];
