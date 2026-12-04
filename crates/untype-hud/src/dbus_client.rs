//! Session D-Bus client for `dev.untype.Dictation`.
//!
//! Subscribes to `PropertiesChanged`, `AudioLevels`, and `NameOwnerChanged`
//! without ever auto-starting the main app, forwarding updates to GTK via
//! `async_channel`.

use futures_util::StreamExt;
use serde::Deserialize;
use std::collections::HashMap;
use zbus::zvariant::OwnedValue;
use zbus::{Connection, MatchRule, MessageStream};

const BUS_NAME: &str = "dev.untype.Dictation";
const OBJECT_PATH: &str = "/dev/untype/Dictation";
const IFACE: &str = "dev.untype.Dictation";

#[derive(Clone, Debug, Default, Deserialize)]
pub struct NoticePayload {
    #[serde(default)]
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct HudState {
    pub state: String,
    pub overlay_style: String,
    pub overlay_position: String,
    pub capture_ready: bool,
    pub model_loading: bool,
    pub committed_text: String,
    pub tentative_text: String,
    pub work_kind: String,
    pub notice_message: String,
}

impl Default for HudState {
    fn default() -> Self {
        Self {
            state: "idle".to_string(),
            overlay_style: "live".to_string(),
            overlay_position: "bottom".to_string(),
            capture_ready: false,
            model_loading: false,
            committed_text: String::new(),
            tentative_text: String::new(),
            work_kind: String::new(),
            notice_message: String::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum HudMessage {
    State(HudState),
    Levels(Vec<f64>),
}

/// Spawn a background thread with a lightweight single-threaded Tokio runtime
/// watching `dev.untype.Dictation` on the session bus.
pub fn spawn_dbus_watcher(tx: async_channel::Sender<HudMessage>) {
    std::thread::Builder::new()
        .name("untype-hud-dbus".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("tokio runtime for untype-hud");
            rt.block_on(async move {
                if let Err(e) = watch_loop(tx).await {
                    log::error!("D-Bus watcher exited with error: {e}");
                }
            });
        })
        .expect("spawn untype-hud-dbus thread");
}

async fn watch_loop(tx: async_channel::Sender<HudMessage>) -> zbus::Result<()> {
    let conn = Connection::session().await?;

    // Subscribe to PropertiesChanged, AudioLevels, and NameOwnerChanged
    let dbus_proxy = zbus::fdo::DBusProxy::new(&conn).await?;

    let prop_rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.DBus.Properties")?
        .member("PropertiesChanged")?
        .path(OBJECT_PATH)?
        .build();
    let levels_rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(IFACE)?
        .member("AudioLevels")?
        .path(OBJECT_PATH)?
        .build();
    let owner_rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, BUS_NAME)?
        .build();

    dbus_proxy.add_match_rule(prop_rule).await?;
    dbus_proxy.add_match_rule(levels_rule).await?;
    dbus_proxy.add_match_rule(owner_rule).await?;

    let mut state = HudState::default();

    // If Untype is already running, register and fetch full initial snapshot
    if dbus_proxy
        .name_has_owner(BUS_NAME.try_into().unwrap())
        .await
        .unwrap_or(false)
    {
        register_client(&conn).await;
        if let Ok(initial) = fetch_all_properties(&conn).await {
            state = initial;
            let _ = tx.send(HudMessage::State(state.clone())).await;
        }
    }

    let mut stream = MessageStream::from(&conn);
    while let Some(Ok(msg)) = stream.next().await {
        let header = msg.header();
        let iface = header.interface().map(|i| i.as_str()).unwrap_or("");
        let member = header.member().map(|m| m.as_str()).unwrap_or("");

        match (iface, member) {
            ("org.freedesktop.DBus", "NameOwnerChanged") => {
                if let Ok((name, _old, new_owner)) =
                    msg.body().deserialize::<(String, String, String)>()
                {
                    if name == BUS_NAME {
                        if new_owner.is_empty() {
                            state = HudState::default();
                            let _ = tx.send(HudMessage::State(state.clone())).await;
                        } else {
                            register_client(&conn).await;
                            if let Ok(initial) = fetch_all_properties(&conn).await {
                                state = initial;
                                let _ = tx.send(HudMessage::State(state.clone())).await;
                            }
                        }
                    }
                }
            }
            ("org.freedesktop.DBus.Properties", "PropertiesChanged") => {
                if let Ok((changed_iface, changed, _invalidated)) = msg
                    .body()
                    .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
                {
                    if changed_iface == IFACE {
                        apply_property_map(&mut state, &changed);
                        let _ = tx.send(HudMessage::State(state.clone())).await;
                    }
                }
            }
            (IFACE, "AudioLevels") => {
                if let Ok(levels) = msg.body().deserialize::<Vec<f64>>() {
                    let _ = tx.try_send(HudMessage::Levels(levels));
                }
            }
            _ => {}
        }
    }

    Ok(())
}

async fn register_client(conn: &Connection) {
    let _ = conn
        .call_method(Some(BUS_NAME), OBJECT_PATH, Some(IFACE), "RegisterClient", &())
        .await;
}

async fn fetch_all_properties(conn: &Connection) -> zbus::Result<HudState> {
    let reply = conn
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &(IFACE,),
        )
        .await?;
    let props: HashMap<String, OwnedValue> = reply.body().deserialize()?;
    let mut state = HudState::default();
    apply_property_map(&mut state, &props);
    Ok(state)
}

fn apply_property_map(state: &mut HudState, map: &HashMap<String, OwnedValue>) {
    if let Some(v) = map.get("State").and_then(as_str) {
        state.state = v;
    }
    if let Some(v) = map.get("OverlayStyle").and_then(as_str) {
        state.overlay_style = v;
    }
    if let Some(v) = map.get("OverlayPosition").and_then(as_str) {
        state.overlay_position = v;
    }
    if let Some(v) = map.get("CaptureReady").and_then(as_bool) {
        state.capture_ready = v;
    }
    if let Some(v) = map.get("ModelLoading").and_then(as_bool) {
        state.model_loading = v;
    }
    if let Some(v) = map.get("CommittedText").and_then(as_str) {
        state.committed_text = v;
    }
    if let Some(v) = map.get("TentativeText").and_then(as_str) {
        state.tentative_text = v;
    }
    if let Some(v) = map.get("WorkKind").and_then(as_str) {
        state.work_kind = v;
    }
    if let Some(raw) = map.get("NoticeJson").and_then(as_str) {
        if raw.is_empty() {
            state.notice_message.clear();
        } else if let Ok(parsed) = serde_json::from_str::<NoticePayload>(&raw) {
            state.notice_message = parsed.message;
        } else {
            state.notice_message = raw;
        }
    }
}

fn as_str(v: &OwnedValue) -> Option<String> {
    v.downcast_ref::<zbus::zvariant::Str>()
        .ok()
        .map(|s| s.as_str().to_string())
}

fn as_bool(v: &OwnedValue) -> Option<bool> {
    v.downcast_ref::<bool>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    #[test]
    fn applies_dbus_property_updates_and_notice_json() {
        let mut st = HudState::default();
        let mut map = HashMap::new();
        map.insert("State".into(), OwnedValue::try_from(Value::from("recording")).unwrap());
        map.insert("OverlayStyle".into(), OwnedValue::try_from(Value::from("live")).unwrap());
        map.insert("OverlayPosition".into(), OwnedValue::try_from(Value::from("top")).unwrap());
        map.insert("CaptureReady".into(), OwnedValue::try_from(Value::from(true)).unwrap());
        map.insert("CommittedText".into(), OwnedValue::try_from(Value::from("hello")).unwrap());
        map.insert("TentativeText".into(), OwnedValue::try_from(Value::from("world")).unwrap());
        map.insert(
            "NoticeJson".into(),
            OwnedValue::try_from(Value::from(r#"{"message":"No model selected"}"#)).unwrap(),
        );

        apply_property_map(&mut st, &map);
        assert_eq!(st.state, "recording");
        assert_eq!(st.overlay_style, "live");
        assert_eq!(st.overlay_position, "top");
        assert!(st.capture_ready);
        assert_eq!(st.committed_text, "hello");
        assert_eq!(st.tentative_text, "world");
        assert_eq!(st.notice_message, "No model selected");
    }
}
