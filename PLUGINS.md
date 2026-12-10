# mdpad plugins — инструкция для разработки

Плагин — это WebAssembly-модуль, который mdpad загружает на лету из
`~/.config/mdpad/plugins/`. Это **не браузерный плагин**: хост — нативный
GPUI-клиент, а `.wasm`/`.wat` — обычный байткод WebAssembly, исполняемый
`wasmi` внутри процесса. Никакого JS, HTML и WebView нет.

Формат `.wasm`/`.wat` стандартный. **Наш только ABI** — набор функций,
которые плагин обязан экспортировать. Справочник по ABI хоста (манифест,
версия, экспорты, лимиты, установка) — [docs/plugins.md](./docs/plugins.md).

## 1. Структура плагина

Папка (рекомендуется):

```text
~/.config/mdpad/plugins/formula/
├── manifest.toml      # метаданные для UI
└── main.wat           # или main.wasm / plugin.wasm
```

`manifest.toml`:

```toml
name = "Formula"
version = "0.1.0"
abi = 2                # версия ABI хоста (отсутствие означает ABI 1)
description = "Рендер формул в предпросмотре"
author = "you"
main = "main.wat"      # путь относительно папки; без ../ и абсолютных путей
# slot = "sidebar"     # необязательно: toolbar | editor | preview | sidebar
# refresh_secs = 900   # необязательно (ABI 2+): период автообновления виджетов
# code_blocks = ["chart"]  # необязательно (ABI 2+): языки fenced-блоков для render_block
#
# [permissions]        # необязательно (ABI 2+): белый список доменов для mdpad::http_get
# http = ["api.open-meteo.com"]
```

`abi` — версия ABI хоста, под который собран плагин. Поле необязательное:
манифест без него считается собранным под **ABI 1** — так жили все плагины
до появления поля, они продолжают загружаться без правок. Текущую версию
хоста задаёт `HOST_ABI` в `crates/mdpad-core/src/plugin_manifest.rs`.

Если `abi` больше `HOST_ABI` (или равен 0 — версии начинаются с 1), плагин
**не инстанцируется**: его wasm даже не разбирается. Плагин остаётся в
списке (Настройки → Плагины) с диагностикой, где названы обе версии:
«плагин собран под ABI 2, хост поддерживает ABI 1 — плагин не загружен»;
если его id указан в `status.left/right`, причина видна и в статус-баре.
Остальное приложение работает как обычно. Лечится обновлением mdpad или
пересборкой плагина под текущий ABI.

У одиночного `.wasm`/`.wat` манифеста нет, поэтому он всегда считается
собранным под ABI 1 — объявить другую версию можно только в папке.

Одиночный `.wasm`/`.wat` файл тоже поддерживается (legacy), но папка удобнее.

Идентификатор плагина — `wasm.<имя папки>` (или `wasm.<имя файла>`), например
`wasm.formula`. Именно его нужно включить в `[modules] enabled`.

## 2. ABI хоста

WASI, произвольные файлы и свободный доступ к сети недоступны, однако в ABI 2
плагин может импортировать безопасные функции из модуля `"mdpad"`:

- `now_ms() -> i64` — текущее Unix-время в мс;
- `log(ptr, len)` — диагностика в `diagnostics()`;
- `kv_get` / `kv_set` — личное KV-хранилище плагина (`~/.local/share/mdpad/plugin-data/<id>.json`, до 256 КиБ);
- `http_get` — HTTPS GET (или `http://localhost`), **только** на домены из `[permissions] http` (таймаут 5с, лимит 256 КиБ).

Плагины ABI 1 без единого импорта продолжают загружаться без изменений.
Полная таблица экспортов, импортов, протокол памяти и лимиты — в
[docs/plugins.md](./docs/plugins.md). Кратко: у гостя обязательны экспорт памяти
`memory` и `alloc(len) -> ptr`; `render`/`ui`/`panel`/`manifest`/`math`/
`math_render`/`render_block` возвращают указатель, длина читается отдельной `*_len`.
Ответ — до 1 МиБ, 100 млн инструкций на вызов, 16 МиБ линейной памяти.

## 3. Минимальный C-плагин (формулы)

`main.c`:

```c
#include <stdint.h>
#include <stddef.h>

#define EXPORT(name) __attribute__((export_name(#name), used, visibility("default")))

static uint8_t INPUT[1024 * 1024];
static uint8_t OUTPUT[256 * 1024];
static int32_t OUTPUT_LEN;

/* Заглушка: настоящий плагин должен отрендерить TeX из INPUT в SVG. */
static const char SVG[] =
    "<svg xmlns='http://www.w3.org/2000/svg' width='120' height='40'>"
    "<rect width='120' height='40' fill='#983145'/>"
    "<text x='10' y='26' fill='white' font-size='20'>MATH</text></svg>";
static const char MANIFEST[] = "{\"title\":\"Formula demo\"}";

static int32_t copy(const char *src, size_t len) {
    if (len > sizeof(OUTPUT)) len = sizeof(OUTPUT);
    for (size_t i = 0; i < len; i++) OUTPUT[i] = (uint8_t)src[i];
    OUTPUT_LEN = (int32_t)len;
    return (int32_t)(uintptr_t)OUTPUT;
}

EXPORT(alloc) int32_t alloc(int32_t len) {
    (void)len;
    return (int32_t)(uintptr_t)INPUT;
}

EXPORT(math) int32_t math(int32_t ptr, int32_t len) {
    (void)ptr;
    (void)len; /* INPUT[0..len] содержит TeX */
    return copy(SVG, sizeof(SVG) - 1);
}

EXPORT(math_len) int32_t math_len(void) { return OUTPUT_LEN; }

EXPORT(manifest) int32_t manifest(int32_t ptr, int32_t len) {
    (void)ptr;
    (void)len;
    return copy(MANIFEST, sizeof(MANIFEST) - 1);
}

EXPORT(manifest_len) int32_t manifest_len(void) { return OUTPUT_LEN; }
```

Сборка (нужен clang с установленной wasm32-целью):

```sh
clang --target=wasm32 -O2 -nostdlib \
  -Wl,--no-entry \
  -Wl,--export=alloc -Wl,--export=math -Wl,--export=math_len \
  -Wl,--export=manifest -Wl,--export=manifest_len \
  -Wl,--export-memory -Wl,--initial-memory=2097152 \
  -o main.wasm main.c
```

Положить `main.wasm` и `manifest.toml` в
`~/.config/mdpad/plugins/formula/`, затем **Настройки → Плагины → Включить**.

## 4. UI-плагин: слот и статус-бар

Это разные каналы:

- **слот** (`toolbar`/`editor`/`preview`/`sidebar`) использует
  `panel(ptr,len)` + `panel_len()`. Получает полный текст заметки.
- **статус-бар** использует `ui(ptr,len)` + `ui_len()`; если `ui` нет —
  fallback на `render` + `result_len` (одна текстовая строка).
- Если у плагина объявлен слот, но нет `panel`, слот останется пустым.

`panel`/`ui` возвращают один виджет или массив:

```json
[
  {"type": "row", "items": [
    {"type": "label", "text": "Слов: 42"},
    {"type": "button", "label": "+1", "action": "inc"},
    {"type": "progress", "value": 0.42}
  ]}
]
```

Поддерживаемые `type`:

- `label {text, muted?}`
- `button {label, action}`
- `divider`
- `progress {value}`
- `input {value?, placeholder?, action, width?}`
- `list {items, selected?, action, height?}`
- `checkbox {label, checked?, action}`
- `chart {values, kind?: bars|line|area|spark|ring, height?, width?, color?, filled?, thickness?}`
- `stepper {label, value, min?, max?, step?, action}`
- `row {items}`

`command(ptr,len)` получает строку `action`. Если экспортирован `action`,
хост передаёт JSON `{"action":"inc","value":...}` (если значение есть).
Если экспортированы оба, хост использует `action`; `command` не вызывается.

### Значения action по виджетам

| Виджет | Что приходит в `action.value` |
| --- | --- |
| `button` | нет (`value` отсутствует) |
| `checkbox` | нет; состояние `checked` плагин хранит сам |
| `input` | строка (текущий текст) |
| `list` | число — индекс выбранного пункта |
| `stepper` | число — новое значение после +/- |

`bool` в `value` сейчас не передаётся. Для checkbox после клика плагин
должен сам переключить своё состояние и вернуть новый `ui`/`panel`.

Чтобы получить слот, добавьте в guest-manifest:

```json
{"title": "Outline", "slot": "sidebar"}
```

Для статус-бара:

```json
{"status_items": ["wasm.outline"]}
```

и добавьте `wasm.outline` в `status.left/right` конфига.

## 5. Настройки плагина

Guest-manifest:

```json
{
  "title": "Formula",
  "settings": [
    {"key": "scale", "label": "Масштаб", "type": "number",
     "default": 1.0, "min": 0.5, "max": 2.0, "step": 0.1}
  ]
}
```

Хост передаёт сохранённые значения JSON-строкой в `set_options(ptr,len)`.
Плагин должен уметь их разобрать (или проигнорировать).

## 6. Установка и проверка

1. Скопировать папку в `~/.config/mdpad/plugins/` или нажать
   **Настройки → Плагины → Установить папку…**.
2. Включить плагин.
3. Для формул: открыть заметку с `$x^2$` и `$$\frac{a}{b}$$` в read/split.
4. Для UI: открыть слот/статус, указанный в манифесте.

Активация, выключение и переустановка происходят **без перезапуска и
пересборки**. Редактирование `main.wasm`/`main.wat` внутри папки также
подхватывается секундным циклом перезагрузки конфига (mtime).

## 7. Частые вопросы ABI

### Какие экспорты обязательны?

Только память `memory` и `alloc`: без них не работает ни один вызов, потому
что хост сначала пишет вход в память. Полная таблица экспортов, протокол
памяти и лимиты — в [docs/plugins.md](./docs/plugins.md). Остальное
опционально; `ui` приоритетнее `render`, `action` — `command`.

Если `math` экспортирован, но `math_len` нет — формула отрисуется как
исходный TeX (fallback), плагин не сломается.

### Что приходит в `math` и `math_render`?

В `math(ptr, len)` приходит чистый TeX **без** `$`/`$$`: хост снимает внешние
разделители и trim'ит пробелы. Пример: для `$x^2$` придёт `x^2`; для
`$$\frac{a}{b}$$` — `\frac{a}{b}`.

Если нужен контекст (inline vs display, текущий размер шрифта, ширина колонки
и цвета темы), экспортируйте `math_render(ptr, len)` + `math_render_len()`:
хост передаст JSON `{"tex": "...", "display": true, "font_size": 19.2,
"max_width": 720.0, "fg": "#d4d4d4", "bg": "#111111"}`, а плагин может вернуть
либо голый `<svg>`, либо JSON `{"svg": "...", "baseline": 18.5}`.

### Рендер своих блоков кода (`code_blocks` + `render_block`)

Любой плагин может объявить `code_blocks = ["weather", "diagram"]` в
`manifest.toml` и экспортировать `render_block(ptr, len)` + `render_block_len()`.
На вход приходит JSON `{"lang", "code", "font_size", "max_width", "fg", "bg"}`,
а вернуть можно либо SVG, либо JSON-дерево виджетов `Widget`.

### Как хост масштабирует SVG

Плагин может рисовать глифы любым базовым размером — хост подгоняет SVG под
текст заметки:

- для SVG на векторных `<path>` (без `<text>`) можно указать явные
  `data-font-size="..."` и `data-baseline="..."` на корневом теге `<svg>`;
- иначе из `<text>`-элементов берётся **самый частый** `font-size` — это базовый
  размер шрифта формулы (крупные `\left(` / `\right)` и большие операторы
  рисуются крупнее и не должны задавать масштаб всей формулы);
- `width`/`height` корневого `<svg>` домножаются так, чтобы этот `font-size`
  стал равен размеру текста (`[preview] math_scale` — множитель, по умолчанию
  1.2; для display-формул — тот же);
- `viewBox` не меняется, поэтому координаты внутри SVG можно считать в
  «своих» единицах;
- для inline-формул хост берёт `y` первого `<text>` базового размера и
  использует его как baseline для выравнивания по строке.
  Поэтому важно, чтобы основная строка формулы рисовалась именно базовым
  размером, а не уменьшенным;
- если формула шире колонки, она дополнительно ужимается по ширине;
- `currentColor` в SVG заменяется на цвет текста темы, так что хардкодить
  цвет не нужно;
- литеральные `black`/`#000` (в `fill`/`stroke`/`stop-color`) заменяются на
  цвет текста, `white`/`#fff` — на цвет фона. Тёмная тема не получит чёрную
  формулу;
- единицы в `width`/`height`/`font-size` (`pt`, `px`, `em`, …) понимаются:
  число берётся как есть, единица отбрасывается. Так что можно отдавать
  `width="375pt"` в стиле TikZJax — важно лишь, чтобы `font-size` был в той же
  числовой системе, что и `width`/`height`;
- готовые SVG кэшируются на диск (`~/.cache/mdpad/math`) с учётом хэша `main.wasm`,
  текста формулы, размера, ширины колонки и цветов темы, поэтому пересборка
  плагина сразу сбрасывает кэш, а обычный перезапуск не вызывает повторный рендер.

Практический вывод: не нужно угадывать размер под конкретную тему — рисуйте
в удобном масштабе (например, 26 px), следите за честными метриками глифов
(`width`/`viewBox` должны совпадать с реальными границами рисунка) и не
сжимайте текст через `textLength`, если метрики верны.

### Как UI-плагин получает текст заметки?

`panel(ptr,len)` (для слота) и `ui(ptr,len)`/`render(ptr,len)` (для статуса)
получают **полный Markdown-исходник** заметки. Путь, имя файла и метаданные
туда не входят — только содержимое. Для счётчика слов парсите текст сами.

### Сколько памяти под стек?

При `alloc`-буфере 1 МиБ и выходном 256 КиБ `--initial-memory=2097152`
оставляет около 0.75 МиБ на стек, глобалы и временные данные. Для простых
плагинов и SVG-заглушек этого достаточно.

Для сложного рендера (TeX→SVG, парсинг больших документов) увеличьте:

```sh
-Wl,--initial-memory=16777216 -Wl,--max-memory=67108864 -Wl,-z,stack-size=1048576
```

Тогда стек 1 МиБ, а остальное — данные/куча. Хост не ограничивает
`memory.grow`, а ответ ограничен 1 МиБ.

## 8. Ограничения

- Нет WASI и произвольного доступа к ФС/сети (только разрешённые домены через `mdpad::http_get` и личное KV через `mdpad::kv_get`/`kv_set`).
- Нет произвольного GPUI-элемента в тексте: только JSON-виджеты и SVG.
- Нативные `.so` не поддерживаются (нестабильный ABI/безопасность).
- Если плагин не появился: проверьте папку, `manifest.toml`, имя
  (`wasm.<папка>`) в `[modules] enabled` и что модуль экспортирует `memory`.

## 9. Референс

- Примеры: `examples/plugins/formula/` (`main.wat`), `plugins/wordcount/`,
  `plugins/counter/`, `plugins/outline/`, `plugins/weather/` (ABI v2).
- Хост: `crates/mdpad-mod-wasm/src/lib.rs`.
- UI-виджеты: `Widget` в том же файле.
