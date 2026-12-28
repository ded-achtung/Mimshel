//! Xfce stores libinput settings per device and reapplies them at login
//! and on hotplug. Only change the property the user actually edited.
use crate::sys::{timed_command, xget, xreset, xset};
use std::collections::HashMap;

const SCROLL: &str = "libinput Scrolling Pixel Distance";

const PROPERTIES: &[(&str, &str)] = &[
    ("speed", "libinput Accel Speed"),
    ("scroll", SCROLL),
    ("natural", "libinput Natural Scrolling Enabled"),
    ("tap", "libinput Tapping Enabled"),
    ("drag", "libinput Tapping Drag Enabled"),
    ("typing", "libinput Disable While Typing Enabled"),
    ("horizontal", "libinput Horizontal Scroll Enabled"),
    ("drag_lock", "libinput Tapping Drag Lock Enabled"),
];

fn xinput(args: &[&str]) -> Option<String> {
    let output = timed_command("xinput")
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
        "natural" | "tap" | "drag" | "typing" | "horizontal" | "drag_lock" if n <= 1 => {
            Some(("int", n.to_string()))
        }
        _ => None,
    }
}

/// Session-local identity. Never persist an X server ID or a device node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    name: String,
    id: u16,
    node: Option<String>,
    product: Option<String>,
}

fn unique_names(list: &str) -> impl Iterator<Item = &str> {
    list.lines().filter(|name| {
        let lower = name.to_ascii_lowercase();
        !name.starts_with('-')
            && (lower.contains("touchpad") || lower.contains("trackpad"))
            && list.lines().filter(|entry| entry == name).take(2).count() == 1
    })
}

fn pad() -> Option<(String, String)> {
    let list = xinput(&["list", "--name-only"])?;
    unique_names(&list).find_map(|name| {
        let props = xinput(&["list-props", name])?;
        property(&props, "libinput Tapping Enabled")?;
        Some((name.to_owned(), props))
    })
}

fn target(name: &str, props: &str) -> Option<Target> {
    let id = xinput(&["list", "--id-only", name])?
        .trim()
        .parse::<u16>()
        .ok()?;
    (id > 1).then(|| Target {
        name: name.to_owned(),
        id,
        node: property(props, "Device Node").map(str::to_owned),
        product: property(props, "Device Product ID").map(str::to_owned),
    })
}

/// The view and its write target must describe the same discovery.
pub fn snapshot() -> (Option<Target>, HashMap<String, String>) {
    let mut values = HashMap::new();
    let Some((name, props)) = pad() else {
        return (None, values);
    };
    let found = target(&name, &props);
    values.insert("device.pad.name".into(), name);
    for &(key, prop) in PROPERTIES {
        if let Some(n) = property(&props, prop).and_then(|v| decode(key, v)) {
            values.insert(format!("device.pad.{key}"), n.to_string());
        }
    }
    (found, values)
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

fn target_still_matches(expected: &Target) -> bool {
    pad()
        .and_then(|(name, props)| target(&name, &props))
        .as_ref()
        == Some(expected)
}

pub fn set_if_current(
    expected: &Target,
    key: &str,
    value: &str,
    current: impl Fn() -> bool,
) -> Option<()> {
    if !current() {
        return None;
    }
    let (name, props) = pad()?;
    if &target(&name, &props)? != expected || !current() {
        return None;
    }
    let &(_, prop) = PROPERTIES.iter().find(|(k, _)| *k == key)?;
    let previous = decode(key, property(&props, prop)?)?;
    let wanted = value.parse::<u32>().ok()?;
    let (kind, raw) = encode(key, wanted)?;
    if previous == wanted {
        return Some(());
    }
    if key == "scroll" {
        if apply_scroll(&name, &raw).is_some()
            && current()
            && xset("mimshel", &scroll_path(&name), kind, &raw)
        {
            return Some(());
        }
        if current() && target_still_matches(expected) && current() {
            let _ = apply_scroll(&name, property(&props, SCROLL)?);
        }
        return None;
    }
    let path = format!(
        "/{}/Properties/{}",
        xfce_name(&name),
        prop.replace(' ', "_")
    );
    let old = xget("pointers", &path);
    if !current() || !xset("pointers", &path, kind, &raw) {
        return None;
    }
    // xfsettingsd applies this asynchronously. Check the actual property
    // before showing success. Do not retain a setting rejected by the driver.
    for _ in 0..5 {
        std::thread::sleep(std::time::Duration::from_millis(45));
        if current()
            && xinput(&["list-props", &name])
                .is_some_and(|p| property(&p, prop).and_then(|v| decode(key, v)) == Some(wanted))
            && current()
        {
            return Some(());
        }
    }
    // A concurrent edit can supersede this request before verification.
    if !current()
        || !target_still_matches(expected)
        || decode(key, &xget("pointers", &path)?) != Some(wanted)
        || !current()
    {
        return None;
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
    fn duplicate_names_are_not_unique_targets() {
        let list = "Virtual Touchpad\nMouse\nVirtual Touchpad\nSecond Trackpad\n";
        assert_eq!(unique_names(list).collect::<Vec<_>>(), ["Second Trackpad"]);
    }

    #[test]
    fn exact_property_and_per_device_names() {
        let props =
            "  libinput Accel Speed Default (32): 0.00000\n  libinput Accel Speed (31):\t-0.5000";
        assert_eq!(
            decode("speed", property(props, "libinput Accel Speed").unwrap()),
            Some(25)
        );
        assert_eq!(xfce_name("PAD:00 001A:2 Touchpad"), "PAD00_001A2_Touchpad");
        for (key, range) in [
            ("speed", 0..=100),
            ("scroll", 10..=50),
            ("natural", 0..=1),
            ("horizontal", 0..=1),
            ("drag_lock", 0..=1),
        ] {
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
