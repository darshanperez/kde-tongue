//! `~/.config/tongue/config.toml`: loading, defaults and in-place edits.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const DEFAULT_CONFIG: &str = r##"# tongue configuration
#
# Changes are applied live while the daemon is running (except `port`).
# Delete a line to go back to its default value.

# ---------------------------------------------------------------------------
# Page
# ---------------------------------------------------------------------------

# Port of the local page that OBS shows as a Browser Source:
# http://127.0.0.1:<port>/
# Changing it needs a daemon restart and the new URL in OBS.
port = 7878

# ---------------------------------------------------------------------------
# Look
# ---------------------------------------------------------------------------

# Size of one tongue pixel, in screen pixels. Bigger = chunkier pixels and a
# thicker tongue (the brush is always 5x5 tongue pixels). Decimals are allowed.
scale = 3

# Tongue color (its shadow tone when shading is on).
color = "#a7547e"

# Two-tone shading, lit from the top-left like the character: the tongue gets this
# lighter color, with a 1-pixel rim of `color` on its bottom-right side.
# The default was computed from the character's own colors: the same lightness,
# saturation and hue step (in OKLCH) as from its shadow #b199db to its body #d5aee9,
# applied to #a7547e.
shading = true
shade_color = "#c36c84"

# Thickness of the dark rim, in tongue pixels (the tongue is 5 thick):
# 1 = thin, 2 = thicker shadow, 3 = heavy shadow, 0 = no rim.
shade_width = 1

# Tongue shape:
#   "default"  smooth S curve: dips below the mouth and arches over the cursor
#   "linear"   straight line from the mouth to the cursor
style = "default"

# ---------------------------------------------------------------------------
# Position
# ---------------------------------------------------------------------------

# Where the tongue starts (the character's mouth), in OBS canvas pixels.
# Easiest: show an OBS Fullscreen Projector (Preview), hover the mouth and press
# Meta+Ctrl+O, or run `tongue origin <x> <y>`.
# Not used while [obs] (below) is connected and finds the character.
origin = [1750, 880]

# With several monitors: top-left corner of the recorded monitor in global
# coordinates (System Settings -> Display). Keep [0, 0] with a single monitor.
monitor_offset = [0, 0]

# Maximum tongue length in tongue pixels, measured along the tongue.
# 0 = unlimited.
max_length = 0

# Hide the tongue while the cursor is closer than this to the mouth
# (in tongue pixels).
hide_when_near = 6

# ---------------------------------------------------------------------------
# Motion
# ---------------------------------------------------------------------------

# Show/hide animation (Meta+Ctrl+L): the tongue grows out of the mouth and
# pulls back in. Length in milliseconds; 0 = instant.
animation_ms = 180

# How far the tip trails the cursor on fast moves. Small moves catch up almost
# instantly; big fast moves trail a bit and catch up ~0.1 s after stopping.
# 0 = the tip stays exactly on the cursor.
lag_ms = 40

# Let the tongue body sway behind the tip on fast moves.
# false = rigid body (then wobble_strength and smooth do nothing).
wobble = true

# How much the body bounces back and forth before settling:
# 1.0 = about 4 swings, 0.5 = about 2, 0.0 = it trails softly but never bounces.
wobble_strength = 0.5

# How softly the body follows the tip:
# 1.0 = soft (settles in ~0.6 s), 0.25 = ~0.1 s, 0.0 = instant.
smooth = 1.0

# ---------------------------------------------------------------------------
# Windows
# ---------------------------------------------------------------------------

# Hide the tongue automatically while one of these windows is focused, e.g. games
# that capture the mouse. Each entry is matched against the window's class and
# title, ignoring case; part of the name is enough.
# Run `tongue window` to see the names of a window.
# Example: auto_hide_windows = ["minecraft", "hytale"]
auto_hide_windows = []

# Like auto_hide_windows, but the tongue only hides while the game captures the
# mouse: e.g. in Minecraft it shows in menus and the inventory, and hides while you
# play. Matched the same way. "Captured" means the cursor is pinned at the center of
# the window, or invisible (XWayland games).
# Example: dynamic_windows = ["minecraft"]
dynamic_windows = []

# ---------------------------------------------------------------------------
# OBS (optional)
# ---------------------------------------------------------------------------
# Make the mouth follow the character source in OBS through obs-websocket
# (OBS -> Tools -> WebSocket Server Settings). See the README.
[obs]

# Turn it on or off.
enabled = false

# Address of the OBS WebSocket server (OBS's default port is 4455).
url = "ws://127.0.0.1:4455"

# Password from "Show Connect Info" in OBS. Stored here in plain text; it only
# gives access to OBS on this computer.
password = ""

# Exact name of the character source in OBS. It must be directly in the scene
# (not in a group) and use "No bounds" as its Bounding Box Type.
source = "Veadotube"

# Mouth position in the source's own pixels.
# While connected, Meta+Ctrl+O sets it for you.
mouth = [128, 180]

# Hide the mouse cursor in the stream while the tongue is visible. It comes back
# when the tongue hides (also when it auto-hides in a window listed above), when
# this is set to false, and when the daemon stops.
hide_cursor = true

# OBS sources whose cursor is hidden: the captures that show your screen or games.
# Their "Show cursor" option is switched off and back on.
cursor_sources = ["Screen Capture (PipeWire)"]
"##;

/// Tongue shape.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    /// Curved: hangs down from the mouth, then hooks into the cursor.
    #[default]
    Default,
    /// Straight line from the mouth to the cursor.
    Linear,
}

/// `[obs]` table: follow the character source through obs-websocket.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct ObsConfig {
    pub enabled: bool,
    pub url: String,
    pub password: String,
    pub source: String,
    pub mouth: [i32; 2],
    pub hide_cursor: bool,
    pub cursor_sources: Vec<String>,
}

impl Default for ObsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            url: "ws://127.0.0.1:4455".into(),
            password: String::new(),
            source: "Veadotube".into(),
            mouth: [128, 180],
            hide_cursor: true,
            cursor_sources: vec!["Screen Capture (PipeWire)".into()],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Config {
    pub port: u16,
    pub scale: f64,
    pub origin: [i32; 2],
    pub color: String,
    pub shading: bool,
    pub shade_color: String,
    pub shade_width: u32,
    pub style: Style,
    pub max_length: u32,
    pub hide_when_near: u32,
    pub animation_ms: u32,
    pub lag_ms: u32,
    pub wobble: bool,
    pub wobble_strength: f64,
    pub smooth: f64,
    pub auto_hide_windows: Vec<String>,
    pub dynamic_windows: Vec<String>,
    pub monitor_offset: [i32; 2],
    pub obs: ObsConfig,
}

impl Default for Config {
    fn default() -> Self {
        // Keep in sync with DEFAULT_CONFIG. (Not parsed from it: with
        // `#[serde(default)]` that would recurse into `default()` forever.)
        Self {
            port: 7878,
            scale: 3.0,
            origin: [1750, 880],
            color: "#a7547e".into(),
            shading: true,
            shade_color: "#c36c84".into(),
            shade_width: 1,
            style: Style::Default,
            max_length: 0,
            hide_when_near: 6,
            animation_ms: 180,
            lag_ms: 40,
            wobble: true,
            wobble_strength: 0.5,
            smooth: 1.0,
            auto_hide_windows: Vec::new(),
            dynamic_windows: Vec::new(),
            monitor_offset: [0, 0],
            obs: ObsConfig::default(),
        }
    }
}

pub fn path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .expect("neither XDG_CONFIG_HOME nor HOME is set");
    base.join("tongue").join("config.toml")
}

/// Reads and parses the config file. `Ok(None)` if the file doesn't exist.
pub fn read() -> Result<Option<Config>, String> {
    let path = path();
    match std::fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text)
            .map(Some)
            .map_err(|e| format!("invalid {}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// Loads the config at startup, writing the default file first if it doesn't exist.
pub fn load_or_create() -> Config {
    match read() {
        Ok(Some(cfg)) => cfg,
        Ok(None) => {
            let path = path();
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            match std::fs::write(&path, DEFAULT_CONFIG) {
                Ok(()) => eprintln!("tongue: wrote default config to {}", path.display()),
                Err(e) => eprintln!("tongue: could not write {}: {e}", path.display()),
            }
            Config::default()
        }
        Err(e) => {
            eprintln!("tongue: {e}; using defaults");
            Config::default()
        }
    }
}

/// Sets `origin` in the config file, keeping comments and formatting.
pub fn save_origin(x: i32, y: i32) -> Result<(), String> {
    save_point(None, "origin", x, y)
}

/// Sets `[obs] mouth` in the config file, keeping comments and formatting.
pub fn save_mouth(x: i32, y: i32) -> Result<(), String> {
    save_point(Some("obs"), "mouth", x, y)
}

/// Sets `[table.]key = [x, y]`, keeping comments and formatting.
fn save_point(table: Option<&str>, key: &str, x: i32, y: i32) -> Result<(), String> {
    let path = path();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => DEFAULT_CONFIG.to_owned(),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let text = set_point(&text, table, key, x, y).map_err(|e| format!("{}: {e}", path.display()))?;
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Returns `text` with `[table.]key = [x, y]`, keeping comments and formatting.
fn set_point(text: &str, table: Option<&str>, key: &str, x: i32, y: i32) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("invalid TOML: {e}"))?;

    let mut point = toml_edit::Array::new();
    point.push(i64::from(x));
    point.push(i64::from(y));
    let parent: &mut toml_edit::Table = match table {
        None => doc.as_table_mut(),
        Some(name) => doc
            .entry(name)
            .or_insert(toml_edit::table())
            .as_table_mut()
            .ok_or_else(|| format!("`{name}` is not a table"))?,
    };
    match parent.get_mut(key).and_then(|i| i.as_value_mut()) {
        // Replace the value but keep its decoration (e.g. a trailing comment). Comments
        // on the lines above belong to the key, so they are kept too.
        Some(v) => {
            let decor = v.decor().clone();
            *v = toml_edit::Value::Array(point);
            *v.decor_mut() = decor;
        }
        None => parent[key] = toml_edit::value(point),
    }
    Ok(doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The documented template written on first run must match the built-in defaults.
    #[test]
    fn default_config_file_matches_defaults() {
        let parsed: Config = toml::from_str(DEFAULT_CONFIG).expect("template parses");
        assert_eq!(parsed, Config::default());
    }

    /// Saving the origin / OBS mouth changes only that value and keeps every comment.
    #[test]
    fn set_point_keeps_comments() {
        let text = set_point(DEFAULT_CONFIG, None, "origin", 1, 2).unwrap();
        let text = set_point(&text, Some("obs"), "mouth", 3, 4).unwrap();
        let expected = DEFAULT_CONFIG
            .replace("origin = [1750, 880]", "origin = [1, 2]")
            .replace("mouth = [128, 180]", "mouth = [3, 4]");
        assert_eq!(text, expected);
    }
}
