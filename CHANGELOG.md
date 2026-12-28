# Changelog

Kept since the first public alpha. **Mimshel** became the project name after the first alpha tag, which still used the working name `shell`. Entries before v0.0.2 are in Russian.

## [Unreleased]

## [v0.0.9-alpha] — 2026-12-28

Mimshel now takes screenshots, plays video wallpapers and lets you assign
swipes per application. The main package targets X11 and Xfce. The
experimental Wayland compositor runs in a separate window on X11.

### Desktop and settings

- Press Print or run `mimshel screenshot` to capture a screen, window or
  region. Save a PNG, copy it, or do both. Existing installations can
  enable the shortcuts with `mimshel apply screenshot`.
- Choose animated scenes, local photos and videos or browse the wallpaper
  catalog. Video playback can pause on battery or behind maximized windows.
- Pin up to six favorite settings, enter exact slider values and use Ctrl+Z
  to undo supported edits. Review proposed repairs in Diagnostics.
- Override individual three- and four-finger swipes for an application.
  Pinch and swipe sensitivity are independent. The Test tab shows the
  detected gesture without running its action. Show Desktop also works
  from Apps and the window overview.

### Files, dock and recovery

- Sort files by name, size or modification date. Each tab remembers its
  filter, selection and scroll position. Select multiple files and press F2
  to preview a batch rename. Ctrl+Z undoes the last rename in that tab.
- Cross-device moves verify the copy and recheck the source before removing
  originals. Backup and restore preserve symbolic links and reject changed
  destinations. Preview a restore with `mimshel restore --dry-run NAME`.
- Scroll through a crowded dock, cancel a drag with Escape and use the
  keyboard to select a window. With X11 compositing off, covered windows
  have an icon and title in place of an unreadable preview.
- Diagnostics checks the running X11 compositor separately from the saved
  Xfwm4 setting. The offline installer uses the theme revisions, manifests
  and lockfile from the same commit.

### D-Bus

- Updated zbus to 5.19.1 for [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html).

### Experimental Wayland compositor

- A stationary pointer follows the visible window after minimize and restore.
  Resizing respects application limits and reserved panel space. Floating
  windows stay reachable when the display shrinks.
- Fullscreen hides the top panel and restores the previous window mode on
  exit. Smart dock hiding follows the active window as it moves.
- Waiting for the next frame after an empty commit leaves the event loop
  available for other clients.

## [v0.0.8-alpha] — 2026-12-13

This alpha adds trackpad gestures, a window overview, tabbed folders and
searchable settings. The Linux x86_64 package targets X11 and Xfce.
The experimental Wayland compositor is available in the source tree.

### New

- Trackpad settings now preview and reassign ten gestures on X11.
  Swipes left, right and down with four fingers start unassigned.
  The Test tab shows button counts, the last press duration and scroll
  directions for the trackpad or mouse inside its test area.
  Sensitivity and gesture bindings apply without restarting the shell.
  Pointer and scrolling controls use the device's Xfce preferences.
- Swipe up with three fingers or run `mimshel overview` to choose an open
  window. The overview keeps thumbnails only while it is open.
- The on-screen indicator shows volume, mute and brightness changes.
- On X11 the menu bar highlights the current desktop. Click a number
  to switch workspaces. When space is tight it shows the current number
  and total. The indicator disappears when there is only one workspace.
- Appearance now offers light and dark colors, four accents, compact spacing
  and an animation switch. The file manager, settings, dock, popups, on-screen
  indicators and notifications use the shared colors.
- In a folder, click an ancestor in the path to go there. Ctrl+L edits the path.
  Ctrl+D pins or unpins the current folder. Ctrl+T opens a tab. Ctrl+Tab and
  Ctrl+Shift+Tab switch tabs. Ctrl+W closes the tab or the last window.
- Press Space to preview the selected text, Markdown, JPEG or PNG file.
  A preview reads up to 4,096 characters or a bounded image and skips symlinks.
  Ctrl+Z reverses the last rename in that window if the file is unchanged
  and its old name is still free.
- The dock shows window counts, transfer progress and progress from apps
  using LauncherEntry. Dock animation follows the primary X11 display up to
  165 Hz. The event loop handles animation and thumbnail timers.
- Choose a theme, accent and spacing from previews in System Settings.
  Ctrl+F finds matching controls and colors. Use the arrow keys and Enter
  to open a result. An arrow marks pages that open another window.
- Diagnostics shows the last check time, totals by component and expandable
  results. Issues appear first with repair hints. Choose All checks to see
  passing items. Repair requires confirmation and runs the checks again.
- On X11, Keyboard Shortcuts shows Xfce actions on an interactive keyboard.
  Select an action and click keys or record a chord. Save checks for conflicts
  across programs and the window manager. Escape cancels the edit.
- Settings now links to Xfce autostart and shows CPU, memory, GPU, sound
  input and output and power profiles on the Devices page where supported.
  Device discovery runs in the background.
- On Xfwm, enable the optional Keyboard shortcuts to tile windows with
  Super+arrows and Super+Home, End, Page Up or Page Down. Super+1 through
  Super+4 select available workspaces. Occupied shortcuts are skipped.
- On X11, a full-screen foreground window can pause Wallpaper Animator
  videos through their mpv sockets. Mimshel resumes only the videos it paused.
  The switch is under Appearance and is enabled by default.

### Fixed

- Apps and the window overview now accept trackpad swipes while open.
  Returning to the desktop from either panel keeps minimized windows hidden.
- Copy, cut and drag operations preserve Unix filenames that contain invalid UTF-8.
  A file created at the destination during a staged copy is protected from replacement.
- Renaming a file keeps the shell responsive. Folder windows distinguish empty
  directories from incomplete or unreadable listings. Press F5 to retry.
- Settings backups include checksums. Restore rejects incomplete snapshots.
  Setup reports configuration write failures and keeps the running service
  alive when it cannot write the autostart entry.

## [v0.0.7-alpha] — 2026-12-03

The seventh alpha includes a compact file list, live updates to the desktop during file transfers,
and clearer diagnostics for Xfce sessions. The X11 shell is the packaged desktop. The experimental
Wayland compositor can be built from source.

### New

- Folder windows can switch between the icon grid (Ctrl+1) and a compact list with file sizes
  (Ctrl+2). The selection follows the same files when switching views.
- `mimshel --version` and diagnostic reports include the source revision when available.

- **Desktop icons over a video wallpaper.** With another program's wallpaper running
  (such as Wallpaper Animator from Steam), its window used to cover the desktop icons.
  Now the desktop draws only the icons over that video and keeps them above the
  program's window, also after the program restarts its window; the window in use keeps
  the keyboard focus.

- **A build that cannot start no longer leaves the desktop bare.** Once the service has
  run for a minute, the guard keeps a copy of that build
  (`~/.local/state/mimshel/kept-build/`). If a newly installed build crashes five times
  in a row right after its start, the guard starts the kept one instead of giving up,
  says so in a notification, and goes back to the installed file as soon as another
  build is put there. `mimshel doctor` shows when the kept build is the one running.
  The lock screen is not covered: it has its own guard.
- **Status page in System Settings** (`mimshel settings health`): every check of
  `mimshel doctor` that failed, by part, in the window's language, with what to do about
  it, and «Check again» and «Fix» — the same repair as `mimshel doctor --fix`, without a
  terminal. The checks run when the page is first shown.
- `mimshel doctor --json` prints the same checks for other programs to read; each has a
  `key` that names it whatever the language.
- **Wayland, in the works:** inside our own compositor the whole service now starts —
  menu bar, dock and desktop with wallpaper and file names — and knows other programs'
  windows (the list, the active one; activate, minimize, close), and files can be dragged
  between programs and on the desktop, and the menu bar shows and switches the keyboard
  layout. Not there yet: screen capture, the lock screen. The compositor restarts the
  shell if it ends.

### Fixed

- Desktop icons, open folders and the application list refresh during sustained writes. Starting
  the shell with the built-in file manager enabled no longer scans the home directory to warm
  the font cache.
- Interrupted direct transfers to phones and other GVfs destinations preserve the shared
  destination and report its path for inspection.
- Wallpaper diagnostics check active outputs and recognize external wallpaper providers.
- Nested Wayland sessions accept a missing configuration and preserve unrelated settings
  when preparing their private copy.
- The Wayland event reader wakes when the shell changes the work area or resizes an
  application window, including while the compositor is idle.

- **Files from an older build are no longer taken for current ones.** `mimshel doctor`
  compared several installed files only by their presence: the menu logo, the logo in
  the icon overlay, the main menu file, the autostart entries of the service and of the
  disabled Xfce screensaver. It now compares their contents with what this build
  writes, and also checks the GTK fixes in `gtk.css`.
- The program's own wallpapers were drawn once per screen size and kept for ever, so a
  change in how they are drawn would never have reached a machine that already had the
  picture. A drawn wallpaper now carries the revision of the drawing and is drawn again
  when the revision changes.
- `install.sh` skipped the Colloid icons, cursor and window theme whenever they were
  already there, so a machine that installed once stayed on the old commit after the pin
  in `packaging/third-party.sh` moved. Each theme now records the commit it was
  installed from and is installed again when the pin differs (themes installed before
  this have no record and are installed again once). Without a network the theme that
  is there stays.
- **Copying survives a restart of Mimshel safely.** Every `mimshel apply` restarts the
  service; a copy in progress went on by itself, and the next transfer into the same
  folder removed its temporary folder from under it. The temporary folder is now locked
  for as long as the copy runs, and the copy ends together with the service. Two drops of
  the same name onto a phone can no longer delete each other's files.
- **A network disk that stopped answering no longer freezes everything.** The side bar's
  folders, «move or copy» for a drop, a rename and a typed path waited on such a disk on
  the thread that draws. They now wait for a moment only: a drop becomes a copy, a rename
  says «The disk does not answer».
- **A home folder with a space in its name** no longer breaks the autostart of the
  service, the lock command, the keyboard shortcuts and the menu items: the program's
  path is written there as one quoted word.
- The global menu forgets the windows of programs that have quit (a later window with
  the same number could get the old program's menu), and opens the right menu when a
  program hides some of its top items.
- Dragging files no longer falls behind the pointer with a fast mouse: the window under
  the pointer is looked up at most once per 8 ms instead of on every motion.
- The menu bar and the Dock no longer stay on top of fullscreen games and videos: they
  were marked «always on top», which xfwm4 places above even a focused fullscreen
  window. Now they are ordinary panels — above normal windows, below the one on full
  screen, and back on top as soon as another window is active.
- The notice about a disk opened read-only now says what to do. Its advice was cut off
  (a notice shows two lines of text) and was wrong besides: ejecting safely in Windows
  does not clear the «needs a check» mark, a disk check there does. The title now starts
  with «Read-only», so a long disk name is what gets cut.

## [v0.0.6-alpha] — 2026-10-31

Sixth alpha, a small one: external disks that did not mount, and two window manager
settings that got in the way of 3D programs. Tested on the same laptop (Tanshi X669,
EndeavourOS, Xfce 4.20, X11).

**After updating, run `mimshel apply look` once:** it moves window dragging from Alt to
Super and keeps side borders on maximized windows (both fixes below).

### New

- **External disks in Devices even when they did not mount.** A disk left unmounted shows
  under Devices in folder windows; a click connects and opens it. A disk that cannot be
  mounted as usual — ntfs3 refuses an NTFS disk Windows did not shut down properly — is
  mounted read-only, and a notification says why and how to fix it (eject it safely in
  Windows). A disk that cannot be mounted at all ends in a notification with the reason,
  instead of a silent line in the log.

### Fixed

- Alt with the mouse goes to programs again: in Blender and Houdini it turns the view instead
  of dragging the whole window (xfwm4's «easy click» moved to Super). `mimshel apply look`
  sets it.
- Houdini can be maximized from windowed mode: maximized windows keep their thin side
  borders, since xfwm4 refused to grow a window past the size the program allows.

## [v0.0.5-alpha] — 2026-10-29

Fifth alpha: Mimshel's own System Settings window, a copy window with progress, and a
much lighter terminal and Dock. Tested on the same laptop (Tanshi X669, EndeavourOS,
Xfce 4.20, X11).

**After updating, run `mimshel apply launchers` once:** it adds the System Settings
shortcut and points the logo menu and the Dock's settings icon at the new window.

### New

- **System Settings window** (`mimshel settings`, the logo menu's «System Settings…» and the
  dock's settings icon): appearance, wallpaper, menu bar, Dock, lock screen, the Apps
  window, terminal and components, as in macOS. Mouse, sound, network, power and Bluetooth
  open the Xfce dialogs. Most changes restart Mimshel for a second, and
  the window stays open; language and wallpaper switch on the fly. Theme lists, the
  shortcut and the menu and dock wiring are by Codex.
- **Displays and Keyboard pages of its own** in System Settings. Displays: resolution,
  refresh rate and rotation per monitor; with several, on/off, the main display and the
  position. A new mode asks «Keep these display settings?» and goes back by itself after
  15 s. Keyboard: layouts (add and remove), the switch keys, key repeat and Num Lock. Both
  are kept in Xfce's settings. The display and keyboard back end is by Codex.
- **A copy window** like Finder's: copying or moving files that takes longer than a second
  shows the item's icon, a progress bar, the amount and the time left, and a round stop
  button. Stop removes only the unfinished copy; a move between disks deletes the originals
  only after the copy is checked, and cannot be stopped then. Work by Codex, look redone
  in review.

### Changed

- With «never hide», the Dock no longer reserves a strip at the bottom: maximized windows
  take the whole height under it.

### Fixed

- A theme installed system-wide (`/usr/share/themes`) is applied, and a failed apply no
  longer reports success.
- One config change makes the service reload once, not twice.
- A program retitling its window (a terminal with a spinner) no longer costs the service
  CPU: the Dock only stores the new title (1.97 % → 0.33 %).
- Mimshel's terminal draws and sends only the rows that changed: a spinner costs 1 % CPU
  instead of 6.5 % (work by Codex).
- Folder windows opened after the service started ignored every click and key — a bug of
  0.0.4 (the Dock had begun watching new windows); they work again, a phone under Devices
  opens.
- The folder window's scrollbar can be dragged with the mouse.
- Before sleep the password was asked twice again: xss-lock (`DISPLAY=:0.0`) and Xfce
  (`:0`) got two lock guards. One guard per display now, however it is written.

## [v0.0.4-alpha] — 2026-10-29

Fourth alpha: interface languages from the first outside contribution, menu bar icons that move
into the Control Center, and a dock that no longer leaves stripes behind. Tested on the same
laptop (Tanshi X669, EndeavourOS, Xfce 4.20, X11).

Thanks to [ra1nzzz](https://github.com/ra1nzzz) for the translations (PR #4) — the first
contribution from outside the project.

### New

- **Interface languages** (PR #4 by [ra1nzzz](https://github.com/ra1nzzz)): English (now the
  default), Russian, Simplified and Traditional Chinese. `mimshel set look.language ru`
  switches everything on the fly, without a restart: the menu bar with its clock and calendar,
  the dock, the desktop, folder windows, Search, Apps and the lock screen.
- **Menu bar icons can move into the Control Center**: drag an icon (an app's tray icon,
  the keyboard layout, sound, battery or the bell) down out of the menu bar and it moves to
  a «Hidden icons» row in the Control Center, where a click works as before; drag it up
  onto the bar to bring it back. Remembered in `[menubar] hidden`.
- **USB sticks and memory cards mount when plugged in** and show up in the folder windows'
  sidebar (Thunar's volume manager did this before our file manager replaced it).
- The lock screen says why PAM refused — an account locked after failed attempts, an expired
  password — instead of «wrong password» every time.
- **Several monitors:** the menu bar, the dock, notifications and Search live on the primary
  monitor, and the space they reserve covers only that monitor.

### Changed

- The menu bar is a darker, half-transparent bar (ra1nzzz) instead of a near-transparent white one.
- **English is now the default language.** A config without `look.language` — every setup
  made before this version — shows English after the update. `mimshel set look.language ru`
  brings Russian back (`auto` follows the system language).

### Security

- Terminal: a pasted text can no longer end bracketed paste early and run as typed commands;
  Ctrl+click no longer launches `.desktop` files or executables from `file://` links.
- Lock: before sleep the losing lock request waits until the lock screen covers the screen;
  one failed `xset` no longer stops the guard from restarting the lock screen; the key debug
  log never runs inside the lock screen.
- The login-screen setup never replaces a theme in `/usr/local/share` that Mimshel did not install.
- `doctor --report` also removes the real name and every name the user goes by.
- A program's global menu can be unregistered only by the program that registered it; the
  tray list is capped.

### Fixed

- A panic on any thread of the service restarts it (it used to leave a frozen dock or menu bar).
- A hung program no longer freezes the global menu or the tray (D-Bus calls time out after 3 s).
- `mimshel set look.wallpaper` sets the Xfce desktop and lock background again.
- Dock: no more stripes or a ghost of the icon when a program like Chrome opens over it.
  The dock keeps still until the new window has drawn, instead of waiting a fixed time.
- The dock, the menu bar and the desktop no longer redraw when a program only queries the
  monitors (Chrome at startup).
- The menu bar clock is right within seconds after waking from sleep.
- Folder window: dragging onto another disk copies instead of moving.
- A dead drag source no longer blocks every later drop until a restart.
- Faster dock with many windows; trash in batches; bounded caches and log size; tray icon
  size overflow.

## [v0.0.3-alpha] — 2026-10-26

Third alpha: a security audit worked through, crash reports, and a few things people asked for.
Tested on the same laptop (Tanshi X669, EndeavourOS, Xfce 4.20, X11).

### New

- **Crash reports.** Any part of Mimshel that fails leaves a report in
  `~/.local/state/mimshel/crashes/`: for a panic the message, place and backtrace; for a signal
  (SIGSEGV, SIGABRT, the OOM killer's SIGKILL) the reason and the last 30 log lines. The service
  comes back by itself and shows «Mimshel перезапустился после сбоя» with the reason; after
  5 quick crashes a dialog explains it and how to go back to Xfce. `mimshel crashes [last]`
  lists them, `mimshel doctor` reports crashes of the last week. Normal restarts (an update,
  `mimshel apply`) are not counted as crashes.
- **`mimshel doctor --report`** — one archive for a bug report: system info, all `doctor`
  checks, the config, the last 500 log lines and the crash reports, with the home path, user
  name, host name and Wi-Fi names removed. Attach it to a GitHub issue after looking inside.
- **Brightness slider** «Дисплей» in the Control Center, through systemd-logind — no root.
- **Login screen styling:** `mimshel apply greeter` gives LightDM's slick-greeter Mimshel's
  wallpaper, theme, cursor and font (asks for the sudo password once; `mimshel restore` undoes it).
- **Phones and cameras** (MTP/PTP) in the file manager's Devices.
- Terminal: `terminal.osc52 = "allow" | "off"` controls whether programs may set the clipboard.

### Security (from an external audit)

- The installer builds the Colloid themes from **pinned, reviewed commits** and checks them;
  the offline archive carries the same pins and a SHA-256 file.
- **Restoring settings is all or nothing:** a failure halfway no longer leaves half-deleted
  Xfce/Plank settings.
- The lock screen keeps the password in **one zeroizing buffer** and no longer leaves a copy in
  the PAM library's conversation.
- Notifications are bounded (text sizes, at most 8 actions, images downscaled, at most 20 per
  second); OSC 52 clipboard writes are limited to 1 MiB.
- CI: actions pinned by SHA (`actions/checkout` v7.0.1), dependency audit with `cargo-deny`
  (RustSec advisories, licenses, sources), Dependabot.
- README: what an X11 lock screen can and cannot protect against.

### Fixed

- The terminal's menu in the top bar no longer disappears when the service restarts.
- The installer ignores a stale `offline/vendor` instead of failing the build.
- Detached programs started from the terminal no longer stay as zombies.

### Changed

- With Mimshel's own file manager, the Thunar daemon is no longer started at login (~130 MB);
  Thunar still starts on demand (e.g. the dock's «empty trash»).

## [v0.0.2-alpha] — 2026-10-25

Second alpha. Tested daily on a real laptop (Tanshi X669: Ryzen 9 7940H, Radeon 780M + RTX 4070,
EndeavourOS, Xfce 4.20, X11). From this release on, commit messages, code comments and the GitHub
pages are in English.

### New

- **Own terminal** `mimshel terminal` — now the default terminal. Core: `alacritty_terminal`
  (Apache-2.0); window, rendering, tabs and input are Mimshel's own. Tabs (Ctrl+Shift+T/W,
  Ctrl+PageUp/PageDown, Alt+1…9), an app menu in the top menu bar, colour emoji and CJK via
  fallback fonts, mouse for htop/mc, OSC 52 clipboard (copy from programs over SSH), Ctrl+click
  links, a scrollbar and scrollback keys for touchpads, Ctrl+wheel zoom, blinking cursor,
  `-e PROGRAM` for apps with `Terminal=true`. Set up by `apply launchers` and `apply look`
  (Ctrl+Alt+T, Thunar «open terminal here»).
- **Wi-Fi panel** — nearby networks with signal and lock, connect with one click (NetworkManager).
- **Bluetooth panel** — paired and nearby devices, pair and connect (BlueZ over D-Bus).
- **Per-app volume** in the sound panel, like the Windows volume mixer.
- **Discrete GPU launching** — apps that ask for it (`PrefersNonDefaultGPU`, e.g. Blender) start
  on the NVIDIA GPU in hybrid mode; a dock menu item does it for any app.
- **About this computer** — Mimshel's own window (the planet logo, all GPUs named properly).
- **Window menus for own apps** — `crates/dbus/src/menu_export.rs` publishes DBusMenu menus.
- File manager looks like Thunar: path bar, search, places and devices, status bar.
- Lock screen on **Super+L**.

### Fixed

- Security: a `.desktop` file without the executable bit is no longer shown as a document and
  asks before running (a downloaded «invoice.desktop» could pose as a PDF).
- Lock screen: the user name comes from the system (`id -un`), not `$USER`; before suspend only
  one lock screen starts (the password was asked twice).
- Menu bar popups close on a click elsewhere or when another window becomes active (the
  calendar kept the keyboard).
- Alt+Tab shows the choice in the switcher instead of a window outline.
- Dock: entries like `org.telegram.desktop` are no longer cut to `org.telegram`.
- `doctor`: the laptop lid switch is not reported as a keyboard without layouts.
- CI: the X11 window test no longer fails at random.

### Changed

- The project is named **Mimshel** everywhere (command `mimshel`, `~/.local/bin/shell` stays a link).
- README is in English with a banner and a screenshot; the Russian one is `README.ru.md`.

## [v0.0.1-alpha] — 2026-10-25

**Первый документированный альфа-срез.** Версия предназначена для знакомства с прототипом и сбора вопросов пользователей, а не для обещания стабильности. Тег относится к экспериментальной ветке `fix/master-audit-20261024`; в `master` эти изменения ещё не объединены. Номер версии Rust workspace (`0.1.0`) пока не меняется.

### Что уже есть

- Оболочка Linux/X11 на Rust поверх `xfwm4`: рабочий стол, Dock, верхняя панель и глобальное меню.
- Окна поиска программ, списка программ и папок; значки рабочего стола, выбор обоев и настройки.
- Уведомления, системные индикаторы и взаимодействие через X11/D-Bus.
- Диагностика окружения, резервное копирование настроек и возможность отката к компонентам Xfce.

### Изменения в экспериментальной ветке

- Уточнены проверки переноса и копирования файлов, включая конфликты назначения; значки не скрываются заранее до подтверждённых событий файловой системы.
- Ускорена расстановка значков с использованием множества занятых клеток и единым пересчётом группового перемещения.
- Добавлена частичная перерисовка затронутых клеток; полная перерисовка остаётся запасным вариантом для крупных изменений.
- Убрано ненужное копирование кэшированных изображений значков при рисовании папки.
- Проверка заполненности корзины переведена с частого опроса на `inotify`, с запасной проверкой при отсутствии каталога.
- Геометрия мониторов для рабочего стола и обоев читается через RandR.
- Улучшена проверка актуальности PNG-кэша; обход каталогов защищён от циклических символических ссылок.
- Расширены проверки конфликтов файлов, групповой раскладки значков и PNG-кэша.

### Проверено

- Форматирование, Clippy, модульные тесты и X11/Xvfb-интеграция прошли в GitHub Actions для исходного программного коммита `a1fa5d91`.
- Тесты CI **не заменяют** испытания на реальной машине с разными дисплеями, файловыми системами и приложениями.

### Известные ограничения

- `cp/mv --no-clobber` вместе с проверками результата не обеспечивает полностью атомарное перемещение/копирование при всех гонках и сбоях.
- Значки рабочего стола сейчас размещаются на первом мониторе; полноценное распределение между мониторами не проверено и не завершено.
- Не подтверждены фактические показатели экономии RAM, CPU, энергии и плавности на пользовательском оборудовании.
- Совместимость и поведение собственного экрана блокировки требуют осторожности: X11 не гарантирует непрерывную защиту при перезапуске блокировщика.

## Как ведётся история

Каждое следующее заметное изменение добавляется отдельной записью с проверенными фактами. Запланированные функции и неподтверждённые улучшения производительности отмечаются в [NEXT.md](NEXT.md), а не выдаются за завершённые.
