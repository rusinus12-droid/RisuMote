// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Asset/thumbnail cache and PC asset references.

#[allow(unused_imports)]
use super::*;

#[derive(Default)]
pub struct AssetManager {
    pub asset_store_order: VecDeque<String>,
    pub asset_store: HashMap<String, CachedAsset>,
    pub asset_store_bytes: usize,
    pub pc_ref_order: VecDeque<String>,
    pub pc_ref_map: HashMap<String, PcAssetRef>,
    pub thumb_order: VecDeque<String>,
    pub thumb_cache: HashMap<String, CachedAsset>,
    pub thumb_bytes: usize,
    pub custom_thumb_mem: HashMap<String, CachedAsset>,
    pub char_asset_list_cache: HashMap<usize, CachedCharAssetList>,
    pub char_main_image_cache: HashMap<String, String>,
}

impl AssetManager {
    pub fn put_asset(&mut self, id: &str, buf: Vec<u8>, mime: String) {
        if id.is_empty() || buf.is_empty() || mime.is_empty() {
            return;
        }
        if self.asset_store.contains_key(id) {
            self.asset_store_order.retain(|k| k != id);
            self.asset_store_order.push_back(id.to_string());
            return;
        }
        if buf.len() > ASSET_STORE_MAX_BYTES {
            return;
        }
        while self.asset_store.len() >= ASSET_STORE_MAX_ITEMS
            || self.asset_store_bytes + buf.len() > ASSET_STORE_MAX_BYTES
        {
            let Some(oldest) = self.asset_store_order.pop_front() else {
                break;
            };
            if let Some(removed) = self.asset_store.remove(&oldest) {
                self.asset_store_bytes = self.asset_store_bytes.saturating_sub(removed.buf.len());
            }
        }
        self.asset_store_bytes += buf.len();
        self.asset_store_order.push_back(id.to_string());
        self.asset_store
            .insert(id.to_string(), CachedAsset { buf, mime });
    }

    pub fn put_thumb(&mut self, key: &str, buf: Vec<u8>, mime: String) {
        if key.is_empty() || buf.is_empty() || buf.len() > THUMB_CACHE_MAX_BYTES {
            return;
        }
        if self.thumb_cache.contains_key(key) {
            self.thumb_order.retain(|k| k != key);
            self.thumb_order.push_back(key.to_string());
            return;
        }
        while self.thumb_cache.len() >= THUMB_CACHE_MAX_ITEMS
            || self.thumb_bytes + buf.len() > THUMB_CACHE_MAX_BYTES
        {
            let Some(oldest) = self.thumb_order.pop_front() else {
                break;
            };
            if let Some(removed) = self.thumb_cache.remove(&oldest) {
                self.thumb_bytes = self.thumb_bytes.saturating_sub(removed.buf.len());
            }
        }
        self.thumb_bytes += buf.len();
        self.thumb_order.push_back(key.to_string());
        self.thumb_cache
            .insert(key.to_string(), CachedAsset { buf, mime });
    }

    pub fn register_pc_ref(&mut self, hmac_key: &[u8; 32], ref_str: &str) -> String {
        let (id_input, entry) = if let Some(rest) = ref_str.strip_prefix("pcpath:") {
            let p = rest.trim();
            if p.is_empty() {
                return String::new();
            }
            (format!("pcpath:{p}"), PcAssetRef::PcPath(p.to_string()))
        } else if let Some(rest) = ref_str.strip_prefix("pcinlay:") {
            let id = rest.trim();
            if id.is_empty() {
                return String::new();
            }
            (format!("pcinlay:{id}"), PcAssetRef::PcInlay(id.to_string()))
        } else {
            return ref_str.to_string();
        };

        let id = hmac_hex_32(hmac_key, &[id_input.as_bytes()]);
        if self.pc_ref_map.contains_key(&id) {
            self.pc_ref_order.retain(|k| k != &id);
        } else if self.pc_ref_map.len() >= PC_ASSET_REF_MAX_ITEMS {
            if let Some(oldest) = self.pc_ref_order.pop_front() {
                self.pc_ref_map.remove(&oldest);
            }
        }
        self.pc_ref_order.push_back(id.clone());
        self.pc_ref_map.insert(id.clone(), entry);
        format!("/api/asset/{id}")
    }

    pub fn store_data_uri(&mut self, hmac_key: &[u8; 32], data_uri: &str) -> String {
        let Some((mime, buf)) = parse_data_image_uri(data_uri) else {
            return data_uri.to_string();
        };
        let prefix = format!("{mime}:");
        let id = hmac_hex_32(hmac_key, &[prefix.as_bytes(), &buf]);
        self.put_asset(&id, buf, mime);
        format!("/api/asset/{id}")
    }

    pub fn externalize_snapshot(&mut self, hmac_key: &[u8; 32], snap: &Value) -> Value {
        let Some(obj) = snap.as_object() else {
            return snap.clone();
        };
        let mut next_snap = obj.clone();
        let mut next_map = Map::new();

        if let Some(amap) = obj.get("assetMap").and_then(|v| v.as_object()) {
            for (k, v) in amap {
                let next_v = match v.as_str() {
                    Some(s) if s.starts_with("data:image/") => {
                        Value::String(self.store_data_uri(hmac_key, s))
                    }
                    Some(s) if s.starts_with("pcpath:") || s.starts_with("pcinlay:") => {
                        Value::String(self.register_pc_ref(hmac_key, s))
                    }
                    _ => v.clone(),
                };
                next_map.insert(k.clone(), next_v);
            }
        }

        if let Some(msgs) = obj.get("messages").and_then(|v| v.as_array()) {
            let next_msgs: Vec<Value> = msgs
                .iter()
                .map(|msg| {
                    let Some(m_obj) = msg.as_object() else {
                        return msg.clone();
                    };
                    let Some(imgs) = m_obj.get("images").and_then(|v| v.as_array()) else {
                        return msg.clone();
                    };
                    if imgs.is_empty() {
                        return msg.clone();
                    }
                    let next_imgs: Vec<Value> = imgs
                        .iter()
                        .map(|im| {
                            let s = im.as_str().unwrap_or("");
                            if let Some(inner) = s
                                .strip_prefix("[[RSASSET:")
                                .and_then(|x| x.strip_suffix("]]"))
                            {
                                if let Some(hit) = next_map.get(inner) {
                                    return hit.clone();
                                }
                                return Value::String(s.to_string());
                            }
                            if s.starts_with("data:image/") {
                                return Value::String(self.store_data_uri(hmac_key, s));
                            }
                            if s.starts_with("pcpath:") || s.starts_with("pcinlay:") {
                                return Value::String(self.register_pc_ref(hmac_key, s));
                            }
                            Value::String(s.to_string())
                        })
                        .collect();
                    let mut m_clone = m_obj.clone();
                    m_clone.insert("images".to_string(), Value::Array(next_imgs));
                    Value::Object(m_clone)
                })
                .collect();
            next_snap.insert("messages".to_string(), Value::Array(next_msgs));
        } else {
            next_snap.insert("messages".to_string(), Value::Array(Vec::new()));
        }

        next_snap.insert("assetMap".to_string(), Value::Object(next_map));
        Value::Object(next_snap)
    }
}

pub fn parse_data_image_uri(data_uri: &str) -> Option<(String, Vec<u8>)> {
    let rest = data_uri.strip_prefix("data:")?;
    let (meta, b64) = rest.split_once(',')?;
    let mime = meta.strip_suffix(";base64")?.trim().to_ascii_lowercase();
    if !mime.starts_with("image/") {
        return None;
    }
    let cleaned: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    let buf = base64::engine::general_purpose::STANDARD
        .decode(cleaned)
        .ok()?;
    if buf.is_empty() {
        return None;
    }
    Some((mime, buf))
}
