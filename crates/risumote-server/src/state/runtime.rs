// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Server options, queued commands and runtime snapshot state.

#[allow(unused_imports)]
use super::*;

#[derive(Debug, Clone)]
pub struct ServerOptions {
    pub root_dir: PathBuf,
    pub port: u16,
    pub token: String,
    pub persist_disabled: bool,
    pub config_override: Option<RelayConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedCommand {
    pub id: String,
    #[serde(rename = "type")]
    pub cmd_type: String,
    pub payload: Value,
    pub created_at: u64,
}

#[derive(Debug, Clone)]
pub struct CachedAsset {
    pub buf: Vec<u8>,
    pub mime: String,
}

#[derive(Debug, Clone)]
pub enum PcAssetRef {
    PcPath(String),
    PcInlay(String),
}

#[derive(Debug, Clone)]
pub struct CachedCharAssetList {
    pub at_ms: u64,
    pub cha_id: String,
    pub list: Vec<CharAssetItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharAssetItem {
    pub name: String,
    pub path: String,
    pub kind: String,
}

pub struct RuntimeState {
    pub pc_connected: bool,
    pub pc_last_seen: u64,
    pub bridge_version: String,
    pub plugin_version: Option<String>,
    pub generating: bool,
    pub native_request_pending_since: u64,
    pub native_request_dispatched: bool,
    pub direct_generating: bool,
    pub active_reroll: Option<Value>,
    pub last_completed_reroll: Option<Value>,
    pub last_direct_error: Option<Value>,
    pub last_direct_run: Option<Value>,
    pub last_ooc_event: Option<Value>,
    pub last_trigger_event: Option<Value>,
    pub catalog_version: u64,
    pub snapshot_version: u64,
    pub base_snapshot_seq: u64,
    pub catalog: Value,
    pub base_snapshot: Option<Value>,
    pub snapshot: Value,
    pub command_queue: VecDeque<QueuedCommand>,
}

impl Default for RuntimeState {
    fn default() -> Self {
        Self {
            pc_connected: false,
            pc_last_seen: 0,
            bridge_version: String::new(),
            plugin_version: None,
            generating: false,
            native_request_pending_since: 0,
            native_request_dispatched: false,
            direct_generating: false,
            active_reroll: None,
            last_completed_reroll: None,
            last_direct_error: None,
            last_direct_run: None,
            last_ooc_event: None,
            last_trigger_event: None,
            catalog_version: 0,
            snapshot_version: 0,
            base_snapshot_seq: 0,
            catalog: json!({
                "pcActiveCharIndex": -1,
                "pcActiveChatIndex": -1,
                "selectedPersona": 0,
                "params": { "temperature": 80, "maxContext": 8000, "maxResponse": 1000 },
                "characters": [],
                "modules": [],
                "personas": [],
            }),
            base_snapshot: None,
            snapshot: json!({
                "charName": "PC RisuAI 연결 대기 중...",
                "charIndex": -1,
                "chatIndex": -1,
                "chatName": "",
                "isPcActive": false,
                "totalMessages": 0,
                "chatModules": [],
                "backgroundHtml": "",
                "assetMap": {},
                "messages": [],
                "charContext": null,
            }),
            command_queue: VecDeque::new(),
        }
    }
}

impl RuntimeState {
    pub fn prune_command_queue(&mut self, now: u64) {
        self.command_queue
            .retain(|c| now.saturating_sub(c.created_at) <= CMD_TTL_MS);
        while self.command_queue.len() > CMD_MAX_LEN {
            self.command_queue.pop_front();
        }
    }

    pub fn queue_command(&mut self, cmd_type: &str, payload: Value, front: bool) {
        let now = now_ms();
        self.prune_command_queue(now);
        let cmd = QueuedCommand {
            id: random_hex(6),
            cmd_type: cmd_type.to_string(),
            payload: if payload.is_null() {
                Value::Object(Map::new())
            } else {
                payload
            },
            created_at: now,
        };
        if front {
            self.command_queue.push_front(cmd);
            while self.command_queue.len() > CMD_MAX_LEN {
                self.command_queue.pop_back();
            }
        } else {
            self.command_queue.push_back(cmd);
            while self.command_queue.len() > CMD_MAX_LEN {
                self.command_queue.pop_front();
            }
        }
    }
}
