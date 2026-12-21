//! BetterDiscord / Vencord `.theme.css`, Online Theme Links, QuickCSS, Theme Store,
//! custom fonts (`@font-face` / Google Fonts), and wallpaper/gradient backdrop runtime.
//!
//! When no local theme, online theme URL, or QuickCSS is active, `color_override()` short-circuits
//! on a single relaxed `AtomicBool` load (zero per-frame overhead, zero extra RAM).

use dc_themes::{
    FontFaceSpec, GradientSpec, ResolvedTheme, ThemeBackground, ThemeDiagnostics, ThemeLayout,
    ThemeMeta, compile_stylesheets, extract_imports, parse_meta,
};
use dc_tokens::Theme;
use gpui::{RenderImage, Rgba, rgba};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::UNIX_EPOCH;

const STORAGE_KEY: &str = "custom_themes";
const MAX_IMPORT_DEPTH: usize = 4;
const MAX_IMPORTS_TOTAL: usize = 32;
const MAX_CSS_BYTES: usize = 2 * 1024 * 1024;
const MAX_FONT_BYTES: usize = 8 * 1024 * 1024;
const MAX_BG_BYTES: usize = 12 * 1024 * 1024;

pub const BETTERDISCORD_STORE_URL: &str = "https://api.betterdiscord.app/v2/store/themes";

static ACTIVE: AtomicBool = AtomicBool::new(false);
static HAS_BACKDROP: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemesConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub enabled_files: Vec<String>,
    #[serde(default)]
    pub online_urls: Vec<String>,
    #[serde(default)]
    pub quick_css_enabled: bool,
    #[serde(default)]
    pub quick_css: String,
}

fn default_true() -> bool {
    true
}

impl ThemesConfig {
    pub fn has_any_active(&self) -> bool {
        self.enabled
            && (!self.enabled_files.is_empty()
                || !self.online_urls.is_empty()
                || (self.quick_css_enabled && !self.quick_css.trim().is_empty()))
    }
}

/// One `.theme.css` or `.css` file discovered inside `%LOCALAPPDATA%\love\themes`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalTheme {
    pub filename: String,
    pub path: PathBuf,
    pub meta: ThemeMeta,
    pub enabled: bool,
    pub mtime_secs: u64,
}

/// Kind of external resource the UI should fetch asynchronously via `Request::PluginFetchBytes`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FetchKind {
    Css,
    Font,
    Background,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PendingFetch {
    pub kind: FetchKind,
    pub url: String,
}

impl PendingFetch {
    pub fn request_key(&self) -> String {
        let prefix = match self.kind {
            FetchKind::Css => "theme:css:",
            FetchKind::Font => "theme:font:",
            FetchKind::Background => "theme:bg:",
        };
        format!("{prefix}{}", self.url)
    }
}

/// One installable theme in Settings -> Themes -> Store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreEntry {
    pub id: String,
    pub name: String,
    pub author: String,
    pub version: String,
    pub description: String,
    pub download_url: String,
    pub tags: Vec<String>,
    pub curated: bool,
    pub downloads: u64,
}

struct CompiledCache {
    generation: u64,
    base_theme: Theme,
    resolved: Arc<ResolvedTheme>,
    pending_fetches: Vec<PendingFetch>,
}

struct BackdropCache {
    key: String,
    image: Arc<RenderImage>,
}

struct ThemeRuntime {
    config: ThemesConfig,
    loaded_from_storage: bool,
    local_themes: Vec<LocalTheme>,
    local_fingerprint: u64,
    compiled: Option<CompiledCache>,
    in_flight: HashSet<String>,
    failed_urls: HashMap<String, String>,
    registered_font_paths: HashSet<PathBuf>,
    backdrop_cache: Option<BackdropCache>,
    store_remote: Vec<StoreEntry>,
    store_loading: bool,
    store_error: Option<String>,
}

impl Default for ThemeRuntime {
    fn default() -> Self {
        Self {
            config: ThemesConfig {
                enabled: true,
                ..Default::default()
            },
            loaded_from_storage: false,
            local_themes: Vec::new(),
            local_fingerprint: 0,
            compiled: None,
            in_flight: HashSet::new(),
            failed_urls: HashMap::new(),
            registered_font_paths: HashSet::new(),
            backdrop_cache: None,
            store_remote: Vec::new(),
            store_loading: false,
            store_error: None,
        }
    }
}

fn runtime() -> &'static Mutex<ThemeRuntime> {
    static RT: OnceLock<Mutex<ThemeRuntime>> = OnceLock::new();
    RT.get_or_init(|| Mutex::new(ThemeRuntime::default()))
}

fn lock_rt() -> std::sync::MutexGuard<'static, ThemeRuntime> {
    runtime()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Directory storing user `.theme.css` files: `%LOCALAPPDATA%\love\themes`.
pub fn themes_dir() -> Option<PathBuf> {
    let dir = crate::storage::data_dir()?.join("themes");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir)
}

fn cache_subdir(sub: &str) -> Option<PathBuf> {
    let dir = themes_dir()?.join(".cache").join(sub);
    let _ = std::fs::create_dir_all(&dir);
    Some(dir)
}

fn url_hash(url: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(url.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(32);
    for b in &digest[..16] {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

fn cached_css_path(url: &str) -> Option<PathBuf> {
    Some(cache_subdir("css")?.join(format!("{}.css", url_hash(url))))
}

fn cached_font_path(url: &str) -> Option<PathBuf> {
    Some(cache_subdir("fonts")?.join(format!("{}.ttf", url_hash(url))))
}

fn cached_bg_path(url: &str) -> Option<PathBuf> {
    Some(cache_subdir("bg")?.join(format!("{}.img", url_hash(url))))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, bytes)?;
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

/// Ensures persisted config + local themes directory are loaded once at startup.
pub fn init() {
    let mut rt = lock_rt();
    ensure_loaded_locked(&mut rt);
}

fn ensure_loaded_locked(rt: &mut ThemeRuntime) {
    if rt.loaded_from_storage {
        return;
    }
    rt.loaded_from_storage = true;
    if let Some(val) = crate::storage::get(STORAGE_KEY)
        && let Ok(cfg) = serde_json::from_value::<ThemesConfig>(val)
    {
        rt.config = cfg;
    }
    rescan_local_locked(rt);
    sync_flags_locked(rt);
}

fn persist_locked(rt: &ThemeRuntime) {
    if let Ok(val) = serde_json::to_value(&rt.config) {
        crate::storage::set(STORAGE_KEY, val);
    }
}

fn bump_generation_locked(rt: &mut ThemeRuntime) {
    rt.compiled = None;
    rt.backdrop_cache = None;
    GENERATION.fetch_add(1, Ordering::Relaxed);
    sync_flags_locked(rt);
}

fn sync_flags_locked(rt: &ThemeRuntime) {
    let active = rt.config.has_any_active();
    ACTIVE.store(active, Ordering::Relaxed);
    if !active {
        HAS_BACKDROP.store(false, Ordering::Relaxed);
    }
}

pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

pub fn is_active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

pub fn has_backdrop() -> bool {
    ACTIVE.load(Ordering::Relaxed) && HAS_BACKDROP.load(Ordering::Relaxed)
}

pub fn config_snapshot() -> ThemesConfig {
    let mut rt = lock_rt();
    ensure_loaded_locked(&mut rt);
    rt.config.clone()
}

pub fn local_themes_snapshot() -> Vec<LocalTheme> {
    let mut rt = lock_rt();
    ensure_loaded_locked(&mut rt);
    rt.local_themes.clone()
}

pub fn set_master_enabled(enabled: bool) {
    let mut rt = lock_rt();
    ensure_loaded_locked(&mut rt);
    if rt.config.enabled != enabled {
        rt.config.enabled = enabled;
        persist_locked(&rt);
        bump_generation_locked(&mut rt);
    }
}

pub fn toggle_local_theme(filename: &str, enable: bool) {
    let mut rt = lock_rt();
    ensure_loaded_locked(&mut rt);
    if enable {
        if !rt.config.enabled_files.iter().any(|f| f == filename) {
            rt.config.enabled_files.push(filename.to_owned());
        }
        rt.config.enabled = true;
    } else {
        rt.config.enabled_files.retain(|f| f != filename);
    }
    {
        let ThemeRuntime {
            config,
            local_themes,
            ..
        } = &mut *rt;
        for item in local_themes.iter_mut() {
            item.enabled = config.enabled_files.iter().any(|f| f == &item.filename);
        }
    }
    persist_locked(&rt);
    bump_generation_locked(&mut rt);
}

pub fn set_online_urls_text(raw: &str) {
    let urls: Vec<String> = raw
        .lines()
        .map(str::trim)
        .filter(|line| is_safe_https_url(line))
        .map(str::to_owned)
        .collect();
    let mut rt = lock_rt();
    ensure_loaded_locked(&mut rt);
    if rt.config.online_urls != urls {
        rt.config.online_urls = urls;
        if !rt.config.online_urls.is_empty() {
            rt.config.enabled = true;
        }
        rt.failed_urls.clear();
        persist_locked(&rt);
        bump_generation_locked(&mut rt);
    }
}

pub fn set_quick_css_enabled(enabled: bool) {
    let mut rt = lock_rt();
    ensure_loaded_locked(&mut rt);
    if rt.config.quick_css_enabled != enabled {
        rt.config.quick_css_enabled = enabled;
        if enabled {
            rt.config.enabled = true;
        }
        persist_locked(&rt);
        bump_generation_locked(&mut rt);
    }
}

pub fn set_quick_css(css: String) {
    let mut rt = lock_rt();
    ensure_loaded_locked(&mut rt);
    if rt.config.quick_css != css {
        rt.config.quick_css = css;
        persist_locked(&rt);
        bump_generation_locked(&mut rt);
    }
}

/// Clears cached remote stylesheets & triggers fresh re-downloads on the next tick.
pub fn refresh_remote_cache() {
    let mut rt = lock_rt();
    ensure_loaded_locked(&mut rt);
    if let Some(dir) = cache_subdir("css")
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        for entry in entries.flatten() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    rt.failed_urls.clear();
    rt.in_flight.clear();
    bump_generation_locked(&mut rt);
}

/// Installs CSS text as `<slug>.theme.css` into the local themes folder and enables it.
pub fn install_local_theme(slug: &str, css: &str) -> anyhow::Result<String> {
    let dir = themes_dir().ok_or_else(|| anyhow::anyhow!("LOCALAPPDATA is not set"))?;
    std::fs::create_dir_all(&dir)?;
    let css = css.trim_start_matches('\u{feff}');
    let clean: String = slug
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let stem = clean.trim_matches('-');
    let stem = if stem.is_empty() { "theme" } else { stem };
    let filename = format!("{stem}.theme.css");
    let path = dir.join(&filename);
    write_atomic(&path, css.as_bytes())?;

    let mut rt = lock_rt();
    ensure_loaded_locked(&mut rt);
    if !rt.config.enabled_files.iter().any(|f| f == &filename) {
        rt.config.enabled_files.push(filename.clone());
    }
    rt.config.enabled = true;
    rescan_local_locked(&mut rt);
    persist_locked(&rt);
    bump_generation_locked(&mut rt);
    Ok(filename)
}

pub fn delete_local_theme(filename: &str) -> anyhow::Result<()> {
    let dir = themes_dir().ok_or_else(|| anyhow::anyhow!("LOCALAPPDATA is not set"))?;
    let safe_name = Path::new(filename)
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| anyhow::anyhow!("invalid theme filename"))?;
    let path = dir.join(safe_name);
    if path.is_file() {
        std::fs::remove_file(&path)?;
    }
    let mut rt = lock_rt();
    ensure_loaded_locked(&mut rt);
    rt.config.enabled_files.retain(|f| f != safe_name);
    rescan_local_locked(&mut rt);
    persist_locked(&rt);
    bump_generation_locked(&mut rt);
    Ok(())
}

/// Scans `themes/` for `.theme.css` / `.css` files. Returns `true` if any file was added, removed, or modified.
pub fn check_hot_reload() -> bool {
    let mut rt = lock_rt();
    ensure_loaded_locked(&mut rt);
    let prev = rt.local_fingerprint;
    rescan_local_locked(&mut rt);
    if rt.local_fingerprint != prev {
        bump_generation_locked(&mut rt);
        true
    } else {
        false
    }
}

fn rescan_local_locked(rt: &mut ThemeRuntime) {
    let Some(dir) = themes_dir() else {
        return;
    };
    let mut list = Vec::new();
    let mut fp: u64 = 0xcbf2_9ce4_8422_2325;
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            if !lower.ends_with(".css") || lower.ends_with(".part") {
                continue;
            }
            let mtime_secs = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            let fallback = name
                .strip_suffix(".theme.css")
                .or_else(|| name.strip_suffix(".css"))
                .unwrap_or(name);
            let meta = std::fs::read_to_string(&path)
                .map(|css| parse_meta(&css, fallback))
                .unwrap_or_else(|_| ThemeMeta {
                    name: fallback.to_owned(),
                    ..Default::default()
                });
            let enabled = rt.config.enabled_files.iter().any(|f| f == name);
            list.push(LocalTheme {
                filename: name.to_owned(),
                path,
                meta,
                enabled,
                mtime_secs,
            });
        }
    }
    list.sort_by_key(|a| a.meta.name.to_lowercase());
    for item in &list {
        for b in item.filename.as_bytes() {
            fp ^= u64::from(*b);
            fp = fp.wrapping_mul(0x0100_0000_01b3);
        }
        fp ^= item.mtime_secs;
        fp = fp.wrapping_mul(0x0100_0000_01b3);
    }
    rt.local_themes = list;
    rt.local_fingerprint = fp;
}

pub fn is_safe_https_url(url: &str) -> bool {
    let trimmed = url.trim();
    trimmed.starts_with("https://") && trimmed.len() <= 2048 && !trimmed.contains(char::is_whitespace)
}

fn resolve_import_url(raw: &str, parent_url: Option<&str>) -> Option<String> {
    let trimmed = raw.trim();
    if is_safe_https_url(trimmed) {
        return Some(trimmed.to_owned());
    }
    if let Some(base) = parent_url
        && let Ok(base_url) = url::Url::parse(base)
        && let Ok(joined) = base_url.join(trimmed)
        && joined.scheme() == "https"
    {
        return Some(joined.into());
    }
    None
}

fn collect_with_imports(
    css: String,
    source_url: Option<&str>,
    depth: usize,
    visited: &mut HashSet<String>,
    out_sources: &mut Vec<String>,
    pending: &mut Vec<PendingFetch>,
    failed: &HashMap<String, String>,
) {
    if depth < MAX_IMPORT_DEPTH && visited.len() < MAX_IMPORTS_TOTAL {
        for raw_imp in extract_imports(&css) {
            if visited.len() >= MAX_IMPORTS_TOTAL {
                break;
            }
            let Some(abs_url) = resolve_import_url(&raw_imp, source_url) else {
                continue;
            };
            if !visited.insert(abs_url.clone()) {
                continue;
            }
            if let Some(path) = cached_css_path(&abs_url)
                && let Ok(imported_css) = std::fs::read_to_string(&path)
            {
                collect_with_imports(
                    imported_css,
                    Some(&abs_url),
                    depth + 1,
                    visited,
                    out_sources,
                    pending,
                    failed,
                );
            } else if !failed.contains_key(&abs_url) {
                pending.push(PendingFetch {
                    kind: FetchKind::Css,
                    url: abs_url,
                });
            }
        }
    }
    out_sources.push(css);
}

fn ensure_compiled_locked(rt: &mut ThemeRuntime, base_theme: Theme) -> Arc<ResolvedTheme> {
    ensure_loaded_locked(rt);
    let current_gen = GENERATION.load(Ordering::Relaxed);
    if let Some(cache) = &rt.compiled
        && cache.generation == current_gen
        && cache.base_theme == base_theme
    {
        return cache.resolved.clone();
    }

    let mut sources: Vec<String> = Vec::new();
    let mut visited: HashSet<String> = HashSet::new();
    let mut pending: Vec<PendingFetch> = Vec::new();

    if rt.config.enabled {
        // 1. Enabled local `.theme.css` files in user order
        if let Some(dir) = themes_dir() {
            for filename in &rt.config.enabled_files {
                let path = dir.join(filename);
                if let Ok(css) = std::fs::read_to_string(&path) {
                    collect_with_imports(
                        css,
                        None,
                        0,
                        &mut visited,
                        &mut sources,
                        &mut pending,
                        &rt.failed_urls,
                    );
                }
            }
        }

        // 2. Online Theme Links (Vencord-style remote URLs)
        for url in &rt.config.online_urls {
            if !is_safe_https_url(url) || !visited.insert(url.clone()) {
                continue;
            }
            if let Some(path) = cached_css_path(url)
                && let Ok(css) = std::fs::read_to_string(&path)
            {
                collect_with_imports(
                    css,
                    Some(url),
                    0,
                    &mut visited,
                    &mut sources,
                    &mut pending,
                    &rt.failed_urls,
                );
            } else if !rt.failed_urls.contains_key(url) {
                pending.push(PendingFetch {
                    kind: FetchKind::Css,
                    url: url.clone(),
                });
            }
        }

        // 3. QuickCSS (always last so it overrides any enabled theme!)
        if rt.config.quick_css_enabled && !rt.config.quick_css.trim().is_empty() {
            collect_with_imports(
                rt.config.quick_css.clone(),
                None,
                0,
                &mut visited,
                &mut sources,
                &mut pending,
                &rt.failed_urls,
            );
        }
    }

    let refs: Vec<&str> = sources.iter().map(String::as_str).collect();
    let resolved = Arc::new(compile_stylesheets(&refs, base_theme));

    // Queue missing `@font-face` files (Phase 4) and wallpaper images (Phase 5)
    for face in &resolved.font_faces {
        if is_safe_https_url(&face.url)
            && !rt.failed_urls.contains_key(&face.url)
            && cached_font_path(&face.url).is_some_and(|p| !p.is_file())
        {
            pending.push(PendingFetch {
                kind: FetchKind::Font,
                url: face.url.clone(),
            });
        }
    }
    if let Some(img_url) = &resolved.background.image_url
        && is_safe_https_url(img_url)
        && !rt.failed_urls.contains_key(img_url)
        && cached_bg_path(img_url).is_some_and(|p| !p.is_file())
    {
        pending.push(PendingFetch {
            kind: FetchKind::Background,
            url: img_url.clone(),
        });
    }

    HAS_BACKDROP.store(resolved.background.is_active(), Ordering::Relaxed);

    rt.compiled = Some(CompiledCache {
        generation: current_gen,
        base_theme,
        resolved: resolved.clone(),
        pending_fetches: pending,
    });
    resolved
}

/// Fast-path color override consulted by `ui::color(name)` on every styled element.
pub fn color_override(name: &str, base_theme: Theme) -> Option<Rgba> {
    if !ACTIVE.load(Ordering::Relaxed) {
        return None;
    }
    let mut rt = lock_rt();
    let resolved = ensure_compiled_locked(&mut rt, base_theme);
    if let Some(&packed) = resolved.tokens.get(name) {
        return Some(rgba(packed));
    }
    // Phase 5: when a theme specifies a wallpaper/gradient backdrop without explicitly making
    // base surfaces translucent, gently open the main window/chat/sidebar surfaces so the wallpaper shows through!
    if resolved.background.is_active() {
        let base_packed = base_theme.get(name)?;
        let alpha_factor = match name {
            "--background-base-lowest" | "--app-frame-background" => Some(0.58_f32),
            "--background-base-lower" | "--channel-background-default" => Some(0.68_f32),
            "--background-base-low" | "--chat-background-default" | "--chat-background" => {
                Some(0.76_f32)
            }
            _ => None,
        }?;
        let mut c = rgba(base_packed);
        c.a = (c.a * alpha_factor).clamp(0.15, 0.92);
        return Some(c);
    }
    None
}

/// Active UI font override from CSS themes (`--font-primary`, `--font`, `body { font-family }`).
pub fn active_ui_font(base_theme: Theme) -> Option<String> {
    if !ACTIVE.load(Ordering::Relaxed) {
        return None;
    }
    let mut rt = lock_rt();
    let resolved = ensure_compiled_locked(&mut rt, base_theme);
    resolved.ui_font.clone()
}

/// Active code/monospace font override from CSS themes (`--font-code`, `--code-font`).
pub fn active_code_font(base_theme: Theme) -> Option<String> {
    if !ACTIVE.load(Ordering::Relaxed) {
        return None;
    }
    let mut rt = lock_rt();
    let resolved = ensure_compiled_locked(&mut rt, base_theme);
    resolved.code_font.clone()
}

/// Active wallpaper/gradient backdrop specification for `theme_backdrop`.
pub fn active_background(base_theme: Theme) -> Option<ThemeBackground> {
    if !ACTIVE.load(Ordering::Relaxed) {
        return None;
    }
    let mut rt = lock_rt();
    let resolved = ensure_compiled_locked(&mut rt, base_theme);
    resolved
        .background
        .is_active()
        .then(|| resolved.background.clone())
}

/// Floating-panel geometry of the active CSS themes (`dc_themes::layout`), when they space the panels apart.
pub fn active_layout(base_theme: Theme) -> Option<ThemeLayout> {
    if !ACTIVE.load(Ordering::Relaxed) {
        return None;
    }
    let mut rt = lock_rt();
    ensure_compiled_locked(&mut rt, base_theme).layout
}

/// Diagnostics for Settings -> Themes.
pub fn diagnostics(base_theme: Theme) -> ThemeDiagnostics {
    let mut rt = lock_rt();
    ensure_loaded_locked(&mut rt);
    if !rt.config.has_any_active() {
        return ThemeDiagnostics::default();
    }
    ensure_compiled_locked(&mut rt, base_theme)
        .diagnostics
        .clone()
}

/// Returns newly-needed remote fetches (deduped against `in_flight`) and marks them in-flight.
pub fn take_pending_fetches(base_theme: Theme) -> Vec<PendingFetch> {
    if !ACTIVE.load(Ordering::Relaxed) {
        return Vec::new();
    }
    let mut rt = lock_rt();
    let _ = ensure_compiled_locked(&mut rt, base_theme);
    let pending = rt
        .compiled
        .as_ref()
        .map(|c| c.pending_fetches.clone())
        .unwrap_or_default();
    let mut to_send = Vec::new();
    for item in pending {
        let key = item.request_key();
        if rt.in_flight.insert(key) {
            to_send.push(item);
        }
    }
    to_send
}

/// Returns any cached `@font-face` files that haven't been registered into GPUI's `text_system` yet.
pub fn take_unregistered_font_bytes(base_theme: Theme) -> Vec<Vec<u8>> {
    if !ACTIVE.load(Ordering::Relaxed) {
        return Vec::new();
    }
    let mut rt = lock_rt();
    let resolved = ensure_compiled_locked(&mut rt, base_theme);
    let faces: Vec<FontFaceSpec> = resolved.font_faces.clone();
    let mut out = Vec::new();
    for face in faces {
        let Some(path) = cached_font_path(&face.url) else {
            continue;
        };
        if !path.is_file() || rt.registered_font_paths.contains(&path) {
            continue;
        }
        if let Ok(bytes) = std::fs::read(&path)
            && !bytes.is_empty()
        {
            rt.registered_font_paths.insert(path);
            out.push(bytes);
        }
    }
    out
}

/// Handles a completed `Request::PluginFetchBytes` response for `theme:css:`, `theme:font:`, or `theme:bg:`.
/// Returns `Ok(true)` if the key belonged to themes and updated state, `Ok(false)` if not a theme key.
pub fn handle_fetched_bytes(key: &str, bytes: Option<&[u8]>, err: Option<&str>) -> bool {
    let (kind, url) = if let Some(u) = key.strip_prefix("theme:css:") {
        (FetchKind::Css, u)
    } else if let Some(u) = key.strip_prefix("theme:font:") {
        (FetchKind::Font, u)
    } else if let Some(u) = key.strip_prefix("theme:bg:") {
        (FetchKind::Background, u)
    } else {
        return false;
    };

    let mut rt = lock_rt();
    rt.in_flight.remove(key);

    let Some(data) = bytes.filter(|b| !b.is_empty()) else {
        rt.failed_urls.insert(
            url.to_owned(),
            err.unwrap_or("Failed to fetch theme asset").to_owned(),
        );
        return true;
    };

    match kind {
        FetchKind::Css => {
            if data.len() <= MAX_CSS_BYTES
                && let Ok(text) = std::str::from_utf8(data)
                && let Some(path) = cached_css_path(url)
                && write_atomic(&path, text.as_bytes()).is_ok()
            {
                rt.failed_urls.remove(url);
                bump_generation_locked(&mut rt);
            } else {
                rt.failed_urls
                    .insert(url.to_owned(), "CSS file invalid or too large".to_owned());
            }
        }
        FetchKind::Font => {
            if data.len() <= MAX_FONT_BYTES
                && let Some(path) = cached_font_path(url)
            {
                // Decompress WOFF2 (`wOF2` magic) to TTF/OTF for DirectWrite / GPUI
                let decoded = if data.starts_with(b"wOF2") {
                    wuff::decompress_woff2(data).ok()
                } else {
                    Some(data.to_vec())
                };
                if let Some(font_bytes) = decoded
                    && !font_bytes.is_empty()
                    && write_atomic(&path, &font_bytes).is_ok()
                {
                    rt.failed_urls.remove(url);
                    bump_generation_locked(&mut rt);
                } else {
                    rt.failed_urls
                        .insert(url.to_owned(), "Font decode failed".to_owned());
                }
            }
        }
        FetchKind::Background => {
            if data.len() <= MAX_BG_BYTES
                && let Some(path) = cached_bg_path(url)
                && write_atomic(&path, data).is_ok()
            {
                rt.failed_urls.remove(url);
                rt.backdrop_cache = None;
                bump_generation_locked(&mut rt);
            } else {
                rt.failed_urls
                    .insert(url.to_owned(), "Background image too large".to_owned());
            }
        }
    }
    true
}

/// Builds or returns the cached `RenderImage` for the active CSS wallpaper or `linear-gradient(...)`.
pub fn backdrop_image(base_theme: Theme) -> Option<(Arc<RenderImage>, ThemeBackground)> {
    if !ACTIVE.load(Ordering::Relaxed) {
        return None;
    }
    let mut rt = lock_rt();
    let resolved = ensure_compiled_locked(&mut rt, base_theme);
    let bg = resolved.background.clone();
    if !bg.is_active() {
        return None;
    }

    let blur_key = (bg.blur_px * 10.0).round() as i32;
    let cache_key = if let Some(ref url) = bg.image_url {
        format!("img:{url}:b{blur_key}")
    } else {
        let grad = bg.gradient.as_ref()?;
        format!("grad:{:.1}:{:?}", grad.angle_deg, grad.stops)
    };

    if let Some(cache) = &rt.backdrop_cache
        && cache.key == cache_key
    {
        return Some((cache.image.clone(), bg));
    }

    let rendered = if let Some(ref url) = bg.image_url {
        let path = cached_bg_path(url)?;
        let bytes = std::fs::read(&path).ok()?;
        build_wallpaper_render_image(&bytes, bg.blur_px)?
    } else {
        let grad = bg.gradient.as_ref()?;
        build_gradient_render_image(grad)?
    };

    rt.backdrop_cache = Some(BackdropCache {
        key: cache_key,
        image: rendered.clone(),
    });
    Some((rendered, bg))
}

fn build_wallpaper_render_image(bytes: &[u8], blur_px: f32) -> Option<Arc<RenderImage>> {
    let img = image::load_from_memory(bytes).ok()?;
    // Keep GPU/RAM footprint lean: cap wallpaper to 1920x1080
    let img = if img.width() > 1920 || img.height() > 1080 {
        img.resize(1920, 1080, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let mut rgba = img.to_rgba8();
    if blur_px > 0.5 {
        // Scale down slightly before Gaussian blur for crisp, instant real-time blur!
        let small_w = (rgba.width() / 2).max(16);
        let small_h = (rgba.height() / 2).max(16);
        let small = image::imageops::resize(
            &rgba,
            small_w,
            small_h,
            image::imageops::FilterType::Triangle,
        );
        rgba = image::imageops::blur(&small, (blur_px * 0.6).clamp(0.5, 20.0));
    }
    // GPUI `RenderImage` expects straight BGRA
    for px in rgba.as_mut().as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])))
}

fn build_gradient_render_image(grad: &GradientSpec) -> Option<Arc<RenderImage>> {
    if grad.stops.len() < 2 {
        return None;
    }
    const W: u32 = 256;
    const H: u32 = 256;
    let rad = (grad.angle_deg - 90.0).to_radians();
    let dx = rad.cos();
    let dy = rad.sin();
    let mut raw = vec![0u8; (W * H * 4) as usize];
    for y in 0..H {
        let ny = y as f32 / (H - 1) as f32 - 0.5;
        for x in 0..W {
            let nx = x as f32 / (W - 1) as f32 - 0.5;
            let t = (nx * dx + ny * dy + 0.5).clamp(0.0, 1.0);
            let [r, g, b, a] = sample_gradient(&grad.stops, t);
            let idx = ((y * W + x) * 4) as usize;
            // BGRA
            raw[idx] = b;
            raw[idx + 1] = g;
            raw[idx + 2] = r;
            raw[idx + 3] = a;
        }
    }
    let buf = image::RgbaImage::from_raw(W, H, raw)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
}

fn sample_gradient(stops: &[(u32, f32)], t: f32) -> [u8; 4] {
    if t <= stops[0].1 {
        return unpack_bytes(stops[0].0);
    }
    for win in stops.windows(2) {
        let (c0, p0) = win[0];
        let (c1, p1) = win[1];
        if t <= p1 {
            let span = (p1 - p0).max(1e-5);
            let f = ((t - p0) / span).clamp(0.0, 1.0);
            let a = unpack_bytes(c0);
            let b = unpack_bytes(c1);
            return [
                lerp_u8(a[0], b[0], f),
                lerp_u8(a[1], b[1], f),
                lerp_u8(a[2], b[2], f),
                lerp_u8(a[3], b[3], f),
            ];
        }
    }
    unpack_bytes(stops[stops.len() - 1].0)
}

fn unpack_bytes(packed: u32) -> [u8; 4] {
    [
        ((packed >> 24) & 0xff) as u8,
        ((packed >> 16) & 0xff) as u8,
        ((packed >> 8) & 0xff) as u8,
        (packed & 0xff) as u8,
    ]
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t).round().clamp(0.0, 255.0) as u8
}

// ---- Theme Store (Curated Vencord/GitHub Catalog + BetterDiscord Store API) ----

pub const ACCENT_PRESETS: &[(&str, u32)] = &[
    ("Розовый", 0xEB4572),
    ("Малиновый", 0xE11D48),
    ("Фиолетовый", 0x9B5DE5),
    ("Индиго", 0x5865F2),
    ("Небесный", 0x38BDF8),
    ("Мятный", 0x2DD4BF),
    ("Изумрудный", 0x22C55E),
    ("Золотой", 0xF59E0B),
    ("Персиковый", 0xFB7185),
    ("Красный", 0xEF4444),
];

/// Generates and activates a cohesive dark theme tinted by a single 24-bit RGB accent color.
pub fn install_accent_theme(label: &str, rgb: u32) -> Result<String, String> {
    let r = ((rgb >> 16) & 0xFF) as f32;
    let g = ((rgb >> 8) & 0xFF) as f32;
    let b = (rgb & 0xFF) as f32;
    let mix = |base: f32, tint: f32, amount: f32| -> u8 {
        (base * (1.0 - amount) + tint * amount).round().clamp(0.0, 255.0) as u8
    };
    let hex = |rr: u8, gg: u8, bb: u8| format!("#{rr:02x}{gg:02x}{bb:02x}");
    let brand = hex(r as u8, g as u8, b as u8);
    let brand_dark = hex(mix(0.0, r, 0.82), mix(0.0, g, 0.82), mix(0.0, b, 0.82));
    let link = hex(mix(255.0, r, 0.72), mix(255.0, g, 0.72), mix(255.0, b, 0.72));
    let bg_lowest = hex(mix(14.0, r, 0.05), mix(14.0, g, 0.05), mix(18.0, b, 0.05));
    let bg_lower = hex(mix(20.0, r, 0.06), mix(20.0, g, 0.06), mix(25.0, b, 0.06));
    let bg_low = hex(mix(26.0, r, 0.07), mix(26.0, g, 0.07), mix(32.0, b, 0.07));
    let surface_high = hex(mix(36.0, r, 0.08), mix(36.0, g, 0.08), mix(44.0, b, 0.08));
    let surface_higher = hex(mix(46.0, r, 0.09), mix(46.0, g, 0.09), mix(56.0, b, 0.09));
    let css = format!(
        "/**\n * @name Акцент: {label}\n * @author Love\n * @version 1.0\n * @description Тема, собранная из одного акцентного цвета ({brand}).\n */\n:root {{\n  --brand-500: {brand};\n  --brand-560: {brand_dark};\n  --background-brand: {brand};\n  --background-base-lowest: {bg_lowest};\n  --background-base-lower: {bg_lower};\n  --background-base-low: {bg_low};\n  --background-surface-high: {surface_high};\n  --background-surface-higher: {surface_higher};\n  --text-link: {link};\n}}\n"
    );
    install_local_theme("love-accent", &css).map_err(|e| e.to_string())
}

pub fn builtin_theme_css(slug: &str) -> Option<&'static str> {
    match slug {
        "discord-2026-ash" => Some(
            "/**\n * @name Discord 2026 — Ash\n * @author Love\n * @version 1.0\n * @description Актуальная тёмная палитра Discord Visual Refresh (Ash) с чистым контрастом.\n */\n:root {\n  --brand-500: #5865f2;\n  --brand-560: #4752c4;\n  --background-base-lowest: #1e1f22;\n  --background-base-lower: #2b2d31;\n  --background-base-low: #313338;\n  --background-surface-high: #383a40;\n  --background-surface-higher: #404249;\n  --background-brand: #5865f2;\n  --text-strong: #f2f3f5;\n  --text-default: #dbdee1;\n  --text-muted: #949ba4;\n  --text-link: #00a8fc;\n}\n",
        ),
        "discord-2026-onyx" => Some(
            "/**\n * @name Discord 2026 — Onyx\n * @author Love\n * @version 1.0\n * @description Глубокая современная палитра Onyx с мягкими контрастными панелями.\n */\n:root {\n  --brand-500: #5865f2;\n  --brand-560: #4752c4;\n  --background-base-lowest: #090a0d;\n  --background-base-lower: #111216;\n  --background-base-low: #16181d;\n  --background-surface-high: #1e2027;\n  --background-surface-higher: #262932;\n  --background-brand: #5865f2;\n  --text-strong: #f3f4f6;\n  --text-default: #d8dce3;\n  --text-muted: #8b929e;\n  --text-link: #58a6ff;\n}\n",
        ),
        "midnight-glass-2026" => Some(
            "/**\n * @name Midnight Glass (2026)\n * @author Love\n * @version 1.0\n * @description Минималистичный тёмный графит с мягким индиго-акцентом и чистыми слоями.\n */\n:root {\n  --brand-500: #7289da;\n  --brand-560: #5b73c7;\n  --background-base-lowest: #0d0f14;\n  --background-base-lower: #12151c;\n  --background-base-low: #171b24;\n  --background-surface-high: #1f2430;\n  --background-surface-higher: #282e3d;\n  --background-brand: #7289da;\n  --text-strong: #eef1f7;\n  --text-default: #cfd6e6;\n  --text-muted: #8791a8;\n  --text-link: #7dc4e4;\n}\n",
        ),
        "sakura-night" => Some(
            "/**\n * @name Sakura Night\n * @author Love\n * @version 1.0\n * @description Нежная ночная палитра с пастельно-розовыми акцентами.\n */\n:root {\n  --brand-500: #f472b6;\n  --brand-560: #ec4899;\n  --background-base-lowest: #120e14;\n  --background-base-lower: #18131b;\n  --background-base-low: #1f1923;\n  --background-surface-high: #29212f;\n  --background-surface-higher: #342a3c;\n  --background-brand: #f472b6;\n  --text-strong: #fce7f3;\n  --text-default: #e9d5e4;\n  --text-muted: #a78fa3;\n  --text-link: #f9a8d4;\n}\n",
        ),
        "love-pink" => Some(
            "/**\n * @name Love Pink\n * @author Love\n * @version 1.0\n * @description Тёмная тема с мягкими розовыми акцентами.\n */\n:root {\n  --brand-500: #eb4572;\n  --brand-560: #d63864;\n  --background-base-lowest: #110d12;\n  --background-base-lower: #171219;\n  --background-base-low: #1d1720;\n  --background-surface-high: #261e2a;\n  --background-surface-higher: #2f2534;\n  --background-brand: #eb4572;\n  --text-link: #ff7aa2;\n}\n",
        ),
        "amoled-black" => Some(
            "/**\n * @name AMOLED Чёрная\n * @author Love\n * @version 1.0\n * @description Чисто чёрный фон для OLED-экранов и максимального контраста.\n */\n:root {\n  --background-base-lowest: #000000;\n  --background-base-lower: #050506;\n  --background-base-low: #0a0a0c;\n  --background-surface-high: #121216;\n  --background-surface-higher: #1a1a20;\n}\n",
        ),
        "catppuccin-mocha-local" => Some(
            "/**\n * @name Catppuccin Mocha\n * @author Catppuccin\n * @version 1.0\n * @description Пастельная тёмная палитра Mocha (встроенная, без интернета).\n */\n:root {\n  --brand-500: #cba6f7;\n  --brand-560: #b4befe;\n  --background-base-lowest: #11111b;\n  --background-base-lower: #181825;\n  --background-base-low: #1e1e2e;\n  --background-surface-high: #262637;\n  --background-surface-higher: #313244;\n  --background-brand: #cba6f7;\n  --text-strong: #cdd6f4;\n  --text-default: #bac2de;\n  --text-muted: #a6adc8;\n  --text-link: #89b4fa;\n}\n",
        ),
        "tokyo-night-local" => Some(
            "/**\n * @name Tokyo Night\n * @author Love\n * @version 1.0\n * @description Глубокие ночные сине-фиолетовые тона.\n */\n:root {\n  --brand-500: #7aa2f7;\n  --brand-560: #5a82d6;\n  --background-base-lowest: #13141c;\n  --background-base-lower: #16161e;\n  --background-base-low: #1a1b26;\n  --background-surface-high: #24283b;\n  --background-surface-higher: #2f3549;\n  --background-brand: #7aa2f7;\n  --text-strong: #c0caf5;\n  --text-link: #7dcfff;\n}\n",
        ),
        "rose-pine-local" => Some(
            "/**\n * @name Rose Pine\n * @author Love\n * @version 1.0\n * @description Уютная тёмно-сливовая тема с нежными розовыми акцентами.\n */\n:root {\n  --brand-500: #ebbcba;\n  --brand-560: #eb6f92;\n  --background-base-lowest: #14121f;\n  --background-base-lower: #191724;\n  --background-base-low: #1f1d2e;\n  --background-surface-high: #26233a;\n  --background-surface-higher: #312e48;\n  --background-brand: #eb6f92;\n  --text-strong: #e0def4;\n  --text-link: #c4a7e7;\n}\n",
        ),
        "nord-local" => Some(
            "/**\n * @name Nord\n * @author Love\n * @version 1.0\n * @description Спокойная арктическая синяя палитра.\n */\n:root {\n  --brand-500: #88c0d0;\n  --brand-560: #81a1c1;\n  --background-base-lowest: #242933;\n  --background-base-lower: #2e3440;\n  --background-base-low: #3b4252;\n  --background-surface-high: #434c5e;\n  --background-surface-higher: #4c566a;\n  --background-brand: #5e81ac;\n  --text-strong: #eceff4;\n  --text-link: #88c0d0;\n}\n",
        ),
        _ => None,
    }
}

pub fn curated_store_entries() -> Vec<StoreEntry> {
    type CuratedRow = (&'static str, &'static str, &'static str, &'static str, &'static str, &'static [&'static str]);
    let entries: &[CuratedRow] = &[
        (
            "discord-2026-ash",
            "Discord 2026 — Ash",
            "Love",
            "Актуальная тёмная палитра Discord Visual Refresh (мгновенно офлайн).",
            "builtin://discord-2026-ash",
            &["Discord 2026", "Встроенная", "Тёмная"],
        ),
        (
            "discord-2026-onyx",
            "Discord 2026 — Onyx",
            "Love",
            "Глубокая современная палитра Onyx с мягкими панелями (мгновенно офлайн).",
            "builtin://discord-2026-onyx",
            &["Discord 2026", "Встроенная", "Тёмная"],
        ),
        (
            "midnight-glass-2026",
            "Midnight Glass (2026)",
            "Love",
            "Минималистичный тёмный графит с мягким индиго-акцентом (мгновенно офлайн).",
            "builtin://midnight-glass-2026",
            &["Discord 2026", "Встроенная", "Тёмная"],
        ),
        (
            "sakura-night",
            "Sakura Night",
            "Love",
            "Нежная ночная палитра с пастельно-розовыми акцентами (мгновенно офлайн).",
            "builtin://sakura-night",
            &["Встроенная", "Пастель", "Love"],
        ),
        (
            "love-pink",
            "Love Pink",
            "Love",
            "Тёмная тема с мягкими розовыми акцентами (мгновенная установка без интернета).",
            "builtin://love-pink",
            &["Встроенная", "Тёмная", "Love"],
        ),
        (
            "amoled-black",
            "AMOLED Чёрная",
            "Love",
            "Чисто чёрный фон для OLED-экранов и максимального контраста.",
            "builtin://amoled-black",
            &["Встроенная", "AMOLED"],
        ),
        (
            "catppuccin-mocha-local",
            "Catppuccin Mocha",
            "Catppuccin",
            "Пастельная тёмная палитра Mocha (устанавливается мгновенно офлайн).",
            "builtin://catppuccin-mocha-local",
            &["Встроенная", "Пастель"],
        ),
        (
            "tokyo-night-local",
            "Tokyo Night",
            "Love",
            "Глубокие ночные сине-фиолетовые тона (офлайн).",
            "builtin://tokyo-night-local",
            &["Встроенная", "Тёмная"],
        ),
        (
            "rose-pine-local",
            "Rose Pine",
            "Love",
            "Уютная тёмно-сливовая тема с нежными розовыми акцентами (офлайн).",
            "builtin://rose-pine-local",
            &["Встроенная", "Пастель"],
        ),
        (
            "nord-local",
            "Nord",
            "Love",
            "Спокойная арктическая синяя палитра (офлайн).",
            "builtin://nord-local",
            &["Встроенная", "Синяя"],
        ),
        (
            "catppuccin-mocha",
            "Catppuccin Mocha",
            "Catppuccin",
            "Soothing pastel dark theme for Discord (Mocha flavor).",
            "https://catppuccin.github.io/discord/dist/catppuccin-mocha.theme.css",
            &["Dark", "Pastel", "Vencord"],
        ),
        (
            "catppuccin-macchiato",
            "Catppuccin Macchiato",
            "Catppuccin",
            "Warm mid-dark pastel palette for Discord (Macchiato flavor).",
            "https://catppuccin.github.io/discord/dist/catppuccin-macchiato.theme.css",
            &["Dark", "Pastel", "Vencord"],
        ),
        (
            "catppuccin-frappe",
            "Catppuccin Frappe",
            "Catppuccin",
            "Muted, soft dark pastel palette for Discord (Frappe flavor).",
            "https://catppuccin.github.io/discord/dist/catppuccin-frappe.theme.css",
            &["Dark", "Pastel", "Vencord"],
        ),
        (
            "catppuccin-latte",
            "Catppuccin Latte",
            "Catppuccin",
            "Crisp pastel light theme for Discord (Latte flavor).",
            "https://catppuccin.github.io/discord/dist/catppuccin-latte.theme.css",
            &["Light", "Pastel", "Vencord"],
        ),
        (
            "midnight",
            "Midnight",
            "refact0r",
            "Modern customizable dark Discord theme with rounded accents.",
            "https://raw.githubusercontent.com/refact0r/midnight-discord/master/themes/midnight.theme.css",
            &["Dark", "Modern", "Vencord"],
        ),
        (
            "midnight-catppuccin-mocha",
            "Midnight (Catppuccin Mocha)",
            "refact0r",
            "Midnight theme flavored with the Catppuccin Mocha palette.",
            "https://raw.githubusercontent.com/refact0r/midnight-discord/master/themes/flavors/midnight-catppuccin-mocha.theme.css",
            &["Dark", "Pastel", "Vencord"],
        ),
        (
            "midnight-tokyo-night",
            "Midnight (Tokyo Night)",
            "refact0r",
            "Midnight theme flavored with deep Tokyo Night blues and purples.",
            "https://raw.githubusercontent.com/refact0r/midnight-discord/master/themes/flavors/midnight-tokyo-night.theme.css",
            &["Dark", "Blue", "Vencord"],
        ),
        (
            "midnight-rose-pine",
            "Midnight (Rose Pine)",
            "refact0r",
            "All natural pine, faux fur and a bit of soho vibes.",
            "https://raw.githubusercontent.com/refact0r/midnight-discord/master/themes/flavors/midnight-rose-pine.theme.css",
            &["Dark", "Minimal", "Vencord"],
        ),
        (
            "midnight-nord",
            "Midnight (Nord)",
            "refact0r",
            "Arctic, north-bluish clean dark color palette.",
            "https://raw.githubusercontent.com/refact0r/midnight-discord/master/themes/flavors/midnight-nord.theme.css",
            &["Dark", "Blue", "Vencord"],
        ),
        (
            "midnight-background",
            "Midnight (Wallpaper)",
            "refact0r",
            "Midnight theme with translucent panels over a custom background image.",
            "https://raw.githubusercontent.com/refact0r/midnight-discord/master/themes/flavors/midnight-background.theme.css",
            &["Dark", "Wallpaper", "Vencord"],
        ),
        (
            "system24",
            "System24",
            "refact0r",
            "TUI-inspired monospace dark theme with crisp contrast.",
            "https://raw.githubusercontent.com/refact0r/system24/main/theme/system24.theme.css",
            &["Dark", "Minimal", "Vencord"],
        ),
        (
            "clearvision-v7",
            "ClearVision v7",
            "ClearVision Team",
            "Classic customizable translucent theme with wallpaper backdrop.",
            "https://raw.githubusercontent.com/ClearVision/ClearVision-v7/master/ClearVision-v7-BetterDiscord.theme.css",
            &["Wallpaper", "Glass", "BetterDiscord"],
        ),
    ];
    entries
        .iter()
        .map(|&(id, name, author, desc, url, tags)| StoreEntry {
            id: id.to_owned(),
            name: name.to_owned(),
            author: author.to_owned(),
            version: String::new(),
            description: desc.to_owned(),
            download_url: url.to_owned(),
            tags: tags.iter().map(|t| (*t).to_owned()).collect(),
            curated: true,
            downloads: 0,
        })
        .collect()
}

pub fn store_snapshot() -> (Vec<StoreEntry>, bool, Option<String>) {
    let rt = lock_rt();
    let mut combined = curated_store_entries();
    let seen: HashSet<String> = combined
        .iter()
        .map(|e| e.name.to_ascii_lowercase())
        .collect();
    for remote in &rt.store_remote {
        if !seen.contains(&remote.name.to_ascii_lowercase()) {
            combined.push(remote.clone());
        }
    }
    (combined, rt.store_loading, rt.store_error.clone())
}

pub fn mark_store_loading() -> bool {
    let mut rt = lock_rt();
    if rt.store_loading || !rt.store_remote.is_empty() {
        return false;
    }
    rt.store_loading = true;
    rt.store_error = None;
    true
}

pub fn parse_betterdiscord_store_json(bytes: &[u8]) -> anyhow::Result<Vec<StoreEntry>> {
    let list: Vec<serde_json::Value> = serde_json::from_slice(bytes)?;
    let mut out = Vec::new();
    for item in list {
        let Some(name) = item["name"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let id = item["id"]
            .as_i64()
            .map(|n| n.to_string())
            .or_else(|| item["id"].as_str().map(str::to_owned))
            .unwrap_or_else(|| name.to_ascii_lowercase().replace(' ', "-"));
        let author = item["author"]["display_name"]
            .as_str()
            .or_else(|| item["author"]["github_name"].as_str())
            .or_else(|| item["author"].as_str())
            .unwrap_or("Unknown")
            .to_owned();
        let version = item["version"].as_str().unwrap_or("").to_owned();
        let description = item["description"].as_str().unwrap_or("").to_owned();
        let download_url = item["latest_source_url"]
            .as_str()
            .filter(|u| is_safe_https_url(u))
            .map(str::to_owned)
            .unwrap_or_else(|| format!("https://betterdiscord.app/Download?id={id}"));
        let downloads = item["downloads"].as_u64().unwrap_or(0);
        let tags: Vec<String> = item["tags"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .take(4)
                    .collect()
            })
            .unwrap_or_else(|| vec!["BetterDiscord".to_owned()]);
        out.push(StoreEntry {
            id: format!("bd-{id}"),
            name: name.to_owned(),
            author,
            version,
            description,
            download_url,
            tags,
            curated: false,
            downloads,
        });
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.downloads));
    Ok(out)
}

pub fn apply_store_catalog_response(bytes: Option<&[u8]>, err: Option<&str>) {
    let mut rt = lock_rt();
    rt.store_loading = false;
    let Some(data) = bytes else {
        rt.store_error = Some(
            err.unwrap_or("Could not load BetterDiscord Theme Store.")
                .to_owned(),
        );
        return;
    };
    match parse_betterdiscord_store_json(data) {
        Ok(entries) => {
            rt.store_remote = entries;
            rt.store_error = None;
        }
        Err(e) => {
            rt.store_error = Some(format!("Failed to parse Theme Store catalog: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_betterdiscord_store_payload_sorted_by_downloads() {
        let json = br#"[
            {"id": 10, "name": "Alpha", "author": {"display_name": "DevA"}, "version": "1.0", "description": "Desc A", "downloads": 500, "tags": ["Dark"], "latest_source_url": "https://raw.githubusercontent.com/a/b/main/alpha.theme.css"},
            {"id": 20, "name": "Beta", "author": {"github_name": "DevB"}, "version": "2.1", "description": "Desc B", "downloads": 2500, "tags": ["Light"]}
        ]"#;
        let entries = parse_betterdiscord_store_json(json).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "Beta");
        assert_eq!(entries[0].author, "DevB");
        assert_eq!(entries[0].download_url, "https://betterdiscord.app/Download?id=20");
        assert_eq!(entries[1].name, "Alpha");
        assert_eq!(
            entries[1].download_url,
            "https://raw.githubusercontent.com/a/b/main/alpha.theme.css"
        );
    }

    #[test]
    fn curated_store_catalog_has_valid_https_urls() {
        let entries = curated_store_entries();
        assert!(entries.len() >= 10);
        for e in &entries {
            assert!(is_safe_https_url(&e.download_url), "bad url: {}", e.download_url);
        }
    }

    #[test]
    fn gradient_render_image_builds_clean_bgra_frame() {
        let grad = GradientSpec {
            angle_deg: 135.0,
            stops: vec![(0x1e1e_2eff, 0.0), (0xcba6_f7ff, 1.0)],
        };
        let img = build_gradient_render_image(&grad);
        assert!(img.is_some());
    }
}
