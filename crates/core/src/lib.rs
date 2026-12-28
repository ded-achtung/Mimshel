//! Общая модель оболочки: то, что не зависит ни от окон, ни от файлов.

pub mod config;
pub mod crash;
pub mod dates;
pub mod doctor_texts;
pub mod i18n;
pub mod input;
pub mod keyboard;
pub mod names;
pub mod search;
pub mod shortcuts;
pub mod theme;
pub mod trackpad;
pub mod uri;
pub mod wallpaper;
pub mod windows;

/// Package version and source revision, when available at build time.
pub const VERSION: &str = env!("MIMSHEL_BUILD_VERSION");
