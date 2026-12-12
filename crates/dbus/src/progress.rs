//! Progress announcements from applications using the LauncherEntry protocol.
use std::collections::HashMap;
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type,
    zvariant::OwnedValue,
};

fn update(uri: &str, fields: &HashMap<String, OwnedValue>) -> Option<(String, Option<u8>)> {
    let id = uri.strip_prefix("application://")?;
    if id.len() > 255 || !id.ends_with(".desktop") || id.contains('/') {
        return None;
    }
    if fields
        .get("progress-visible")
        .and_then(|v| bool::try_from(v).ok())
        == Some(false)
    {
        return Some((id.into(), None));
    }
    let fraction = f64::try_from(fields.get("progress")?).ok()?;
    if !fraction.is_finite() {
        return None;
    }
    Some((
        id.into(),
        (0.0..1.0)
            .contains(&fraction)
            .then(|| (fraction * 100.0).round().min(99.0) as u8),
    ))
}

/// Each message carries one launcher id. A hidden or completed download
/// removes its track. Never launch applications specified in a signal.
pub fn watch(send: impl Fn(String, Option<u8>) -> bool + Send + 'static) {
    std::thread::spawn(move || {
        let Ok(bus) = Connection::session() else {
            return;
        };
        let Ok(rule) = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface("com.canonical.Unity.LauncherEntry")
            .and_then(|r| r.member("Update"))
        else {
            return;
        };
        let Ok(iter) = MessageIterator::for_match_rule(rule.build(), &bus, Some(64)) else {
            return;
        };
        for msg in iter.flatten() {
            if let Ok((id, fields)) = msg
                .body()
                .deserialize::<(String, HashMap<String, OwnedValue>)>()
                && let Some((id, value)) = update(&id, &fields)
                && !send(id, value)
            {
                break;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn download_state() {
        let id = "application://browser.desktop";
        let mut data = HashMap::from([("progress".to_string(), OwnedValue::from(0.437))]);
        assert_eq!(
            update(id, &data),
            Some(("browser.desktop".into(), Some(44)))
        );
        assert_eq!(update("file:///bad.desktop", &data), None);
        data.insert("progress".into(), OwnedValue::from(f64::NAN));
        assert_eq!(update(id, &data), None);
        data.insert("progress-visible".into(), OwnedValue::from(false));
        assert_eq!(update(id, &data), Some(("browser.desktop".into(), None)));
    }
}
