<p align="center">
  <img src="docs/images/banner.png" alt="Mimshel — a macOS-style desktop shell for Linux / X11" width="100%">
</p>

<p align="center">
  <a href="https://github.com/ded-achtung/Mimshel/actions/workflows/check.yml"><img src="https://github.com/ded-achtung/Mimshel/actions/workflows/check.yml/badge.svg" alt="Checks"></a>
  <img src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue" alt="License: GPL-3.0-or-later">
  <img src="https://img.shields.io/badge/status-alpha-orange" alt="Status: alpha">
</p>

**English** · [Русский](README.ru.md)

**Mimshel** is a macOS-style desktop shell for Linux on X11, written in Rust as a
single program with a single config file. It draws the menu bar, the dock, the
desktop, the file manager, the Search and Apps windows, notifications, the
Control Center, the lock screen and its own terminal. Windows are managed by
xfwm4 from Xfce. Wayland is not supported yet (see Status).

The name comes from Saturn's moon Mimas, its Herschel crater, and the word *shell*.

<p align="center">
  <img src="docs/images/desktop.png" alt="The Mimshel desktop: menu bar, dock, terminal and file manager" width="100%">
</p>

## Why

The same look can be glued together from existing programs (the Xfce panel,
Plank, rofi, i3lock…), but every seam shows: slow launchers, ~450 MB of memory,
and bugs where the programs meet. Mimshel does it in one Rust program: the Search
window opens in a fraction of a second (0.1–0.2 s), and the whole shell — menu bar, dock, desktop,
notifications and file manager — takes around 30 MB of memory and practically no
CPU when idle.

## Features

- **Menu bar** — the app menu of the active window (GTK and DBusMenu, like on a
  Mac), the system tray (StatusNotifierItem), keyboard layout, clock with a
  calendar, battery, volume and a notification bell.
- **Control Center** — Wi-Fi, Bluetooth, Do Not Disturb and volume. Click a tile
  name for details:
  - **Wi-Fi**: nearby networks with signal strength, connect with one click;
  - **Bluetooth**: paired and nearby devices, pair and connect;
  - **Sound**: overall volume and a slider for **every app that is playing**.
- **Dock** — pin and reorder apps, window previews, Trash, magnification,
  auto-hide; the right-click menu can make an app always start on the
  **discrete NVIDIA GPU** (apps that ask for it, like Blender, do so automatically).
- **Diagnostics** in System Settings groups the results of `mimshel doctor`.
  Open `mimshel settings health`, expand a component or use Ctrl+F to find a
  check. Ctrl+R checks again. Review and confirm repairs before Mimshel restarts.
- **Trackpad** — open `mimshel settings trackpad`. Hover over a gesture to
  preview it and use its menu to reassign it. Swipe three fingers up for
  the window overview, down to show or restore the desktop, or left and
  right for the previous and next workspace. Swipe four fingers up for Apps.
  Choose **3 fingers** or **4 fingers** to change the bindings. The 3 and 4
  keys also switch groups. Four-finger swipes left, right and down have
  no action until you assign one.
  In Apps or the window overview, **Show desktop** closes the panel and
  keeps the desktop visible. Repeat the gesture on the desktop to restore windows.
  Pinch and spread zoom in compatible apps. The default pair preserves
  application pinch handling and uses Ctrl+wheel for unclaimed gestures.
  XInput 2.4 handles gestures on X11. Xfce saves supported pointer and
  scrolling options per device. The gestures switch leaves these settings alone.
  On **Test**, click or scroll inside the highlighted area to check left,
  middle and right clicks, press duration and scroll directions. Mouse input
  also counts. The numbers clear when you reset them or leave the tab.
- **Window overview** — `mimshel overview` shows windows from all workspaces.
  Click a window or use the arrow keys and Enter. Page Up and Page Down
  move between pages. Escape returns without switching.
- **Keyboard shortcuts** on X11 — run `mimshel settings shortcuts` to select
  an existing application, window or workspace shortcut. Click the on-screen
  keys or choose Change and press the new combination. Save applies it in
  Xfce. Escape cancels. Conflicting combinations are marked before saving.
- **Search** (Super+Space) and **Apps** (Super+A) windows — they find apps even
  when typed in the wrong keyboard layout.
- **Desktop** — wallpapers drawn by the program, file icons, drag and drop to and
  from the file manager, keyboard shortcuts like in Finder and Windows Explorer.
- **File manager** — opens in about 0.1 s: places and devices, path bar, search,
  icon grid (Ctrl+1) and a compact list with file sizes (Ctrl+2),
  hidden files, copy/cut/paste, drag and drop.
- **Terminal** (`mimshel terminal`) — tabs, an app menu in the menu bar, colour
  emoji, mouse support for programs like htop and mc, OSC 52 clipboard (copy from
  programs over SSH), clickable links, a scrollbar for touchpads.
- **Notifications** — banners, history, Do Not Disturb.
- **Lock screen** — passwords checked by PAM, a watchdog restarts it after any
  failure, Super+L.
- **Setup** — `install.sh` sets everything up; `mimshel doctor` checks the
  system, `mimshel set` changes settings, `mimshel restore` brings back plain Xfce.

## Status

Alpha. It is used daily on a real laptop (EndeavourOS, Xfce, X11), but expect
rough edges. It runs on X11, where the target programs (Houdini and others) run.
Wayland is being worked on — an own compositor with XWayland, not usable yet:
the plan and its state are in `docs/wayland-plan.md` and `docs/compositor.md`.

**Security notes.**
- The lock screen protects an unattended session from people at the keyboard. It
  is not a barrier against a malicious program already running in your X11
  session: on X11 any client can read input and stack windows. No X11 locker can
  change that.
- The installer builds the Colloid themes from commits pinned in
  `packaging/third-party.sh`, never from whatever upstream has today.

## Installing

You need EndeavourOS or Arch Linux with the Xfce desktop in an X11 session. In a
terminal:

```sh
git clone --branch v0.0.8-alpha https://github.com/ded-achtung/Mimshel.git
cd Mimshel && ./install.sh
```

The command checks out the published alpha tag. To test newer development
changes, select the branch or commit you want explicitly. Run `mimshel --version`
to see the build commit. A `-dirty` suffix means the checkout had local changes.

The installer asks for your sudo password. It installs the packages, the Colloid
icons, window theme and cursor, builds Mimshel into `~/.local/bin/mimshel` and
turns all of its parts on. It saves a copy of your settings first —
`~/.local/bin/mimshel restore` brings them back. Log out and back in afterwards.
Running it again is safe.

## Using

```sh
mimshel search            # open the Search window (also Super+Space)
mimshel apps              # open the Apps window (also Super+A)
mimshel terminal          # a new terminal window
mimshel folder ~/Pictures # open a folder
mimshel doctor            # check the setup
mimshel config            # list the settings
mimshel set dock.icon_size 56
mimshel --help            # all commands
```

Settings live in `~/.config/mimshel/config.toml` (TOML, with comments). The file
is checked for syntax, key names, types and value ranges; a broken file never
replaces the last good copy (`~/.local/state/mimshel/config.good.toml`), and the
service falls back to that copy.

## Building and testing

Tested with Rust 1.99.1. Rendering tests need system fonts (for example the
`fonts-dejavu-core` package); unit tests do not need an X server.

```sh
cargo build --release --locked
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
# Windows on a virtual X server (needs Xvfb)
cargo test -p mimshel-x11 --test windows --locked -- --ignored
```

The same checks run in GitHub Actions. The X11 test starts its own Xvfb
(`MIMSHEL_TEST_XVFB` sets its path) and checks windows, pixels and the panel's
reserved space, with and without MIT-SHM. The D-Bus test checks notifications
on a private bus. The terminal tests run a real shell.

## How it is built

| Layer | Crates |
|---|---|
| Model and settings (no windows, no I/O) | `core` |
| Platform | `x11` (x11rb), `render` (tiny-skia, CPU), `text` (cosmic-text), `icons` (resvg), `apps` (Desktop Entry), `dbus` (zbus) |
| Shell parts | `launcher`, `dock`, `menubar`, `notify`, `desktop`, `folder`, `terminal`, `lock`, `wallpaper`, `widgets` |
| Setup and diagnostics | `setup` |
| The program | `apps/mimshel` — one long-running service plus separate processes for the terminal and the lock screen |

Everything is drawn on the CPU with tiny-skia, so it works without a GPU. The
terminal's escape-sequence parsing comes from `alacritty_terminal`
(Apache-2.0); its window, rendering, tabs and input are Mimshel's own.

## Approach

We study how macOS and existing programs behave and follow the open standards
(EWMH/ICCCM, Desktop Entry, Icon Theme, StatusNotifierItem, DBusMenu,
Notifications, BlueZ, NetworkManager), and write our own implementation. We do
not copy other projects' code. Passwords are checked by PAM, the same system used
at login.

## License

GPL-3.0-or-later — see [LICENSE](LICENSE).
