// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Native crypto/encoding/compression bindings exposed to the VM.

#[allow(unused_imports)]
use super::*;

pub(crate) fn extract_u8_vec(val: &QjsVal<'_>) -> Vec<u8> {
    if let Ok(ta) = TypedArray::<u8>::from_value(val.clone()) {
        // SAFETY: We copy the underlying bytes immediately while holding no other JS borrows
        // and without invoking any JS code or mutating the runtime.
        if let Some(raw) = unsafe { ta.as_bytes() } {
            return raw.to_vec();
        }
    }
    if let Some(obj) = val.as_object() {
        if let Some(ab) = obj.as_array_buffer() {
            // SAFETY: Same as above; immediate copy with zero JS re-entrancy.
            if let Some(raw) = unsafe { ab.as_bytes() } {
                return raw.to_vec();
            }
        }
    }
    if let Some(s) = val.as_string().and_then(|s| s.to_string().ok()) {
        return s.into_bytes();
    }
    Vec::new()
}

pub(crate) fn native_utf8_encode<'js>(
    ctx: Ctx<'js>,
    s: String,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    TypedArray::new(ctx, s.into_bytes())
}

pub(crate) fn native_utf8_decode(val: QjsVal<'_>, label: String) -> String {
    let bytes = extract_u8_vec(&val);
    let enc = label.trim().to_ascii_lowercase();
    if enc == "latin1" || enc == "iso-8859-1" || enc == "ascii" {
        bytes.iter().map(|&b| b as char).collect()
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

pub(crate) fn native_b64_encode(val: QjsVal<'_>) -> String {
    base64::engine::general_purpose::STANDARD.encode(extract_u8_vec(&val))
}

pub(crate) fn native_b64_decode<'js>(
    ctx: Ctx<'js>,
    b64: String,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    let clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(clean.as_bytes())
        .unwrap_or_default();
    TypedArray::new(ctx, decoded)
}

pub(crate) fn native_random_bytes<'js>(
    ctx: Ctx<'js>,
    len: usize,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    let safe_len = len.min(4 * 1024 * 1024);
    let mut buf = vec![0u8; safe_len];
    rand::thread_rng().fill_bytes(&mut buf);
    TypedArray::new(ctx, buf)
}

pub(crate) fn native_crypto_digest<'js>(
    ctx: Ctx<'js>,
    alg: String,
    data: QjsVal<'js>,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    let bytes = extract_u8_vec(&data);
    let digest: Vec<u8> = match alg.as_str() {
        "SHA1" | "SHA-1" => Sha1::digest(&bytes).to_vec(),
        "SHA384" | "SHA-384" => Sha384::digest(&bytes).to_vec(),
        "SHA512" | "SHA-512" => Sha512::digest(&bytes).to_vec(),
        _ => Sha256::digest(&bytes).to_vec(),
    };
    TypedArray::new(ctx, digest)
}

pub(crate) fn compute_hmac(alg: &str, key: &[u8], data: &[u8]) -> Vec<u8> {
    match alg {
        "SHA1" | "SHA-1" => {
            let mut m = <HmacSha1 as Mac>::new_from_slice(key).expect("HMAC accepts any key");
            m.update(data);
            m.finalize().into_bytes().to_vec()
        }
        "SHA384" | "SHA-384" => {
            let mut m = <HmacSha384 as Mac>::new_from_slice(key).expect("HMAC accepts any key");
            m.update(data);
            m.finalize().into_bytes().to_vec()
        }
        "SHA512" | "SHA-512" => {
            let mut m = <HmacSha512 as Mac>::new_from_slice(key).expect("HMAC accepts any key");
            m.update(data);
            m.finalize().into_bytes().to_vec()
        }
        _ => {
            let mut m = <HmacSha256 as Mac>::new_from_slice(key).expect("HMAC accepts any key");
            m.update(data);
            m.finalize().into_bytes().to_vec()
        }
    }
}

pub(crate) fn native_crypto_hmac<'js>(
    ctx: Ctx<'js>,
    sign: bool,
    alg: String,
    key: QjsVal<'js>,
    sig: QjsVal<'js>,
    data: QjsVal<'js>,
) -> rquickjs::Result<QjsVal<'js>> {
    let k = extract_u8_vec(&key);
    let d = extract_u8_vec(&data);
    let s = extract_u8_vec(&sig);
    let tag = compute_hmac(&alg, &k, &d);
    if sign {
        Ok(TypedArray::new(ctx, tag)?.into_value())
    } else {
        let eq = tag.len() == s.len()
            && tag.iter().zip(s.iter()).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0;
        Ok(QjsVal::new_bool(ctx, eq))
    }
}

pub(crate) fn native_crypto_pbkdf2<'js>(
    ctx: Ctx<'js>,
    alg: String,
    password: QjsVal<'js>,
    salt: QjsVal<'js>,
    iterations: f64,
    out_len: f64,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    let iters = iterations.clamp(1.0, 1_000_000.0) as u32;
    let len = out_len.clamp(0.0, (64 * 1024) as f64) as usize;
    let pw = extract_u8_vec(&password);
    let salt_b = extract_u8_vec(&salt);
    let mut dk = Vec::with_capacity(len);
    let mut block_idx: u32 = 1;
    while dk.len() < len {
        let mut msg = Vec::with_capacity(salt_b.len() + 4);
        msg.extend_from_slice(&salt_b);
        msg.extend_from_slice(&block_idx.to_be_bytes());
        let mut u = compute_hmac(&alg, &pw, &msg);
        let mut t = u.clone();
        for _ in 1..iters {
            u = compute_hmac(&alg, &pw, &u);
            for (tb, ub) in t.iter_mut().zip(u.iter()) {
                *tb ^= *ub;
            }
        }
        dk.extend_from_slice(&t);
        block_idx = block_idx.saturating_add(1);
    }
    dk.truncate(len);
    TypedArray::new(ctx, dk)
}

pub(crate) fn native_crypto_hkdf<'js>(
    ctx: Ctx<'js>,
    alg: String,
    ikm: QjsVal<'js>,
    salt: QjsVal<'js>,
    info: QjsVal<'js>,
    out_len: f64,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    let len = out_len.clamp(0.0, (255 * 64) as f64) as usize;
    let ikm_b = extract_u8_vec(&ikm);
    let mut salt_b = extract_u8_vec(&salt);
    let info_b = extract_u8_vec(&info);
    let hash_len = match alg.as_str() {
        "SHA1" | "SHA-1" => 20,
        "SHA384" | "SHA-384" => 48,
        "SHA512" | "SHA-512" => 64,
        _ => 32,
    };
    if salt_b.is_empty() {
        salt_b = vec![0u8; hash_len];
    }
    if len > 255 * hash_len {
        let s = rquickjs::String::from_str(ctx.clone(), "HKDF requested length exceeds maximum")?;
        return Err(ctx.throw(s.into_value()));
    }
    let prk = compute_hmac(&alg, &salt_b, &ikm_b);
    let mut okm = Vec::with_capacity(len);
    let mut t_prev: Vec<u8> = Vec::new();
    let mut counter: u8 = 1;
    while okm.len() < len {
        let mut msg = Vec::with_capacity(t_prev.len() + info_b.len() + 1);
        msg.extend_from_slice(&t_prev);
        msg.extend_from_slice(&info_b);
        msg.push(counter);
        let t = compute_hmac(&alg, &prk, &msg);
        okm.extend_from_slice(&t);
        t_prev = t;
        counter = counter.wrapping_add(1);
    }
    okm.truncate(len);
    TypedArray::new(ctx, okm)
}

pub(crate) fn native_crypto_aes_gcm<'js>(
    ctx: Ctx<'js>,
    encrypt: bool,
    key: QjsVal<'js>,
    iv: QjsVal<'js>,
    aad: QjsVal<'js>,
    data: QjsVal<'js>,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    let k = extract_u8_vec(&key);
    let iv_b = extract_u8_vec(&iv);
    let aad_b = extract_u8_vec(&aad);
    let d = extract_u8_vec(&data);
    if iv_b.len() != 12 {
        let s = rquickjs::String::from_str(ctx.clone(), "AES-GCM requires 12-byte IV")?;
        return Err(ctx.throw(s.into_value()));
    }
    let nonce = Nonce::from_slice(&iv_b);
    let payload = Payload {
        msg: &d,
        aad: &aad_b,
    };
    let out_res = if k.len() == 16 {
        let c = Aes128Gcm::new_from_slice(&k).unwrap();
        if encrypt {
            c.encrypt(nonce, payload)
        } else {
            c.decrypt(nonce, payload)
        }
    } else if k.len() == 32 {
        let c = Aes256Gcm::new_from_slice(&k).unwrap();
        if encrypt {
            c.encrypt(nonce, payload)
        } else {
            c.decrypt(nonce, payload)
        }
    } else {
        let s = rquickjs::String::from_str(ctx.clone(), "AES-GCM key must be 16 or 32 bytes")?;
        return Err(ctx.throw(s.into_value()));
    };
    let Ok(out) = out_res else {
        let s = rquickjs::String::from_str(ctx.clone(), "AES-GCM operation failed")?;
        return Err(ctx.throw(s.into_value()));
    };
    TypedArray::new(ctx, out)
}

pub(crate) fn native_crypto_rsa_sign<'js>(
    ctx: Ctx<'js>,
    alg: String,
    pkcs8_der: QjsVal<'js>,
    data: QjsVal<'js>,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    use ring::rand::SystemRandom;
    use ring::signature::{RsaKeyPair, RSA_PKCS1_SHA256, RSA_PKCS1_SHA384, RSA_PKCS1_SHA512};

    let der = extract_u8_vec(&pkcs8_der);
    let msg = extract_u8_vec(&data);
    let Ok(key_pair) = RsaKeyPair::from_pkcs8(&der) else {
        let s = rquickjs::String::from_str(ctx.clone(), "Invalid PKCS#8 RSA private key")?;
        return Err(ctx.throw(s.into_value()));
    };
    let padding: &'static dyn ring::signature::RsaEncoding = match alg.as_str() {
        "SHA384" | "SHA-384" => &RSA_PKCS1_SHA384,
        "SHA512" | "SHA-512" => &RSA_PKCS1_SHA512,
        _ => &RSA_PKCS1_SHA256,
    };
    let mut sig = vec![0u8; key_pair.public().modulus_len()];
    let rng = SystemRandom::new();
    if key_pair.sign(padding, &rng, &msg, &mut sig).is_err() {
        let s = rquickjs::String::from_str(ctx.clone(), "RSA PKCS1 signing failed")?;
        return Err(ctx.throw(s.into_value()));
    }
    TypedArray::new(ctx, sig)
}

pub(crate) fn native_compress<'js>(
    ctx: Ctx<'js>,
    fmt: String,
    data: QjsVal<'js>,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    let d = extract_u8_vec(&data);
    let out = match fmt.as_str() {
        "deflate" => {
            let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
            let _ = enc.write_all(&d);
            enc.finish().unwrap_or_default()
        }
        "deflate-raw" => {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            let _ = enc.write_all(&d);
            enc.finish().unwrap_or_default()
        }
        _ => {
            let mut enc = GzEncoder::new(Vec::new(), Compression::default());
            let _ = enc.write_all(&d);
            enc.finish().unwrap_or_default()
        }
    };
    TypedArray::new(ctx, out)
}

pub(crate) fn native_decompress<'js>(
    ctx: Ctx<'js>,
    fmt: String,
    data: QjsVal<'js>,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    use std::io::Read;
    const MAX_DECOMPRESSED_BYTES: usize = 32 * 1024 * 1024;
    let d = extract_u8_vec(&data);
    let mut out = Vec::new();
    let ok = match fmt.as_str() {
        "deflate" => {
            flate2::read::ZlibDecoder::new(&d[..])
                .take((MAX_DECOMPRESSED_BYTES + 1) as u64)
                .read_to_end(&mut out)
                .is_ok()
                && out.len() <= MAX_DECOMPRESSED_BYTES
        }
        "deflate-raw" => {
            flate2::read::DeflateDecoder::new(&d[..])
                .take((MAX_DECOMPRESSED_BYTES + 1) as u64)
                .read_to_end(&mut out)
                .is_ok()
                && out.len() <= MAX_DECOMPRESSED_BYTES
        }
        _ => {
            flate2::read::GzDecoder::new(&d[..])
                .take((MAX_DECOMPRESSED_BYTES + 1) as u64)
                .read_to_end(&mut out)
                .is_ok()
                && out.len() <= MAX_DECOMPRESSED_BYTES
        }
    };
    if !ok {
        out.clear();
    }
    TypedArray::new(ctx, out)
}
