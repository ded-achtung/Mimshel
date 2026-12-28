//! NetworkManager profile names are user labels. Match the actual wireless
//! setting and activate the chosen connection by its stable UUID.
use std::collections::HashMap;
use std::time::Instant;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

type Settings = HashMap<String, HashMap<String, OwnedValue>>;
type Profiles = HashMap<(String, bool), String>;

const MANAGER: &str = "org.freedesktop.NetworkManager";
const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";

/// Called by the network worker, never by the window. GetSettings omits
/// secrets. A missing service or inaccessible profile leaves manual connection
/// available. Bound the total scan as well as each individual call.
pub fn profiles() -> Profiles {
    let start = Instant::now();
    let Ok(bus) = crate::system(crate::CALL_TIMEOUT) else {
        return Profiles::new();
    };
    let paths = bus
        .call_method(
            Some(MANAGER),
            "/org/freedesktop/NetworkManager/Settings",
            Some(SETTINGS),
            "ListConnections",
            &(),
        )
        .and_then(|m| m.body().deserialize::<Vec<OwnedObjectPath>>())
        .unwrap_or_default();
    select(
        paths
            .into_iter()
            .take_while(|_| start.elapsed() < crate::CALL_TIMEOUT)
            .filter_map(|path| {
                bus.call_method(
                    Some(MANAGER),
                    path.as_str(),
                    Some("org.freedesktop.NetworkManager.Settings.Connection"),
                    "GetSettings",
                    &(),
                )
                .ok()?
                .body()
                .deserialize::<Settings>()
                .ok()
            }),
    )
}

fn wireless(mut settings: Settings) -> Option<((String, bool), (u64, String))> {
    let wifi = settings.get_mut("802-11-wireless")?;
    let ssid = String::from_utf8(Vec::<u8>::try_from(wifi.remove("ssid")?).ok()?).ok()?;
    let connection = settings.get_mut("connection")?;
    let uuid = String::try_from(connection.remove("uuid")?).ok()?;
    if ssid.is_empty() || uuid.is_empty() {
        return None;
    }
    let time = connection
        .get("timestamp")
        .and_then(|v| u64::try_from(v).ok())
        .unwrap_or(0);
    Some((
        (ssid, settings.contains_key("802-11-wireless-security")),
        (time, uuid),
    ))
}

fn select(profiles: impl IntoIterator<Item = Settings>) -> Profiles {
    let mut best = HashMap::new();
    for (key, rank) in profiles.into_iter().filter_map(wireless) {
        // Prefer most recently used, breaking ties independently of bus order.
        let saved = best.entry(key).or_insert_with(|| (0, String::new()));
        if rank > *saved {
            *saved = rank;
        }
    }
    best.into_iter()
        .map(|(key, (_, uuid))| (key, uuid))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;
    fn fixture(uuid: &str, time: u64) -> Settings {
        let own = |v: Value<'_>| OwnedValue::try_from(v).unwrap();
        HashMap::from([
            (
                "connection".into(),
                HashMap::from([
                    ("uuid".into(), own(Value::from(uuid))),
                    ("id".into(), own(Value::from("Renamed profile"))),
                    ("timestamp".into(), time.into()),
                ]),
            ),
            (
                "802-11-wireless".into(),
                HashMap::from([("ssid".into(), own(Value::from(b"Cafe:5G".to_vec())))]),
            ),
            ("802-11-wireless-security".into(), Default::default()),
        ])
    }
    #[test]
    fn renamed_profiles_match_ssid_and_most_recent_uuid() {
        let names = select([fixture("new", 10), fixture("old", 1), Settings::new()]);
        assert_eq!(names.get(&("Cafe:5G".into(), true)).unwrap(), "new");
        assert!(!names.contains_key(&("Cafe:5G".into(), false)));
        assert_eq!(names.len(), 1);
    }
}
