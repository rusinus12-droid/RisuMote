#!/usr/bin/env node
// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
'use strict';
/**
 * RisuMote 3-OS native Rust release builder.
 *
 *   node tools/build_release.cjs --check [--platform <plat>] [--binary <path>] [--output-dir dist]
 *   node tools/build_release.cjs --version <x.y.z> [--platform <plat>] [--binary <path>] [--output-dir dist]
 *
 * Output (refuses to overwrite):
 *   <out>/RisuMote-<v>-<platform>.zip
 *   <out>/RisuMote-<v>-<platform>.build-report.json
 */

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const zlib = require('node:zlib');
const crypto = require('node:crypto');

const ROOT = path.resolve(__dirname, '..');
const { readCurrentVersion, verifyVersionConsistency, applyReleaseVersion, parseVersion } = require('./release_version.cjs');

const REPOSITORY_SLUG = 'rusinus12-droid/RisuMote';
const MANIFEST_SCHEMA = 'risumote.update-manifest.v2';
const UPDATER_CONTRACT = 2;
const UPDATE_URL = 'https://raw.githubusercontent.com/rusinus12-droid/RisuMote/refs/heads/main/risumote.js';

const KNOWN_PLATFORMS = Object.freeze([
    'windows-x86_64',
    'linux-x86_64',
    'macos-arm64',
    'macos-x86_64',
]);

const TARGET_FOR_PLATFORM = Object.freeze({
    'windows-x86_64': 'x86_64-pc-windows-msvc',
    'linux-x86_64': 'x86_64-unknown-linux-gnu',
    'macos-arm64': 'aarch64-apple-darwin',
    'macos-x86_64': 'x86_64-apple-darwin',
});

const COMMON_ASSETS = Object.freeze([
    'risumote.js',
    'README.md',
    'LICENSE.txt',
    'VERSION',
    'release-policy.json',
    'prompt/Leave_RisuAI_Preset.risup',
    'prompt/Leave_RisuAI_Preset.html',
]);

const LAUNCHER_FILES = Object.freeze([
    '01-start-risumote-remote.bat',
    '01-start-risumote-remote.sh',
    '02-stop-risumote-remote.bat',
    '02-stop-risumote-remote.sh',
    '03-update-risumote.bat',
    '03-update-risumote.sh',
    '04-change-risumote-port.bat',
    '04-change-risumote-port.sh',
    '05-rotate-risumote-token.bat',
    '05-rotate-risumote-token.sh',
]);

const EXECUTABLE_FILES = new Set([
    '01-start-risumote-remote.sh',
    '02-stop-risumote-remote.sh',
    '03-update-risumote.sh',
    '04-change-risumote-port.sh',
    '05-rotate-risumote-token.sh',
]);

const META_FILES = Object.freeze(['update-manifest.json', 'SHA256SUMS.txt']);

const sha256 = (b) => crypto.createHash('sha256').update(b).digest('hex');

const CRC_TABLE = (() => {
    const t = new Uint32Array(256);
    for (let n = 0; n < 256; n += 1) {
        let c = n;
        for (let k = 0; k < 8; k += 1) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
        t[n] = c >>> 0;
    }
    return t;
})();

function crc32(buf) {
    let c = 0xffffffff;
    for (let i = 0; i < buf.length; i += 1) c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
    return (c ^ 0xffffffff) >>> 0;
}

function detectHostPlatform() {
    if (process.platform === 'win32') return 'windows-x86_64';
    if (process.platform === 'linux') return 'linux-x86_64';
    if (process.platform === 'darwin') return process.arch === 'arm64' ? 'macos-arm64' : 'macos-x86_64';
    throw new Error(`unsupported_host_platform:${process.platform}/${process.arch}`);
}

function binaryNameForPlatform(platform) {
    return platform.startsWith('windows') ? 'risumote.exe' : 'risumote';
}

function expectedAssetName(version, platform) {
    return `RisuMote-${version}-${platform}.zip`;
}

function verifyBinaryMagic(buf, platform, binName) {
    if (!Buffer.isBuffer(buf) || buf.length < 16) throw new Error(`binary_invalid_size:${binName}`);
    if (platform.startsWith('windows')) {
        if (buf.length < 64 || buf[0] !== 0x4d || buf[1] !== 0x5a) throw new Error(`binary_invalid_pe:${binName}`);
        if (buf.length >= 4096) {
            const peOff = buf.readUInt32LE(0x3c);
            if (peOff + 6 > buf.length || buf.readUInt32LE(peOff) !== 0x00004550 || buf.readUInt16LE(peOff + 4) !== 0x8664) {
                throw new Error(`binary_arch_mismatch:${binName}`);
            }
        }
        return;
    }
    if (platform.startsWith('linux')) {
        if (buf[0] !== 0x7f || buf[1] !== 0x45 || buf[2] !== 0x4c || buf[3] !== 0x46) {
            throw new Error(`binary_invalid_elf:${binName}`);
        }
        if (buf.length >= 4096 && buf.readUInt16LE(18) !== 0x003e) {
            throw new Error(`binary_arch_mismatch:${binName}`);
        }
        return;
    }
    if (platform.startsWith('macos')) {
        const magic = buf.readUInt32LE(0);
        const valid = new Set([0xfeedfacf, 0xcffaedfe, 0xfeedface, 0xcefaedfe, 0xbebafeca, 0xcafebabe]);
        if (!valid.has(magic)) throw new Error(`binary_invalid_macho:${binName}`);
        if (buf.length >= 4096 && (magic === 0xfeedfacf || magic === 0xcffaedfe)) {
            const cputype = buf.readUInt32LE(4);
            const expectedCpu = platform === 'macos-arm64' ? 0x0100000c : 0x01000007;
            if (cputype !== expectedCpu) {
                throw new Error(`binary_arch_mismatch:${binName}`);
            }
        }
        return;
    }
}

function dosDateTime(date) {
    const d = new Date(date);
    const y = Math.max(1980, d.getUTCFullYear());
    return {
        time: (d.getUTCHours() << 11) | (d.getUTCMinutes() << 5) | Math.floor(d.getUTCSeconds() / 2),
        date: ((y - 1980) << 9) | ((d.getUTCMonth() + 1) << 5) | d.getUTCDate(),
    };
}

/** entries: [{ name, data: Buffer, mode? }] -> Buffer (ZIP32, UTF-8 names, deflate) */
function writeZip(entries, { mtime = '1980-01-01T00:00:00Z' } = {}) {
    const { time, date } = dosDateTime(mtime);
    const locals = [];
    const centrals = [];
    let offset = 0;
    for (const e of [...entries].sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0))) {
        const name = Buffer.from(e.name, 'utf8');
        const crc = crc32(e.data);
        const deflated = zlib.deflateRawSync(e.data, { level: 9 });
        const useDeflate = deflated.length < e.data.length;
        const body = useDeflate ? deflated : e.data;
        const method = useDeflate ? 8 : 0;
        const mode = e.mode || 0o644;

        const lh = Buffer.alloc(30);
        lh.writeUInt32LE(0x04034b50, 0);
        lh.writeUInt16LE(20, 4);
        lh.writeUInt16LE(0x0800, 6);
        lh.writeUInt16LE(method, 8);
        lh.writeUInt16LE(time, 10);
        lh.writeUInt16LE(date, 12);
        lh.writeUInt32LE(crc, 14);
        lh.writeUInt32LE(body.length, 18);
        lh.writeUInt32LE(e.data.length, 22);
        lh.writeUInt16LE(name.length, 26);
        lh.writeUInt16LE(0, 28);
        locals.push(lh, name, body);

        const ch = Buffer.alloc(46);
        ch.writeUInt32LE(0x02014b50, 0);
        ch.writeUInt16LE((3 << 8) | 20, 4);
        ch.writeUInt16LE(20, 6);
        ch.writeUInt16LE(0x0800, 8);
        ch.writeUInt16LE(method, 10);
        ch.writeUInt16LE(time, 12);
        ch.writeUInt16LE(date, 14);
        ch.writeUInt32LE(crc, 16);
        ch.writeUInt32LE(body.length, 20);
        ch.writeUInt32LE(e.data.length, 24);
        ch.writeUInt16LE(name.length, 28);
        ch.writeUInt32LE(((0o100000 | mode) << 16) >>> 0, 38);
        ch.writeUInt32LE(offset, 42);
        centrals.push(ch, name);
        offset += lh.length + name.length + body.length;
    }
    const cd = Buffer.concat(centrals);
    const count = entries.length;
    const eocd = Buffer.alloc(22);
    eocd.writeUInt32LE(0x06054b50, 0);
    eocd.writeUInt16LE(count, 8);
    eocd.writeUInt16LE(count, 10);
    eocd.writeUInt32LE(cd.length, 12);
    eocd.writeUInt32LE(offset, 16);
    return Buffer.concat([...locals, cd, eocd]);
}

function readZip(buf) {
    if (!Buffer.isBuffer(buf) || buf.length < 22) throw new Error('zip_invalid');
    let eocd = -1;
    for (let i = buf.length - 22; i >= Math.max(0, buf.length - 22 - 0xffff); i -= 1) {
        if (buf.readUInt32LE(i) === 0x06054b50) { eocd = i; break; }
    }
    if (eocd < 0) throw new Error('zip_invalid_eocd');
    const count = buf.readUInt16LE(eocd + 10);
    const cdSize = buf.readUInt32LE(eocd + 12);
    const cdOffset = buf.readUInt32LE(eocd + 16);
    if (cdOffset + cdSize > eocd) throw new Error('zip_invalid_cd');
    const entries = [];
    let p = cdOffset;
    for (let i = 0; i < count; i += 1) {
        if (buf.readUInt32LE(p) !== 0x02014b50) throw new Error('zip_invalid_entry');
        const flags = buf.readUInt16LE(p + 8);
        const method = buf.readUInt16LE(p + 10);
        const crc = buf.readUInt32LE(p + 16);
        const csize = buf.readUInt32LE(p + 20);
        const usize = buf.readUInt32LE(p + 24);
        const nlen = buf.readUInt16LE(p + 28);
        const xlen = buf.readUInt16LE(p + 30);
        const clen = buf.readUInt16LE(p + 32);
        const extAttr = buf.readUInt32LE(p + 38);
        const local = buf.readUInt32LE(p + 42);
        const name = buf.slice(p + 46, p + 46 + nlen).toString(flags & 0x800 ? 'utf8' : 'latin1');
        p += 46 + nlen + xlen + clen;
        const dataStart = local + 30 + buf.readUInt16LE(local + 26) + buf.readUInt16LE(local + 28);
        const raw = buf.slice(dataStart, dataStart + csize);
        const data = method === 0 ? Buffer.from(raw) : zlib.inflateRawSync(raw);
        if (data.length !== usize || crc32(data) !== crc) throw new Error(`zip_crc_mismatch:${name}`);
        entries.push({ name, data, mode: (extAttr >>> 16) & 0o777 });
    }
    return entries;
}

function verifyBuiltArchive(buf, expectedVersion, expectedPlatform) {
    const prefix = `RisuMote-${expectedVersion}/`;
    const entries = readZip(buf);
    const files = new Map();
    const modes = new Map();
    for (const e of entries) {
        if (!e.name.startsWith(prefix)) throw new Error(`release_layout_invalid:${e.name}`);
        files.set(e.name.slice(prefix.length), e.data);
        modes.set(e.name.slice(prefix.length), e.mode);
    }
    for (const meta of META_FILES) if (!files.has(meta)) throw new Error(`missing_meta:${meta}`);
    const manifest = JSON.parse(files.get('update-manifest.json').toString('utf8'));
    if (manifest.schema !== MANIFEST_SCHEMA) throw new Error(`bad_manifest_schema:${manifest.schema}`);
    if (manifest.repository !== REPOSITORY_SLUG) throw new Error(`bad_manifest_repo:${manifest.repository}`);
    if (manifest.version !== expectedVersion) throw new Error(`bad_manifest_ver:${manifest.version}`);
    if (manifest.platform !== expectedPlatform) throw new Error(`bad_manifest_platform:${manifest.platform}`);
    if (manifest.updaterContract !== UPDATER_CONTRACT) throw new Error(`bad_contract:${manifest.updaterContract}`);

    const binName = binaryNameForPlatform(expectedPlatform);
    verifyBinaryMagic(files.get(binName), expectedPlatform, binName);

    const sumsLines = files.get('SHA256SUMS.txt').toString('utf8').trim().split(/\r?\n/);
    const sums = new Map();
    for (const line of sumsLines) {
        const m = line.match(/^([a-f0-9]{64}) [ *](.+)$/);
        if (!m) throw new Error('checksums_invalid');
        sums.set(m[2], m[1]);
    }
    for (const [rel, data] of files) {
        if (rel === 'SHA256SUMS.txt') continue;
        if (sums.get(rel) !== sha256(data)) throw new Error(`checksum_mismatch:${rel}`);
    }
    return { files, modes, manifest };
}

function checkPluginHeader(source) {
    const lines = source.match(/^\/\/@update-url\b[^\r\n]*$/gm) || [];
    if (lines.length !== 1 || lines[0] !== `//@update-url ${UPDATE_URL}`) throw new Error('plugin_update_url_invalid');
    if (!/^\/\/@name risumote\r?\n/.test(source)) throw new Error('plugin_header_must_start_file');
    const versionAt = source.indexOf('//@version');
    const line = source.slice(versionAt).split('\n')[0];
    if (Buffer.byteLength(source.slice(0, versionAt) + line) > 500) throw new Error('plugin_version_beyond_512_bytes');
}

function collectSecretValues(node, out) {
    if (!node || typeof node !== 'object') return;
    if (Array.isArray(node)) {
        for (const item of node) collectSecretValues(item, out);
        return;
    }
    for (const [k, v] of Object.entries(node)) {
        if (typeof v === 'string') {
            if (/apiKey|token|secret/i.test(k) && v.trim().length >= 8) out.push(v.trim());
        } else if (v && typeof v === 'object') {
            collectSecretValues(v, out);
        }
    }
}

const SECRET_NAME = /^\.(risumote|risustand)-|(^|\/)\.env(\.|$)|\.(pem|key)$/i;
function assertNoSecrets(root, payload) {
    for (const p of payload) if (SECRET_NAME.test(p.rel)) throw new Error(`secret_file_in_payload:${p.rel}`);
    const localSecrets = [];
    for (const tokenFile of ['.risumote-token', '.risustand-token']) {
        try {
            const t = fs.readFileSync(path.join(root, tokenFile), 'utf8').trim();
            if (t.length >= 8) localSecrets.push(t);
        } catch (_) {}
    }
    for (const cfgFile of ['.risumote-config.json', '.risustand-config.json']) {
        try {
            const cfg = JSON.parse(fs.readFileSync(path.join(root, cfgFile), 'utf8'));
            collectSecretValues(cfg, localSecrets);
        } catch (_) {}
    }
    for (const p of payload) {
        if (p.isBinary) continue;
        const text = p.data.toString('utf8');
        for (const s of localSecrets) if (text.includes(s)) throw new Error(`secret_value_in_payload:${p.rel}`);
    }
}

function resolveBinaryPath(root, platform, explicitBinary) {
    const binName = binaryNameForPlatform(platform);
    const targetTriple = TARGET_FOR_PLATFORM[platform];
    const candidates = [];
    if (explicitBinary) {
        candidates.push(path.resolve(explicitBinary));
    } else {
        if (targetTriple) {
            candidates.push(path.join(root, 'target', targetTriple, 'release', binName));
            candidates.push(path.join(root, 'target', targetTriple, 'debug', binName));
        }
        candidates.push(path.join(root, 'target', 'release', binName));
        candidates.push(path.join(root, 'target', 'debug', binName));
        candidates.push(path.join(root, binName));
    }
    for (const c of candidates) {
        if (fs.existsSync(c) && fs.statSync(c).isFile()) return c;
    }
    throw new Error(`binary_missing:${binName} (checked: ${candidates.join(', ')})`);
}

function parseArgs(argv) {
    const out = { check: false, version: null, outputDir: path.join(ROOT, 'dist'), hasExplicitOutputDir: false, platform: undefined, binary: null };
    for (let i = 0; i < argv.length; i += 1) {
        const a = argv[i];
        if (a === '--check') out.check = true;
        else if (a === '--version') out.version = parseVersion(argv[++i]).text;
        else if (a === '--output-dir') { out.outputDir = path.resolve(argv[++i]); out.hasExplicitOutputDir = true; }
        else if (a === '--platform') out.platform = argv[++i];
        else if (a === '--binary') out.binary = argv[++i];
        else throw new Error(`unknown_argument:${a}`);
    }
    if (out.check === Boolean(out.version)) throw new Error('use exactly one of --check or --version <x.y.z>');
    return out;
}

function build({
    check,
    version,
    outputDir,
    root = ROOT,
    platform = detectHostPlatform(),
    binary = null,
    generatedAt = process.env.RISUMOTE_RELEASE_GENERATED_AT || process.env.RISUSTAND_RELEASE_GENERATED_AT || '1980-01-01T00:00:00Z',
    buildId = process.env.RISUMOTE_RELEASE_BUILD_ID || process.env.RISUSTAND_RELEASE_BUILD_ID || 'local',
}) {
    if (!KNOWN_PLATFORMS.includes(platform)) throw new Error(`unknown_platform:${platform}`);
    let bump = null;
    if (version) bump = applyReleaseVersion(root, version);
    const v = verifyVersionConsistency(root, readCurrentVersion(root));

    const plugin = fs.readFileSync(path.join(root, 'risumote.js'), 'utf8');
    checkPluginHeader(plugin);

    const policy = JSON.parse(fs.readFileSync(path.join(root, 'release-policy.json'), 'utf8'));
    const prefix = `RisuMote-${v}/`;
    const binName = binaryNameForPlatform(platform);
    const binPath = resolveBinaryPath(root, platform, binary);
    const binData = fs.readFileSync(binPath);
    verifyBinaryMagic(binData, platform, binName);

    const payload = [{
        rel: binName,
        data: binData,
        mode: platform.startsWith('windows') ? 0o644 : 0o755,
        isBinary: true,
    }];
    for (const rel of [...COMMON_ASSETS, ...LAUNCHER_FILES]) {
        const file = path.join(root, rel);
        if (!fs.existsSync(file)) throw new Error(`payload_missing:${rel}`);
        payload.push({
            rel,
            data: fs.readFileSync(file),
            mode: EXECUTABLE_FILES.has(rel) ? 0o755 : 0o644,
            isBinary: false,
        });
    }
    assertNoSecrets(root, payload);

    const assetName = expectedAssetName(v, platform);
    const manifest = {
        schema: MANIFEST_SCHEMA,
        repository: REPOSITORY_SLUG,
        version: v,
        tag: `v${v}`,
        channel: policy.channel || 'stable',
        platform,
        binaryName: binName,
        assetName,
        updatePolicy: policy.updatePolicy,
        minimumSourceVersion: policy.minimumSourceVersion,
        updaterContract: UPDATER_CONTRACT,
        components: { relay: v, plugin: v, updater: v },
        files: Object.fromEntries(payload.map((p) => [p.rel, sha256(p.data)])),
    };
    const manifestBuf = Buffer.from(`${JSON.stringify(manifest, null, 2)}\n`);
    const sumsBuf = Buffer.from(
        [...payload.map((p) => [p.rel, p.data]), ['update-manifest.json', manifestBuf]]
            .sort((a, b) => (a[0] < b[0] ? -1 : 1))
            .map(([rel, data]) => `${sha256(data)}  ${rel}`)
            .join('\n') + '\n'
    );
    const zip = writeZip(
        [
            ...payload.map((p) => ({ name: prefix + p.rel, data: p.data, mode: p.mode })),
            { name: prefix + 'update-manifest.json', data: manifestBuf, mode: 0o644 },
            { name: prefix + 'SHA256SUMS.txt', data: sumsBuf, mode: 0o644 },
        ],
        { mtime: generatedAt }
    );

    verifyBuiltArchive(zip, v, platform);

    fs.mkdirSync(outputDir, { recursive: true });
    const zipPath = path.join(outputDir, assetName);
    const reportPath = path.join(outputDir, `RisuMote-${v}-${platform}.build-report.json`);
    for (const f of [zipPath, reportPath]) if (fs.existsSync(f)) throw new Error(`refusing_to_overwrite:${f}`);
    fs.writeFileSync(zipPath, zip, { flag: 'wx' });
    const report = {
        schema: 'risumote.build-report.v1',
        packageVersion: v,
        releaseTag: `v${v}`,
        platform,
        binaryName: binName,
        assetName: path.basename(zipPath),
        archiveSha256: sha256(zip),
        archiveBytes: zip.length,
        buildId,
        generatedAt,
        mode: check ? 'check' : 'release',
        previousVersion: bump ? bump.previousVersion : null,
        changedFiles: bump ? bump.changedFiles : [],
        updatePolicy: policy.updatePolicy,
        updaterVerified: true,
        pluginUpdateUrl: UPDATE_URL,
        files: manifest.files,
    };
    fs.writeFileSync(reportPath, `${JSON.stringify(report, null, 2)}\n`, { flag: 'wx' });
    return { zipPath, reportPath, report };
}

if (require.main === module) {
    let tempCheckDir = null;
    try {
        const parsed = parseArgs(process.argv.slice(2));
        if (parsed.check && !parsed.hasExplicitOutputDir) {
            tempCheckDir = fs.mkdtempSync(path.join(os.tmpdir(), 'risumote-check-'));
            parsed.outputDir = tempCheckDir;
        }
        const r = build(parsed);
        if (tempCheckDir) {
            console.log(`Check OK: ${r.report.assetName} (${r.report.archiveBytes} bytes, sha256 ${r.report.archiveSha256})`);
        } else {
            console.log(`Built ${r.report.assetName} (${r.report.archiveBytes} bytes, sha256 ${r.report.archiveSha256})`);
            console.log(`Report: ${r.reportPath}`);
        }
    } catch (e) {
        console.error(`build_release failed: ${e.message}`);
        process.exit(1);
    } finally {
        if (tempCheckDir) {
            try { fs.rmSync(tempCheckDir, { recursive: true, force: true }); } catch (_) {}
        }
    }
}

module.exports = {
    build,
    writeZip,
    readZip,
    verifyBuiltArchive,
    checkPluginHeader,
    detectHostPlatform,
    binaryNameForPlatform,
    expectedAssetName,
    KNOWN_PLATFORMS,
    TARGET_FOR_PLATFORM,
    COMMON_ASSETS,
    LAUNCHER_FILES,
    EXECUTABLE_FILES,
    META_FILES,
    UPDATE_URL,
    MANIFEST_SCHEMA,
    UPDATER_CONTRACT,
    REPOSITORY_SLUG,
};
