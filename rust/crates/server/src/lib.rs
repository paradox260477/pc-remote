//! Server-side runtime pieces, exposed as a library so integration tests can
//! start a server in-process with a [`platform::mock::MockPlatform`].

pub mod auth;
pub mod autostart;
pub mod config;
pub mod console;
pub mod devices;
pub mod discovery;
pub mod files;
pub mod logging;
pub mod net;
pub mod pairing;
pub mod rate_limit;
pub mod session;
pub mod single_instance;
pub mod state;
pub mod tls;
pub mod tray;
