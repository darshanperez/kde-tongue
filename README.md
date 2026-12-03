# kde-tongue

A pixel-art tongue that points at the mouse cursor, as an OBS source (see `CLAUDE.md`).

Tested on: KWin/Plasma 6.8.3 (Wayland), OBS 33.0.3 (native), Rust 1.100.

```sh
git clone git@github.com:darshanperez/kde-tongue.git
cd kde-tongue
```

License: GPL-3.0 (see `LICENSE`).

> Note, this repository contains code and text generated with the help of AI

## How it works

```
KWin script ──D-Bus──▶ tongue daemon (Rust) ──WebSocket──▶ OBS Browser Source
(cursor + shortcuts)    config + origin                    draws the tongue
```

On Wayland only KWin knows the global cursor position, so a KWin script sends it to
the daemon (≤ ~60 calls/s while moving, nothing when idle). The daemon pushes the
state to a transparent page that OBS shows as a Browser Source. Nothing is redrawn
while the mouse is still.

## Setup

### 1. Build and run the daemon

```sh
cd daemon
cargo build --release
./target/release/tongue
```

It serves the page at `http://127.0.0.1:7878/`. `web/index.html` is embedded into
the binary at compile time, so **rebuild after editing it**.

### 2. Install and enable the KWin script

```sh
kpackagetool6 --type=KWin/Script -i kwin-script/
kwriteconfig6 --file kwinrc --group Plugins --key tongueEnabled true
qdbus6 org.kde.KWin /KWin reconfigure
```

It can also be enabled in *System Settings → Window Management → KWin Scripts*.

### 3. Add the Browser Source in OBS

1. In the scene: **+ → Browser**, name it `tongue`.
2. URL: `http://127.0.0.1:7878/`, Width `1920`, Height `1080`.
3. Untick *Control audio via OBS*; leave *Custom CSS* as default
   (the page already has a transparent background).
4. Tick *Shutdown source when not visible* and *Refresh browser when scene becomes active*.
5. Position `0, 0`, no scaling (fills the 1920×1080 canvas).
6. In the source list, drag `tongue` **below** the Veadotube source so the tongue
   comes out from behind the mouth.

The page reconnects on its own if the daemon restarts.

### 4. Set the origin (the mouth)

The OBS canvas (1920×1080) maps 1:1 to the screen, so the origin is the mouth's
position in canvas pixels. Easiest way:

1. In OBS, right-click the preview → *Fullscreen Projector (Preview)* → your
   1920×1080 monitor. Now the screen shows the canvas at 1:1.
2. Hover the mouse over the character's mouth and press **`Meta+Ctrl+O`**.
3. Close the projector (`Esc`). The origin is saved to the config.

Or set it by hand: `tongue origin <x> <y>`, or edit `origin` in the config.

## Shortcuts

| Shortcut | Action |
|---|---|
| `Meta+Ctrl+L` | show / hide the tongue |
| `Meta+Ctrl+O` | set the origin to the current cursor position (saved) |

Rebind them in *System Settings → Keyboard → Shortcuts → KWin* ("Tongue: …").

## Configuration — `~/.config/tongue/config.toml`

Created with defaults on first run. **Changes apply live** (except `port`).

```toml
port = 7878             # needs a restart
scale = 3               # size of one tongue pixel, in screen pixels (fractional ok)
origin = [1750, 880]    # screen / OBS canvas coordinates of the character's mouth
color = "#a7547e"
style = "default"       # tongue shape: "default" (curved) or "linear" (straight)
max_length = 0          # max tongue length in tongue pixels (0 = unlimited)
hide_when_near = 6      # hide when the cursor is within N tongue pixels of the origin
monitor_offset = [0, 0] # top-left of the recorded monitor in global coordinates
```

- `scale` is purely a style choice: bigger = chunkier pixels and a thicker tongue
  (the brush is always 5×5 tongue pixels).
- `style`: `"default"` is a smooth S curve (one cubic Bézier) that dips below the
  mouth and arches over the cursor; `"linear"` is a straight line. An unknown value is
  rejected and the previous style is kept.
- `max_length` is measured along the tongue, so with the curve it cuts the path itself.
- `monitor_offset`: with several monitors the cursor position is global. Set this to
  the recorded monitor's top-left corner (as in *System Settings → Display*).

## Command line

```sh
tongue                  # run the daemon
tongue origin <x> <y>   # set the origin in the config (a running daemon picks it up)
tongue help
```

## D-Bus API

Service `dev.tongue.Daemon`, object `/dev/tongue`, interface `dev.tongue.Daemon`:

| Method | Effect |
|---|---|
| `SetCursor(dd)` | global cursor position (doubles: KWin's QML `DBusCall` sends JS numbers as `d`) |
| `Toggle()` | show / hide the tongue |
| `Calibrate()` | set the origin to the last cursor position and save it |

```sh
busctl --user call dev.tongue.Daemon /dev/tongue dev.tongue.Daemon Toggle
```

## Development

### Updating the KWin script

```sh
kpackagetool6 --type=KWin/Script -u kwin-script/
kwriteconfig6 --file kwinrc --group Plugins --key tongueEnabled false && qdbus6 org.kde.KWin /KWin reconfigure
kwriteconfig6 --file kwinrc --group Plugins --key tongueEnabled true  && qdbus6 org.kde.KWin /KWin reconfigure
```

KWin caches compiled QML by file path for its whole session, so reloading would keep
running the old code. To avoid that, `contents/ui/main.qml` is only a loader that loads
the real script (`tongue.qml`) with a unique URL each time. **Never change `main.qml`**:
a change to it only takes effect after logging out and back in.

Uninstall: `kpackagetool6 --type=KWin/Script -r tongue`.

Script errors: `journalctl --user -f | grep -i -E 'kwin|qml'`.

### Testing without the mouse

```sh
busctl --user call dev.tongue.Daemon /dev/tongue dev.tongue.Daemon SetCursor dd 100 200
busctl --user call org.kde.kglobalaccel /component/kwin \
  org.kde.kglobalaccel.Component invokeShortcut s "Tongue: Set Origin"
```

## Fun

Want to see something funny? This repo has a branch called `fun`,if you check out the "`curves`" commit and compile it, take a look at how the tongue turned out hehe.
