//! Example mdpad runtime plugin: counts words in the current note.
//!
//! Guest ABI: `alloc`, `render`, `result_len`. Built for wasm32.

static mut IN_BUF: Vec<u8> = Vec::new();
static mut OUT_BUF: Vec<u8> = Vec::new();

#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    unsafe {
        let buf = &mut *std::ptr::addr_of_mut!(IN_BUF);
        buf.clear();
        buf.resize(len, 0);
        buf.as_mut_ptr()
    }
}

/// # Safety
/// The host must pass a valid pointer and byte length previously allocated via `alloc`.
#[no_mangle]
pub unsafe extern "C" fn render(pointer: *const u8, len: usize) -> *mut u8 {
    let bytes = unsafe { std::slice::from_raw_parts(pointer, len) };
    let text = String::from_utf8_lossy(bytes);
    let words = text.split_whitespace().count();
    unsafe {
        let out = &mut *std::ptr::addr_of_mut!(OUT_BUF);
        *out = format!("{words} слов · wasm").into_bytes();
        out.as_mut_ptr()
    }
}

#[no_mangle]
pub extern "C" fn result_len() -> usize {
    unsafe { (*std::ptr::addr_of!(OUT_BUF)).len() }
}
