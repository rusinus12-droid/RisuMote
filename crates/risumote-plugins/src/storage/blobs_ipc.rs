// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! VM object URLs, downloads, text externalization and GUI IPC.

#[allow(unused_imports)]
use super::*;

impl PluginStorageState {
    pub(crate) fn purge_vm_object_url(&mut self, blob_url: &str) -> usize {
        self.vm_object_url_revoked.remove(blob_url);
        self.vm_object_url_order.retain(|u| u != blob_url);
        if let Some(id) = self.vm_object_urls.remove(blob_url) {
            if let Some(entry) = self.vm_object_url_ids.remove(&id) {
                return entry.bytes.len();
            }
        }
        0
    }

    pub(crate) fn prune_vm_object_urls(&mut self) {
        let now = now_ms();
        let expired: Vec<String> = self
            .vm_object_url_revoked
            .iter()
            .filter(|(_, revoked_at)| {
                now.saturating_sub(**revoked_at) >= VM_OBJECT_URL_REVOKED_GRACE_MS
            })
            .map(|(url, _)| url.clone())
            .collect();
        for url in expired {
            self.purge_vm_object_url(&url);
        }

        let mut total_bytes: usize = self.vm_object_url_ids.values().map(|e| e.bytes.len()).sum();
        while self.vm_object_urls.len() >= VM_OBJECT_URL_MAX
            || total_bytes > VM_OBJECT_URL_MAX_BYTES
        {
            let target_url = self
                .vm_object_url_order
                .iter()
                .find(|u| self.vm_object_url_revoked.contains_key(*u))
                .cloned()
                .or_else(|| self.vm_object_url_order.front().cloned());
            let Some(victim) = target_url else {
                break;
            };
            total_bytes = total_bytes.saturating_sub(self.purge_vm_object_url(&victim));
        }
    }

    // ---- VM Object URLs & Downloads ----
    pub fn create_vm_object_url(
        &mut self,
        plugin_name: &str,
        bytes: Vec<u8>,
        mime: String,
    ) -> String {
        let blob_url = format!("blob:risumote:{}", new_uuid_v4());
        let id = random_hex_16();
        self.prune_vm_object_urls();
        self.vm_object_url_order.push_back(blob_url.clone());
        self.vm_object_urls.insert(blob_url.clone(), id.clone());
        self.vm_object_url_ids.insert(
            id.clone(),
            VmBlobEntry {
                id,
                plugin_name: plugin_name.to_string(),
                mime,
                bytes,
            },
        );
        blob_url
    }

    pub fn revoke_vm_object_url(&mut self, blob_url: &str) {
        if self.vm_object_urls.contains_key(blob_url) {
            self.vm_object_url_revoked
                .insert(blob_url.to_string(), now_ms());
        }
    }

    pub fn revoke_plugin_object_urls(&mut self, plugin_name: &str) {
        let urls_to_remove: Vec<String> = self
            .vm_object_urls
            .iter()
            .filter_map(|(url, id)| {
                self.vm_object_url_ids
                    .get(id)
                    .filter(|rec| rec.plugin_name == plugin_name)
                    .map(|_| url.clone())
            })
            .collect();
        for url in urls_to_remove {
            self.purge_vm_object_url(&url);
        }
        let dl_to_remove: Vec<String> = self
            .vm_downloads
            .iter()
            .filter_map(|(id, rec)| {
                if rec.plugin_name == plugin_name {
                    Some(id.clone())
                } else {
                    None
                }
            })
            .collect();
        for id in dl_to_remove {
            self.vm_downloads.remove(&id);
            self.vm_download_order.retain(|x| x != &id);
        }
    }

    pub fn register_vm_download(
        &mut self,
        plugin_name: &str,
        href: &str,
        filename: &str,
    ) -> Option<(String, String, String)> {
        let h = href.trim();
        let (bytes, mime): (Vec<u8>, String) = if h.starts_with("blob:") {
            let id = self.vm_object_urls.get(h)?;
            let rec = self.vm_object_url_ids.get(id)?;
            if rec.bytes.len() > VM_DOWNLOAD_MAX_BYTES {
                return None;
            }
            (rec.bytes.clone(), rec.mime.clone())
        } else if h.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
            let comma = h.find(',')?;
            let header = &h[5..comma];
            let payload = &h[comma + 1..];
            let mime = header
                .split(';')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("text/plain")
                .to_string();
            let decoded = if header.to_ascii_lowercase().contains(";base64") {
                use base64::Engine as _;
                let clean: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
                base64::engine::general_purpose::STANDARD
                    .decode(clean.as_bytes())
                    .ok()?
            } else {
                percent_encoding_decode_utf8(payload)
            };
            if decoded.len() > VM_DOWNLOAD_MAX_BYTES {
                return None;
            }
            (decoded, mime)
        } else {
            return None;
        };

        let now = now_ms();
        let expired: Vec<String> = self
            .vm_downloads
            .iter()
            .filter_map(|(id, rec)| {
                if now.saturating_sub(rec.at_ms) > VM_DOWNLOAD_TTL_MS {
                    Some(id.clone())
                } else {
                    None
                }
            })
            .collect();
        for id in expired {
            self.vm_downloads.remove(&id);
            self.vm_download_order.retain(|x| x != &id);
        }
        while self.vm_downloads.len() >= VM_DOWNLOAD_MAX {
            if let Some(oldest) = self.vm_download_order.pop_front() {
                self.vm_downloads.remove(&oldest);
            } else {
                break;
            }
        }

        let id = random_hex_16();
        let safe_name = sanitize_download_filename(filename);
        let final_mime = if mime.is_empty() {
            "application/octet-stream".to_string()
        } else {
            mime
        };
        self.vm_download_order.push_back(id.clone());
        self.vm_downloads.insert(
            id.clone(),
            VmDownloadEntry {
                id: id.clone(),
                plugin_name: plugin_name.to_string(),
                filename: safe_name.clone(),
                mime: final_mime.clone(),
                bytes,
                at_ms: now,
            },
        );
        Some((id, safe_name, final_mime))
    }

    pub fn read_vm_download(&mut self, id: &str) -> Option<VmDownloadEntry> {
        let rec = self.vm_downloads.get(id)?.clone();
        if now_ms().saturating_sub(rec.at_ms) > VM_DOWNLOAD_TTL_MS {
            self.vm_downloads.remove(id);
            self.vm_download_order.retain(|x| x != id);
            return None;
        }
        if rec.bytes.len() > VM_DOWNLOAD_MAX_BYTES {
            return None;
        }
        Some(rec)
    }

    pub fn externalize_vm_text(&self, text: &str) -> String {
        if text.is_empty() {
            return String::new();
        }
        let mut out = text.to_string();
        if out.contains("blob:risumote:")
            || out.contains("blob:risustand:")
            || out.contains("blob:nodedata:")
        {
            for (blob_url, id) in &self.vm_object_urls {
                if out.contains(blob_url) {
                    out = out.replace(blob_url, &format!("/api/plugins/vm-blob/{id}"));
                }
            }
            if out.contains("blob:risumote:")
                || out.contains("blob:risustand:")
                || out.contains("blob:nodedata:")
            {
                out = replace_unresolved_vm_blob_tokens(&out);
            }
        }
        if out.contains(VM_MOCK_ORIGIN) {
            out = out.replace(&format!("{VM_MOCK_ORIGIN}/"), "/");
        }
        out
    }

    pub fn externalize_vm_value(&self, val: &Value) -> Value {
        match val {
            Value::String(s) => Value::String(self.externalize_vm_text(s)),
            Value::Array(arr) => {
                Value::Array(arr.iter().map(|v| self.externalize_vm_value(v)).collect())
            }
            Value::Object(map) => {
                let mut out = Map::with_capacity(map.len());
                for (k, v) in map {
                    out.insert(k.clone(), self.externalize_vm_value(v));
                }
                Value::Object(out)
            }
            other => other.clone(),
        }
    }

    pub fn externalize_vm_text_map(&self, obj: &Value) -> Value {
        let Some(map) = obj.as_object() else {
            return obj.clone();
        };
        let mut out = Map::new();
        for (k, v) in map {
            if let Some(s) = v.as_str() {
                out.insert(k.clone(), Value::String(self.externalize_vm_text(s)));
            } else {
                out.insert(k.clone(), v.clone());
            }
        }
        Value::Object(out)
    }

    pub fn push_gui_ipc_event(
        &mut self,
        target: &str,
        channel: &str,
        message: Value,
        sender: &str,
    ) {
        self.gui_ipc_seq += 1;
        self.gui_ipc_outbox.push_back(GuiIpcEvent {
            seq: self.gui_ipc_seq,
            target_plugin: target.to_string(),
            channel: channel.to_string(),
            message,
            sender: sender.to_string(),
            at: now_ms(),
        });
        while self.gui_ipc_outbox.len() > 240 {
            self.gui_ipc_outbox.pop_front();
        }
    }

    pub fn poll_gui_ipc(&self, plugin_name: &str, after_seq: u64, init_cursor: bool) -> Value {
        if init_cursor {
            return json!({
                "latestSeq": self.gui_ipc_seq,
                "events": [],
            });
        }
        let events: Vec<&GuiIpcEvent> = self
            .gui_ipc_outbox
            .iter()
            .filter(|ev| ev.target_plugin == plugin_name && ev.seq > after_seq)
            .collect();
        json!({
            "latestSeq": self.gui_ipc_seq,
            "events": events,
        })
    }
}
