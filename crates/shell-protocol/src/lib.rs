//! Mimshel's own Wayland protocol between its compositor and its shell:
//! what the shell needs and no shared protocol gives. The description of
//! each interface is in `protocol/mimshel-shell-v1.xml`.
//!
//! The code on both sides is generated from that file, as the
//! `wayland-protocols` crates do it: `client` for the shell
//! (`crates/wayland`), `server` for the compositor.

#[cfg(feature = "client")]
pub use generated::client;
#[cfg(feature = "server")]
pub use generated::server;

// The generating macros read the file without telling the build about it:
// this makes a change of the protocol rebuild the crate.
const _: &str = include_str!("../protocol/mimshel-shell-v1.xml");

mod generated {
    #![allow(dead_code, non_camel_case_types, unused_unsafe, unused_variables)]
    #![allow(non_upper_case_globals, non_snake_case, unused_imports)]
    #![allow(missing_docs, clippy::all)]

    #[cfg(feature = "client")]
    pub mod client {
        use wayland_client;
        use wayland_client::protocol::*;

        pub mod __interfaces {
            use wayland_client::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("./protocol/mimshel-shell-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("./protocol/mimshel-shell-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        use wayland_server;
        use wayland_server::protocol::*;

        pub mod __interfaces {
            use wayland_server::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("./protocol/mimshel-shell-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("./protocol/mimshel-shell-v1.xml");
    }
}
