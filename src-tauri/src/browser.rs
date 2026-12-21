//! Browser/webview tuning for every window.
//!
//! On Windows the windows are WebView2 (Chromium), which requires identical command-line arguments across the
//! process, so the main window and the sign-in windows all take them from `browser_args()`.
//!
//! Without these, Chromium treats a window that is unfocused, covered or
//! minimized as a background tab: compositing drops to ~12 fps, timers are
//! throttled and the video track is suspended, which stalls live playback.
//!
//! Video decoding is the user's choice (Settings → Player). On the GPU it costs
//! almost nothing, but with a game in the foreground Windows gives the game the
//! GPU and hardware decoding can fall behind (~45 of 60 fps here), stalling the
//! stream every few seconds. On the CPU 1080p60 H.264 costs about half a core
//! and keeps up regardless of what the GPU is doing. The flags are fixed when
//! the browser starts, so a change takes effect after a restart.
//!
//! Graphics acceleration for the whole app is a second, wider choice. Turned off, the page is drawn on
//! the CPU and video decoding follows it onto the CPU, whatever decoding was chosen: that choice is kept
//! as saved and applies again once acceleration is back on.
//!
//! On Linux the windows are WebKitGTK, which takes no browser arguments: the same choices are made with the environment
//! variables WebKit and GStreamer read when the first window starts (`linux_env_for`), and acceleration off also sets each
//! window's hardware acceleration policy (`configure_webview`).
//!
//! On macOS the windows are WKWebView; no Chromium/GTK browser arguments are used.
//!
//! With acceleration on, `WEBKIT_SKIA_GPU_PAINTING_THREADS=0` makes WebKit rasterise on the GPU from the web process's own
//! thread instead of `SkiaGPUWorker` threads: one of those crashed the web process (SIGSEGV) while the page repainted during
//! seeks (2026-12-18), which left the window with only the native video and no UI.

use std::fs;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime};

use crate::error::{AppError, AppResult};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoDecode {
    #[default]
    Hardware,
    Software,
}

const SETTING_FILE: &str = "video-decode.json";
const ACCELERATION_FILE: &str = "gpu-acceleration.json";
const MEDIA_KEYS_FILE: &str = "media-keys.json";
/// Written by `reset_webview_cache` before restarting; consumed at the start of `init` before any WebView2 window opens.
const RESET_CACHE_MARKER: &str = "reset-webview-cache";

/// What the running browser was started with; later changes only apply after a restart.
static ACTIVE: OnceLock<VideoDecode> = OnceLock::new();
static ACTIVE_ACCELERATION: OnceLock<bool> = OnceLock::new();
static ACTIVE_MEDIA_KEYS: OnceLock<bool> = OnceLock::new();

/// The decoding mode this run uses (the saved choice, read at startup), for the native player's hwdec.
// Called by the native player controller, which the next task adds.
#[cfg(target_os = "linux")]
#[allow(dead_code)]
pub(crate) fn active_decode() -> VideoDecode {
    *ACTIVE.get_or_init(VideoDecode::default)
}

/// The graphics adapters the system lists, read once at startup.
static GPUS: OnceLock<Vec<String>> = OnceLock::new();

const BASE_DISABLED_FEATURES: &str = concat!(
    // wry's defaults (mini menu, PDF UI, SmartScreen), plus native occlusion
    // tracking and hidden-video track suspension.
    "msWebOOUI,msPdfOOUI,msSmartScreenProtection,",
    "CalculateNativeWinOcclusion,BackgroundVideoTrackOptimization",
);

const BASE_FLAGS: &str = concat!(
    " --disable-background-timer-throttling",
    " --disable-renderer-backgrounding",
    " --disable-backgrounding-occluded-windows",
    " --disable-background-media-suspend",
    // The user opened the stream; start it with sound.
    " --autoplay-policy=no-user-gesture-required",
);

const SOFTWARE_DECODE_ARG: &str = " --disable-accelerated-video-decode";

/// No graphics acceleration at all: the page, canvas and video are all handled on the CPU.
/// Also the user's way out of a black video on some AMD drivers (RX 6700 XT); not on by default, it costs too much CPU.
const NO_GPU_ARG: &str = " --disable-gpu";

/// Without acceleration the video is decoded on the CPU, whatever was chosen.
fn effective_decode(mode: VideoDecode, accelerated: bool) -> VideoDecode {
    if accelerated {
        mode
    } else {
        VideoDecode::Software
    }
}

fn args_for(mode: VideoDecode, accelerated: bool, media_keys: bool) -> String {
    let mut args = format!("--disable-features={BASE_DISABLED_FEATURES}");
    if !media_keys {
        // Must stay inside the single `--disable-features=` list (a duplicate switch overwrites the first in Chromium).
        // Prevents WebView2 from registering with Windows SMTC so hardware media keys keep controlling Spotify / music apps.
        args.push_str(",HardwareMediaKeyHandling");
    }
    args.push_str(BASE_FLAGS);
    if effective_decode(mode, accelerated) == VideoDecode::Software {
        args.push_str(SOFTWARE_DECODE_ARG);
    }
    if !accelerated {
        args.push_str(NO_GPU_ARG);
    }
    args
}

/// Whether an adapter is NVIDIA.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn is_nvidia(adapter: &str) -> bool {
    adapter.to_ascii_lowercase().contains("nvidia")
}

/// First major version number (e.g. `620` from `620.85.02`) in `/proc/driver/nvidia/version`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn nvidia_driver_major(text: &str) -> Option<u32> {
    text.split_whitespace().find_map(|token| {
        let mut parts = token.split('.');
        let major = parts.next()?.parse::<u32>().ok()?;
        let _minor = parts.next()?.parse::<u32>().ok()?;
        (major >= 300).then_some(major)
    })
}

#[cfg(target_os = "linux")]
fn read_nvidia_driver_major() -> Option<u32> {
    fs::read_to_string("/proc/driver/nvidia/version").ok().and_then(|text| nvidia_driver_major(&text))
}

/// Old NVIDIA drivers (< 555, before Wayland explicit sync) often leave WebKitGTK's DMA-BUF renderer blank.
/// Modern NVIDIA drivers (>= 555) and AMD/Intel should keep the GPU DMA-BUF renderer enabled — disabling it forces
/// slow CPU shared-memory blitting of every scroll and video frame.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn needs_dmabuf_workaround(adapters: &[String], nvidia_major: Option<u32>) -> bool {
    adapters.iter().any(|a| is_nvidia(a)) && nvidia_major.is_none_or(|v| v < 555)
}

/// First Ampere (GA10x / RTX 30xx) PCI device ID. Pre-Ampere NVIDIA GPUs (Maxwell, Pascal, Volta, Turing —
/// including GTX 1650 `0x1f82` / `0x1f91`) have PCI device IDs strictly below `0x2200`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const NVIDIA_AMPERE_FIRST_DEVICE_ID: u32 = 0x2200;

/// Parses a hex PCI vendor/device ID from sysfs (e.g. `0x1f82\n`).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_pci_id(hex: &str) -> Option<u32> {
    let trimmed = hex.trim();
    let digits = trimmed.strip_prefix("0x").or_else(|| trimmed.strip_prefix("0X")).unwrap_or(trimmed);
    u32::from_str_radix(digits, 16).ok()
}

/// Ubuntu 24.04's GStreamer 1.24 `nvh264dec`/`nvh265dec` outputs H.264 B-frames out of order on pre-Ampere
/// NVIDIA GPUs (e.g. Turing GTX 1650), causing frames to jump backward every few frames. Ampere/Ada/Blackwell
/// (RTX 30/40/50, PCI device ID >= `0x2200`) keep NVDEC hardware decoding enabled.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn needs_nvdec_workaround(nvidia_device_ids: &[u32]) -> bool {
    nvidia_device_ids.iter().any(|&id| id < NVIDIA_AMPERE_FIRST_DEVICE_ID)
}

#[cfg(target_os = "linux")]
fn read_nvidia_device_ids() -> Vec<u32> {
    let Ok(entries) = fs::read_dir("/sys/class/drm") else { return Vec::new() };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            name.strip_prefix("card").filter(|rest| !rest.contains('-'))?.parse::<u32>().ok()?;
            let card = entry.path();
            let vendor = fs::read_to_string(card.join("device/vendor")).ok()?;
            if !vendor.trim().eq_ignore_ascii_case("0x10de") {
                return None;
            }
            let device = fs::read_to_string(card.join("device/device")).ok()?;
            parse_pci_id(&device)
        })
        .collect()
}

/// A PCI vendor ID as `/sys/class/drm/card<N>/device/vendor` gives it, named the way the user knows the card. Linux exposes no
/// model name without extra tools, so the vendor is what the settings can show.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn vendor_name(vendor_hex: &str) -> String {
    match vendor_hex.trim() {
        "0x10de" => "NVIDIA".into(),
        "0x1002" => "AMD".into(),
        "0x8086" => "Intel".into(),
        other => format!("GPU {other}"),
    }
}

/// Adapter names from `reg query ... /s /v DriverDesc`.
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_adapters(output: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in output.lines() {
        let Some(rest) = line.trim().strip_prefix("DriverDesc") else { continue };
        let Some((_, name)) = rest.split_once("REG_SZ") else { continue };
        let name = name.trim();
        if !name.is_empty() && !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
    }
    names
}

#[cfg(windows)]
fn read_adapters() -> Vec<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // The display adapter class; one numbered subkey per adapter.
    let output = std::process::Command::new("reg")
        .args(["query", r"HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}", "/s", "/v", "DriverDesc"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    output.map(|out| parse_adapters(&String::from_utf8_lossy(&out.stdout))).unwrap_or_default()
}

/// One vendor per graphics card the kernel drives. `card<N>` is a card; `card<N>-<connector>` entries are its outputs.
#[cfg(target_os = "linux")]
fn read_adapters() -> Vec<String> {
    let Ok(entries) = fs::read_dir("/sys/class/drm") else { return Vec::new() };
    let mut cards: Vec<(u32, std::path::PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let index = name.strip_prefix("card").filter(|rest| !rest.contains('-'))?.parse().ok()?;
            Some((index, entry.path()))
        })
        .collect();
    // read_dir has no order; card0 first keeps the list the same on every start.
    cards.sort();
    let mut names: Vec<String> = Vec::new();
    for (_, card) in cards {
        let Ok(vendor) = fs::read_to_string(card.join("device/vendor")) else { continue };
        let name = vendor_name(&vendor);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

#[cfg(not(any(windows, target_os = "linux")))]
fn read_adapters() -> Vec<String> {
    Vec::new()
}

/// The Windows per-app graphics choice (Settings > System > Display > Graphics): 2 is "High performance", the dedicated card.
#[cfg(windows)]
const GPU_PREFERENCE_KEY: &str = r"HKCU\Software\Microsoft\DirectX\UserGpuPreferences";
#[cfg(windows)]
const GPU_PREFERENCE_HIGH: &str = "GpuPreference=2;";

/// Two or more adapters means a laptop that can run the app on the weak one.
#[cfg_attr(not(windows), allow(dead_code))]
fn has_choice_of_gpu(adapters: &[String]) -> bool {
    adapters.iter().filter(|a| !a.to_ascii_lowercase().contains("basic display")).count() >= 2
}

/// Every WebView2 runtime that is installed machine wide: the video and the page are drawn by this program, not by the app.
#[cfg(windows)]
fn webview_runtimes() -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        let Some(base) = std::env::var_os(var) else { continue };
        let root = std::path::Path::new(&base).join(r"Microsoft\EdgeWebView\Application");
        let Ok(entries) = fs::read_dir(root) else { continue };
        for entry in entries.flatten() {
            let exe = entry.path().join("msedgewebview2.exe");
            if exe.is_file() {
                found.push(exe);
            }
        }
    }
    found
}

/// Asks Windows to run the app and its WebView2 on the dedicated graphics card of a laptop that has two. A choice the user already made
/// in Windows (any value for that program) is left alone. Takes effect for programs started after it, so the first run may still be on
/// the weak card.
#[cfg(windows)]
fn prefer_dedicated_gpu() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if !has_choice_of_gpu(adapters()) {
        return;
    }
    let mut programs = webview_runtimes();
    if let Ok(me) = std::env::current_exe() {
        programs.push(me);
    }
    for program in programs {
        let name = program.to_string_lossy().into_owned();
        let known = std::process::Command::new("reg")
            .args(["query", GPU_PREFERENCE_KEY, "/v", &name])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map(|out| out.status.success())
            .unwrap_or(true);
        if known {
            continue;
        }
        let added = std::process::Command::new("reg")
            .args(["add", GPU_PREFERENCE_KEY, "/v", &name, "/t", "REG_SZ", "/d", GPU_PREFERENCE_HIGH, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        log::info!("dedicated graphics requested for {name}: {}", added.map(|o| o.status.success()).unwrap_or(false));
    }
}

/// Nothing to do on Linux: the desktop entries set `PrefersNonDefaultGPU`, which the desktop uses to start the app on the dedicated card.
#[cfg(not(windows))]
fn prefer_dedicated_gpu() {}

fn adapters() -> &'static [String] {
    GPUS.get_or_init(read_adapters)
}

/// GStreamer decoders that use the GPU (VA-API, NVDEC, V4L2). Ranked 0, GStreamer never picks them and WebKit decodes on the CPU.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const GST_NO_HARDWARE_DECODERS: &str = "vah264dec:0,vah265dec:0,vaapih264dec:0,vaapih265dec:0,nvh264dec:0,nvh265dec:0,nvh264sldec:0,nvh265sldec:0,v4l2slh264dec:0,v4l2h264dec:0";

/// NVIDIA NVDEC decoders in GStreamer (`nvcodec`). Ranked 0 on pre-Ampere GPUs so GStreamer falls back to bundled FFmpeg `avdec_h264`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const GST_NO_NVDEC_DECODERS: &str = "nvh264dec:0,nvh265dec:0,nvh264sldec:0,nvh265sldec:0";

/// WebKitGTK 2.46+ (Skia) already renders light-on-dark text heavier than Cairo; explicitly disable FreeType
/// stem darkening (`no-stem-darkening=1`) so glyphs stay crisp instead of bloating/smearing on dark themes.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const FREETYPE_SKIA_PROPERTIES: &str = "cff:no-stem-darkening=1 autofitter:no-stem-darkening=1";

/// The WebKitGTK and GStreamer counterparts of `args_for`: the environment the windows start with. `mode` is the decoding
/// already in effect (see `effective_decode`). A variable the user set themselves is theirs and is left out, so a workaround
/// they found keeps working.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn linux_env_for(
    mode: VideoDecode,
    compatible: bool,
    disable_nvdec: bool,
    accelerated: bool,
    already_set: impl Fn(&str) -> bool,
) -> Vec<(&'static str, String)> {
    let mut env: Vec<(&'static str, String)> = Vec::new();
    env.push(("FREETYPE_PROPERTIES", FREETYPE_SKIA_PROPERTIES.to_owned()));
    if mode == VideoDecode::Software {
        env.push(("GST_PLUGIN_FEATURE_RANK", GST_NO_HARDWARE_DECODERS.to_owned()));
    } else if disable_nvdec {
        env.push(("GST_PLUGIN_FEATURE_RANK", GST_NO_NVDEC_DECODERS.to_owned()));
    }
    if accelerated {
        env.push(("WEBKIT_SKIA_GPU_PAINTING_THREADS", "0".to_owned()));
    } else {
        env.push(("WEBKIT_DISABLE_COMPOSITING_MODE", "1".to_owned()));
    }
    if compatible || !accelerated {
        env.push(("WEBKIT_DISABLE_DMABUF_RENDERER", "1".to_owned()));
    }
    env.retain(|(name, _)| !already_set(name));
    env
}

/// Every variable `linux_env_for` can set.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const LINUX_ENV_NAMES: [&str; 6] = [
    "FREETYPE_PROPERTIES",
    "GST_PLUGIN_FEATURE_RANK",
    "WEBKIT_DISABLE_COMPOSITING_MODE",
    "WEBKIT_DISABLE_DMABUF_RENDERER",
    "WEBKIT_SKIA_GPU_PAINTING_THREADS",
    "__NV_DISABLE_EXPLICIT_SYNC",
];

/// The comma-separated names `init` set. An in-app restart inherits this process's environment, so without it the next run
/// would take the variables this run set for the user's own and keep them after the user changed the choice.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const SET_ENV_MARKER: &str = "SIDEKICK_SET_ENV";

/// Whether the user set `name` themselves: it is in the environment and the last run of the app did not put it there.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn user_set(name: &str, env_has: impl Fn(&str) -> bool, set_by_us: &[&str]) -> bool {
    env_has(name) && !set_by_us.contains(&name)
}

/// What `init` does to the environment on Linux.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug)]
struct LinuxEnvPlan {
    /// Left over from the last run (listed in `SIDEKICK_SET_ENV`), removed before `set` applies the current choices.
    remove: Vec<&'static str>,
    set: Vec<(&'static str, String)>,
    /// The user's own variables, left as they are.
    kept: Vec<&'static str>,
}

/// `linux_env_for` for a process that may have been restarted by the app: `set_by_us` is the inherited `SIDEKICK_SET_ENV`.
/// Only the variables the app manages are ever removed, whatever that list says.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn linux_env_plan(
    mode: VideoDecode,
    compatible: bool,
    nvidia: bool,
    accelerated: bool,
    env_has: impl Fn(&str) -> bool,
    set_by_us: &str,
) -> LinuxEnvPlan {
    let set_by_us: Vec<&str> = set_by_us.split(',').map(str::trim).filter(|n| !n.is_empty()).collect();
    let remove = LINUX_ENV_NAMES.into_iter().filter(|n| env_has(n) && set_by_us.contains(n)).collect();
    let kept = LINUX_ENV_NAMES.into_iter().filter(|n| user_set(n, &env_has, &set_by_us)).collect();
    let set = linux_env_for(mode, compatible, nvidia, accelerated, |n| user_set(n, &env_has, &set_by_us));
    LinuxEnvPlan { remove, set, kept }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, PartialEq)]
struct WebKitMemoryLimits {
    memory_limit_mb: u32,
    poll_interval_s: f64,
    conservative: f64,
    strict: f64,
    kill: f64,
}

/// Memory-pressure thresholds for WebKitGTK on Linux: starts evicting caches gently at 50% (512 MiB) and strictly at
/// 75% (768 MiB) of a 1 GiB cap, with `kill = 0.0` so a playing stream is never killed.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn webkit_memory_limits() -> WebKitMemoryLimits {
    WebKitMemoryLimits { memory_limit_mb: 1024, poll_interval_s: 30.0, conservative: 0.5, strict: 0.75, kill: 0.0 }
}

/// WebKit's own default. Not `DocumentViewer`: that turns the in-memory resource cache off, and without it every `<img>` decodes
/// its own copy of its picture instead of sharing one per URL. A busy chat draws the same animated emotes hundreds of times
/// (all frames decoded each), which grew the web process by gigabytes and made playback stutter.
#[cfg(target_os = "linux")]
const WEBKIT_CACHE_MODEL: webkit2gtk::CacheModel = webkit2gtk::CacheModel::WebBrowser;

#[cfg(target_os = "linux")]
fn hardware_acceleration_policy_for(accelerated: bool) -> webkit2gtk::HardwareAccelerationPolicy {
    if accelerated {
        webkit2gtk::HardwareAccelerationPolicy::Always
    } else {
        webkit2gtk::HardwareAccelerationPolicy::Never
    }
}

#[cfg(target_os = "linux")]
fn webkit_memory_pressure_settings() -> webkit2gtk::MemoryPressureSettings {
    let limits = webkit_memory_limits();
    let mut settings = webkit2gtk::MemoryPressureSettings::new();
    settings.set_memory_limit(limits.memory_limit_mb);
    settings.set_poll_interval(limits.poll_interval_s);
    // Raise strict threshold (default 0.5) before setting conservative (0.5), or WebKitGTK rejects `0.5 < 0.5`.
    settings.set_strict_threshold(limits.strict);
    settings.set_conservative_threshold(limits.conservative);
    settings.set_kill_threshold(limits.kill);
    settings
}

/// Settings each new window needs beyond its browser arguments. On Linux this keeps WebKitGTK in GPU-composited mode
/// (`Always` rather than `OnDemand`, which drops out of acceleration and stutters during chat/UI updates) when
/// acceleration is on, forces `Never` when it is off, enables smooth scrolling, lets streams autoplay with sound
/// (matching WebView2's `--autoplay-policy=no-user-gesture-required`), disables SPA-unneeded page cache and swipe
/// navigation gestures, keeps WebKit's memory cache on (see `WEBKIT_CACHE_MODEL`), and caps long-session `WebKitWebProcess`
/// memory growth. Call right after a window is built.
pub fn configure_webview<R: Runtime>(window: &tauri::WebviewWindow<R>) {
    #[cfg(target_os = "linux")]
    {
        let accelerated = *ACTIVE_ACCELERATION.get_or_init(|| true);
        let label = window.label().to_owned();
        let applied = window.with_webview(move |webview| {
            use webkit2gtk::{SettingsExt, WebContextExt, WebViewExt, WebsiteDataManager};
            let inner = webview.inner();
            inner.connect_web_process_terminated(move |wv, reason| crate::webview_recovery::on_terminated(wv, reason, &label));
            if let Some(settings) = inner.settings() {
                settings.set_hardware_acceleration_policy(hardware_acceleration_policy_for(accelerated));
                settings.set_enable_smooth_scrolling(true);
                settings.set_media_playback_requires_user_gesture(false);
                settings.set_enable_page_cache(false);
                settings.set_enable_back_forward_navigation_gestures(false);
            }
            if let Some(context) = inner.context() {
                context.set_cache_model(WEBKIT_CACHE_MODEL);
            }
            static MEMORY_PRESSURE_APPLIED: OnceLock<()> = OnceLock::new();
            MEMORY_PRESSURE_APPLIED.get_or_init(|| {
                WebsiteDataManager::set_memory_pressure_settings(&mut webkit_memory_pressure_settings());
            });
        });
        if let Err(e) = applied {
            log::warn!("could not configure WebKitGTK settings for '{}': {e}", window.label());
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = window;
}

/// The arguments for every window of this process. Same value on every call.
pub fn browser_args() -> String {
    args_for(
        *ACTIVE.get_or_init(VideoDecode::default),
        *ACTIVE_ACCELERATION.get_or_init(|| true),
        *ACTIVE_MEDIA_KEYS.get_or_init(|| true),
    )
}

/// The graphics adapters, for the diagnostics report.
pub fn gpu_summary() -> String {
    let list = adapters();
    if list.is_empty() {
        "unknown".into()
    } else {
        list.join(", ")
    }
}

fn setting_path<R: Runtime>(app: &AppHandle<R>) -> AppResult<std::path::PathBuf> {
    let dir = app.path().app_config_dir().map_err(|e| AppError::Storage { message: e.to_string() })?;
    Ok(dir.join(SETTING_FILE))
}

fn saved<R: Runtime>(app: &AppHandle<R>) -> VideoDecode {
    setting_path(app)
        .ok()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn saved_acceleration<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.path()
        .app_config_dir()
        .ok()
        .and_then(|dir| fs::read_to_string(dir.join(ACCELERATION_FILE)).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(true)
}

fn saved_media_keys<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.path()
        .app_config_dir()
        .ok()
        .and_then(|dir| fs::read_to_string(dir.join(MEDIA_KEYS_FILE)).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(true)
}

/// Unless the user explicitly opted into core dumps (`SIDEKICK_CORE_DUMPS=1`), disable them on Linux.
/// WebKitGTK 2.46+ Skia's `SkiaGPUWorker` TLS destructor races with EGL teardown during `WebKitWebProcess`
/// exit, causing `systemd-coredump` to stream multi-gigabyte core files onto `/` when closing the app.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn should_disable_core_dumps(opt_in: Option<&str>) -> bool {
    !matches!(opt_in.map(str::trim), Some(v) if !v.is_empty() && v != "0")
}

#[cfg(target_os = "linux")]
fn set_core_rlimit_zero() -> std::io::Result<()> {
    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    if unsafe { libc::getrlimit(libc::RLIMIT_CORE, &mut limit) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    limit.rlim_cur = 0;
    if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &limit) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn disable_core_dumps() {
    if !should_disable_core_dumps(std::env::var("SIDEKICK_CORE_DUMPS").ok().as_deref()) {
        log::info!("keeping core dumps enabled (SIDEKICK_CORE_DUMPS is set)");
        return;
    }
    if let Err(e) = set_core_rlimit_zero() {
        log::warn!("could not disable core dumps (RLIMIT_CORE): {e}");
    }
}

/// Stable GStreamer paths for an AppImage run: a fixed symlink to the mounted plugins directory and a versioned
/// registry file so GStreamer reuses its cached plugin scan (~17 ms) instead of rescanning ~260 `.so` plugins from
/// SquashFS on every launch (~3–6 s UI freeze right after HomePage mounts its first `<video>`).
#[cfg(target_os = "linux")]
struct AppImageGstEnv {
    plugin_path: std::path::PathBuf,
    registry: std::path::PathBuf,
}

#[cfg(target_os = "linux")]
fn prepare_appimage_gst_cache(appdir: &std::path::Path, cache_dir: &std::path::Path, version: &str) -> std::io::Result<Option<AppImageGstEnv>> {
    let bundled = appdir.join("usr/lib/gstreamer-1.0");
    if !bundled.is_dir() {
        return Ok(None);
    }
    fs::create_dir_all(cache_dir)?;

    let stable_plugins = cache_dir.join("gst-plugins");
    let tmp_link = cache_dir.join(format!("gst-plugins.tmp.{}", std::process::id()));
    let _ = fs::remove_file(&tmp_link);
    std::os::unix::fs::symlink(&bundled, &tmp_link)?;
    fs::rename(&tmp_link, &stable_plugins)?;

    let registry_name = format!("gst-registry-{version}.bin");
    let registry = cache_dir.join(&registry_name);
    if let Ok(entries) = fs::read_dir(cache_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with("gst-registry-") && name.ends_with(".bin") && name != registry_name {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    Ok(Some(AppImageGstEnv { plugin_path: stable_plugins, registry }))
}

/// Consumes a pending browser-cache reset request before the first WebView2 window is created.
/// Always deletes the marker first so a locked file can never trigger a restart loop.
fn consume_webview_cache_reset(config_dir: &std::path::Path, local_data_dir: &std::path::Path) -> bool {
    let marker = config_dir.join(RESET_CACHE_MARKER);
    if !marker.exists() {
        return false;
    }
    let _ = fs::remove_file(&marker);
    let ebwebview = local_data_dir.join("EBWebView");
    if !ebwebview.exists() {
        log::info!("browser cache reset: EBWebView already absent");
        return true;
    }
    // Right after an in-app restart the previous WebView2 process may still be releasing file handles.
    for attempt in 0..15 {
        match fs::remove_dir_all(&ebwebview) {
            Ok(()) => {
                log::info!("browser cache reset: removed EBWebView (attempt {})", attempt + 1);
                return true;
            }
            Err(_) if attempt < 14 => std::thread::sleep(std::time::Duration::from_millis(200)),
            Err(e) => {
                log::warn!("browser cache reset: could not fully remove EBWebView: {e}");
                return false;
            }
        }
    }
    false
}

/// Fixes the mode for this run. Call before the first window is created.
pub fn init<R: Runtime>(app: &AppHandle<R>) {
    if let (Ok(config_dir), Ok(local_data_dir)) = (app.path().app_config_dir(), app.path().app_local_data_dir()) {
        consume_webview_cache_reset(&config_dir, &local_data_dir);
    }
    let accelerated = saved_acceleration(app);
    let _ = ACTIVE_ACCELERATION.set(accelerated);
    let media_keys = saved_media_keys(app);
    let _ = ACTIVE_MEDIA_KEYS.set(media_keys);
    let mode = effective_decode(saved(app), accelerated);
    let _ = ACTIVE.set(mode);
    #[cfg(windows)]
    {
        // Spawning reg.exe to enumerate GPUs and register High-Performance preference only affects
        // future launches; run off the main thread so window creation isn't blocked at startup.
        let _ = std::thread::Builder::new().name("gpu-pref".into()).spawn(move || {
            prefer_dedicated_gpu();
            log::info!("graphics: {}", gpu_summary());
        });
    }
    #[cfg(not(windows))]
    prefer_dedicated_gpu();
    #[cfg(target_os = "linux")]
    {
        disable_core_dumps();
        let disable_nvdec = needs_nvdec_workaround(&read_nvidia_device_ids());
        let compatible = needs_dmabuf_workaround(adapters(), read_nvidia_driver_major());
        let set_by_us = std::env::var(SET_ENV_MARKER).unwrap_or_default();
        let plan = linux_env_plan(mode, compatible, disable_nvdec, accelerated, |n| std::env::var_os(n).is_some(), &set_by_us);
        // `set_var` is only sound while no other thread reads the environment: this runs in setup, before any window and
        // so before any WebKit or GStreamer thread exists.
        for name in &plan.remove {
            std::env::remove_var(name);
        }
        for name in &plan.kept {
            log::info!("kept {name} (set by the user)");
        }
        for (name, value) in &plan.set {
            std::env::set_var(name, value);
            log::info!("set {name}={value}");
        }
        let mut names: Vec<&str> = plan.set.iter().map(|(name, _)| *name).collect();
        if let (Some(appdir), Ok(cache_dir)) = (crate::host_env::appdir_from_env(), app.path().app_cache_dir()) {
            match prepare_appimage_gst_cache(&appdir, &cache_dir, env!("CARGO_PKG_VERSION")) {
                Ok(Some(gst)) => {
                    std::env::set_var("GST_PLUGIN_SYSTEM_PATH_1_0", &gst.plugin_path);
                    // AppRun sets both GST_PLUGIN_SYSTEM_PATH_1_0 and GST_PLUGIN_PATH_1_0 to the same directory.
                    std::env::remove_var("GST_PLUGIN_PATH_1_0");
                    std::env::set_var("GST_REGISTRY_1_0", &gst.registry);
                    // AppRun sets "no", forcing a fresh fork per plugin on cold scans; reusing one scanner is faster.
                    std::env::set_var("GST_REGISTRY_REUSE_PLUGIN_SCANNER", "yes");
                    names.push("GST_PLUGIN_SYSTEM_PATH_1_0");
                    names.push("GST_REGISTRY_1_0");
                    log::info!("cached AppImage GStreamer registry at {}", gst.registry.display());
                }
                Ok(None) => {}
                Err(e) => log::warn!("could not prepare AppImage GStreamer cache: {e}"),
            }
        }
        if names.is_empty() {
            std::env::remove_var(SET_ENV_MARKER);
        } else {
            std::env::set_var(SET_ENV_MARKER, names.join(","));
        }
    }
    #[cfg(windows)]
    log::info!(
        "graphics acceleration: {}; video decoding: {mode:?}; media keys: {}",
        if accelerated { "on" } else { "off" },
        if media_keys { "on" } else { "off" }
    );
    #[cfg(not(windows))]
    log::info!(
        "graphics acceleration: {}; video decoding: {mode:?}; media keys: {}; graphics: {}",
        if accelerated { "on" } else { "off" },
        if media_keys { "on" } else { "off" },
        gpu_summary()
    );
}

#[derive(Serialize)]
pub struct VideoDecodeStatus {
    /// What the running browser uses.
    active: VideoDecode,
    /// What the next start will use.
    saved: VideoDecode,
    /// Acceleration is off for the next start, which forces CPU decoding; the choice cannot be changed meanwhile.
    locked: bool,
}

#[tauri::command]
pub fn video_decode_status<R: Runtime>(app: AppHandle<R>) -> VideoDecodeStatus {
    let accelerated = saved_acceleration(&app);
    VideoDecodeStatus {
        active: *ACTIVE.get_or_init(VideoDecode::default),
        saved: effective_decode(saved(&app), accelerated),
        locked: !accelerated,
    }
}

#[tauri::command]
pub fn video_decode_set<R: Runtime>(app: AppHandle<R>, mode: VideoDecode) -> AppResult<()> {
    let path = setting_path(&app)?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| AppError::Storage { message: e.to_string() })?;
    }
    let text = serde_json::to_string(&mode).map_err(|e| AppError::Storage { message: e.to_string() })?;
    fs::write(path, text).map_err(|e| AppError::Storage { message: e.to_string() })?;
    log::info!("video decoding set to {mode:?} (applies after a restart)");
    Ok(())
}

#[derive(Serialize)]
pub struct AccelerationStatus {
    /// What the running browser uses.
    active: bool,
    /// What the next start will use.
    saved: bool,
}

#[tauri::command]
pub fn gpu_acceleration_status<R: Runtime>(app: AppHandle<R>) -> AccelerationStatus {
    AccelerationStatus { active: *ACTIVE_ACCELERATION.get_or_init(|| true), saved: saved_acceleration(&app) }
}

#[tauri::command]
pub fn gpu_acceleration_set<R: Runtime>(app: AppHandle<R>, enabled: bool) -> AppResult<()> {
    let dir = app.path().app_config_dir().map_err(|e| AppError::Storage { message: e.to_string() })?;
    fs::create_dir_all(&dir).map_err(|e| AppError::Storage { message: e.to_string() })?;
    fs::write(dir.join(ACCELERATION_FILE), enabled.to_string()).map_err(|e| AppError::Storage { message: e.to_string() })?;
    log::info!("graphics acceleration set to {enabled} (applies after a restart)");
    Ok(())
}

#[derive(Serialize)]
pub struct MediaKeysStatus {
    /// What the running browser uses.
    active: bool,
    /// What the next start will use.
    saved: bool,
}

#[tauri::command]
pub fn media_keys_status<R: Runtime>(app: AppHandle<R>) -> MediaKeysStatus {
    MediaKeysStatus { active: *ACTIVE_MEDIA_KEYS.get_or_init(|| true), saved: saved_media_keys(&app) }
}

#[tauri::command]
pub fn media_keys_set<R: Runtime>(app: AppHandle<R>, enabled: bool) -> AppResult<()> {
    let dir = app.path().app_config_dir().map_err(|e| AppError::Storage { message: e.to_string() })?;
    fs::create_dir_all(&dir).map_err(|e| AppError::Storage { message: e.to_string() })?;
    fs::write(dir.join(MEDIA_KEYS_FILE), enabled.to_string()).map_err(|e| AppError::Storage { message: e.to_string() })?;
    log::info!("media keys set to {enabled} (applies after a restart)");
    Ok(())
}

#[tauri::command]
pub fn app_restart<R: Runtime>(app: AppHandle<R>) {
    crate::native_player::shutdown();
    app.restart();
}

/// Schedules removal of WebView2's `EBWebView` cache folder on the next startup (before any window locks it) and restarts the app.
/// App settings (`app-state.json`) and saved credentials (Credential Manager) live outside `EBWebView` and are preserved.
#[tauri::command]
pub fn reset_webview_cache<R: Runtime>(app: AppHandle<R>) -> AppResult<()> {
    let dir = app.path().app_config_dir().map_err(|e| AppError::Storage { message: e.to_string() })?;
    fs::create_dir_all(&dir).map_err(|e| AppError::Storage { message: e.to_string() })?;
    fs::write(dir.join(RESET_CACHE_MARKER), b"1").map_err(|e| AppError::Storage { message: e.to_string() })?;
    log::info!("browser cache reset requested; restarting");
    app_restart(app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        args_for, effective_decode, has_choice_of_gpu, is_nvidia, linux_env_for, linux_env_plan, needs_dmabuf_workaround,
        needs_nvdec_workaround, nvidia_driver_major, parse_adapters, parse_pci_id, vendor_name, VideoDecode, BASE_DISABLED_FEATURES,
        BASE_FLAGS,
    };

    fn base_args() -> String {
        format!("--disable-features={BASE_DISABLED_FEATURES}{BASE_FLAGS}")
    }

    #[test]
    fn software_mode_only_adds_the_decode_flag() {
        assert!(!args_for(VideoDecode::Hardware, true, true).contains("--disable-accelerated-video-decode"));
        assert_eq!(args_for(VideoDecode::Software, true, true), format!("{} --disable-accelerated-video-decode", base_args()));
    }

    #[test]
    fn no_acceleration_disables_the_gpu_and_forces_cpu_decoding() {
        let expected = format!("{} --disable-accelerated-video-decode --disable-gpu", base_args());
        assert_eq!(args_for(VideoDecode::Hardware, false, true), expected);
        assert_eq!(args_for(VideoDecode::Software, false, true), expected);
        assert!(!args_for(VideoDecode::Hardware, true, true).contains("--disable-gpu"));
    }

    #[test]
    fn disabling_media_keys_adds_hardware_media_key_handling_to_single_disable_features_switch() {
        let enabled = args_for(VideoDecode::Hardware, true, true);
        let disabled = args_for(VideoDecode::Hardware, true, false);
        assert!(!enabled.contains("HardwareMediaKeyHandling"));
        assert!(disabled.contains(",HardwareMediaKeyHandling "));
        assert_eq!(disabled.matches("--disable-features=").count(), 1);
        assert!(disabled.contains("BackgroundVideoTrackOptimization,HardwareMediaKeyHandling"));
    }

    #[test]
    fn decoding_is_forced_to_the_cpu_only_without_acceleration() {
        assert_eq!(effective_decode(VideoDecode::Hardware, false), VideoDecode::Software);
        assert_eq!(effective_decode(VideoDecode::Hardware, true), VideoDecode::Hardware);
        assert_eq!(effective_decode(VideoDecode::Software, true), VideoDecode::Software);
    }

    #[test]
    fn a_choice_of_gpu_needs_two_real_adapters() {
        let list = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert!(has_choice_of_gpu(&list(&["Intel(R) UHD Graphics", "NVIDIA GeForce RTX 3050 Laptop GPU"])));
        assert!(!has_choice_of_gpu(&list(&["NVIDIA GeForce RTX 3070"])));
        assert!(!has_choice_of_gpu(&list(&["Intel(R) UHD Graphics", "Microsoft Basic Display Adapter"])));
        assert!(!has_choice_of_gpu(&[]));
    }

    #[test]
    fn adapters_are_read_from_registry_output() {
        let output = "\r\nHKEY_LOCAL_MACHINE\\X\\0000\r\n    DriverDesc    REG_SZ    AMD Radeon RX 6700 XT\r\n\r\nHKEY_LOCAL_MACHINE\\X\\0001\r\n    DriverDesc    REG_SZ    AMD Radeon RX 6700 XT\r\n    DriverDesc    REG_SZ    Microsoft Basic Display Adapter\r\n";
        assert_eq!(parse_adapters(output), vec!["AMD Radeon RX 6700 XT", "Microsoft Basic Display Adapter"]);
    }

    #[test]
    fn config_leaves_the_arguments_to_the_code() {
        // The main window is built in code (lib.rs) so the decode choice can shape its arguments;
        // a value in tauri.conf.json would silently override it.
        let config: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let main = &config["app"]["windows"][0];
        assert_eq!(main["label"], "main");
        assert_eq!(main["create"], false);
        assert!(main.get("additionalBrowserArgs").is_none());
    }

    #[test]
    fn nvidia_adapters_trigger_dmabuf_workaround() {
        assert!(is_nvidia("NVIDIA"));
        assert!(is_nvidia("NVIDIA GeForce RTX 4070"));
        assert!(!is_nvidia("AMD"));
        assert!(!is_nvidia("Intel"));
    }

    #[test]
    fn vendor_ids_have_names() {
        assert_eq!(vendor_name("0x10de\n"), "NVIDIA");
        assert_eq!(vendor_name("0x1002"), "AMD");
        assert_eq!(vendor_name("0x8086"), "Intel");
        assert_eq!(vendor_name("0x1af4"), "GPU 0x1af4");
    }

    #[test]
    fn nvidia_driver_version_is_parsed_from_proc_line() {
        assert_eq!(
            nvidia_driver_major("NVRM version: NVIDIA UNIX Open Kernel Module for x86_64  620.85.02  Release Build  (ptr1337@cachyos)"),
            Some(620)
        );
        assert_eq!(
            nvidia_driver_major("NVRM version: NVIDIA UNIX x86_64 Kernel Module  550.54.14  Thu Feb 22 01:44:52 UTC 2024"),
            Some(550)
        );
        assert_eq!(nvidia_driver_major(""), None);
    }

    #[test]
    fn dmabuf_workaround_only_applies_to_old_nvidia_drivers() {
        let nvidia = vec!["NVIDIA".to_owned(), "AMD".to_owned()];
        let amd = vec!["AMD".to_owned()];
        assert!(!needs_dmabuf_workaround(&amd, None));
        assert!(!needs_dmabuf_workaround(&nvidia, Some(555)));
        assert!(!needs_dmabuf_workaround(&nvidia, Some(620)));
        assert!(needs_dmabuf_workaround(&nvidia, Some(550)));
        assert!(needs_dmabuf_workaround(&nvidia, None));
    }

    #[test]
    fn nvdec_workaround_targets_pre_ampere_nvidia_gpus_only() {
        assert_eq!(parse_pci_id("0x1f82\n"), Some(0x1f82));
        assert_eq!(parse_pci_id("0x2c02"), Some(0x2c02));
        assert_eq!(parse_pci_id(""), None);
        // GTX 1650 (TU117 = 0x1f82), GTX 1660 (0x2184), GTX 1060 (0x1c03) -> disable buggy GStreamer 1.24 nvcodec.
        assert!(needs_nvdec_workaround(&[0x1f82]));
        assert!(needs_nvdec_workaround(&[0x2184]));
        assert!(needs_nvdec_workaround(&[0x1c03]));
        // RTX 3080 (0x2206), RTX 4090 (0x2684), RTX 5080 (0x2c02), non-NVIDIA (empty) -> keep HW decode enabled.
        assert!(!needs_nvdec_workaround(&[0x2206]));
        assert!(!needs_nvdec_workaround(&[0x2684]));
        assert!(!needs_nvdec_workaround(&[0x2c02]));
        assert!(!needs_nvdec_workaround(&[]));
    }

    #[test]
    fn linux_env_matches_the_choices() {
        let none = |_: &str| false;
        // Hardware decode + acceleration on + modern GPU (AMD or RTX 30/40/50): only disable FreeType stem darkening.
        let modern = linux_env_for(VideoDecode::Hardware, false, false, true, none);
        assert_eq!(modern.iter().map(|(n, _)| *n).collect::<Vec<_>>(), ["FREETYPE_PROPERTIES", "WEBKIT_SKIA_GPU_PAINTING_THREADS"]);
        assert_eq!(modern[0].1, "cff:no-stem-darkening=1 autofitter:no-stem-darkening=1");

        // Pre-Ampere NVIDIA GPU (e.g. GTX 1650): rank out buggy GStreamer nvcodec decoders while keeping GPU compositing on.
        let legacy_nv = linux_env_for(VideoDecode::Hardware, false, true, true, none);
        assert_eq!(
            legacy_nv.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
            ["FREETYPE_PROPERTIES", "GST_PLUGIN_FEATURE_RANK", "WEBKIT_SKIA_GPU_PAINTING_THREADS"]
        );
        assert!(legacy_nv[1].1.contains("nvh264dec:0"));
        assert!(legacy_nv[1].1.contains("nvh265dec:0"));
        assert!(!legacy_nv[1].1.contains("vah264dec:0"));

        // Software decode with acceleration on: disable HW decoders in GStreamer.
        let sw = linux_env_for(VideoDecode::Software, false, false, true, none);
        assert_eq!(
            sw.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
            ["FREETYPE_PROPERTIES", "GST_PLUGIN_FEATURE_RANK", "WEBKIT_SKIA_GPU_PAINTING_THREADS"]
        );
        assert!(sw[1].1.contains("vah264dec:0"));

        // Acceleration off: disable compositing, DMA-BUF, and HW decoders.
        let no_accel = linux_env_for(VideoDecode::Software, false, true, false, none);
        assert_eq!(
            no_accel.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
            ["FREETYPE_PROPERTIES", "GST_PLUGIN_FEATURE_RANK", "WEBKIT_DISABLE_COMPOSITING_MODE", "WEBKIT_DISABLE_DMABUF_RENDERER"]
        );
    }

    #[test]
    fn accelerated_runs_paint_on_the_gpu_without_worker_threads() {
        let env = linux_env_for(VideoDecode::Hardware, false, false, true, |_| false);
        assert!(env.contains(&("WEBKIT_SKIA_GPU_PAINTING_THREADS", "0".to_owned())));
    }

    #[test]
    fn no_gpu_painting_threads_var_without_acceleration() {
        let env = linux_env_for(VideoDecode::Software, false, false, false, |_| false);
        assert!(env.iter().all(|(n, _)| *n != "WEBKIT_SKIA_GPU_PAINTING_THREADS"));
    }

    #[test]
    fn user_set_gpu_painting_threads_is_kept() {
        let env = linux_env_for(VideoDecode::Hardware, false, false, true, |n| n == "WEBKIT_SKIA_GPU_PAINTING_THREADS");
        assert!(env.iter().all(|(n, _)| *n != "WEBKIT_SKIA_GPU_PAINTING_THREADS"));
    }

    #[test]
    fn linux_env_keeps_what_the_user_set() {
        let env = linux_env_for(VideoDecode::Software, true, true, true, |n| n == "WEBKIT_DISABLE_DMABUF_RENDERER");
        assert!(env.iter().all(|(n, _)| *n != "WEBKIT_DISABLE_DMABUF_RENDERER"));
    }

    #[test]
    fn a_restart_replaces_what_the_last_run_set() {
        // The last run set both with compatible rendering and acceleration off; now both are back to the defaults.
        let inherited = |n: &str| n == "WEBKIT_DISABLE_DMABUF_RENDERER" || n == "WEBKIT_DISABLE_COMPOSITING_MODE";
        let plan = linux_env_plan(
            VideoDecode::Hardware,
            false,
            false,
            true,
            inherited,
            "WEBKIT_DISABLE_DMABUF_RENDERER,WEBKIT_DISABLE_COMPOSITING_MODE",
        );
        assert_eq!(plan.remove, ["WEBKIT_DISABLE_COMPOSITING_MODE", "WEBKIT_DISABLE_DMABUF_RENDERER"]);
        assert_eq!(plan.set.iter().map(|(n, _)| *n).collect::<Vec<_>>(), ["FREETYPE_PROPERTIES", "WEBKIT_SKIA_GPU_PAINTING_THREADS"]);
        assert!(plan.kept.is_empty());

        // Still compatible: the variable the last run set is set again, not kept as the user's.
        let plan = linux_env_plan(VideoDecode::Hardware, true, false, true, inherited, "WEBKIT_DISABLE_DMABUF_RENDERER");
        assert!(plan.set.contains(&("WEBKIT_DISABLE_DMABUF_RENDERER", "1".to_owned())));
        assert_eq!(plan.kept, ["WEBKIT_DISABLE_COMPOSITING_MODE"]);
    }

    #[test]
    fn a_restart_keeps_what_the_user_set() {
        let inherited = |n: &str| n == "WEBKIT_DISABLE_DMABUF_RENDERER";
        let plan = linux_env_plan(VideoDecode::Hardware, true, false, true, inherited, "");
        assert!(plan.remove.is_empty());
        assert!(plan.set.iter().all(|(n, _)| *n != "WEBKIT_DISABLE_DMABUF_RENDERER"));
        assert_eq!(plan.kept, ["WEBKIT_DISABLE_DMABUF_RENDERER"]);
    }

    #[test]
    fn the_marker_only_removes_variables_the_app_manages() {
        let plan = linux_env_plan(VideoDecode::Hardware, false, false, true, |n| n == "HOME", "HOME,PATH");
        assert!(plan.remove.is_empty());
    }

    #[test]
    fn mode_round_trips_as_lowercase_json() {
        assert_eq!(serde_json::to_string(&VideoDecode::Software).unwrap(), "\"software\"");
        assert_eq!(serde_json::from_str::<VideoDecode>("\"hardware\"").unwrap(), VideoDecode::Hardware);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn hardware_acceleration_policy_uses_always_when_enabled() {
        use webkit2gtk::HardwareAccelerationPolicy;
        assert_eq!(super::hardware_acceleration_policy_for(true), HardwareAccelerationPolicy::Always);
        assert_eq!(super::hardware_acceleration_policy_for(false), HardwareAccelerationPolicy::Never);
    }

    /// `DocumentViewer` turns WebKit's memory cache off, so every chat `<img>` of an emote decoded its own copy of the image:
    /// on a busy chat the web process grew by gigabytes (2026-12-12). The memory cache is what lets them share one.
    #[cfg(target_os = "linux")]
    #[test]
    fn webkit_cache_model_keeps_the_memory_cache_on() {
        assert_eq!(super::WEBKIT_CACHE_MODEL, webkit2gtk::CacheModel::WebBrowser);
    }

    #[test]
    fn webkit_memory_limits_cap_growth_without_killing_web_process() {
        let limits = super::webkit_memory_limits();
        assert_eq!(limits.memory_limit_mb, 1024);
        assert!(limits.conservative > 0.0 && limits.conservative < limits.strict && limits.strict < 1.0);
        assert_eq!(limits.kill, 0.0);
        assert!(limits.poll_interval_s >= 10.0);
    }

    #[test]
    fn core_dumps_are_disabled_by_default_unless_opted_in() {
        assert!(super::should_disable_core_dumps(None));
        assert!(super::should_disable_core_dumps(Some("")));
        assert!(super::should_disable_core_dumps(Some("0")));
        assert!(!super::should_disable_core_dumps(Some("1")));
        assert!(!super::should_disable_core_dumps(Some("true")));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn core_rlimit_can_be_lowered_to_zero() {
        super::set_core_rlimit_zero().unwrap();
        let mut limit = libc::rlimit { rlim_cur: 1, rlim_max: 1 };
        let rc = unsafe { libc::getrlimit(libc::RLIMIT_CORE, &mut limit) };
        assert_eq!(rc, 0);
        assert_eq!(limit.rlim_cur, 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn appimage_gst_cache_uses_a_stable_symlink_and_prunes_old_registries() {
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let mount1 = dir.path().join("mount_AAA");
        let mount2 = dir.path().join("mount_BBB");
        let cache = dir.path().join("cache");
        fs::create_dir_all(mount1.join("usr/lib/gstreamer-1.0")).unwrap();
        fs::create_dir_all(mount2.join("usr/lib/gstreamer-1.0")).unwrap();
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("gst-registry-0.8.26.bin"), b"stale").unwrap();

        let first = super::prepare_appimage_gst_cache(&mount1, &cache, "0.8.27").unwrap().unwrap();
        assert_eq!(first.plugin_path, cache.join("gst-plugins"));
        assert_eq!(first.registry, cache.join("gst-registry-0.8.27.bin"));
        assert_eq!(fs::read_link(&first.plugin_path).unwrap(), mount1.join("usr/lib/gstreamer-1.0"));
        assert!(!cache.join("gst-registry-0.8.26.bin").exists());

        fs::write(&first.registry, b"cached").unwrap();
        let second = super::prepare_appimage_gst_cache(&mount2, &cache, "0.8.27").unwrap().unwrap();
        assert_eq!(second.plugin_path, first.plugin_path);
        assert_eq!(second.registry, first.registry);
        assert_eq!(fs::read_link(&second.plugin_path).unwrap(), mount2.join("usr/lib/gstreamer-1.0"));
        assert!(second.registry.exists());

        let empty_mount = dir.path().join("no_gst");
        fs::create_dir_all(&empty_mount).unwrap();
        assert!(super::prepare_appimage_gst_cache(&empty_mount, &cache, "0.8.27").unwrap().is_none());
    }

    #[test]
    fn every_app_window_module_configures_its_webview() {
        for (name, source) in [
            ("lib.rs", include_str!("lib.rs")),
            ("popout.rs", include_str!("popout.rs")),
            ("sidechat.rs", include_str!("sidechat.rs")),
            ("pip.rs", include_str!("pip.rs")),
            ("open_in_app.rs", include_str!("open_in_app.rs")),
        ] {
            assert!(source.contains("configure_webview("), "{name} builds a window without calling configure_webview");
        }
    }

    #[test]
    fn webview_cache_reset_removes_ebwebview_only_when_marker_is_present() {
        let root = std::env::temp_dir().join(format!("sidekick-cache-reset-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let config = root.join("config");
        let local = root.join("local");
        let ebwebview = local.join("EBWebView");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::create_dir_all(ebwebview.join("Default")).unwrap();
        std::fs::write(ebwebview.join("Default").join("Cookies"), b"stale").unwrap();

        assert!(!super::consume_webview_cache_reset(&config, &local));
        assert!(ebwebview.exists());

        std::fs::write(config.join(super::RESET_CACHE_MARKER), b"1").unwrap();
        assert!(super::consume_webview_cache_reset(&config, &local));
        assert!(!config.join(super::RESET_CACHE_MARKER).exists());
        assert!(!ebwebview.exists());

        let _ = std::fs::remove_dir_all(&root);
    }
}
