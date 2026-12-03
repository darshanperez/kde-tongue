//! `~/.config/tongue/config.toml`: loading, defaults and in-place edits.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const DEFAULT_CONFIG: &str = r##"# tongue configuration (changes are picked up live, no restart needed)
port = 7878             # needs a restart
scale = 3               # size of one tongue pixel, in screen pixels (fractional ok)
origin = [1750, 880]    # screen / OBS canvas coordinates of the character's mouth
color = "#a7547e"
style = "default"       # tongue shape: "default" (curved) or "linear" (straight)
max_length = 0          # max tongue length in tongue pixels (0 = unlimited)
hide_when_near = 6      # hide when the cursor is within N tongue pixels of the origin
animation_ms = 180      # show/hide animation length in ms (0 = instant)
lag_ms = 40             # how far the tip trails the cursor on fast moves (0 = glued)
wobble = true           # the tongue body sways a little after fast moves
wobble_strength = 0.5   # bounce: 0.0 = sways without bouncing … 1.0 = bouncy
smooth = 1.0            # how softly the body follows: 1.0 = soft … 0.0 = instant
monitor_offset = [0, 0] # top-left of the recorded monitor in global coordinates

# Optional: make the mouth follow the character source through obs-websocket
# (OBS → Tools → WebSocket Server Settings). See the README.
[obs]
enabled = false
url = "ws://127.0.0.1:4455"
password = ""
source = "Veadotube"    # exact name of the character source in OBS
mouth = [128, 180]      # mouth in the source's own pixels (Meta+Ctrl+O sets it)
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
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ObsConfig {
    pub enabled: bool,
    pub url: String,
    pub password: String,
    pub source: String,
    pub mouth: [i32; 2],
}

impl Default for ObsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            url: "ws://127.0.0.1:4455".into(),
            password: String::new(),
            source: "Veadotube".into(),
            mouth: [128, 180],
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub port: u16,
    pub scale: f64,
    pub origin: [i32; 2],
    pub color: String,
    pub style: Style,
    pub max_length: u32,
    pub hide_when_near: u32,
    pub animation_ms: u32,
    pub lag_ms: u32,
    pub wobble: bool,
    pub wobble_strength: f64,
    pub smooth: f64,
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
            style: Style::Default,
            max_length: 0,
            hide_when_near: 6,
            animation_ms: 180,
            lag_ms: 40,
            wobble: true,
            wobble_strength: 0.5,
            smooth: 1.0,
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
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e| format!("invalid {}: {e}", path.display()))?;

    let mut point = toml_edit::Array::new();
    point.push(i64::from(x));
    point.push(i64::from(y));
    let parent: &mut toml_edit::Table = match table {
        None => doc.as_table_mut(),
        Some(name) => doc
            .entry(name)
            .or_insert(toml_edit::table())
            .as_table_mut()
            .ok_or_else(|| format!("`{name}` in {} is not a table", path.display()))?,
    };
    match parent.get_mut(key).and_then(|i| i.as_value_mut()) {
        // Replace the value but keep the trailing comment.
        Some(v) => {
            let decor = v.decor().clone();
            *v = toml_edit::Value::Array(point);
            *v.decor_mut() = decor;
        }
        None => parent[key] = toml_edit::value(point),
    }

    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(&path, doc.to_string())
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}
