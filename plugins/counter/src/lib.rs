//! Example declarative plugin: counter, progress and checkbox.

static mut COUNTER: u64 = 0;
static mut CHECKED: bool = false;
static mut STEP: u64 = 1;
static mut IN_BUF: Vec<u8> = Vec::new();
static mut OUT_BUF: Vec<u8> = Vec::new();

fn publish(text: String) -> *mut u8 {
    unsafe {
        let out = &mut *std::ptr::addr_of_mut!(OUT_BUF);
        *out = text.into_bytes();
        out.as_mut_ptr()
    }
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
pub extern "C" fn ui(_pointer: *const u8, _len: usize) -> *mut u8 {
    let count = unsafe { COUNTER };
    let checked = unsafe { CHECKED };
    let progress = (count.min(10) as f32) / 10.0;
    let step = unsafe { STEP };
    publish(format!(
        "{{\"type\":\"row\",\"items\":[{{\"type\":\"label\",\"text\":\"Счёт: {count}\"}},{{\"type\":\"progress\",\"value\":{progress:.1}}},{{\"type\":\"checkbox\",\"label\":\"Вкл\",\"checked\":{checked},\"action\":\"toggle\"}},{{\"type\":\"chart\",\"values\":[2,4,3,6,4,7],\"height\":16}},{{\"type\":\"stepper\",\"label\":\"Шаг\",\"value\":{step},\"min\":1,\"max\":5,\"step\":1,\"action\":\"step\"}},{{\"type\":\"button\",\"label\":\"+\",\"action\":\"inc\"}}]}}"
    ))
}

#[no_mangle]
pub extern "C" fn ui_len() -> usize {
    unsafe { (*std::ptr::addr_of!(OUT_BUF)).len() }
}

/// # Safety
/// The host must pass a valid pointer and byte length previously allocated via `alloc`.
#[no_mangle]
pub unsafe extern "C" fn action(pointer: *const u8, len: usize) {
    let bytes = unsafe { std::slice::from_raw_parts(pointer, len) };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return;
    };
    match value["action"].as_str() {
        Some("inc") => unsafe { COUNTER += STEP },
        Some("toggle") => unsafe { CHECKED = !CHECKED },
        Some("step") => {
            if let Some(step) = value["value"].as_f64() {
                unsafe { STEP = (step as u64).clamp(1, 5) };
            }
        }
        _ => {}
    }
}
