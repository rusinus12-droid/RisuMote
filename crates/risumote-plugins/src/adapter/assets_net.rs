// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Image/inlay assets, proxied fetch and IPC messaging.

#[allow(unused_imports)]
use super::*;

impl PluginAdapter {
    // ---- Assets ----
    pub async fn read_image(&self, asset_path: &str) -> Option<Vec<u8>> {
        let key = asset_path.trim();
        if key.is_empty() || key.starts_with("[[RS") || key.starts_with("[[rs") {
            return None;
        }
        if self.host.is_rpc_connected().await {
            if let Ok(res) = self
                .host
                .rpc_invoke("asset.readImage", vec![json!(key)], 15_000)
                .await
            {
                if let Some(b64) = res.get("__b64").and_then(Value::as_str) {
                    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) {
                        return Some(bytes);
                    }
                }
            }
            return None;
        }
        self.storage
            .lock()
            .ok()
            .and_then(|st| st.fallback_asset_store.get(key).cloned())
    }

    pub async fn save_asset(&self, data: &Value) -> Result<String, String> {
        let buf = decode_binary_arg(data);
        if buf.is_empty() {
            return Ok(String::new());
        }
        if self.host.is_rpc_connected().await {
            let b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
            let res = self
                .host
                .rpc_invoke("asset.saveAsset", vec![json!({ "__b64": b64 })], 20_000)
                .await?;
            return Ok(value_to_plain_str(&res));
        }
        let mime = detect_image_mime_from_buf(&buf);
        let ext: String = mime
            .split('/')
            .nth(1)
            .unwrap_or("png")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        let hash = hex::encode(Sha256::digest(&buf));
        let p = format!("assets/{}.{}", &hash[..16], ext);
        if let Ok(mut st) = self.storage.lock() {
            st.fallback_asset_store.insert(p.clone(), buf);
        }
        Ok(p)
    }

    pub async fn read_inlay(&self, id: &str) -> Option<Value> {
        let key = id.trim();
        if key.is_empty() {
            return None;
        }
        if self.host.is_rpc_connected().await {
            if let Ok(v) = self
                .host
                .rpc_invoke("asset.readInlay", vec![json!(key)], 15_000)
                .await
            {
                if !v.is_null() {
                    return Some(v);
                }
            }
            return None;
        }
        self.storage
            .lock()
            .ok()
            .and_then(|st| st.fallback_inlay_store.get(key).cloned())
    }

    pub async fn create_inlay(
        &self,
        data: &Value,
        name: Option<&str>,
    ) -> Result<Option<String>, String> {
        if let Some(s) = data.as_str() {
            let lower = s.to_ascii_lowercase();
            if lower.starts_with("data:image/") {
                if self.host.is_rpc_connected().await {
                    let payload = match name {
                        Some(n) => json!({ "kind": "dataUri", "dataUri": s, "name": n }),
                        None => json!({ "kind": "dataUri", "dataUri": s }),
                    };
                    let res = self
                        .host
                        .rpc_invoke("asset.createInlay", vec![payload], 20_000)
                        .await?;
                    return Ok(res.as_str().map(str::to_string));
                }
                let id = new_uuid_v4();
                let ext = s
                    .strip_prefix("data:image/")
                    .and_then(|r| r.split(';').next())
                    .unwrap_or("png")
                    .to_ascii_lowercase();
                if let Ok(mut st) = self.storage.lock() {
                    st.fallback_inlay_store.insert(
                        id.clone(),
                        json!({
                            "data": s,
                            "ext": ext,
                            "type": "image",
                            "name": name.unwrap_or(&id),
                            "created": now_ms(),
                        }),
                    );
                }
                return Ok(Some(id));
            }
        }
        let buf = decode_binary_arg(data);
        if buf.is_empty() {
            return Ok(None);
        }
        let b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
        if self.host.is_rpc_connected().await {
            let payload = match name {
                Some(n) => json!({ "kind": "bytes", "__b64": b64, "name": n }),
                None => json!({ "kind": "bytes", "__b64": b64 }),
            };
            let res = self
                .host
                .rpc_invoke("asset.createInlay", vec![payload], 20_000)
                .await?;
            return Ok(res.as_str().map(str::to_string));
        }
        let id = new_uuid_v4();
        let mime = detect_image_mime_from_buf(&buf);
        let ext = mime.split('/').nth(1).unwrap_or("png");
        if let Ok(mut st) = self.storage.lock() {
            st.fallback_inlay_store.insert(
                id.clone(),
                json!({
                    "data": format!("data:{mime};base64,{b64}"),
                    "ext": ext,
                    "type": "image",
                    "name": name.unwrap_or(&id),
                    "created": now_ms(),
                }),
            );
        }
        Ok(Some(id))
    }

    // ---- Proxy Fetch & IPC ----
    pub(crate) async fn proxy_fetch_for_plugin(
        &self,
        plugin_name: &str,
        raw_url: &str,
        opts: &Value,
        is_risu_fetch: bool,
    ) -> Result<Value, String> {
        let parsed = check_url_allowed(raw_url)?;
        let method_str = opts
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("GET")
            .to_ascii_uppercase();
        let method = reqwest::Method::from_bytes(method_str.as_bytes())
            .map_err(|e| format!("Invalid HTTP method: {e}"))?;

        let mut req_headers = ReqwestHeaderMap::new();
        // Only offer encodings `decode_http_body` understands, whatever the plugin asked for.
        let allowed_encoding = |v: &str| {
            v.split(',')
                .map(str::trim)
                .filter(|e| {
                    let name = e.split(';').next().unwrap_or("").trim();
                    matches!(
                        name.to_ascii_lowercase().as_str(),
                        "gzip" | "deflate" | "identity"
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        if let Some(hmap) = opts.get("headers").and_then(Value::as_object) {
            for (k, v) in hmap {
                if v.is_null() {
                    continue;
                }
                let mut val_str = value_to_plain_str(v);
                if k.eq_ignore_ascii_case("accept-encoding") {
                    val_str = allowed_encoding(&val_str);
                    if val_str.is_empty() {
                        continue;
                    }
                }
                if let (Ok(hn), Ok(hv)) = (
                    HeaderName::from_bytes(k.as_bytes()),
                    HeaderValue::from_str(&val_str),
                ) {
                    req_headers.insert(hn, hv);
                }
            }
        }

        let body_is_b64 = opts
            .get("bodyIsB64")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let body_val = opts.get("body");
        let body_bytes: Option<Vec<u8>> = match body_val {
            Some(Value::Null) | None => None,
            Some(Value::String(s)) => {
                if body_is_b64 {
                    base64::engine::general_purpose::STANDARD
                        .decode(s.as_bytes())
                        .ok()
                } else {
                    Some(s.as_bytes().to_vec())
                }
            }
            Some(other) => {
                if !req_headers.contains_key(CONTENT_TYPE) {
                    req_headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
                }
                Some(serde_json::to_vec(other).unwrap_or_default())
            }
        };

        let task_hint = if !plugin_name.is_empty() {
            let mut stage_out = None;
            if let Ok(mut tr) = self.tracker.lock() {
                if let Some(frame) = tr.hook_frame_mut(plugin_name) {
                    frame.fetch_count += 1;
                    stage_out = Some(frame.stage.clone());
                }
            }
            stage_out.map(|st| infer_fetch_hook_task(&parsed, &st))
        } else {
            None
        };
        if let Some(hint) = task_hint {
            self.update_hook_task_detail(plugin_name, &hint, false);
        }

        let mut builder = self
            .http
            .request(method.clone(), parsed.as_str())
            .headers(req_headers);
        if method != reqwest::Method::GET && method != reqwest::Method::HEAD {
            if let Some(bytes) = body_bytes {
                builder = builder.body(bytes);
            }
        }

        let resp = builder.send().await.map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        let status_text = resp.status().canonical_reason().unwrap_or("").to_string();
        let ok = resp.status().is_success();
        let mut resp_headers = Map::new();
        for (k, v) in resp.headers() {
            if let Ok(vs) = v.to_str() {
                resp_headers.insert(k.as_str().to_string(), Value::String(vs.to_string()));
            }
        }
        let raw_bytes = resp.bytes().await.map_err(|e| e.to_string())?.to_vec();
        let raw_bytes = decode_http_body(&mut resp_headers, raw_bytes);

        if !is_risu_fetch {
            let b64 = base64::engine::general_purpose::STANDARD.encode(&raw_bytes);
            return Ok(json!({
                "ok": ok,
                "status": status,
                "statusText": status_text,
                "headers": resp_headers,
                "bodyB64": b64,
                "url": parsed.as_str(),
            }));
        }

        let raw_text = String::from_utf8_lossy(&raw_bytes).into_owned();
        let ct = resp_headers
            .get("content-type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let trimmed = raw_text.trim_start();
        let data = if ct.contains("json") || trimmed.starts_with('{') || trimmed.starts_with('[') {
            serde_json::from_str::<Value>(&raw_text)
                .unwrap_or_else(|_| Value::String(raw_text.clone()))
        } else {
            Value::String(raw_text.clone())
        };
        Ok(json!({
            "ok": ok,
            "status": status,
            "headers": resp_headers,
            "data": data,
            "rawText": raw_text,
        }))
    }

    pub(crate) async fn post_ipc_message(
        &self,
        sender_name: &str,
        target_name: &str,
        channel: &str,
        message: Value,
    ) -> bool {
        let (sender_entry, target_entry, target_vm) = {
            let reg = self.registry.read().await;
            let s = Self::get_plugin_entry_from_reg(&reg, sender_name);
            let t = Self::get_plugin_entry_from_reg(&reg, target_name);
            let vm = reg.active_hosts.get(target_name).map(|i| i.vm.clone());
            (s, t, vm)
        };
        let (Some(sender), Some(target)) = (sender_entry, target_entry) else {
            return false;
        };
        let target_allowed = &target.header.allowed_ipc;
        if !target_allowed.is_empty()
            && !target_allowed.iter().any(|x| x == "*")
            && !target_allowed.iter().any(|x| x == &sender.name)
        {
            return false;
        }
        let sender_allowed = &sender.header.allowed_ipc;
        if !sender_allowed.is_empty()
            && !sender_allowed.iter().any(|x| x == "*")
            && !sender_allowed.iter().any(|x| x == &target.name)
        {
            return false;
        }
        if let Some(vm) = target_vm {
            let msg_clone = message.clone();
            let ch = channel.to_string();
            let s_name = sender.name.clone();
            self.tokio_handle.spawn(async move {
                let _ = vm
                    .call_js(
                        "deliverIpc",
                        json!({
                            "channel": ch,
                            "message": msg_clone,
                            "sender": s_name,
                        }),
                        5000,
                    )
                    .await;
            });
        }
        if let Ok(mut st) = self.storage.lock() {
            st.push_gui_ipc_event(&target.name, channel, message, &sender.name);
        }
        true
    }
}

/// Undoes `Content-Encoding` the way `fetch` does in a browser or Node.
pub(crate) fn decode_http_body(headers: &mut Map<String, Value>, body: Vec<u8>) -> Vec<u8> {
    use std::io::Read;
    const MAX_DECOMPRESSED_HTTP_BYTES: usize = 32 * 1024 * 1024;
    let encoding = headers
        .get("content-encoding")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let mut out = Vec::new();
    let decoded = match encoding.as_str() {
        "gzip" | "x-gzip" => {
            flate2::read::MultiGzDecoder::new(&body[..])
                .take((MAX_DECOMPRESSED_HTTP_BYTES + 1) as u64)
                .read_to_end(&mut out)
                .is_ok()
                && out.len() <= MAX_DECOMPRESSED_HTTP_BYTES
        }
        "deflate" => {
            (flate2::read::ZlibDecoder::new(&body[..])
                .take((MAX_DECOMPRESSED_HTTP_BYTES + 1) as u64)
                .read_to_end(&mut out)
                .is_ok()
                && out.len() <= MAX_DECOMPRESSED_HTTP_BYTES)
                || {
                    out.clear();
                    flate2::read::DeflateDecoder::new(&body[..])
                        .take((MAX_DECOMPRESSED_HTTP_BYTES + 1) as u64)
                        .read_to_end(&mut out)
                        .is_ok()
                        && out.len() <= MAX_DECOMPRESSED_HTTP_BYTES
                }
        }
        _ => false,
    };
    if !decoded {
        return body;
    }
    headers.remove("content-encoding");
    headers.remove("content-length");
    out
}

pub(crate) fn decode_binary_arg(v: &Value) -> Vec<u8> {
    if let Some(b64) = v.get("__b64").and_then(Value::as_str) {
        let clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
        return base64::engine::general_purpose::STANDARD
            .decode(clean.as_bytes())
            .unwrap_or_default();
    }
    if let Some(s) = v.as_str() {
        if let Some(comma) = s.find(',') {
            let head = &s[..comma];
            if head.to_ascii_lowercase().starts_with("data:")
                && head.to_ascii_lowercase().contains(";base64")
            {
                let clean: String = s[comma + 1..]
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                return base64::engine::general_purpose::STANDARD
                    .decode(clean.as_bytes())
                    .unwrap_or_default();
            }
        }
        return s.as_bytes().to_vec();
    }
    Vec::new()
}
