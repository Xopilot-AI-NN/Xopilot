// Описание: Прежние цвета Аква и дополнительные палитры.
pub const STYLES: &str = concat!(
    include_str!("design.css"),
    "\n",
    include_str!("../chat/messages/code_block.css"),
    "\n",
    include_str!("../tasks/work_log.css"),
    "\n",
    include_str!("../tasks/team_card.css")
);
pub const THEMES: &[(&str, &str)] = &[
    ("light", "Аква · светлая"),
    ("dark", "Аква · тёмная"),
    ("midnight", "Полночь"),
    ("ocean", "Океан"),
    ("forest", "Лес"),
    ("lavender", "Лаванда"),
    ("sunset", "Закат"),
];
