# The platform boundary (Wayland plan, phase 1)

> **Status: done (2026-10-31)**, branch `platform/boundary`. Every part goes
> through `apps/mimshel/src/platform.rs`; `only_the_door_names_the_backend`
> keeps it so. Lock screen crash test after part 11 (laptop, 2026-10-31):
> `kill -ABRT` of the lock screen at 18:41:08, the guard showed it again the
> same second; screenshots 0.4 s and 3 s after the crash show the lock screen,
> never the desktop.

Phase 1 of `docs/wayland-plan.md`: the shell's parts stop talking to X11
directly and go through one door, so a Wayland backend can later stand
behind the same door. **No behaviour changes** in this phase: every step must
leave the X11 session exactly as it was.

## Shape

| Piece | What it is |
|---|---|
| `crates/platform` (`mimshel-platform`) | What parts know about the screen whatever draws it: `Event`, `Property`, `Key`/`KeyPress`, `Error`/`Result`. No display protocol. |
| `crates/x11` (`mimshel-x11`) | The X11 backend. Produces the `mimshel-platform` events. |
| `apps/mimshel/src/platform.rs` | The door: `Display`, `AppWindow`, … wrapping the backend. Today each wraps the X11 type; on Wayland each becomes an enum of two backends, chosen at start. |
| `apps/mimshel/src/*_ui.rs` | The parts. Use `crate::platform` only. |

Why wrappers and not traits: the parts stay non-generic (a trait with
associated types would spread type parameters through 10 000 lines), and the
choice between X11 and Wayland is made at run time, by the session.

## Rules for moving a part

1. A part imports from `crate::platform`, never `mimshel_x11`. Code not moved
   yet reaches X11 through `platform::Display::x11()`; that accessor goes away
   when the last part has moved.
2. `platform.rs` holds only what moved parts use. A part that moves adds the
   methods it needs, each a thin call into the backend.
3. **Name methods for what the part needs, not for how X11 does it**, and say
   in the doc comment what it becomes on Wayland when that is not obvious
   (see the table below). Do not expose X11 ideas: the root window, atoms,
   EWMH property names, `xfwm4`. Where a part asks "is this event about the
   whole screen?" it asks the door (`is_screen(window)`), not `window == root`.
4. Same behaviour: same calls into the backend in the same order. If moving a
   part seems to need a behaviour change, stop and ask.
5. Each part is its own commit: `cargo fmt`, `clippy -D warnings`, all tests,
   the X11 tests (`cargo test -p mimshel-x11 --test windows -- --ignored`).
   Then a check on the laptop.
6. The lock screen (`lock_ui.rs`) is part of the lock path: after moving it,
   the crash test of CLAUDE.md lesson 1 (`kill -ABRT` the lock screen, the
   screen must stay locked).
7. **The door costs nothing** (the user's requirement): no allocations, copies,
   clones, extra system calls or extra round trips to the server on top of the
   backend's own; no state kept in the door; nothing cached that can grow. A
   method that has to compose several backend calls (`raise_app_window`) makes
   the same calls the part made before. After a part moves, compare idle CPU and
   memory on the laptop with the build before it (`tools/measure-service.sh`):
   PSS, threads and open files must stay flat over minutes.

## Cost

`tools/measure-service.sh` on the laptop, service idle, 60 s (2026-10-31):

| Build | Idle CPU | PSS | Threads | Open files |
|---|---|---|---|---|
| v0.0.6 (no door) | 0.17 % | 32.8 MB, flat | 34 | 20 |
| `platform/boundary`, parts 1–7 | 0.17 % | 31.7 MB, flat | 34 | 20 |
| `platform/boundary`, parts 1–8, 180 s | 0.16 % | 31.8 MB, flat | 34 | 20 |
| `platform/boundary`, parts 1–9 | 0.17 % | 31.9 MB, flat | 34 | 20 |

Under load (parts 1–8, three rounds of 25 × open and close a folder window,
Search, Apps, one notification): 31.8 → 32.6 → 33.0 → 33.1 MB, threads 34 and
open files 20 throughout, the same service process. The growth stops once the
notification history (50) and the icon caches are full: no leak.

## Order

| # | Part | Used from `mimshel_x11` | Done by |
|---|---|---|---|
| 1 | `transfer_ui` | `AppWindow`; `create_app_window`, `active_window`, `scale`, `screen_size`, `sync` | Claude |
| 2 | `about_ui` | `AppWindow`; `activate`, `active_window` | Codex |
| 3 | `settings_ui` (own process) | `AppWindow`; `activate`, `next_event`, `window_info` | Codex |
| 4 | `notify_ui` | `Popup`; `create_popup`, `primary_area` | Codex |
| 5 | `term_ui` (own process) | `AppWindow`, clipboard text; `modifiers`, `watch_root`, `capture_window` | Codex |
| 6 | `menubar_ui` | `DockWindow` (as the bar), `Popup`; other programs' windows, keyboard layouts, pointer grab for drags | Codex |
| 7 | `dock_ui` | `DockWindow`, `Popup`; other programs' windows (list, icons, titles, activate, minimize, close, new-window watching) | Codex |
| 8 | `desktop_ui` | `DesktopWindow`, `Popup`, monitors, work area, drag and drop, clipboard files | Codex |
| 9 | `folder_ui` | `AppWindow`, `Popup`, `DragTarget`, drag and drop, clipboard files | Codex |
| 10 | `ui.rs` | Search and Apps popups, `capture_screen` (Apps backdrop) | Claude |
| 11 | `lock_ui` (own process) | `Popup` as a lock surface (`show_lock`, `regrab`), `restore_focus`, `watch_stacking` | Claude |
| 12 | finish | `Display::x11()` removed; `main.rs` and `guard.rs` (`ServerWatch`, `system_scale`) moved too; the test `only_the_door_names_the_backend` | Claude |

## Capabilities

While the Wayland side is being built, a door call without its Wayland side
answers "nothing" there (or an error, for calls that create something). Each
such call names what is missing — a `mimshel_platform::Capability`:
`WindowProperties`, `PointerPosition`, `ScreenCapture`, `ScreenLock`.

`KeyboardLayouts` has its Wayland side since 2026-11-15. A Wayland client is
told little here: the keymap has the layouts' descriptions but not their
codes, and the active layout comes only to the window that has the keyboard,
which a panel never has. So the compositor tells the shell on a protocol of
our own, `mimshel_keyboard_v1` (`crates/shell-protocol`, the XML is in its
`protocol/` folder; client and server code are generated from it): the
layouts' codes, the active one's number at every change, and a request to
switch. Only the shell's connection is offered it; another program of ours
knows the active layout's number while it is typed in, and nothing else.

`DragAndDrop` has its Wayland side since 2026-11-15
(`crates/wayland/src/dnd.rs`, `wl_data_device`). The compositor takes the
pointer for the whole drag, so a part is told the same things as on X11 in
other words: motions while the drag is over the window it started from, one
motion off the window (`-1, -1`) when it leaves, one release when the button
goes up — wherever. The window a drag started from never takes the offer: a
release there is the part's own business. A drop is read on a thread of its
own and comes as `Event::Dropped` once the list of files is whole. Whether
the target takes the files is read from the kind of drop the compositor
matches (`wl_data_source.action`), not from `target`, which our compositor
does not pass on. Not carried over: Ctrl for "copy only" (the kinds of drop
are fixed when the drag starts) and a picture of the files for the
compositor to carry outside our own windows.

With these the whole service — menu bar, dock, desktop — starts inside the
nested compositor and draws (seen on a private X server, 2026-11-15, debug
build: `mimshel-compositor --nested --shell env -u DISPLAY … mimshel daemon
--child`; the own wallpaper takes some seconds to draw in a debug build).

`DesktopLayer` and `ScreenArea` have their Wayland side since 2026-11-15: the
desktop's background is a background-layer surface over the whole first
output (`mimshel_wayland::Background`); its picture lives in the shared
buffer only, and a piece of it is replaced in place. The work area is the
output less what our own panels reserve — a client is not told about other
programs' panels, and our compositor gives layers to the shell alone. A
change of the screen comes as `Event::Configure` for `SCREEN`, also when the
compositor has sized the background, which is when the desktop can first be
drawn.

`OtherWindows` has its Wayland side since 2026-11-15
(`crates/wayland/src/toplevels.rs`, `wlr-foreign-toplevel-management`): the
list of other programs' windows, their titles and app ids, the active one,
and activating, minimizing and closing them. Desktop state events come for
the window id `mimshel_wayland::SCREEN` (`Display::is_screen`). What a Wayland
client is never told about another window — its own icon, its rectangle, its
menu address, its process — is `WindowProperties`: the dock matches such a
window by its app id alone. Our own app windows are in the list too, under
other ids than their parts use; `active_window` gives a part's own id when
that window has the keyboard.

The menu bar uses `Workspaces` for the current desktop and workspace count.
X11 reads the root properties when the bar starts and on changes. A button
sends an activation request to the window manager. Its reply through the
current desktop property determines which button is highlighted. Wayland
will need a workspace group for the primary output.

- A part that offers something which needs one of these asks
  `Display::can(Capability)` — **what the screen can do, never which screen
  it is** — and does not show a control with nothing behind it.
- X11 can do all of them. What Wayland lacks is the list `WAYLAND_LACKS` in
  `platform.rs`. The test `wayland_lacks_what_its_calls_say` keeps the list
  and the calls the same in both directions: a call that does nothing must be
  listed, and a capability leaves the list when the last of its calls has its
  Wayland side. Claiming a capability whose call does nothing is worse than
  not claiming it.
- `can` is a lookup in that list: no state, no call to the server (rule 7).
- The service writes what the screen lacks into its log once at its start.

## What things become on Wayland

| Door (X11 today) | Wayland |
|---|---|
| `AppWindow` | `xdg_toplevel` |
| `Popup` | `xdg_popup`, or a layer-shell overlay for full-screen ones (Search, Apps) |
| `Panel` as the menu bar or the dock, reserved space | `wlr-layer-shell` surface, exclusive zone |
| `Background` (X11 `DesktopWindow`) | layer-shell background layer |
| `SelectionOverlay` (X11 `SelectionRenderer`, an XRender picture with XFixes shaping) | small overlay surface, or drawn by the compositor |
| lock screen popup (`show_lock`, grabs) | `ext-session-lock-v1` |
| other programs' windows: list, active, title, icon, activate, minimize, close | `ext-foreign-toplevel-list` + `wlr-foreign-toplevel-management` (our compositor implements them) |
| new program windows and their first frame (`watch_new_windows`, `undrawn_over`) | our compositor tells the shell directly |
| monitors, primary area, work area | outputs from the compositor; work area = output minus exclusive zones |
| `watch_desktop` (active window, window list, work area, screen/monitor changes) | desktop state and output changes from our compositor |
| keyboard layouts and groups | the compositor's xkb keymap |
| clipboard files (`copy_files`, `clipboard_files`) | `wl_data_device` with `text/uri-list` and `x-special/gnome-copied-files` |
| drag and drop (`drag_begin`, `drag_motion`, `drag_end`, `take_drop`) | `wl_data_device` / `wl_data_source` |
| clipboard text | `wl_data_device` |
| `capture_screen` / `capture_window` | the compositor renders them (screencopy) |
| `origin` of our own window | not known to a Wayland client; only our own compositor can tell |
