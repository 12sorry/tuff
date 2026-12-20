# tuff

**Русский** | [English](./README.en.md)

Небольшой нативный редактор Markdown с живым GFM-предпросмотром на GPU. Написан на [GPUI](https://gpui.rs) и [GPUI Kit](https://gpui-kit.com).

> **Дисклеймер.** Сделано для себя при активном участии нейросетей. Без претензий на чистую архитектуру, без обещанной поддержки и без попыток продать это кому-то за деньги. Юзайте на свой страх и риск; если у вас горит от AI-кода, просто закройте вкладку.
>
> По духу это **WTFPL — Do What The Fuck You Want To Public License**: делайте с этим что хотите, претензии не принимаются. Формально в репозитории лежит [MIT](./LICENSE).

Бинарник и папки настроек для совместимости по-прежнему называются `mdpad` (`/usr/bin/mdpad`, `~/.config/mdpad`, `~/.local/share/mdpad`), чтобы старые конфиги, темы и плагины не отвалились.

## Что умеет

- **Три режима (`EDIT`, `SPLIT`, `READ`)** с синхронизацией прокрутки. В режиме `EDIT` по умолчанию работает собственный **Live Preview** в стиле Obsidian (отдельный переиспользуемый крейт [`tuff-live`](./crates/tuff-live/README.md)) с выбором режима раскрытия синтаксиса (`PerSpan` / `PerLine` / `AlwaysRaw`), нативными GFM-таблицами, Obsidian callout'ами (`[!NOTE]`, `[!TIP]`, `[!WARNING]`, `[!CAUTION]` и др.), inline `<svg>`, картинками, формулами, WASM-блоками кода, кликабельными `Ctrl+Click` ссылками/`[[wikilinks]]` с URL-тултипом и поддержкой Vim. В тулбаре есть расширенный набор инструментов и быстрые переключатели `LIVE`/`SRC` и `SPAN`/`LINE`/`RAW`. В `READ` можно кликать по чекбоксам задач.
- **Хранилище в стиле Obsidian**: дерево заметок и папок в сайдбаре, создание, переименование, дублирование, перетаскивание мышью, удаление в `<vault>/.trash` (или сразу с диска, если так настроить).
- **Поиск и быстрые переходы**: быстрый переключатель заметок (`Ctrl+P`), поиск по тексту (`Ctrl+F` или `/` и `?` в Vim с подсветкой во всех режимах), полнотекстовый поиск по хранилищу (`Ctrl+Shift+F`, `Space /`, `:grep`).
- **Vim-режим и обычный Undo**: полноценный Vim-слой с русской раскладкой (`langmap`), либо привычный режим с единым `Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y` (для набора, форматирования и чекбоксов).
- **Настройки на 4 вкладки** («Редактор», «Вид», «Плагины», «Дополнительно»): выбор папки хранилища, шрифты, размер текста, язык интерфейса (`ru` / `en`), темы и модули. Всё применяется сразу и пишется в `config.toml`.
- **Безопасное автосохранение и черновик**: черновик (`draft.json`) пишется атомарно не чаще раза в 250 мс. Если открытый файл изменили снаружи, редактор не затрёт его молча, а спросит, что делать (перезаписать, перечитать или сохранить как).
- **Картинки без лишней магии**: локальные файлы, поиск вложений по подпапкам хранилища, `data:image/...`, Obsidian-вставки `![[файл.png]]` и встроенные блоки `<svg>...</svg>`. Вставка из буфера (`Ctrl+V`) и drag-and-drop копируют файл в `<vault>/assets/`.
- **Темы и раскладки с hot-reload**: светлая/тёмная тема, встроенные пресеты `tuff` и `hud`, плюс свой `layout.json` или папки в `themes/`, которые подхватываются на лету примерно за секунду.
- **WASM-плагины (ABI v2)**: песочница на `wasmi` с лимитами памяти и инструкций, поддержкой виджетов статус-бара, панелей, формул и кастомных code-блоков.

## Переиспользуемый крейт `tuff-live`

Движок Live Preview вынесен в отдельный крейт [`crates/tuff-live`](./crates/tuff-live/README.md) без зависимости от `mdpad-core` (встроенные Undo/Redo, GFM-таблицы, callout'ы, inline `<svg>`, подсветка кода, `Ctrl`-hover URL-тултип, IME, `PerSpan`/`PerLine`/`AlwaysRaw`). Можно подключить прямо из этого репозитория:

```toml
[dependencies]
tuff-live = { git = "https://github.com/12sorry/tuff", package = "tuff-live" }
```

## Запуск и установка

### Зависимости

- GPU с Vulkan (проверено на AMD Radeon под Wayland / niri; через XWayland тоже работает).
- GTK 3 для нативных диалогов выбора файлов (`libgtk-3-dev` / `gtk3`).
- Шрифты `Noto Sans` и `JetBrains Mono` в системе.
- Rust `1.99.1` (зафиксирован в `rust-toolchain.toml`).

### Запуск из исходников

```sh
cargo run -p mdpad --release
```

Можно сразу передать файл:

```sh
cargo run -p mdpad --release -- ~/notes/ideas.md
```

Собранный бинарник лежит в `target/release/mdpad`.

### Пакет для Arch / CachyOS

Всё для сборки пакета лежит в `packaging/` (`PKGBUILD`, `tuff.desktop`, `tuff.svg`). Пакет ставит `/usr/bin/mdpad`, ярлык `tuff.desktop`, иконку `tuff.svg` и лицензию в `/usr/share/licenses/tuff/`. Репозиторий: <https://github.com/12sorry/tuff>.

```sh
cd /путь/к/tuff
git archive --prefix=tuff-0.1.0/ -o packaging/tuff-0.1.0.tar.gz HEAD
cd packaging
makepkg -si
```

Если Rust стоит через `rustup`, а не пакетом из репозитория дистрибутива, `pacman` его не увидит: запускайте `makepkg -si --nodeps`. При обновлении версии меняйте и `[workspace.package] version` в `Cargo.toml`, и `pkgver` в `packaging/PKGBUILD`.

### Установка локально без пакетного менеджера

```sh
cargo build -p mdpad --release
install -Dm755 target/release/mdpad ~/.local/bin/mdpad
install -Dm644 packaging/tuff.svg ~/.local/share/icons/hicolor/scalable/apps/tuff.svg
install -Dm644 packaging/tuff.desktop ~/.local/share/applications/tuff.desktop
```

Для локальной установки поправьте в ярлыке `Exec=` и `TryExec=` на путь к вашему бинарнику. Ярлык регистрирует `MimeType=text/markdown;text/x-markdown;` и `StartupWMClass=tuff`, чтобы `.md` открывались двойным кликом, а док не плодил вторую иконку.

## Горячие клавиши

| Клавиши | Действие |
| --- | --- |
| `Ctrl + O` | Открыть файл |
| `Ctrl + Shift + O` | Открыть папку-хранилище |
| `Ctrl + S` / `Ctrl + Shift + S` | Сохранить / Сохранить как |
| `Ctrl + P` | Быстрый переход к заметке |
| `Ctrl + F` / `Ctrl + Shift + F` | Поиск в заметке / по хранилищу (без Vim) |
| `Ctrl + Z` / `Ctrl + Shift + Z` / `Ctrl + Y` | Отменить / вернуть правку (без Vim) |
| `Ctrl + B` / `Ctrl + I` / `Ctrl + K` | Жирный / курсив / ссылка |
| `Ctrl + E` | Показать или скрыть сайдбар |
| `Ctrl + Shift + E` | Переключить Live Preview / исходный код (в Vim: `Space E` / `Space l`) |
| `Ctrl + 1` / `2` / `3` | Режимы `EDIT` / `SPLIT` / `READ` |
| `Ctrl + H` / `Ctrl + L` | Перевести фокус в сайдбар / обратно в редактор |

В сайдбаре работают стрелки и Vim-навигация (`j`/`k`, `h`/`l`, `g`/`G`, `Enter`, `q` или `Esc` для возврата в редактор), а также клавиши операций (как в neo-tree) и контекстное меню по ПКМ:

- `a` / `A`: новая заметка / новая папка
- `r`: переименовать (также работает двойной клик)
- `d`: удалить (с подтверждением)
- `c`: дублировать рядом
- `y` / `x` / `p`: скопировать / вырезать / вставить узел
- `Y`: скопировать путь в буфер
- `R`: обновить дерево

## Vim-режим

Включается в настройках («Редактор») или в `config.toml`:

```toml
[editor]
vim = true
j_k_visual = true   # j/k по визуальным строкам (false: по логическим)
```

Что работает:
- **Режимы**: `i I a A o O`, `R`, `v`, `V`, `Ctrl+v` (block visual), `:`, `/`, `?`, `Esc`, `Ctrl+[`. Каретка в Normal/Visual блочная, в Insert вертикальная.
- **Движения и операторы**: `h j k l`, `w W b B e E`, `ge gE`, `0 ^ $`, `gg G`, `%`, `{ }`, `( )`, `|`, `+ -`, `f F t T ; ,`, `H M L`, `gj gk`, `Ctrl+d/u/f/b`, `zz/zt/zb`, `x X s S`, `d/y/c`, `p/P`, `r`, `~`, `J`, `>>`/`<<`, `gU/gu/g~`, `gq`, `=`, `u`, `Ctrl+r`, forced motions (`dv{motion}`, `dV{motion}`), `curswant`.
- **Текстовые объекты, метки, макросы и повтор**: `iw/aw`, `iW/aW`, `i"/i'/i\``, `i(/i[/i{/i<`, `ip/ap`, `is/as`, `it/at` (включая счётчики вроде `d2iw`), регистры (`"`, `0`, `1–9`, `-`, `a–z`, `A–Z`, `_`, `"+`, `"*`), метки (`m{a-z}`, `` `a ``, `'a`, `gv`), макросы (`q{reg}...q`, `@{reg}`, `@@`), точка `.`.
- **Поиск и команды**: `/`, `?`, `n`, `N`, `*`, `#`, `:noh`, `:grep`, `:w`, `:wq`, `:q`, `:q!`, `:e`, `:N`, `:set wrap/nowrap`, `:set ignorecase`, `:s/old/new/g`, `:%s/old/new/g`, `:sort`.
- **Русская раскладка и буфер**: кириллица маппится на физические клавиши (`Ф/Г/Д` работают как `F/G/D`, `ё` как `` ` ``). `p`/`P` берут из системного буфера, если регистр пуст; `"+y`/`"+p` работают явно. `Space e` переключает сайдбар и в редакторе, и в режиме чтения.

Чего в Vim-слое нет: сплитов, табов, буферов, фолдинга и LSP-команд. `gq` переносит строки по 80 колонкам, `=` работает как no-op.

## Конфиг, темы и картинки

При первом запуске создаются файлы в `$XDG_CONFIG_HOME/mdpad/` (по умолчанию `~/.config/mdpad/`):

```text
config.toml   # основные настройки, модули, статус-бар, клавиши
theme.toml    # цвета светлой и тёмной темы
layout.json   # опциональный каркас окна
themes/       # темы в виде папок (colors.toml + layout.toml)
plugins/      # WASM-плагины
icons/        # свои SVG вместо встроенных иконок
```

Пример основных секций `config.toml`:

```toml
[status]
left = ["settings"]
right = ["state", "note", "words"]

[keymap]
toggle_sidebar = "ctrl-shift-e"

[toolbar]
items = ["bold", "italic", "divider", "list", "quote"]

[layout]
sidebar_width = 300.0
sidebar_side = "right"
toolbar_position = "bottom"
status_position = "top"
split_ratio = 0.6
window_width = 1200.0
window_height = 820.0
window_mode = "windowed"   # windowed | maximized | fullscreen
content_align = "left"     # left | center | full
preview_max_width = 760.0
transition_ms = 220.0      # плавный переход раскладки/темы, 0 выключает

[editor]
vim = true
autosave = true
autosave_ms = 1500

[vault]
delete = "trash"           # trash | permanent

[ui]
language = "ru"            # "ru" | "en"
font_size = 13.0
small_size = 11.0
mono_font_size = 13.5

[images]
base = "note"              # note | vault | custom
custom_base = ""
assets_dir = "assets"
```

Темы лежат в `~/.config/mdpad/themes/<имя>/` (`colors.toml` + `layout.toml`), а имя активной темы хранится в файле `theme`. При сохранении файлов темы или конфига интерфейс перестраивается сам примерно за секунду. Подробнее о каркасе и пресетах есть в [examples/tuff/DESIGN.md](./examples/tuff/DESIGN.md) и [examples/hud/README.md](./examples/hud/README.md).

Черновик сохраняется в `$XDG_DATA_HOME/mdpad/draft.json` (обычно `~/.local/share/mdpad/draft.json`). Если файл окажется битым, он переименуется в `draft.json.corrupt-<unix>`, чтобы не потерять данные.

## WASM-плагины

Плагины кладутся в `~/.config/mdpad/plugins/<имя>/` (с `manifest.toml` и `.wasm`/`.wat`) или устанавливаются прямо из **Настройки → Плагины** («Установить файл…» / «Установить папку…»). Включаются через UI или в `[modules] enabled` по id `wasm.<имя>`.

Изоляция ABI v2:
- 100 млн инструкций на вызов (`FUEL_PER_CALL`), 16 МиБ линейной памяти, ответ до 1 МиБ;
- WASI, доступ к ФС и произвольная сеть закрыты;
- под ABI 2 гость может импортировать безопасные хост-функции `mdpad` (`now_ms`, `log`, `kv_get`/`kv_set` в `~/.local/share/mdpad/plugin-data/<id>.json` и `http_get` строго по белому списку доменов из `[permissions] http`);
- поддерживаются виджеты статус-бара, боковые панели, рендер формул (`math` / `math_render`) и кастомных fenced-блоков (`code_blocks` + `render_block`).

Готовые примеры лежат в `examples/plugins/formula/` (WAT) и в `plugins/` (`wordcount`, `counter`, `outline`, `weather`). Полный разбор для разработчиков: [PLUGINS.md](./PLUGINS.md), [docs/plugins.md](./docs/plugins.md) и [ARCHITECTURE.md](./ARCHITECTURE.md).

## Ограничения

- Внешние `http(s)://` картинки в предпросмотре не скачиваются (вместо них рисуется заглушка с адресом; если картинка нужна, положите её локально в `<vault>/assets/`).
- Жирное начертание в предпросмотре зависит от того, находит ли GPUI bold-вариант выбранного шрифта; иначе выделение делается цветом темы.
- UI проверяется headless-тестами GPUI без дисплея и GPU; реальный рендер на экране проверяется глазами.

## Структура, проверки и лицензия

```text
Cargo.toml                 workspace
crates/
  mdpad-core/              ядро: MdPad, слоты, команды, конфиг, черновик, темы, настройки
  mdpad-app/               бинарник: запуск окна и сборка модулей
  mdpad-mod-toolbar/       панель форматирования
  mdpad-mod-editor/        редактор
  mdpad-mod-preview/       предпросмотр Markdown
  mdpad-mod-sidebar/       дерево хранилища
  mdpad-mod-status/        элементы статус-бара
  mdpad-mod-wasm/          хост WASM-плагинов (wasmi)
  mdpad-modules/           composition root со списком штатных модулей
plugins/                   примеры WASM-плагинов (wordcount, counter, outline, weather)
```

Локальный прогон форматирования, `clippy`, всех тестов (включая headless UI) и сборки плагинов под `wasm32`:

```sh
./scripts/check.sh
```

История изменений: [CHANGELOG.md](./CHANGELOG.md).

Иконки взяты из [material-design-icons](https://github.com/google/material-design-icons) (outlined, Apache 2.0, см. `crates/mdpad-core/assets/icons/LICENSE`). Сам проект формально под лицензией [MIT](./LICENSE), но отношение к коду описано в самом начале.
