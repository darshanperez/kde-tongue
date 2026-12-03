//! `tongue` daemon.
//!
//! KWin script --D-Bus--> this daemon --WebSocket--> OBS Browser Source (web/index.html).
//!
//! State lives in a `tokio::sync::watch` channel: D-Bus calls and config reloads update
//! it, and every WebSocket client is woken only when it changes. `watch` keeps just the
//! latest value, so a slow client skips stale positions instead of queueing them.

mod config;
mod obs;

use std::{net::SocketAddr, time::Duration};

use axum::{
    Router,
    extract::{
        State as AxumState, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    response::{Html, IntoResponse},
    routing::get,
};
use notify::{EventKind, RecursiveMode, Watcher};
use serde::Serialize;
use tokio::sync::{mpsc, watch};
use zbus::{connection, interface};

use config::{Config, Style};

const INDEX_HTML: &str = include_str!("../../web/index.html");

const USAGE: &str = "\
usage:
  tongue                 run the daemon
  tongue origin <x> <y>  set the origin in the config file (a running daemon picks it up)
  tongue help            show this help";

/// What is pushed to the page, serialized as JSON.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct State {
    /// Cursor position in OBS canvas coordinates; `None` until the first `SetCursor`.
    x: Option<i32>,
    y: Option<i32>,
    ox: i32,
    oy: i32,
    visible: bool,
    scale: f64,
    color: String,
    style: Style,
    max_length: u32,
    hide_when_near: u32,
    animation_ms: u32,
    lag_ms: u32,
    wobble: bool,
    wobble_strength: f64,
    smooth: f64,
    #[serde(skip)]
    monitor_offset: [i32; 2],
    /// `origin` from the config (used unless OBS provides one).
    #[serde(skip)]
    cfg_origin: [i32; 2],
    /// `[obs] mouth`, in the character source's own pixels.
    #[serde(skip)]
    obs_mouth: [i32; 2],
    /// Character source transform from obs-websocket, when connected and found.
    #[serde(skip)]
    obs_item: Option<obs::ItemTransform>,
}

impl State {
    fn new(cfg: &Config) -> Self {
        let mut s = State {
            x: None,
            y: None,
            ox: 0,
            oy: 0,
            visible: true,
            scale: 1.0,
            color: String::new(),
            style: Style::Default,
            max_length: 0,
            hide_when_near: 0,
            animation_ms: 0,
            lag_ms: 0,
            wobble: false,
            wobble_strength: 0.5,
            smooth: 1.0,
            monitor_offset: [0, 0],
            cfg_origin: [0, 0],
            obs_mouth: [0, 0],
            obs_item: None,
        };
        s.apply(cfg);
        s
    }

    /// Copies the config into the state. Returns whether anything changed.
    fn apply(&mut self, cfg: &Config) -> bool {
        let before = self.clone();
        self.cfg_origin = cfg.origin;
        self.obs_mouth = cfg.obs.mouth;
        self.scale = if cfg.scale > 0.0 { cfg.scale } else { 1.0 };
        self.color.clone_from(&cfg.color);
        self.style = cfg.style;
        self.max_length = cfg.max_length;
        self.hide_when_near = cfg.hide_when_near;
        self.animation_ms = cfg.animation_ms;
        self.lag_ms = cfg.lag_ms;
        self.wobble = cfg.wobble;
        self.wobble_strength = cfg.wobble_strength.clamp(0.0, 1.0);
        self.smooth = cfg.smooth.clamp(0.0, 1.0);
        self.monitor_offset = cfg.monitor_offset;
        self.recompute_origin();
        *self != before
    }

    /// The origin is the mouth mapped through the OBS transform when available,
    /// otherwise the config origin.
    fn recompute_origin(&mut self) {
        [self.ox, self.oy] = match &self.obs_item {
            Some(t) => {
                let [x, y] = t.to_canvas([f64::from(self.obs_mouth[0]), f64::from(self.obs_mouth[1])]);
                [x.round() as i32, y.round() as i32]
            }
            None => self.cfg_origin,
        };
    }
}

fn obs_conn(cfg: &Config) -> obs::ObsConn {
    obs::ObsConn {
        enabled: cfg.obs.enabled,
        url: cfg.obs.url.clone(),
        password: cfg.obs.password.clone(),
        source: cfg.obs.source.clone(),
    }
}

struct Daemon {
    tx: watch::Sender<State>,
}

#[interface(name = "dev.tongue.Daemon")]
impl Daemon {
    /// Global cursor position. Takes doubles because KWin's QML `DBusCall` marshals
    /// JS numbers as `d`.
    #[zbus(name = "SetCursor")]
    fn set_cursor(&self, x: f64, y: f64) {
        self.tx.send_if_modified(|s| {
            let x = Some(x.round() as i32 - s.monitor_offset[0]);
            let y = Some(y.round() as i32 - s.monitor_offset[1]);
            let changed = s.x != x || s.y != y;
            s.x = x;
            s.y = y;
            changed
        });
    }

    #[zbus(name = "Toggle")]
    fn toggle(&self) {
        self.tx.send_modify(|s| s.visible = !s.visible);
        eprintln!("tongue: {}", if self.tx.borrow().visible { "shown" } else { "hidden" });
    }

    /// Sets the origin to the current cursor position and saves it to the config.
    /// When following an OBS source, saves the mouth in the source's pixels instead.
    #[zbus(name = "Calibrate")]
    fn calibrate(&self) {
        let (Some(x), Some(y), item) = ({
            let s = self.tx.borrow();
            (s.x, s.y, s.obs_item.clone())
        }) else {
            eprintln!("tongue: calibrate ignored, no cursor position yet");
            return;
        };
        if let Some(mouth) = item.and_then(|t| t.to_source([f64::from(x), f64::from(y)])) {
            let [mx, my] = mouth.map(|v| v.round() as i32);
            self.tx.send_modify(|s| {
                s.obs_mouth = [mx, my];
                s.recompute_origin();
            });
            match config::save_mouth(mx, my) {
                Ok(()) => eprintln!("tongue: obs mouth set to [{mx}, {my}] (source pixels)"),
                Err(e) => eprintln!("tongue: obs mouth set to [{mx}, {my}] but not saved: {e}"),
            }
            return;
        }
        self.tx.send_modify(|s| {
            s.cfg_origin = [x, y];
            s.recompute_origin();
        });
        match config::save_origin(x, y) {
            Ok(()) => eprintln!("tongue: origin set to [{x}, {y}]"),
            Err(e) => eprintln!("tongue: origin set to [{x}, {y}] but not saved: {e}"),
        }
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

/// Reloads the config whenever the file changes (inotify, no polling).
async fn watch_config(tx: watch::Sender<State>, obs_tx: watch::Sender<obs::ObsConn>, port: u16) {
    let path = config::path();
    let Some(dir) = path.parent().map(|d| d.to_path_buf()) else { return };
    let _ = std::fs::create_dir_all(&dir);

    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
    let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            // Our own reads produce Access events; ignore them to avoid a loop.
            let relevant = !matches!(ev.kind, EventKind::Access(_))
                && ev.paths.iter().any(|p| p.file_name() == Some("config.toml".as_ref()));
            if relevant {
                let _ = ev_tx.send(());
            }
        }
    });
    // Watch the directory, not the file: editors often save by replacing the file.
    let mut watcher = match watcher {
        Ok(w) => w,
        Err(e) => return eprintln!("tongue: config live reload disabled: {e}"),
    };
    if let Err(e) = watcher.watch(&dir, RecursiveMode::NonRecursive) {
        return eprintln!("tongue: config live reload disabled: {e}");
    }

    while ev_rx.recv().await.is_some() {
        // Editors emit several events per save; wait for them to settle.
        tokio::time::sleep(Duration::from_millis(100)).await;
        while ev_rx.try_recv().is_ok() {}

        match config::read() {
            Ok(Some(cfg)) => {
                if cfg.port != port {
                    eprintln!("tongue: port change needs a restart");
                }
                let conn = obs_conn(&cfg);
                obs_tx.send_if_modified(|c| {
                    let changed = *c != conn;
                    *c = conn;
                    changed
                });
                if tx.send_if_modified(|s| s.apply(&cfg)) {
                    eprintln!("tongue: config reloaded");
                }
            }
            Ok(None) => {}
            Err(e) => eprintln!("tongue: {e}; keeping previous config"),
        }
    }
}

fn cli_origin(args: &[String]) -> Result<(), String> {
    let [x, y] = args else { return Err(USAGE.into()) };
    let x: i32 = x.parse().map_err(|_| format!("invalid x: {x}"))?;
    let y: i32 = y.parse().map_err(|_| format!("invalid y: {y}"))?;
    config::save_origin(x, y)?;
    println!("origin set to [{x}, {y}] in {}", config::path().display());
    Ok(())
}

async fn run_daemon() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = config::load_or_create();
    let (tx, rx) = watch::channel(State::new(&cfg));

    let _dbus = connection::Builder::session()?
        .name("dev.tongue.Daemon")?
        .serve_at("/dev/tongue", Daemon { tx: tx.clone() })?
        .build()
        .await?;

    let (obs_tx, obs_rx) = watch::channel(obs_conn(&cfg));
    tokio::spawn(obs::run(obs_rx, tx.clone()));
    tokio::spawn(watch_config(tx, obs_tx, cfg.port));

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

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => run_daemon().await,
        Some("origin") => cli_origin(&args[1..]).map_err(Into::into),
        Some("help" | "-h" | "--help") => {
            println!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(format!("unknown command: {other}\n{USAGE}").into()),
    }
}
