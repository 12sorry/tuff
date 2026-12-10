//! Example ABI v2 plugin: live weather in the status bar and ```weather blocks.

#[link(wasm_import_module = "mdpad")]
extern "C" {
    fn now_ms() -> i64;
    fn log(ptr: *const u8, len: usize);
    fn kv_get(k_ptr: *const u8, k_len: usize, out_ptr: *mut u8, out_cap: usize) -> i32;
    fn kv_set(k_ptr: *const u8, k_len: usize, v_ptr: *const u8, v_len: usize) -> i32;
    fn http_get(url_ptr: *const u8, url_len: usize, out_ptr: *mut u8, out_cap: usize) -> i32;
}

static mut CITY: String = String::new();
static mut IN_BUF: Vec<u8> = Vec::new();
static mut OUT_BUF: Vec<u8> = Vec::new();

const CACHE_TTL_MS: i64 = 15 * 60 * 1000;

fn publish(text: String) -> *mut u8 {
    unsafe {
        let out = &mut *std::ptr::addr_of_mut!(OUT_BUF);
        *out = text.into_bytes();
        out.as_mut_ptr()
    }
}

fn host_log(msg: &str) {
    unsafe { log(msg.as_ptr(), msg.len()) };
}

fn kv_read(key: &str) -> Option<String> {
    let mut buf = vec![0u8; 64 * 1024];
    let n = unsafe { kv_get(key.as_ptr(), key.len(), buf.as_mut_ptr(), buf.len()) };
    if n <= 0 {
        return None;
    }
    buf.truncate(n as usize);
    String::from_utf8(buf).ok()
}

fn kv_write(key: &str, value: &str) {
    unsafe {
        let _ = kv_set(key.as_ptr(), key.len(), value.as_ptr(), value.len());
    }
}

fn fetch(url: &str) -> Option<serde_json::Value> {
    let mut buf = vec![0u8; 128 * 1024];
    let n = unsafe { http_get(url.as_ptr(), url.len(), buf.as_mut_ptr(), buf.len()) };
    if n <= 0 {
        return None;
    }
    buf.truncate(n as usize);
    serde_json::from_slice(&buf).ok()
}

fn encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(*byte as char),
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn weather_desc(code: i64) -> &'static str {
    match code {
        0 => "ясно",
        1..=3 => "облачно",
        45 | 48 => "туман",
        51..=57 => "морось",
        61..=67 | 80..=82 => "дождь",
        71..=77 | 85..=86 => "снег",
        95..=99 => "гроза",
        _ => "переменно",
    }
}

struct WeatherData {
    city: String,
    temp_c: f64,
    wind_kmh: f64,
    code: i64,
    hourly: Vec<f64>,
}

fn load_weather(city_input: &str) -> Option<WeatherData> {
    let city = if city_input.trim().is_empty() {
        "Moscow"
    } else {
        city_input.trim()
    };
    let now = unsafe { now_ms() };
    let cache_key = format!("weather:{city}");
    if let Some(cached) = kv_read(&cache_key) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&cached) {
            let ts = val["ts"].as_i64().unwrap_or(0);
            if now.saturating_sub(ts) < CACHE_TTL_MS {
                let hourly = val["hourly"]
                    .as_array()
                    .map(|arr| arr.iter().filter_map(|v| v.as_f64()).collect())
                    .unwrap_or_default();
                return Some(WeatherData {
                    city: val["city"].as_str().unwrap_or(city).to_owned(),
                    temp_c: val["temp_c"].as_f64().unwrap_or(0.0),
                    wind_kmh: val["wind_kmh"].as_f64().unwrap_or(0.0),
                    code: val["code"].as_i64().unwrap_or(0),
                    hourly,
                });
            }
        }
    }

    let geo_url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&language=ru&format=json",
        encode_query(city)
    );
    let geo = fetch(&geo_url)?;
    let first = geo["results"].as_array()?.first()?;
    let lat = first["latitude"].as_f64()?;
    let lon = first["longitude"].as_f64()?;
    let resolved_name = first["name"].as_str().unwrap_or(city).to_owned();

    let forecast_url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,weather_code,wind_speed_10m&hourly=temperature_2m&forecast_days=1"
    );
    let forecast = fetch(&forecast_url)?;
    let temp_c = forecast["current"]["temperature_2m"].as_f64()?;
    let wind_kmh = forecast["current"]["wind_speed_10m"]
        .as_f64()
        .unwrap_or(0.0);
    let code = forecast["current"]["weather_code"].as_i64().unwrap_or(0);
    let hourly: Vec<f64> = forecast["hourly"]["temperature_2m"]
        .as_array()
        .map(|arr| arr.iter().step_by(2).filter_map(|v| v.as_f64()).collect())
        .unwrap_or_default();

    let stored = serde_json::json!({
        "ts": now,
        "city": resolved_name,
        "temp_c": temp_c,
        "wind_kmh": wind_kmh,
        "code": code,
        "hourly": hourly,
    });
    kv_write(&cache_key, &stored.to_string());
    host_log(&format!("обновлена погода для {resolved_name}"));

    Some(WeatherData {
        city: resolved_name,
        temp_c,
        wind_kmh,
        code,
        hourly,
    })
}

fn current_city() -> String {
    let city = unsafe { &*std::ptr::addr_of!(CITY) };
    if city.trim().is_empty() {
        "Moscow".to_owned()
    } else {
        city.trim().to_owned()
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
pub extern "C" fn manifest(_ptr: *const u8, _len: usize) -> *mut u8 {
    publish(
        serde_json::json!({
            "title": "Погода",
            "status_items": ["wasm.weather"],
            "settings": [
                {
                    "key": "city",
                    "label": "Город",
                    "type": "text",
                    "default": "Moscow"
                }
            ]
        })
        .to_string(),
    )
}

#[no_mangle]
pub extern "C" fn manifest_len() -> usize {
    unsafe { (*std::ptr::addr_of!(OUT_BUF)).len() }
}

/// # Safety
/// The host must pass a valid pointer and byte length previously allocated via `alloc`.
#[no_mangle]
pub unsafe extern "C" fn set_options(ptr: *const u8, len: usize) {
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return;
    };
    if let Some(city) = val["city"].as_str() {
        unsafe {
            *std::ptr::addr_of_mut!(CITY) = city.to_owned();
        }
    }
}

#[no_mangle]
pub extern "C" fn ui(_ptr: *const u8, _len: usize) -> *mut u8 {
    let city = current_city();
    let json = match load_weather(&city) {
        Some(w) => serde_json::json!({
            "type": "label",
            "text": format!("{}: {:+.0}°C, {}", w.city, w.temp_c, weather_desc(w.code))
        }),
        None => serde_json::json!({
            "type": "label",
            "text": format!("{city}: нет данных"),
            "muted": true
        }),
    };
    publish(json.to_string())
}

#[no_mangle]
pub extern "C" fn ui_len() -> usize {
    unsafe { (*std::ptr::addr_of!(OUT_BUF)).len() }
}

/// # Safety
/// The host must pass a valid pointer and byte length previously allocated via `alloc`.
#[no_mangle]
pub unsafe extern "C" fn render_block(ptr: *const u8, len: usize) -> *mut u8 {
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    let Ok(req) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return publish("[]".to_owned());
    };
    let block_city = req["code"].as_str().unwrap_or("").trim();
    let city = if block_city.is_empty() {
        current_city()
    } else {
        block_city.to_owned()
    };
    let json = match load_weather(&city) {
        Some(w) => {
            let min_t = w.hourly.iter().cloned().fold(f64::INFINITY, f64::min);
            let shifted: Vec<f64> = w
                .hourly
                .iter()
                .map(|t| (t - min_t + 1.0).max(0.5))
                .collect();
            serde_json::json!([
                {
                    "type": "row",
                    "items": [
                        {"type": "label", "text": format!("{} · {:+.1}°C", w.city, w.temp_c)},
                        {"type": "divider"},
                        {"type": "label", "text": format!("{}, ветер {:.0} км/ч", weather_desc(w.code), w.wind_kmh), "muted": true}
                    ]
                },
                {
                    "type": "chart",
                    "values": shifted,
                    "height": 28
                }
            ])
        }
        None => serde_json::json!([
            {"type": "label", "text": format!("Не удалось загрузить погоду для {city}"), "muted": true}
        ]),
    };
    publish(json.to_string())
}

#[no_mangle]
pub extern "C" fn render_block_len() -> usize {
    unsafe { (*std::ptr::addr_of!(OUT_BUF)).len() }
}
