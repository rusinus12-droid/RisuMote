// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Server-wide timing thresholds shared by route modules.

/// PC is shown as "online" in UI/state payloads if it polled within this window.
pub(crate) const PC_UI_ONLINE_THRESHOLD_MS: u64 = 12_000;
/// RPC broker treats the PC bridge as connected if it polled within this window.
pub(crate) const PC_RPC_CONNECTED_THRESHOLD_MS: u64 = 15_000;
/// A pending native (PC-side) request is considered stale after this long.
pub(crate) const NATIVE_REQUEST_PENDING_TIMEOUT_MS: u64 = 180_000;
/// Default / bounds for `POST /pc/rpc-wait` long-poll timeouts.
pub(crate) const PC_RPC_WAIT_DEFAULT_MS: u64 = 12_000;
pub(crate) const PC_RPC_WAIT_MIN_MS: u64 = 500;
pub(crate) const PC_RPC_WAIT_MAX_MS: u64 = 15_000;
/// Plugin backend LLM calls slower than this are logged as warnings.
pub(crate) const SLOW_PLUGIN_LLM_WARN_MS: u64 = 15_000;
