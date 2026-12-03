import QtQuick
import org.kde.kwin as KWin

// Sends the cursor position to the `tongue` daemon over D-Bus.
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
}
