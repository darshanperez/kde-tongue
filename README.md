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

### 5. Start automatically (optional)

A systemd user service is included in `systemd/tongue.service`. It starts the daemon
when you log in to Plasma and restarts it if it crashes.

```sh
# from the repo root, after `cargo build --release`
install -Dm755 daemon/target/release/tongue ~/.local/bin/tongue
install -Dm644 systemd/tongue.service ~/.config/systemd/user/tongue.service
systemctl --user daemon-reload
systemctl --user enable --now tongue
```

| Task | Command |
|---|---|
| Status | `systemctl --user status tongue` |
| Logs (live) | `journalctl --user -u tongue -f` |
| Restart (e.g. after an update) | `systemctl --user restart tongue` |
| Stop until next login | `systemctl --user stop tongue` |
| Don't start at login anymore | `systemctl --user disable --now tongue` |

**Updating:** rebuild, copy the binary again with the `install -Dm755 …` line above,
then `systemctl --user restart tongue`.

Don't run `./target/release/tongue` by hand while the service is running: only one
daemon can own the D-Bus name and the port.

### 6. Make the mouth follow the character (optional, obs-websocket)

With this on, the daemon asks OBS where the character source is, so the tongue keeps
coming out of the mouth when you move, resize, crop or rotate the character, and
switches back to `origin` in scenes where the character isn't present.

1. In OBS: *Tools → WebSocket Server Settings* → tick **Enable WebSocket server**.
   Note the **Server Port** (default `4455`); keep *Enable Authentication* on and click
   *Show Connect Info* to copy the **password**.
2. Add this to `~/.config/tongue/config.toml` (at the end of the file):

   ```toml
   [obs]
   enabled = true
   url = "ws://127.0.0.1:4455"   # port from step 1
   password = "…"                # password from step 1
   source = "Veadotube"          # exact name of the character source in OBS
   mouth = [128, 180]            # set in step 3
   ```

   The daemon picks it up right away and logs `obs: connected, following source …`.
3. Set the mouth: open *Fullscreen Projector (Preview)* as in step 4, hover over the
   mouth and press **`Meta+Ctrl+O`**. While connected to OBS, this saves `mouth` in the
   **character's own pixels** (instead of `origin`), so it stays right wherever the
   character goes.

Notes:

- The character source must be directly in the scene (not inside a group or nested
  scene), and its *Bounding Box Type* must be **No bounds** (*Edit Transform*).
- If OBS is closed, the daemon uses `origin` and quietly retries every 5 seconds.
- Your password is stored in the config file in plain text; it only gives access to
  OBS on this computer.
- To turn it off, set `enabled = false`.

### 7. Hide the mouse cursor in the stream (needs step 6)

While the tongue is visible, the daemon switches off the *Show cursor* option of your
capture sources, so viewers see the tongue instead of the cursor (you still see your
cursor normally). The cursor comes back automatically when:

- you hide the tongue (`Meta+Ctrl+L`), or it auto-hides in a window (step 8);
- you set `hide_cursor = false`;
- the daemon stops (`Ctrl+C`, or `systemctl --user stop tongue`);
- the daemon reconnects to OBS (it re-applies the right state, also after OBS restarts).

In `[obs]`, list the OBS sources that show your screen or games (exact names):

```toml
hide_cursor = true
cursor_sources = ["Screen Capture (PipeWire)"]
```

Limits:

- If the daemon is killed hard (crash, `kill -9`) while the tongue is visible, OBS keeps
  the cursor hidden until the daemon runs again (or you tick *Show cursor* in the source).
- Games that **draw their own cursor** inside the game image can't have it removed.
- Games that **capture the mouse** (e.g. Minecraft while playing) freeze the cursor
  position, so the tongue would point at a fixed spot; use `dynamic_windows` (step 8).

### 8. Auto-hide the tongue in some windows

Two lists, both matched against the window's **class** and **title**, ignoring case
(part of the name is enough):

```toml
# Always hide the tongue while one of these windows is focused.
auto_hide_windows = ["hytale"]

# Hide it only while the game captures the mouse: in Minecraft the tongue shows in
# menus and the inventory, and hides while you play.
dynamic_windows = ["minecraft"]
```

When the tongue hides it retracts with its animation and the stream cursor comes back;
switching to another window brings it back.

`dynamic_windows` decides "the game captured the mouse" with two signals:

- **The cursor is pinned at the center of the window** (within 2 px). Games that
  capture the mouse lock it there; this is what works for Minecraft. When you open the
  inventory Minecraft also puts the cursor at the center, so the tongue appears as soon
  as you move the mouse.
- **The cursor became invisible** in XWayland (games that hide it with a transparent
  cursor image).

If you leave the cursor exactly on the window's center in a menu, the tongue hides
until you move it.

To see a window's names, and whether its cursor is visible, run `tongue window` and
click the window within 5 seconds (for `dynamic_windows`, try it while playing and
again with the inventory open):

```
$ tongue window
Click the window you want (e.g. the game) within 5 seconds...
5 4 3 2 1
class:  Minecraft* 26.3
title:  Minecraft* 26.3 - Singleplayer
cursor: captured by the game (hidden or pinned at the window center)
```

To see what XWayland reports about the cursor while you play (for checking a new game),
run `tongue debug-cursor` and press `Ctrl+C` when done.

## Shortcuts

| Shortcut | Action |
|---|---|
| `Meta+Ctrl+L` | show / hide the tongue (and the stream cursor with it, see Setup step 7) |
| `Meta+Ctrl+O` | set the origin to the current cursor position (saved); with `[obs]` on, sets `mouth` instead |

Rebind them in *System Settings → Keyboard → Shortcuts → KWin* ("Tongue: …").

## Configuration — `~/.config/tongue/config.toml`

Created with defaults on first run, with every setting explained in a comment above
it. **Changes apply live** (except `port`). Summary:

```toml
port = 7878             # needs a restart
scale = 3               # size of one tongue pixel, in screen pixels (fractional ok)
origin = [1750, 880]    # screen / OBS canvas coordinates of the character's mouth
color = "#a7547e"       # tongue color (its shadow tone when shading is on)
shading = true          # two-tone shading, lit from the top-left
shade_color = "#c36c84" # the light tone
shade_width = 1         # dark rim thickness: 0 = none … 3 = heavy shadow
style = "default"       # tongue shape: "default" (curved) or "linear" (straight)
max_length = 0          # max tongue length in tongue pixels (0 = unlimited)
hide_when_near = 6      # hide when the cursor is within N tongue pixels of the origin
animation_ms = 180      # show/hide animation length in ms (0 = instant)
lag_ms = 40             # how far the tip trails the cursor on fast moves (0 = glued)
wobble = true           # the tongue body sways a little after fast moves
wobble_strength = 0.5   # bounce: 0.0 = sways without bouncing … 1.0 = bouncy
smooth = 1.0            # how softly the body follows: 1.0 = soft … 0.0 = instant
monitor_offset = [0, 0] # top-left of the recorded monitor in global coordinates
auto_hide_windows = []  # always hide the tongue in these windows (step 8)
dynamic_windows = []    # hide it in these windows only while they hide the cursor

[obs]                   # optional, see Setup step 6
enabled = false
url = "ws://127.0.0.1:4455"
password = ""
source = "Veadotube"    # exact name of the character source in OBS
mouth = [128, 180]      # mouth in the source's own pixels (Meta+Ctrl+O sets it)
hide_cursor = true      # hide the cursor in the stream while the tongue is visible
cursor_sources = ["Screen Capture (PipeWire)"]  # sources whose cursor is hidden
```

- `scale` is purely a style choice: bigger = chunkier pixels and a thicker tongue
  (the brush is always 5×5 tongue pixels).
- `shading`: the tongue gets `shade_color` with a 1-pixel rim of `color` on its
  bottom-right side, lit from the top-left like the character. The default
  `#c36c84` was computed from the character's own colors: the step from its shadow
  `#b199db` to its body `#d5aee9` in OKLCH (+0.077 lightness, ×0.94 chroma, +13° hue)
  applied to `#a7547e`. If you change `color`, pick a `shade_color` about that much
  lighter and warmer.
- `shade_width` (0–4): thickness of the dark rim in tongue pixels; the tongue is 5
  thick, so `1` is a thin rim, `2` a clear shadow, `3` leaves only a light strip on top.
- `style`: `"default"` is a smooth S curve (one cubic Bézier) that dips below the
  mouth and arches over the cursor; `"linear"` is a straight line. An unknown value is
  rejected and the previous style is kept.
- `animation_ms`: on show the tongue grows out of the mouth along its path; on hide it
  pulls back in. Only runs during those frames, so there is no cost while idle.
- `lag_ms`: the tip follows the cursor on a smooth spring. Small moves catch up almost
  instantly (a few pixels); only big fast moves show it trailing, and it catches up
  ~0.1 s after you stop. `0` keeps the tip exactly on the cursor.
- `wobble`: after a fast move the tongue body sways slightly and settles. `false`
  keeps the body rigid (the tip lag still applies).
- `wobble_strength` (0.0–1.0): how much it bounces back and forth before settling.
  `1.0` ≈ 4 swings, `0.5` (default) ≈ 2, `0.0` = it still trails softly but never
  bounces.
- `smooth` (0.0–1.0): how softly the tongue body follows the tip. With `1.0` the
  curve trails behind on fast moves and settles in ~0.6 s; `0.25` ≈ 0.1 s; `0.0` makes
  the shape follow instantly. For the most direct feel use `lag_ms = 0` and `smooth = 0`
  (or `wobble = false`).
- They only animate while something moves, then stop: no cost while idle.
- `max_length` is measured along the tongue, so with the curve it cuts the path itself.
- `monitor_offset`: with several monitors the cursor position is global. Set this to
  the recorded monitor's top-left corner (as in *System Settings → Display*).

## Command line

```sh
tongue                  # run the daemon
tongue origin <x> <y>   # set the origin in the config (a running daemon picks it up)
tongue window           # show a window's class, title and cursor state (step 8)
tongue debug-cursor     # print every XWayland cursor change (checking a game)
tongue help
```

## D-Bus API

Service `dev.tongue.Daemon`, object `/dev/tongue`, interface `dev.tongue.Daemon`:

| Method | Effect |
|---|---|
| `SetCursor(dd)` | global cursor position (doubles: KWin's QML `DBusCall` sends JS numbers as `d`) |
| `Toggle()` | show / hide the tongue |
| `Calibrate()` | set the origin (or the OBS `mouth`) to the last cursor position and save it |
| `SetActiveWindow(ss)` | focused window class and title (sent by the KWin script) |
| `ActiveWindow() → (ss)` | the last focused window class and title |
| `SetWindowGeometry(dddd)` | focused window content area x, y, width, height (sent by the KWin script) |
| `CursorVisible() → b` | false while a game seems to have captured the mouse |

Only one daemon can run: a second one exits with *another tongue daemon is already
running*.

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

### Tests

```sh
cd daemon && cargo test
```

Covers the OBS transform math (alignment, scale, crop, rotation, inverse).

### Testing without the mouse

```sh
busctl --user call dev.tongue.Daemon /dev/tongue dev.tongue.Daemon SetCursor dd 100 200
busctl --user call org.kde.kglobalaccel /component/kwin \
  org.kde.kglobalaccel.Component invokeShortcut s "Tongue: Set Origin"
```

## Betha

Shades in the tongue is a little buggy now, you can add or experiment with it.
