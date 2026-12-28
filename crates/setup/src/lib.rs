//! Установка и проверка системы (раньше — скрипт macos-look, с 24.10.2026
//! полностью здесь): проверка (`mimshel doctor`), включение частей и оформление
//! (`mimshel apply`), сторож блокировки (`mimshel lock`), пункты главного меню
//! (`mimshel action`), копии настроек и откат (`mimshel backup`, `mimshel restore`).

pub mod actions;
pub mod backup;
pub mod config_store;
pub mod crash;
pub mod displays;
pub mod doctor;
pub mod greeter;
pub mod gtk_fixes;
pub mod gtk_links;
pub mod kept;
pub mod keyboards;
pub mod lock;
pub mod movie;
pub mod parts;
pub mod paths;
pub mod playback;
pub mod png_icons;
pub mod report;
pub mod shortcuts;
mod sys;
pub mod terminal;
pub mod themes;
pub mod trackpad;
pub mod window_keys;

/// Progress output must never abort a restore or trigger the panic reporter
/// when a reader such as head has already exited.
pub fn cli_output(args: std::fmt::Arguments<'_>) {
    use std::io::{self, Write};
    if let Err(error) = io::stdout().lock().write_fmt(args)
        && error.kind() != io::ErrorKind::BrokenPipe
    {
        let _ = writeln!(io::stderr().lock(), "Ошибка вывода команды: {error}");
    }
}

#[macro_export]
macro_rules! cli_println {
    () => { $crate::cli_output(format_args!("\n")) };
    ($($arg:tt)*) => { $crate::cli_output(format_args!("{}\n",format_args!($($arg)*))) };
}
