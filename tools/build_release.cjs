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

const { writeZip, readZip } = require('./zip32.cjs');
const { verifyBinaryMagic } = require('./binary_verify.cjs');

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
