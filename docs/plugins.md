# ABI WASM-плагинов

Справочник хоста для разработчиков mdpad. Как писать плагин, примеры и
виджеты — в [PLUGINS.md](../PLUGINS.md); здесь контракт: пакет, манифест,
версия ABI, экспорты, подключение и установка.

## Пакет

```
~/.config/mdpad/plugins/<имя>/
├── manifest.toml
└── main.wasm            # или main.wat / plugin.wasm / plugin.wat
```

Папка рекомендуется. Одиночный `.wasm`/`.wat` в `plugins/` тоже
поддерживается (legacy): у него нет манифеста, id берётся из имени файла.

Точка входа — `manifest.toml:main`, если путь относительный и не содержит
`..`; иначе хост ищет по порядку `plugin.wasm`, `main.wasm`, `plugin.wat`,
`main.wat` (`plugin_manifest::main_file`).

## `manifest.toml`

| Поле | Обяз. | Что делает хост |
| --- | --- | --- |
| `name` | нет | заголовок модуля в настройках; без него — имя папки |
| `version` | нет | парсится, но нигде не используется |
| `description` | нет | подпись в списке плагинов |
| `author` | нет | парсится, но нигде не используется |
| `abi` | нет | версия ABI; отсутствие означает 1 |
| `main` | нет | точка входа относительно папки |
| `slot` | нет | `toolbar` \| `editor` \| `preview` \| `sidebar` |
| `refresh_secs` | нет | период автообновления виджетов и блоков (ABI 2+) |
| `code_blocks` | нет | список языков fenced-блоков Markdown (ABI 2+) |
| `[permissions] http` | нет | белый список доменов для `mdpad::http_get` (ABI 2+) |

`abi`, `main`, `name`, `slot`, `refresh_secs`, `code_blocks` и `permissions` читает
`crates/mdpad-core/src/plugin_manifest.rs`; `slot` и остальные поля применяются в
`mdpad-mod-wasm`.

## Версия ABI

```rust
pub const HOST_ABI: u32 = 2;
pub const LEGACY_ABI: u32 = 1;
```

- Манифест без `abi` считается собранным под ABI 1
  (`PluginManifest::abi()`), поэтому старые плагины загружаются без правок.
- Принимается `1 <= abi <= HOST_ABI`.
- `abi = 0` — битый манифест, а не legacy; `abi > HOST_ABI` — плагин новее
  хоста. Оба случая отклоняются `abi_problem`.
- У одиночного `.wasm`/`.wat` манифеста нет, поэтому объявить другую версию
  нельзя — он всегда ABI 1.

Отказ виден, а не молчаливый:

- `load_plugins` проверяет ABI **до** разбора wasm; байты отклонённого
  плагина не парсятся.
- В реестр кладётся `RejectedPlugin` с id `wasm.<имя>`, одним
  `status_items` = `[id]` и причиной в `diagnostics()`.
- Причина называет обе версии: «плагин собран под ABI 2, хост поддерживает
  ABI 1 — плагин не загружен».
- Плагин остаётся в списке **Настройки → Плагины**; если его id стоит в
  `status.left/right`, там же видна причина. Приложение работает дальше.
  Иначе включённый плагин выглядел бы как «модуль не найден».

## Импорты хоста (`import "mdpad"`, ABI 2+)

WASI, файлы и произвольная сеть по-прежнему недоступны, но плагин может
импортировать безопасные функции из модуля `"mdpad"` (неиспользуемые импорты
не обязательны; старые плагины без импортов работают как раньше):

| Импорт | Сигнатура | Назначение |
| --- | --- | --- |
| `now_ms` | `() -> i64` | Текущее Unix-время в мс |
| `log` | `(i32 ptr, i32 len)` | Диагностика в `diagnostics()` |
| `kv_get` | `(k_ptr, k_len, out_ptr, out_cap) -> i32` | Чтение из личного KV-хранилища (`>=0` байт, `-2` нет ключа, `-3` мал буфер, `-1` ошибка) |
| `kv_set` | `(k_ptr, k_len, v_ptr, v_len) -> i32` | Атомарная запись в KV (`~/.local/share/mdpad/plugin-data/<id>.json`, лимит 256 КиБ) |
| `http_get` | `(url_ptr, url_len, out_ptr, out_cap) -> i32` | HTTPS GET только к доменам из `[permissions] http` (или `http://localhost`), таймаут 5с, лимит 256 КиБ |

## Экспорты гостя

WASI, прямой доступ к файловой системе и произвольная сеть недоступны.
Если плагину не нужны host-импорты (ABI 1), линкер остаётся пустым и старые
плагины продолжают работать; под ABI 2 доступны только перечисленные выше
импорты из модуля `"mdpad"`. Обязательны память `memory` и `alloc`; остальное опционально.

| Экспорт | Сигнатура | Назначение |
| --- | --- | --- |
| `memory` | memory | память гостя; хост ищет экспорт с этим именем |
| `alloc` | `(i32 len) -> i32 ptr` | буфер под входные байты |
| `render` | `(i32 ptr, i32 len) -> i32 ptr` | текстовая строка статус-бара (fallback) |
| `result_len` | `() -> i32` | длина ответа `render` |
| `ui` | `(i32 ptr, i32 len) -> i32 ptr` | JSON-виджеты статус-бара |
| `ui_len` | `() -> i32` | длина JSON `ui` |
| `panel` | `(i32 ptr, i32 len) -> i32 ptr` | JSON-виджеты слота |
| `panel_len` | `() -> i32` | длина JSON `panel` |
| `manifest` | `(i32 ptr, i32 len) -> i32 ptr` | JSON-манифест гостя |
| `manifest_len` | `() -> i32` | длина манифеста |
| `command` | `(i32 ptr, i32 len)` | строка действия из виджета |
| `action` | `(i32 ptr, i32 len)` | JSON `{action, value?}`; приоритетнее `command` |
| `set_options` | `(i32 ptr, i32 len)` | JSON значений настроек |
| `math` | `(i32 ptr, i32 len) -> i32 ptr` | SVG для `$...$` / `$$...$$` |
| `math_len` | `() -> i32` | длина SVG |
| `math_render` | `(i32 ptr, i32 len) -> i32 ptr` | SVG или `{"svg","baseline"}` по JSON `{tex,display,font_size,max_width,fg,bg}` |
| `math_render_len` | `() -> i32` | длина ответа `math_render` |
| `render_block` | `(i32 ptr, i32 len) -> i32 ptr` | SVG или JSON-виджеты для fenced-блока `{lang,code,font_size,max_width,fg,bg}` |
| `render_block_len` | `() -> i32` | длина ответа `render_block` |

Протокол памяти:

- Хост зовёт `alloc(len)`, пишет ровно `len` байт входа по указателю и
  вызывает функцию с `(ptr, len)`. `alloc(0)` допустим.
- `render`/`ui`/`panel`/`manifest`/`math`/`math_render`/`render_block` возвращают указатель на свою
  статическую память; длина читается отдельной `*_len`.
- Ответ длиной 0 или больше 1 МиБ считается отсутствующим (при превышении 1 МиБ хост пишет сообщение в диагностику).
- `set_options` вызывается только когда JSON настроек изменился.
- `action` получает JSON `{"action":"inc","value":2.0}`; без значения —
  `{"action":"inc"}`. Если `action` нет, хост зовёт `command` со строкой.
- Для `<path>`-SVG без `<text>` можно задать `data-font-size="..."` и `data-baseline="..."` на корневом `<svg>`.

Лимиты и поведение:

- 100 000 000 инструкций на вызов (`FUEL_PER_CALL`), топливо обновляется
  перед каждым вызовом.
- 16 МиБ линейной памяти (`MEMORY_LIMIT`).
- Любой trap (топливо, плохая память) помечает плагин сбойным:
  `diagnostics()` отдаёт причину, статус-бар показывает её, до перезапуска
  плагин не вызывается. Отсутствующий экспорт — не trap: хост просто
  получает пустой ответ.
- Ответы виджетов кэшируются: до 8 записей, ключ — канал (статус/слот),
  текст, опции и временной бакет `refresh_secs`; при переполнении кэш очищается.
- Формулы кэшируются в памяти (64) и на диске (512) в
  `~/.cache/mdpad/math`; ключ включает хэш `main.wasm`, TeX, цвета, размер шрифта и ширину
  колонки.

## Guest-manifest (JSON из `manifest`)

```json
{
  "title": "Outline",
  "slot": "sidebar",
  "status_items": ["wasm.outline"],
  "settings": [
    {"key": "max_level", "label": "Максимальный уровень",
     "type": "number", "default": 6, "min": 1, "max": 6, "step": 1},
    {"key": "numbered", "label": "Нумеровать", "type": "toggle", "default": false}
  ]
}
```

- `title` — заголовок модуля; `slot` — слот плагина.
- `status_items` заменяет стандартный `[id]`. Имена из этого списка потом
  указываются в `status.left/right`.
- `settings` — схема полей: `type` = `number` (по умолчанию), `toggle` или
  `text`; значения приходят в `set_options`.
- `slot` можно задать и в `manifest.toml`; значение из пакета применяется
  последним и побеждает.

Без guest-manifest плагин всё равно работает в статус-баре: id `wasm.<имя>`
становится элементом, текст берётся из `render` (если id указан в
`status.left/right`).

## Подключение

- id плагина — `wasm.<имя папки>` или `wasm.<имя файла>`.
- Включение — id в `[modules] enabled`. Включённый, но не попавший в
  `status.left/right` плагин не рисует статус; для слота он должен
  объявить `slot` (в пакете или guest-manifest) и быть включённым.
- `[slots]` переназначает слот по id, но не заменяет объявление:
  `WasmPlugin::render` проверяет, что запрошенный слот совпадает с
  объявленным.
- **Настройки → Плагины → Включить** вызывает
  `MdPad::set_module_enabled` → `sync_modules`; реестр пересобирается без
  перезапуска. Правку `manifest.toml`/`main.wasm` замечает секундный цикл
  (`ConfigReload::stale` по mtime), а `composition_signature` по mtime
  дерева `plugins/` решает, пересобирать ли реестр.

## Сборка и установка

Rust-плагины — отдельные wasm-крейты (`[workspace]` в своём `Cargo.toml`):

```sh
cd plugins/wordcount
cargo build --target wasm32-unknown-unknown --release
mkdir -p ~/.config/mdpad/plugins/wordcount
cp target/wasm32-unknown-unknown/release/wordcount.wasm \
   ~/.config/mdpad/plugins/wordcount/main.wasm
```

Рядом положите `manifest.toml` с `main = "main.wasm"` (или используйте
любое из имён по умолчанию). `./scripts/check.sh` собирает все `plugins/*`
под wasm32.

Установка без терминала: **Настройки → Плагины → Установить файл…** или
**Установить папку…**. `plugin_manifest::install` копирует файл/папку в
`plugins/` и отказывается перезаписывать существующий пакет. Путь уважает
`XDG_CONFIG_HOME`.

WAT-плагины собираются clang'ом (`/usr/bin/clang --target=wasm32 ...`,
команда в PLUGINS.md §3); готовый `.wat` можно класть в пакет без сборки.

## Референс

- `crates/mdpad-core/src/plugin_manifest.rs` — манифест, `HOST_ABI`,
  `abi_problem`, `main_file`, `install`.
- `crates/mdpad-mod-wasm/src/lib.rs` — `load_plugins`, `WasmPlugin`,
  `RejectedPlugin`, `Guest`, `Widget`.
- `examples/plugins/formula/` — минимальный пакет (`manifest.toml` +
  `main.wat`) с `math`.
- `plugins/wordcount`, `plugins/counter`, `plugins/outline`, `plugins/weather` — Rust-примеры
  (текст, виджеты, панель, ABI v2 с `http_get`/`kv`/`render_block`).
- `crates/mdpad-core/tests/plugin_abi.rs`,
  `crates/mdpad-mod-wasm/tests/abi.rs` — проверки ABI-гейта.
