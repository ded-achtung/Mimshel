//! Run the real CLI against private files, with no access to session commands.
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;
use std::process::Command;

struct Profile(tempfile::TempDir);

impl Profile {
    fn new() -> Self {
        let p = Self(tempfile::tempdir().unwrap());
        for dir in [
            ".config/autostart",
            ".config/mimshel",
            ".local/bin",
            "cmd",
            "runtime",
        ] {
            fs::create_dir_all(p.path(dir)).unwrap();
        }
        symlink(env!("CARGO_BIN_EXE_mimshel"), p.path(".local/bin/mimshel")).unwrap();
        symlink("/usr/bin/date", p.path("cmd/date")).unwrap();
        for name in [
            "dconf",
            "pkill",
            "systemctl",
            "plank",
            "xfce4-panel",
            "xdg-mime",
            "dbus-send",
            "xss-lock",
        ] {
            p.stub(name, "exit 0");
        }
        p.stub(
            "setsid",
            r#"if [ "$2" = xss-lock ]; then : > "$HOME/watcher"; fi"#,
        );
        p.stub(
            "pgrep",
            r#"case "$*" in *xss-lock*) [ -f "$HOME/watcher" ] && echo 1234 ;; *) exit 1 ;; esac"#,
        );
        p.stub("xfconf-query", "exit 1");
        p.stub(
            "xrandr",
            "echo 'Screen 0: minimum 16 x 16, current 320 x 200, maximum 1920 x 1080'",
        );
        p
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    fn stub(&self, name: &str, body: &str) {
        let path = self.path("cmd").join(name);
        fs::write(
            &path,
            format!("#!/bin/sh\necho \"{name} $*\" >> \"$HOME/commands\"\n{body}\n"),
        )
        .unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    fn install_themes(&self) {
        for dir in [".themes/Colloid-Dark", ".local/share/icons/Colloid-Dark"] {
            fs::create_dir_all(self.path(dir)).unwrap();
            fs::write(
                self.path(dir).join("index.theme"),
                "[Icon Theme]\nName=Colloid-Dark\nDirectories=\n",
            )
            .unwrap();
        }
    }

    fn run(&self, args: &[&str], code: i32) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_mimshel"))
            .env_clear()
            .env("HOME", self.0.path())
            .env("LANG", "C.UTF-8")
            .env("PATH", self.path("cmd"))
            .env("XDG_SESSION_TYPE", "x11")
            .env("XDG_RUNTIME_DIR", self.path("runtime"))
            .env("MIMSHEL_LIGHTDM_DIR", self.0.path())
            .current_dir(self.0.path())
            .args(args)
            .output()
            .unwrap();
        let log = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.status.code(), Some(code), "{args:?}\n{log}");
        log
    }
}

#[test]
fn mandatory_apply_failures_are_reported_to_the_caller() {
    let p = Profile::new();
    p.stub("xdg-mime", "exit 7");
    for manager in ["mimshel", "thunar"] {
        let log = p.run(&["set", "parts.folders", manager], 1);
        assert!(log.contains("xdg-mime") && !log.contains("✔ Применено"));
    }
    let missing = p.path("absent.png");
    p.run(&["set", "look.wallpaper", missing.to_str().unwrap()], 1);
    let log = p.run(&["apply", "wallpaper"], 1);
    assert!(log.contains("absent.png") && !log.contains("✔ Применено"));
    p.run(&["set", "--no-apply", "look.wallpaper", "space"], 0);
    assert!(p.run(&["apply", "wallpaper"], 1).contains("last-image"));
    p.stub("xfconf-query", "exit 0");
    assert!(p.run(&["apply", "wallpaper"], 0).contains("✔ Применено"));
}

#[test]
fn corrupt_first_backup_requires_an_explicit_different_name() {
    let p = Profile::new();
    p.run(&["backup", "original"], 0);
    p.run(&["backup", "later"], 0);
    let root = p.path(".local/share/mimshel/backups");
    let mut entries: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    fs::write(entries[0].join("plank.dconf"), "fault").unwrap();
    let first = entries[0].file_name().unwrap().to_str().unwrap();
    let other = entries[1].file_name().unwrap().to_str().unwrap();
    let list = p.run(&["backups"], 0);
    assert!(list.contains(first) && list.contains(other) && list.contains('✘'));
    for args in [
        vec!["restore"],
        vec!["restore", "--dry-run"],
        vec!["restore", first],
    ] {
        assert!(p.run(&args, 1).contains(first));
    }
    assert!(p.run(&["restore", "--dry-run", other], 0).contains(other));
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
}

#[test]
fn rollback_follows_the_config_link_and_refreshes_the_good_copy() {
    let p = Profile::new();
    let linked = p.path(".config/mimshel/config.toml");
    let target = p.path(".config/my-settings.toml");
    let good = p.path(".local/state/mimshel/config.good.toml");
    let original = "[look]\nlanguage=\"ru\"\n";
    fs::write(&target, original).unwrap();
    symlink("../my-settings.toml", &linked).unwrap();
    p.run(&["backup", "link"], 0);
    p.run(&["set", "--no-apply", "look.language", "en"], 0);
    assert!(fs::read_to_string(&good).unwrap().contains("\"en\""));
    p.run(&["restore"], 0);
    assert!(linked.is_symlink());
    assert_eq!(fs::read_to_string(&target).unwrap(), original);
    assert_eq!(fs::read_to_string(good).unwrap(), original);
    fs::remove_file(&target).unwrap();
    p.run(&["config"], 0);
    assert!(linked.is_symlink());
    assert!(fs::read_to_string(target).unwrap().contains("\"ru\""));
}

#[test]
fn rollback_only_clears_outgoing_window_bindings() {
    for saved in [true, false] {
        let p = Profile::new();
        p.stub(
            "xfconf-query",
            r#"case "$*" in
            *' -l') echo '/xfwm4/custom/<Super>Right' ;;
            *' -p /xfwm4/custom/<Super>Right') echo 'tile_right_key' ;;
            *' -r') exit 0 ;;
            *) exit 1 ;;
        esac"#,
        );
        let marker = p.path(".local/share/mimshel/window-keys");
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        if saved {
            fs::write(&marker, "Right").unwrap();
        }
        p.run(&["backup", "keys"], 0);
        if saved {
            fs::remove_file(&marker).unwrap();
        } else {
            fs::write(&marker, "Right").unwrap();
        }
        p.run(&["restore"], 0);
        let calls = fs::read_to_string(p.path("commands")).unwrap();
        assert_eq!(calls.contains("/xfwm4/custom/<Super>Right -r"), !saved);
        assert_eq!(
            fs::read_to_string(marker).unwrap_or_default(),
            if saved { "Right" } else { "" }
        );
    }
}

#[test]
fn reject_mixed_preview_before_any_side_effects() {
    let p = Profile::new();
    for args in [
        ["apply", "greeter", "service", "--dry-run"],
        ["apply", "--dry-run", "folders", "greeter"],
        ["apply", "service", "--dry-run", "greeter"],
    ] {
        p.run(&args, 2);
    }
    assert!(!p.path("commands").exists());
    assert!(!p.path(".config/autostart/mimshel.desktop").exists());
    fs::write(
        p.path("lightdm.conf"),
        "[Seat:*]\ngreeter-session=lightdm-slick-greeter\n",
    )
    .unwrap();
    p.install_themes();
    p.run(&["apply", "greeter", "--dry-run"], 0);
    assert_eq!(fs::read_dir(p.path(".config/mimshel")).unwrap().count(), 0);
    assert!(!p.path(".local/state/mimshel/config.good.toml").exists());
}

#[test]
fn folder_arguments_survive_the_fallback_to_thunar() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt, time::Duration};
    let p = Profile::new();
    p.stub("thunar", r#"printf %s "$1" > "$HOME/received""#);
    let raw = p.path("dir").join(OsStr::from_bytes(b"old-\xff"));
    fs::create_dir_all(&raw).unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_mimshel"))
        .env_clear()
        .env("HOME", p.0.path())
        .env("PATH", p.path("cmd"))
        .env("XDG_RUNTIME_DIR", p.path("runtime"))
        .arg("folder")
        .arg(&raw)
        .status()
        .unwrap();
    assert!(status.success());
    for _ in 0..200 {
        if fs::read(p.path("received")).is_ok_and(|bytes| bytes == raw.as_os_str().as_bytes()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("Thunar did not receive the selected directory");
}

#[test]
fn original_precedes_first_activation_and_a_deferred_choice_is_not_a_running_shell() {
    for deferred in [false, true] {
        let p = Profile::new();
        if deferred {
            p.run(&["set", "--no-apply", "parts.folders", "mimshel"], 0);
            p.run(&["apply", "folders"], 0);
        } else {
            p.run(&["set", "parts.folders", "mimshel"], 0);
        }
        let startup = p.path(".config/autostart/mimshel.desktop");
        assert!(startup.exists());
        p.run(&["backup", "active"], 0);
        let backups = fs::read_dir(p.path(".local/share/mimshel/backups")).unwrap();
        for dir in backups {
            let dir = dir.unwrap().path();
            if dir
                .file_name()
                .unwrap()
                .to_string_lossy()
                .ends_with("-active")
            {
                assert_eq!(fs::read(dir.join("had/mimshel.desktop")).unwrap(), b"yes");
                let name = dir.file_name().unwrap().to_str().unwrap();
                assert!(
                    p.run(&["restore", "--dry-run", name], 0)
                        .contains("mimshel apply")
                );
            } else {
                assert_eq!(fs::read(dir.join("had/mimshel.desktop")).unwrap(), b"no");
            }
        }
        fs::write(p.path("commands"), "").unwrap();
        p.run(&["restore"], 0);
        assert!(!startup.exists());
        assert!(
            !fs::read_to_string(p.path("commands"))
                .unwrap()
                .lines()
                .any(|l| l.starts_with("setsid ") && l.ends_with("mimshel daemon"))
        );
        if !deferred {
            let text = fs::read_to_string(p.path(".config/mimshel/config.toml")).unwrap();
            assert!(!mimshel_core::config::Config::from_toml(&text).folders);
        }
    }
}

#[test]
fn restoring_an_active_shell_keeps_the_saved_plank_launchers() {
    let p = Profile::new();
    p.install_themes();
    p.stub(
        "xfconf-query",
        r#"case "$*" in *' -s '*|*' -r'*) exit 0 ;; *) exit 1 ;; esac"#,
    );
    p.run(&["set", "parts.folders", "mimshel"], 0);
    let desktop = p.path(".config/autostart/plank.desktop");
    let launcher = p.path(".config/plank/dock1/launchers/my.dockitem");
    let custom = "[Desktop Entry]\nType=Application\nName=Plank\nExec=plank -n mydock\n";
    fs::create_dir_all(launcher.parent().unwrap()).unwrap();
    fs::write(&launcher, "custom icon").unwrap();
    fs::write(&desktop, custom).unwrap();
    p.run(&["backup", "active"], 0);
    let saved = fs::read_dir(p.path(".local/share/mimshel/backups"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|name| name.ends_with("-active"))
        .unwrap();
    p.run(&["restore"], 0);
    assert!(!launcher.exists());
    assert!(!desktop.exists());
    for (status, code) in [("exit 0", 0), ("exit 7", 1)] {
        p.stub("xdg-mime", status);
        fs::write(p.path("commands"), "").unwrap();
        p.run(&["restore", &saved], code);
        assert!(p.path(".config/autostart/mimshel.desktop").is_file());
        assert_eq!(fs::read_to_string(&desktop).unwrap(), custom);
        assert_eq!(fs::read_to_string(&launcher).unwrap(), "custom icon");
        let calls = fs::read_to_string(p.path("commands")).unwrap();
        assert!(!calls.contains("dconf write /net/launchpad/plank/"));
        assert_eq!(calls.matches("setsid -f plank\n").count(), 1);
        fs::remove_file(&desktop).unwrap();
        fs::remove_file(&launcher).unwrap();
    }
}

#[test]
fn rollback_restores_plank_file_mode_link_or_absence() {
    for kind in ["file", "link", "absent"] {
        let p = Profile::new();
        let path = p.path(".config/autostart/plank.desktop");
        let data = b"[Desktop Entry]\nType=Application\nName=Plank\nExec=plank -n mydock\n";
        match kind {
            "file" => {
                fs::write(&path, data).unwrap();
                fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
            }
            "link" => symlink("../plank-custom.desktop", &path).unwrap(),
            _ => {}
        }
        p.run(&["backup", "before"], 0);
        p.run(&["set", "parts.dock", "mimshel"], 0);
        assert!(path.symlink_metadata().is_err());
        fs::write(&path, "temporary").unwrap();
        p.run(&["restore", "--dry-run"], 0);
        assert_eq!(fs::read(&path).unwrap(), b"temporary");
        p.run(&["restore"], 0);
        let config = fs::read_to_string(p.path(".config/mimshel/config.toml")).unwrap();
        assert!(!mimshel_core::config::Config::from_toml(&config).dock);
        match kind {
            "file" => {
                assert_eq!(fs::read(&path).unwrap(), data);
                assert_eq!(
                    fs::metadata(path).unwrap().permissions().mode() & 0o777,
                    0o640
                );
            }
            "link" => assert_eq!(
                fs::read_link(path).unwrap(),
                PathBuf::from("../plank-custom.desktop")
            ),
            _ => assert!(path.symlink_metadata().is_err()),
        }
    }
}

#[test]
fn first_wallpaper_change_has_a_rollback_point_before_touching_xfce() {
    let p = Profile::new();
    let config = p.path(".config/mimshel/config.toml");
    let original = "[look]\nwallpaper = 'live:meteor'\n";
    fs::write(&config, original).unwrap();
    let backups = p.path(".local/share/mimshel/backups");
    p.stub("xfconf-query", "exit 0");
    p.stub("dconf", "exit 1");
    p.run(&["set", "look.wallpaper", "space"], 1);
    assert_eq!(fs::read_to_string(&config).unwrap(), original);
    assert!(
        !fs::read_to_string(p.path("commands"))
            .unwrap()
            .contains("/backdrop/")
    );
    p.stub("dconf", "exit 0");
    p.run(&["set", "look.wallpaper", "space"], 0);
    let list = fs::read_dir(backups)
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(list.len(), 1);
    let snapshot = list[0].path();
    assert_eq!(
        fs::read_to_string(snapshot.join("shell-config.toml")).unwrap(),
        original
    );
    assert_eq!(
        fs::read_to_string(snapshot.join("had/xfconf")).unwrap(),
        "no"
    );
    assert!(
        fs::read_to_string(p.path("commands"))
            .unwrap()
            .contains("last-image")
    );
    let later = p.path(".config/xfce4/xfconf/xfce-perchannel-xml");
    fs::create_dir_all(&later).unwrap();
    fs::write(later.join("other.xml"), "user").unwrap();
    p.run(&["restore"], 0);
    assert_eq!(fs::read_to_string(later.join("other.xml")).unwrap(), "user");

    let deferred = Profile::new();
    deferred.stub("dconf", "exit 1");
    deferred.run(&["set", "--no-apply", "look.wallpaper", "space"], 0);
    assert!(!deferred.path(".local/share/mimshel/backups").exists());
}

#[test]
fn rollback_replaces_the_link_without_writing_to_another_profile() {
    let p = Profile::new();
    let path = p.path(".config/mimeapps.list");
    let other = p.path("other-profile");
    fs::write(&path, "original").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    p.run(&["backup", "original"], 0);
    fs::remove_file(&path).unwrap();
    fs::write(&other, "different").unwrap();
    symlink("../other-profile", &path).unwrap();
    p.run(&["restore", "--dry-run"], 0);
    assert!(path.is_symlink());
    p.run(&["restore"], 0);
    assert!(path.symlink_metadata().unwrap().is_file());
    assert_eq!(fs::read(&path).unwrap(), b"original");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert_eq!(fs::read(&other).unwrap(), b"different");

    let previous = fs::read_dir(p.path(".local/share/mimshel/backups"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|name| name.ends_with("-before-restore"))
        .unwrap();
    p.run(&["restore", &previous], 0);
    assert_eq!(
        fs::read_link(path).unwrap(),
        PathBuf::from("../other-profile")
    );
    assert_eq!(fs::read(other).unwrap(), b"different");
}

#[test]
fn rollback_restores_broken_links_and_removes_links_that_were_absent() {
    let p = Profile::new();
    let path = p.path(".config/mimeapps.list");
    let cursor = p.path(".local/share/icons/default/index.theme");
    symlink("../missing", &path).unwrap();
    p.run(&["backup"], 0);
    fs::remove_file(&path).unwrap();
    fs::write(&path, "after").unwrap();
    fs::create_dir_all(cursor.parent().unwrap()).unwrap();
    symlink("never-existed", &cursor).unwrap();
    p.run(&["restore"], 0);
    assert_eq!(fs::read_link(path).unwrap(), PathBuf::from("../missing"));
    assert!(!p.path("missing").exists());
    assert!(!cursor.is_symlink());
}

#[test]
fn linked_plank_root_preserves_the_link_and_does_not_overwrite_a_different_tree() {
    let p = Profile::new();
    let plank = p.path(".config/plank");
    let target = p.path("dock-profile");
    let other = p.path("other-dock");
    let sibling = p.path(".dock-profile.mimshel-old");
    fs::write(&sibling, "unrelated").unwrap();
    fs::create_dir(&target).unwrap();
    fs::create_dir(&other).unwrap();
    fs::write(target.join("item"), "old").unwrap();
    fs::write(other.join("item"), "other").unwrap();
    symlink("../dock-profile", &plank).unwrap();
    p.run(&["backup"], 0);
    fs::write(target.join("item"), "changed").unwrap();
    p.run(&["restore"], 0);
    assert_eq!(
        fs::read_link(&plank).unwrap(),
        PathBuf::from("../dock-profile")
    );
    assert_eq!(fs::read(target.join("item")).unwrap(), b"old");
    assert_eq!(fs::read(&sibling).unwrap(), b"unrelated");
    fs::remove_file(&plank).unwrap();
    symlink("../other-dock", &plank).unwrap();
    p.run(&["restore"], 0);
    assert_eq!(
        fs::read_link(&plank).unwrap(),
        PathBuf::from("../dock-profile")
    );
    assert_eq!(fs::read(other.join("item")).unwrap(), b"other");
    fs::remove_file(&plank).unwrap();
    fs::create_dir(&plank).unwrap();
    p.run(&["restore"], 0);
    assert_eq!(
        fs::read_link(&plank).unwrap(),
        PathBuf::from("../dock-profile")
    );
}

#[test]
fn invalid_toml_is_preserved_but_never_treated_as_an_original() {
    let p = Profile::new();
    let config = p.path(".config/mimshel/config.toml");
    let bad = "[look\nbroken";
    fs::write(&config, bad).unwrap();
    p.run(&["backup", "bad"], 0);
    let root = p.path(".local/share/mimshel/backups");
    let broken = fs::read_dir(&root).unwrap().next().unwrap().unwrap().path();
    assert_eq!(
        fs::read_to_string(broken.join("shell-config.toml")).unwrap(),
        bad
    );
    let list = p.run(&["backups"], 0);
    assert!(list.contains("✘") && list.contains("-bad"));
    fs::write(&config, "[look]\nwallpaper = 'space'\n").unwrap();
    p.stub("xfconf-query", "exit 0");
    p.run(&["set", "look.wallpaper", "waves"], 0);
    let good = fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|name| name.ends_with("-original"))
        .unwrap();
    p.run(&["restore", "--dry-run"], 1);
    p.run(&["restore"], 1);
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
    fs::write(&config, bad).unwrap();
    p.run(&["restore", &good], 0);
    assert!(fs::read_to_string(config).unwrap().contains("space"));
}

#[test]
fn legacy_backup_refuses_ambiguous_link_before_session_changes() {
    let p = Profile::new();
    let mime = p.path(".config/mimeapps.list");
    fs::write(&mime, "old").unwrap();
    p.run(&["backup"], 0);
    let root = p.path(".local/share/mimshel/backups");
    let snapshot = fs::read_dir(&root).unwrap().next().unwrap().unwrap().path();
    // Simulate the unversioned format with no information on root links.
    for file in ["version", "sha256", "had/xfconf", "had/plank-config"] {
        fs::remove_file(snapshot.join(file)).unwrap();
    }
    fs::rename(&mime, p.path("custom")).unwrap();
    symlink("../custom", &mime).unwrap();
    fs::write(p.path("commands"), "").unwrap();
    for args in [vec!["restore", "--dry-run"], vec!["restore"]] {
        assert!(p.run(&args, 1).contains("Старая копия"));
    }
    assert_eq!(fs::read(p.path("commands")).unwrap(), b"");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    assert!(mime.is_symlink());
    fs::remove_file(&mime).unwrap();
    p.run(&["restore"], 0);
    assert_eq!(fs::read(mime).unwrap(), b"old");
}

#[test]
fn a_redirected_intermediate_link_never_receives_an_unrelated_snapshot() {
    let p = Profile::new();
    let root = p.path(".config/plank");
    let selector = p.path("active");
    for name in ["one", "two"] {
        fs::create_dir(p.path(name)).unwrap();
        fs::write(p.path(name).join("item"), name).unwrap();
    }
    symlink("one", &selector).unwrap();
    symlink("../active", &root).unwrap();
    p.run(&["backup"], 0);
    fs::remove_file(&selector).unwrap();
    symlink("two", &selector).unwrap();
    p.run(&["restore"], 0);
    assert_eq!(fs::read_link(root).unwrap(), PathBuf::from("../active"));
    assert_eq!(fs::read(p.path("two/item")).unwrap(), b"two");
}

#[test]
fn notify_preserves_the_original_entry_and_later_edits() {
    for linked in [false, true] {
        let p = Profile::new();
        let path = p.path(".config/autostart/xfce4-notifyd.desktop");
        let target = p.path(".config/notify.desktop");
        fs::write(&target, "Personal").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o751)).unwrap();
        if linked {
            symlink("../notify.desktop", &path).unwrap();
        } else {
            fs::copy(&target, &path).unwrap();
        }
        p.run(&["set", "parts.notify", "mimshel"], 0);
        p.run(&["apply", "notify"], 0);
        assert!(fs::read_to_string(&path).unwrap().contains("Hidden=true"));
        p.run(&["set", "parts.notify", "xfce"], 0);
        assert_eq!(path.is_symlink(), linked);
        assert_eq!(fs::read_to_string(&path).unwrap(), "Personal");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o751
        );
        p.run(&["set", "parts.notify", "mimshel"], 0);
        p.run(&["restore"], 0);
        assert_eq!(path.is_symlink(), linked);
        assert_eq!(fs::read_to_string(&path).unwrap(), "Personal");
        p.run(&["set", "parts.notify", "mimshel"], 0);
        let edited = fs::read_to_string(&path).unwrap() + "Comment=Personal\n";
        fs::write(&path, &edited).unwrap();
        assert!(p.run(&["restore"], 0).contains("вручную"));
        assert_eq!(fs::read_to_string(&path).unwrap(), edited);
    }
}

#[test]
fn switched_xfce_parent_stops_before_writing_even_for_absent_directories() {
    for existing in [false, true] {
        let p = Profile::new();
        let link = p.path(".config/xfce4");
        let dir = "xfconf/xfce-perchannel-xml";
        fs::create_dir(p.path("one")).unwrap();
        if existing {
            fs::create_dir_all(p.path("one").join(dir)).unwrap();
        }
        let other = p.path("two").join(dir);
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("session.xml"), "untouched").unwrap();
        symlink("../one", &link).unwrap();
        p.run(&["backup"], 0);
        fs::remove_file(&link).unwrap();
        symlink("../two", &link).unwrap();
        fs::write(p.path("commands"), "").unwrap();
        for args in [vec!["restore", "--dry-run"], vec!["restore"]] {
            assert!(p.run(&args, 1).contains("Изменился каталог"));
        }
        assert_eq!(fs::read(other.join("session.xml")).unwrap(), b"untouched");
        assert_eq!(fs::read(p.path("commands")).unwrap(), b"");
    }
}

#[test]
fn config_switch_is_rejected_before_touching_the_session() {
    for linked in [false, true] {
        let p = Profile::new();
        let path = p.path(".config/mimshel/config.toml");
        let target = p.path("other.toml");
        let link = p.path("profile");
        fs::write(&target, "[look]\nlanguage='en'\n").unwrap();
        fs::write(p.path("original.toml"), "[look]\nlanguage='ru'\n").unwrap();
        symlink("original.toml", &link).unwrap();
        if linked {
            symlink("../../profile", &path).unwrap();
        }
        p.run(&["backup"], 0);
        fs::remove_file(&link).unwrap();
        symlink("other.toml", &link).unwrap();
        if !linked {
            symlink("../../profile", &path).unwrap();
        }
        fs::write(p.path("commands"), "").unwrap();
        for args in [vec!["restore", "--dry-run"], vec!["restore"]] {
            assert!(p.run(&args, 1).contains("Изменилось назначение"));
        }
        assert_eq!(fs::read(target).unwrap(), b"[look]\nlanguage='en'\n");
        assert_eq!(fs::read(p.path("commands")).unwrap(), b"");
    }
}

#[test]
fn restore_rejects_all_extra_arguments_before_selecting_a_copy() {
    let p = Profile::new();
    p.run(&["backup", "original"], 0);
    let root = p.path(".local/share/mimshel/backups");
    let name = fs::read_dir(&root)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name()
        .into_string()
        .unwrap();
    fs::write(p.path("commands"), "").unwrap();
    for args in [
        vec!["restore", &name, "--dryrun"],
        vec!["restore", "-n", &name],
        vec!["restore", &name, "extra"],
        vec!["restore", "--dry-run", &name, "--dry-run"],
        vec!["restore", ""],
    ] {
        assert!(p.run(&args, 2).contains("Использование"));
    }
    assert_eq!(fs::read(p.path("commands")).unwrap(), b"");
    for args in [
        vec!["restore", "--dry-run", &name],
        vec!["restore", &name, "--dry-run"],
    ] {
        p.run(&args, 0);
    }
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

#[test]
fn lock_keeps_the_stock_saver_until_xfce_and_the_watcher_are_ready() {
    if mimshel_setup::lock::pam_service().is_none() {
        return;
    }
    for failure in ["all", "one", "launcher", "watcher", "bus", "none"] {
        let p = Profile::new();
        p.stub(
            "xfconf-query",
            match failure {
                "all" => "exit 7",
                "one" => r#"case "$*" in *dpms-enabled*) exit 7 ;; *) exit 0 ;; esac"#,
                _ => "exit 0",
            },
        );
        if failure == "launcher" {
            p.stub("setsid", "exit 1");
        }
        if failure == "watcher" {
            p.stub("pgrep", "exit 1");
        }
        let service = p.path(".local/share/dbus-1/services/org.xfce.ScreenSaver.service");
        if failure == "bus" {
            fs::create_dir_all(service.parent().unwrap()).unwrap();
            symlink("../personal.service", &service).unwrap();
            p.stub("dbus-send", "exit 7");
        }
        let success = failure == "none";
        let result = p.run(&["apply", "lock"], if success { 0 } else { 1 });
        let calls = fs::read_to_string(p.path("commands")).unwrap();
        if failure == "bus" {
            assert_eq!(
                fs::read_link(&service).unwrap(),
                PathBuf::from("../personal.service")
            );
        }
        assert_eq!(
            calls
                .lines()
                .filter(|l| l.starts_with("xfconf-query ") && l.contains(" -s "))
                .count(),
            9
        );
        if matches!(failure, "all" | "one") {
            assert!(result.contains("dpms-enabled"));
        }
        assert_eq!(
            p.path(".config/autostart/xfce4-screensaver.desktop")
                .exists(),
            success
        );
        assert_eq!(
            calls
                .lines()
                .any(|l| l.starts_with("pkill ") && l.contains("xfce4-screensaver")),
            success
        );
        assert_eq!(result.contains("✔ Применено"), success);
    }
}

#[test]
fn legacy_plank_siblings_are_reported_and_left_intact() {
    let p = Profile::new();
    fs::create_dir(p.path(".config/plank")).unwrap();
    p.run(&["backup"], 0);
    let sibling = p.path(".config/.plank.mimshel-old");
    fs::create_dir(&sibling).unwrap();
    fs::write(sibling.join("launcher"), "keep").unwrap();
    let link = p.path(".config/.plank.mimshel-new");
    symlink("missing", &link).unwrap();
    for args in [vec!["restore", "--dry-run"], vec!["restore"]] {
        let log = p.run(&args, 0);
        assert!(log.contains(".plank.mimshel-old") && log.contains(".plank.mimshel-new"));
        assert_eq!(fs::read(sibling.join("launcher")).unwrap(), b"keep");
        assert!(link.is_symlink());
    }
}

#[test]
fn preview_reads_legacy_backups_without_migrating_any_directories() {
    fn snapshot(root: &std::path::Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
        let mut files = std::collections::BTreeMap::new();
        let mut dirs = vec![root.to_path_buf()];
        while let Some(dir) = dirs.pop() {
            for e in fs::read_dir(dir).unwrap() {
                let path = e.unwrap().path();
                if path == root.join("commands") {
                    continue;
                } // Fixture log for read-only Xfce queries.
                let data = if path.is_symlink() {
                    fs::read_link(&path)
                        .unwrap()
                        .as_os_str()
                        .as_encoded_bytes()
                        .to_vec()
                } else if path.is_dir() {
                    dirs.push(path.clone());
                    Vec::new()
                } else {
                    fs::read(&path).unwrap()
                };
                files.insert(path, data);
            }
        }
        files
    }
    let p = Profile::new();
    p.run(&["backup", "original"], 0);
    let old = p.path(".local/share/macos-look/backups");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::rename(p.path(".local/share/mimshel/backups"), &old).unwrap();
    fs::create_dir_all(p.path(".local/state/shell")).unwrap();
    fs::write(p.path(".local/state/shell/config.good.toml"), "[look]\n").unwrap();
    let before = snapshot(p.0.path());
    assert!(p.run(&["restore", "--dry-run"], 0).contains("macos-look"));
    assert_eq!(snapshot(p.0.path()), before);
    p.run(&["restore"], 0);
    assert!(!old.exists());
    assert!(p.path(".local/share/mimshel/backups").is_dir());
}

#[test]
fn active_notify_snapshot_retains_the_original_for_a_later_disable() {
    let p = Profile::new();
    p.install_themes();
    p.stub(
        "xfconf-query",
        r#"case "$*" in *' -s '*|*' -r'*) exit 0 ;; *) exit 1 ;; esac"#,
    );
    let path = p.path(".config/autostart/xfce4-notifyd.desktop");
    symlink("../custom-notify.desktop", &path).unwrap();
    p.run(&["set", "parts.notify", "mimshel"], 0);
    p.run(&["backup", "active"], 0);
    let name = fs::read_dir(p.path(".local/share/mimshel/backups"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|n| n.ends_with("-active"))
        .unwrap();
    p.run(&["restore"], 0);
    assert!(path.is_symlink());
    p.run(&["restore", &name], 0);
    assert!(fs::read_to_string(&path).unwrap().contains("Hidden=true"));
    p.run(&["set", "parts.notify", "xfce"], 0);
    assert_eq!(
        fs::read_link(path).unwrap(),
        PathBuf::from("../custom-notify.desktop")
    );
}
