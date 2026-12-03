//! `tongue` daemon.
//!
//! KWin script --D-Bus--> this daemon --WebSocket--> OBS Browser Source (web/index.html).
//!
//! State lives in a `tokio::sync::watch` channel: D-Bus calls update it, and every
//! WebSocket client is woken only when it changes. `watch` keeps just the latest value,
//! so a slow client skips stale positions instead of queueing them.

use std::{net::SocketAddr, path::PathBuf};

use axum::{
    Router,
    extract::{
        State as AxumState, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    response::{Html, IntoResponse},
    routing::get,
};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use zbus::{connection, interface};

const INDEX_HTML: &str = include_str!("../../web/index.html");

const DEFAULT_CONFIG: &str = r##"# tongue configuration
port = 7878
scale = 2               # 1 art pixel = scale×scale screen pixels (fractional ok, e.g. 1.5)
origin = [1750, 880]    # screen / OBS canvas coordinates of the character's mouth
color = "#a7547e"
"##;

#[derive(Debug, Deserialize)]
#[serde(default)]
struct Config {
    port: u16,
    scale: f64,
    origin: [i32; 2],
    color: String,
}

impl Default for Config {
    fn default() -> Self {
        // Keep in sync with DEFAULT_CONFIG. (Not parsed from it: with
        // `#[serde(default)]` that would recurse into `default()` forever.)
        Self {
            port: 7878,
            scale: 2.0,
            origin: [1750, 880],
            color: "#a7547e".into(),
        }
    }
}

/// What is pushed to the page, serialized as JSON.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct State {
    /// Cursor position; `None` until the first `SetCursor` arrives.
    x: Option<i32>,
    y: Option<i32>,
    ox: i32,
    oy: i32,
    visible: bool,
    scale: f64,
    color: String,
}

fn config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .expect("neither XDG_CONFIG_HOME nor HOME is set");
    base.join("tongue").join("config.toml")
}

/// Loads the config, writing the default file first if it doesn't exist.
fn load_config() -> Config {
    let path = config_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => match toml::from_str(&text) {
            Ok(cfg) => cfg,
            Err(e) => {
                eprintln!("tongue: invalid {}: {e}; using defaults", path.display());
                Config::default()
            }
        },
        Err(_) => {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            match std::fs::write(&path, DEFAULT_CONFIG) {
                Ok(()) => eprintln!("tongue: wrote default config to {}", path.display()),
                Err(e) => eprintln!("tongue: could not write {}: {e}", path.display()),
            }
            Config::default()
        }
    }
}

struct Daemon {
    tx: watch::Sender<State>,
}

#[interface(name = "dev.tongue.Daemon")]
impl Daemon {
    /// Takes doubles because KWin's QML `DBusCall` marshals JS numbers as `d`.
    #[zbus(name = "SetCursor")]
    fn set_cursor(&self, x: f64, y: f64) {
        let (x, y) = (Some(x.round() as i32), Some(y.round() as i32));
        self.tx.send_if_modified(|s| {
            let changed = s.x != x || s.y != y;
            s.x = x;
            s.y = y;
            changed
        });
    }

    #[zbus(name = "Toggle")]
    fn toggle(&self) {
        self.tx.send_modify(|s| s.visible = !s.visible);
    }

    #[zbus(name = "Calibrate")]
    fn calibrate(&self) {
        eprintln!("tongue: calibrate (not implemented yet)");
    }
}

async fn index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

async fn ws_upgrade(
    ws: WebSocketUpgrade,
    AxumState(rx): AxumState<watch::Receiver<State>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| ws_client(socket, rx))
}

async fn ws_client(mut socket: WebSocket, mut rx: watch::Receiver<State>) {
    // Send the current state immediately, then one message per change.
    rx.mark_changed();
    loop {
        tokio::select! {
            changed = rx.changed() => {
                if changed.is_err() {
                    return;
                }
                let json = serde_json::to_string(&*rx.borrow_and_update())
                    .expect("State serializes");
                if socket.send(Message::Text(json.into())).await.is_err() {
                    return;
                }
            }
            msg = socket.recv() => match msg {
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                Some(Ok(_)) => {} // ignore anything the page sends
            },
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = load_config();
    let scale = if cfg.scale > 0.0 { cfg.scale } else { 1.0 };

    let (tx, rx) = watch::channel(State {
        x: None,
        y: None,
        ox: cfg.origin[0],
        oy: cfg.origin[1],
        visible: true,
        scale,
        color: cfg.color,
    });

    let _dbus = connection::Builder::session()?
        .name("dev.tongue.Daemon")?
        .serve_at("/dev/tongue", Daemon { tx })?
        .build()
        .await?;

    let app = Router::new()
        .route("/", get(index))
        .route("/ws", get(ws_upgrade))
        .with_state(rx);

    let addr = SocketAddr::from(([127, 0, 0, 1], cfg.port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!("tongue: D-Bus dev.tongue.Daemon /dev/tongue, page at http://{addr}/ (Ctrl+C to quit)");

    // Exit on Ctrl+C right away (open WebSockets would delay a graceful shutdown).
    tokio::select! {
        r = axum::serve(listener, app) => r?,
        _ = tokio::signal::ctrl_c() => {}
    }
    Ok(())
}
