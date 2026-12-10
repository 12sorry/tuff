# Архитектура mdpad

mdpad — редактор Markdown на GPUI/GPUI Kit, собранный по схеме «ядро +
модули»: `mdpad-core` не знает ни одного конкретного экрана, каждый экран —
крейт, реализующий `Module`, а состав приложения задаётся `config.toml` и
WASM-плагинами.

Файл — для тех, кто меняет код. Пользовательские возможности, клавиши и
форматы файлов описаны в [README.md](./README.md), контракт WASM-хоста — в
[docs/plugins.md](./docs/plugins.md).

## Границы

| Крейт | Роль |
| --- | --- |
| `mdpad-core` | ядро: `MdPad`, слоты, `Module`, конфиг, темы, хранилище, Vim, черновик |
| `mdpad-app` | бинарник `mdpad`: окно, `Config`, `theme::apply`, `mdpad_modules::build` |
| `mdpad-mod-toolbar` `-editor` `-preview` `-sidebar` `-status` | штатные модули; зависят только от `mdpad-core` |
| `mdpad-mod-wasm` | хост WASM-плагинов (wasmi); поставляет модули `wasm.<id>` |
| `mdpad-modules` | composition root: `available()` и `build(&Config)` |

```
mdpad-app ──> mdpad-modules::build(&Config) ──> Registry
   │                                               ▲
   └────────────> mdpad-core::MdPad ───────────────┘
                        ▲
             mdpad-mod-* реализуют Module
```

Правила зависимостей:

- `mdpad-core` не зависит от крейтов модулей. Dev-dependency на
  `mdpad-modules` есть только у `tests/ui_smoke.rs`: smoke-тест монтирует
  реальный composition root, а не пустой реестр.
- `mdpad-mod-*` зависят только от `mdpad-core`; друг о друге не знают.
- `mdpad-app` зависит от ядра и composition root и не перечисляет модули.
- `mdpad-modules::available()` — единственное место, где перечислены
  поставляемые модули. `build()` фильтрует их по `[modules] enabled` и
  добавляет включённые WASM-плагины.
- `plugins/*` — отдельные wasm-крейты, исключённые из workspace.

## Карта ядра

`app.rs` — основной файл ядра (~4.7k строк), а обработчики команд и
движений Vim вынесены в `vim_exec.rs`. Ищите метод по имени, правки
держите локальными; всё остальное разложено по модулям. Пути в таблице —
от `crates/mdpad-core/`.

| Файл | Что там |
| --- | --- |
| `src/app.rs` | `MdPad`: буфер (`content`/`saved`/`name`), `editor`, диалоги, поиск, quick-open, часы автосохранения, реестр, передача черновика, `render` |
| `src/vim_exec.rs` | исполнение Vim-движений, операторов, команд `:`, поиска `/`/`?`, отмен и макросов |
| `src/module.rs` | `Slot`, `Module`, `ModuleManifest`, `Registry`, `ModuleBuilder`, `validate`, `slot_module`, `status_module`, `markdown_enhancers`, `composition_signature` |
| `src/config.rs` | `Config` и его секции, `ALL_MODULES`, загрузка/запись через `toml_edit`, XDG-пути |
| `src/vault.rs` | `Vault`/`Node`, `scan`, точечные `insert_subtree`/`remove_subtree`/`rename_subtree`, `kind`, `affects_tree`, уникальные имена, корзина |
| `src/vault_ops.rs` | `VaultOps`: дерево, путь открытой заметки, развёрнутые папки, `NodeClipboard`, файловая сторона move/copy/create/delete/rename |
| `src/vim.rs` | чистые движения по байтовым смещениям, `Register`/`Registers`, `reflow`, маппинг кириллицы; без GPUI |
| `src/vim_state.rs` | `VimState`: режим, `VisualState`, `RepeatState`, `UndoState`, `CommandLine`, `Prefixes`, `Marks`, регистры, поиск, счётчики |
| `src/reload.rs` | `ConfigReload`: цвета темы, `base_styles`, `layout.json`, иконки и mtime-штамп |
| `src/watcher.rs` | `VaultWatcher`, дебаунс и `Wakeup` для наблюдения за хранилищем |
| `src/store.rs` | `Draft`, `DraftFile`, `DRAFT_VERSION`, гейт `draft_write_due`, `DraftWriter` |
| `src/fsx.rs` | `write_atomic`, `stamp`, `changed_since` |
| `src/format.rs` | `FormatAction` и `apply` — байтовые диапазоны, без индексов символов |
| `src/plugin_manifest.rs` | `HOST_ABI`, `PluginManifest`, `abi_problem`, `main_file`, `install` |
| `src/layout_spec.rs` | `Node`/`Style`, `load`, `default_spec`, `render_root`, `slot_width` |
| `src/themes.rs`, `src/theme.rs`, `src/preset.rs` | темы-папки, активная тема, палитра, встроенные пресеты |
| `src/settings.rs` | `Settings` — отдельное окно настроек |
| `src/i18n.rs` | `Lang` — локализация интерфейса (RU/EN) |
| `src/images.rs`, `src/icons.rs` | картинки и SVG-иконки |

## Кто чем владеет

| Владелец | Состояние | Граница |
| --- | --- | --- |
| `MdPad` | буфер, `saved`, имя, `dirty`, `file_stamp`, `conflict`, диалог, режим, тема, `config`, реестр, `rename`, макросы Vim | документ и всё, что требует `Window`/`Context` |
| `VaultOps` | `Vault`, путь открытой заметки, `expanded`, `NodeClipboard` | путь и файловые операции; буфер и тосты остаются у `MdPad` |
| `VimState` | режим, visual, repeat, undo, регистры, поиск, command line, prefixes, marks | всё, что не требует `Window` и `TextareaState` |
| `ConfigReload` | overrides темы, `base_styles`, разобранный layout, SVG-иконки, mtime | производные от файлов значения; `MdPad` хранит сам `Config` и реестр |
| `VaultWatcher` | notify-подписка, дебаунс, очередь путей, waker | только дерево; открытую заметку не читает и не пишет |
| `DraftWriter` | один pending-черновик, одна запись в полёте | сериализация и запись вне UI-потока |
| `Settings` | своя entity окна-диалога | изменения проводит через `MdPad` |

Нативные модули создаются один раз в `available()` и делятся между
реестрами через `Arc`; их методы принимают `&self`, поэтому изменяемое
состояние живёт в `MdPad` или за `Mutex`. WASM-плагины пересоздаются при
каждой пересборке реестра.

## Контракт `Module`

```rust
pub trait Module: Send + Sync {
    fn id(&self) -> &'static str;
    fn title(&self) -> &'static str { self.id() }
    fn settings(&self) -> Vec<SettingField> { Vec::new() }
    fn slot(&self) -> Option<Slot> { None }

    fn render(
        &self,
        slot: Slot,
        width: Option<f32>,
        window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> { /* None */ }

    fn render_header(
        &self,
        width: Option<f32>,
        window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> { /* None */ }

    fn markdown_enhancer(&self) -> Option<Arc<dyn MarkdownEnhancer>> { None }
    fn status_items(&self) -> &'static [&'static str] { &[] }
    fn manifest(&self) -> ModuleManifest { /* id/title/slot/status_items */ }

    fn command(&self, action: &str) {}
    fn command_text(&self, action: &str, text: &str) { self.command(action) }
    fn command_action(&self, action: &str, value: Option<f64>) { self.command(action) }
    fn diagnostics(&self) -> Vec<String> { Vec::new() }

    fn status_item(
        &self,
        id: &str,
        window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> { /* None */ }
}
```

- `Slot` — четыре значения: `Toolbar`, `Editor`, `Preview`, `Sidebar`.
  `Slot::key()`/`from_key()` переводят их в имена `[slots]`.
- `width` — место, которое ядро выделило слоту; `None` значит «не измерено».
- `Registry = Arc<[Arc<dyn Module>]>`, `ModuleBuilder = fn(&Config) -> Registry`.
  Реестр владеемый: пересборка отпускает модули, которые больше не включены.
- `id` стабилен и точечный: `toolbar`, `status.note`, `wasm.outline`.
  Трейт отдаёт `&'static str`, поэтому динамические строки проходят через
  `intern()` в `mdpad-mod-wasm`; не утекайте строки на каждый кадр.
- `validate()` по `manifest()`/`status_items()` даёт предупреждения в
  настройках для неизвестных модулей, элементов статус-бара и привязок
  слотов.
- `render_header` вызывается только для шапки сайдбара в режиме
  `toolbar_in_editor`.
- `status_item(id)` вызывается для каждого id из `status.left/right`,
  который модуль объявил в `status_items()`.
- `markdown_enhancer` собирается при пересборке реестра; превью применяет
  enhancer'ы к основному `TextView` и к телам пунктов списков.

## Как добавить нативный модуль

Нужны **две регистрации** и один крейт.

1. Создайте новый крейт `crates/mdpad-mod-<name>` с зависимостью только на
   `mdpad-core`.
2. Реализуйте `Module`:

```rust
use gpui_kit::*;
use mdpad_core::app::MdPad;
use mdpad_core::module::{Module, Slot};

pub struct Hello;

impl Module for Hello {
    fn id(&self) -> &'static str { "hello" }
    fn slot(&self) -> Option<Slot> { Some(Slot::Sidebar) }

    fn render(
        &self,
        _slot: Slot,
        width: Option<f32>,
        _window: &mut Window,
        _app: &mut MdPad,
        _cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let mut element = div().child("привет");
        if let Some(width) = width {
            element = element.w(px(width));
        }
        Some(element.into_any_element())
    }
}
```

3. Добавьте крейт в `crates/mdpad-modules/src/lib.rs::available()`.
4. Добавьте id в `mdpad_core::config::ALL_MODULES`. Это второй список —
   набор включённых по умолчанию. Старые `config.toml` хранят свой
   `enabled`, поэтому модуль, забытый здесь, не появится у существующего
   пользователя до ручного включения.
5. Для элемента статус-бара объявите `status_items()` и `status_item()`;
   id элемента (например `words`) отличается от id модуля
   (`status.words`). Списки `status.left/right` содержат именно id элементов.
6. Для настроек верните `SettingField`; значения читайте через
   `app.option_bool`/`option_f32`/`option_text`, пишите через
   `MdPad::set_option`. Окно настроек рисует поля по схеме, отдельный UI не
   нужен.
7. Для своего превью верните `MarkdownEnhancer`; слот `preview` заменять
   не нужно. Для своей шапки сайдбара — `render_header`.

После сборки модуль попадает в реестр, только если его id есть в
`[modules] enabled`; новый конфиг получает список из `ALL_MODULES`.
**Настройки → Модули** строит список по текущему реестру, поэтому
выключенный модуль после переоткрытия окна из него исчезает — вернуть его
можно правкой `enabled` в `config.toml`. Включение и выключение
применяются на лету: `MdPad::set_module_enabled` вызывает `sync_modules`,
тот пересобирает `Registry`, enhancer'ы и предупреждения. Нативные модули
всё равно требуют сборки; WASM подхватываются из `plugins/`.

Тесты, касающиеся GPUI или wasm-типов, кладите в `crates/*/tests/`, а не в
`#[cfg(test)]` внутри `mdpad-core`/`mdpad-mod-wasm`: иначе rustc минутами
разворачивает атрибутные макросы.

## Инварианты

1. **После изменения `self.content` — `document_changed()`.** Он владеет
   `dirty`, таймером автосохранения и передачей текста в `DraftWriter`.
   Ручные копии этого кода расходятся. В модулях поля приватны: меняйте
   документ публичными методами (`insert_markdown`, `format`,
   `toggle_task_checkbox`), которые сами зовут `document_changed`.
2. **После записи или смены пути обновите `file_stamp`.** Для нового кода
   это `refresh_stamp()`; `save_silently` выставляет штамп сразу после
   `write_atomic`. Любой код, который пишет открытую заметку или меняет
   `VaultOps::path`, обязан обновить штамп, иначе автосохранение увидит
   «чужую» правку. Для move/paste/rename есть `remap_open_path(source,
   target)`: он двигает путь, имя и штамп.
3. **Любой пользовательский файл — только `fsx::write_atomic`.** Скрытый
   `.name.tmp` рядом и `rename`; сбой посреди записи оставляет старый файл
   целым. Внешние правки определяет `fsx::changed_since(path, stamp)`.
   Автосохранение при конфликте возвращает `WouldBlock`, поднимает
   `MdPad::conflict` и показывает встроенный диалог; писать «всё равно»
   нельзя.
4. **Черновик: одна запись в полёте.** `DraftWriter::update` заменяет
   pending-черновик (только новейший текст), `pump` держит `writing` на всё
   время записи, `flush` ждёт её и дописывает более новый текст. Гейт —
   `store::draft_write_due`: не чаще `DRAFT_WRITE_INTERVAL` (250 мс), но не
   позже `DRAFT_WRITE_MAX_DELAY` (1 с). `flush_draft` обязателен перед
   сменой документа и на выходе.
5. **Дерево хранилища — точечные правки с откатом в rescan.** `VaultOps`
   делает `insert_subtree`/`remove_subtree`/`rename_subtree`; если операция
   не может гарантировать результат (путь вне хранилища, родителя нет в
   дереве, цель занята, ошибка посреди операции), она делает полный
   `refresh()`. `apply_external` из watcher'а идёт тем же путём и никогда не
   трогает буфер открытой заметки.
6. **Undo хранит дельты.** `VimState::push_undo` получает полный снимок, но
   `SnapshotStack` держит целым только новейший шаг, а старые — дельтами
   против шага выше. Предел — `UndoState::LIMIT` (100 шагов) и
   `UndoState::BYTES` (8 MiB); урезается самый старый шаг. Восстановление
   идёт через `document_changed`.
7. **Слои темы не попадают в конфиг.** `ConfigReload` сначала снимает
   `base_styles` пользователя, затем заливает цвета темы. `MdPad::save_config`
   подставляет `base_styles` перед `Config::save`, иначе переключение
   пресетов станет необратимым.
8. **Пересборка реестра — по подписи.** `composition_signature` включает
   `[modules] enabled`, `[slots]` и mtime дерева `plugins/`. Пока подпись не
   изменилась, `sync_modules` реестр не трогает.
9. **Плагин, упавший в wasmi, не вызывается до перезапуска.** Ошибка
   сохраняется в `diagnostics()` и показывается в статус-баре/настройках.
   Строки плагина интернируются; кэш виджетов — 8 записей по тексту и
   опциям.

## Слоты, статус-бар и каркас окна

Слоты модулей — `Toolbar`, `Editor`, `Preview`, `Sidebar`. `slot_module`
берёт модуль из `[slots]` по id, иначе — первый модуль, который сам заявил
слот. Пустой слот просто ничего не рисует.

Каркас окна — отдельное дерево `layout.json` (`layout_spec::Node`): узлы
`row`/`column`/`grid`/`absolute`/`scroll`, `text`, `divider`, `image` и
слоты `toolbar`, `workspace`, `status`. `workspace` собирается из
сайдбара, редактора и превью; его реальная ширина измеряется и передаётся
модулям. Стили узлов разбирает `layout_spec::Style`; файл необязателен —
без него используется `default_spec`, уважающий `toolbar_position` и
`status_position`. Слоты, которых нет в дереве, не рисуются.

Окно настроек — не слот: оно открывается отдельным окном
`WindowKind::Dialog` (`MdPad::open_settings` → `settings::Settings`).

Статус-бар собирается из `status.left`/`status.right`. Сейчас элементы:
`panel`, `divider`, `folders`, `notes`, `words`, `chars`, `lines`, `state`,
`note`, `modes`, `settings`; `status_module` находит модуль по
`status_items()`, `status_item(id)` рисует элемент. Порядок и состав —
данные конфига; неизвестный id даёт предупреждение в настройках.

## Конфиг, темы и горячая перезагрузка

Пути (все honour `XDG_CONFIG_HOME`/`XDG_DATA_HOME`):

```
config.toml                 модули, слоты, клавиши, [layout], [ui], [styles.*]
theme.toml                  legacy-палитра
layout.json                 необязательный каркас окна
themes/<id>/colors.toml     палитра темы
themes/<id>/layout.toml     [meta], [ui], [preview], [layout], [[node]]
themes/theme                имя активной темы (файл-указатель)
icons/<name>.svg            подмена встроенных иконок
plugins/                    WASM-плагины
draft.json                  черновик (XDG_DATA_HOME)
```

Тема — папка; `themes::scan` находит папки с `colors.toml` или
`layout.toml` и читает `layout.toml`; `active()` — указатель. Без активной
темы остаются `theme.toml` + `layout.json`, затем встроенный каркас.
`themes::ensure_setup` переносит старую установку,
`preset::install_hud`/`install_tuff`/`install_standard` раскладывают
встроенные пресеты.

`ConfigReload` — единственный владелец производных значений: overrides
темы, `base_styles`, разобранный layout, SVG-иконки и mtime. Раз в секунду
цикл в `render` вызывает `check_config` → `ConfigReload::stale` →
`reload_config`; `reload_layout` перечитывает каркас, тему и иконки, но не
трогает модули. Оба пути зовут `theme::apply(cx, kind, &config.ui,
reload.overrides())`, поэтому новый путь перезагрузки не может потерять
цвета пользователя.

`Config::save` сериализует `Config` в TOML и накладывает его на текущий
файл через `toml_edit`: комментарии и незнакомые ключи переживают запись.

## Настройки

`Settings` — отдельная entity в окне-диалоге. Вкладки: **«Редактор»**,
**«Вид»**, **«Плагины»** и **«Дополнительно»**. Переключение вкладки меняет
только правую колонку.

Поля модулей рисуются по `SettingField`/`SettingKind` (`Toggle`, `Number`,
`Text`), значения лежат в `[options.<module id>]`. «Модули» включает и
выключает id через `set_module_enabled`; «Плагины» показывает папки и
одиночные файлы, кнопки «Включить/Выключить», «Установить файл…»,
«Установить папку…», «Открыть папку», «Обновить». `plugin_manifest::install`
копирует пакет и не перезаписывает существующий.

## Vim

Слой разделён на два модуля:

- `vim.rs` — чистые функции: движения по байтовым смещениям, регистры,
  `reflow`, маппинг кириллицы на физические клавиши. Без GPUI, поэтому
  проверяется без окна. `MotionKind` (`Exclusive`/`Inclusive`/`Linewise`)
  объявлен в `app.rs` рядом с `vim_operator_motion`.
- `vim_state.rs` — `VimState`: `VimMode` (`Normal`, `Insert`, `Replace`,
  `Visual`, `VisualLine`, `VisualBlock`, `Command`), `VisualState`,
  `RepeatState`, `UndoState`, `CommandLine`, `Prefixes`, `Marks`, регистры,
  поиск, счётчики, `curswant`. Поля приватны, переходы — именованными
  методами.

Перехват идёт в capture-фазе на панели редактора. Во всех режимах, кроме
Insert, редактор readonly, поэтому случайные символы не попадают в текст.
Enter приходит через `InputEvent::PressEnter`; отложенная команда
выполняется в ближайшем `render`, где доступен `Window`.

Границы операторов нормализуются один раз в `vim_operator_motion`:
linewise расширяется до строк, exclusive-конец в начале строки отступает на
символ, `dw` на последнем слове не съедает `\n`. Слова делятся на
word/punct/blank; `cw` ведёт себя как `ce` только на слове.

Блочная каретка считается от `vim_caret_offset`, пара `(anchor, head)` для
charwise visual — из живого выделения (`vim_visual_pair`). Блочный visual
использует мультиселекты, вставка `I/A/c` — собственные offset-списки.

Поддержанные команды и ограничения перечислены в README; здесь важно, что
`gq` реализован через `vim::reflow(…, 80)`, а `=` принимается и ничего не
делает. Не реализованы сплиты, табы, буферы, фолдинг и LSP. Поведение
сверяется с Neovim: `python3 tools/vim_oracle.py '<keys>' $'text'` (нужен
`nvim`).

## Превью, картинки, режим чтения

`MarkdownEnhancer`:

```rust
pub trait MarkdownEnhancer: Send + Sync {
    fn name(&self) -> &'static str;
    fn apply(&self, view: TextView, config: &Config, width: f32) -> TextView;
}
```

`module::markdown_enhancers` собирает их из включённых модулей;
`mdpad-mod-preview` применяет каждый к основному `TextView` и к вложенным
`TextView` пунктов списков. WASM-плагин с `math` становится таким
enhancer'ом (`WasmMathEnhancer`): `$…$` и `$$…$$` рендерятся в SVG,
кэшируются в памяти и в `~/.cache/mdpad/math`.

`mdpad-core::images` резолвит источники (`resolve_base`, `image_source`):
`data:` декодируется и кэшируется по строке, локальные пути отдаются
`Resource::Path` (файл читает и кэширует GPUI), `http(s)` остаются URI.
`save_asset`/`import_asset` кладут байты в `<vault>/assets/` (или рядом с
заметкой), подбирают имя без коллизий и возвращают ссылку относительно
базы; этим пользуются вставка из буфера и drag-and-drop. `![[файл.png]]`
раскрывается в обычную картинку до парсинга, кроме блоков кода.

В режиме чтения фокус не отдаётся скрытому `Textarea`, а корень окна
содержит `gpui_base::TextSelectionLayer` — без него `TextView` не начинает
выделение и не обрабатывает `Ctrl+C`. Чекбоксы задач — блочный
`MarkdownPlugin` (`mdpad-task-list`): смещение чекбокса — байтовая позиция
`[`, клик вызывает `MdPad::toggle_task_checkbox`, который меняет ровно
байт и сохраняет выделение, scroll и undo.

## WASM-плагины (обзор)

`mdpad-mod-wasm` загружает пакеты из `~/.config/mdpad/plugins/`, даёт
гостю `alloc`, `render`/`ui`/`panel`/`manifest`/`math` и превращает ответ
в элементы статус-бара, слота или Markdown-превью. Плагин изолирован:
импортов нет, 20 млн инструкций на вызов, 16 МиБ линейной памяти, ответ до
256 КиБ; упавший гость помечается сбойным до перезапуска. Виджеты и
кэширование описаны в PLUGINS.md.

Плагин с манифестом, собранным под другой ABI, не инстанцируется:
`load_plugins` проверяет `abi_problem` до разбора wasm и кладёт в реестр
`RejectedPlugin` — он остаётся видимым в настройках и статус-баре с
причиной, чтобы включённый плагин не выглядел как «модуль не найден».

Манифест, версия ABI, экспорты, подключение слотов и установка —
[docs/plugins.md](./docs/plugins.md).

## Тесты и ворота

`./scripts/check.sh` — единственные ворота: `cargo fmt --check`,
`cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test --workspace` и сборка всех `plugins/*` под wasm32.

| Тест | Что проверяет |
| --- | --- |
| `crates/mdpad-core/tests/ui_smoke.rs` | headless GPUI (`TestAppContext`): ввод, сохранение, черновик, Vim, командная строка |
| `crates/mdpad-core/tests/vault_watch.rs` | watcher на временном хранилище: появление, удаление, `write_atomic`, мусор |
| `crates/mdpad-core/tests/vault_ops_incremental.rs` | точечные правки дерева дают то же, что полный rescan; неизвестное — rescan |
| `crates/mdpad-core/tests/format_equiv.rs` | дифференциальный оракул: байтовый `format::apply` против char-index реализации |
| `crates/mdpad-core/tests/plugin_abi.rs` | отсутствующий `abi` = 1, будущий и нулевой ABI отклоняются |
| `crates/mdpad-core/tests/durability.rs` | черновик и конфиг переживают плохие записи |
| `crates/mdpad-core/tests/layout_spec.rs`, `crates/mdpad-core/tests/preset.rs` | каркас окна и установка тем |
| `crates/mdpad-mod-wasm/tests/{host,abi}.rs` | sandbox/лимиты хоста и отказ по ABI в `load_plugins` |

Тесты с GPUI/wasm-типами живут в `tests/`, а не в `#[cfg(test)]` ядра —
иначе rustc тратит минуты на раскрытие атрибутных макросов.

## Что осталось в ядре

- Файловые диалоги открытия/сохранения/выбора папки (`rfd`).
- Действия форматирования (`FormatAction`) и сплит с его минимальными
  размерами.
- Автосохранение, конфликт и подтверждение удаления — встроенные диалоги
  `MdPad`, а не отдельные модули.
- Черновик и его гейт записи.
