//! Optional obs-websocket (v5) client: keeps the tongue's origin on the character's
//! mouth by following the transform of the character source in the current scene.
//!
//! The mouth is stored in the source's own pixels (`[obs] mouth`), and mapped to OBS
//! canvas coordinates through the scene item's position, alignment, scale, crop and
//! rotation. Disabled by default; costs nothing when disabled.

use std::{collections::VecDeque, time::Duration};

use base64::{Engine, engine::general_purpose::STANDARD as B64};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::{net::TcpStream, sync::watch};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite::Message};

use crate::State;

/// What the connection depends on (the mouth position is not part of it: changing it
/// doesn't need a reconnect).
#[derive(Debug, Clone, PartialEq)]
pub struct ObsConn {
    pub enabled: bool,
    pub url: String,
    pub password: String,
    pub source: String,
}

// obs-websocket event subscription bits: Scenes | SceneItems | SceneItemTransformChanged.
const SUBSCRIPTIONS: u64 = (1 << 2) | (1 << 7) | (1 << 19);

// OBS alignment flags.
const ALIGN_LEFT: u64 = 1;
const ALIGN_RIGHT: u64 = 2;
const ALIGN_TOP: u64 = 4;
const ALIGN_BOTTOM: u64 = 8;

/// The parts of an OBS scene item transform needed to map source pixels to the canvas.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemTransform {
    pos: [f64; 2],
    rotation: f64,
    scale: [f64; 2],
    alignment: u64,
    crop: [f64; 4], // left, top, right, bottom
    source_size: [f64; 2],
}

impl ItemTransform {
    fn from_json(v: &Value) -> Option<Self> {
        let f = |k: &str| v.get(k).and_then(Value::as_f64);
        let bounds = v.get("boundsType").and_then(Value::as_str).unwrap_or("OBS_BOUNDS_NONE");
        if bounds != "OBS_BOUNDS_NONE" {
            eprintln!(
                "tongue: obs: the source uses a bounding box ({bounds}); set its \
                 Bounding Box Type to \"No bounds\" (Edit Transform) for the mouth to follow"
            );
            return None;
        }
        Some(Self {
            pos: [f("positionX")?, f("positionY")?],
            rotation: f("rotation").unwrap_or(0.0),
            scale: [f("scaleX")?, f("scaleY")?],
            alignment: v.get("alignment").and_then(Value::as_u64).unwrap_or(ALIGN_LEFT | ALIGN_TOP),
            crop: [
                f("cropLeft").unwrap_or(0.0),
                f("cropTop").unwrap_or(0.0),
                f("cropRight").unwrap_or(0.0),
                f("cropBottom").unwrap_or(0.0),
            ],
            source_size: [f("sourceWidth")?, f("sourceHeight")?],
        })
    }

    /// Offset of the alignment point (= `pos`) from the item's top-left, in canvas pixels
    /// before rotation.
    fn anchor(&self) -> [f64; 2] {
        let w = (self.source_size[0] - self.crop[0] - self.crop[2]) * self.scale[0];
        let h = (self.source_size[1] - self.crop[1] - self.crop[3]) * self.scale[1];
        let ax = if self.alignment & ALIGN_LEFT != 0 {
            0.0
        } else if self.alignment & ALIGN_RIGHT != 0 {
            w
        } else {
            w / 2.0
        };
        let ay = if self.alignment & ALIGN_TOP != 0 {
            0.0
        } else if self.alignment & ALIGN_BOTTOM != 0 {
            h
        } else {
            h / 2.0
        };
        [ax, ay]
    }

    /// Source pixels → OBS canvas pixels.
    pub fn to_canvas(&self, p: [f64; 2]) -> [f64; 2] {
        let [ax, ay] = self.anchor();
        let lx = (p[0] - self.crop[0]) * self.scale[0] - ax;
        let ly = (p[1] - self.crop[1]) * self.scale[1] - ay;
        // OBS rotation is clockwise in degrees; with y pointing down this is the
        // usual rotation matrix.
        let (s, c) = self.rotation.to_radians().sin_cos();
        [self.pos[0] + lx * c - ly * s, self.pos[1] + lx * s + ly * c]
    }

    /// OBS canvas pixels → source pixels (inverse of `to_canvas`).
    pub fn to_source(&self, p: [f64; 2]) -> Option<[f64; 2]> {
        if self.scale[0] == 0.0 || self.scale[1] == 0.0 {
            return None;
        }
        let [ax, ay] = self.anchor();
        let (s, c) = self.rotation.to_radians().sin_cos();
        let (rx, ry) = (p[0] - self.pos[0], p[1] - self.pos[1]);
        let (lx, ly) = (rx * c + ry * s, -rx * s + ry * c);
        Some([
            (lx + ax) / self.scale[0] + self.crop[0],
            (ly + ay) / self.scale[1] + self.crop[1],
        ])
    }
}

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Runs forever: (re)connects while enabled, follows the source, and clears the
/// OBS transform (back to the config origin) when disconnected or disabled.
pub async fn run(mut conn_rx: watch::Receiver<ObsConn>, tx: watch::Sender<State>) {
    let mut last_error = String::new();
    loop {
        let conn = conn_rx.borrow_and_update().clone();
        if !conn.enabled {
            set_item(&tx, None);
            last_error.clear();
            if conn_rx.changed().await.is_err() {
                return;
            }
            continue;
        }

        let result = tokio::select! {
            r = session(&conn, &tx) => Some(r),
            _ = conn_rx.changed() => None, // settings changed: reconnect with the new ones
        };
        set_item(&tx, None);
        let Some(Err(e)) = result else { continue };

        // Log each distinct problem once (OBS closed → retries are silent).
        if e != last_error {
            eprintln!("tongue: obs: {e} (retrying every 5 s)");
            last_error = e;
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(5)) => {}
            r = conn_rx.changed() => if r.is_err() { return },
        }
    }
}

fn set_item(tx: &watch::Sender<State>, item: Option<ItemTransform>) {
    tx.send_if_modified(|s| {
        if s.obs_item == item {
            return false;
        }
        s.obs_item = item;
        s.recompute_origin();
        true
    });
}

struct Session {
    ws: Ws,
    next_id: u64,
    /// Events that arrived while waiting for a request's response.
    pending: VecDeque<Value>,
}

impl Session {
    async fn recv(&mut self) -> Result<Value, String> {
        loop {
            match self.ws.next().await {
                Some(Ok(Message::Text(t))) => {
                    return serde_json::from_str(t.as_str()).map_err(|e| format!("bad message: {e}"));
                }
                Some(Ok(Message::Close(frame))) => {
                    let why = frame.map(|f| format!("{} {}", u16::from(f.code), f.reason));
                    return Err(match why.as_deref() {
                        Some(w) if w.starts_with("4009") => "authentication failed (check [obs] password)".into(),
                        Some(w) => format!("connection closed ({w})"),
                        None => "connection closed".into(),
                    });
                }
                Some(Ok(_)) => {} // ping/pong/binary
                Some(Err(e)) => return Err(format!("connection error: {e}")),
                None => return Err("connection closed".into()),
            }
        }
    }

    async fn send(&mut self, v: Value) -> Result<(), String> {
        self.ws
            .send(Message::text(v.to_string()))
            .await
            .map_err(|e| format!("send failed: {e}"))
    }

    /// Sends a request and waits for its response, queueing events seen meanwhile.
    async fn request(&mut self, kind: &str, data: Value) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id.to_string();
        self.send(json!({ "op": 6, "d": { "requestType": kind, "requestId": id, "requestData": data } }))
            .await?;
        loop {
            let msg = self.recv().await?;
            match msg["op"].as_u64() {
                Some(7) if msg["d"]["requestId"] == id.as_str() => {
                    let status = &msg["d"]["requestStatus"];
                    if status["result"].as_bool() == Some(true) {
                        return Ok(msg["d"]["responseData"].clone());
                    }
                    return Err(format!(
                        "{kind}: {}",
                        status["comment"].as_str().unwrap_or("request failed")
                    ));
                }
                Some(5) => self.pending.push_back(msg),
                _ => {}
            }
        }
    }
}

async fn session(conn: &ObsConn, tx: &watch::Sender<State>) -> Result<(), String> {
    let (ws, _) = tokio_tungstenite::connect_async(conn.url.as_str())
        .await
        .map_err(|e| format!("cannot connect to {}: {e}", conn.url))?;
    let mut s = Session { ws, next_id: 0, pending: VecDeque::new() };

    // Hello → Identify (with auth if required) → Identified.
    let hello = s.recv().await?;
    if hello["op"].as_u64() != Some(0) {
        return Err("unexpected first message (is this obs-websocket 5?)".into());
    }
    let mut identify = json!({ "rpcVersion": 1, "eventSubscriptions": SUBSCRIPTIONS });
    if let Some(auth) = hello["d"].get("authentication") {
        let (Some(challenge), Some(salt)) = (auth["challenge"].as_str(), auth["salt"].as_str()) else {
            return Err("bad authentication data from OBS".into());
        };
        let secret = B64.encode(Sha256::digest(format!("{}{salt}", conn.password)));
        identify["authentication"] = B64.encode(Sha256::digest(format!("{secret}{challenge}"))).into();
    }
    s.send(json!({ "op": 1, "d": identify })).await?;
    loop {
        let msg = s.recv().await?;
        if msg["op"].as_u64() == Some(2) {
            break;
        }
    }
    eprintln!("tongue: obs: connected, following source \"{}\"", conn.source);

    let scene = s.request("GetCurrentProgramScene", json!({})).await?;
    let mut scene = scene["currentProgramSceneName"]
        .as_str()
        .or_else(|| scene["sceneName"].as_str())
        .unwrap_or_default()
        .to_owned();
    let mut item_id = resolve(&mut s, &scene, &conn.source, tx).await?;

    loop {
        let ev = match s.pending.pop_front() {
            Some(ev) => ev,
            None => s.recv().await?,
        };
        if ev["op"].as_u64() != Some(5) {
            continue;
        }
        let data = &ev["d"]["eventData"];
        let in_scene = data["sceneName"].as_str() == Some(scene.as_str());
        match ev["d"]["eventType"].as_str().unwrap_or_default() {
            "CurrentProgramSceneChanged" => {
                scene = data["sceneName"].as_str().unwrap_or_default().to_owned();
                item_id = resolve(&mut s, &scene, &conn.source, tx).await?;
            }
            "SceneItemTransformChanged" if in_scene && data["sceneItemId"].as_u64() == item_id => {
                set_item(tx, ItemTransform::from_json(&data["sceneItemTransform"]));
            }
            // The source may be added to / removed from the scene while streaming.
            "SceneItemCreated" | "SceneItemRemoved" if in_scene => {
                item_id = resolve(&mut s, &scene, &conn.source, tx).await?;
            }
            _ => {}
        }
    }
}

/// Finds the source in the scene and applies its current transform. `Ok(None)` (and
/// the config origin) if the source isn't in this scene.
async fn resolve(
    s: &mut Session,
    scene: &str,
    source: &str,
    tx: &watch::Sender<State>,
) -> Result<Option<u64>, String> {
    let found = s
        .request("GetSceneItemId", json!({ "sceneName": scene, "sourceName": source }))
        .await;
    let Ok(found) = found else {
        eprintln!("tongue: obs: source \"{source}\" not found in scene \"{scene}\"; using the config origin");
        set_item(tx, None);
        return Ok(None);
    };
    let Some(id) = found["sceneItemId"].as_u64() else {
        return Err("GetSceneItemId: no sceneItemId".into());
    };
    let t = s
        .request("GetSceneItemTransform", json!({ "sceneName": scene, "sceneItemId": id }))
        .await?;
    set_item(tx, ItemTransform::from_json(&t["sceneItemTransform"]));
    Ok(Some(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(rotation: f64, alignment: u64) -> ItemTransform {
        ItemTransform {
            pos: [1400.0, 500.0],
            rotation,
            scale: [2.0, 2.0],
            alignment,
            crop: [0.0, 0.0, 0.0, 0.0],
            source_size: [256.0, 256.0],
        }
    }

    #[test]
    fn top_left_no_rotation() {
        let t = item(0.0, ALIGN_LEFT | ALIGN_TOP);
        assert_eq!(t.to_canvas([128.0, 180.0]), [1656.0, 860.0]);
    }

    #[test]
    fn center_alignment() {
        // Centered: pos is the middle of the 512×512 item.
        let t = item(0.0, 0);
        assert_eq!(t.to_canvas([128.0, 128.0]), [1400.0, 500.0]);
        assert_eq!(t.to_canvas([0.0, 0.0]), [1144.0, 244.0]);
    }

    #[test]
    fn roundtrip_with_rotation_and_crop() {
        let mut t = item(30.0, ALIGN_RIGHT | ALIGN_BOTTOM);
        t.crop = [10.0, 5.0, 3.0, 7.0];
        let p = [97.0, 201.0];
        let back = t.to_source(t.to_canvas(p)).unwrap();
        assert!((back[0] - p[0]).abs() < 1e-9 && (back[1] - p[1]).abs() < 1e-9);
    }

    #[test]
    fn rotation_is_clockwise() {
        // 90° clockwise around the top-left anchor: +x (right) maps to +y (down).
        let t = item(90.0, ALIGN_LEFT | ALIGN_TOP);
        let p = t.to_canvas([10.0, 0.0]);
        assert!((p[0] - 1400.0).abs() < 1e-9 && (p[1] - 520.0).abs() < 1e-9);
    }
}
