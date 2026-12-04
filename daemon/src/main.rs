//! `tongue` daemon.
//!
//! KWin script --D-Bus--> this daemon --WebSocket--> OBS Browser Source (web/index.html).
//!
//! State lives in a `tokio::sync::watch` channel: D-Bus calls and config reloads update
//! it, and every WebSocket client is woken only when it changes. `watch` keeps just the
//! latest value, so a slow client skips stale positions instead of queueing them.

mod config;
mod cursor;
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
  tongue window          show the class, title and cursor state of a window
  tongue debug-cursor    print every XWayland cursor change (to check a game)
  tongue help            show this help";

/// What is pushed to the page, serialized as JSON.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct State {
    /// Cursor position in OBS canvas coordinates; `None` until the first `SetCursor`.
    x: Option<i32>,
    y: Option<i32>,
    ox: i32,
    oy: i32,
    /// Whether the tongue is shown: toggled on (`user_visible`) and not auto-hidden.
    visible: bool,
    scale: f64,
    color: String,
    shading: bool,
    shade_color: String,
    shade_width: u32,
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
    /// Show/hide toggle (Meta+Ctrl+L).
    #[serde(skip)]
    user_visible: bool,
    /// `auto_hide_windows` from the config.
    #[serde(skip)]
    auto_hide: Vec<String>,
    /// Focused window (class, title), as reported by the KWin script.
    #[serde(skip)]
    window: (String, String),
    /// `dynamic_windows` from the config.
    #[serde(skip)]
    dynamic: Vec<String>,
    /// Whether the (XWayland) cursor is visible; used for `dynamic_windows`.
    #[serde(skip)]
    cursor_visible: bool,
    /// The tongue is hidden because of the focused window.
    #[serde(skip)]
    auto_hidden: bool,
    /// Global cursor position before `monitor_offset`.
    #[serde(skip)]
    raw_cursor: Option<[i32; 2]>,
    /// Center of the focused window's content area, in global coordinates.
    #[serde(skip)]
    win_center: Option<[i32; 2]>,
    /// The focused window matches `dynamic_windows`.
    #[serde(skip)]
    in_dynamic: bool,
    /// The cursor is pinned at the window center: games that capture the mouse
    /// (Minecraft on XWayland) lock it there.
    #[serde(skip)]
    cursor_centered: bool,
}

/// How close (px) to the window center counts as "pinned at the center".
const CENTER_TOLERANCE: i32 = 2;

/// True if any pattern is part of the window class or title (ignoring case).
fn window_matches(patterns: &[String], class: &str, title: &str) -> bool {
    let (class, title) = (class.to_lowercase(), title.to_lowercase());
    patterns.iter().map(|p| p.trim().to_lowercase()).any(|p| {
        !p.is_empty() && (class.contains(&p) || title.contains(&p))
    })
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
            shading: false,
            shade_color: String::new(),
            shade_width: 1,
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
            user_visible: true,
            auto_hide: Vec::new(),
            window: (String::new(), String::new()),
            dynamic: Vec::new(),
            cursor_visible: true,
            auto_hidden: false,
            raw_cursor: None,
            win_center: None,
            in_dynamic: false,
            cursor_centered: false,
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
        self.shading = cfg.shading;
        self.shade_color.clone_from(&cfg.shade_color);
        self.shade_width = cfg.shade_width.min(4);
        self.style = cfg.style;
        self.max_length = cfg.max_length;
        self.hide_when_near = cfg.hide_when_near;
        self.animation_ms = cfg.animation_ms;
        self.lag_ms = cfg.lag_ms;
        self.wobble = cfg.wobble;
        self.wobble_strength = cfg.wobble_strength.clamp(0.0, 1.0);
        self.smooth = cfg.smooth.clamp(0.0, 1.0);
        self.monitor_offset = cfg.monitor_offset;
        self.auto_hide.clone_from(&cfg.auto_hide_windows);
        self.dynamic.clone_from(&cfg.dynamic_windows);
        self.recompute_origin();
        self.recompute_visible();
        *self != before
    }

    fn update_centered(&mut self) {
        self.cursor_centered = self.in_dynamic
            && match (self.raw_cursor, self.win_center) {
                (Some([x, y]), Some([cx, cy])) => {
                    (x - cx).abs() <= CENTER_TOLERANCE && (y - cy).abs() <= CENTER_TOLERANCE
                }
                _ => false,
            };
    }

    fn recompute_visible(&mut self) {
        let always = window_matches(&self.auto_hide, &self.window.0, &self.window.1);
        self.in_dynamic = window_matches(&self.dynamic, &self.window.0, &self.window.1);
        self.update_centered();
        let captured = !self.cursor_visible || self.cursor_centered;
        let auto = always || (self.in_dynamic && captured);
        if auto != self.auto_hidden {
            self.auto_hidden = auto;
            match (auto, always) {
                (true, true) => eprintln!("tongue: auto-hidden (focused window \"{}\")", self.window.0),
                (true, false) => eprintln!(
                    "tongue: auto-hidden (\"{}\" captured the mouse: {})",
                    self.window.0,
                    if self.cursor_centered { "cursor pinned at the window center" } else { "cursor hidden" }
                ),
                (false, _) => eprintln!("tongue: auto-hide over"),
            }
        }
        self.visible = self.user_visible && !self.auto_hidden;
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
        hide_cursor: cfg.obs.hide_cursor,
        cursor_sources: cfg.obs.cursor_sources.clone(),
    }
}

/// Tells the OBS task whether the tongue is shown (it hides the cursor meanwhile).
fn publish_shown(tx: &watch::Sender<State>, shown_tx: &watch::Sender<bool>) {
    let shown = tx.borrow().visible;
    shown_tx.send_if_modified(|v| {
        let changed = *v != shown;
        *v = shown;
        changed
    });
}

struct Daemon {
    tx: watch::Sender<State>,
    shown_tx: watch::Sender<bool>,
}

#[interface(name = "dev.tongue.Daemon")]
impl Daemon {
    /// Global cursor position. Takes doubles because KWin's QML `DBusCall` marshals
    /// JS numbers as `d`.
    #[zbus(name = "SetCursor")]
    fn set_cursor(&self, x: f64, y: f64) {
        let (rx, ry) = (x.round() as i32, y.round() as i32);
        self.tx.send_if_modified(|s| {
            let x = Some(rx - s.monitor_offset[0]);
            let y = Some(ry - s.monitor_offset[1]);
            let mut changed = s.x != x || s.y != y;
            s.x = x;
            s.y = y;
            s.raw_cursor = Some([rx, ry]);
            if s.in_dynamic {
                let (was, before) = (s.cursor_centered, s.visible);
                s.update_centered();
                if s.cursor_centered != was {
                    s.recompute_visible();
                    changed |= s.visible != before;
                }
            }
            changed
        });
        publish_shown(&self.tx, &self.shown_tx);
    }

    /// Content area of the focused window (sent by the KWin script).
    #[zbus(name = "SetWindowGeometry")]
    fn set_window_geometry(&self, x: f64, y: f64, w: f64, h: f64) {
        self.tx.send_if_modified(|s| {
            let before = s.visible;
            // Games center the cursor with integer window coordinates (floor of w/2).
            s.win_center = (w > 0.0 && h > 0.0)
                .then(|| [(x + (w / 2.0).floor()).round() as i32, (y + (h / 2.0).floor()).round() as i32]);
            s.recompute_visible();
            s.visible != before
        });
        publish_shown(&self.tx, &self.shown_tx);
    }

    #[zbus(name = "Toggle")]
    fn toggle(&self) {
        self.tx.send_modify(|s| {
            s.user_visible = !s.user_visible;
            s.recompute_visible();
        });
        let s = self.tx.borrow();
        match (s.user_visible, s.auto_hidden) {
            (true, true) => eprintln!("tongue: on, but auto-hidden in this window"),
            (true, false) => eprintln!("tongue: shown"),
            (false, _) => eprintln!("tongue: hidden"),
        }
        drop(s);
        publish_shown(&self.tx, &self.shown_tx);
    }

    /// The focused window changed (sent by the KWin script).
    #[zbus(name = "SetActiveWindow")]
    fn set_active_window(&self, class: String, title: String) {
        self.tx.send_if_modified(|s| {
            let before = s.visible;
            s.window = (class, title);
            s.recompute_visible();
            s.visible != before
        });
        publish_shown(&self.tx, &self.shown_tx);
    }

    /// The focused window (class, title), for `tongue window`.
    #[zbus(name = "ActiveWindow")]
    fn active_window(&self) -> (String, String) {
        self.tx.borrow().window.clone()
    }

    /// Whether the cursor looks free right now (used by `dynamic_windows`): false if the
    /// XWayland cursor is hidden or the cursor is pinned at the window center.
    #[zbus(name = "CursorVisible")]
    fn cursor_visible(&self) -> bool {
        let s = self.tx.borrow();
        let centered = match (s.raw_cursor, s.win_center) {
            (Some([x, y]), Some([cx, cy])) => (x - cx).abs() <= CENTER_TOLERANCE && (y - cy).abs() <= CENTER_TOLERANCE,
            _ => false,
        };
        s.cursor_visible && !centered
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
async fn watch_config(
    tx: watch::Sender<State>,
    obs_tx: watch::Sender<obs::ObsConn>,
    shown_tx: watch::Sender<bool>,
    port: u16,
) {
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
                publish_shown(&tx, &shown_tx);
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

/// Asks KWin for the focused window right now (the KWin script only reports changes,
/// so after a daemon restart we wouldn't know it). Runs a one-shot KWin script that
/// calls our `SetActiveWindow`, the same way kdotool talks to KWin.
async fn sync_active_window(conn: zbus::Connection) {
    const NAME: &str = "tongue-sync";
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    // Unique file name: KWin caches scripts by path for the whole session.
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let path = dir.join(format!("tongue-sync-{}-{nanos}.js", std::process::id()));
    let script = r#"const w = workspace.activeWindow;
callDBus("dev.tongue.Daemon", "/dev/tongue", "dev.tongue.Daemon", "SetActiveWindow",
         w ? String(w.resourceClass) : "", w ? String(w.caption) : "");
"#;
    if std::fs::write(&path, script).is_err() {
        return;
    }
    let result: zbus::Result<()> = async {
        let scripting = |m: &'static str| (Some("org.kde.KWin"), "/Scripting", Some("org.kde.kwin.Scripting"), m);
        let (d, p, i, m) = scripting("unloadScript");
        let _ = conn.call_method(d, p, i, m, &(NAME,)).await;
        let (d, p, i, m) = scripting("loadScript");
        let id: i32 = conn
            .call_method(d, p, i, m, &(path.to_string_lossy().as_ref(), NAME))
            .await?
            .body()
            .deserialize()?;
        let obj = format!("/Scripting/Script{id}");
        conn.call_method(Some("org.kde.KWin"), obj.as_str(), Some("org.kde.kwin.Script"), "run", &())
            .await?;
        tokio::time::sleep(Duration::from_millis(500)).await;
        let (d, p, i, m) = scripting("unloadScript");
        conn.call_method(d, p, i, m, &(NAME,)).await?;
        Ok(())
    }
    .await;
    let _ = std::fs::remove_file(&path);
    if let Err(e) = result {
        eprintln!("tongue: could not ask KWin for the focused window ({e}); it's known after the next focus change");
    }
}

async fn run_daemon() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = config::load_or_create();
    let (tx, rx) = watch::channel(State::new(&cfg));
    let (shown_tx, shown_rx) = watch::channel(tx.borrow().visible);

    let dbus = connection::Builder::session()?
        .serve_at("/dev/tongue", Daemon { tx: tx.clone(), shown_tx: shown_tx.clone() })?
        .build()
        .await?;
    // Exclusive, no queueing, no takeover: a second daemon must not silently steal the
    // cursor from (or wait behind) the running one.
    let reply = dbus
        .request_name_with_flags("dev.tongue.Daemon", zbus::fdo::RequestNameFlags::DoNotQueue.into())
        .await;
    if !matches!(reply, Ok(zbus::fdo::RequestNameReply::PrimaryOwner)) {
        return Err("another tongue daemon is already running (it owns dev.tongue.Daemon)".into());
    }
    tokio::spawn(sync_active_window(dbus.clone()));

    // Cursor visibility for `dynamic_windows` (XWayland).
    let (cur_tx, cur_shown_tx) = (tx.clone(), shown_tx.clone());
    let watched = cursor::watch(move |visible| {
        cur_tx.send_if_modified(|s| {
            let before = s.visible;
            s.cursor_visible = visible;
            s.recompute_visible();
            s.visible != before
        });
        publish_shown(&cur_tx, &cur_shown_tx);
    });
    if let Err(e) = watched {
        eprintln!("tongue: {e}; dynamic_windows will behave like normal windows");
    }

    let (obs_tx, obs_rx) = watch::channel(obs_conn(&cfg));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let obs_task = tokio::spawn(obs::run(obs_rx, shown_rx, shutdown_rx, tx.clone()));
    tokio::spawn(watch_config(tx, obs_tx, shown_tx, cfg.port));

    let app = Router::new()
        .route("/", get(index))
        .route("/ws", get(ws_upgrade))
        .with_state(rx);

    let addr = SocketAddr::from(([127, 0, 0, 1], cfg.port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!("tongue: D-Bus dev.tongue.Daemon /dev/tongue, page at http://{addr}/ (Ctrl+C to quit)");

    // Stop on Ctrl+C or SIGTERM (systemd). Don't wait for open WebSockets, but give the
    // OBS task a moment to put the cursor back.
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let result = tokio::select! {
        r = axum::serve(listener, app) => r.map_err(Into::into),
        _ = tokio::signal::ctrl_c() => Ok(()),
        _ = term.recv() => Ok(()),
    };
    let _ = shutdown_tx.send(true);
    if tokio::time::timeout(Duration::from_secs(2), obs_task).await.is_err() {
        eprintln!("tongue: obs: no time to put the cursor back");
    }
    eprintln!("tongue: stopped");
    result
}

async fn cli_window() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write;
    println!("Click the window you want (e.g. the game) within 5 seconds...");
    for i in (1..=5).rev() {
        print!("{i} ");
        std::io::stdout().flush()?;
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    println!();
    let conn = zbus::Connection::session().await?;
    let reply = conn
        .call_method(Some("dev.tongue.Daemon"), "/dev/tongue", Some("dev.tongue.Daemon"), "ActiveWindow", &())
        .await
        .map_err(|e| format!("cannot ask the daemon (is it running?): {e}"))?;
    let (class, title): (String, String) = reply.body().deserialize()?;
    if class.is_empty() && title.is_empty() {
        println!("No window info yet. Is the KWin script installed and enabled?");
        return Ok(());
    }
    let cursor: bool = conn
        .call_method(Some("dev.tongue.Daemon"), "/dev/tongue", Some("dev.tongue.Daemon"), "CursorVisible", &())
        .await?
        .body()
        .deserialize()?;
    println!("class:  {class}");
    println!("title:  {title}");
    println!("cursor: {}", if cursor { "free" } else { "captured by the game (hidden or pinned at the window center)" });
    println!();
    let name = if class.is_empty() { title.to_lowercase() } else { class.to_lowercase() };
    println!("To always hide the tongue in this window, add part of the class or title:");
    println!("  auto_hide_windows = [\"{name}\"]");
    println!("To hide it only while this window hides the cursor (e.g. Minecraft gameplay):");
    println!("  dynamic_windows = [\"{name}\"]");
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => run_daemon().await,
        Some("origin") => cli_origin(&args[1..]).map_err(Into::into),
        Some("window") => cli_window().await,
        Some("debug-cursor") => cursor::debug().map_err(Into::into),
        Some("help" | "-h" | "--help") => {
            println!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(format!("unknown command: {other}\n{USAGE}").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::window_matches;

    fn pats(p: &[&str]) -> Vec<String> {
        p.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn matches_class_or_title_ignoring_case_and_parts() {
        let p = pats(&["minecraft", " Hytale "]);
        assert!(window_matches(&p, "Minecraft* 1.21.4", ""));
        assert!(window_matches(&p, "java", "Minecraft 1.21.4 - Singleplayer"));
        assert!(window_matches(&p, "hytale", "Hytale"));
        assert!(!window_matches(&p, "org.kde.konsole", "~ : zsh"));
    }

    /// Minecraft on XWayland pins the cursor at the window center while playing.
    #[test]
    fn dynamic_window_hides_while_cursor_pinned_at_center() {
        let cfg = crate::config::Config { dynamic_windows: pats(&["minecraft"]), ..Default::default() };
        let mut s = crate::State::new(&cfg);
        // Window content area 100,50 854x480 → center 527,290.
        s.window = ("Minecraft* 26.3".into(), "Minecraft* 26.3 - Singleplayer".into());
        s.win_center = Some([100 + 427, 50 + 240]);
        s.raw_cursor = Some([300, 200]);
        s.recompute_visible();
        assert!(s.visible, "inventory: cursor free → tongue shown");

        s.raw_cursor = Some([528, 289]); // within tolerance
        s.recompute_visible();
        assert!(!s.visible, "gameplay: pinned at center → hidden");

        s.window = ("org.kde.konsole".into(), "zsh".into());
        s.recompute_visible();
        assert!(s.visible, "other window: never hidden by dynamic_windows");
    }

    #[test]
    fn empty_patterns_never_match() {
        assert!(!window_matches(&pats(&[]), "minecraft", "Minecraft"));
        assert!(!window_matches(&pats(&["", "  "]), "minecraft", "Minecraft"));
    }
}
