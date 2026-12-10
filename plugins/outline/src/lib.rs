//! Sidebar plugin: a live outline of the current document.

use serde::Deserialize;

static mut IN_BUF: Vec<u8> = Vec::new();
static mut OUT_BUF: Vec<u8> = Vec::new();
static mut MAX_LEVEL: u32 = 6;
static mut NUMBERED: bool = false;
static mut FILTER: String = String::new();
static mut SELECTED: usize = 0;

#[derive(Deserialize)]
struct Options {
    #[serde(default)]
    max_level: u32,
    #[serde(default)]
    numbered: bool,
}

fn publish(text: String) -> *mut u8 {
    unsafe {
        let out = &mut *std::ptr::addr_of_mut!(OUT_BUF);
        *out = text.into_bytes();
        out.as_mut_ptr()
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', " ")
        .replace('\r', "")
}

#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    unsafe {
        let buf = &mut *std::ptr::addr_of_mut!(IN_BUF);
        buf.clear();
        buf.resize(len, 0);
        buf.as_mut_ptr()
    }
}

#[no_mangle]
pub extern "C" fn manifest(_pointer: *const u8, _len: usize) -> *mut u8 {
    publish(
        "{\"title\":\"Структура\",\"slot\":\"sidebar\",\"status_items\":[],\"settings\":[\
         {\"key\":\"max_level\",\"label\":\"Максимальный уровень\",\"type\":\"number\",\"default\":6,\"min\":1,\"max\":6,\"step\":1},\
         {\"key\":\"numbered\",\"label\":\"Нумеровать\",\"type\":\"toggle\",\"default\":false}]}"
            .to_owned(),
    )
}

#[no_mangle]
pub extern "C" fn manifest_len() -> usize {
    unsafe { (*std::ptr::addr_of!(OUT_BUF)).len() }
}

/// # Safety
/// The host must pass a valid pointer and byte length previously allocated via `alloc`.
#[no_mangle]
pub unsafe extern "C" fn set_options(pointer: *const u8, len: usize) {
    let bytes = unsafe { std::slice::from_raw_parts(pointer, len) };
    if let Ok(options) = serde_json::from_slice::<Options>(bytes) {
        unsafe {
            MAX_LEVEL = if options.max_level == 0 {
                6
            } else {
                options.max_level.min(6)
            };
            NUMBERED = options.numbered;
        }
    }
}

/// # Safety
/// The host must pass a valid pointer and byte length previously allocated via `alloc`.
#[no_mangle]
pub unsafe extern "C" fn panel(pointer: *const u8, len: usize) -> *mut u8 {
    let bytes = unsafe { std::slice::from_raw_parts(pointer, len) };
    let text = String::from_utf8_lossy(bytes);
    let max_level = unsafe { MAX_LEVEL };
    let numbered = unsafe { NUMBERED };

    let mut titles: Vec<String> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        let hashes = trimmed.chars().take_while(|c| *c == '#').count() as u32;
        if hashes == 0 || hashes > max_level || hashes > 6 {
            continue;
        }
        let title = trimmed[hashes as usize..].trim();
        if title.is_empty() {
            continue;
        }
        let entry = if numbered {
            format!("{}. {}", titles.len() + 1, title)
        } else {
            title.to_owned()
        };
        titles.push(entry);
        if titles.len() >= 60 {
            break;
        }
    }

    // `FILTER.clone()` would borrow the mutable static directly (static_mut_refs);
    // going through a raw pointer keeps the single-threaded guest semantics.
    let filter = unsafe { (*std::ptr::addr_of!(FILTER)).clone() }.to_lowercase();
    let mut list_items: Vec<String> = Vec::new();
    for title in titles {
        if !filter.is_empty() && !title.to_lowercase().contains(&filter) {
            continue;
        }
        list_items.push(format!("\"{}\"", escape(&title)));
    }
    let matched = list_items.len();
    if list_items.is_empty() {
        list_items.push("\"Нет заголовков\"".to_owned());
    }
    let selected = unsafe { SELECTED };
    let panel = format!(
        "[{{\"type\":\"input\",\"placeholder\":\"Фильтр…\",\"action\":\"filter\",\"width\":158.0,\"style\":{{\"radius\":4.0,\"padding\":4.0,\"font_size\":12.0}}}},{{\"type\":\"list\",\"items\":[{}],\"selected\":{},\"action\":\"jump\",\"height\":220.0,\"style\":{{\"radius\":4.0,\"padding\":4.0,\"gap\":2.0,\"font_size\":12.0}}}},{{\"type\":\"label\",\"text\":\"{} заголовков\",\"muted\":true,\"style\":{{\"font_size\":10.0}}}},{{\"type\":\"row\",\"items\":[{{\"type\":\"chart\",\"kind\":\"ring\",\"values\":[3,2,1,1,1],\"height\":52.0,\"thickness\":6.0,\"style\":{{\"animate\":\"spin\",\"animate_speed\":5.0}}}},{{\"type\":\"chart\",\"kind\":\"area\",\"values\":[2,5,3,7,4,8,6,9],\"height\":52.0,\"style\":{{\"width\":180.0}}}}]}}]",
        list_items.join(","),
        selected,
        matched
    );
    publish(panel)
}

/// # Safety
/// The host must pass a valid pointer and byte length previously allocated via `alloc`.
#[no_mangle]
pub unsafe extern "C" fn action(pointer: *const u8, len: usize) {
    let bytes = unsafe { std::slice::from_raw_parts(pointer, len) };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return;
    };
    match value.get("action").and_then(|action| action.as_str()) {
        Some("filter") => {
            if let Some(text) = value.get("value").and_then(|value| value.as_str()) {
                unsafe {
                    FILTER = text.to_owned();
                    SELECTED = 0;
                }
            }
        }
        Some("jump") => {
            if let Some(index) = value.get("value").and_then(|value| value.as_u64()) {
                unsafe { SELECTED = index as usize };
            }
        }
        _ => {}
    }
}

#[no_mangle]
pub extern "C" fn panel_len() -> usize {
    unsafe { (*std::ptr::addr_of!(OUT_BUF)).len() }
}
