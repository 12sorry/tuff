#![recursion_limit = "512"]

//! Runtime plugins for mdpad.
//!
//! A plugin is a WebAssembly module in `~/.config/mdpad/plugins/`. It gets
//! the current document text and returns either a short UTF-8 string or a
//! declarative widget tree (JSON) that mdpad renders in the status bar.
//!
//! Guest ABI:
//!
//! ```text
//! alloc(len: i32) -> i32             // allocate a buffer, return its address
//! render(ptr: i32, len: i32) -> i32  // read the document, return text address
//! result_len() -> i32                // byte length of the text answer
//!
//! ui(ptr: i32, len: i32) -> i32      // optional: JSON widget tree
//! ui_len() -> i32                    // byte length of the JSON answer
//! command(ptr: i32, len: i32)        // optional: action from a widget button
//! ```
//!
//! Widgets: `label {text, muted?}`, `button {label, action}`, `divider`,
//! `row {items}`.
//!
//! Guests are isolated: no imports, 20M instructions per call and 16 MiB of
//! linear memory. A plugin that traps is marked failed, reported through
//! `Module::diagnostics` and not called again until the app restarts. Results
//! are cached by document text and options, so the guest runs only when the
//! document changes.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui_kit::base::text::{
    markdown_ast, InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext,
    MarkdownPlugin,
};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::text::TextView;
use gpui_kit::component::theme::{Theme, ThemeColor};
use gpui_kit::component::Sizable;
use gpui_kit::prelude::*;
use gpui_kit::*;
use mdpad_core::config::Config;
use mdpad_core::layout_spec::transition_animates;
use mdpad_core::module::{MarkdownEnhancer, Module, SettingField, SettingKind, Slot};
use mdpad_core::plugin_manifest::{self, PluginManifest};
use mdpad_core::MdPad;
use serde::Deserialize;
use wasmi::{
    Caller, Config as WasmConfig, Engine, Instance, Linker, Memory, Module as WasmModule, Store,
    StoreLimits, StoreLimitsBuilder,
};

thread_local! {
    /// Per-widget input state, keyed by `module:input:action`.
    static INPUTS: RefCell<HashMap<String, (Entity<InputState>, Subscription)>> =
        RefCell::new(HashMap::new());
}

/// Instructions a plugin may run per call. A runaway loop is stopped here
/// instead of freezing the UI thread.
const FUEL_PER_CALL: u64 = 100_000_000;
/// Linear memory ceiling for one plugin instance.
const MEMORY_LIMIT: usize = 16 * 1024 * 1024;
/// Maximum byte length of a string returned by a guest (`math`, `render_block`, etc.).
const MAX_GUEST_OUTPUT: usize = 1024 * 1024;
/// Maximum byte length of an HTTP response or KV store file.
const MAX_HOST_PAYLOAD: usize = 256 * 1024;
/// Rendered widget trees kept per plugin, across both render channels.
const WIDGET_CACHE_LIMIT: usize = 8;

/// Host state that `wasmi` reads its resource limits and capabilities from.
struct HostState {
    limits: StoreLimits,
    plugin_id: String,
    manifest: PluginManifest,
    logs: Arc<Mutex<Vec<String>>>,
}

impl HostState {
    fn new(plugin_id: String, manifest: PluginManifest, logs: Arc<Mutex<Vec<String>>>) -> Self {
        Self {
            limits: StoreLimitsBuilder::new().memory_size(MEMORY_LIMIT).build(),
            plugin_id,
            manifest,
            logs,
        }
    }

    fn push_log(&self, message: String) {
        if let Ok(mut logs) = self.logs.lock() {
            if logs.len() >= 16 {
                logs.remove(0);
            }
            logs.push(message);
        }
    }
}

/// Intern a string that the `Module` trait exposes as `&'static str`.
///
/// A registry rebuild reloads plugins; without interning every reload would
/// leak a fresh copy of the same id and label.
fn intern(text: &str) -> &'static str {
    static POOL: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let pool = POOL.get_or_init(|| Mutex::new(HashSet::new()));
    let mut pool = pool.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(existing) = pool.get(text) {
        return existing;
    }
    let leaked: &'static str = Box::leak(text.to_owned().into_boxed_str());
    pool.insert(leaked);
    leaked
}

/// Intern a list of status item ids.
fn intern_items(items: &[String]) -> &'static [&'static str] {
    static POOL: OnceLock<Mutex<HashMap<String, &'static [&'static str]>>> = OnceLock::new();
    let pool = POOL.get_or_init(|| Mutex::new(HashMap::new()));
    let mut pool = pool.lock().unwrap_or_else(|poison| poison.into_inner());
    let key = items.join("\u{1f}");
    if let Some(existing) = pool.get(&key) {
        return existing;
    }
    let leaked: Vec<&'static str> = items.iter().map(|item| intern(item)).collect();
    let leaked: &'static [&'static str] = Box::leak(leaked.into_boxed_slice());
    pool.insert(key, leaked);
    leaked
}

/// Render channels; part of the widget cache key.
const CHANNEL_STATUS: u8 = 0;
const CHANNEL_SLOT: u8 = 1;

/// Cache key for a rendered widget tree, including optional periodic refresh bucket.
fn cache_key(channel: u8, text: &str, options: &str, refresh_secs: Option<u64>) -> (u8, u64) {
    let bucket = refresh_secs
        .filter(|&secs| secs > 0)
        .map(|secs| unix_now_secs() / secs)
        .unwrap_or(0);
    (
        channel,
        stable_hash(text)
            ^ stable_hash(options).rotate_left(17)
            ^ bucket.wrapping_mul(0x9e37_79b9_7f4a_7c15),
    )
}

fn unix_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Stable 64-bit FNV-1a: cache keys must not change when the compiler does.
fn stable_hash(text: &str) -> u64 {
    stable_hash_bytes(text.as_bytes())
}

fn stable_hash_bytes(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Optional per-widget styling; omitted fields fall back to the theme.
#[derive(Clone, Debug, Default, Deserialize)]
struct WidgetStyle {
    color: Option<String>,
    background: Option<String>,
    border: Option<String>,
    border_width: Option<f32>,
    radius: Option<f32>,
    font_size: Option<f32>,
    width: Option<f32>,
    height: Option<f32>,
    padding: Option<f32>,
    gap: Option<f32>,
    opacity: Option<f32>,
    gradient: Option<Vec<String>>,
    gradient_angle: Option<f32>,
    glow: Option<String>,
    glow_blur: Option<f32>,
    glow_spread: Option<f32>,
    glow_alpha: Option<f32>,
    /// Ambient animation: `pulse`, `blink`, `scan`, `fade`, `spin`.
    animate: Option<String>,
    animate_speed: Option<f32>,
    animate_amount: Option<f32>,
}

impl Widget {
    fn style(&self) -> Option<&WidgetStyle> {
        match self {
            Widget::Label { style, .. }
            | Widget::Button { style, .. }
            | Widget::Divider { style }
            | Widget::Progress { style, .. }
            | Widget::Input { style, .. }
            | Widget::List { style, .. }
            | Widget::Chart { style, .. }
            | Widget::Row { style, .. } => style.as_ref(),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Widget {
    Label {
        text: String,
        #[serde(default)]
        muted: bool,
        #[serde(default)]
        style: Option<WidgetStyle>,
    },
    Button {
        label: String,
        action: String,
        #[serde(default)]
        style: Option<WidgetStyle>,
    },
    Divider {
        #[serde(default)]
        style: Option<WidgetStyle>,
    },
    Progress {
        #[serde(default)]
        value: f32,
        #[serde(default)]
        style: Option<WidgetStyle>,
    },
    Input {
        #[serde(default)]
        value: String,
        #[serde(default)]
        placeholder: Option<String>,
        action: String,
        #[serde(default)]
        width: f64,
        #[serde(default)]
        style: Option<WidgetStyle>,
    },
    List {
        items: Vec<String>,
        #[serde(default)]
        selected: Option<usize>,
        action: String,
        #[serde(default)]
        height: f64,
        #[serde(default)]
        style: Option<WidgetStyle>,
    },
    Checkbox {
        label: String,
        #[serde(default)]
        checked: bool,
        action: String,
    },
    Chart {
        #[serde(default)]
        values: Vec<f64>,
        #[serde(default)]
        height: f64,
        #[serde(default)]
        width: f64,
        #[serde(default)]
        color: Option<String>,
        /// `bars` (default), `line`, `area`, `spark`, `ring`.
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        filled: Option<bool>,
        #[serde(default)]
        thickness: f64,
        #[serde(default)]
        style: Option<WidgetStyle>,
    },
    Stepper {
        label: String,
        value: f64,
        #[serde(default)]
        min: f64,
        #[serde(default = "default_max")]
        max: f64,
        #[serde(default = "default_step")]
        step: f64,
        action: String,
    },
    Row {
        items: Vec<Widget>,
        #[serde(default)]
        style: Option<WidgetStyle>,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
// A plugin returns either one widget or a list; boxing `Widget` would push
// an allocation into the common case, so the size skew is deliberate.
#[allow(clippy::large_enum_variant)]
enum Widgets {
    One(Widget),
    Many(Vec<Widget>),
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Manifest {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    slot: Option<String>,
    #[serde(default)]
    status_items: Option<Vec<String>>,
    #[serde(default)]
    settings: Vec<ManifestSetting>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct ManifestSetting {
    key: String,
    label: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    default: Option<serde_json::Value>,
    #[serde(default)]
    min: Option<f32>,
    #[serde(default)]
    max: Option<f32>,
    #[serde(default)]
    step: Option<f32>,
}

struct GuestHost {
    id: &'static str,
    label: &'static str,
    wasm_hash: u64,
    manifest: PluginManifest,
    engine: Engine,
    module: WasmModule,
    guest: Mutex<Option<Guest>>,
    /// First trap that killed the guest; the plugin is not called again.
    failure: Mutex<Option<String>>,
    /// Latest non-fatal diagnostic (malformed manifest or UI JSON).
    warning: Mutex<Option<String>>,
    /// Diagnostic messages emitted by `mdpad::log`.
    logs: Arc<Mutex<Vec<String>>>,
    /// Options last handed to the guest, so `set_options` runs on change only.
    options_seen: Mutex<Option<String>>,
}

pub struct WasmPlugin {
    id: &'static str,
    label: &'static str,
    title: &'static str,
    slot: Option<Slot>,
    status_items: &'static [&'static str],
    settings: Vec<SettingField>,
    refresh_secs: Option<u64>,
    code_blocks: Vec<String>,
    host: Arc<GuestHost>,
    /// Rendered widget trees keyed by `(channel, hash of text + options)`.
    cache: Arc<Mutex<HashMap<(u8, u64), Vec<Widget>>>>,
    /// Last rendered widget tree per channel, shown while a background update runs.
    last_widgets: Arc<Mutex<[Option<Vec<Widget>>; 2]>>,
    /// `(channel, cache_key)` pairs currently running on the background executor.
    inflight: Arc<Mutex<HashSet<(u8, u64)>>>,
}

struct Guest {
    store: Store<HostState>,
    instance: Instance,
    memory: Memory,
    /// Set by the first call that traps (fuel, missing memory, bad bounds).
    failure: Option<String>,
}

impl Guest {
    /// Give the guest a fresh instruction budget for the next call.
    fn refuel(&mut self) {
        if let Err(error) = self.store.set_fuel(FUEL_PER_CALL) {
            self.failure.get_or_insert_with(|| format!("fuel: {error}"));
        }
    }

    fn note_failure(&mut self, what: &str, error: wasmi::Error) {
        self.failure
            .get_or_insert_with(|| format!("{what}: {error}"));
    }

    fn write(&mut self, text: &str) -> Option<i32> {
        self.refuel();
        let alloc = self
            .instance
            .get_typed_func::<i32, i32>(&self.store, "alloc")
            .ok()?;
        let len = i32::try_from(text.len()).ok()?;
        let pointer = match alloc.call(&mut self.store, len) {
            Ok(pointer) => pointer,
            Err(error) => {
                self.note_failure("alloc", error);
                return None;
            }
        };
        let Ok(offset) = usize::try_from(pointer) else {
            self.failure
                .get_or_insert_with(|| format!("alloc: invalid pointer {pointer}"));
            return None;
        };
        if let Err(error) = self.memory.write(&mut self.store, offset, text.as_bytes()) {
            self.note_failure("write", error.into());
            return None;
        }
        Some(pointer)
    }

    fn call_string(&mut self, function: &str, length_fn: &str, text: &str) -> Option<String> {
        let pointer = self.write(text)?;
        let len = i32::try_from(text.len()).ok()?;
        let call = self
            .instance
            .get_typed_func::<(i32, i32), i32>(&self.store, function)
            .ok()?;
        let out = match call.call(&mut self.store, (pointer, len)) {
            Ok(out) => out,
            Err(error) => {
                self.note_failure(function, error);
                return None;
            }
        };
        self.refuel();
        let length = self
            .instance
            .get_typed_func::<(), i32>(&self.store, length_fn)
            .ok()?;
        let out_len = match length.call(&mut self.store, ()) {
            Ok(len) => usize::try_from(len).ok()?,
            Err(error) => {
                self.note_failure(length_fn, error);
                return None;
            }
        };
        if out_len == 0 || out_len > MAX_GUEST_OUTPUT {
            if out_len > MAX_GUEST_OUTPUT {
                self.store.data().push_log(format!(
                    "{function}: ответ {out_len} байт превышает лимит {MAX_GUEST_OUTPUT}"
                ));
            }
            return None;
        }
        let Ok(offset) = usize::try_from(out) else {
            self.failure
                .get_or_insert_with(|| format!("{function}: invalid pointer {out}"));
            return None;
        };
        let mut buffer = vec![0u8; out_len];
        if let Err(error) = self.memory.read(&self.store, offset, &mut buffer) {
            self.note_failure("read", error.into());
            return None;
        }
        Some(String::from_utf8_lossy(&buffer).into_owned())
    }

    fn command(&mut self, action: &str) -> Option<()> {
        let pointer = self.write(action)?;
        let len = i32::try_from(action.len()).ok()?;
        let call = self
            .instance
            .get_typed_func::<(i32, i32), ()>(&self.store, "command")
            .ok()?;
        self.refuel();
        if let Err(error) = call.call(&mut self.store, (pointer, len)) {
            self.note_failure("command", error);
            return None;
        }
        Some(())
    }

    fn action(&mut self, action: &str, value: Option<serde_json::Value>) -> Option<()> {
        if self.has_export("action") {
            let payload = match value {
                Some(value) => serde_json::json!({
                    "action": action,
                    "value": value,
                }),
                None => serde_json::json!({ "action": action }),
            }
            .to_string();
            let pointer = self.write(&payload)?;
            let len = i32::try_from(payload.len()).ok()?;
            let call = self
                .instance
                .get_typed_func::<(i32, i32), ()>(&self.store, "action")
                .ok()?;
            self.refuel();
            if let Err(error) = call.call(&mut self.store, (pointer, len)) {
                self.note_failure("action", error);
                return None;
            }
            return Some(());
        }
        self.command(action)
    }

    fn set_options(&mut self, json: &str) -> Option<()> {
        if !self.has_export("set_options") {
            return None;
        }
        let pointer = self.write(json)?;
        let len = i32::try_from(json.len()).ok()?;
        let call = self
            .instance
            .get_typed_func::<(i32, i32), ()>(&self.store, "set_options")
            .ok()?;
        self.refuel();
        if let Err(error) = call.call(&mut self.store, (pointer, len)) {
            self.note_failure("set_options", error);
            return None;
        }
        Some(())
    }

    fn has_export(&self, name: &str) -> bool {
        self.instance.get_export(&self.store, name).is_some()
    }
}

impl WasmPlugin {
    fn load_checked(
        path: &Path,
        id: &'static str,
        stem: &str,
        manifest_pkg: Option<PluginManifest>,
    ) -> Result<Self, String> {
        let bytes = std::fs::read(path)
            .map_err(|error| format!("не удалось прочитать {}: {error}", path.display()))?;
        let wasm_hash = stable_hash_bytes(&bytes);
        let mut config = WasmConfig::default();
        // Without fuel a `loop {}` in a guest freezes the UI thread.
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module = WasmModule::new(&engine, bytes.as_slice())
            .map_err(|error| format!("ошибка WASM: {error}"))?;
        let label: &'static str = intern(stem);
        let pkg = manifest_pkg.unwrap_or_default();
        let refresh_secs = pkg.refresh_secs;
        let code_blocks = pkg.code_blocks.clone();
        let host = Arc::new(GuestHost {
            id,
            label,
            wasm_hash,
            manifest: pkg,
            engine,
            module,
            guest: Mutex::new(None),
            failure: Mutex::new(None),
            warning: Mutex::new(None),
            logs: Arc::new(Mutex::new(Vec::new())),
            options_seen: Mutex::new(None),
        });

        let mut plugin = Self {
            id,
            label,
            title: label,
            slot: None,
            status_items: intern_items(&[id.to_owned()]),
            settings: Vec::new(),
            refresh_secs,
            code_blocks,
            host,
            cache: Arc::new(Mutex::new(HashMap::new())),
            last_widgets: Arc::new(Mutex::new([None, None])),
            inflight: Arc::new(Mutex::new(HashSet::new())),
        };

        if let Some(manifest) = plugin.host.read_manifest() {
            if let Some(title) = manifest.title {
                plugin.title = intern(&title);
            }
            plugin.slot = manifest.slot.as_deref().and_then(Slot::from_key);
            plugin.settings = manifest
                .settings
                .into_iter()
                .map(|setting| SettingField {
                    key: intern(&setting.key),
                    label: intern(&setting.label),
                    label_en: None,
                    kind: match setting.kind.as_str() {
                        "toggle" => SettingKind::Toggle {
                            default: setting
                                .default
                                .as_ref()
                                .and_then(serde_json::Value::as_bool)
                                .unwrap_or(false),
                        },
                        "text" => {
                            let default = setting
                                .default
                                .as_ref()
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("")
                                .to_owned();
                            SettingKind::Text {
                                default: intern(&default),
                            }
                        }
                        _ => SettingKind::Number {
                            default: setting
                                .default
                                .as_ref()
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(0.0) as f32,
                            min: setting.min.unwrap_or(0.0),
                            max: setting.max.unwrap_or(100.0),
                            step: setting.step.unwrap_or(1.0),
                        },
                    },
                })
                .collect();
            if let Some(items) = manifest.status_items {
                plugin.status_items = intern_items(&items);
            }
        }

        Ok(plugin)
    }

    /// Reason this plugin was stopped, if its guest trapped.
    fn failure(&self) -> Option<String> {
        self.host.failure()
    }

    fn with_guest<T>(&self, call: impl FnOnce(&mut Guest) -> Option<T>) -> Option<T> {
        self.host.with_guest(call)
    }

    fn invalidate_cache(&self) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.clear();
        }
    }

    /// Cached widget tree, when the document text and options are unchanged.
    fn cached(&self, channel: u8, text: &str, options: &str) -> Option<Vec<Widget>> {
        let key = cache_key(channel, text, options, self.refresh_secs);
        self.cache.lock().ok()?.get(&key).cloned()
    }

    fn remember(&self, channel: u8, text: &str, options: &str, widgets: &[Widget]) {
        let key = cache_key(channel, text, options, self.refresh_secs);
        if let Ok(mut cache) = self.cache.lock() {
            if cache.len() >= WIDGET_CACHE_LIMIT {
                cache.clear();
            }
            cache.insert(key, widgets.to_vec());
        }
    }
}

impl GuestHost {
    fn failure(&self) -> Option<String> {
        self.failure.lock().ok().and_then(|slot| slot.clone())
    }

    fn warning(&self) -> Option<String> {
        self.warning.lock().ok().and_then(|slot| slot.clone())
    }

    fn set_warning(&self, why: String) {
        if let Ok(mut slot) = self.warning.lock() {
            *slot = Some(why);
        }
    }

    fn clear_warning(&self) {
        if let Ok(mut slot) = self.warning.lock() {
            *slot = None;
        }
    }

    fn mark_failed(&self, why: String) {
        eprintln!("wasm: {} stopped: {why}", self.label);
        if let Ok(mut slot) = self.failure.lock() {
            slot.get_or_insert(why);
        }
    }

    /// Run `call` on the plugin's guest instance.
    ///
    /// A trap (out of fuel, bad memory access) stops the plugin until the app
    /// restarts instead of being retried on the next frame.
    fn with_guest<T>(&self, call: impl FnOnce(&mut Guest) -> Option<T>) -> Option<T> {
        if self.failure().is_some() {
            return None;
        }
        let mut guard = self.guest.lock().ok()?;
        if guard.is_none() {
            *guard = Some(self.make_guest()?);
        }
        let guest = guard.as_mut()?;
        let result = call(guest);
        let failure = guest.failure.take();
        if let Some(why) = failure {
            *guard = None;
            drop(guard);
            self.mark_failed(why);
            return None;
        }
        result
    }

    /// Hand `options` to the guest only when they changed since the last call.
    fn apply_options(&self, guest: &mut Guest, options: &str) {
        if !guest.has_export("set_options") {
            return;
        }
        let mut seen = match self.options_seen.lock() {
            Ok(seen) => seen,
            Err(poison) => poison.into_inner(),
        };
        if seen.as_deref() == Some(options) {
            return;
        }
        if guest.set_options(options).is_some() {
            *seen = Some(options.to_owned());
        }
    }

    fn make_guest(&self) -> Option<Guest> {
        let state = HostState::new(self.id.to_owned(), self.manifest.clone(), self.logs.clone());
        let mut store = Store::new(&self.engine, state);
        store.limiter(|state| &mut state.limits);
        if let Err(error) = store.set_fuel(FUEL_PER_CALL) {
            self.mark_failed(format!("fuel: {error}"));
            return None;
        }
        let mut linker = Linker::new(&self.engine);
        register_host_imports(&mut linker);
        let instance = match linker.instantiate_and_start(&mut store, &self.module) {
            Ok(instance) => instance,
            Err(error) => {
                self.mark_failed(format!("instantiate: {error}"));
                return None;
            }
        };
        let Some(memory) = instance.get_memory(&store, "memory") else {
            self.mark_failed("missing exported memory".to_owned());
            return None;
        };
        // A fresh instance has not seen any options yet.
        if let Ok(mut seen) = self.options_seen.lock() {
            *seen = None;
        }
        Some(Guest {
            store,
            instance,
            memory,
            failure: None,
        })
    }

    fn supports_math(&self) -> bool {
        self.has_any_export(&["math", "math_render"])
    }

    fn supports_render_block(&self) -> bool {
        self.has_any_export(&["render_block"])
    }

    fn has_any_export(&self, names: &[&str]) -> bool {
        if self.failure().is_some() {
            return false;
        }
        let Ok(mut guard) = self.guest.lock() else {
            return false;
        };
        if guard.is_none() {
            let Some(guest) = self.make_guest() else {
                return false;
            };
            *guard = Some(guest);
        }
        guard
            .as_ref()
            .is_some_and(|guest| names.iter().any(|name| guest.has_export(name)))
    }

    fn read_manifest(&self) -> Option<Manifest> {
        let json = self.with_guest(|guest| {
            if !guest.has_export("manifest") {
                return None;
            }
            guest.call_string("manifest", "manifest_len", "")
        })?;
        match serde_json::from_str(&json) {
            Ok(manifest) => Some(manifest),
            Err(error) => {
                self.set_warning(format!("некорректный manifest JSON: {error}"));
                None
            }
        }
    }
}

fn guest_read_string(caller: &Caller<'_, HostState>, ptr: i32, len: i32) -> Option<String> {
    let offset = usize::try_from(ptr).ok()?;
    let byte_len = usize::try_from(len).ok()?;
    if byte_len > MAX_HOST_PAYLOAD {
        return None;
    }
    let memory = caller.get_export("memory")?.into_memory()?;
    let mut buf = vec![0u8; byte_len];
    memory.read(caller, offset, &mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn guest_write_bytes(
    caller: &mut Caller<'_, HostState>,
    out_ptr: i32,
    out_cap: i32,
    bytes: &[u8],
) -> i32 {
    if bytes.len() > MAX_HOST_PAYLOAD {
        return -3;
    }
    let Ok(cap) = usize::try_from(out_cap) else {
        return -1;
    };
    if bytes.len() > cap {
        return -3;
    }
    let Ok(offset) = usize::try_from(out_ptr) else {
        return -1;
    };
    let Some(memory) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
        return -1;
    };
    if memory.write(caller, offset, bytes).is_err() {
        return -1;
    }
    i32::try_from(bytes.len()).unwrap_or(-3)
}

fn kv_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn plugin_kv_path(plugin_id: &str) -> PathBuf {
    let safe: String = plugin_id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    mdpad_core::store::data_dir()
        .join("plugin-data")
        .join(format!("{safe}.json"))
}

fn read_plugin_kv(plugin_id: &str) -> BTreeMap<String, String> {
    let path = plugin_kv_path(plugin_id);
    let Ok(raw) = std::fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn write_plugin_kv(plugin_id: &str, map: &BTreeMap<String, String>) -> bool {
    let Ok(json) = serde_json::to_string(map) else {
        return false;
    };
    if json.len() > MAX_HOST_PAYLOAD {
        return false;
    }
    let path = plugin_kv_path(plugin_id);
    mdpad_core::fsx::write_atomic(&path, json).is_ok()
}

fn host_http_get(url: &str) -> Result<Vec<u8>, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(5))
        .build();
    let response = agent
        .get(url)
        .set("User-Agent", "mdpad-wasm/2")
        .call()
        .map_err(|err| format!("http_get: {err}"))?;
    let mut buf = Vec::new();
    response
        .into_reader()
        .take((MAX_HOST_PAYLOAD + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|err| format!("http_get read: {err}"))?;
    if buf.len() > MAX_HOST_PAYLOAD {
        return Err("http_get: ответ превышает 256 КиБ".to_owned());
    }
    Ok(buf)
}

fn register_host_imports(linker: &mut Linker<HostState>) {
    let _ = linker.func_wrap("mdpad", "now_ms", |_: Caller<'_, HostState>| -> i64 {
        unix_now_ms()
    });
    let _ = linker.func_wrap(
        "mdpad",
        "log",
        |caller: Caller<'_, HostState>, ptr: i32, len: i32| {
            if let Some(msg) = guest_read_string(&caller, ptr, len) {
                caller.data().push_log(msg);
            }
        },
    );
    let _ = linker.func_wrap(
        "mdpad",
        "kv_get",
        |mut caller: Caller<'_, HostState>,
         k_ptr: i32,
         k_len: i32,
         out_ptr: i32,
         out_cap: i32|
         -> i32 {
            let Some(key) = guest_read_string(&caller, k_ptr, k_len) else {
                return -1;
            };
            let plugin_id = caller.data().plugin_id.clone();
            let value = {
                let _guard = kv_lock().lock().unwrap_or_else(|p| p.into_inner());
                read_plugin_kv(&plugin_id).get(&key).cloned()
            };
            let Some(value) = value else {
                return -2;
            };
            guest_write_bytes(&mut caller, out_ptr, out_cap, value.as_bytes())
        },
    );
    let _ = linker.func_wrap(
        "mdpad",
        "kv_set",
        |caller: Caller<'_, HostState>, k_ptr: i32, k_len: i32, v_ptr: i32, v_len: i32| -> i32 {
            let Some(key) = guest_read_string(&caller, k_ptr, k_len) else {
                return -1;
            };
            let Some(val) = guest_read_string(&caller, v_ptr, v_len) else {
                return -1;
            };
            let plugin_id = caller.data().plugin_id.clone();
            let _guard = kv_lock().lock().unwrap_or_else(|p| p.into_inner());
            let mut map = read_plugin_kv(&plugin_id);
            map.insert(key, val);
            if write_plugin_kv(&plugin_id, &map) {
                0
            } else {
                -1
            }
        },
    );
    let _ = linker.func_wrap(
        "mdpad",
        "http_get",
        |mut caller: Caller<'_, HostState>,
         url_ptr: i32,
         url_len: i32,
         out_ptr: i32,
         out_cap: i32|
         -> i32 {
            let Some(url) = guest_read_string(&caller, url_ptr, url_len) else {
                return -1;
            };
            if let Err(reason) = caller.data().manifest.check_http_url(&url) {
                caller.data().push_log(reason);
                return -1;
            }
            match host_http_get(&url) {
                Ok(bytes) => guest_write_bytes(&mut caller, out_ptr, out_cap, &bytes),
                Err(reason) => {
                    caller.data().push_log(reason);
                    -1
                }
            }
        },
    );
}

fn eval_panel(host: &GuestHost, text: &str, options: &str) -> Option<Vec<Widget>> {
    host.with_guest(|guest| {
        if !guest.has_export("panel") {
            return None;
        }
        host.apply_options(guest, options);
        let json = guest.call_string("panel", "panel_len", text)?;
        parse_widgets(host, &json)
    })
}

fn eval_widgets(host: &GuestHost, text: &str, options: &str) -> Option<Vec<Widget>> {
    host.with_guest(|guest| {
        host.apply_options(guest, options);
        if guest.has_export("ui") {
            let json = guest.call_string("ui", "ui_len", text)?;
            return parse_widgets(host, &json);
        }
        let text = guest.call_string("render", "result_len", text)?;
        Some(vec![Widget::Label {
            text,
            muted: false,
            style: None,
        }])
    })
}

fn store_cached_widgets(
    cache: &Mutex<HashMap<(u8, u64), Vec<Widget>>>,
    last: &Mutex<[Option<Vec<Widget>>; 2]>,
    channel: u8,
    key: u64,
    widgets: &[Widget],
) {
    if let Ok(mut map) = cache.lock() {
        if map.len() >= WIDGET_CACHE_LIMIT {
            map.clear();
        }
        map.insert((channel, key), widgets.to_vec());
    }
    if let Ok(mut slot) = last.lock() {
        if let Some(entry) = slot.get_mut(channel as usize) {
            *entry = Some(widgets.to_vec());
        }
    }
}

impl WasmPlugin {
    fn widgets(&self, text: &str, options: &str) -> Option<Vec<Widget>> {
        if let Some(widgets) = self.cached(CHANNEL_STATUS, text, options) {
            return Some(widgets);
        }
        let widgets = eval_widgets(&self.host, text, options)?;
        self.remember(CHANNEL_STATUS, text, options, &widgets);
        Some(widgets)
    }

    fn run_channel_async(
        &self,
        channel: u8,
        text: &str,
        options: &str,
        cx: &mut Context<MdPad>,
    ) -> Option<Vec<Widget>> {
        if let Some(widgets) = self.cached(channel, text, options) {
            return Some(widgets);
        }
        if self.host.failure().is_some() {
            return None;
        }
        let (ch, key) = cache_key(channel, text, options, self.refresh_secs);
        if let Ok(mut set) = self.inflight.lock() {
            if !set.insert((ch, key)) {
                return self
                    .last_widgets
                    .lock()
                    .ok()
                    .and_then(|slot| slot.get(channel as usize).and_then(|v| v.clone()));
            }
        } else {
            return None;
        }
        let host = self.host.clone();
        let cache = self.cache.clone();
        let last = self.last_widgets.clone();
        let inflight = self.inflight.clone();
        let text = text.to_owned();
        let options = options.to_owned();
        let refresh_secs = self.refresh_secs;
        cx.spawn(async move |entity, cx| {
            let widgets = cx
                .background_executor()
                .spawn(async move {
                    if ch == CHANNEL_SLOT {
                        eval_panel(&host, &text, &options)
                    } else {
                        eval_widgets(&host, &text, &options)
                    }
                })
                .await;
            if let Ok(mut set) = inflight.lock() {
                set.remove(&(ch, key));
            }
            if let Some(widgets) = widgets {
                store_cached_widgets(&cache, &last, ch, key, &widgets);
            }
            let _ = entity.update(cx, |_, cx| cx.notify());
            if let Some(secs) = refresh_secs.filter(|&s| s > 0) {
                let wait = secs - (unix_now_secs() % secs);
                cx.background_executor()
                    .timer(Duration::from_secs(wait.max(1)))
                    .await;
                let _ = entity.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
        self.last_widgets
            .lock()
            .ok()
            .and_then(|slot| slot.get(channel as usize).and_then(|v| v.clone()))
    }
}

fn parse_widgets(host: &GuestHost, json: &str) -> Option<Vec<Widget>> {
    match serde_json::from_str::<Widgets>(json) {
        Ok(Widgets::One(widget)) => {
            host.clear_warning();
            Some(vec![widget])
        }
        Ok(Widgets::Many(widgets)) => {
            host.clear_warning();
            Some(widgets)
        }
        Err(error) => {
            host.set_warning(format!("некорректный UI JSON: {error}"));
            None
        }
    }
}

fn default_max() -> f64 {
    100.0
}

fn default_step() -> f64 {
    1.0
}

fn apply_style<T: Styled + Sized>(
    mut element: T,
    style: &Option<WidgetStyle>,
    colors: &ThemeColor,
) -> T {
    let Some(style) = style else {
        return element;
    };
    if let Some(size) = style.font_size {
        element = element.text_size(px(size));
    }
    if let Some(color) = &style.color {
        element = element.text_color(mdpad_core::theme::color(
            &Some(color.clone()),
            colors.foreground,
        ));
    }
    if let Some(stops) = style.gradient.as_ref().filter(|stops| stops.len() >= 2) {
        let from = mdpad_core::theme::color(&Some(stops[0].clone()), colors.background);
        let to = mdpad_core::theme::color(&Some(stops[1].clone()), colors.background);
        element = element.bg(linear_gradient(
            style.gradient_angle.unwrap_or(180.0),
            linear_color_stop(from, 0.0),
            linear_color_stop(to, 1.0),
        ));
    } else if let Some(background) = &style.background {
        element = element.bg(mdpad_core::theme::color(
            &Some(background.clone()),
            colors.background,
        ));
    }
    if let Some(border) = &style.border {
        element = element
            .border(px(style.border_width.unwrap_or(1.0).clamp(0.5, 8.0)))
            .border_color(mdpad_core::theme::color(
                &Some(border.clone()),
                colors.border,
            ));
    }
    if let Some(radius) = style.radius {
        element = element.rounded(px(radius));
    }
    if let Some(width) = style.width {
        element = element.w(px(width));
    }
    if let Some(height) = style.height {
        element = element.h(px(height));
    }
    if let Some(padding) = style.padding {
        element = element.p(px(padding));
    }
    if let Some(gap) = style.gap {
        element = element.gap(px(gap));
    }
    if let Some(opacity) = style.opacity {
        element = element.opacity(opacity.clamp(0.0, 1.0));
    }
    if let Some(glow) = &style.glow {
        let alpha = style.glow_alpha.unwrap_or(0.55).clamp(0.0, 1.0);
        let color = mdpad_core::theme::color(&Some(glow.clone()), colors.primary);
        let blur = style.glow_blur.unwrap_or(16.0).clamp(0.0, 96.0);
        let spread = style.glow_spread.unwrap_or(0.0).clamp(-32.0, 32.0);
        element = element.shadow(vec![
            BoxShadow::new(px(0.0), px(0.0), color.opacity(alpha))
                .blur_radius(px(blur * 0.35))
                .spread_radius(px(spread)),
            BoxShadow::new(px(0.0), px(0.0), color.opacity(alpha * 0.55))
                .blur_radius(px(blur))
                .spread_radius(px(spread + blur * 0.15)),
        ]);
    }
    element
}

fn animate_widget(
    element: AnyElement,
    style: Option<&WidgetStyle>,
    colors: &ThemeColor,
    key: &str,
    transition_ms: f32,
) -> AnyElement {
    let Some(style) = style else {
        return element;
    };
    let kind = style.animate.as_deref().unwrap_or("");
    if kind.is_empty() || kind == "spin" || !transition_animates(transition_ms) {
        return element;
    }
    let speed = style.animate_speed.unwrap_or(3.0).clamp(0.2, 20.0);
    let amount = style.animate_amount.unwrap_or(0.35).clamp(0.0, 1.0);
    let id = format!("widget-anim-{key}");
    match kind {
        "fade" => {
            let animation =
                Animation::new(Duration::from_secs_f32(speed)).with_easing(ease_out_quint());
            div()
                .child(element)
                .with_animation(id, animation, move |element, value| {
                    element.opacity(value.clamp(0.0, 1.0))
                })
                .into_any_element()
        }
        "slide" | "slide_right" | "slide_up" | "slide_down" => {
            let animation =
                Animation::new(Duration::from_secs_f32(speed)).with_easing(ease_out_quint());
            let distance = 16.0;
            let direction = kind.to_owned();
            div()
                .child(element)
                .with_animation(id, animation, move |element, value| {
                    let progress = value.clamp(0.0, 1.0);
                    let offset = (1.0 - progress) * distance;
                    let element = element.opacity(progress);
                    match direction.as_str() {
                        "slide_right" => element.mr(px(-offset)),
                        "slide_up" => element.mt(px(offset)),
                        "slide_down" => element.mb(px(offset)),
                        _ => element.ml(px(-offset)),
                    }
                })
                .into_any_element()
        }
        "scan" => {
            let color = style
                .glow
                .as_ref()
                .map(|glow| mdpad_core::theme::color(&Some(glow.clone()), colors.primary))
                .unwrap_or(colors.primary);
            let animation = Animation::new(Duration::from_secs_f32(speed))
                .with_max_fps(20.0)
                .repeat();
            div()
                .relative()
                .child(element)
                .with_animation(id, animation, move |element, value| {
                    element.child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(relative(value))
                            .h(px(1.0))
                            .bg(color)
                            .opacity(0.45),
                    )
                })
                .into_any_element()
        }
        "blink" => {
            let animation = Animation::new(Duration::from_secs_f32(speed))
                .with_max_fps(12.0)
                .repeat();
            let low = 1.0 - amount;
            div()
                .child(element)
                .with_animation(id, animation, move |element, value| {
                    let wave = 0.5 - 0.5 * (value * std::f32::consts::TAU).cos();
                    element.opacity(low + (1.0 - low) * wave)
                })
                .into_any_element()
        }
        _ => {
            let animation = Animation::new(Duration::from_secs_f32(speed))
                .with_max_fps(12.0)
                .repeat();
            div()
                .child(element)
                .with_animation(id, animation, move |element, value| {
                    let wave = 0.5 - 0.5 * (value * std::f32::consts::TAU).cos();
                    element.opacity(1.0 - amount * 0.5 * (1.0 - wave))
                })
                .into_any_element()
        }
    }
}

struct RenderCtx<'a> {
    colors: &'a ThemeColor,
    module: &'static str,
    small: f32,
    mono_font: &'a str,
    transition_ms: f32,
    /// Corner radius of controls, from `[ui] radius`.
    radius: f32,
    app: &'a MdPad,
}

fn render_widget(
    widget: &Widget,
    rctx: &RenderCtx<'_>,
    window: &mut Window,
    counter: &mut usize,
    cx: &mut Context<MdPad>,
) -> Option<AnyElement> {
    *counter += 1;
    let id = *counter;
    let element = render_widget_inner(widget, rctx, window, id, counter, cx)?;
    Some(animate_widget(
        element,
        widget.style(),
        rctx.colors,
        &format!("{}-{id}", rctx.module),
        rctx.transition_ms,
    ))
}

fn render_widget_inner(
    widget: &Widget,
    rctx: &RenderCtx<'_>,
    window: &mut Window,
    id: usize,
    counter: &mut usize,
    cx: &mut Context<MdPad>,
) -> Option<AnyElement> {
    let colors = rctx.colors;
    let module = rctx.module;
    let small = rctx.small;
    match widget {
        Widget::Label { text, muted, style } => Some(
            apply_style(
                div()
                    .text_size(px(small))
                    .text_color(if *muted {
                        colors.muted_foreground
                    } else {
                        colors.foreground
                    })
                    .child(text.clone()),
                style,
                colors,
            )
            .into_any_element(),
        ),
        Widget::Divider { style } => Some(
            apply_style(div().w(px(1.)).h(px(14.)).bg(colors.border), style, colors)
                .into_any_element(),
        ),
        Widget::Progress { value, style } => {
            let width = style.as_ref().and_then(|style| style.width).unwrap_or(48.0);
            let height = style.as_ref().and_then(|style| style.height).unwrap_or(4.0);
            let filled = (value.clamp(0.0, 1.0) * width).max(1.0);
            let tint = style
                .as_ref()
                .and_then(|style| style.color.as_ref())
                .map(|color| mdpad_core::theme::color(&Some(color.clone()), colors.primary))
                .unwrap_or(colors.primary);
            Some(
                apply_style(
                    div()
                        .w(px(width))
                        .h(px(height))
                        .rounded(px(height / 2.0))
                        .bg(colors.muted_foreground)
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .w(px(filled))
                                .h(px(height))
                                .rounded(px(height / 2.0))
                                .bg(tint),
                        ),
                    style,
                    colors,
                )
                .into_any_element(),
            )
        }
        Widget::Checkbox {
            label,
            checked,
            action,
        } => {
            let action = action.clone();
            let checked = *checked;
            Some(
                Button::new(format!("wasm-{module}-{id}"))
                    .ghost()
                    .small()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(rctx.app.icon(
                                if checked {
                                    mdpad_core::icons::Icon::CheckBox
                                } else {
                                    mdpad_core::icons::Icon::CheckBoxBlank
                                },
                                14.,
                                colors.muted_foreground,
                            ))
                            .child(label.clone()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dispatch_module_command(module, &action, cx)
                    }))
                    .into_any_element(),
            )
        }
        Widget::Chart {
            values,
            height,
            width,
            color,
            kind,
            filled,
            thickness,
            style,
        } => {
            let kind = kind.as_deref().unwrap_or("bars");
            let tint = mdpad_core::theme::color(color, colors.primary);
            if kind == "bars" {
                let height = height.clamp(8.0, 64.0);
                let max = values.iter().cloned().fold(0.0_f64, f64::max).max(0.001);
                let mut chart = div().flex().items_end().gap_1().h(px(height as f32));
                for value in values {
                    let bar = (value / max * height).clamp(1.0, height);
                    let radius = rctx.radius.clamp(0.0, 4.0).min(2.0);
                    chart = chart.child(
                        div()
                            .w(px(3.))
                            .h(px(bar as f32))
                            .rounded(px(radius))
                            .bg(tint),
                    );
                }
                return Some(apply_style(chart, style, colors).into_any_element());
            }

            let default_height = match kind {
                "spark" => 20.0,
                "ring" => 48.0,
                _ => 40.0,
            };
            let height = if *height > 0.0 {
                height.clamp(8.0, 128.0)
            } else {
                default_height
            };
            let rule = if *thickness > 0.0 {
                *thickness as f32
            } else {
                2.0
            };
            let values = values.clone();
            let ring = kind == "ring";
            let spin = ring
                && transition_animates(rctx.transition_ms)
                && style.as_ref().and_then(|style| style.animate.as_deref()) == Some("spin");
            let phase = std::rc::Rc::new(std::cell::Cell::new(0.0_f32));
            let fill = filled.unwrap_or(false) || kind == "area";
            let palette = [
                colors.primary,
                colors.success,
                colors.warning,
                colors.danger,
                colors.info,
                colors.accent,
            ];
            let track_color = colors.border.opacity(0.45);

            let paint_phase = phase.clone();
            let mut chart = canvas(
                move |_, _, _| {},
                move |bounds, _, window, _| {
                    let width = bounds.size.width.as_f32();
                    let height = bounds.size.height.as_f32();
                    if width < 2.0 || height < 2.0 || values.is_empty() {
                        return;
                    }
                    let left = bounds.origin.x.as_f32();
                    let top = bounds.origin.y.as_f32();
                    let center = point(px(left + width / 2.0), px(top + height / 2.0));

                    if ring {
                        let total = values.iter().sum::<f64>().max(0.0001);
                        let radius = (width.min(height) / 2.0 - rule / 2.0 - 2.0).max(2.0);
                        let mut track = PathBuilder::stroke(px(rule));
                        for step in 0..=72 {
                            let angle = -std::f32::consts::FRAC_PI_2
                                + step as f32 / 72.0 * std::f32::consts::TAU;
                            let p = point(
                                px(center.x.as_f32() + radius * angle.cos()),
                                px(center.y.as_f32() + radius * angle.sin()),
                            );
                            if step == 0 {
                                track.move_to(p);
                            } else {
                                track.line_to(p);
                            }
                        }
                        track.close();
                        if let Ok(path) = track.build() {
                            window.paint_path(path, track_color);
                        }
                        let mut start = -std::f32::consts::FRAC_PI_2 + paint_phase.get();
                        for (index, value) in values.iter().enumerate() {
                            let sweep = (value / total) as f32 * std::f32::consts::TAU;
                            if sweep <= 0.0 {
                                continue;
                            }
                            let steps = ((sweep.abs() * 14.0).ceil() as usize).clamp(2, 180);
                            let mut segment = PathBuilder::stroke(px(rule));
                            for step in 0..=steps {
                                let angle = start + sweep * step as f32 / steps as f32;
                                let p = point(
                                    px(center.x.as_f32() + radius * angle.cos()),
                                    px(center.y.as_f32() + radius * angle.sin()),
                                );
                                if step == 0 {
                                    segment.move_to(p);
                                } else {
                                    segment.line_to(p);
                                }
                            }
                            if let Ok(path) = segment.build() {
                                window.paint_path(path, palette[index % palette.len()]);
                            }
                            start += sweep;
                        }
                        return;
                    }

                    let n = values.len();
                    if n < 2 {
                        return;
                    }
                    let min = values.iter().cloned().fold(f64::INFINITY, f64::min);
                    let max = values.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                    let span = (max - min).max(0.0001);
                    let plot_left = left + 2.0;
                    let plot_top = top + 2.0;
                    let plot_width = width - 4.0;
                    let plot_height = height - 4.0;
                    let points: Vec<(f32, f32)> = values
                        .iter()
                        .enumerate()
                        .map(|(index, value)| {
                            (
                                plot_left + index as f32 / (n - 1) as f32 * plot_width,
                                plot_top + (1.0 - (value - min) / span) as f32 * plot_height,
                            )
                        })
                        .collect();

                    if fill {
                        let mut area = PathBuilder::fill();
                        area.move_to(point(px(points[0].0), px(plot_top + plot_height)));
                        for (x, y) in &points {
                            area.line_to(point(px(*x), px(*y)));
                        }
                        area.line_to(point(px(points[n - 1].0), px(plot_top + plot_height)));
                        area.close();
                        if let Ok(path) = area.build() {
                            window.paint_path(path, tint.opacity(0.18));
                        }
                    }

                    let mut line = PathBuilder::stroke(px(rule));
                    for (index, (x, y)) in points.iter().enumerate() {
                        let p = point(px(*x), px(*y));
                        if index == 0 {
                            line.move_to(p);
                        } else {
                            line.line_to(p);
                        }
                    }
                    if let Ok(path) = line.build() {
                        window.paint_path(path, tint);
                    }
                },
            )
            .h(px(height as f32));
            chart = if *width > 0.0 {
                chart.w(px(*width as f32))
            } else {
                chart.w_full()
            };
            let chart = apply_style(chart, style, colors);
            if spin {
                let speed = style
                    .as_ref()
                    .and_then(|style| style.animate_speed)
                    .unwrap_or(4.0)
                    .clamp(0.5, 20.0);
                let animation = Animation::new(Duration::from_secs_f32(speed))
                    .with_max_fps(24.0)
                    .repeat();
                let phase = phase.clone();
                return Some(
                    chart
                        .with_animation(
                            format!("chart-spin-{module}-{id}"),
                            animation,
                            move |element, value| {
                                phase.set(value * std::f32::consts::TAU);
                                element
                            },
                        )
                        .into_any_element(),
                );
            }
            Some(chart.into_any_element())
        }
        Widget::Stepper {
            label,
            value,
            min,
            max,
            step,
            action,
        } => {
            let action = action.clone();
            let current = *value;
            let low = *min;
            let high = *max;
            let step = *step;
            let plus_action = action.clone();
            let plus = cx.listener(move |this, _, _, cx| {
                let next = (current + step).clamp(low, high);
                this.dispatch_module_action(module, &plus_action, Some(next), cx)
            });
            let minus = cx.listener(move |this, _, _, cx| {
                let next = (current - step).clamp(low, high);
                this.dispatch_module_action(module, &action, Some(next), cx)
            });
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(small))
                            .text_color(colors.muted_foreground)
                            .child(label.clone()),
                    )
                    .child(
                        Button::new(format!("wasm-{module}-{id}-minus"))
                            .ghost()
                            .small()
                            .compact()
                            .child(rctx.app.icon(
                                mdpad_core::icons::Icon::Remove,
                                13.,
                                colors.muted_foreground,
                            ))
                            .on_click(minus),
                    )
                    .child(
                        div()
                            .w(px(34.))
                            .text_center()
                            .text_size(px(small))
                            .font_family(rctx.mono_font.to_owned())
                            .child(format!("{value:.0}")),
                    )
                    .child(
                        Button::new(format!("wasm-{module}-{id}-plus"))
                            .ghost()
                            .small()
                            .compact()
                            .child(rctx.app.icon(
                                mdpad_core::icons::Icon::Add,
                                13.,
                                colors.muted_foreground,
                            ))
                            .on_click(plus),
                    )
                    .into_any_element(),
            )
        }
        Widget::Row { items, style } => {
            let mut row = div().flex().items_center().gap_1();
            for item in items {
                if let Some(element) = render_widget(item, rctx, window, counter, cx) {
                    row = row.child(element);
                }
            }
            Some(apply_style(row, style, colors).into_any_element())
        }
        Widget::Input {
            value,
            placeholder,
            action,
            width,
            style,
        } => {
            let action = action.clone();
            // Keyed by the action, not by the widget position: inserting a
            // widget above must not hand an input field someone else's text.
            let key = format!("{module}:input:{action}");
            let existing =
                INPUTS.with(|inputs| inputs.borrow().get(&key).map(|(state, _)| state.clone()));
            let state = match existing {
                Some(state) => state,
                None => {
                    let initial = value.clone();
                    let hint = placeholder.clone().unwrap_or_default();
                    let state = cx.new(move |cx| {
                        let mut state = InputState::new(window, cx);
                        if !initial.is_empty() {
                            state = state.default_value(initial);
                        }
                        if !hint.is_empty() {
                            state = state.placeholder(hint);
                        }
                        state
                    });
                    let subscription =
                        cx.subscribe(&state, move |this, state, event: &InputEvent, cx| {
                            if matches!(event, InputEvent::Change) {
                                let text = state.read(cx).value().to_string();
                                this.dispatch_module_text(module, &action, &text, cx);
                            }
                        });
                    INPUTS.with(|inputs| {
                        inputs
                            .borrow_mut()
                            .insert(key, (state.clone(), subscription));
                    });
                    state
                }
            };
            let mut input = Input::new(&state).appearance(false).bordered(false);
            if *width > 0.0 {
                input = input.w(px(*width as f32));
            }
            Some(apply_style(input, style, colors).into_any_element())
        }
        Widget::List {
            items,
            selected,
            action,
            height,
            style,
        } => {
            let action = action.clone();
            let mut list = div().flex().flex_col().gap_1().overflow_y_scrollbar();
            let height = if *height > 0.0 {
                *height
            } else {
                style
                    .as_ref()
                    .and_then(|style| style.height)
                    .unwrap_or(120.0) as f64
            };
            list = list.h(px(height as f32));
            for (index, item) in items.iter().enumerate() {
                let active = *selected == Some(index);
                let action = action.clone();
                let row = Button::new(format!("wasm-{module}-{id}-{index}"))
                    .ghost()
                    .small()
                    .w_full()
                    .child(
                        div()
                            .w_full()
                            .text_size(px(style
                                .as_ref()
                                .and_then(|style| style.font_size)
                                .unwrap_or(small)))
                            .text_color(if active {
                                colors.primary
                            } else {
                                colors.foreground
                            })
                            .child(item.clone()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dispatch_module_action(module, &action, Some(index as f64), cx)
                    }));
                list = list.child(row);
            }
            Some(apply_style(list, style, colors).into_any_element())
        }
        Widget::Button {
            label,
            action,
            style,
        } => {
            let action = action.clone();
            Some(
                apply_style(
                    Button::new(format!("wasm-{module}-{id}"))
                        .label(label.clone())
                        .ghost()
                        .small()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dispatch_module_command(module, &action, cx)
                        })),
                    style,
                    colors,
                )
                .into_any_element(),
            )
        }
    }
}

/// A WASM-hosted Markdown enhancer: math (`math`/`math_render`) and/or
/// fenced code blocks (`render_block` for languages listed in `code_blocks`).
struct WasmMarkdownEnhancer {
    host: Arc<GuestHost>,
    supports_math: bool,
    code_blocks: Vec<String>,
    refresh_secs: Option<u64>,
    /// Rendered formulas, shared by every `apply` of this enhancer.
    cache: Arc<Mutex<MathCache>>,
    /// Rendered code blocks, shared by every `apply` of this enhancer.
    block_cache: Arc<Mutex<CodeBlockCache>>,
    /// Bumped whenever an async math or code-block render completes.
    revision: Arc<AtomicU64>,
}

/// Bounded cache of rendered formulas: images are large, so the oldest entry
/// goes when the cache is full instead of throwing the whole thing away.
#[derive(Default)]
struct MathCache {
    entries: HashMap<String, (Arc<Image>, f32)>,
    /// Keys by recency, oldest first.
    order: VecDeque<String>,
    /// Keys currently being rendered on the background executor.
    inflight: HashSet<String>,
}

#[derive(Clone)]
enum RenderedBlock {
    Svg(Arc<Image>),
    Widgets(Vec<Widget>),
}

#[derive(Default)]
struct CodeBlockCache {
    entries: HashMap<String, RenderedBlock>,
    order: VecDeque<String>,
    inflight: HashSet<String>,
}

impl CodeBlockCache {
    fn get(&mut self, key: &str) -> Option<RenderedBlock> {
        let entry = self.entries.get(key).cloned()?;
        self.order.retain(|existing| existing != key);
        self.order.push_back(key.to_owned());
        Some(entry)
    }

    fn insert(&mut self, key: String, value: RenderedBlock) {
        if self.entries.insert(key.clone(), value).is_none() {
            self.order.push_back(key);
        }
        while self.order.len() > MATH_CACHE_LIMIT {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
    }
}

/// Formulas kept in memory per enhancer.
const MATH_CACHE_LIMIT: usize = 64;
/// `.svg` files kept in `~/.cache/mdpad/math`.
const MATH_DISK_LIMIT: usize = 512;

impl MathCache {
    fn get(&mut self, key: &str) -> Option<(Arc<Image>, f32)> {
        let entry = self.entries.get(key).cloned()?;
        self.order.retain(|existing| existing != key);
        self.order.push_back(key.to_owned());
        Some(entry)
    }

    fn insert(&mut self, key: String, value: (Arc<Image>, f32)) {
        if self.entries.insert(key.clone(), value).is_none() {
            self.order.push_back(key);
        }
        while self.order.len() > MATH_CACHE_LIMIT {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
    }
}

impl MarkdownEnhancer for WasmMarkdownEnhancer {
    fn name(&self) -> &'static str {
        "wasm.markdown"
    }

    fn apply(&self, mut view: TextView, config: &Config, width: f32) -> TextView {
        let size = config.preview.font_size.unwrap_or(config.ui.mono());
        let max_width = width.max(120.0);
        // Math glyphs are sized relative to body text, not to whatever font
        // size the plugin happens to render with.
        let scale = config.preview.math_scale.unwrap_or(1.2).clamp(0.4, 3.0);
        if self.supports_math {
            let cache = self.cache.clone();
            let block = WasmMathPlugin {
                host: self.host.clone(),
                block: true,
                size,
                max_width,
                scale,
                cache: cache.clone(),
                revision: self.revision.clone(),
            };
            view = view
                .plugin(WasmMathPlugin {
                    host: self.host.clone(),
                    block: false,
                    size,
                    max_width,
                    scale,
                    cache,
                    revision: self.revision.clone(),
                })
                .plugin(block.clone())
                .plugin(WasmDisplayParagraphPlugin { math: block });
        }
        if !self.code_blocks.is_empty() {
            view = view.plugin(WasmCodeBlockPlugin {
                host: self.host.clone(),
                langs: self.code_blocks.clone(),
                size,
                max_width,
                refresh_secs: self.refresh_secs,
                cache: self.block_cache.clone(),
                revision: self.revision.clone(),
            });
        }
        view
    }

    fn handles_math(&self) -> bool {
        self.supports_math
    }

    fn handles_code_block(&self, lang: &str) -> bool {
        let token = lang.split_whitespace().next().unwrap_or("");
        self.code_blocks
            .iter()
            .any(|declared| declared.eq_ignore_ascii_case(token))
    }

    fn widget_revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    fn render_math(
        &self,
        tex: &str,
        display: bool,
        config: &Config,
        width: f32,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        if !self.supports_math {
            return None;
        }
        let size = config.preview.font_size.unwrap_or(config.ui.mono());
        let max_width = width.max(120.0);
        let scale = config.preview.math_scale.unwrap_or(1.2).clamp(0.4, 3.0);
        let plugin = WasmMathPlugin {
            host: self.host.clone(),
            block: display,
            size,
            max_width,
            scale,
            cache: self.cache.clone(),
            revision: self.revision.clone(),
        };
        let fg = theme_foreground(cx);
        let bg = theme_background(cx);
        let max_height = if display { None } else { Some(size * 1.8) };
        match plugin.image(tex, &fg, &bg, max_height, cx) {
            Some((image, _)) => Some(plugin.display_element(image)),
            None => {
                let colors = Theme::global(cx).colors;
                let mono = theme_mono_font(cx);
                Some(
                    div()
                        .w_full()
                        .py(px(6.))
                        .px(px(10.))
                        .font_family(mono)
                        .text_size(px(size * 0.9))
                        .text_color(colors.muted_foreground)
                        .child(tex.trim().to_owned())
                        .into_any_element(),
                )
            }
        }
    }

    fn render_code_block(
        &self,
        lang: &str,
        code: &str,
        config: &Config,
        width: f32,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        if !self.handles_code_block(lang) {
            return None;
        }
        let size = config.preview.font_size.unwrap_or(config.ui.mono());
        let max_width = width.max(120.0);
        let plugin = WasmCodeBlockPlugin {
            host: self.host.clone(),
            langs: self.code_blocks.clone(),
            size,
            max_width,
            refresh_secs: self.refresh_secs,
            cache: self.block_cache.clone(),
            revision: self.revision.clone(),
        };
        let theme = Theme::global(cx);
        let colors = theme.colors;
        let fg = hex_color(colors.foreground);
        let bg = hex_color(colors.background);
        let mono = theme.mono_font_family.clone();
        let source = CodeBlockSource {
            lang: lang.to_owned(),
            code: code.to_owned(),
        };
        Some(match plugin.rendered(&source, &fg, &bg, cx) {
            Some(RenderedBlock::Svg(image)) => div()
                .w(px(max_width))
                .flex()
                .justify_center()
                .child(
                    img(ImageSource::Image(image))
                        .object_fit(ObjectFit::Contain)
                        .max_w(relative(1.0)),
                )
                .into_any_element(),
            Some(RenderedBlock::Widgets(widgets)) => {
                let mut column = div()
                    .w(px(max_width))
                    .p(px(10.))
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.background)
                    .flex()
                    .flex_col()
                    .gap_1();
                let mut counter = 0usize;
                for widget in &widgets {
                    if let Some(el) = render_preview_widget(
                        widget,
                        &colors,
                        size * 0.9,
                        &mono,
                        self.host.id,
                        &mut counter,
                    ) {
                        column = column.child(el);
                    }
                }
                column.into_any_element()
            }
            None => div()
                .w(px(max_width))
                .p(px(10.))
                .border_1()
                .border_color(colors.border)
                .font_family(mono)
                .text_size(px(size * 0.85))
                .text_color(colors.muted_foreground)
                .child(format!("Rendering {lang}…"))
                .into_any_element(),
        })
    }
}

#[derive(Clone)]
struct MathSource {
    tex: String,
    display: bool,
}

#[derive(Clone)]
struct WasmMathPlugin {
    host: Arc<GuestHost>,
    block: bool,
    size: f32,
    max_width: f32,
    scale: f32,
    cache: Arc<Mutex<MathCache>>,
    revision: Arc<AtomicU64>,
}

impl WasmMathPlugin {
    /// Target glyph size for this plugin: body size times the configured
    /// math scale. Inline and display math both use it, so a formula never
    /// dwarfs or shrinks below the surrounding prose.
    fn target_font(&self) -> f32 {
        self.size * self.scale
    }

    /// Render `tex` to an SVG scaled for the current column, returning the
    /// image and the distance from its top edge to the math baseline.
    fn image(
        &self,
        tex: &str,
        fg: &str,
        bg: &str,
        max_height: Option<f32>,
        cx: &mut App,
    ) -> Option<(Arc<Image>, f32)> {
        let target_font = self.target_font();
        // The fitted SVG depends on the plugin binary hash, column width,
        // font size and theme colors: rebuilding main.wasm invalidates the
        // cache automatically, and resizing/theme switching re-fits cleanly.
        let key = format!(
            "{:016x}|{}|{tex}|{fg}|{bg}|{target_font:.2}|{max_height:?}|{}",
            self.host.wasm_hash,
            self.block,
            (self.max_width / 8.0).round()
        );
        let should_spawn = {
            let Ok(mut cache) = self.cache.lock() else {
                return None;
            };
            if let Some(entry) = cache.get(&key) {
                return Some(entry);
            }
            cache.inflight.insert(key.clone())
        };
        if should_spawn {
            let host = self.host.clone();
            let cache = self.cache.clone();
            let revision = self.revision.clone();
            let tex = tex.to_owned();
            let fg = fg.to_owned();
            let bg = bg.to_owned();
            let max_width = self.max_width;
            let display = self.block;
            cx.spawn(async move |cx| {
                let key_for_bg = key.clone();
                let entry = cx
                    .background_executor()
                    .spawn(async move {
                        if let Some(entry) = read_disk_cache(&key_for_bg) {
                            return Some(entry);
                        }
                        let (raw_svg, explicit_baseline) = host.with_guest(|guest| {
                            if guest.has_export("math_render") {
                                let payload = serde_json::json!({
                                    "tex": tex,
                                    "display": display,
                                    "font_size": target_font,
                                    "max_width": max_width,
                                    "fg": fg,
                                    "bg": bg,
                                })
                                .to_string();
                                let raw = guest.call_string(
                                    "math_render",
                                    "math_render_len",
                                    &payload,
                                )?;
                                Some(parse_math_render_output(&raw))
                            } else {
                                let raw = guest.call_string("math", "math_len", &tex)?;
                                Some((raw, None))
                            }
                        })?;
                        let mut svg = map_svg_colors(&raw_svg, &fg, &bg);
                        let (fitted, fitted_baseline) =
                            fit_svg(&svg, target_font, max_width, max_height);
                        svg = fitted;
                        let baseline = explicit_baseline.unwrap_or(fitted_baseline);
                        write_disk_cache(&key_for_bg, &svg, baseline);
                        let image = Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()));
                        Some((image, baseline))
                    })
                    .await;
                if let Ok(mut guard) = cache.lock() {
                    guard.inflight.remove(&key);
                    if let Some(entry) = entry {
                        guard.insert(key, entry);
                    }
                }
                revision.fetch_add(1, Ordering::Release);
                cx.update(|cx| cx.refresh_windows());
            })
            .detach();
        }
        None
    }

    /// A display formula on its own line, centered in the content column.
    fn display_element(&self, image: Arc<Image>) -> AnyElement {
        div()
            .w(px(self.max_width))
            .flex()
            .justify_center()
            .child(
                img(ImageSource::Image(image))
                    .object_fit(ObjectFit::Contain)
                    .max_w(relative(1.0)),
            )
            .into_any_element()
    }
}

fn theme_foreground(cx: &mut App) -> String {
    hex_color(Theme::global(cx).colors.foreground)
}

/// The monospace family the theme carries (mirrors `ui.mono_font_family`).
/// The markdown plugins only get `&mut App`, not the `MdPad` entity, so the
/// theme is the way from here to the configured font.
fn theme_mono_font(cx: &mut App) -> gpui::SharedString {
    Theme::global(cx).mono_font_family.clone()
}

fn theme_background(cx: &mut App) -> String {
    hex_color(Theme::global(cx).colors.background)
}

fn hex_color(color: Hsla) -> String {
    let rgb = color.to_rgb();
    format!(
        "#{:02x}{:02x}{:02x}",
        (rgb.r * 255.0).round() as u8,
        (rgb.g * 255.0).round() as u8,
        (rgb.b * 255.0).round() as u8
    )
}

/// SVG renderers used by math plugins hardcode `black` for strokes and
/// `white` for "transparent" fills. Both must follow the theme instead of
/// staying literal, otherwise dark themes get invisible formulas.
///
/// The substitution is textual: it only rewrites the attributes listed below
/// when their value is *exactly* a recognized black/white spelling. Colours
/// inside `style="..."`, other hex values, unquoted values and named colours
/// other than `black`/`white` are left alone. `currentColor` is replaced
/// everywhere (it has no fixed spelling in an attribute list).
///
/// Replacements go through sentinels so the theme colour being inserted is
/// never itself matched by a later pass: a Light theme with `#ffffff` text
/// would otherwise turn freshly-substituted foreground back into background.
pub fn map_svg_colors(svg: &str, fg: &str, bg: &str) -> String {
    const FG: &str = "\u{1}mdpad-fg\u{1}";
    const BG: &str = "\u{1}mdpad-bg\u{1}";
    let mut out = svg.replace("currentColor", FG);
    for attr in ["fill", "stroke", "stop-color", "flood-color"] {
        for (from, to) in [
            ("black", FG),
            ("#000", FG),
            ("#000000", FG),
            ("rgb(0,0,0)", FG),
            ("white", BG),
            ("#fff", BG),
            ("#ffffff", BG),
            ("rgb(255,255,255)", BG),
        ] {
            for quote in ['\'', '"'] {
                out = out.replace(
                    &format!("{attr}={quote}{from}{quote}"),
                    &format!("{attr}={quote}{to}{quote}"),
                );
            }
        }
    }
    out.replace(FG, fg).replace(BG, bg)
}

fn cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
    let dir = base.join("mdpad").join("math");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn cache_file(key: &str) -> Option<PathBuf> {
    // FNV instead of `DefaultHasher`: disk keys must survive a toolchain bump.
    let dir = cache_dir()?;
    Some(dir.join(format!("{:016x}.svg", stable_hash(key))))
}

/// Keep the formula cache from growing without bound: periodically drop the
/// oldest files beyond [`MATH_DISK_LIMIT`].
fn prune_disk_cache(dir: &Path) {
    static WRITES: AtomicUsize = AtomicUsize::new(0);
    if !WRITES.fetch_add(1, Ordering::Relaxed).is_multiple_of(64) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            meta.is_file()
                .then(|| Some((meta.modified().ok()?, entry.path())))
                .flatten()
        })
        .collect();
    if files.len() <= MATH_DISK_LIMIT {
        return;
    }
    files.sort();
    let excess = files.len() - MATH_DISK_LIMIT;
    for (_, path) in files.into_iter().take(excess) {
        let _ = std::fs::remove_file(path);
    }
}

/// Cached entry layout: `baseline\n` followed by the fitted SVG. The
/// baseline cannot be recomputed from the stored SVG because scaling rewrites
/// `width`/`height` while leaving `<text y>` in the plugin's own units.
fn read_disk_cache(key: &str) -> Option<(Arc<Image>, f32)> {
    let path = cache_file(key)?;
    let text = std::fs::read_to_string(path).ok()?;
    let (baseline, svg) = text.split_once('\n')?;
    let baseline = baseline.parse().ok()?;
    let image = Arc::new(Image::from_bytes(ImageFormat::Svg, svg.as_bytes().to_vec()));
    Some((image, baseline))
}

fn write_disk_cache(key: &str, svg: &str, baseline: f32) {
    let Some(path) = cache_file(key) else { return };
    if let Some(dir) = path.parent() {
        prune_disk_cache(dir);
    }
    let _ = mdpad_core::fsx::write_atomic(&path, format!("{baseline}\n{svg}"));
}

/// Parse an SVG length. Units (`pt`, `px`, `em`, `mm`, ...) are dropped:
/// TikZJax-style SVGs advertise `width="375pt"` while their `<text>`
/// `font-size` is in the same numeric space, so the raw number is what the
/// scale ratio needs. Without this a `pt` width parsed as `None` and the
/// formula silently rendered at the plugin's own size.
fn parse_len(value: &str) -> Option<f32> {
    let value = value.trim();
    let end = value
        .find(|c: char| c.is_ascii_alphabetic() || c == '%')
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(end);
    if unit.contains('%') {
        return None;
    }
    number.parse().ok()
}

fn svg_open_tag_bounds(svg: &str) -> Option<(usize, usize)> {
    let open = svg.find("<svg")?;
    let end = svg[open..].find('>')?;
    Some((open, open + end))
}

fn svg_attr(svg: &str, name: &str) -> Option<f32> {
    let (open, close) = svg_open_tag_bounds(svg)?;
    attr_in(&svg[open..close], name)
}

fn replace_svg_attr(svg: &str, name: &str, value: f32) -> String {
    let Some((open, close)) = svg_open_tag_bounds(svg) else {
        return svg.to_owned();
    };
    let tag = &svg[open..close];
    let single = format!("{name}='");
    let double = format!("{name}=\"");
    let (rel_start, quote) = if let Some(start) = tag.find(&single) {
        (start + single.len(), '\'')
    } else if let Some(start) = tag.find(&double) {
        (start + double.len(), '"')
    } else {
        return svg.to_owned();
    };
    let start = open + rel_start;
    let Some(end) = svg[start..close].find(quote) else {
        return svg.to_owned();
    };
    let mut out = String::with_capacity(svg.len() + 8);
    out.push_str(&svg[..start]);
    out.push_str(&format!("{value:.2}"));
    out.push_str(&svg[start + end..]);
    out
}

/// Geometry the plugin's SVG advertises: canvas size, the base font size of
/// its glyphs, and the baseline of the first full-size line.
struct SvgMetrics {
    width: f32,
    height: f32,
    font_size: f32,
    baseline: f32,
}

fn attr_in(tag: &str, name: &str) -> Option<f32> {
    let single = format!("{name}='");
    let double = format!("{name}=\"");
    let (start, quote) = if let Some(start) = tag.find(&single) {
        (start + single.len(), '\'')
    } else {
        let start = tag.find(&double)?;
        (start + double.len(), '"')
    };
    let rest = &tag[start..];
    let end = rest.find(quote)?;
    parse_len(&rest[..end])
}

fn parse_math_render_output(raw: &str) -> (String, Option<f32>) {
    #[derive(Deserialize)]
    struct MathOutput {
        svg: String,
        #[serde(default)]
        baseline: Option<f32>,
    }
    if raw.trim_start().starts_with('{') {
        if let Ok(parsed) = serde_json::from_str::<MathOutput>(raw) {
            return (parsed.svg, parsed.baseline);
        }
    }
    (raw.to_owned(), None)
}

fn svg_metrics(svg: &str) -> Option<SvgMetrics> {
    let width = svg_attr(svg, "width")?;
    let height = svg_attr(svg, "height")?;
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let explicit_font_size = svg_attr(svg, "data-font-size").filter(|&s| s > 0.0);
    let explicit_baseline = svg_attr(svg, "data-baseline").filter(|&b| b >= 0.0);
    // The base size is the most common `font-size`, not the largest one:
    // \left( / \right) delimiters and big operators are drawn larger than the
    // surrounding text and would otherwise shrink the whole formula.
    let mut runs: Vec<(f32, f32)> = Vec::new();
    let mut rest = svg;
    while let Some(start) = rest.find("<text ") {
        rest = &rest[start + 6..];
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[..end];
        rest = &rest[end..];
        let size = attr_in(tag, "font-size").unwrap_or(0.0);
        if size > 0.0 {
            runs.push((size, attr_in(tag, "y").unwrap_or(0.0)));
        }
    }
    if runs.is_empty() {
        // Pure `<path>` SVGs (KaTeX / MathJax / Typst style) have no `<text>`
        // elements: use explicit `data-font-size` / `data-baseline` if given,
        // otherwise keep natural scale (`font_size = 0` sentinel) and 75% baseline.
        return Some(SvgMetrics {
            width,
            height,
            font_size: explicit_font_size.unwrap_or(0.0),
            baseline: explicit_baseline.unwrap_or(height * 0.75),
        });
    }
    let mut font_size = runs[0].0;
    let mut best = 0_usize;
    for (size, _) in &runs {
        let count = runs.iter().filter(|(other, _)| other == size).count();
        if count > best || (count == best && *size > font_size) {
            best = count;
            font_size = *size;
        }
    }
    let baseline = explicit_baseline.or_else(|| {
        runs.iter()
            .find(|(size, _)| *size == font_size)
            .map(|(_, y)| *y)
    });
    Some(SvgMetrics {
        width,
        height,
        font_size: explicit_font_size.unwrap_or(font_size),
        baseline: baseline.unwrap_or(height * 0.75),
    })
}

/// Scale the plugin's SVG so its glyphs are `target_font` logical pixels tall
/// and it fits the column. Returns the SVG and the scaled baseline offset.
pub fn fit_svg(
    svg: &str,
    target_font: f32,
    max_width: f32,
    max_height: Option<f32>,
) -> (String, f32) {
    let Some(metrics) = svg_metrics(svg) else {
        return (svg.to_owned(), 0.0);
    };
    let mut scale = if metrics.font_size > 0.0 {
        (target_font / metrics.font_size).clamp(0.15, 4.0)
    } else {
        1.0
    };
    if metrics.width * scale > max_width {
        scale = max_width / metrics.width;
    }
    if let Some(max_height) = max_height {
        if metrics.height * scale > max_height {
            scale = max_height / metrics.height;
        }
    }
    let baseline = metrics.baseline * scale;
    if (scale - 1.0).abs() < 0.005 {
        return (svg.to_owned(), baseline);
    }
    let svg = replace_svg_attr(svg, "width", metrics.width * scale);
    let svg = replace_svg_attr(&svg, "height", metrics.height * scale);
    (svg, baseline)
}

fn strip_math(source: &str) -> String {
    let source = source.trim();
    let inner = source
        .strip_prefix("$$")
        .and_then(|value| value.strip_suffix("$$"))
        .or_else(|| {
            source
                .strip_prefix('$')
                .and_then(|value| value.strip_suffix('$'))
        })
        .unwrap_or(source);
    inner.trim().to_owned()
}

#[derive(Clone)]
struct WasmDisplayParagraphPlugin {
    math: WasmMathPlugin,
}

impl MarkdownPlugin for WasmDisplayParagraphPlugin {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "wasm-math-display"
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let markdown_ast::Node::Paragraph(paragraph) = node else {
            return None;
        };
        let mut items = Vec::new();
        for child in &paragraph.children {
            match child {
                markdown_ast::Node::InlineMath(_) => {
                    let source = cx.node_source(child)?;
                    if !source.contains("$$") {
                        return None;
                    }
                    items.push(MathSource {
                        tex: strip_math(source),
                        display: true,
                    });
                }
                markdown_ast::Node::Break(_) => {}
                markdown_ast::Node::Text(text) if text.value.trim().is_empty() => {}
                _ => return None,
            }
        }
        if items.is_empty() {
            return None;
        }
        let source = cx.node_source(node)?.to_owned();
        Some(
            MarkdownNode::new("wasm-math-display", items)
                .text(source.clone())
                .markdown(source),
        )
    }

    fn render(&self, node: &MarkdownNode, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(items) = node.data::<Vec<MathSource>>() else {
            return div().into_any_element();
        };
        let color = theme_foreground(cx);
        let background = theme_background(cx);
        let mut column = div().w_full().flex().flex_col().items_center().gap_2();
        for item in items {
            if let Some((image, _)) = self.math.image(&item.tex, &color, &background, None, cx) {
                column = column.child(
                    img(ImageSource::Image(image))
                        .object_fit(ObjectFit::Contain)
                        .max_w(relative(1.0)),
                );
            } else {
                let mono = theme_mono_font(cx);
                column = column.child(div().font_family(mono).child(item.tex.clone()));
            }
        }
        column.into_any_element()
    }
}

impl MarkdownPlugin for WasmMathPlugin {
    fn is_block(&self) -> bool {
        self.block
    }

    fn name(&self) -> &str {
        if self.block {
            "wasm-math-block"
        } else {
            "wasm-math-inline"
        }
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let matches = if self.block {
            matches!(node, markdown_ast::Node::Math(_))
        } else {
            matches!(node, markdown_ast::Node::InlineMath(_))
        };
        if !matches {
            return None;
        }
        let source = cx.node_source(node)?;
        let display = source.contains("$$");
        let tex = strip_math(source);
        Some(
            MarkdownNode::new(
                self.name(),
                MathSource {
                    tex: tex.clone(),
                    display,
                },
            )
            .text(tex)
            .markdown(source.to_owned()),
        )
    }

    fn render(&self, node: &MarkdownNode, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(math) = node.data::<MathSource>() else {
            return div().into_any_element();
        };
        let color = theme_foreground(cx);
        let background = theme_background(cx);
        // Inline math keeps the body size but may grow a little for
        // fractions; display math is never squeezed by line height.
        let max_height = if self.block || math.display {
            None
        } else {
            Some(self.size * 2.6)
        };
        match self.image(&math.tex, &color, &background, max_height, cx) {
            Some((image, _)) => {
                if self.block || math.display {
                    self.display_element(image)
                } else {
                    img(ImageSource::Image(image))
                        .object_fit(ObjectFit::Contain)
                        .into_any_element()
                }
            }
            None => {
                let mono = theme_mono_font(cx);
                div()
                    .font_family(mono)
                    .child(math.tex.clone())
                    .into_any_element()
            }
        }
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        _context: &InlineRenderContext,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        if self.block {
            return None;
        }
        let math = node.data::<MathSource>()?;
        let color = theme_foreground(cx);
        let background = theme_background(cx);
        let max_height = if math.display {
            None
        } else {
            Some(self.size * 2.6)
        };
        let (image, baseline) = self.image(&math.tex, &color, &background, max_height, cx)?;
        if math.display {
            // Display math must occupy its own line even when the Markdown
            // parser produced an inline node for a single-line `$$...$$`.
            return Some(
                InlineElement::new(self.display_element(image)).with_baseline(px(baseline)),
            );
        }
        Some(
            InlineElement::new(img(ImageSource::Image(image)).object_fit(ObjectFit::Contain))
                .with_baseline(px(baseline)),
        )
    }
}

#[derive(Clone)]
struct CodeBlockSource {
    lang: String,
    code: String,
}

#[derive(Clone)]
struct WasmCodeBlockPlugin {
    host: Arc<GuestHost>,
    langs: Vec<String>,
    size: f32,
    max_width: f32,
    refresh_secs: Option<u64>,
    cache: Arc<Mutex<CodeBlockCache>>,
    revision: Arc<AtomicU64>,
}

impl WasmCodeBlockPlugin {
    fn matches_lang(&self, lang: &str) -> bool {
        let token = lang.split_whitespace().next().unwrap_or("");
        self.langs
            .iter()
            .any(|declared| declared.eq_ignore_ascii_case(token))
    }

    fn rendered(
        &self,
        block: &CodeBlockSource,
        fg: &str,
        bg: &str,
        cx: &mut App,
    ) -> Option<RenderedBlock> {
        let bucket = self
            .refresh_secs
            .filter(|&secs| secs > 0)
            .map(|secs| unix_now_secs() / secs)
            .unwrap_or(0);
        let key = format!(
            "{:016x}|{}|{}|{fg}|{bg}|{:.2}|{}|{bucket}",
            self.host.wasm_hash,
            block.lang,
            block.code,
            self.size,
            (self.max_width / 8.0).round()
        );
        let should_spawn = {
            let Ok(mut cache) = self.cache.lock() else {
                return None;
            };
            if let Some(entry) = cache.get(&key) {
                return Some(entry);
            }
            cache.inflight.insert(key.clone())
        };
        if should_spawn {
            let host = self.host.clone();
            let cache = self.cache.clone();
            let revision = self.revision.clone();
            let lang = block.lang.clone();
            let code = block.code.clone();
            let fg = fg.to_owned();
            let bg = bg.to_owned();
            let size = self.size;
            let max_width = self.max_width;
            cx.spawn(async move |cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let payload = serde_json::json!({
                            "lang": lang,
                            "code": code,
                            "font_size": size,
                            "max_width": max_width,
                            "fg": fg,
                            "bg": bg,
                        })
                        .to_string();
                        let raw = host.with_guest(|guest| {
                            guest.call_string("render_block", "render_block_len", &payload)
                        })?;
                        if raw.trim_start().starts_with("<svg") {
                            let colored = map_svg_colors(&raw, &fg, &bg);
                            let (fitted, _) = fit_svg(&colored, size, max_width, None);
                            let image =
                                Arc::new(Image::from_bytes(ImageFormat::Svg, fitted.into_bytes()));
                            Some(RenderedBlock::Svg(image))
                        } else {
                            parse_widgets(&host, &raw).map(RenderedBlock::Widgets)
                        }
                    })
                    .await;
                if let Ok(mut guard) = cache.lock() {
                    guard.inflight.remove(&key);
                    if let Some(entry) = result {
                        guard.insert(key, entry);
                    }
                }
                revision.fetch_add(1, Ordering::Release);
                cx.update(|cx| cx.refresh_windows());
            })
            .detach();
        }
        None
    }
}

impl MarkdownPlugin for WasmCodeBlockPlugin {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "wasm-code-block"
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let markdown_ast::Node::Code(code) = node else {
            return None;
        };
        let lang = code.lang.as_deref()?;
        if !self.matches_lang(lang) {
            return None;
        }
        let source = cx.node_source(node)?.to_owned();
        Some(
            MarkdownNode::new(
                self.name(),
                CodeBlockSource {
                    lang: lang.to_owned(),
                    code: code.value.clone(),
                },
            )
            .text(code.value.clone())
            .markdown(source),
        )
    }

    fn render(&self, node: &MarkdownNode, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(block) = node.data::<CodeBlockSource>() else {
            return div().into_any_element();
        };
        let theme = Theme::global(cx);
        let colors = theme.colors;
        let fg = hex_color(colors.foreground);
        let bg = hex_color(colors.background);
        let mono = theme.mono_font_family.clone();
        match self.rendered(block, &fg, &bg, cx) {
            Some(RenderedBlock::Svg(image)) => div()
                .w(px(self.max_width))
                .flex()
                .justify_center()
                .child(
                    img(ImageSource::Image(image))
                        .object_fit(ObjectFit::Contain)
                        .max_w(relative(1.0)),
                )
                .into_any_element(),
            Some(RenderedBlock::Widgets(widgets)) => {
                let mut column = div()
                    .w(px(self.max_width))
                    .p(px(10.))
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.background)
                    .flex()
                    .flex_col()
                    .gap_1();
                let mut counter = 0usize;
                for widget in &widgets {
                    if let Some(el) = render_preview_widget(
                        widget,
                        &colors,
                        self.size * 0.9,
                        &mono,
                        self.host.id,
                        &mut counter,
                    ) {
                        column = column.child(el);
                    }
                }
                column.into_any_element()
            }
            None => div()
                .w(px(self.max_width))
                .p(px(10.))
                .border_1()
                .border_color(colors.border)
                .font_family(mono)
                .text_size(px(self.size * 0.9))
                .text_color(colors.muted_foreground)
                .child(block.code.clone())
                .into_any_element(),
        }
    }
}

fn render_preview_widget(
    widget: &Widget,
    colors: &ThemeColor,
    small: f32,
    mono_font: &str,
    module: &str,
    counter: &mut usize,
) -> Option<AnyElement> {
    *counter += 1;
    let id = *counter;
    let el = match widget {
        Widget::Label { text, muted, style } => apply_style(
            div()
                .text_size(px(small))
                .text_color(if *muted {
                    colors.muted_foreground
                } else {
                    colors.foreground
                })
                .child(text.clone()),
            style,
            colors,
        )
        .into_any_element(),
        Widget::Divider { style } => {
            apply_style(div().w(px(1.)).h(px(14.)).bg(colors.border), style, colors)
                .into_any_element()
        }
        Widget::Progress { value, style } => {
            let width = style.as_ref().and_then(|s| s.width).unwrap_or(96.0);
            let height = style.as_ref().and_then(|s| s.height).unwrap_or(5.0);
            let filled = (value.clamp(0.0, 1.0) * width).max(1.0);
            let tint = style
                .as_ref()
                .and_then(|s| s.color.as_ref())
                .map(|color| mdpad_core::theme::color(&Some(color.clone()), colors.primary))
                .unwrap_or(colors.primary);
            apply_style(
                div()
                    .w(px(width))
                    .h(px(height))
                    .bg(colors.border)
                    .child(div().w(px(filled)).h_full().bg(tint)),
                style,
                colors,
            )
            .into_any_element()
        }
        Widget::Chart {
            values,
            height,
            color,
            style,
            ..
        } => {
            let height = height.clamp(8.0, 64.0);
            let max = values.iter().cloned().fold(0.0_f64, f64::max).max(0.001);
            let tint = mdpad_core::theme::color(color, colors.primary);
            let mut chart = div().flex().items_end().gap_1().h(px(height as f32));
            for value in values {
                let bar = (value / max * height).clamp(1.0, height);
                chart = chart.child(div().w(px(4.)).h(px(bar as f32)).bg(tint));
            }
            apply_style(chart, style, colors).into_any_element()
        }
        Widget::Row { items, style } => {
            let gap = style.as_ref().and_then(|s| s.gap).unwrap_or(6.0);
            let mut row = div().flex().items_center().flex_wrap().gap(px(gap));
            for item in items {
                if let Some(child) =
                    render_preview_widget(item, colors, small, mono_font, module, counter)
                {
                    row = row.child(child);
                }
            }
            apply_style(row, style, colors).into_any_element()
        }
        Widget::Button { label, style, .. } => apply_style(
            div()
                .px(px(6.))
                .py(px(2.))
                .border_1()
                .border_color(colors.border)
                .text_size(px(small))
                .child(label.clone()),
            style,
            colors,
        )
        .into_any_element(),
        Widget::Checkbox { label, checked, .. } => {
            let mark = if *checked { "[x]" } else { "[ ]" };
            div()
                .flex()
                .items_center()
                .gap_1()
                .font_family(mono_font.to_owned())
                .text_size(px(small))
                .child(format!("{mark} {label}"))
                .into_any_element()
        }
        Widget::List {
            items, selected, ..
        } => {
            let mut list = div().flex().flex_col().gap_1();
            for (idx, item) in items.iter().enumerate() {
                let prefix = if *selected == Some(idx) { "› " } else { "  " };
                list = list.child(div().text_size(px(small)).child(format!("{prefix}{item}")));
            }
            list.into_any_element()
        }
        Widget::Input {
            value, placeholder, ..
        } => div()
            .px(px(6.))
            .py(px(2.))
            .border_1()
            .border_color(colors.border)
            .text_size(px(small))
            .text_color(if value.is_empty() {
                colors.muted_foreground
            } else {
                colors.foreground
            })
            .child(if value.is_empty() {
                placeholder.clone().unwrap_or_default()
            } else {
                value.clone()
            })
            .into_any_element(),
        Widget::Stepper { value, label, .. } => {
            let text = if label.is_empty() {
                value.to_string()
            } else {
                format!("{label}: {value}")
            };
            div().text_size(px(small)).child(text).into_any_element()
        }
    };
    Some(animate_widget(
        el,
        widget.style(),
        colors,
        &format!("{module}-preview-{id}"),
        0.0,
    ))
}

impl Module for WasmPlugin {
    fn id(&self) -> &'static str {
        self.id
    }

    fn title(&self) -> &'static str {
        self.title
    }

    fn slot(&self) -> Option<Slot> {
        self.slot
    }

    fn markdown_enhancer(&self) -> Option<Arc<dyn MarkdownEnhancer>> {
        let supports_math = self.host.supports_math();
        let supports_blocks = !self.code_blocks.is_empty() && self.host.supports_render_block();
        if !supports_math && !supports_blocks {
            return None;
        }
        Some(Arc::new(WasmMarkdownEnhancer {
            host: self.host.clone(),
            supports_math,
            code_blocks: self.code_blocks.clone(),
            refresh_secs: self.refresh_secs,
            cache: Arc::new(Mutex::new(MathCache::default())),
            block_cache: Arc::new(Mutex::new(CodeBlockCache::default())),
            revision: Arc::new(AtomicU64::new(0)),
        }))
    }

    fn status_items(&self) -> &'static [&'static str] {
        self.status_items
    }

    fn settings(&self) -> Vec<SettingField> {
        self.settings.clone()
    }

    fn diagnostics(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(why) = self.failure() {
            out.push(format!("{}: {why}", self.id));
        }
        if let Some(warning) = self.host.warning() {
            out.push(format!("{}: {warning}", self.id));
        }
        if let Ok(logs) = self.host.logs.lock() {
            for entry in logs.iter() {
                out.push(format!("{}: {entry}", self.id));
            }
        }
        out
    }

    fn render(
        &self,
        slot: Slot,
        width: Option<f32>,
        window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        if self.slot != Some(slot) {
            return None;
        }
        let options = app.module_options_json(self.id);
        let widgets = self.run_channel_async(CHANNEL_SLOT, app.content(), &options, cx)?;
        let colors = Theme::global(cx).colors;
        let small = app.config().ui.small();
        let mono_font = app.config().ui.mono_font_family.clone();
        let transition_ms = app.config().ui.transition_ms;
        let mut counter = 0;
        let mut column = div().h_full();
        column = match width {
            Some(width) => column.w(px(width)).flex_none(),
            None => column.flex_grow(1.0).flex_basis(px(0.0)).min_w(px(0.0)),
        };
        let mut column = column
            .h_full()
            .flex()
            .flex_col()
            .gap_1()
            .p(px(10.))
            .bg(colors.background);
        if slot == Slot::Sidebar {
            column = column.border_r_1().border_color(colors.border);
        }
        let rctx = RenderCtx {
            colors: &colors,
            module: self.id,
            small,
            mono_font: &mono_font,
            transition_ms,
            radius: app.config().ui.radius,
            app,
        };
        for widget in &widgets {
            if let Some(element) = render_widget(widget, &rctx, window, &mut counter, cx) {
                column = column.child(element);
            }
        }
        Some(column.into_any_element())
    }

    fn command_action(&self, action: &str, value: Option<f64>) {
        if self
            .with_guest(|guest| guest.action(action, value.map(serde_json::Value::from)))
            .is_some()
        {
            self.invalidate_cache();
        }
    }

    fn command_text(&self, action: &str, text: &str) {
        if self
            .with_guest(|guest| guest.action(action, Some(serde_json::Value::from(text))))
            .is_some()
        {
            self.invalidate_cache();
        }
    }

    fn status_item(
        &self,
        _id: &str,
        window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let colors = Theme::global(cx).colors;
        let small = app.config().ui.small();
        let mono_font = app.config().ui.mono_font_family.clone();
        let transition_ms = app.config().ui.transition_ms;

        let options = app.module_options_json(self.id);
        let Some(widgets) = self.run_channel_async(CHANNEL_STATUS, app.content(), &options, cx)
        else {
            if let Some(why) = self.failure().or_else(|| self.host.warning()) {
                return Some(
                    div()
                        .text_size(px(small))
                        .text_color(colors.muted_foreground)
                        .child(format!("{}: {why}", self.label))
                        .into_any_element(),
                );
            }
            return None;
        };

        let mut counter = 0;
        let rctx = RenderCtx {
            colors: &colors,
            module: self.id,
            small,
            mono_font: &mono_font,
            transition_ms,
            radius: app.config().ui.radius,
            app,
        };
        if widgets.len() == 1 {
            render_widget(&widgets[0], &rctx, window, &mut counter, cx)
        } else {
            let mut row = div().flex().items_center().gap_1();
            for widget in &widgets {
                if let Some(element) = render_widget(widget, &rctx, window, &mut counter, cx) {
                    row = row.child(element);
                }
            }
            Some(row.into_any_element())
        }
    }
}

/// A plugin the host refused before instantiating it.
///
/// It stays in the registry so the refusal is visible: [`Module::diagnostics`]
/// feeds the settings window, and the status bar shows the same reason where
/// the plugin's item would have been. Dropping it silently would instead make
/// an enabled plugin read as `модуль не найден`, which hides the real cause.
struct RejectedPlugin {
    id: &'static str,
    label: &'static str,
    status_items: &'static [&'static str],
    reason: String,
}

impl RejectedPlugin {
    fn new(id: &'static str, stem: &str, reason: String) -> Self {
        Self {
            id,
            label: intern(stem),
            status_items: intern_items(&[id.to_owned()]),
            reason,
        }
    }
}

impl Module for RejectedPlugin {
    fn id(&self) -> &'static str {
        self.id
    }

    fn title(&self) -> &'static str {
        self.label
    }

    fn status_items(&self) -> &'static [&'static str] {
        self.status_items
    }

    fn diagnostics(&self) -> Vec<String> {
        vec![format!("{}: {}", self.id, self.reason)]
    }

    fn status_item(
        &self,
        _id: &str,
        _window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let colors = Theme::global(cx).colors;
        let small = app.config().ui.small();
        Some(
            div()
                .text_size(px(small))
                .text_color(colors.muted_foreground)
                .child(format!("{}: {}", self.label, self.reason))
                .into_any_element(),
        )
    }
}

/// Load every enabled plugin from `dir`.
///
/// Plugins are enabled by putting `wasm.<file stem>` into
/// `config.modules.enabled`.
pub fn load_plugins(dir: &Path, enabled: &[String], registry: &mut Vec<Arc<dyn Module>>) {
    // Input state is bound to the plugin instances being replaced.
    INPUTS.with(|inputs| inputs.borrow_mut().clear());
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                || matches!(
                    path.extension().and_then(|ext| ext.to_str()),
                    Some("wasm") | Some("wat")
                )
        })
        .collect();
    paths.sort();

    let mut seen = HashSet::new();
    for path in paths {
        let stem = if path.is_dir() {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        } else {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        };
        let Some(stem) = stem else {
            continue;
        };
        if !seen.insert(stem.clone()) {
            continue;
        }
        let id_owned = format!("wasm.{stem}");
        if !enabled.iter().any(|value| value == &id_owned) {
            continue;
        }
        let id: &'static str = intern(&id_owned);
        let (entry, manifest) = if path.is_dir() {
            let manifest = match plugin_manifest::read_checked(&path) {
                Ok(manifest) => manifest,
                Err(reason) => {
                    eprintln!("mdpad: {id} не загружен: {reason}");
                    registry.push(Arc::new(RejectedPlugin::new(id, &stem, reason)));
                    continue;
                }
            };
            // ABI gate: a plugin built for another host ABI is never instantiated.
            // The check is on the manifest, so it runs before the wasm bytes are
            // even parsed; a legacy manifest without `abi` stays ABI 1.
            if let Some(reason) = manifest.as_ref().and_then(plugin_manifest::abi_problem) {
                eprintln!("mdpad: {id} не загружен: {reason}");
                registry.push(Arc::new(RejectedPlugin::new(id, &stem, reason)));
                continue;
            }
            let Some(entry) = plugin_manifest::main_file(&path, manifest.as_ref()) else {
                let reason = match manifest.as_ref().and_then(|m| m.main.as_deref()) {
                    Some(main) => format!("не найден файл входа {main}"),
                    None => "не найден файл плагина (.wasm/.wat)".to_owned(),
                };
                eprintln!("mdpad: {id} не загружен: {reason}");
                registry.push(Arc::new(RejectedPlugin::new(id, &stem, reason)));
                continue;
            };
            (entry, manifest)
        } else {
            (path.clone(), None)
        };
        match WasmPlugin::load_checked(&entry, id, &stem, manifest.clone()) {
            Ok(mut plugin) => {
                if let Some(slot) = manifest
                    .as_ref()
                    .and_then(|manifest| manifest.slot.as_deref())
                    .and_then(Slot::from_key)
                {
                    plugin.slot = Some(slot);
                }
                if let Some(name) = manifest
                    .as_ref()
                    .and_then(|manifest| manifest.name.clone())
                    .filter(|name| !name.trim().is_empty())
                {
                    plugin.title = intern(&name);
                }
                // Owned by the registry: rebuilding drops plugins it no longer uses.
                registry.push(Arc::new(plugin));
            }
            Err(reason) => {
                eprintln!("mdpad: {id} не загружен: {reason}");
                registry.push(Arc::new(RejectedPlugin::new(id, &stem, reason)));
            }
        }
    }
}

/// Default plugin directory: `$XDG_CONFIG_HOME/mdpad/plugins`.
pub fn plugins_dir() -> PathBuf {
    mdpad_core::config::config_dir().join("plugins")
}

/// Host sandbox probe used by `tests/host.rs`.
///
/// Loads `wat` as a plugin, renders each of `texts` in order and reports the
/// widget labels returned per call plus the failure message, if the guest was
/// stopped.
#[doc(hidden)]
pub fn host_probe(wat: &str, texts: &[&str]) -> (Vec<Vec<String>>, Option<String>) {
    let plugin = match probe_plugin(wat) {
        Ok(plugin) => plugin,
        Err(error) => return (Vec::new(), Some(error)),
    };
    let calls = texts
        .iter()
        .map(|text| probe_labels(&plugin, text))
        .collect();
    (calls, plugin.failure())
}

/// Interactive probe: renders each text, then dispatches `action` to the guest.
///
/// Without cache invalidation the second render of the same text would return
/// the first widget tree, so the caller sees the guest's new state only when
/// the host really clears its cache after an action.
#[doc(hidden)]
pub fn host_probe_actions(
    wat: &str,
    texts: &[&str],
    action: &str,
) -> (Vec<Vec<String>>, Option<String>) {
    let plugin = match probe_plugin(wat) {
        Ok(plugin) => plugin,
        Err(error) => return (Vec::new(), Some(error)),
    };
    let mut calls = Vec::new();
    for text in texts {
        calls.push(probe_labels(&plugin, text));
        plugin.command_action(action, None);
    }
    (calls, plugin.failure())
}

/// Load a `.wat` guest from a scratch directory.
fn probe_plugin(wat: &str) -> Result<WasmPlugin, String> {
    use std::time::{SystemTime, UNIX_EPOCH};

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("mdpad-probe-{stamp}"));
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let path = dir.join("main.wat");
    if let Err(error) = std::fs::write(&path, wat) {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(error.to_string());
    }
    let plugin = WasmPlugin::load_checked(&path, intern("wasm.probe"), "probe", None);
    let _ = std::fs::remove_dir_all(&dir);
    plugin
}

fn probe_labels(plugin: &WasmPlugin, text: &str) -> Vec<String> {
    plugin
        .widgets(text, "{}")
        .unwrap_or_default()
        .iter()
        .filter_map(|widget| match widget {
            Widget::Label { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}
