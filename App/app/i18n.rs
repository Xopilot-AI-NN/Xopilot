use super::state::{self, AppState};
use dioxus::prelude::*;

static ENGLISH: GlobalSignal<bool> =
    Signal::global(|| false);

pub fn set_english(enabled: bool) {
    *ENGLISH.write() = enabled;
}

pub fn code() -> &'static str {
    if ENGLISH() { "en" } else { "ru" }
}

pub async fn save(
    state: Signal<AppState>,
    code: String,
) -> anyhow::Result<()> {
    let enabled = code == "en";
    let store = state::store(state)?;
    crate::services::runtime::blocking(move || {
        store.with(|db| {
            db.set_setting("ui_language", &code)?;
            Ok(())
        })
    })
    .await?;
    set_english(enabled);
    Ok(())
}

// Only translate interface labels. Chat text and user-defined names stay verbatim.
pub fn chat_title(title: &str) -> &str {
    if title == "Новый чат" {
        tr(title)
    } else {
        title
    }
}

pub fn message_count(
    count: impl std::fmt::Display,
) -> String {
    if ENGLISH() {
        format!("Standard chat · Messages: {count}")
    } else {
        format!("Обычный чат · сообщений: {count}")
    }
}

pub fn chat_subtitle(
    workspace_name: Option<&str>,
    count: impl std::fmt::Display,
) -> String {
    if let Some(name) =
        workspace_name.filter(|n| !n.trim().is_empty())
    {
        if ENGLISH() {
            format!("{name} · Messages: {count}")
        } else {
            format!("{name} · сообщений: {count}")
        }
    } else {
        message_count(count)
    }
}

pub fn tr(label: &str) -> &str {
    if dioxus::core::Runtime::try_current().is_some()
        && ENGLISH()
    {
        english(label)
    } else {
        label
    }
}

pub fn english(label: &str) -> &str {
    match label {
        "Завершите вход в Claude Code, затем проверьте подключение." => {
            "Finish signing in through Claude Code, then check the connection."
        }
        "Claude Code открыт в отдельном терминале." => {
            "Claude Code opened in a separate terminal."
        }
        "Не удалось запустить Claude Code. Проверьте установку CLI, терминал и папку проекта." => {
            "Could not start Claude Code. Check the CLI installation, terminal and project directory."
        }
        "Вход и работа с проектом проходят в официальном CLI. Xopilot не хранит токены Claude Code." => {
            "Sign in and work on your project through the official CLI. Xopilot does not store Claude Code tokens."
        }
        "Claude Code, Codex, OpenRouter и другие провайдеры" => {
            "Claude Code, Codex, OpenRouter and other providers"
        }
        "Проверить Claude Code" => {
            "Check Claude Code"
        }
        "Открыть в Claude Code" => {
            "Open in Claude Code"
        }
        "Для запуска выберите проект с локальной папкой." => {
            "Select a project with a local directory to start."
        }
        "Войти в Claude Code" => {
            "Sign in to Claude Code"
        }
        "Установите официальный Claude Code в ~/.local/bin или системный каталог." => {
            "Install the official Claude Code CLI in ~/.local/bin or a system directory."
        }
        "В Claude Code не выполнен вход." => {
            "Signed out of Claude Code."
        }
        "Подключено" => "Connected",
        "Сначала сохраните черновик" => {
            "Save your draft first"
        }
        "Восстановить текст" => {
            "Restore text"
        }
        "Текущее сохранение" => {
            "Current save"
        }
        "Код проекта" => "Project code",
        "Создать кодовый Canvas" => {
            "Create code canvas"
        }
        "Для запуска выберите «Рядом» или «Предпросмотр» в Canvas. Код выполняется на устройстве." => {
            "In Canvas, choose Split or Preview to run code on this device."
        }
        "Запуск файла" => "Run file",
        "Локальный запуск" => {
            "Local execution"
        }
        "Язык кода" => "Code language",
        "Код превышает 128 КиБ" => {
            "Code exceeds 128 KiB"
        }
        "Выберите язык для запуска" => {
            "Select a language to run"
        }
        "Откройте файл Rhai, Rust, Python, JavaScript или TypeScript в редакторе." => {
            "Open a Rhai, Rust, Python, JavaScript or TypeScript file in the editor."
        }
        "Запускается копия из редактора без доступа к папке проекта." => {
            "Runs a copy from the editor without access to the project folder."
        }
        "Свернуть действия" => {
            "Collapse actions"
        }
        "Показать все действия" => {
            "Show all actions"
        }
        "Буфер обмена недоступен" => {
            "Clipboard unavailable"
        }
        "Этот язык можно редактировать, но нельзя запускать" => {
            "This language supports editing only"
        }
        "Запустить сохранённую версию" => {
            "Run saved version"
        }
        "Проверяем песочницу…" => {
            "Checking sandbox…"
        }
        "Изменения со строки" => {
            "Changes from line"
        }
        "результат предыдущей версии" => {
            "previous result"
        }
        "код завершения" => "exit code",
        "Превышен лимит" => "Limit exceeded",
        "Завершено" => "Completed",
        "Загрузка…" => "Loading…",
        "Восстановить в редакторе" => {
            "Restore to editor"
        }
        "Предыдущих версий нет" => {
            "No previous versions"
        }
        "Открыть редактор блока кода" => {
            "Open code editor"
        }
        "Редактор блока кода" => {
            "Code editor"
        }
        "Имя файла кода" => "Code file name",
        "Отмена экспорта" => "Cancel export",
        "Сохранить файл" => "Save file",
        "Имя файла" => "File name",
        "ИИ предложил новую версию. Ваш код не изменён." => {
            "AI suggested a revision. Your code is unchanged."
        }
        "Отбросить правки" => {
            "Discard edits"
        }
        "Отбросить несохранённые правки?" => {
            "Discard unsaved edits?"
        }
        "▶ Запустить" => "▶ Run",
        "Сохранить и запустить" => {
            "Save and run"
        }
        "Сравнить с исходным" => {
            "Compare with original"
        }
        "Вернуть исходник" => {
            "Restore original"
        }
        "Исправить с ИИ" => "Fix with AI",
        "Посмотреть правку ИИ" => {
            "Review AI suggestion"
        }
        "Выполняется…" => "Running…",
        "Блок" => "Block",
        "К строке ошибки" => "Go to error",
        "Отменить замену" => {
            "Undo replacement"
        }
        "История версий" => "Version history",
        "Закрыть редактор" => "Close editor",
        "Вставить в редактор" => {
            "Apply to editor"
        }
        "Версия" => "Version",
        "Стандартный ввод" => {
            "Standard input"
        }
        "Один аргумент на строку" => {
            "One argument per line"
        }
        "Заданы" => "Set",
        "Параметры запуска" => {
            "Run options"
        }
        "Ввод передаётся при запуске программы." => {
            "Input is sent when the program starts."
        }
        "Zapcode: подмножество JS и TS с argv и stdin. Без Node.js и браузера." => {
            "Zapcode runs a subset of JS and TS with argv and stdin. No Node.js or browser APIs."
        }
        "Monty: подмножество Python с argv и stdin. Без установки пакетов." => {
            "Monty runs a subset of Python with argv and stdin. No package installation."
        }
        "Subrust: fn main(), println! с i32 и строками. Без Cargo, ввода и библиотек." => {
            "Subrust supports fn main() and println! with i32 and strings. No Cargo, input or libraries."
        }
        "В коде доступны argv и stdin." => {
            "Use argv and stdin in your code."
        }
        "ток/с" => "tokens/s",
        "специалисты" => "specialists",
        "Обновления памяти" => {
            "Memory updates"
        }
        "Запросы к модели" => {
            "Model requests"
        }
        "Скопировано" => "Copied",
        "Поток прерван · неполный ответ" => {
            "Stream interrupted · incomplete reply"
        }
        "Ответ остановлен · неполный ответ" => {
            "Stopped · incomplete reply"
        }
        "Время ответа" => "Response time",
        "Ответ: нет данных о токенах" => {
            "Output: token count unavailable"
        }
        "Пока нет завершённых запросов в этом чате." => {
            "No completed requests in this chat yet."
        }
        "Пока нет данных о завершённом запросе." => {
            "No completed request data yet."
        }
        "Токены суммируются по всем вызовам, включая подготовку дополнительных реплик." => {
            "Token counts include all calls, including follow-up preparation."
        }
        "Время запроса" => "Request time",
        "Источник лимита" => "Limit source",
        "Клиент не задаёт резерв под ответ; его ограничивает сервер." => {
            "The server sets the reply limit. The client reserves no tokens."
        }
        "На вход при максимальном ответе: до" => {
            "Input with maximum reply length: up to"
        }
        "ток. под ответ (лимит клиента)." => {
            "tokens reserved for the reply (client limit)."
        }
        "До" => "Up to",
        "Лимит контекста неизвестен." => {
            "Context limit unknown."
        }
        "Сверх лимита" => "Over limit",
        "Мониторинг токенов" => {
            "Token usage"
        }
        "Окно модели по данным API" => {
            "Context window reported by the API"
        }
        "Лимит входа модели" => {
            "Model input limit"
        }
        "Лимит сервера" => "Server limit",
        "Лимит контекста" => "Context limit",
        "Лимит входа (полное окно неизвестно)" => {
            "Input limit (full context unknown)"
        }
        "Данные последнего ответа API" => {
            "Last API response"
        }
        "Настройка LiteRT" => "LiteRT settings",
        "Вход включает служебные инструкции и результаты инструментов. В заголовке после ответа показана оценка чата и черновика." => {
            "Input includes system instructions and tool results. After a reply the header estimates the chat and draft."
        }
        "Оценка с учётом базового системного промпта (без вложений, памяти и сжатия истории)." => {
            "Estimate including the base system prompt (before attachments, memory and history compression)."
        }
        "Текущий вызов модели" => {
            "Current model call"
        }
        "Оценка входа и поступившего текста без медиатокенов." => {
            "Estimated input and streamed text excluding media tokens."
        }
        "Чат и черновик" => "Chat and draft",
        "Оценка текста на входе модели, без медиатокенов." => {
            "Estimated input text, excluding media tokens."
        }
        "Снимок LiteRT после последнего вызова; ответ уже входит в это число." => {
            "LiteRT usage after the last call, including the reply."
        }
        "Занято после ответа" => {
            "Used after reply"
        }
        "Провайдер сообщил объём отправленного контекста, без ответа." => {
            "Context size reported by the provider, excluding the reply."
        }
        "Последний измеренный объём контекста от провайдера плюс оценка черновика." => {
            "Last context size reported by the provider plus the estimated draft size."
        }
        "Вход для основного ответа" => {
            "Input for the main reply"
        }
        "Сессия и черновик" => {
            "Session and draft"
        }
        "Свободно до ответа" => {
            "Available before reply"
        }
        "Остаток входа после резерва" => {
            "Remaining input after reservation"
        }
        "Свободно после ответа" => {
            "Available after reply"
        }
        "Остаток входа" => "Remaining input",
        "и ещё" => "and more:",
        "Точность: часть значений — оценка по объёму текста, не токенизатор" => {
            "Accuracy: some values are estimated from text length"
        }
        "По моделям" => "By model",
        "В среднем за время вызовов" => {
            "Average over all calls"
        }
        "Время вызовов модели" => {
            "Model runtime"
        }
        "Запросов" => "Requests",
        "Точность" => "Accuracy",
        "оценки по объёму текста, не токенизатор" => {
            "estimates based on text length"
        }
        "ответ — оценка по объёму текста (не токенизатор)" => {
            "output estimated from text length"
        }
        "вход — оценка по объёму текста (не токенизатор)" => {
            "input estimated from text length"
        }
        "точный подсчёт" => "exact count",
        "Скорость обработки входа" => {
            "Input processing speed"
        }
        "Скорость с учётом ожидания" => {
            "Speed including wait time"
        }
        "Скорость генерации" => {
            "Generation speed"
        }
        "Вызовов модели" => "Model calls",
        "Учтено" => "Counted",
        "Всего" => "Total",
        "Ответ" => "Output",
        "Вход" => "Input",
        "тыс." => "K",
        "млн" => "M",
        "млрд" => "B",
        "ток." => "tokens",
        "Мышление" => "Thinking",
        "Думал" => "Thought for",
        "Думает" => "Thinking",
        "с" => "s",
        "шагов" => "steps",
        "шага" => "steps",
        "шаг" => "step",
        "Например: отвечай по-русски и начинай с краткого вывода." => {
            "For example, reply in English and start with a short summary."
        }
        "Главное меню" => "Main menu",
        "Меню" => "Menu",
        "Открыть меню" => "Open menu",
        "Закрыть меню" => "Close menu",
        "Навигация и ваши чаты" => {
            "Navigation and chats"
        }
        "Новый чат" => "New chat",
        "Рабочие пространства" => {
            "Workspaces"
        }
        "Чаты" => "Chats",
        "Материалы" => "Materials",
        "Защищённые чаты" => {
            "Protected chats"
        }
        "Настройки" => "Settings",
        "Аккаунт" => "Account",
        "Закрепить" => "Pin",
        "Открепить" => "Unpin",
        "Все проекты" => "All projects",
        "Поиск пространств" => {
            "Search workspaces"
        }
        "Новое пространство" => {
            "New workspace"
        }
        "Ваши чаты" => "Your chats",
        "Все чаты" => "All chats",
        "Найти чат" => "Find a chat",
        "Поиск по чатам" => "Search chats",
        "Обычный чат" => "Standard chat",
        "Сообщения" => "Messages",
        "Редактировать чат" => "Edit chat",
        "Перенести в проект" => {
            "Move to project"
        }
        "Панель проекта" => "Project panel",
        "Поиск в чате" => "Search chat",
        "Действия чата" => "Chat actions",
        "Действия" => "Actions",
        "В этом чате" => "In this chat",
        "Редактировать и перенести чат" => {
            "Edit or move chat"
        }
        "Закладки" => "Bookmarks",
        "К последним сообщениям" => {
            "Jump to latest"
        }
        "Экспортировать чат" => {
            "Export chat"
        }
        "Инструменты" => "Tools",
        "Шаблоны запросов" => {
            "Prompt templates"
        }
        "Удалить чат" => "Delete chat",
        "Удалить чат?" => "Delete chat?",
        "Чат и его сообщения будут удалены. Остальные чаты сохранятся." => {
            "This chat and its messages will be deleted. Other chats will be kept."
        }
        "Поиск по сообщениям" => {
            "Search messages"
        }
        "Поиск в закладках" => {
            "Search bookmarks"
        }
        "Закрыть поиск" => "Close search",
        "Закладок пока нет" => {
            "No bookmarks yet"
        }
        "Ничего не найдено" => "No results",
        "Добавьте сообщение в закладки через его меню." => {
            "Use a message’s menu to bookmark it."
        }
        "Попробуйте другой запрос." => {
            "Try a different search."
        }
        "С чего начнём?" => {
            "Where shall we start?"
        }
        "Выберите модель из каталога или подключите своего провайдера." => {
            "Choose a model from the catalog or connect your provider."
        }
        "Выбрать модель" => "Choose model",
        "Активная модель" => "Active model",
        "Шаблоны" => "Templates",
        "Таймер ИИ" => "AI timer",
        "Напишите вопрос, прикрепите файл или начните голосовой разговор." => {
            "Ask a question, attach a file or start a voice conversation."
        }
        "Уточнение обработано" => {
            "Follow-up processed"
        }
        "Готовятся дополнительные реплики…" => {
            "Preparing follow-ups…"
        }
        "Вниз" => "Down",
        "Отмена" => "Cancel",
        "Удалить" => "Delete",
        "Да" => "Yes",
        "Остановить задачу" => "Stop task",
        "Отклонить" => "Decline",
        "Разрешить действие" => {
            "Allow action"
        }
        "Название чата" => "Chat title",
        "Расположение / Перенести в" => {
            "Location / Move to"
        }
        "Название нового пространства" => {
            "New workspace name"
        }
        "Обычные чаты (без проекта)" => {
            "Standard chats (no project)"
        }
        "Создать новое пространство…" => {
            "Create workspace…"
        }
        "Сохранить" => "Save",
        "Сохранение…" => "Saving…",
        "В работе" => "In progress",
        "Новый ответ" => "New reply",
        "Выбор модели" => "Choose model",
        "Модель не выбрана" => {
            "No model selected"
        }
        "Модель" => "Model",
        "Доверие к локальному HTTP" => {
            "Local HTTP trust"
        }
        "Доверять этому HTTP-адресу?" => {
            "Trust this HTTP address?"
        }
        "Сообщения и API-ключ, если он задан, передаются без шифрования. Подтверждайте только для своего сервера в доверенной сети." => {
            "Messages and any API key are sent unencrypted. Only confirm for your own server on a trusted network."
        }
        "Назад" => "Back",
        "Доверять и выбрать" => {
            "Trust and select"
        }
        "Готовые модели" => "Ready models",
        "Поиск готовых моделей" => {
            "Search ready models"
        }
        "Поиск моделей" => "Search models",
        "Провайдер модели" => {
            "Model provider"
        }
        "Из файла" => "From file",
        "Импорт модели из файла" => {
            "Import model from file"
        }
        "Импорт модели…" => "Importing…",
        "Все провайдеры" => "All providers",
        "Цитировать" => "Quote",
        "Цитировать выделенный текст" => {
            "Quote selected text"
        }
        "Локальные модели" => "Local models",
        "Сменить модель можно после завершения текущего действия." => {
            "You can change models when the current action finishes."
        }
        "Не удалось загрузить сохранённые API-модели." => {
            "Could not load saved API models."
        }
        "Повторить загрузку" => {
            "Retry download"
        }
        "Загружаем модели…" => {
            "Loading models…"
        }
        "Готовых моделей пока нет. Скачайте модель или подключите API в каталоге." => {
            "No models yet. Download a model or connect an API in the catalog."
        }
        "Модели не найдены" => {
            "No models found"
        }
        "Доступные модели" => {
            "Available models"
        }
        "Требуется доверие к HTTP" => {
            "HTTP trust required"
        }
        "Уровень мышления" => {
            "Reasoning effort"
        }
        "Каталог моделей" => "Model catalog",
        "Напишите сообщение…" => {
            "Write a message…"
        }
        "Опишите изображение…" => {
            "Describe the image…"
        }
        "Описание изображения" => {
            "Image description"
        }
        "Сообщение" => "Message",
        "Убрать ответ" => "Remove reply",
        "Убрать вложение" => {
            "Remove attachment"
        }
        "Прикрепить файл или материал" => {
            "Attach a file or material"
        }
        "Добавить материал" => {
            "Add attachment"
        }
        "Отправить сообщение" => {
            "Send message"
        }
        "Остановить ответ" => {
            "Stop response"
        }
        "Остановить запись" => {
            "Stop recording"
        }
        "Отменить распознавание" => {
            "Cancel transcription"
        }
        "Диктовка" => "Dictation",
        "Чат" => "Chat",
        "Агент · ручной" => "Agent · manual",
        "Агент · безопасный" => {
            "Agent · safe"
        }
        "Агент · авто" => "Agent · auto",
        "Агентность" => "Agent mode",
        "Режим работы" => "Mode",
        "Режим работы: Обычный чат" => {
            "Mode: Standard chat"
        }
        "Модель сама использует инструменты и редактирует Canvas" => {
            "The model uses tools and edits Canvas directly"
        }
        "Адаптивный агент" => {
            "Adaptive agent"
        }
        "Координатор сам подбирает инструменты, специалистов и проверки" => {
            "The coordinator chooses tools, specialists and checks"
        }
        "Разрешения" => "Permissions",
        "Ручной режим" => "Manual",
        "Безопасный режим" => "Safe",
        "Автономный режим" => "Autonomous",
        "Подтверждение перед любыми действиями с проектом, сетью и системой." => {
            "Confirm all project, network and system actions."
        }
        "Свободное чтение и анализ; изменения, код и управление ПК — с подтверждением." => {
            "Read and analyze freely. Confirm changes, code execution and PC control."
        }
        "Обратимые правки в рабочем пространстве без пауз; чувствительные операции — с подтверждением." => {
            "Allow reversible workspace edits. Confirm sensitive actions."
        }
        "Личное" => "Personal",
        "Профиль и аккаунт" => {
            "Profile and account"
        }
        "Имя и статистика использования" => {
            "Name and usage statistics"
        }
        "Персонализация" => "Personalization",
        "Кастомный фон" => "Custom background",
        "Выбрать изображение" => {
            "Choose image"
        }
        "Затемнение" => "Dimming",
        "Размытие" => "Blur",
        "Непрозрачность фона" => {
            "Background opacity"
        }
        "Изображение и оформление" => {
            "Image and appearance"
        }
        "Восстановить стандартный фон" => {
            "Restore default background"
        }
        "Тема, язык ответов, ускорение ИИ и голос Live" => {
            "Theme, interface and reply languages, AI acceleration and Live voice"
        }
        "Модели и подключения" => {
            "Models and connections"
        }
        "Модели" => "Models",
        "Выбор, загрузка и импорт локальных моделей" => {
            "Choose, download and import local models"
        }
        "Подключить API" => "Connect API",
        "OneFast, Google AI Studio, OpenRouter или свой сервер" => {
            "OneFast, Google AI Studio, OpenRouter or your own server"
        }
        "Интеграции" => "Integrations",
        "Подключения партнёров, модели и баланс" => {
            "Partner connections, models and balance"
        }
        "Данные и память" => "Data and memory",
        "Хранилище" => "Storage",
        "Объём локальных данных, чаты и модели" => {
            "Local storage, chats and models"
        }
        "Конфиденциальность" => "Privacy",
        "Шифрование, память и передача данных" => {
            "Encryption, memory and data sharing"
        }
        "История" => "History",
        "Просмотр, поиск и удаление чатов" => {
            "Browse, search and delete chats"
        }
        "Память обо мне" => "Memory",
        "Инструкции и сохранённые сведения" => {
            "Instructions and saved information"
        }
        "Приложение" => "Application",
        "Обновления" => "Updates",
        "Проверка обновлений и список изменений" => {
            "Check for updates and view changes"
        }
        "О приложении" => "About",
        "Версия, описание и разработчик" => {
            "Version, description and developer"
        }
        "Поиск настроек" => "Settings search",
        "Поиск по настройкам" => {
            "Search settings"
        }
        "Очистить поиск настроек" => {
            "Clear settings search"
        }
        "Ничего не найдено. Попробуйте другое слово, например «модели» или «память»." => {
            "No matches. Try “models” or “memory”."
        }
        "Параметры приложения" => {
            "Application settings"
        }
        "Мои шаблоны" => "My templates",
        "Модель чата" => "Chat model",
        "Подключение API" => "API connection",
        "Назад к настройкам" => {
            "Back to settings"
        }
        "Закрыть окно" => "Close window",
        "Изменения применяются сразу" => {
            "Changes take effect immediately"
        }
        "Сохраните изменения перед закрытием" => {
            "Save changes before closing"
        }
        "Закрыть выпадающее меню" => {
            "Close menu"
        }
        "Язык интерфейса" => {
            "Interface language"
        }
        "Внешний вид" => "Appearance",
        "Тема оформления" => "Theme",
        "Семь палитр для чата и всех окон" => {
            "Color schemes for chat and dialogs"
        }
        "Системная · динамическая" => {
            "System · dynamic"
        }
        "Аква · светлая" => "Aqua · light",
        "Аква · тёмная" => "Aqua · dark",
        "Полночь" => "Midnight",
        "Океан" => "Ocean",
        "Лес" => "Forest",
        "Лаванда" => "Lavender",
        "Закат" => "Sunset",
        "Язык ответов ИИ" => {
            "AI response language"
        }
        "Предпочтительный язык обычного чата и Live" => {
            "Preferred language for chat and Live"
        }
        "Автоназвание чата" => {
            "Automatic chat titles"
        }
        "Генерировать короткое название по первому сообщению в чате" => {
            "Generate a short title from the first message"
        }
        "ИИ и Live" => "AI and Live",
        "Сохранённые сведения, предпочтения и управление памятью" => {
            "Manage saved facts, preferences and memory"
        }
        "Устройство вычислений" => {
            "Compute device"
        }
        "Ускорение ИИ" => "AI acceleration",
        "Автоматически · GPU / CPU" => {
            "Automatic · GPU / CPU"
        }
        "Авто выбирает GPU при достаточной памяти и переходит на CPU при нехватке или ошибке. История хранится отдельно в SQLCipher." => {
            "Auto selects the GPU when memory permits and falls back to CPU on errors or low memory. SQLCipher stores history separately."
        }
        "Основная модель для обычных сообщений." => {
            "Default model for chat messages."
        }
        "Модель Live" => "Live model",
        "Как в чате" => "Same as chat",
        "Модель недоступна" => {
            "Model unavailable"
        }
        "Для звонков и диктовки выберите установленную или подключённую модель с поддержкой аудио. Выбор применяется со следующего звонка." => {
            "Choose an installed or connected audio-capable model for calls and dictation. Changes apply to the next call."
        }
        "Выберите аудиомодель" => {
            "Choose an audio model"
        }
        "Внешний редактор" => {
            "External editor"
        }
        "Редактор для открытия файлов по умолчанию на Desktop." => {
            "Default desktop file editor."
        }
        "Питомцы" => "Pets",
        "Выберите персонажа, добавьте свой атлас и настройте, где он будет жить." => {
            "Choose a pet, import a sprite sheet and pick where it lives."
        }
        "Голос Live" => "Live voice",
        "Проверить голос" => "Test voice",
        "Базовый голос" => "Default voice",
        "Личные инструкции" => {
            "Custom instructions"
        }
        "Задайте правила и стиль ответов для будущих разговоров." => {
            "Set preferences for future conversations."
        }
        "Личные инструкции для модели" => {
            "Custom instructions for the model"
        }
        "Сохранить инструкции" => {
            "Save instructions"
        }
        "Перейти к исходному сообщению" => {
            "Go to original message"
        }
        "Текст сообщения" => "Message text",
        "Изменить сообщение" => {
            "Edit message"
        }
        "Копировать" => "Copy",
        "Действия сообщения" => {
            "Message actions"
        }
        "Ответить" => "Reply",
        "Создать ветку отсюда" => {
            "Branch from here"
        }
        "Убрать закладку" => {
            "Remove bookmark"
        }
        "В закладки" => "Bookmark",
        "Изменить" => "Edit",
        "В закладках" => "Bookmarked",
        "Удалить сообщение?" => {
            "Delete message?"
        }
        "Повторить запрос" => {
            "Retry request"
        }
        "Повторить" => "Retry",
        "Пишу в Canvas" => "Writing in Canvas",
        "Из кэша" => "Cached input",
        "Из кэша за сессию" => {
            "Cached this session"
        }
        "Размышляю" => "Thinking",
        "Размышлял" => "Thought",
        "Память извлечена" => {
            "Memory retrieved"
        }
        "Чтение памяти" => "Reading memory",
        "Память обновлена" => {
            "Memory updated"
        }
        "Запись удалена" => "Entry deleted",
        "Список прошлых чатов" => {
            "Recent chats"
        }
        "Продолжить в этом же сообщении" => {
            "Continue in this message"
        }
        "Анализирую запрос" => {
            "Analyzing request"
        }
        "Продолжить" => "Resume",
        "Пауза" => "Pause",
        "Готово" => "Done",
        "Думает…" => "Thinking…",
        "Пишет ответ" => "Writing reply",
        "На паузе" => "Paused",
        "Подтверждение" => "Approval",
        "Остановка" => "Stopping",
        "Остановлено" => "Stopped",
        "Ошибка" => "Error",
        "Запрос к модели" => "Model request",
        "Результат" => "Result",
        "Аргументы" => "Arguments",
        "Токены" => "Tokens",
        "Контекст модели" => "Model context",
        "Использование лимита" => {
            "Context usage"
        }
        "Последний запрос" => "Last request",
        "Сессия чата" => "Chat session",
        "Закрыть Live" => "Close Live",
        "Live — голосовой разговор" => {
            "Live voice chat"
        }
        "Останавливаю…" => "Stopping…",
        "Микрофон выключен" => {
            "Microphone off"
        }
        "Слушаю…" => "Listening…",
        "Распознаю речь…" => "Transcribing…",
        "ИИ отвечает…" => "AI is answering…",
        "Озвучиваю ответ…" => "Speaking…",
        "3D-питомец" => "3D pet",
        "3D-питомец Live" => "Live 3D pet",
        "Помахать" => "Wave",
        "Загрузить VRM" => "Load VRM",
        "Вернуть встроенного питомца" => {
            "Restore default pet"
        }
        "Рыжик" => "Ginger",
        "Запрашиваю доступ…" => {
            "Requesting access…"
        }
        "Камера включена" => "Camera on",
        "Экран демонстрируется" => {
            "Sharing screen"
        }
        "Перебивать" => "Interrupt",
        "Голос включён" => "Voice on",
        "Голос выключен" => "Voice off",
        "Камера недоступна в этой версии WebView" => {
            "Camera unavailable in this WebView"
        }
        "Демонстрация экрана" => {
            "Share screen"
        }
        "Захват экрана недоступен в этой версии WebView" => {
            "Screen sharing unavailable in this WebView"
        }
        "Слушать во время ответа. При эхо используйте наушники." => {
            "Listen while responding. Use headphones to prevent echo."
        }
        "Промежуточная расшифровка требует дополнительных запросов к аудиомодели. Для перебивания лучше использовать наушники." => {
            "Interim transcription sends extra requests to the audio model. Use headphones for interruptions."
        }
        "Кадр с камеры или экрана сохраняется в чате. Видео и звук экрана не передаются." => {
            "A captured frame stays in the chat. Video and system audio are never sent."
        }
        "Камера и захват экрана недоступны в этой версии WebView." => {
            "This WebView does not support camera or screen sharing."
        }
        "Управление Live" => "Live controls",
        "Голосовой разговор" => {
            "Voice chat"
        }
        "Закрыть панель" => "Close panel",
        "Закрыть панель Live" => {
            "Close Live panel"
        }
        "Предпросмотр захвата" => {
            "Capture preview"
        }
        "Отключить захват" => "Stop capture",
        "Субтитры" => "Captions",
        "Здесь появятся субтитры разговора" => {
            "Conversation captions will appear here"
        }
        "Вы" => "You",
        "ИИ" => "AI",
        "Остановить" => "Stop",
        "Начать разговор" => {
            "Start conversation"
        }
        "Звук, субтитры и захват" => {
            "Audio, captions and capture"
        }
        "Голос" => "Voice",
        "Камера" => "Camera",
        "Экран" => "Screen",
        "Закрыть сообщение" => {
            "Dismiss message"
        }
        "Несохранённые изменения" => {
            "Unsaved changes"
        }
        "Отбросить изменения?" => {
            "Discard changes?"
        }
        "В форме есть несохранённые изменения." => {
            "This form has unsaved changes."
        }
        "Остаться" => "Stay",
        "Отбросить и перейти" => {
            "Discard and continue"
        }
        "Уведомления приложения" => {
            "App notifications"
        }
        "Открыть" => "Open",
        "Закрыть" => "Close",
        "Создать" => "Create",
        "Название" => "Name",
        "Поиск" => "Search",
        "Скачать" => "Download",
        "Загрузить" => "Upload",
        "Добавить" => "Add",
        "Выбрать" => "Select",
        "Проверить подключение" => {
            "Test connection"
        }
        "Сохранить модель" => "Save model",
        "Ключ API" => "API key",
        "Новый документ" => "New document",
        "Действия Canvas" => "Canvas actions",
        "Сохранить (Ctrl/⌘+S)" => {
            "Save (Ctrl/⌘+S)"
        }
        "Документ" => "Document",
        "Редактор Canvas" => "Canvas editor",
        "Предпросмотр" => "Preview",
        "Отменить правку" => "Undo",
        "Повторить правку" => "Redo",
        "В черновик чата" => {
            "Add to chat draft"
        }
        "Жирный текст" => "Bold",
        "Курсив" => "Italic",
        "Моноширинный текст" => {
            "Monospace"
        }
        "Копировать код" => "Copy code",
        "Скачать код" => "Download code",
        "В Canvas" => "Open in Canvas",
        "Редактировать код" => "Edit code",
        "Блок кода" => "Code block",
        "Редактор" => "Editor",
        "Рядом" => "Side by side",
        "Изменения" => "Changes",
        "Выполняется" => "Running",
        "Не выполнено" => "Failed",
        "Прервано" => "Interrupted",
        "Нужно разрешение" => {
            "Approval required"
        }
        "Локальный профиль" => {
            "Local profile"
        }
        "Имя пользователя" => "Username",
        "Изменить имя" => "Edit name",
        "На этом устройстве" => {
            "On this device"
        }
        "Локальная статистика" => {
            "Local statistics"
        }
        "данных" => "of data",
        "Действия питомца" => "Pet actions",
        "Скрыть питомца" => "Hide pet",
        "Показать питомца" => "Show pet",
        "Включить питомца" => "Enable pet",
        "Разбудить" => "Wake up",
        "Уложить спать" => "Put to sleep",
        "Настроить питомцев" => {
            "Pet settings"
        }
        "Настройки питомцев" => {
            "Pet settings"
        }
        "Мои питомцы" => "My pets",
        "Выберите персонажа или загрузите свой атлас." => {
            "Choose a pet or import your sprite sheet."
        }
        "Персонаж" => "Character",
        "Выбрать питомца" => "Select pet",
        "Показать" => "Show",
        "Скрыть" => "Hide",
        "Переименовать" => "Rename",
        "Отключить" => "Disconnect",
        "Включить" => "Enable",
        "Добавить питомца" => "Add pet",
        "Где живёт" => "Location",
        "В чате Xopilot" => "In Xopilot chat",
        "На рабочем столе" => {
            "On the desktop"
        }
        "Как взаимодействовать" => {
            "How to interact"
        }
        "Редактор по умолчанию" => {
            "Default editor"
        }
        "Проверить наличие" => {
            "Check availability"
        }
        "Проверяем…" => "Checking…",
        "Сохраняем…" => "Saving…",
        "Скачать и включить Piper · Руслан" => {
            "Download and enable Piper · Ruslan"
        }
        "Linux: базовый eSpeak NG. Дополнительно Piper с голосом Руслан (CC BY-NC-SA 4.0, некоммерческое использование). Android и Windows: локальный системный голос." => {
            "Linux uses eSpeak NG or the optional Piper Ruslan voice (CC BY-NC-SA 4.0, noncommercial use). Android and Windows use the local system voice."
        }
        "Piper: около 63 МБ для голоса, нативный движок около 26 МБ. Условия голоса: CC BY-NC-SA 4.0." => {
            "Piper uses about 63 MB for the voice and 26 MB for the engine. Voice license CC BY-NC-SA 4.0."
        }
        "Сортировка моделей" => {
            "Sort models"
        }
        "Готовые сначала" => "Ready first",
        "По названию" => "By name",
        "По размеру" => "By size",
        "Категории моделей" => {
            "Model categories"
        }
        "Все" => "All",
        "Готовые" => "Ready",
        "Локальные" => "Local",
        "Список моделей" => "Model list",
        "Показывать скрытые" => {
            "Show hidden"
        }
        "Модели не найдены. Попробуйте другое название." => {
            "No models found. Try another name."
        }
        "Нет сохранённых API-моделей." => {
            "No saved API models."
        }
        "Здесь появятся готовые модели после импорта, загрузки или подключения API." => {
            "Models appear here after import, download or API setup."
        }
        "Модели подключённых провайдеров" => {
            "Connected providers’ models"
        }
        "Активна" => "Active",
        "Активен" => "Active",
        "Выбрана" => "Selected",
        "Настроить" => "Configure",
        "Скрыть модель" => "Hide model",
        "Показать модель" => "Show model",
        "Освободить память" => {
            "Free memory"
        }
        "Загрузка моделей продолжается после закрытия окна." => {
            "Downloads continue when you close this window."
        }
        "Добавить аккаунт" => "Add account",
        "API-ключи провайдера" => {
            "Provider API keys"
        }
        "мин" => "min",
        "Автопереключение" => "Auto switch",
        "Пробует доступные ключи по очереди и запоминает рабочий" => {
            "Tries available keys in order and remembers the working one"
        }
        "Вручную" => "Manual",
        "Используется только выбранный ключ" => {
            "Uses only the selected key"
        }
        "Активный" => "Active",
        "Сделать активным" => "Set active",
        "Название дополнительного ключа" => {
            "Backup key name"
        }
        "Например, Аккаунт 2 или Запасной" => {
            "For example, Account 2 or Backup"
        }
        "Дополнительный API-ключ" => {
            "Additional API key"
        }
        "Добавить ключ" => "Add key",
        "Ключ добавлен к провайдеру." => {
            "Key added to provider."
        }
        "Название подключения" => {
            "Connection name"
        }
        "Например, Личный или Рабочий" => {
            "For example, Personal or Work"
        }
        "Новое подключение" => {
            "New connection"
        }
        "Модели подключённого провайдера появятся в разделе «Модели» и в меню чата." => {
            "Connected models appear in Models and in the chat menu."
        }
        "Подключённые провайдеры" => {
            "Connected providers"
        }
        "Не удалось загрузить сохранённые подключения" => {
            "Could not load saved connections"
        }
        "Провайдер" => "Provider",
        "Параметры подключения" => {
            "Connection settings"
        }
        "Адрес API" => "API address",
        "API-ключ OneFast" => "OneFast API key",
        "API-ключ" => "API key",
        "Ключ сохранён · для замены введите новый" => {
            "Key saved · enter a new one to replace it"
        }
        "Вставьте секретный ключ" => {
            "Paste your secret key"
        }
        "Скрыть ключ" => "Hide key",
        "Показать ключ" => "Show key",
        "Личный кабинет OneFast" => {
            "OneFast account"
        }
        "Получить API-ключ в OneFast" => {
            "Get a OneFast API key"
        }
        "Доверять HTTP в частной сети" => {
            "Trust HTTP on a private network"
        }
        "Разрешайте HTTP только для собственного сервера в доверенной сети. Сообщения и ключ передаются без шифрования." => {
            "Only allow HTTP for your own server on a trusted network. Messages and keys are sent unencrypted."
        }
        "Идентификатор модели" => {
            "Model ID"
        }
        "Загружаем каталог…" => {
            "Loading catalog…"
        }
        "Добавить модель" => "Add model",
        "Обновить каталог" => {
            "Refresh catalog"
        }
        "Подключить провайдера" => {
            "Connect provider"
        }
        "Открыть модели" => "Open models",
        "Ключ будет удалён, модели станут недоступны. История чатов сохранится." => {
            "The key will be deleted and models will become unavailable. Chat history will be kept."
        }
        "Отключить провайдера" => {
            "Disconnect provider"
        }
        "Вид Canvas" => "Canvas type",
        "Вид" => "Type",
        "Новый Canvas" => "New Canvas",
        "Новый" => "New",
        "Текст / Markdown" => "Text / Markdown",
        "Таблица" => "Table",
        "Код" => "Code",
        "Веб-сайт (HTTPS)" => "Website (HTTPS)",
        "Рисунок" => "Drawing",
        "Исходный код" => "Source code",
        "Текст Markdown" => "Markdown text",
        "Исходный HTML" => "HTML source",
        "Начните писать…" => {
            "Start writing…"
        }
        "Введите код…" => "Enter code…",
        "Введите HTML, встроенные CSS и JavaScript…" => {
            "Enter HTML with inline CSS and JavaScript…"
        }
        "Подождите…" => "Please wait…",
        "Сохранено на устройстве" => {
            "Saved on device"
        }
        "Есть несохранённые изменения" => {
            "Unsaved changes"
        }
        "Есть несохранённые изменения. Переключить документ?" => {
            "Discard unsaved changes and switch documents?"
        }
        "Отбросить изменения" => {
            "Discard changes"
        }
        "Продолжить редактирование" => {
            "Keep editing"
        }
        "Режим просмотра Canvas" => {
            "Canvas view"
        }
        "Инструменты редактора" => {
            "Editor tools"
        }
        "Форматирование текста" => {
            "Text formatting"
        }
        "Перенос строк" => "Wrap lines",
        "Перенос длинных строк" => {
            "Wrap long lines"
        }
        "Вставить табуляцию" => {
            "Insert tab"
        }
        "Добавить выделенный фрагмент в черновик чата" => {
            "Add selection to chat draft"
        }
        "Содержимое Canvas" => "Canvas content",
        "Изменения Canvas" => "Canvas changes",
        "Сравнение с последним сохранением" => {
            "Compared with last save"
        }
        "Сравнение с исходным текстом" => {
            "Compared with original"
        }
        "Здесь появится предпросмотр, когда вы добавите содержимое." => {
            "Add content to see a preview."
        }
        "Предпросмотр Markdown" => {
            "Markdown preview"
        }
        "Закрыть сравнение" => {
            "Close comparison"
        }
        "Запустить" => "Run",
        "Действия с кодом" => "Code actions",
        "Нет изменений" => "No changes",
        "Сравнение версий" => {
            "Compare versions"
        }
        "Открыть копию в Canvas" => {
            "Open a copy in Canvas"
        }
        "Открыть Canvas" => "Open Canvas",
        "Жду ответ модели…" => {
            "Waiting for model…"
        }
        "Подключение · жду ответ модели…" => {
            "Connecting · waiting for model…"
        }
        "Получаю ответ…" => {
            "Receiving reply…"
        }
        "Жду подтверждения" => {
            "Waiting for approval"
        }
        "Поставить на паузу" => {
            "Pause task"
        }
        "Продолжить задачу" => {
            "Resume task"
        }
        "Без названия" => "Untitled",
        "Все Canvas" => "All Canvas",
        "Документы Canvas" => "Canvas documents",
        "Закрепить справа от чата" => {
            "Dock to the right of chat"
        }
        "Звук и захват" => "Audio and capture",
        "Импортировать чат" => {
            "Import chat"
        }
        "Копировать содержимое Canvas" => {
            "Copy Canvas content"
        }
        "Открепить в отдельное окно" => {
            "Undock into a floating window"
        }
        "Открыть Canvas рядом" => {
            "Open Canvas side by side"
        }
        "Перейти к активному звонку Live" => {
            "Go to active Live call"
        }
        "Развернуть код" => "Expand code",
        "Свернуть код" => "Collapse code",
        "Сохранить изменения" => {
            "Save changes"
        }
        "Сохранённых Canvas пока нет" => {
            "No saved Canvas yet"
        }
        "Список Canvas" => "Canvas list",
        _ => label,
    }
}
