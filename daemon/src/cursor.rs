//! Watches whether the X11 (XWayland) cursor is visible, for `dynamic_windows`.
//!
//! Games that capture the mouse (e.g. Minecraft while playing) switch to an invisible
//! cursor; menus and inventories show a normal one. Most games, and everything under
//! Proton, run through XWayland, whose XFixes extension reports every cursor change
//! (`CursorNotify`). On each change we fetch the cursor image and check whether any
//! pixel is visible. Event-driven: a blocked thread, no polling, nothing while idle.
//!
//! Limits: native Wayland windows aren't seen (their cursor never reaches XWayland),
//! and a game that hides the cursor with `XFixesHideCursor` instead of an invisible
//! cursor image isn't detected.

use x11rb::{
    connection::Connection,
    protocol::{
        Event,
        xfixes::{ConnectionExt as _, CursorNotifyMask},
    },
};

/// Starts watching; `on_change(visible)` is called with the initial state and on every
/// change, from a background thread.
pub fn watch(on_change: impl Fn(bool) + Send + 'static) -> Result<(), String> {
    let (conn, screen) = x11rb::connect(None).map_err(|e| format!("cannot connect to XWayland: {e}"))?;
    let root = conn.setup().roots[screen].root;
    conn.xfixes_query_version(5, 0)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| format!("XFixes not available: {e}"))?;
    conn.xfixes_select_cursor_input(root, CursorNotifyMask::DISPLAY_CURSOR)
        .map_err(|e| e.to_string())?;
    conn.flush().map_err(|e| e.to_string())?;

    std::thread::Builder::new()
        .name("tongue-cursor".into())
        .spawn(move || {
            let mut last = None;
            let mut check = |conn: &x11rb::rust_connection::RustConnection| {
                let visible = match conn.xfixes_get_cursor_image().map(|c| c.reply()) {
                    Ok(Ok(img)) => img.cursor_image.iter().any(|argb| argb >> 24 != 0),
                    _ => return,
                };
                if last != Some(visible) {
                    last = Some(visible);
                    on_change(visible);
                }
            };
            check(&conn);
            loop {
                match conn.wait_for_event() {
                    Ok(Event::XfixesCursorNotify(_)) => check(&conn),
                    Ok(_) => {}
                    Err(e) => {
                        eprintln!("tongue: lost the XWayland connection ({e}); dynamic_windows stop updating");
                        return;
                    }
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// `tongue debug-cursor`: prints every XWayland cursor change until Ctrl+C, to check
/// what a game does with its cursor.
pub fn debug() -> Result<(), String> {
    let (conn, screen) = x11rb::connect(None).map_err(|e| format!("cannot connect to XWayland: {e}"))?;
    let root = conn.setup().roots[screen].root;
    conn.xfixes_query_version(5, 0)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| format!("XFixes not available: {e}"))?;
    conn.xfixes_select_cursor_input(root, CursorNotifyMask::DISPLAY_CURSOR)
        .map_err(|e| e.to_string())?;
    conn.flush().map_err(|e| e.to_string())?;
    println!("Watching the XWayland cursor (Ctrl+C to stop). Now play, open the inventory, etc.");
    let start = std::time::Instant::now();
    let report = |conn: &x11rb::rust_connection::RustConnection, why: &str| {
        let t = start.elapsed().as_secs_f32();
        match conn.xfixes_get_cursor_image().map(|c| c.reply()) {
            Ok(Ok(img)) => {
                let opaque = img.cursor_image.iter().filter(|p| *p >> 24 != 0).count();
                println!(
                    "{t:7.2}s {why:<8} {}x{} cursor, {opaque} visible pixels -> {}",
                    img.width,
                    img.height,
                    if opaque > 0 { "VISIBLE" } else { "HIDDEN" }
                );
            }
            Ok(Err(e)) => println!("{t:7.2}s {why:<8} GetCursorImage failed: {e}"),
            Err(e) => println!("{t:7.2}s {why:<8} GetCursorImage failed: {e}"),
        }
    };
    report(&conn, "start");
    loop {
        match conn.wait_for_event() {
            Ok(Event::XfixesCursorNotify(_)) => report(&conn, "changed"),
            Ok(_) => {}
            Err(e) => return Err(format!("lost the XWayland connection: {e}")),
        }
    }
}
