//! RisuStand HTTP/SSE server, PC bridge broker, and CLI.

pub(crate) mod direct_routes;
pub(crate) mod media_routes;
pub(crate) mod module_routes;
pub(crate) mod plugin_routes;
pub(crate) mod router_routes;
pub(crate) mod routes;
pub mod state;
pub mod stores;
pub(crate) mod update_routes;
pub mod web_ui;

pub use routes::build_router;
pub use state::{AppState, ServerOptions};
