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
xfwm4 from Xfce. A separate experimental compositor runs nested on X11.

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
- **Dock** supports pinning and reordering apps, window previews, Trash,
  magnification and auto-hide. Press Esc during a drag to cancel it. When
  icons no longer fit, scroll or click the arrows at either end of the dock.
  Trash stays in place. Click the “more” button below the previews to see
  every window. Use the wheel, ↑, ↓, Page Up or Page Down to browse the list.
  Left-click or press Enter to select a window or run a command.
  The right-click menu can make an app always start on the **discrete NVIDIA GPU**.
  Apps that request it, such as Blender, use it automatically.
- **System Settings** opens with `mimshel settings`. On X11,
  `mimshel settings dock` also switches an existing window to the Dock page.
  Ctrl+F finds names and options. Press Enter to focus a result and Space to
  toggle it. Use Tab and Shift+Tab to move between controls. Click the number
  beside a slider for exact input. Enter saves a field, Escape cancels it.
  In the terminal command, quote arguments containing spaces.
  Right-click a control or press Ctrl+D to pin or unpin it. The sidebar
  shows up to six favorites when search is blank. Ctrl+Z undoes a supported
  edit if its value is still current. Appearance, Dock and Terminal offer a
  preview of the values that can be reset. Apps can show hidden launchers
  and GPU preferences. Restore hidden panel icons on the Menu Bar page.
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
  Choose **All applications** for global swipes or select an open application
  to override individual directions. **Use default** removes an override.
  Saved applications remain in the menu even after you close them. Rules use
  the active window's X11 class and apply to three- and four-finger swipes.
  Pinch and swipe sensitivity have separate sliders. Existing profiles keep
  their previous sensitivity for both until you change it. Horizontal scrolling
  and drag lock appear when the driver supports them.
  On **Test**, focus the window and keep the pointer inside it. Try a swipe
  or pinch to see its direction, threshold and result without running the
  assigned command. Click or scroll inside the highlighted area to check
  buttons, press duration and scroll directions. Mouse input also counts.
  Reset or leave the tab to clear the last gesture and counters.
- **Window overview** — `mimshel overview` shows windows from all workspaces.
  Click a window or use the arrow keys and Enter. Page Up and Page Down
  move between pages. Escape returns without switching.
- **Screenshots** on X11 — press Print or run `mimshel screenshot` for the
  capture panel. Choose the screen, a window or an adjustable area with
  1, 2 or 3. Enter captures, Ctrl+C copies the PNG to the clipboard and
  Escape cancels. Options include a timer, a floating thumbnail and
  saving to Pictures/Screenshots, the desktop or just the clipboard.
  Saving also copies the shot by default. Switch off **Copy when saving**
  in Options to keep the previous clipboard entry. Ctrl+V pastes a PNG into
  a chat, a file into a folder or a local file URL into the browser address bar.
  File and URL requests get a private temporary copy of the captured PNG.
  It survives edits to the saved screenshot and is removed when another
  application takes the clipboard.
  Shift+Print draws a region, Alt+Print takes the active window and
  Ctrl+Print takes the whole screen. Run `mimshel apply screenshot` to
  install the launcher and keys on an existing setup. Custom bindings
  are preserved. Run `mimshel screenshot --help` for all command options.
- **Keyboard shortcuts** on X11 — run `mimshel settings shortcuts` to select
  an existing application, window or workspace shortcut. Click the on-screen
  keys or choose Change and press the new combination. Save applies it in
  Xfce. Escape cancels. Conflicting combinations are marked before saving.
- **Search** (Super+Space) and **Apps** (Super+A) windows — they find apps even
  when typed in the wrong keyboard layout.
- **Desktop** — wallpapers drawn by the program, file icons, drag and drop to and
  from the file manager, keyboard shortcuts like in Finder and Windows Explorer.
- **File manager** — opens in about 0.1 s: places and devices, path bar, search,
  icon grid (Ctrl+1), list (Ctrl+2), hidden files, copy/cut/paste and drag and drop.
  Click the name, size or modification date (UTC) header to sort. Click again to
  reverse the order. The date column hides in narrow windows. Tabs keep the
  filter, selection and scroll position. Press F2 on multiple files to preview
  names like `Photo-001.jpg`. Scroll with the wheel or arrow keys, then press
  Enter to apply or Esc to cancel. Ctrl+Z undoes the last rename in the same
  folder and tab, including completed entries in an interrupted group.
  Cross-device moves compare file contents and recheck the source tree
  before removing originals. If removal fails, review both locations and
  the remaining names in the message before retrying. Unregistered
  `.mimshel-transfer-*` folders from older versions remain for manual review.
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
The experimental Wayland compositor runs inside an X11 window. It needs
XWayland, EGL and OpenGL ES. Run `tools/nested-session.sh` from the source
tree with both release binaries in `target/release` to try it with a
separate shell and D-Bus session. See `apps/mimshel-compositor/README.md`.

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
git clone --branch v0.0.9-alpha https://github.com/ded-achtung/Mimshel.git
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

Run `mimshel backups` to see which snapshots can be restored. An invalid
configuration is kept for manual recovery and marked in the list. If the
first snapshot is invalid, choose a valid name explicitly. Preview the
result with `mimshel restore --dry-run NAME` before `mimshel restore NAME`.
New snapshots preserve symbolic links, including relative and broken ones.
Linked contents are restored only if the current link and its resolved
destination still match. If an older snapshot cannot identify a link,
restore stops before making changes. Preview leaves legacy directories
in place. Extra names and unknown flags stop the command with exit code 2.
The plan lists older Plank recovery directories and preserves them.

Format 3 records the settings directories and the destination of
`config.toml`. A profile change stops the restore before restarting the
session. Switch back to the original location or recover files manually.
Turning off Mimshel notifications restores the original `xfce4-notifyd`
autostart entry. If you have edited it, Mimshel keeps the edit and reports
where to find the previous version. If lock setup fails, check the reported
Xfce properties and `xss-lock` before retrying `mimshel apply lock`.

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

### Live wallpapers

Open **Settings → Wallpaper** or right-click the desktop and choose
**Change Wallpaper…**. Select Meteor shower, Sunset lake or Fireflies.
In the popover use arrows to move, Enter to apply and Escape to close.
Use **Photo…** or **Video…** for local media. The file manager and desktop
also offer **Set as wallpaper** for a single supported file. The gallery
remembers the last local photo and video.

Use the Mimshel desktop for animation. Built-in scenes run without a player.
On X11, FFmpeg loops local MP4, WebM, MKV, MOV and M4V files without audio.
The lock screen and xfdesktop use a still image. The experimental Wayland
session currently uses a still frame for video.

In **Settings → Wallpaper**, choose **Video resolution** and **Frame rate**
independently. Changes apply immediately. Resolution caps the short edge at
360p through 2160p while keeping the display aspect ratio. **Screen size**
follows the monitor up to 4096 × 2160. The 5–60 fps choices also apply to
built-in scenes. Try 720p at 10–15 fps to start. **Automatic** keeps the
previous defaults of 640 pixels on the long edge at 10 fps, or 960 pixels
at 20 fps for existing Smooth profiles on AC.

Choose **Video decoder** to use Automatic, VA-API (AMD and Intel), NVIDIA
NVDEC or CPU. Automatic prefers VA-API and can select NVIDIA on AC if no
VA-API device is present. Select NVDEC explicitly to use it on battery.
On one X11 monitor with the Composite, Damage and Render extensions, VA-API
can render video through DMA-BUF and OpenGL into an off-screen child of the
desktop. The desktop combines its pixmap with icons before presenting the
result in the existing desktop window. This also works with window manager
compositing disabled. **VA-API · OpenGL** in the current wallpaper card
confirms the sink has rendered a frame. The native player uses system Python 3
with PyGObject, GStreamer 1.24+ with the Gst and GstVideo bindings, the VA,
GL/EGL and video filter plugins and a compatible driver. It reads local video
files only. Resolution and frame rate are limits. A low-rate source stays at
its native rate.

Without this support, with multiple monitors or if the sink fails, the
desktop uses FFmpeg. Set `MIMSHEL_NO_DIRECT_VIDEO=1` in the daemon's environment
to compare the two paths. NVIDIA and catalog previews continue to use FFmpeg.
Hardware playback through FFmpeg needs the corresponding GPU scaling filter.
The first NVIDIA frame gets up to 12 seconds for driver initialization.
On a decoder error or a four-second stall during playback, Mimshel switches
to the CPU. The current wallpaper card shows the active decoder. The next catalog video
preview uses the same decoder preference.

Hardware playback scales the original on the GPU. During CPU playback
with manual quality settings on AC, Mimshel can prepare a smaller copy using
FFprobe and FFmpeg with libx264. This temporarily increases CPU usage. When
the copy is ready, the video starts again from the beginning. Mimshel keeps
one copy of up to 256 MiB in $XDG_CACHE_HOME/mimshel/wallpaper-playback
(normally under ~/.cache). The original stays intact. If preparation fails,
Mimshel plays the original at the requested output settings.

On X11 the desktop pauses when locked. The lock screen plays the selected local
video silently at the same resolution and frame rate. To keep a still frame,
turn off **Settings → Wallpaper → Playback → Video on the lock screen**
(`look.wallpaper_lock`). The lock player respects the battery pause and pauses
when the display powers down via DPMS. If playback fails, the clock and
password field remain available over a still background.

Settings also offers pauses under maximized windows and on battery.
Catalog previews keep a fixed size and frame rate. Choosing a wallpaper
pauses compatible Wallpaper Animator sessions. Enable the external player
option in Settings to switch back.

#### Wallpaper catalog

Open **Settings → Wallpaper → Catalog…** or choose **Change Wallpaper… →
Catalog…** from the desktop context menu. **All wallpapers** combines built-in
scenes, stills and online videos. Choose a category, type a search and press
Enter to search within it. Changing categories clears the query.

1. Select a card and choose **Preview** or press Space. A single silent preview
   plays for about 20 seconds at up to 10 fps. Space pauses or resumes playback.
   **Back to catalog** returns to the list. Your desktop stays unchanged.
2. **Download** saves the original. **Wallpaper folder** opens the library in
   `~/Wallpapers` (`~/Обои` in Russian). An existing library is reused across
   language changes. **From Downloads…** copies the chosen video into this
   folder and leaves the original in place. Importing the same file again
   reuses the existing copy.
3. **Apply** changes the background. Built-in scenes, local pictures and saved
   videos are ready to apply. **On this device** lists local videos from the
   library and your Downloads folder first. Identical copies share one card.
   Select **On this device** again to refresh the list. Library pictures,
   earlier downloads in `$XDG_DATA_HOME/mimshel/wallpapers` and built-in
   wallpapers are also available offline. If you apply a video directly from
   Downloads, keep the file there or import and apply a copy before cleaning up.

[Wikimedia Commons](https://commons.wikimedia.org/wiki/Category:Videos_of_waterfalls)
and the two [NASA solar videos](https://svs.gsfc.nasa.gov/4323/) work without an
account. Click the source below a thumbnail to view the credits and license.

In **Sources**, you can add personal API keys. [InfinityLooper](https://infinitylooper.com/developers)
search and previews work without a key. For direct downloads, create a key in
[Account](https://infinitylooper.com/account) and choose **Enter key…**. Pressing
**Download** requests a link to the original and may use your allowance even
if the transfer fails. Alternatively, open the source page and use **From Downloads…**.
A [Pexels API key](https://www.pexels.com/api/) enables Pexels search and downloads.
Keys are stored in separate files `infinitylooper.key` and `pexels.key` under
`$XDG_CONFIG_HOME/mimshel` (normally `~/.config/mimshel`, file mode `0600`).
**Remove key** deletes the selected key.

Browsing fetches metadata and six thumbnails at a time. The window caches up
to twelve thumbnails in memory. FFmpeg decodes local video cards at 400 × 225.
Changing pages cancels the previous work. Browsing leaves no permanent
posters on disk. If a separate sample is unavailable, **Preview** temporarily
fetches the original via curl and reuses it on **Download**. Changing pages,
previewing another video or closing the catalog removes the temporary file.
Direct downloads are capped at 100 MiB (MP4 or WebM, 720p preferred).

Ctrl+F focuses search, Down selects the first card and the arrows move the
selection. Page Up and Page Down change pages. Esc cancels an active download,
returns to the list or closes the catalog. The older `mimshel settings pexels`
command also opens the catalog.

```sh
mimshel settings wallpaper
mimshel settings catalog
mimshel set look.wallpaper live:meteor
mimshel set look.wallpaper_resolution 720p
mimshel set look.wallpaper_fps 15
mimshel set look.wallpaper_decoder auto
mimshel set look.wallpaper_play false
mimshel set look.wallpaper_battery true
mimshel set look.wallpaper space
```

The design follows [Ded.-Got's frame contract](https://github.com/ded-achtung/Ded.-Got/blob/main/crates/wpe-backend/src/frame.rs)
for skipping unchanged frames and its [playback clock](https://github.com/ded-achtung/Ded.-Got/blob/main/crates/wpe-backend/src/state.rs)
for preserving scene time during pauses.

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
