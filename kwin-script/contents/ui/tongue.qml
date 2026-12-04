import QtQuick
import org.kde.kwin as KWin

// Sends the cursor position and the focused window (for auto_hide_windows) to the
// `tongue` daemon over D-Bus, and registers the global shortcuts.
//
// Zero-cost-when-idle throttle: the Timer is only started when the cursor
// moves; when it fires (16 ms later) it reads the LATEST position and sends
// it if it changed. This guarantees the final position is always delivered.
Item {
    id: root

    property int lastX: -2147483648
    property int lastY: -2147483648

    KWin.DBusCall {
        id: setCursor
        service: "dev.tongue.Daemon"
        path: "/dev/tongue"
        dbusInterface: "dev.tongue.Daemon"
        method: "SetCursor"
    }

    KWin.DBusCall {
        id: toggle
        service: "dev.tongue.Daemon"
        path: "/dev/tongue"
        dbusInterface: "dev.tongue.Daemon"
        method: "Toggle"
    }

    KWin.DBusCall {
        id: setWindow
        service: "dev.tongue.Daemon"
        path: "/dev/tongue"
        dbusInterface: "dev.tongue.Daemon"
        method: "SetActiveWindow"
    }

    // Reports the focused window's class and title ("" when nothing is focused).
    function sendWindow(w) {
        setWindow.arguments = [w ? String(w.resourceClass) : "", w ? String(w.caption) : ""];
        setWindow.call();
        sendGeometry(w);
    }

    KWin.DBusCall {
        id: setGeometry
        service: "dev.tongue.Daemon"
        path: "/dev/tongue"
        dbusInterface: "dev.tongue.Daemon"
        method: "SetWindowGeometry"
    }

    // Content area of the focused window (games that capture the mouse pin it at its
    // center). Plain JS numbers → sent as doubles, matching SetWindowGeometry(dddd).
    function sendGeometry(w) {
        const g = w ? w.clientGeometry : null;
        setGeometry.arguments = g ? [g.x + 0, g.y + 0, g.width + 0, g.height + 0] : [0, 0, 0, 0];
        setGeometry.call();
    }

    Component.onCompleted: sendWindow(KWin.Workspace.activeWindow)

    Connections {
        target: KWin.Workspace
        function onWindowActivated(window) {
            root.sendWindow(window);
        }
    }

    // Games change their title (e.g. Minecraft menus vs. worlds): report that too.
    Connections {
        target: KWin.Workspace.activeWindow
        ignoreUnknownSignals: true
        function onCaptionChanged() {
            root.sendWindow(KWin.Workspace.activeWindow);
        }
        function onFrameGeometryChanged() {
            root.sendGeometry(KWin.Workspace.activeWindow);
        }
    }

    KWin.DBusCall {
        id: calibrate
        service: "dev.tongue.Daemon"
        path: "/dev/tongue"
        dbusInterface: "dev.tongue.Daemon"
        method: "Calibrate"
    }

    Timer {
        id: throttle
        interval: 16 // ~60 Hz
        repeat: false
        onTriggered: {
            const p = KWin.Workspace.cursorPos;
            const x = Math.round(p.x);
            const y = Math.round(p.y);
            if (x === root.lastX && y === root.lastY)
                return;
            root.lastX = x;
            root.lastY = y;
            setCursor.arguments = [x, y];
            setCursor.call();
        }
    }

    Connections {
        target: KWin.Workspace
        function onCursorPosChanged() {
            if (!throttle.running)
                throttle.start();
        }
    }

    KWin.ShortcutHandler {
        name: "Tongue: Show/Hide"
        text: "Tongue: show / hide"
        sequence: "Meta+Ctrl+L"
        onActivated: toggle.call()
    }

    KWin.ShortcutHandler {
        name: "Tongue: Set Origin"
        text: "Tongue: set origin to the cursor position"
        sequence: "Meta+Ctrl+O"
        onActivated: {
            // Make sure the daemon has the exact current position first.
            // Use JS numbers (sent as doubles), not the int properties (sent as
            // int32, which the daemon's SetCursor(dd) would reject).
            const p = KWin.Workspace.cursorPos;
            const x = Math.round(p.x);
            const y = Math.round(p.y);
            root.lastX = x;
            root.lastY = y;
            setCursor.arguments = [x, y];
            setCursor.call();
            calibrate.call();
        }
    }
}
