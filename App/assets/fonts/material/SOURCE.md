# Material Icons

Статический шрифт Material Icons, поставляемый в Flet Desktop 1.0.5 / Flutter. Это ресурс интерфейса; он не добавляет Flet, Flutter или Python как runtime-зависимость приложения.

- Font: `MaterialIcons-Regular.otf`
- SHA-256: `d9865b671a09d683d13a863089d8825e0f61a37696ce5d7d448bc8023aa62453`
- Проект и лицензия: [google/material-design-icons](https://github.com/google/material-design-icons), Apache 2.0 (LICENSE рядом).
- Соответствие имён и glyph: [flutter/flutter — icons.dart](https://github.com/flutter/flutter/blob/stable/packages/flutter/lib/src/material/icons.dart).

В `App/app/shared/icons.rs` оставлены только используемые имена. Контурные и круглые варианты используют исходные codepoints Flutter.

## Material Symbols Rounded

Интерфейс использует локальный файл `MaterialSymbolsRounded.ttf` из [Google Material Design Icons](https://github.com/google/material-design-icons/tree/master/variablefont). Лицензия Apache 2.0 находится в этом каталоге. Предыдущий шрифт Flutter не загружается.

- Исходный файл `MaterialSymbolsRounded[FILL,GRAD,opsz,wght].ttf`, SHA-256 `7e74e36533ccee12c2b81e75bfcf3ccf123d3bb7e7e46d65d94445f23db0c97c`
- Таблица `MaterialSymbolsRounded[FILL,GRAD,opsz,wght].codepoints`, SHA-256 `a7404d9e5a1b63f496cf05ace45d386075886b5a7f123fba9f29527cb6006fde`
- Изменения через fontTools: оставлены кодовые точки из `App/app/shared/icons.rs`, удалены лигатуры, зафиксированы GRAD 0 и opsz 24. Для заливки сохранён диапазон 0–1, для веса 400–600 с базовым значением 500.
- Локальный файл, SHA-256 `37e63682aa2df045d29496e683f2ab724282d367fc6291cf3569a5b61a9a00e8`
