# kde-tongue

A pixel-art tongue that points at the mouse cursor, as an OBS source (see `CLAUDE.md`).

Tested on: KWin/Plasma 6.8.3 (Wayland), OBS 33.0.3 (native), Rust 1.100.

```sh
git clone git@github.com:darshanperez/kde-tongue.git
cd kde-tongue
```

License: GPL-3.0 (see `LICENSE`).

> Note, this repository contains code and text generated with the help of AI

## Phase 0 — Proof of concept

### 1. Build and run the daemon

```sh
cd daemon
cargo build --release
./target/release/tongue      # prints "x, y" for every position received
```

It exposes on the session bus: service `dev.tongue.Daemon`, object `/dev/tongue`,
methods `SetCursor(dd)`, `Toggle()`, `Calibrate()`.

Manual test:

```sh
busctl --user call dev.tongue.Daemon /dev/tongue dev.tongue.Daemon SetCursor dd 100 200
```

### 2. Install and enable the KWin script

```sh
kpackagetool6 --type=KWin/Script -i kwin-script/     # install (or -u to upgrade)
kwriteconfig6 --file kwinrc --group Plugins --key tongueEnabled true
qdbus6 org.kde.KWin /KWin reconfigure
```

It can also be enabled in *System Settings → Window Management → KWin Scripts*.

To reload it after editing the script:

```sh
kpackagetool6 --type=KWin/Script -u kwin-script/
kwriteconfig6 --file kwinrc --group Plugins --key tongueEnabled false && qdbus6 org.kde.KWin /KWin reconfigure
kwriteconfig6 --file kwinrc --group Plugins --key tongueEnabled true  && qdbus6 org.kde.KWin /KWin reconfigure
```

Uninstall: `kpackagetool6 --type=KWin/Script -r tongue`.

Script errors: `journalctl --user -f | grep -i -E 'kwin|qml'`.

### How the rate limiting works

The script is QML (`contents/ui/main.qml`). On every `cursorPosChanged` it starts a
16 ms `Timer` **only if it is not already running**; when it fires it reads
`Workspace.cursorPos` (the latest position) and calls `SetCursor` if it changed.
Result: ≤ ~60 calls/s while the mouse moves, the final position is always sent,
and with the mouse idle there are no timers and no messages.

## Phase 1 — MVP (tongue in OBS)

### 1. Run the daemon

```sh
cd daemon
cargo build --release
./target/release/tongue
```

It serves the page at `http://127.0.0.1:7878/` and pushes state over the
WebSocket `ws://127.0.0.1:7878/ws`. `web/index.html` is embedded into the binary at
compile time, so **rebuild after editing it**.

### 2. Configuration — `~/.config/tongue/config.toml`

Created with defaults on first run:

```toml
port = 7878
scale = 3               # size of one tongue pixel, in screen pixels (fractional ok)
origin = [1750, 880]    # screen / OBS canvas coordinates of the character's mouth
color = "#a7547e"
```

Restart the daemon after editing it (hot reload comes in Phase 2).

**Finding `origin`:** the OBS canvas (1920×1080) maps 1:1 to the screen, so the origin
is the mouth's position in OBS canvas pixels. In OBS, right-click the Veadotube source →
*Transform → Edit Transform* and read *Position* (top-left corner, if the alignment is
top-left). Then `origin = position + mouth position inside the 256×256 art × 2`.
`scale` is purely a style choice: bigger = chunkier pixels and a thicker tongue
(the brush is always 5×5 tongue pixels).

### 3. Add the Browser Source in OBS

1. In the scene: **+ → Browser**, name it `tongue`.
2. URL: `http://127.0.0.1:7878/`, Width `1920`, Height `1080`.
3. Untick *Control audio via OBS*; leave *Custom CSS* empty or as default
   (the page already has a transparent background).
4. Tick *Shutdown source when not visible* and *Refresh browser when scene becomes active*.
5. Position `0, 0`, no scaling (fills the 1920×1080 canvas).
6. In the source list, drag `tongue` **below** the Veadotube source so the tongue
   comes out from behind the mouth.

The page reconnects on its own if the daemon restarts.

### D-Bus API

| Method | Effect |
|---|---|
| `SetCursor(dd)` | cursor position (screen pixels) |
| `Toggle()` | show / hide the tongue |
| `Calibrate()` | not implemented yet (Phase 2) |

```sh
busctl --user call dev.tongue.Daemon /dev/tongue dev.tongue.Daemon Toggle
```
