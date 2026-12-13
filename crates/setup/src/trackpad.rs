//! Xfce stores libinput settings per device and reapplies them at login
//! and on hotplug. Only change the property the user actually edited.
use crate::sys::{command, xget, xreset, xset};
use std::collections::HashMap;

const SCROLL: &str = "libinput Scrolling Pixel Distance";

const PROPERTIES: &[(&str, &str)] = &[
    ("speed", "libinput Accel Speed"),
    ("scroll", SCROLL),
    ("natural", "libinput Natural Scrolling Enabled"),
    ("tap", "libinput Tapping Enabled"),
    ("drag", "libinput Tapping Drag Enabled"),
    ("typing", "libinput Disable While Typing Enabled"),
];

fn xinput(args: &[&str]) -> Option<String> {
    let output = command("xinput")
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn property<'a>(props: &'a str, key: &str) -> Option<&'a str> {
    props.lines().find_map(|line| {
        let (name, value) = line.trim().split_once(" (")?;
        (name == key)
            .then(|| value.split_once("):").map(|(_, v)| v.trim()))
            .flatten()
    })
}

fn decode(key: &str, raw: &str) -> Option<u32> {
    match key {
        "speed" => raw
            .parse::<f32>()
            .ok()
            .filter(|n| (-1.0..=1.0).contains(n))
            .map(|n| ((n + 1.) * 50.).round() as u32),
        // A shorter distance per wheel step means faster scrolling.
        "scroll" => raw
            .parse::<u32>()
            .ok()
            .filter(|n| (10..=50).contains(n))
            .map(|n| 60 - n),
        _ => raw.parse::<u32>().ok().filter(|n| *n <= 1),
    }
}

fn encode(key: &str, n: u32) -> Option<(&'static str, String)> {
    match key {
        "speed" if n <= 100 => Some(("double", format!("{:.2}", n as f32 / 50. - 1.))),
        "scroll" if (10..=50).contains(&n) => Some(("int", (60 - n).to_string())),
        "natural" | "tap" | "drag" | "typing" if n <= 1 => Some(("int", n.to_string())),
        _ => None,
    }
}

fn pad() -> Option<(String, String)> {
    let list = xinput(&["list", "--name-only"])?;
    list.lines().find_map(|name| {
        let lower = name.to_ascii_lowercase();
        if name.starts_with('-') || !(lower.contains("touchpad") || lower.contains("trackpad")) {
            return None;
        }
        let props = xinput(&["list-props", name])?;
        property(&props, "libinput Tapping Enabled")?;
        Some((name.to_owned(), props))
    })
}

/// Keys under device.pad are runtime values, separate from the shell bindings.
pub fn values() -> HashMap<String, String> {
    let mut values = HashMap::new();
    if let Some((name, props)) = pad() {
        values.insert("device.pad.name".into(), name);
        for &(key, prop) in PROPERTIES {
            if let Some(n) = property(&props, prop).and_then(|v| decode(key, v)) {
                values.insert(format!("device.pad.{key}"), n.to_string());
            }
        }
    }
    values
}

fn xfce_name(name: &str) -> String {
    name.replace(' ', "_")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect()
}

// Scroll distance is a CARDINAL. xfsettingsd applies INTEGER and FLOAT
// properties but silently skips CARDINAL. Keep the per-device value in
// xfconf and apply it through xinput, which preserves the property's type.
fn scroll_path(name: &str) -> String {
    format!("/trackpad/{}/scroll_distance", xfce_name(name))
}

fn apply_scroll(name: &str, raw: &str) -> Option<()> {
    decode("scroll", raw)?;
    xinput(&["set-prop", name, SCROLL, raw])?;
    (property(&xinput(&["list-props", name])?, SCROLL) == Some(raw)).then_some(())
}

pub fn restore_scroll() {
    if let Some((name, props)) = pad()
        && let Some(raw) = xget("mimshel", &scroll_path(&name))
        && let Some(current) = property(&props, SCROLL)
        && current != raw
    {
        let _ = apply_scroll(&name, &raw);
    }
}

pub fn set(key: &str, value: &str) -> Option<()> {
    let (name, props) = pad()?;
    let &(_, prop) = PROPERTIES.iter().find(|(k, _)| *k == key)?;
    let previous = decode(key, property(&props, prop)?)?;
    let wanted = value.parse::<u32>().ok()?;
    let (kind, raw) = encode(key, wanted)?;
    if previous == wanted {
        return Some(());
    }
    if key == "scroll" {
        if apply_scroll(&name, &raw).is_some() && xset("mimshel", &scroll_path(&name), kind, &raw) {
            return Some(());
        }
        let _ = apply_scroll(&name, property(&props, SCROLL)?);
        return None;
    }
    let path = format!(
        "/{}/Properties/{}",
        xfce_name(&name),
        prop.replace(' ', "_")
    );
    let old = xget("pointers", &path);
    if !xset("pointers", &path, kind, &raw) {
        return None;
    }
    // xfsettingsd applies this asynchronously. Check the actual property
    // before showing success. Do not retain a setting rejected by the driver.
    for _ in 0..5 {
        std::thread::sleep(std::time::Duration::from_millis(45));
        if xinput(&["list-props", &name])
            .is_some_and(|p| property(&p, prop).and_then(|v| decode(key, v)) == Some(wanted))
        {
            return Some(());
        }
    }
    if let Some(old) = old {
        xset("pointers", &path, kind, &old);
    } else {
        xreset("pointers", &path);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_property_and_per_device_names() {
        let props =
            "  libinput Accel Speed Default (32): 0.00000\n  libinput Accel Speed (31):\t-0.5000";
        assert_eq!(
            decode("speed", property(props, "libinput Accel Speed").unwrap()),
            Some(25)
        );
        assert_eq!(xfce_name("PAD:00 001A:2 Touchpad"), "PAD00_001A2_Touchpad");
        for (key, range) in [("speed", 0..=100), ("scroll", 10..=50), ("natural", 0..=1)] {
            for n in range {
                assert_eq!(decode(key, &encode(key, n).unwrap().1), Some(n));
            }
        }
        assert!(encode("scroll", 51).is_none());
        assert!(encode("speed", 101).is_none());
        assert!(encode("tap", 2).is_none());
        assert!(encode("unknown", 1).is_none());
    }
}
