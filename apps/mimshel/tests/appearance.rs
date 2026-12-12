//! Render in separate processes because display scale is process-wide.
use std::process::Command;
use tiny_skia::Pixmap;

#[test]
fn native_surfaces_use_the_selected_theme_at_fractional_scales() {
    let base = tempfile::tempdir().unwrap();
    let home = base.path();
    let folder = home.join("Книга");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("Пролог.md"), "# Пролог\nПример текста.").unwrap();
    let config = home.join("config.toml");
    let image = home.join("frame.png");
    for (mode, scale, lang) in [
        ("dark", 1.0, "ru"),
        ("light", 1.25, "en"),
        ("light", 1.5, "ru"),
    ] {
        std::fs::write(
            &config,
            format!(
                "[look]\nlanguage='{lang}'\nappearance='{mode}'\naccent='teal'\ndensity='compact'\n"
            ),
        )
        .unwrap();
        for (command, page, w, h) in [
            ("folder", folder.to_str().unwrap(), 900, 560),
            ("settings", "appearance", 820, 580),
        ] {
            let result = Command::new(env!("CARGO_BIN_EXE_mimshel"))
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("HOME", home)
                .env("XDG_RUNTIME_DIR", home)
                .env("MIMSHEL_CONFIG", &config)
                .env("MIMSHEL_SCALE", scale.to_string())
                .env("MIMSHEL_PREVIEW", "1")
                .args(["snapshot", command, page])
                .arg(&image)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let pm = Pixmap::load_png(&image).unwrap();
            assert_eq!(pm.width(), mimshel_render::to_px(w, scale));
            assert_eq!(pm.height(), mimshel_render::to_px(h, scale));
            let bg = pm.pixel(3, 3).unwrap();
            assert_eq!(bg.alpha(), 255);
            assert_eq!(bg.red() > 160, mode == "light", "{command} at {scale}");
            // Both the preview toggle and the settings switch have a teal tint.
            assert!(
                pm.pixels()
                    .iter()
                    .any(|c| c.green() > c.red().saturating_add(16) && c.green() > c.blue())
            );
        }
    }
}
