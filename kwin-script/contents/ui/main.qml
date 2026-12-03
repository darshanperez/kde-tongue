import QtQuick

// Entry point. KWin caches compiled QML by URL for its whole session, so reloading
// the script after an update would keep running the old code. Loading the real
// script with a unique query string forces a fresh compile on every (re)load.
// (This file itself is cached too: keep it trivial and never change it.)
Item {
    Loader {
        source: Qt.resolvedUrl("tongue.qml") + "?v=" + Date.now()
    }
}
