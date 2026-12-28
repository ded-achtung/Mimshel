#[path = "support/input.rs"]
mod input;
use mimshel_compositor::backend::headless::Server;
use std::{
    io::Write,
    os::{fd::AsFd, unix::net::UnixStream},
    sync::mpsc,
    time::Duration,
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    protocol::{
        wl_buffer, wl_compositor, wl_output, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
    },
};
use wayland_protocols::xdg::decoration::zv1::client::{
    zxdg_decoration_manager_v1, zxdg_toplevel_decoration_v1,
};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
#[derive(Default)]
struct Client {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    shell: Option<xdg_wm_base::XdgWmBase>,
    decoration: Option<zxdg_decoration_manager_v1::ZxdgDecorationManagerV1>,
    mode: Option<zxdg_toplevel_decoration_v1::Mode>,
    size: (i32, i32),
    output: Option<wl_output::WlOutput>,
    seat: Option<wl_seat::WlSeat>,
    active_frame_available: bool,
    layer: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
    foreign: Option<zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1>,
    list: Option<ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1>,
    handles: Vec<(
        zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1,
        String,
    )>,
    ext_titles: Vec<String>,
    lock: Option<ext_session_lock_manager_v1::ExtSessionLockManagerV1>,
    locked: usize,
    finished: usize,
    idle: Option<ext_idle_notifier_v1::ExtIdleNotifierV1>,
    idled: usize,
    resumed: usize,
    activation: Option<xdg_activation_v1::XdgActivationV1>,
    token: Option<String>,
    app_ids: Vec<String>,
    close_requests: usize,
    layer_configures: usize,
}
impl Dispatch<wl_registry::WlRegistry, ()> for Client {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "mimshel_active_frame_v1" => state.active_frame_available = true,
                "wl_output" => state.output = Some(registry.bind(name, 3, qh, ())),
                "wl_seat" => state.seat = Some(registry.bind(name, 7, qh, ())),
                "zwlr_layer_shell_v1" => state.layer = Some(registry.bind(name, 4, qh, ())),
                "zwlr_foreign_toplevel_manager_v1" => {
                    state.foreign = Some(registry.bind(name, 3, qh, ()))
                }
                "ext_foreign_toplevel_list_v1" => state.list = Some(registry.bind(name, 1, qh, ())),
                "ext_session_lock_manager_v1" => state.lock = Some(registry.bind(name, 1, qh, ())),
                "ext_idle_notifier_v1" => state.idle = Some(registry.bind(name, 1, qh, ())),
                "xdg_activation_v1" => state.activation = Some(registry.bind(name, 1, qh, ())),
                "wl_compositor" => {
                    state.compositor = Some(registry.bind(name, version.min(4), qh, ()))
                }
                "wl_shm" => state.shm = Some(registry.bind(name, 1, qh, ())),
                "zxdg_decoration_manager_v1" => {
                    state.decoration = Some(registry.bind(name, 1, qh, ()))
                }
                "xdg_wm_base" => state.shell = Some(registry.bind(name, version.min(3), qh, ())),
                _ => {}
            }
        }
    }
}
impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Client {
    fn event(
        _: &mut Self,
        shell: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            shell.pong(serial);
        }
    }
}
impl Dispatch<xdg_surface::XdgSurface, ()> for Client {
    fn event(
        _: &mut Self,
        surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
        }
    }
}
delegate_noop!(Client: ignore wl_compositor::WlCompositor);
delegate_noop!(Client: ignore wayland_client::protocol::wl_pointer::WlPointer);
delegate_noop!(Client: ignore wl_surface::WlSurface);
delegate_noop!(Client: ignore wl_shm::WlShm);
delegate_noop!(Client: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Client: ignore wl_buffer::WlBuffer);
delegate_noop!(Client: ignore zxdg_decoration_manager_v1::ZxdgDecorationManagerV1);
impl Dispatch<xdg_toplevel::XdgToplevel, ()> for Client {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } => state.size = (width, height),
            xdg_toplevel::Event::Close => state.close_requests += 1,
            _ => {}
        }
    }
}
impl Dispatch<zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1, ()> for Client {
    fn event(
        state: &mut Self,
        _: &zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1,
        event: zxdg_toplevel_decoration_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_toplevel_decoration_v1::Event::Configure {
            mode: wayland_client::WEnum::Value(mode),
        } = event
        {
            state.mode = Some(mode);
        }
    }
}

use wayland_protocols::{
    ext::{
        foreign_toplevel_list::v1::client::{
            ext_foreign_toplevel_handle_v1, ext_foreign_toplevel_list_v1,
        },
        idle_notify::v1::client::{ext_idle_notification_v1, ext_idle_notifier_v1},
        session_lock::v1::client::{
            ext_session_lock_manager_v1, ext_session_lock_surface_v1, ext_session_lock_v1,
        },
    },
    xdg::activation::v1::client::{xdg_activation_token_v1, xdg_activation_v1},
};
use wayland_protocols_wlr::{
    foreign_toplevel::v1::client::{
        zwlr_foreign_toplevel_handle_v1, zwlr_foreign_toplevel_manager_v1,
    },
    layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1},
};
delegate_noop!(Client: ignore wl_output::WlOutput);
delegate_noop!(Client: ignore wl_seat::WlSeat);
delegate_noop!(Client: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(Client: ignore ext_session_lock_manager_v1::ExtSessionLockManagerV1);
delegate_noop!(Client: ignore ext_idle_notifier_v1::ExtIdleNotifierV1);
delegate_noop!(Client: ignore xdg_activation_v1::XdgActivationV1);
impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for Client {
    fn event(
        state: &mut Self,
        surface: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_layer_surface_v1::Event::Configure { serial, .. } = event {
            state.layer_configures += 1;
            surface.ack_configure(serial);
        }
    }
}
impl Dispatch<zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1, ()> for Client {
    fn event(
        state: &mut Self,
        _: &zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event {
            state.handles.push((toplevel, String::new()));
        }
    }
    wayland_client::event_created_child!(Client, zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1, [0 => (zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1, ())]);
}
impl Dispatch<zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1, ()> for Client {
    fn event(
        state: &mut Self,
        h: &zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_foreign_toplevel_handle_v1::Event::Title { title } = event
            && let Some((_, t)) = state.handles.iter_mut().find(|(handle, _)| handle == h)
        {
            *t = title;
        }
    }
}
impl Dispatch<ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1, ()> for Client {
    fn event(
        _: &mut Self,
        _: &ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1,
        _: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
    wayland_client::event_created_child!(Client, ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1, [0 => (ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1, ())]);
}
impl Dispatch<ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1, ()> for Client {
    fn event(
        state: &mut Self,
        _: &ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_foreign_toplevel_handle_v1::Event::Title { title } => state.ext_titles.push(title),
            ext_foreign_toplevel_handle_v1::Event::AppId { app_id } => state.app_ids.push(app_id),
            _ => {}
        }
    }
}
impl Dispatch<ext_session_lock_v1::ExtSessionLockV1, ()> for Client {
    fn event(
        state: &mut Self,
        _: &ext_session_lock_v1::ExtSessionLockV1,
        event: ext_session_lock_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_session_lock_v1::Event::Locked => state.locked += 1,
            ext_session_lock_v1::Event::Finished => state.finished += 1,
            _ => {}
        }
    }
}
impl Dispatch<ext_session_lock_surface_v1::ExtSessionLockSurfaceV1, ()> for Client {
    fn event(
        _: &mut Self,
        surface: &ext_session_lock_surface_v1::ExtSessionLockSurfaceV1,
        event: ext_session_lock_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_session_lock_surface_v1::Event::Configure { serial, .. } = event {
            surface.ack_configure(serial);
        }
    }
}
impl Dispatch<ext_idle_notification_v1::ExtIdleNotificationV1, ()> for Client {
    fn event(
        state: &mut Self,
        _: &ext_idle_notification_v1::ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_idle_notification_v1::Event::Idled => state.idled += 1,
            ext_idle_notification_v1::Event::Resumed => state.resumed += 1,
            _ => {}
        }
    }
}
impl Dispatch<xdg_activation_token_v1::XdgActivationTokenV1, ()> for Client {
    fn event(
        state: &mut Self,
        _: &xdg_activation_token_v1::XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            state.token = Some(token);
        }
    }
}

type Command = Box<dyn FnOnce(&mut mimshel_compositor::state::State) + Send>;
struct Harness {
    runtime: tempfile::TempDir,
    commands: mpsc::Sender<Option<Command>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Harness {
    fn new() -> Self {
        let runtime = tempfile::tempdir().unwrap();
        let path = runtime.path().join("shell");
        let (commands, requests) = mpsc::channel::<Option<Command>>();
        let (ready, started) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut server = Server::private(&path).unwrap();
            ready.send(()).unwrap();
            let mut scene = Vec::new();
            loop {
                server.dispatch(Some(Duration::from_millis(2))).unwrap();
                // The headless backend models presentation by inspecting the exact
                // source list consumed by GLES before acknowledging the lock.
                mimshel_compositor::render::scene(&server.state, &mut scene);
                if server.state.protocols.locked {
                    assert!(scene.iter().all(|e| matches!(
                        e,
                        mimshel_compositor::render::SceneElement::Surface { lock: true, .. }
                    )));
                }
                server.state.lock_frame_presented();
                match requests.try_recv() {
                    Ok(Some(command)) => command(&mut server.state),
                    Ok(None) => break,
                    Err(_) => {}
                }
            }
        });
        started.recv_timeout(Duration::from_secs(30)).unwrap();
        Self {
            runtime,
            commands,
            thread: Some(thread),
        }
    }
    fn client(&self) -> Peer {
        let (server_socket, client_socket) = UnixStream::pair().unwrap();
        self.inspect(move |s| {
            s.dh.insert_client(
                server_socket,
                std::sync::Arc::new(mimshel_compositor::state::ClientState::privileged()),
            )
            .unwrap();
        });
        Peer::from_socket(client_socket)
    }
    fn inspect<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut mimshel_compositor::state::State) -> T + Send + 'static,
    ) -> T {
        let (tx, rx) = mpsc::channel();
        self.commands
            .send(Some(Box::new(move |s| tx.send(f(s)).unwrap())))
            .unwrap();
        rx.recv_timeout(Duration::from_secs(30)).unwrap()
    }
}
impl Drop for Harness {
    fn drop(&mut self) {
        let _ = self.commands.send(None);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
struct Peer {
    _connection: Connection,
    queue: wayland_client::EventQueue<Client>,
    state: Client,
}
impl Peer {
    fn new(path: &std::path::Path) -> Self {
        Self::from_socket(UnixStream::connect(path).unwrap())
    }
    fn from_socket(socket: UnixStream) -> Self {
        let connection = Connection::from_socket(socket).unwrap();
        let mut queue = connection.new_event_queue();
        connection.display().get_registry(&queue.handle(), ());
        let mut state = Client::default();
        queue.roundtrip(&mut state).unwrap();
        queue.roundtrip(&mut state).unwrap();
        Self {
            _connection: connection,
            queue,
            state,
        }
    }
    fn sync(&mut self) {
        self.queue.roundtrip(&mut self.state).unwrap();
        self.queue.roundtrip(&mut self.state).unwrap();
    }
    fn wait_for(&mut self, ready: impl Fn(&Client) -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            self.sync();
            if ready(&self.state) {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "client event timed out"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn buffer(&self, surface: &wl_surface::WlSurface, w: i32, h: i32) {
        let qh = self.queue.handle();
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&vec![255; (w * h * 4) as usize]).unwrap();
        let pool = self
            .state
            .shm
            .as_ref()
            .unwrap()
            .create_pool(file.as_fd(), w * h * 4, &qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, &qh, ());
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
    }
    fn window(&mut self, title: &str) -> (wl_surface::WlSurface, xdg_toplevel::XdgToplevel) {
        let qh = self.queue.handle();
        let surface = self
            .state
            .compositor
            .as_ref()
            .unwrap()
            .create_surface(&qh, ());
        let xdg = self
            .state
            .shell
            .as_ref()
            .unwrap()
            .get_xdg_surface(&surface, &qh, ());
        let top = xdg.get_toplevel(&qh, ());
        top.set_title(title.into());
        top.set_app_id(format!("test.{title}"));
        surface.commit();
        self.sync();
        self.buffer(&surface, 100, 80);
        self.sync();
        (surface, top)
    }
}

#[test]
fn layer_remap_gets_a_fresh_configure() {
    let h = Harness::new();
    let mut p = h.client();
    let qh = p.queue.handle();
    let surface = p.state.compositor.as_ref().unwrap().create_surface(&qh, ());
    let layer = p.state.layer.as_ref().unwrap().get_layer_surface(
        &surface,
        p.state.output.as_ref(),
        zwlr_layer_shell_v1::Layer::Overlay,
        "remap".into(),
        &qh,
        (),
    );
    layer.set_size(100, 32);
    layer.set_exclusive_zone(-1);
    surface.commit();
    p.sync();
    assert!(p.state.layer_configures > 0);
    p.buffer(&surface, 100, 32);
    p.sync();
    let mapped = |s: &mut mimshel_compositor::state::State| {
        let mut scene = Vec::new();
        mimshel_compositor::render::scene(s, &mut scene);
        !scene.is_empty()
    };
    assert!(h.inspect(mapped));
    let before = p.state.layer_configures;
    surface.attach(None, 0, 0);
    surface.commit();
    p.sync();
    assert!(!h.inspect(mapped));
    // Smithay may trigger the new configure during the NULL-buffer commit.
    // Unmapping resets the layer properties; showing it starts over.
    layer.set_size(100, 32);
    layer.set_exclusive_zone(-1);
    surface.commit();
    p.sync();
    assert!(
        p.state.layer_configures > before,
        "remap needs a new configure"
    );
    p.buffer(&surface, 100, 32);
    p.sync();
    assert!(h.inspect(mapped));
}

#[test]
fn exclusive_layer_constrains_placement_and_maximize() {
    let h = Harness::new();
    let mut p = h.client();
    let qh = p.queue.handle();
    let surface = p.state.compositor.as_ref().unwrap().create_surface(&qh, ());
    let layer = p.state.layer.as_ref().unwrap().get_layer_surface(
        &surface,
        p.state.output.as_ref(),
        zwlr_layer_shell_v1::Layer::Top,
        "panel".into(),
        &qh,
        (),
    );
    layer.set_size(0, 32);
    layer.set_anchor(
        zwlr_layer_surface_v1::Anchor::Top
            | zwlr_layer_surface_v1::Anchor::Left
            | zwlr_layer_surface_v1::Anchor::Right,
    );
    layer.set_margin(5, 0, 0, 0);
    layer.set_exclusive_zone(32);
    surface.commit();
    p.sync();
    p.buffer(&surface, 1280, 32);
    p.sync();
    let (_, top) = p.window("one");
    assert!(h.inspect(|s| s.model.windows[0].rect.y) >= 37);
    top.set_maximized();
    p.sync();
    assert_eq!(p.state.size, (1280, 733));
    assert_eq!(h.inspect(|s| s.model.windows[0].rect.y), 37);
    top.set_fullscreen(None);
    p.sync();
    assert_eq!(p.state.size, (1280, 800));
    assert!(h.inspect(|s| {
        let mut scene = Vec::new();
        mimshel_compositor::render::scene(s, &mut scene);
        s.pointer = (20.0, 15.0).into();
        matches!(
            scene.as_slice(),
            [mimshel_compositor::render::SceneElement::Window(_)]
        ) && s.surface_under().is_some_and(|(_, p)| p.y == 0.0)
    }));
    top.unset_fullscreen();
    p.sync();
    assert_eq!(p.state.size, (1280, 733));
    assert!(h.inspect(|s| s.surface_under().is_some_and(|(_, p)| p.y == 5.0)));
    layer.destroy();
    surface.destroy();
    p.sync();
    assert_eq!(h.inspect(|s| s.model.area.y), 0);
}

#[test]
fn stationary_pointer_follows_minimize_and_restore() {
    let h = Harness::new();
    let mut p = h.client();
    let _a = p.window("a");
    let (_, b) = p.window("b");
    let first = h.inspect(|s| {
        s.pointer = (65.0, 72.0).into();
        s.pointer_inside = true;
        s.dirty = true;
        s.refresh();
        s.pointer_handle.current_focus().unwrap().id()
    });
    b.set_minimized();
    p.sync();
    let next = h.inspect(|s| s.pointer_handle.current_focus().unwrap().id());
    assert_ne!(first, next);
    assert_eq!(
        h.inspect(|s| {
            s.model.restore_recent();
            s.configure_windows();
            s.refresh();
            s.pointer_handle.current_focus().unwrap().id()
        }),
        first
    );
}

#[test]
fn foreign_lists_and_activation_raise_bottom_window() {
    let h = Harness::new();
    let mut windows = h.client();
    let mut dock = h.client();
    let (a, _) = windows.window("one");
    let _b = windows.window("two");
    dock.sync();
    assert_eq!(dock.state.handles.len(), 2);
    assert_eq!(dock.state.ext_titles, ["one", "two"]);
    assert_eq!(dock.state.app_ids, ["test.one", "test.two"]);
    let before = h.inspect(|s| s.model.focus);
    dock.state
        .handles
        .iter()
        .find(|(_, t)| t == "one")
        .unwrap()
        .0
        .activate(dock.state.seat.as_ref().unwrap());
    dock.sync();
    assert_ne!(h.inspect(|s| s.model.focus), before);
    assert_eq!(
        h.inspect(|s| s.model.focus),
        h.inspect(|s| s.model.windows.last().map(|w| w.id))
    );
    dock.state
        .handles
        .iter()
        .find(|(_, title)| title == "two")
        .unwrap()
        .0
        .activate(dock.state.seat.as_ref().unwrap());
    dock.sync();
    assert_eq!(h.inspect(|s| s.model.focus), before);
    let token = dock
        .state
        .activation
        .as_ref()
        .unwrap()
        .get_activation_token(&dock.queue.handle(), ());
    token.commit();
    dock.sync();
    let token_text = dock.state.token.take().unwrap();
    windows
        .state
        .activation
        .as_ref()
        .unwrap()
        .activate(token_text.clone(), &a);
    windows.sync();
    let first = h.inspect(|s| s.model.focus);
    assert_ne!(first, before);
    dock.state
        .handles
        .iter()
        .find(|(_, t)| t == "two")
        .unwrap()
        .0
        .activate(dock.state.seat.as_ref().unwrap());
    dock.sync();
    assert_ne!(h.inspect(|s| s.model.focus), first);
    windows
        .state
        .activation
        .as_ref()
        .unwrap()
        .activate(token_text, &a);
    windows.sync();
    assert_ne!(h.inspect(|s| s.model.focus), first);
    // Consumed tokens cannot raise a second time.
    let handle = &dock
        .state
        .handles
        .iter()
        .find(|(_, title)| title == "two")
        .unwrap()
        .0;
    handle.set_maximized();
    dock.sync();
    assert_eq!(
        h.inspect(|s| s.model.windows.last().unwrap().mode),
        mimshel_compositor::model::Mode::Maximized
    );
    let handle = &dock
        .state
        .handles
        .iter()
        .find(|(_, title)| title == "two")
        .unwrap()
        .0;
    handle.set_minimized();
    dock.sync();
    assert_eq!(h.inspect(|s| s.space.elements().count()), 1);
    let handle = &dock
        .state
        .handles
        .iter()
        .find(|(_, title)| title == "two")
        .unwrap()
        .0;
    handle.unset_minimized();
    dock.sync();
    assert_eq!(
        h.inspect(|s| s.model.windows.last().unwrap().mode),
        mimshel_compositor::model::Mode::Maximized
    );
    let handle = &dock
        .state
        .handles
        .iter()
        .find(|(_, title)| title == "two")
        .unwrap()
        .0;
    handle.unset_maximized();
    handle.close();
    dock.sync();
    windows.sync();
    assert_eq!(windows.state.close_requests, 1);
    token.destroy();
}

#[test]
fn lock_client_death_keeps_scene_black_until_replacement_unlocks() {
    let h = Harness::new();
    let mut app = h.client();
    let _window = app.window("private");
    {
        let mut lock = h.client();
        let qh = lock.queue.handle();
        let session = lock.state.lock.as_ref().unwrap().lock(&qh, ());
        lock.sync();
        assert_eq!(lock.state.locked, 1);
        let surface = lock
            .state
            .compositor
            .as_ref()
            .unwrap()
            .create_surface(&qh, ());
        let _ls = session.get_lock_surface(&surface, lock.state.output.as_ref().unwrap(), &qh, ());
        lock.sync();
        lock.buffer(&surface, 1280, 800);
        lock.sync();
        assert_eq!(
            h.inspect(|s| {
                let mut scene = Vec::new();
                mimshel_compositor::render::scene(s, &mut scene);
                scene.len()
            }),
            1
        );
        let mut rival = h.client();
        let _rejected = rival
            .state
            .lock
            .as_ref()
            .unwrap()
            .lock(&rival.queue.handle(), ());
        rival.sync();
        assert_eq!(rival.state.finished, 1);
        assert!(h.inspect(|s| s.protocols.locked));
        // Drop the connection and all proxies, as when a locker is killed.
    }
    app.sync();
    assert!(h.inspect(|s| s.protocols.locked));
    assert!(h.inspect(|s| {
        let mut scene = Vec::new();
        mimshel_compositor::render::scene(s, &mut scene);
        scene.is_empty() && s.keyboard.current_focus().is_none() && s.surface_under().is_none()
    }));
    let mut replacement = h.client();
    let qh = replacement.queue.handle();
    let session = replacement.state.lock.as_ref().unwrap().lock(&qh, ());
    replacement.sync();
    assert_eq!(replacement.state.locked, 1);
    let surface = replacement
        .state
        .compositor
        .as_ref()
        .unwrap()
        .create_surface(&qh, ());
    let _ls = session.get_lock_surface(
        &surface,
        replacement.state.output.as_ref().unwrap(),
        &qh,
        (),
    );
    replacement.sync();
    replacement.buffer(&surface, 1280, 800);
    replacement.sync();
    session.unlock_and_destroy();
    replacement.sync();
    assert!(!h.inspect(|s| s.protocols.locked));
}

#[test]
fn idle_timeout_and_input_reset_do_not_request_frames() {
    let h = Harness::new();
    let mut p = h.client();
    let _notification = p.state.idle.as_ref().unwrap().get_idle_notification(
        60,
        p.state.seat.as_ref().unwrap(),
        &p.queue.handle(),
        (),
    );
    p.sync();
    h.inspect(|s| s.dirty = false);
    p.wait_for(|state| state.idled == 1);
    assert!(!h.inspect(|s| s.dirty));
    h.inspect(input::click);
    p.sync();
    assert_eq!(p.state.resumed, 1);
    p.wait_for(|state| state.idled == 2);
}

#[test]
fn layer_keyboard_interactivity_and_unmap() {
    let h = Harness::new();
    let mut app = h.client();
    let _window = app.window("app");
    let mut panel = h.client();
    let qh = panel.queue.handle();
    let surface = panel
        .state
        .compositor
        .as_ref()
        .unwrap()
        .create_surface(&qh, ());
    let layer = panel.state.layer.as_ref().unwrap().get_layer_surface(
        &surface,
        panel.state.output.as_ref(),
        zwlr_layer_shell_v1::Layer::Overlay,
        "panel".into(),
        &qh,
        (),
    );
    layer.set_size(0, 32);
    layer.set_anchor(
        zwlr_layer_surface_v1::Anchor::Top
            | zwlr_layer_surface_v1::Anchor::Left
            | zwlr_layer_surface_v1::Anchor::Right,
    );
    surface.commit();
    panel.sync();
    panel.buffer(&surface, 1280, 32);
    panel.sync();
    let app_focus = h.inspect(|s| s.keyboard.current_focus().map(|f| f.id()));
    h.inspect(|s| {
        s.pointer = (100.0, 10.0).into();
        input::click(s);
    });
    assert_eq!(
        h.inspect(|s| s.keyboard.current_focus().map(|f| f.id())),
        app_focus
    );
    layer.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::OnDemand);
    surface.commit();
    panel.sync();
    h.inspect(input::click);
    assert_ne!(
        h.inspect(|s| s.keyboard.current_focus().map(|f| f.id())),
        app_focus
    );
    let focused_panel = h.inspect(|s| s.keyboard.current_focus().map(|f| f.id()));
    surface.commit();
    panel.sync();
    assert_eq!(
        h.inspect(|s| s.keyboard.current_focus().map(|f| f.id())),
        focused_panel
    );
    layer.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive);
    surface.commit();
    panel.sync();
    h.inspect(|s| {
        s.pointer = (100.0, 100.0).into();
        input::click(s);
    });
    assert_ne!(
        h.inspect(|s| s.keyboard.current_focus().map(|f| f.id())),
        app_focus
    );
    surface.attach(None, 0, 0);
    surface.commit();
    panel.sync();
    assert_eq!(
        h.inspect(|s| s.keyboard.current_focus().map(|f| f.id())),
        app_focus
    );
    assert!(h.inspect(|s| {
        let mut scene = Vec::new();
        mimshel_compositor::render::scene(s, &mut scene);
        scene
            .iter()
            .all(|e| matches!(e, mimshel_compositor::render::SceneElement::Window(_)))
    }));
}

#[test]
fn layer_render_and_pointer_order_follow_protocol_layers() {
    let h = Harness::new();
    let mut p = h.client();
    let _window = p.window("window");
    let qh = p.queue.handle();
    let mut surfaces = Vec::new();
    // Creation order deliberately differs from protocol stacking order.
    for (kind, namespace) in [
        (zwlr_layer_shell_v1::Layer::Overlay, "overlay"),
        (zwlr_layer_shell_v1::Layer::Background, "background"),
        (zwlr_layer_shell_v1::Layer::Top, "top"),
        (zwlr_layer_shell_v1::Layer::Bottom, "bottom"),
    ] {
        let surface = p.state.compositor.as_ref().unwrap().create_surface(&qh, ());
        let layer = p.state.layer.as_ref().unwrap().get_layer_surface(
            &surface,
            p.state.output.as_ref(),
            kind,
            namespace.into(),
            &qh,
            (),
        );
        layer.set_size(0, 32);
        layer.set_anchor(
            zwlr_layer_surface_v1::Anchor::Top
                | zwlr_layer_surface_v1::Anchor::Left
                | zwlr_layer_surface_v1::Anchor::Right,
        );
        surface.commit();
        p.sync();
        p.buffer(&surface, 1280, 32);
        p.sync();
        surfaces.push((surface, layer));
    }
    assert_eq!(
        h.inspect(|s| {
            let mut scene = Vec::new();
            mimshel_compositor::render::scene(s, &mut scene);
            let output = s.space.outputs().next().unwrap();
            let map = smithay::desktop::layer_map_for_output(output);
            scene
                .iter()
                .map(|e| match e {
                    mimshel_compositor::render::SceneElement::Window(_) => "window".to_owned(),
                    mimshel_compositor::render::SceneElement::Surface { surface, .. } => map
                        .layer_for_surface(surface, smithay::desktop::WindowSurfaceType::ALL)
                        .unwrap()
                        .namespace()
                        .to_owned(),
                })
                .collect::<Vec<_>>()
        }),
        ["overlay", "top", "window", "bottom", "background"]
    );
    assert_eq!(
        h.inspect(|s| {
            s.pointer = (20.0, 10.0).into();
            let (surface, _) = s.surface_under().unwrap();
            let output = s.space.outputs().next().unwrap();
            smithay::desktop::layer_map_for_output(output)
                .layer_for_surface(&surface, smithay::desktop::WindowSurfaceType::ALL)
                .unwrap()
                .namespace()
                .to_owned()
        }),
        "overlay"
    );
}

#[test]
fn shell_globals_are_private_and_ordinary_serialless_tokens_cannot_activate() {
    let h = Harness::new();
    let mut ordinary = Peer::new(&h.runtime.path().join("shell"));
    assert!(!ordinary.state.active_frame_available);
    assert!(ordinary.state.layer.is_none());
    assert!(ordinary.state.foreign.is_none());
    assert!(ordinary.state.list.is_none());
    assert!(ordinary.state.lock.is_none());
    assert!(ordinary.state.idle.is_none());
    let shell = h.client();
    assert!(shell.state.active_frame_available);
    assert!(shell.state.layer.is_some());
    assert!(shell.state.foreign.is_some());
    assert!(shell.state.list.is_some());
    assert!(shell.state.lock.is_some());
    assert!(shell.state.idle.is_some());
    let (first, _) = ordinary.window("first");
    ordinary.window("second");
    let before = h.inspect(|s| s.model.focus);
    let token = ordinary
        .state
        .activation
        .as_ref()
        .unwrap()
        .get_activation_token(&ordinary.queue.handle(), ());
    token.commit();
    ordinary.sync();
    // xdg-activation always returns an opaque string; rejected tokens are untracked.
    ordinary
        .state
        .activation
        .as_ref()
        .unwrap()
        .activate(ordinary.state.token.take().unwrap(), &first);
    ordinary.sync();
    assert_eq!(h.inspect(|s| s.model.focus), before);
    ordinary
        .state
        .seat
        .as_ref()
        .unwrap()
        .get_pointer(&ordinary.queue.handle(), ());
    ordinary.sync();
    let serial: u32 = h.inspect(|s| {
        let rect = s.model.rect(s.windows[1].0).unwrap();
        s.pointer = (f64::from(rect.x + 10), f64::from(rect.y + 40)).into();
        let surface = mimshel_compositor::xwayland::surface(&s.windows[1].1).unwrap();
        let focus = mimshel_compositor::xwayland::Focus::pointer(s, surface);
        s.pointer_handle.clone().motion(
            s,
            Some((focus, (0., 0.).into())),
            &smithay::input::pointer::MotionEvent {
                location: s.pointer,
                serial: smithay::utils::SERIAL_COUNTER.next_serial(),
                time: 1,
            },
        );
        input::click(s);
        s.last_input.as_ref().unwrap().1.into()
    });
    let mut another = Peer::new(&h.runtime.path().join("shell"));
    let token = another
        .state
        .activation
        .as_ref()
        .unwrap()
        .get_activation_token(&another.queue.handle(), ());
    token.set_serial(serial, another.state.seat.as_ref().unwrap());
    token.commit();
    another.sync();
    ordinary
        .state
        .activation
        .as_ref()
        .unwrap()
        .activate(another.state.token.take().unwrap(), &first);
    ordinary.sync();
    assert_eq!(
        h.inspect(|s| s.model.focus),
        before,
        "another client reused an input serial"
    );
    let token = ordinary
        .state
        .activation
        .as_ref()
        .unwrap()
        .get_activation_token(&ordinary.queue.handle(), ());
    token.set_serial(serial, ordinary.state.seat.as_ref().unwrap());
    token.commit();
    ordinary.sync();
    ordinary
        .state
        .activation
        .as_ref()
        .unwrap()
        .activate(ordinary.state.token.take().unwrap(), &first);
    ordinary.sync();
    assert_ne!(
        h.inspect(|s| s.model.focus),
        before,
        "valid input serial did not activate"
    );
}

// Re-enter this test executable as an actual --shell client, an ordinary
// -- command, and the shell's child. connect_to_env must consume the capability.
#[test]
fn shell_connection_probe() {
    let Ok(role) = std::env::var("MIMSHEL_SHELL_PROBE") else {
        return;
    };
    let connection = Connection::connect_to_env().unwrap();
    assert!(std::env::var_os("WAYLAND_SOCKET").is_none());
    let mut queue = connection.new_event_queue();
    connection.display().get_registry(&queue.handle(), ());
    let mut client = Client::default();
    queue.roundtrip(&mut client).unwrap();
    let privileged = role == "shell" || role == "restarted";
    assert_eq!(client.active_frame_available, privileged);
    assert_eq!(client.layer.is_some(), privileged);
    assert_eq!(client.lock.is_some(), privileged);
    assert_eq!(client.idle.is_some(), privileged);
    assert_eq!(client.list.is_some(), privileged);
    assert_eq!(client.foreign.is_some(), privileged);
    if role == "restarted" {
        // Every start of the shell leaves a line and ends at once.
        let mut starts = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(
                std::path::PathBuf::from(std::env::var_os("MIMSHEL_PROBE_DIR").unwrap())
                    .join("starts"),
            )
            .unwrap();
        starts.write_all(b"privileged\n").unwrap();
        return;
    }
    if privileged {
        // Wait for eager XWayland initialization before the parent tears down
        // this short session and its runtime directory.
        let (_x11, _) = x11rb::connect(None).unwrap();
        assert!(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "shell_connection_probe", "--nocapture"])
                .env("MIMSHEL_SHELL_PROBE", "child")
                .status()
                .unwrap()
                .success()
        );
    }
    std::fs::write(
        std::path::PathBuf::from(std::env::var_os("MIMSHEL_PROBE_DIR").unwrap()).join(role),
        b"ok",
    )
    .unwrap();
}

#[test]
fn nested_shell_gets_capability_but_its_child_and_command_do_not() {
    if std::env::var_os("DISPLAY").is_none()
        || std::process::Command::new("Xwayland")
            .arg("-version")
            .output()
            .is_err()
    {
        eprintln!("SKIP: --shell process test needs DISPLAY and Xwayland");
        return;
    }
    let runtime = tempfile::tempdir().unwrap();
    let executable = std::env::current_exe().unwrap();
    let mut compositor = std::process::Command::new(env!("CARGO_BIN_EXE_mimshel-compositor"))
        .args([
            "--nested",
            "--shell",
            "env",
            "MIMSHEL_SHELL_PROBE=shell",
            "dbus-run-session",
        ])
        .arg(&executable)
        .args([
            "--exact",
            "shell_connection_probe",
            "--nocapture",
            "--",
            "env",
            "MIMSHEL_SHELL_PROBE=ordinary",
        ])
        .arg(&executable)
        .args(["--exact", "shell_connection_probe", "--nocapture"])
        .env("XDG_RUNTIME_DIR", runtime.path())
        .env("MIMSHEL_PROBE_DIR", runtime.path())
        .env_remove("WAYLAND_SOCKET")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("MIMSHEL_COMPOSITOR_OPEN_PROTOCOLS")
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let success = loop {
        if ["shell", "child", "ordinary"]
            .iter()
            .all(|name| runtime.path().join(name).exists())
        {
            break true;
        }
        if compositor.try_wait().unwrap().is_some() || std::time::Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    use smithay::reexports::rustix::process::{Pid, Signal, kill_process};
    kill_process(Pid::from_child(&compositor), Signal::TERM).unwrap();
    compositor.wait().unwrap();
    assert!(success, "shell/ordinary/child connection probe failed");
}

/// The shell's rights belong to its connection. A shell that ends is
/// started again by the compositor on a new connection with the same
/// rights; before, the panels and the lock were gone until the compositor
/// itself was started anew.
#[test]
fn a_shell_that_ends_is_started_again_with_its_rights() {
    if std::env::var_os("DISPLAY").is_none()
        || std::process::Command::new("Xwayland")
            .arg("-version")
            .output()
            .is_err()
    {
        eprintln!("SKIP: --shell process test needs DISPLAY and Xwayland");
        return;
    }
    let runtime = tempfile::tempdir().unwrap();
    let mut compositor = std::process::Command::new(env!("CARGO_BIN_EXE_mimshel-compositor"))
        .args([
            "--nested",
            "--shell",
            "env",
            "MIMSHEL_SHELL_PROBE=restarted",
        ])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "shell_connection_probe", "--nocapture"])
        .env("XDG_RUNTIME_DIR", runtime.path())
        .env("MIMSHEL_PROBE_DIR", runtime.path())
        .env_remove("WAYLAND_SOCKET")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("MIMSHEL_COMPOSITOR_OPEN_PROTOCOLS")
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let starts = || {
        std::fs::read_to_string(runtime.path().join("starts")).map_or(0, |text| {
            text.lines().filter(|l| *l == "privileged").count()
        })
    };
    // The probe ends at once every time: four starts, and after the fifth
    // quick end the compositor leaves the shell alone.
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while starts() < 3 && compositor.try_wait().unwrap().is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "the shell was started {} times",
            starts()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(1500));
    let total = starts();
    use smithay::reexports::rustix::process::{Pid, Signal, kill_process};
    kill_process(Pid::from_child(&compositor), Signal::TERM).unwrap();
    let output = compositor.wait_with_output().unwrap();
    let log = String::from_utf8_lossy(&output.stderr);
    assert_eq!(total, 5, "the first start and four more; log:\n{log}");
    assert!(log.contains("not started again"), "{log}");
}

/// The shell's own Wayland side (`mimshel_wayland`, behind the door of
/// `apps/mimshel`) against the real compositor: other programs' windows are
/// listed with their titles and app ids, the active one is known, and they
/// can be activated, minimized and closed — what the dock and the menu bar
/// do through the window manager on X11.
#[test]
fn the_shells_door_lists_and_controls_other_programs_windows() {
    use mimshel_platform::{Event, Property};
    let h = Harness::new();
    let (server_socket, shell_socket) = UnixStream::pair().unwrap();
    h.inspect(move |s| {
        s.dh.insert_client(
            server_socket,
            std::sync::Arc::new(mimshel_compositor::state::ClientState::privileged()),
        )
        .unwrap();
    });
    let door = std::sync::Arc::new(mimshel_wayland::Display::connect_socket(shell_socket).unwrap());
    assert!(door.sees_other_windows());
    assert!(door.program_windows().is_empty());
    assert_eq!(door.active_window(), None);
    // The part's thread that waits for events.
    let (events, heard) = mpsc::channel();
    {
        let door = door.clone();
        std::thread::spawn(move || {
            while let Ok(event) = door.next_event() {
                if events.send(event).is_err() {
                    break;
                }
            }
        });
    }
    let wait = |what: &str, ready: &dyn Fn() -> bool| {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while !ready() {
            assert!(std::time::Instant::now() < deadline, "waited for: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };

    let mut programs = h.client();
    let (one_surface, one_toplevel) = programs.window("one");
    let _two = programs.window("two");
    wait("two windows in the list", &|| {
        door.program_windows().len() == 2
    });
    let ids = door.program_windows();
    let info = |id: u32| door.window_info(id).unwrap();
    assert_eq!(
        ids.iter().map(|id| info(*id).title).collect::<Vec<_>>(),
        ["one", "two"],
        "in the order they appeared"
    );
    assert_eq!(info(ids[0]).class, "test.one");
    assert_eq!(info(ids[0]).instance, "test.one");
    assert!(!info(ids[0]).minimized);
    assert_eq!(door.window_info(12345), None);
    // The newest window has the keyboard.
    wait("the newest window is active", &|| {
        door.active_window() == Some(ids[1])
    });

    wait("the active frame is available", &|| {
        door.window_frame(ids[1]).is_some()
    });
    assert_eq!(door.window_frame(ids[0]), None);
    let frame = h.inspect(|s| {
        let id = s.model.focus.unwrap();
        let r = s.model.rect(id).unwrap();
        (
            r.x,
            r.y,
            r.width as u32,
            (r.height + s.model.title_height(id)) as u32,
        )
    });
    wait("the new frame belongs to the second window", &|| {
        door.window_frame(ids[1]) == Some(frame)
    });
    h.inspect(|s| {
        let id = s.model.focus.unwrap();
        let mut r = s.model.rect(id).unwrap();
        r.x += 17;
        s.model.geometry(id, r);
        s.sync_positions();
    });
    wait("move notification", &|| {
        door.window_frame(ids[1])
            .is_some_and(|r| r.0 == frame.0 + 17)
    });

    // What the part heard: the list changed, both windows have drawn.
    let mut seen = Vec::new();
    while let Ok(event) = heard.recv_timeout(Duration::from_millis(300)) {
        seen.push(event);
    }
    let screen = mimshel_wayland::SCREEN;
    assert!(seen.contains(&Event::Property {
        window: screen,
        what: Property::ClientList
    }));
    assert!(seen.contains(&Event::Property {
        window: screen,
        what: Property::ActiveWindow
    }));
    for id in &ids {
        assert!(seen.contains(&Event::Drawn { window: *id }), "{seen:?}");
    }

    // The dock's click on a window that is behind.
    door.activate(ids[0]).unwrap();
    wait("the first window is active", &|| {
        door.active_window() == Some(ids[0])
    });
    assert_eq!(
        h.inspect(|s| s.model.focus),
        h.inspect(|s| s.model.windows.last().map(|w| w.id)),
        "activated means raised and focused in the compositor"
    );

    door.minimize(ids[0]).unwrap();
    wait("the first window is minimized", &|| info(ids[0]).minimized);
    assert!(
        heard.try_iter().any(|event| event
            == Event::Property {
                window: ids[0],
                what: Property::State
            }),
        "a state change is told for the window itself"
    );
    // Activating brings it back.
    door.activate(ids[0]).unwrap();
    wait("the first window is back", &|| !info(ids[0]).minimized);

    // «Quit» in the dock's menu: the program is asked to close its window.
    door.close(ids[1]).unwrap();
    programs.wait_for(|client| client.close_requests == 1);

    // A window that goes away leaves the list.
    one_toplevel.destroy();
    one_surface.destroy();
    programs.sync();
    wait("one window is left", &|| door.program_windows() == [ids[1]]);
    assert_eq!(door.window_info(ids[0]), None);

    // Any other connection is told nothing about other programs' windows.
    let ordinary = mimshel_wayland::Display::connect_socket(
        UnixStream::connect(h.runtime.path().join("shell")).unwrap(),
    )
    .unwrap();
    assert!(!ordinary.sees_other_windows());
    assert!(ordinary.program_windows().is_empty());
}

/// The desktop through the shell's door: a background surface over the
/// whole screen under everything else, a picture on it and a piece of the
/// picture replaced; and the area the shell's own panels leave free.
#[test]
fn the_shells_door_draws_the_desktop_and_knows_the_work_area() {
    use mimshel_platform::{Event, Property};
    let h = Harness::new();
    let (server_socket, shell_socket) = UnixStream::pair().unwrap();
    h.inspect(move |s| {
        s.dh.insert_client(
            server_socket,
            std::sync::Arc::new(mimshel_compositor::state::ClientState::privileged()),
        )
        .unwrap();
    });
    let door = std::sync::Arc::new(mimshel_wayland::Display::connect_socket(shell_socket).unwrap());
    let (events, heard) = mpsc::channel();
    {
        let door = door.clone();
        std::thread::spawn(move || {
            while let Ok(event) = door.next_event() {
                if events.send(event).is_err() {
                    break;
                }
            }
        });
    }
    let hear = |wanted: Event| {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            match heard.recv_timeout(left) {
                Ok(event) if event == wanted => return,
                Ok(_) => {}
                Err(_) => panic!("never heard {wanted:?}"),
            }
        }
    };
    let screen = mimshel_wayland::SCREEN;
    let names = || {
        h.inspect(|s| {
            let mut scene = Vec::new();
            mimshel_compositor::render::scene(s, &mut scene);
            let output = s.space.outputs().next().unwrap();
            let map = smithay::desktop::layer_map_for_output(output);
            scene
                .iter()
                .map(|e| match e {
                    mimshel_compositor::render::SceneElement::Window(_) => "window".to_owned(),
                    mimshel_compositor::render::SceneElement::Surface { surface, .. } => map
                        .layer_for_surface(surface, smithay::desktop::WindowSurfaceType::ALL)
                        .unwrap()
                        .namespace()
                        .to_owned(),
                })
                .collect::<Vec<_>>()
        })
    };
    let wait = |what: &str, ready: &dyn Fn() -> bool| {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while !ready() {
            assert!(std::time::Instant::now() < deadline, "waited for: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };

    // The desktop: told when the compositor has sized it, then drawn.
    let background = door.create_background().unwrap();
    hear(Event::Configure { window: screen });
    assert_eq!(door.screen_size(), (1280, 800));
    assert_eq!(door.workarea(), Some((0, 0, 1280, 800)));
    let mut picture = tiny_skia::Pixmap::new(1280, 800).unwrap();
    picture.fill(tiny_skia::Color::from_rgba8(200, 0, 0, 255));
    background.set_wallpaper(&door, &picture).unwrap();
    wait("the desktop on the screen", &|| names() == ["desktop"]);
    assert_eq!(
        h.inspect(|s| {
            let output = s.space.outputs().next().unwrap();
            let map = smithay::desktop::layer_map_for_output(output);
            let layer = map.layers().next().unwrap();
            let area = map.layer_geometry(layer).unwrap();
            (area.loc.x, area.loc.y, area.size.w, area.size.h)
        }),
        (0, 0, 1280, 800),
        "the whole screen"
    );
    // An icon's cell redrawn: inside, over the edge, and off the picture.
    let mut cell = tiny_skia::Pixmap::new(64, 64).unwrap();
    cell.fill(tiny_skia::Color::from_rgba8(0, 0, 200, 255));
    for (x, y) in [(100, 200), (1250, 780), (-30, -30), (5000, 5000)] {
        background.update(&door, &cell, x, y).unwrap();
    }

    // The menu bar keeps its height at the top for itself.
    let bar = door.create_panel("menubar").unwrap();
    bar.set_geometry(&door, 0, 0, 1280, 28).unwrap();
    hear(Event::Expose { window: bar.id() });
    // WorkArea is produced by the shell. It must reach the reader even if
    // the compositor sends nothing after the initial panel configure.
    let (paused, waiting) = mpsc::channel();
    let (resume, resumed) = mpsc::channel::<()>();
    h.commands
        .send(Some(Box::new(move |_| {
            paused.send(()).unwrap();
            let _ = resumed.recv();
        })))
        .unwrap();
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    bar.reserve_top(&door, 28, 0, 1280).unwrap();
    hear(Event::Property {
        window: screen,
        what: Property::WorkArea,
    });
    assert_eq!(door.workarea(), Some((0, 28, 1280, 772)));
    drop(resume);
    let strip = tiny_skia::Pixmap::new(1280, 28).unwrap();
    bar.present(&door, &strip).unwrap();
    wait("the compositor's work area", &|| {
        h.inspect(|s| s.model.area.y) == 28
    });

    // A program's window goes between the bar and the desktop.
    let mut programs = h.client();
    let _window = programs.window("one");
    wait("bar, window, desktop", &|| {
        names() == ["menubar", "window", "desktop"]
    });
    // The desktop is still whole after the pieces.
    background.update(&door, &cell, 300, 300).unwrap();
    wait("still drawn", &|| {
        names() == ["menubar", "window", "desktop"]
    });

    // The picture of files being dragged: a popup that lets the pointer
    // through and has a piece of its picture replaced. The desktop and the
    // folder windows make one at their start; without these two calls the
    // whole shell ended right there.
    let drag = door.create_popup("desktop-drag").unwrap();
    drag.pass_through(&door).unwrap();
    drag.show_passive(&door, 400, 300, 64, 64).unwrap();
    hear(Event::Expose { window: drag.id() });
    drag.present(&door, &cell).unwrap();
    let dot = tiny_skia::Pixmap::new(8, 8).unwrap();
    drag.present_at(&door, &dot, 10, 10).unwrap();
    wait("the drag picture above everything", &|| {
        names() == ["desktop-drag", "menubar", "window", "desktop"]
    });
    assert!(
        h.inspect(|s| {
            s.pointer = (420.0, 320.0).into();
            let output = s.space.outputs().next().unwrap();
            s.surface_under().is_none_or(|(surface, _)| {
                smithay::desktop::layer_map_for_output(output)
                    .layer_for_surface(&surface, smithay::desktop::WindowSurfaceType::ALL)
                    .is_none_or(|layer| layer.namespace() != "desktop-drag")
            })
        }),
        "the pointer goes through the drag picture"
    );
}

/// Keyboard layouts through the shell's door: which there are (from the
/// keymap), which one is active (told by the compositor on the shell's own
/// channel — a panel never has the keyboard), and switching from the shell.
#[test]
fn the_shells_door_knows_and_switches_the_keyboard_layout() {
    use mimshel_platform::Event;
    use smithay::input::keyboard::{Layout, XkbConfig};
    let h = Harness::new();
    let two_layouts = |h: &Harness, layout: &'static str| {
        h.inspect(move |s| {
            s.set_keyboard_layouts(XkbConfig {
                layout,
                options: Some("grp:alt_shift_toggle".into()),
                ..Default::default()
            })
            .unwrap();
        });
    };
    two_layouts(&h, "us,ru");
    let (server_socket, shell_socket) = UnixStream::pair().unwrap();
    h.inspect(move |s| {
        s.dh.insert_client(
            server_socket,
            std::sync::Arc::new(mimshel_compositor::state::ClientState::privileged()),
        )
        .unwrap();
    });
    let door = std::sync::Arc::new(mimshel_wayland::Display::connect_socket(shell_socket).unwrap());
    let (events, heard) = mpsc::channel();
    {
        let door = door.clone();
        std::thread::spawn(move || {
            while let Ok(event) = door.next_event() {
                if events.send(event).is_err() {
                    break;
                }
            }
        });
    }
    let hear = |wanted: Event| {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            match heard.recv_timeout(left) {
                Ok(event) if event == wanted => return,
                Ok(_) => {}
                Err(_) => panic!("never heard {wanted:?}"),
            }
        }
    };
    let wait = |what: &str, ready: &dyn Fn() -> bool| {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while !ready() {
            assert!(std::time::Instant::now() < deadline, "waited for: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let active = || {
        h.inspect(|s| {
            s.keyboard
                .clone()
                .with_xkb_state(s, |context| context.xkb().lock().unwrap().active_layout().0)
        })
    };

    // The shell has no window with the keyboard, and still knows.
    wait("the layouts", &|| door.keyboard_layouts() == ["us", "ru"]);
    assert_eq!(door.keyboard_group(), 0);

    // The user's switching key (here: the compositor's keyboard itself).
    h.inspect(|s| {
        s.keyboard
            .clone()
            .with_xkb_state(s, |mut context| context.set_layout(Layout(1)));
    });
    hear(Event::KeyboardGroup(1));
    assert_eq!(door.keyboard_group(), 1);

    // A click on the indicator: the shell asks, the whole seat switches.
    door.set_keyboard_group(0).unwrap();
    hear(Event::KeyboardGroup(0));
    assert_eq!(active(), 0);
    assert_eq!(door.keyboard_group(), 0);
    // A layout the keymap does not have is not switched to.
    door.set_keyboard_group(7).unwrap();
    door.set_keyboard_group(1).unwrap();
    hear(Event::KeyboardGroup(1));
    assert_eq!(active(), 1);

    // Other layouts set (the settings window): the list follows.
    two_layouts(&h, "us,de,ru");
    hear(Event::KeyboardLayouts);
    wait("three layouts", &|| {
        door.keyboard_layouts() == ["us", "de", "ru"]
    });

    // Another program is not given the channel: it is told no layouts and
    // cannot switch them.
    let ordinary = mimshel_wayland::Display::connect_socket(
        UnixStream::connect(h.runtime.path().join("shell")).unwrap(),
    )
    .unwrap();
    assert!(ordinary.keyboard_layouts().is_empty());
    let before = active();
    ordinary.set_keyboard_group((before as u8 + 1) % 3).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(active(), before);
}
