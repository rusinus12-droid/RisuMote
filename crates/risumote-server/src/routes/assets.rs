// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Bot thumbnails and character/cached asset endpoints.

#[allow(unused_imports)]
use super::*;

pub(crate) async fn read_pc_image_cached(
    state: &AppState,
    asset_path: &str,
) -> Option<CachedAsset> {
    let key = asset_path.trim();
    if key.is_empty() {
        return None;
    }
    if let Some(hit) = state.assets.read().await.thumb_cache.get(key).cloned() {
        return Some(hit);
    }
    let (pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    if !state.rpc.is_connected(pc_conn, pc_seen) {
        return None;
    }
    let res = state
        .rpc
        .invoke(
            pc_conn,
            pc_seen,
            "asset.readImage",
            vec![json!(key)],
            Duration::from_secs(10),
        )
        .await
        .ok()?;
    let b64 = res.get("__b64").and_then(|v| v.as_str())?;
    let mime = res
        .get("mime")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !mime.starts_with("image/") {
        return None;
    }
    let buf = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    if buf.is_empty() {
        return None;
    }
    let entry = CachedAsset {
        buf: buf.clone(),
        mime: mime.clone(),
    };
    state.assets.write().await.put_thumb(key, buf, mime);
    Some(entry)
}

pub(crate) fn binary_image_response(buf: Vec<u8>, mime: &str, cache_control: &str) -> Response {
    let mut out = HeaderMap::new();
    if let Ok(hv) = HeaderValue::from_str(mime) {
        out.insert(header::CONTENT_TYPE, hv);
    }
    if let Ok(hv) = HeaderValue::from_str(&buf.len().to_string()) {
        out.insert(header::CONTENT_LENGTH, hv);
    }
    if let Ok(hv) = HeaderValue::from_str(cache_control) {
        out.insert(header::CACHE_CONTROL, hv);
    }
    out.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    out.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"),
    );
    (StatusCode::OK, out, Body::from(buf)).into_response()
}

pub(crate) fn is_valid_custom_thumb_file(file: &str) -> bool {
    let Some((stem, ext)) = file.split_once('.') else {
        return false;
    };
    stem.len() == 24
        && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && matches!(ext, "png" | "jpg" | "webp" | "gif")
}

pub(crate) async fn get_bot_thumb(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(cha_id): AxumPath<String>,
) -> Response {
    if let Err(resp) = require_asset_auth(&state, &headers) {
        return resp;
    }
    if cha_id.is_empty() || cha_id.len() > 200 {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "Thumbnail not found" }),
            &headers,
        );
    }

    let override_val = {
        let cfg = state.config.read().await;
        cfg.bot_thumbs.get(&cha_id).cloned()
    };

    let img = if let Some(ov) = override_val.as_ref().and_then(|v| v.as_object()) {
        let source = ov.get("source").and_then(|v| v.as_str()).unwrap_or("");
        if source == "custom" {
            let file = ov.get("file").and_then(|v| v.as_str()).unwrap_or("");
            if is_valid_custom_thumb_file(file) {
                if state.persist_disabled {
                    state
                        .assets
                        .read()
                        .await
                        .custom_thumb_mem
                        .get(file)
                        .cloned()
                } else {
                    fs::read(state.thumbs_dir.join(file))
                        .ok()
                        .filter(|b| !b.is_empty())
                        .map(|buf| {
                            let ext = file.rsplit('.').next().unwrap_or("png");
                            let mime = if ext == "jpg" {
                                "image/jpeg".to_string()
                            } else {
                                format!("image/{ext}")
                            };
                            CachedAsset { buf, mime }
                        })
                }
            } else {
                None
            }
        } else if source == "asset" {
            if let Some(p) = ov.get("path").and_then(|v| v.as_str()) {
                read_pc_image_cached(&state, p).await
            } else {
                None
            }
        } else {
            None
        }
    } else {
        let img_path = {
            let rt = state.runtime.read().await;
            rt.catalog
                .get("characters")
                .and_then(|v| v.as_array())
                .and_then(|chars| {
                    chars.iter().find(|c| {
                        c.get("chaId")
                            .and_then(|v| v.as_str())
                            .map(|s| s == cha_id)
                            .unwrap_or(false)
                    })
                })
                .and_then(|c| c.get("image").and_then(|v| v.as_str()))
                .unwrap_or("")
                .to_string()
        };
        if !img_path.is_empty() {
            read_pc_image_cached(&state, &img_path).await
        } else {
            None
        }
    };

    match img {
        Some(asset) if !asset.buf.is_empty() => {
            binary_image_response(asset.buf, &asset.mime, "private, max-age=604800")
        }
        _ => json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "Thumbnail not found" }),
            &headers,
        ),
    }
}

pub(crate) async fn get_char_asset(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath((c_idx, a_idx)): AxumPath<(usize, usize)>,
) -> Response {
    if let Err(resp) = require_asset_auth(&state, &headers) {
        return resp;
    }
    let item_path = {
        let assets = state.assets.read().await;
        let Some(cached) = assets.char_asset_list_cache.get(&c_idx) else {
            return json_response(
                StatusCode::NOT_FOUND,
                json!({ "error": "Asset list expired or not loaded" }),
                &headers,
            );
        };
        if now_ms().saturating_sub(cached.at_ms) > 10 * 60 * 1000 {
            return json_response(
                StatusCode::NOT_FOUND,
                json!({ "error": "Asset list expired or not loaded" }),
                &headers,
            );
        }
        cached
            .list
            .get(a_idx)
            .map(|x| x.path.clone())
            .filter(|p| !p.is_empty())
    };

    let Some(path) = item_path else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "Asset not found" }),
            &headers,
        );
    };
    let Some(img) = read_pc_image_cached(&state, &path).await else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "Asset read failed" }),
            &headers,
        );
    };
    binary_image_response(img.buf, &img.mime, "private, max-age=3600")
}

pub(crate) async fn get_cached_asset(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(asset_id): AxumPath<String>,
) -> Response {
    if asset_id.len() != 32
        || !asset_id
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "Not found" }),
            &headers,
        );
    }
    if let Err(resp) = require_asset_auth(&state, &headers) {
        return resp;
    }

    if let Some(entry) = state
        .assets
        .read()
        .await
        .asset_store
        .get(&asset_id)
        .cloned()
    {
        return binary_image_response(entry.buf, &entry.mime, "private, max-age=86400, immutable");
    }

    let pc_ref = state.assets.read().await.pc_ref_map.get(&asset_id).cloned();
    let Some(pc_ref) = pc_ref else {
        return json_response_with_headers(
            StatusCode::NOT_FOUND,
            json!({ "error": "Asset not found" }),
            &headers,
            &[("Cache-Control", "no-store")],
        );
    };

    let (pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    if !state.rpc.is_connected(pc_conn, pc_seen) {
        return json_response_with_headers(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "error": "PC RisuAI bridge disconnected" }),
            &headers,
            &[("Cache-Control", "no-store")],
        );
    }

    let fetched = match pc_ref {
        crate::state::PcAssetRef::PcPath(p) => {
            let r = state
                .rpc
                .invoke(
                    pc_conn,
                    pc_seen,
                    "asset.readImage",
                    vec![json!(p)],
                    Duration::from_secs(15),
                )
                .await;
            match r {
                Ok(v) => {
                    let mime = v
                        .get("mime")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let b64 = v.get("__b64").and_then(|x| x.as_str()).unwrap_or("");
                    if mime.starts_with("image/") {
                        base64::engine::general_purpose::STANDARD
                            .decode(b64)
                            .ok()
                            .map(|buf| (mime, buf))
                    } else {
                        None
                    }
                }
                Err(msg) if msg.contains("연결되어 있지 않습니다") || msg.contains("timeout") =>
                {
                    return json_response_with_headers(
                        StatusCode::SERVICE_UNAVAILABLE,
                        json!({ "error": "PC RisuAI bridge disconnected" }),
                        &headers,
                        &[("Cache-Control", "no-store")],
                    );
                }
                Err(_) => None,
            }
        }
        crate::state::PcAssetRef::PcInlay(inlay_id) => {
            let r = state
                .rpc
                .invoke(
                    pc_conn,
                    pc_seen,
                    "asset.readInlay",
                    vec![json!(inlay_id)],
                    Duration::from_secs(15),
                )
                .await;
            match r {
                Ok(v) => v
                    .get("data")
                    .and_then(|x| x.as_str())
                    .and_then(parse_data_image_uri),
                Err(msg) if msg.contains("연결되어 있지 않습니다") || msg.contains("timeout") =>
                {
                    return json_response_with_headers(
                        StatusCode::SERVICE_UNAVAILABLE,
                        json!({ "error": "PC RisuAI bridge disconnected" }),
                        &headers,
                        &[("Cache-Control", "no-store")],
                    );
                }
                Err(_) => None,
            }
        }
    };

    let Some((mime, buf)) =
        fetched.filter(|(_, b)| !b.is_empty() && b.len() <= PC_ASSET_MAX_SINGLE_BYTES)
    else {
        return json_response_with_headers(
            StatusCode::NOT_FOUND,
            json!({ "error": "Asset not found" }),
            &headers,
            &[("Cache-Control", "no-store")],
        );
    };

    state
        .assets
        .write()
        .await
        .put_asset(&asset_id, buf.clone(), mime.clone());
    binary_image_response(buf, &mime, "private, max-age=86400, immutable")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BotThumbAssetsQuery {
    pub(crate) char_index: Option<i64>,
}

pub(crate) async fn get_bot_thumb_assets(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    Query(q): Query<BotThumbAssetsQuery>,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let Some(char_index) = q.char_index.filter(|&n| n >= 0) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Invalid charIndex" }),
            &headers,
        );
    };
    let (pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    if !state.rpc.is_connected(pc_conn, pc_seen) {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "error": "PC RisuAI 브릿지가 연결되어 있지 않습니다." }),
            &headers,
        );
    }
    let res = match state
        .rpc
        .invoke(
            pc_conn,
            pc_seen,
            "db.getCharacterImageAssets",
            vec![json!(char_index)],
            Duration::from_secs(15),
        )
        .await
    {
        Ok(v) => v,
        Err(e) => {
            return json_response(StatusCode::BAD_GATEWAY, json!({ "error": e }), &headers);
        }
    };
    let Some(raw_assets) = res.get("assets").and_then(|v| v.as_array()) else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "캐릭터 정보를 찾을 수 없습니다." }),
            &headers,
        );
    };
    let cha_id = res
        .get("chaId")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| char_index.to_string());
    let list: Vec<CharAssetItem> = raw_assets
        .iter()
        .filter_map(|a| {
            let name = a.get("name").and_then(|v| v.as_str())?.to_string();
            let path = a.get("path").and_then(|v| v.as_str())?.to_string();
            let kind = a
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("additional")
                .to_string();
            Some(CharAssetItem { name, path, kind })
        })
        .collect();
    let api_assets: Vec<Value> = list
        .iter()
        .enumerate()
        .map(|(i, a)| {
            json!({
                "name": a.name,
                "kind": a.kind,
                "url": format!("/api/asset/char-asset/{char_index}/{i}"),
            })
        })
        .collect();
    state.assets.write().await.char_asset_list_cache.insert(
        char_index as usize,
        CachedCharAssetList {
            at_ms: now_ms(),
            cha_id: cha_id.clone(),
            list,
        },
    );
    json_response(
        StatusCode::OK,
        json!({ "chaId": cha_id, "assets": api_assets }),
        &headers,
    )
}

pub(crate) async fn delete_custom_thumb(state: &AppState, file: &str) {
    if !is_valid_custom_thumb_file(file) {
        return;
    }
    if state.persist_disabled {
        state.assets.write().await.custom_thumb_mem.remove(file);
    } else {
        let _ = fs::remove_file(Path::new(&state.thumbs_dir).join(file));
    }
}

pub(crate) async fn post_bot_thumb(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body: Value = match serde_json::from_slice(&body_bytes) {
        Ok(v) => v,
        Err(e) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                json!({ "error": e.to_string() }),
                &headers,
            );
        }
    };
    let cha_id = body
        .get("chaId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if cha_id.is_empty() || cha_id.len() > 200 {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "유효한 캐릭터 ID(chaId)가 필요합니다." }),
            &headers,
        );
    }
    let source = body.get("source").and_then(|v| v.as_str()).unwrap_or("");
    let prev_file = {
        let cfg = state.config.read().await;
        cfg.bot_thumbs
            .get(&cha_id)
            .and_then(|v| v.as_object())
            .filter(|o| o.get("source").and_then(|s| s.as_str()) == Some("custom"))
            .and_then(|o| o.get("file").and_then(|f| f.as_str()))
            .map(str::to_string)
    };

    match source {
        "asset" => {
            let c_idx = json_val_to_i64(body.get("charIndex")).filter(|&n| n >= 0);
            let a_idx = json_val_to_i64(body.get("assetIndex")).filter(|&n| n >= 0);
            let chosen_path = {
                let assets = state.assets.read().await;
                let cached = c_idx.and_then(|ci| assets.char_asset_list_cache.get(&(ci as usize)));
                let valid = cached.filter(|c| {
                    now_ms().saturating_sub(c.at_ms) <= 10 * 60 * 1000 && c.cha_id == cha_id
                });
                valid.and_then(|c| {
                    a_idx.and_then(|ai| c.list.get(ai as usize).map(|x| x.path.clone()))
                })
            };
            let Some(chosen_path) = chosen_path else {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "에셋 목록이 만료되었거나 올바르지 않습니다. 다시 열어 주세요." }),
                    &headers,
                );
            };
            if let Some(pf) = prev_file {
                delete_custom_thumb(&state, &pf).await;
            }
            let truncated: String = chosen_path.chars().take(500).collect();
            state.config.write().await.bot_thumbs.insert(
                cha_id,
                json!({ "source": "asset", "path": truncated, "updatedAt": now_ms() }),
            );
        }
        "custom" => {
            let data_uri = body.get("dataUri").and_then(|v| v.as_str()).unwrap_or("");
            let Some((mime, buf)) = parse_data_image_uri(data_uri) else {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "지원하지 않는 이미지 형식입니다. (PNG/JPEG/WebP/GIF)" }),
                    &headers,
                );
            };
            let ext = match mime.as_str() {
                "image/png" => "png",
                "image/jpeg" => "jpg",
                "image/webp" => "webp",
                "image/gif" => "gif",
                _ => {
                    return json_response(
                        StatusCode::BAD_REQUEST,
                        json!({ "error": "지원하지 않는 이미지 형식입니다. (PNG/JPEG/WebP/GIF)" }),
                        &headers,
                    );
                }
            };
            if buf.len() > 6 * 1024 * 1024 {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "이미지 크기는 6MB 이하여야 합니다." }),
                    &headers,
                );
            }
            let hash = hex::encode(Sha256::digest(cha_id.as_bytes()));
            let file = format!("{}.{ext}", &hash[..24]);
            if let Some(pf) = prev_file {
                if pf != file {
                    delete_custom_thumb(&state, &pf).await;
                }
            }
            if state.persist_disabled {
                state
                    .assets
                    .write()
                    .await
                    .custom_thumb_mem
                    .insert(file.clone(), CachedAsset { buf, mime });
            } else {
                if let Err(e) = fs::create_dir_all(&state.thumbs_dir) {
                    return json_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        json!({ "error": e.to_string() }),
                        &headers,
                    );
                }
                if let Err(e) = fs::write(state.thumbs_dir.join(&file), &buf) {
                    return json_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        json!({ "error": e.to_string() }),
                        &headers,
                    );
                }
            }
            state.config.write().await.bot_thumbs.insert(
                cha_id,
                json!({ "source": "custom", "file": file, "updatedAt": now_ms() }),
            );
        }
        "default" => {
            if let Some(pf) = prev_file {
                delete_custom_thumb(&state, &pf).await;
            }
            state.config.write().await.bot_thumbs.remove(&cha_id);
        }
        _ => {
            return json_response(
                StatusCode::BAD_REQUEST,
                json!({ "error": "Invalid source" }),
                &headers,
            );
        }
    }

    state.persist_config().await;
    let bot_thumbs = state.public_bot_thumbs().await;
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "botThumbs": Value::Object(bot_thumbs) }),
        &headers,
    )
}
