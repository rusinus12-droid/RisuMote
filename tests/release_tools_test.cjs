'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const net = require('node:net');
const path = require('node:path');
const { execFileSync, spawn } = require('node:child_process');

const { REPO, fakeBinaryFor, findRealHostBinary, makeInstall, tmpDir } = require('./helpers.cjs');
const rv = require('../tools/release_version.cjs');
const rt = require('../tools/release_transaction.cjs');
const br = require('../tools/build_release.cjs');

test('repo version is consistent across every declared location', () => {
    rv.verifyVersionConsistency(REPO);
});

test('plugin header: exact update URL, version within the first 512 bytes, constant in sync', () => {
    const src = fs.readFileSync(path.join(REPO, 'risumote.js'), 'utf8');
    assert.deepEqual(src.match(/^\/\/@update-url\b[^\r\n]*$/gm), [`//@update-url ${br.UPDATE_URL}`]);
    const at = src.indexOf('//@version');
    assert.ok(Buffer.byteLength(src.slice(0, at)) < 400);
    const version = src.match(/^\/\/@version (\S+)$/m)[1];
    assert.equal(src.match(/const RISUMOTE_VERSION = '([^']+)';/)[1], version);
});

test('applyReleaseVersion bumps every location and refuses non-increasing versions', () => {
    const { dir } = makeInstall();
    try {
        const cur = rv.readCurrentVersion(dir);
        const next = rv.nextPatchVersion(cur);
        const r = rv.applyReleaseVersion(dir, next);
        assert.equal(r.version, next);
        assert.deepEqual(r.changedFiles, [...rv.VERSION_TRANSACTION_FILES].sort());
        rv.verifyVersionConsistency(dir, next);
        assert.throws(() => rv.applyReleaseVersion(dir, next), /version_must_increase/);
        assert.throws(() => rv.applyReleaseVersion(dir, cur), /version_must_increase/);
    } finally {
        fs.rmSync(dir, { recursive: true, force: true });
    }
});

test('version drift is detected across Cargo.toml and Cargo.lock', () => {
    const { dir } = makeInstall();
    try {
        const cargoPath = path.join(dir, 'Cargo.toml');
        fs.writeFileSync(
            cargoPath,
            fs.readFileSync(cargoPath, 'utf8').replace(/^version = "[^"]+"$/m, 'version = "0.0.1"')
        );
        assert.throws(() => rv.verifyVersionConsistency(dir), /Cargo\.toml/);
    } finally {
        fs.rmSync(dir, { recursive: true, force: true });
    }

    const { dir: dir2 } = makeInstall();
    try {
        const lockPath = path.join(dir2, 'Cargo.lock');
        fs.writeFileSync(
            lockPath,
            fs.readFileSync(lockPath, 'utf8').replace('name = "risumote-server"\nversion = "', 'name = "risumote-server"\nversion = "9.9.9')
        );
        assert.throws(() => rv.verifyVersionConsistency(dir2), /Cargo\.lock/);
    } finally {
        fs.rmSync(dir2, { recursive: true, force: true });
    }
});

test('release transaction: prepare / current / resume', () => {
    const base = rt.determineReleaseState({ headSubject: 'feat: x', currentVersion: '1.2.3', parentVersion: null });
    assert.equal(base.phase, 'prepare');
    assert.equal(rt.resolveReleaseTarget({ state: base, currentVersion: '1.2.3' }).targetVersion, '1.2.4');
    assert.equal(rt.resolveReleaseTarget({ state: base, currentVersion: '1.2.3', requestedVersion: '1.2.3' }).phase, 'current');
    assert.equal(rt.resolveReleaseTarget({ state: base, currentVersion: '1.2.3', requestedVersion: 'v2.0.0' }).targetVersion, '2.0.0');
    assert.throws(() => rt.resolveReleaseTarget({ state: base, currentVersion: '1.2.3', requestedVersion: '1.2.2' }), /below_current/);
    assert.throws(() => rt.resolveReleaseTarget({ state: base, currentVersion: '1.2.3', requestedVersion: '1.2' }), /invalid/);

    const resume = rt.determineReleaseState({ headSubject: 'chore(release): v1.2.4', currentVersion: '1.2.4', parentVersion: '1.2.3' });
    assert.equal(resume.phase, 'resume');
    assert.equal(rt.resolveReleaseTarget({ state: resume, currentVersion: '1.2.4' }).targetVersion, '1.2.4');
    assert.equal(rt.resolveReleaseTarget({ state: resume, currentVersion: '1.2.4', requestedVersion: '1.2.4' }).phase, 'resume');
    const bumpFromResume = rt.resolveReleaseTarget({ state: resume, currentVersion: '1.2.4', requestedVersion: '1.3.0' });
    assert.equal(bumpFromResume.phase, 'prepare');
    assert.equal(bumpFromResume.previousVersion, '1.2.4');
    assert.equal(bumpFromResume.targetVersion, '1.3.0');
    assert.throws(() => rt.resolveReleaseTarget({ state: resume, currentVersion: '1.2.4', requestedVersion: '1.2.3' }), /below_current/);
    assert.throws(() => rt.determineReleaseState({ headSubject: 'chore(release): v1.2.4', currentVersion: '1.2.3' }), /mismatch/);
    assert.throws(() => rt.verifyReleaseShaFence({ expectedSha: 'a', currentMainSha: 'b' }), /main changed/);

    const taggedBase = rt.determineReleaseState({ headSubject: 'chore(release): v1.2.4', currentVersion: '1.2.4', parentVersion: '1.2.3', headTagExists: true });
    assert.equal(taggedBase.phase, 'prepare');
    assert.equal(rt.resolveReleaseTarget({ state: taggedBase, currentVersion: '1.2.4' }).targetVersion, '1.2.5');
    assert.equal(rt.resolveReleaseTarget({ state: taggedBase, currentVersion: '1.2.4', requestedVersion: '1.2.4' }).phase, 'current');
    assert.equal(rt.resolveReleaseTarget({ state: taggedBase, currentVersion: '1.2.4', requestedVersion: '1.3.0' }).targetVersion, '1.3.0');
});

test('builder output is reproducible across all 3 OS targets and passes archive verification', () => {
    for (const plat of br.KNOWN_PLATFORMS) {
        const { dir, binPath } = makeInstall('rs-plat-', { platform: plat, useFakeBinary: true });
        const outA = tmpDir('rs-out-a-');
        const outB = tmpDir('rs-out-b-');
        try {
            const a = br.build({
                check: true,
                outputDir: outA,
                root: dir,
                platform: plat,
                binary: binPath,
                generatedAt: '2026-12-01T00:00:00Z',
            });
            const b = br.build({
                check: true,
                outputDir: outB,
                root: dir,
                platform: plat,
                binary: binPath,
                generatedAt: '2026-12-01T00:00:00Z',
            });
            assert.equal(a.report.archiveSha256, b.report.archiveSha256);
            const zip = fs.readFileSync(a.zipPath);
            const v = rv.readCurrentVersion(dir);
            const verified = br.verifyBuiltArchive(zip, v, plat);
            assert.equal(verified.manifest.repository, 'rusinus12-droid/RisuMote');
            assert.equal(verified.manifest.platform, plat);
            for (const sh of br.EXECUTABLE_FILES) {
                assert.equal(verified.modes.get(sh), 0o755);
            }
            if (!plat.startsWith('windows')) {
                assert.equal(verified.modes.get(br.binaryNameForPlatform(plat)), 0o755);
            }
            assert.throws(
                () => br.build({ check: true, outputDir: path.dirname(a.zipPath), root: dir, platform: plat, binary: binPath }),
                /refusing_to_overwrite/
            );
        } finally {
            fs.rmSync(dir, { recursive: true, force: true });
            fs.rmSync(outA, { recursive: true, force: true });
            fs.rmSync(outB, { recursive: true, force: true });
        }
    }
});

test('secrets never ship: git ignores them and the builder refuses leaked values', () => {
    let ignored = null;
    try {
        ignored = execFileSync(
            'git',
            ['check-ignore', '.risumote-token', '.risumote-config.json', '.risustand-token', '.risustand-config.json', '.update/journal.json', 'dist/x.zip', 'risumote.exe.old'],
            { cwd: REPO, encoding: 'utf8' }
        );
    } catch (_) {}
    if (ignored !== null) assert.equal(ignored.trim().split(/\r?\n/).length, 7);

    const { dir, binPath, platform } = makeInstall();
    const out1 = tmpDir('rs-sec-1-');
    const out2 = tmpDir('rs-sec-2-');
    try {
        const token = 'tok_' + 'abcdef0123456789';
        fs.writeFileSync(path.join(dir, '.risumote-token'), token);
        const zip = fs.readFileSync(br.build({ check: true, outputDir: out1, root: dir, platform, binary: binPath }).zipPath);
        assert.ok(!zip.includes(Buffer.from(token)), 'token file is not packaged');
        assert.ok(!br.readZip(zip).some((e) => /^\.(risumote|risustand)-/.test(e.name)));

        fs.appendFileSync(path.join(dir, 'README.md'), `\n${token}\n`);
        assert.throws(
            () => br.build({ check: true, outputDir: out2, root: dir, platform, binary: binPath }),
            /secret_value_in_payload:README\.md/
        );
    } finally {
        fs.rmSync(dir, { recursive: true, force: true });
        fs.rmSync(out1, { recursive: true, force: true });
        fs.rmSync(out2, { recursive: true, force: true });
    }
});

test('prebuilt CI release (if provided) passes archive verification', { skip: !(process.env.RISUMOTE_PREBUILT_RELEASE_DIR || process.env.RISUSTAND_PREBUILT_RELEASE_DIR) }, () => {
    const dir = process.env.RISUMOTE_PREBUILT_RELEASE_DIR || process.env.RISUSTAND_PREBUILT_RELEASE_DIR;
    const plat = br.detectHostPlatform();
    const expectedVer = rv.readCurrentVersion(REPO);
    const zipName = br.expectedAssetName(expectedVer, plat);
    assert.ok(fs.existsSync(path.join(dir, zipName)), `missing ${zipName}`);
    br.verifyBuiltArchive(fs.readFileSync(path.join(dir, zipName)), expectedVer, plat);
});

function getFreePort() {
    return new Promise((resolve, reject) => {
        const srv = net.createServer();
        srv.listen(0, '127.0.0.1', () => {
            const { port } = srv.address();
            srv.close(() => resolve(port));
        });
        srv.on('error', reject);
    });
}

test('extracted release ZIP boots standalone Rust binary relay server', async () => {
    const prebuiltDir = process.env.RISUMOTE_PREBUILT_RELEASE_DIR || process.env.RISUSTAND_PREBUILT_RELEASE_DIR;
    const plat = br.detectHostPlatform();
    const v = rv.readCurrentVersion(REPO);
    let zipBuf;
    if (prebuiltDir) {
        zipBuf = fs.readFileSync(path.join(prebuiltDir, br.expectedAssetName(v, plat)));
    } else {
        const hostBin = findRealHostBinary(REPO);
        assert.ok(hostBin, 'Run `cargo build --release --bin risumote` (or debug build) before release smoke test');
        const outDir = tmpDir('rs-smoke-build-');
        try {
            const built = br.build({ check: true, outputDir: outDir, platform: plat, binary: hostBin });
            zipBuf = fs.readFileSync(built.zipPath);
        } finally {
            fs.rmSync(outDir, { recursive: true, force: true });
        }
    }

    const verified = br.verifyBuiltArchive(zipBuf, v, plat);
    const appDir = tmpDir('rs-smoke-app-');
    let child = null;
    try {
        for (const [rel, data] of verified.files) {
            if (br.META_FILES.includes(rel)) continue;
            const dest = path.join(appDir, rel);
            fs.mkdirSync(path.dirname(dest), { recursive: true });
            fs.writeFileSync(dest, data);
        }
        const binPath = path.join(appDir, br.binaryNameForPlatform(plat));
        if (!plat.startsWith('windows')) fs.chmodSync(binPath, 0o755);

        const port = await getFreePort();
        const smokeToken = 'smoke-test-token-1234';
        child = spawn(binPath, ['serve', '--host', '127.0.0.1', '--port', String(port), '--token', smokeToken, '--root', appDir, '--no-persist'], {
            cwd: appDir,
            stdio: ['ignore', 'pipe', 'pipe'],
        });

        let ready = false;
        for (let i = 0; i < 60; i += 1) {
            if (child.exitCode !== null) break;
            try {
                const res = await fetch(`http://127.0.0.1:${port}/api/update/status`, {
                    headers: { 'X-RisuMote-Token': smokeToken },
                });
                if (res.ok) {
                    const status = await res.json();
                    assert.equal(status.available, true);
                    assert.equal(status.relayVersion, v);
                    ready = true;
                    break;
                }
            } catch (_) {}
            await new Promise((r) => setTimeout(r, 100));
        }
        assert.ok(ready, 'Rust relay binary did not become ready in time');

        const leave = await fetch(`http://127.0.0.1:${port}/api/presets/leave`, {
            headers: { 'X-RisuMote-Token': smokeToken },
        }).then((r) => r.json());
        assert.equal(leave.ok, true);
        assert.equal(leave.filename, 'Leave_RisuAI_Preset.risup');

        const ttsScripts = await fetch(`http://127.0.0.1:${port}/api/tts/scripts`, {
            headers: { 'X-RisuMote-Token': smokeToken },
        }).then((r) => r.json());
        assert.equal(ttsScripts.ok, true);
        assert.ok(Array.isArray(ttsScripts.scripts));

        const pluginsRes = await fetch(`http://127.0.0.1:${port}/api/plugins`, {
            headers: { 'X-RisuMote-Token': smokeToken },
        }).then((r) => r.json());
        assert.equal(pluginsRes.ok, true);
        assert.ok(Array.isArray(pluginsRes.plugins));
    } finally {
        if (child && child.exitCode === null) {
            child.kill();
            await new Promise((r) => child.once('exit', r));
        }
        fs.rmSync(appDir, { recursive: true, force: true });
    }
});

test('manual-release workflow uses Node 24 actions, 3-OS matrix, and RUNNER_TEMP metadata path', () => {
    const wf = fs.readFileSync(path.join(REPO, '.github', 'workflows', 'manual-release.yml'), 'utf8');
    assert.ok(wf.includes('uses: actions/checkout@v7'));
    assert.ok(wf.includes('uses: actions/setup-node@v7'));
    assert.ok(wf.includes('uses: actions/upload-artifact@v7'));
    assert.ok(wf.includes('node-version: 24'));
    assert.ok(!wf.includes('/tmp/risumote-release.json'));
    assert.ok(!wf.includes('/tmp/risustand-release.json'));
    for (const plat of br.KNOWN_PLATFORMS) {
        assert.ok(wf.includes(plat), `missing platform in workflow: ${plat}`);
    }
});
