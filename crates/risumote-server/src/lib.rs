// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! RisuMote HTTP/SSE server, PC bridge broker, and CLI.

pub(crate) mod constants;
pub(crate) mod direct_routes;
pub(crate) mod http_util;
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
