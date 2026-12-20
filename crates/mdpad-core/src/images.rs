//! Image sources for Markdown: local paths, data URLs and saved assets.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::{Image, ImageFormat, ImageSource, Resource};
use serde::{Deserialize, Serialize};

/// Decode `%XX` sequences in a URL-encoded path.
fn percent_decode(input: &str) -> String {
    let mut out = Vec::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_digit(bytes[i + 1]), hex_digit(bytes[i + 2])) {
                out.push(hi << 4 | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// How local image paths are resolved.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ImagesConfig {
    /// `note` (next to the open note), `vault` (vault root) or `custom`.
    pub base: String,
    /// Base directory for `base = "custom"`. Relative paths join the vault root.
    pub custom_base: String,
    /// Subdirectory used for pasted and dropped images.
    pub assets_dir: String,
}

impl Default for ImagesConfig {
    fn default() -> Self {
        Self {
            base: "note".to_owned(),
            custom_base: String::new(),
            assets_dir: "assets".to_owned(),
        }
    }
}

/// A file written into the vault's assets directory.
pub struct SavedAsset {
    pub path: PathBuf,
    /// Path to put into `![](...)`, relative to the configured base.
    pub link: String,
}

/// Directory used to resolve relative image paths.
pub fn resolve_base(
    config: &ImagesConfig,
    note: Option<&Path>,
    vault: Option<&Path>,
) -> Option<PathBuf> {
    let note_dir = note.and_then(Path::parent).map(Path::to_path_buf);
    match config.base.as_str() {
        "vault" => vault.map(Path::to_path_buf).or(note_dir),
        "custom" => {
            let raw = config.custom_base.trim();
            if raw.is_empty() {
                return note_dir.or_else(|| vault.map(Path::to_path_buf));
            }
            let path = PathBuf::from(raw);
            Some(if path.is_absolute() {
                path
            } else {
                vault
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join(path)
            })
        }
        _ => note_dir.or_else(|| vault.map(Path::to_path_buf)),
    }
}

/// Absolute filesystem path for a local Markdown image source.
pub fn local_image_path(src: &str, base: &Path) -> Option<PathBuf> {
    let src = src.trim();
    if src.is_empty() {
        return None;
    }
    let lower = src.to_ascii_lowercase();
    if lower.starts_with("data:") || lower.starts_with("http://") || lower.starts_with("https://") {
        return None;
    }
    let raw = src.strip_prefix("file://").unwrap_or(src);
    // Decode %XX sequences for local file paths.
    let decoded = percent_decode(raw);
    let path = PathBuf::from(&decoded);
    Some(if path.is_absolute() {
        path
    } else {
        base.join(path)
    })
}

/// Resolve a Markdown image URL for `TextView::image_source`.
///
/// Every source that cannot actually be decoded is turned into a *visible*
/// local placeholder instead of a `Resource::Uri`: GPUI's default
/// `NullHttpClient` refuses every request, so a URI would only ever paint a
/// blank box. Local files that exist go to the asset loader (which reads and
/// caches them); valid `data:` URLs are decoded here. See README, "Картинки",
/// for the honest `https://` policy.
pub fn image_source(src: &str, base: Option<&Path>) -> ImageSource {
    image_source_in_vault(src, base, None)
}

/// Like [`image_source`], but when a relative path is not found next to `base`
/// it falls back to `vault` root and a TTL-cached lookup across vault folders
/// (matching Obsidian's `![[attachment.png]]` in `99_Attachments/`).
pub fn image_source_in_vault(src: &str, base: Option<&Path>, vault: Option<&Path>) -> ImageSource {
    let lower = src.to_ascii_lowercase();
    if lower.starts_with("data:") {
        if let Some(image) = data_url_image(src) {
            return ImageSource::Image(image);
        }
        // A malformed or unsupported data URL can never be loaded; show it.
        return broken_image_source(src);
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        // No http client is installed, so a remote URI would paint nothing.
        // Be honest: keep the reference visible instead of a blank box.
        return broken_image_source(src);
    }
    if let Some(path) = base.and_then(|base| local_image_path(src, base)) {
        if cached_is_file(&path) {
            return ImageSource::Resource(Resource::Path(path.into()));
        }
    }
    if let Some(root) = vault {
        if let Some(path) = local_image_path(src, root) {
            if cached_is_file(&path) {
                return ImageSource::Resource(Resource::Path(path.into()));
            }
        }
        let raw = src.trim().strip_prefix("file://").unwrap_or(src.trim());
        let decoded = percent_decode(raw);
        if let Some(found) = find_in_vault_cached(root, &decoded) {
            return ImageSource::Resource(Resource::Path(found.into()));
        }
    }
    // A missing/unreadable file fails in the asset loader and paints nothing;
    // degrade to a visible placeholder before it gets there.
    broken_image_source(src)
}

fn find_in_vault_cached(root: &Path, target: &str) -> Option<PathBuf> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    const TTL: Duration = Duration::from_secs(5);
    const MAX_DEPTH: usize = 12;
    const MAX_FILES: usize = 8192;

    struct VaultImageIndex {
        root: PathBuf,
        built_at: Instant,
        by_name: HashMap<String, PathBuf>,
    }

    static INDEX: OnceLock<Mutex<Option<VaultImageIndex>>> = OnceLock::new();
    let cache = INDEX.get_or_init(|| Mutex::new(None));
    let now = Instant::now();
    let file_name = Path::new(target)
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())?;

    if let Ok(guard) = cache.lock() {
        if let Some(index) = guard.as_ref() {
            if index.root == root && now.duration_since(index.built_at) < TTL {
                return index.by_name.get(&file_name).cloned();
            }
        }
    }

    let mut by_name = HashMap::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_DEPTH || by_name.len() >= MAX_FILES {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                stack.push((path, depth + 1));
            } else if path.is_file() {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_ascii_lowercase);
                if matches!(
                    ext.as_deref(),
                    Some(
                        "png"
                            | "jpg"
                            | "jpeg"
                            | "webp"
                            | "gif"
                            | "svg"
                            | "bmp"
                            | "tif"
                            | "tiff"
                            | "ico"
                    )
                ) {
                    by_name.entry(name.to_ascii_lowercase()).or_insert(path);
                }
            }
        }
    }

    let found = by_name.get(&file_name).cloned();
    if let Ok(mut guard) = cache.lock() {
        *guard = Some(VaultImageIndex {
            root: root.to_path_buf(),
            built_at: now,
            by_name,
        });
    }
    found
}

fn cached_is_file(path: &Path) -> bool {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    const TTL: Duration = Duration::from_secs(2);
    const MAX_ENTRIES: usize = 512;
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (bool, Instant)>>> = OnceLock::new();

    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    if let Ok(guard) = cache.lock() {
        if let Some((exists, at)) = guard.get(path) {
            if now.duration_since(*at) < TTL {
                return *exists;
            }
        }
    }
    let exists = path.is_file();
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= MAX_ENTRIES {
            guard.retain(|_, (_, at)| now.duration_since(*at) < TTL);
            if guard.len() >= MAX_ENTRIES {
                guard.clear();
            }
        }
        guard.insert(path.to_path_buf(), (exists, now));
    }
    exists
}

/// Escape the characters that are special inside an SVG `<text>` node.
fn svg_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// A small, locally-rendered SVG that shows the source it stands in for.
///
/// It is an `ImageSource::Image`, so the markdown view gives it a real
/// intrinsic size and gpui-base's `object_fit(Contain)` + `max_w(100%)` keep it
/// inside the column, exactly like a loaded image. No network and no http
/// client are involved.
fn broken_image_source(src: &str) -> ImageSource {
    const LIMIT: usize = 44;
    let mut shown: String = src.chars().take(LIMIT).collect();
    if src.chars().count() > LIMIT {
        shown.push('…');
    }
    let escaped = svg_escape(&shown);
    // Measure the text width roughly: 6 px per character at font-size 10.
    let text_width = (escaped.chars().count() as f32 * 6.0 + 14.0).max(60.0);
    let box_width = text_width.ceil() as u32;
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{box_width}\" height=\"28\" viewBox=\"0 0 {box_width} 28\">\
<rect x=\"0.5\" y=\"0.5\" width=\"{}\" height=\"27\" rx=\"3\" fill=\"none\" stroke=\"#888888\" stroke-dasharray=\"3 2\"/>\
<text x=\"7\" y=\"18\" font-family=\"monospace\" font-size=\"10\" fill=\"#888888\">! {escaped}</text>\
</svg>",
        box_width - 1
    );
    ImageSource::Image(Arc::new(Image::from_bytes(
        ImageFormat::Svg,
        svg.into_bytes(),
    )))
}

fn data_url_image(src: &str) -> Option<Arc<Image>> {
    use std::collections::VecDeque;
    use std::sync::{Mutex, OnceLock};

    const CACHE_LIMIT: usize = 32;
    static CACHE: OnceLock<Mutex<VecDeque<(String, Arc<Image>)>>> = OnceLock::new();

    let cache = CACHE.get_or_init(|| Mutex::new(VecDeque::new()));
    if let Ok(mut guard) = cache.lock() {
        if let Some(pos) = guard.iter().position(|(k, _)| k == src) {
            if let Some(entry) = guard.remove(pos) {
                let image = entry.1.clone();
                guard.push_front(entry);
                return Some(image);
            }
        }
    }

    let url = data_url::DataUrl::process(src).ok()?;
    let mime = url.mime_type();
    let format = ImageFormat::from_mime_type(&format!("{}/{}", mime.type_, mime.subtype))?;
    let (bytes, _) = url.decode_to_vec().ok()?;
    let image = Arc::new(Image::from_bytes(format, bytes));
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= CACHE_LIMIT {
            guard.pop_back();
        }
        guard.push_front((src.to_owned(), image.clone()));
    }
    Some(image)
}

/// Where pasted and dropped images are written.
pub fn asset_dir(
    config: &ImagesConfig,
    note: Option<&Path>,
    vault: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(vault) = vault {
        return Some(vault.join(config.assets_dir.trim()));
    }
    note.and_then(Path::parent)
        .map(|dir| dir.join(config.assets_dir.trim()))
}

/// Write bytes into the assets directory and return the file plus its
/// Markdown link relative to the configured base.
pub fn save_asset(
    config: &ImagesConfig,
    note: Option<&Path>,
    vault: Option<&Path>,
    bytes: &[u8],
    format: ImageFormat,
    name_hint: Option<&str>,
) -> io::Result<SavedAsset> {
    let dir = asset_dir(config, note, vault).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "сохраните заметку или выберите хранилище",
        )
    })?;
    fs::create_dir_all(&dir)?;
    let extension = format_extension(format);
    let stem = name_hint
        .map(sanitize_stem)
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| format!("image-{}", timestamp()));
    let mut path = dir.join(format!("{stem}.{extension}"));
    let mut suffix = 1u32;
    while path.exists() {
        path = dir.join(format!("{stem}-{suffix}.{extension}"));
        suffix += 1;
    }
    crate::fsx::write_atomic(&path, bytes)?;
    let base = resolve_base(config, note, vault).unwrap_or_else(|| dir.clone());
    let link = relative_link(&base, &path);
    Ok(SavedAsset { path, link })
}

/// Copy an existing image file into the assets directory.
pub fn import_asset(
    config: &ImagesConfig,
    note: Option<&Path>,
    vault: Option<&Path>,
    source: &Path,
) -> io::Result<SavedAsset> {
    let format = format_from_path(source).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "неизвестный формат картинки")
    })?;
    let bytes = fs::read(source)?;
    let hint = source
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned());
    save_asset(config, note, vault, &bytes, format, hint.as_deref())
}

/// Image format from a file extension, if it is one we can render.
pub fn format_from_path(path: &Path) -> Option<ImageFormat> {
    let extension = path.extension()?.to_string_lossy().to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "webp" => ImageFormat::Webp,
        "gif" => ImageFormat::Gif,
        "svg" => ImageFormat::Svg,
        "bmp" => ImageFormat::Bmp,
        "tif" | "tiff" => ImageFormat::Tiff,
        "ico" => ImageFormat::Ico,
        "pnm" | "pbm" | "pgm" | "ppm" => ImageFormat::Pnm,
        _ => return None,
    })
}

pub fn is_image_path(path: &Path) -> bool {
    format_from_path(path).is_some()
}

fn format_extension(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Webp => "webp",
        ImageFormat::Gif => "gif",
        ImageFormat::Svg => "svg",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Tiff => "tiff",
        ImageFormat::Ico => "ico",
        ImageFormat::Pnm => "pnm",
    }
}

fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn sanitize_stem(stem: &str) -> String {
    let mut out = String::with_capacity(stem.len());
    for ch in stem.chars() {
        if ch.is_alphanumeric() || matches!(ch, '-' | '_') {
            out.push(ch.to_ascii_lowercase());
        } else if ch.is_whitespace() {
            out.push('-');
        }
    }
    out.trim_matches('-').to_owned()
}

/// Path from `from` to `target`, with `/` separators.
fn relative_link(from: &Path, to: &Path) -> String {
    let from = normalize(from);
    let to = normalize(to);
    if from.is_absolute() != to.is_absolute() {
        return to.to_string_lossy().into_owned();
    }
    let mut from_components = from.components().peekable();
    let mut to_components = to.components().peekable();
    while matches!(
        (from_components.peek(), to_components.peek()),
        (Some(a), Some(b)) if a == b
    ) {
        from_components.next();
        to_components.next();
    }
    let mut parts: Vec<String> = Vec::new();
    for _ in from_components {
        parts.push("..".to_owned());
    }
    for component in to_components {
        parts.push(component.as_os_str().to_string_lossy().into_owned());
    }
    if parts.is_empty() {
        to.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        parts.join("/")
    }
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Read `(width, height)` in pixels from a local image file header (cached).
///
/// Supports PNG, GIF, BMP, WebP (VP8/VP8L/VP8X), and JPEG (SOF0/SOF1/SOF2) in
/// pure safe Rust without decoding the full bitmap.
pub fn local_image_dimensions(
    src: &str,
    base: Option<&Path>,
    vault: Option<&Path>,
) -> Option<(u32, u32)> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    let lower = src.to_ascii_lowercase();
    if lower.starts_with("data:") || lower.starts_with("http://") || lower.starts_with("https://") {
        return None;
    }
    let resolved = base
        .and_then(|b| local_image_path(src, b))
        .filter(|p| cached_is_file(p))
        .or_else(|| {
            let root = vault?;
            local_image_path(src, root)
                .filter(|p| cached_is_file(p))
                .or_else(|| {
                    let raw = src.trim().strip_prefix("file://").unwrap_or(src.trim());
                    let decoded = percent_decode(raw);
                    find_in_vault_cached(root, &decoded)
                })
        })?;

    static DIM_CACHE: OnceLock<Mutex<HashMap<PathBuf, Option<(u32, u32)>>>> = OnceLock::new();
    let cache = DIM_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(hit) = guard.get(&resolved) {
            return *hit;
        }
    }
    let dims = read_image_header_dimensions(&resolved);
    if let Ok(mut guard) = cache.lock() {
        if guard.len() > 1024 {
            guard.clear();
        }
        guard.insert(resolved, dims);
    }
    dims
}

fn read_image_header_dimensions(path: &Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut file = fs::File::open(path).ok()?;
    let mut buf = [0u8; 64 * 1024];
    let n = file.read(&mut buf).ok()?;
    parse_image_dimensions(&buf[..n])
}

fn parse_image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    // PNG: 8-byte signature + IHDR chunk (width u32 BE at 16, height u32 BE at 20).
    if bytes.len() >= 24 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" && &bytes[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return (w > 0 && h > 0).then_some((w, h));
    }
    // GIF: GIF87a / GIF89a (width u16 LE at 6, height u16 LE at 8).
    if bytes.len() >= 10 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        let w = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
        let h = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
        return (w > 0 && h > 0).then_some((w, h));
    }
    // BMP: BM + DIB header (width i32 LE at 18, height i32 LE at 22).
    if bytes.len() >= 26 && &bytes[..2] == b"BM" {
        let w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]).unsigned_abs();
        let h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs();
        return (w > 0 && h > 0).then_some((w, h));
    }
    // WebP: RIFF....WEBP
    if bytes.len() >= 30 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        match &bytes[12..16] {
            b"VP8X" => {
                let w = 1 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]);
                let h = 1 + u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]);
                return (w > 0 && h > 0).then_some((w, h));
            }
            b"VP8 " if bytes[23..26] == [0x9d, 0x01, 0x2a] => {
                let w = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3fff) as u32;
                let h = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3fff) as u32;
                return (w > 0 && h > 0).then_some((w, h));
            }
            b"VP8L" if bytes[20] == 0x2f => {
                let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
                let w = (bits & 0x3fff) + 1;
                let h = ((bits >> 14) & 0x3fff) + 1;
                return (w > 0 && h > 0).then_some((w, h));
            }
            _ => {}
        }
    }
    // JPEG: scan segments for SOF0 / SOF1 / SOF2.
    if bytes.len() >= 4 && bytes[0] == 0xff && bytes[1] == 0xd8 {
        let mut i = 2usize;
        while i + 9 < bytes.len() {
            if bytes[i] != 0xff {
                i += 1;
                continue;
            }
            let marker = bytes[i + 1];
            i += 2;
            if marker == 0xff {
                i -= 1;
                continue;
            }
            if matches!(marker, 0xd8 | 0xd9 | 0x01 | 0xd0..=0xd7) {
                continue;
            }
            if i + 2 > bytes.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
            if seg_len < 2 || i + seg_len > bytes.len() {
                break;
            }
            if matches!(marker, 0xc0..=0xc2) && seg_len >= 7 {
                let h = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
                let w = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
                return (w > 0 && h > 0).then_some((w, h));
            }
            i += seg_len;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_paths_use_the_configured_base() {
        let base = Path::new("/vault/notes");
        assert_eq!(
            local_image_path("img/a.png", base),
            Some(PathBuf::from("/vault/notes/img/a.png"))
        );
        assert_eq!(
            local_image_path("/tmp/a.png", base),
            Some(PathBuf::from("/tmp/a.png"))
        );
        assert_eq!(local_image_path("https://x/a.png", base), None);
        assert_eq!(local_image_path("data:image/png;base64,AA==", base), None);
    }

    #[test]
    fn base_modes() {
        let note = Path::new("/vault/notes/a.md");
        let vault = Path::new("/vault");
        let mut config = ImagesConfig::default();
        assert_eq!(
            resolve_base(&config, Some(note), Some(vault)),
            Some(PathBuf::from("/vault/notes"))
        );
        config.base = "vault".to_owned();
        assert_eq!(
            resolve_base(&config, Some(note), Some(vault)),
            Some(PathBuf::from("/vault"))
        );
        config.base = "custom".to_owned();
        config.custom_base = "pics".to_owned();
        assert_eq!(
            resolve_base(&config, Some(note), Some(vault)),
            Some(PathBuf::from("/vault/pics"))
        );
    }

    #[test]
    fn relative_links_go_up_and_down() {
        assert_eq!(
            relative_link(Path::new("/vault/notes"), Path::new("/vault/assets/a.png")),
            "../assets/a.png"
        );
        assert_eq!(
            relative_link(Path::new("/vault"), Path::new("/vault/assets/a.png")),
            "assets/a.png"
        );
    }

    #[test]
    fn save_asset_avoids_collisions_and_links_relative_to_base() {
        let root = std::env::temp_dir().join(format!("mdpad-images-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let note = vault.join("notes/a.md");
        fs::create_dir_all(note.parent().unwrap()).unwrap();
        fs::write(&note, "").unwrap();
        let config = ImagesConfig::default();
        let first = save_asset(
            &config,
            Some(&note),
            Some(&vault),
            b"a",
            ImageFormat::Png,
            Some("shot"),
        )
        .unwrap();
        let second = save_asset(
            &config,
            Some(&note),
            Some(&vault),
            b"b",
            ImageFormat::Png,
            Some("shot"),
        )
        .unwrap();
        assert_eq!(first.link, "../assets/shot.png");
        assert_eq!(second.link, "../assets/shot-1.png");
        assert!(first.path.exists());
        assert!(second.path.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn image_source_reads_local_files_and_urls() {
        // A relative path that exists joins the base, so the asset loader reads
        // the file instead of trying an HTTP request for every render.
        let dir = std::env::temp_dir().join(format!("mdpad-img-source-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let file = dir.join("a.png");
        fs::write(&file, b"not-really-a-png").unwrap();
        match image_source("a.png", Some(&dir)) {
            ImageSource::Resource(Resource::Path(path)) => {
                assert_eq!(&*path, file.as_path());
            }
            _ => panic!("an existing relative path should resolve against the base"),
        }
        // Remote images are not fetched: no http client is installed, so the
        // resolver must not hand a dead URI to the loader (blank box).
        let bytes = placeholder_bytes("https://example.com/a.png", Some(&dir));
        let needle = b"https://example.com/a.png";
        assert!(bytes.windows(needle.len()).any(|w| w == needle));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_local_file_shows_a_visible_placeholder() {
        let dir = std::env::temp_dir().join(format!("mdpad-img-missing-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let bytes = placeholder_bytes("gone/absent.png", Some(&dir));
        let needle = b"gone/absent.png";
        assert!(bytes.windows(needle.len()).any(|w| w == needle));
        assert!(bytes.starts_with(b"<svg") && bytes.ends_with(b"</svg>"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversized_data_url_is_decoded_locally() {
        // An SVG with a huge intrinsic size: fitting is applied by gpui-base's
        // markdown image element (object_fit Contain + max_w 100%), so all we
        // must guarantee here is that the source is decoded locally, not left
        // as an unfetchable URI. The layout bound itself is tested in
        // `tests/images_layout.rs`.
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4000\" height=\"2000\"></svg>";
        let encoded = base64_encode(svg.as_bytes());
        let src = format!("data:image/svg+xml;base64,{encoded}");
        match image_source(&src, None) {
            ImageSource::Image(image) => {
                assert_eq!(image.format, ImageFormat::Svg);
                assert!(image.bytes.windows(4).any(|w| w == b"4000"));
            }
            _ => panic!("an oversized data URL should be decoded locally"),
        }
    }

    /// Extract the SVG bytes of a placeholder, failing with a clear message.
    fn placeholder_bytes(src: &str, base: Option<&Path>) -> Vec<u8> {
        match image_source(src, base) {
            ImageSource::Image(image) => {
                assert_eq!(image.format, ImageFormat::Svg);
                image.bytes.clone()
            }
            _ => panic!("{src} should degrade to a visible placeholder image"),
        }
    }

    fn base64_encode(bytes: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            out.push(TABLE[(b[0] >> 2) as usize] as char);
            out.push(TABLE[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
            out.push(if chunk.len() > 1 {
                TABLE[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                TABLE[(b[2] & 63) as usize] as char
            } else {
                '='
            });
        }
        out
    }

    #[test]
    fn data_urls_decode_once_and_are_cached() {
        // A 1x1 PNG; the bytes are handed to GPUI undecoded, so the cache test
        // only needs a valid data URL.
        let src = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFAAH/q842iQAAAABJRU5ErkJggg==";
        let first = match image_source(src, Some(Path::new("/vault"))) {
            ImageSource::Image(image) => image,
            _ => panic!("a data URL should decode to an image"),
        };
        assert_eq!(first.format, ImageFormat::Png);
        assert!(!first.bytes.is_empty());

        // Second call hits the cache: same allocation, not a re-decode.
        let second = match image_source(src, None) {
            ImageSource::Image(image) => image,
            _ => panic!("cached data URL should still be an image"),
        };
        assert!(Arc::ptr_eq(&first, &second));
    }

    #[test]
    fn broken_data_urls_show_a_visible_placeholder() {
        for src in [
            // invalid base64 payload
            "data:image/png;base64,not-base64!!",
            // not a data URL at all
            "data:",
            // a valid data URL we cannot render
            "data:text/plain;base64,aGVsbG8=",
        ] {
            let bytes = placeholder_bytes(src, Some(Path::new("/vault")));
            assert!(bytes.starts_with(b"<svg"));
            assert!(
                bytes
                    .windows(src.len().min(bytes.len()))
                    .any(|w| w == src.as_bytes()),
                "the placeholder should show the failing source: {src}"
            );
        }
    }

    #[test]
    fn stems_are_filesystem_safe() {
        assert_eq!(sanitize_stem("My Photo (1)"), "my-photo-1");
        assert_eq!(sanitize_stem("снимок экрана"), "снимок-экрана");
    }

    #[test]
    fn image_source_in_vault_finds_attachments_in_subfolders() {
        let root = std::env::temp_dir().join(format!(
            "mdpad-vault-img-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let note_dir = root.join("90_Archive");
        let attach_dir = root.join("99_Attachments");
        fs::create_dir_all(&note_dir).unwrap();
        fs::create_dir_all(&attach_dir).unwrap();
        let img = attach_dir.join("globe.png");
        fs::write(&img, b"png").unwrap();

        match image_source_in_vault("globe.png", Some(&note_dir), Some(&root)) {
            ImageSource::Resource(Resource::Path(found)) => assert_eq!(found.as_ref(), img),
            _ => panic!("expected vault attachment lookup to find globe.png"),
        }
        let _ = fs::remove_dir_all(&root);
    }
}
