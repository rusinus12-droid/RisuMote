'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const { REPO, makeInstall, tmpDir } = require('./helpers.cjs');
const rv = require('../tools/release_version.cjs');
const rt = require('../tools/release_transaction.cjs');
const { build, assertPayloadDependencies, UPDATE_URL } = require('../tools/build_release.cjs');
const updater = require('../risustand-updater.cjs');

test('repo version is consistent across every declared location', () => {
    rv.verifyVersionConsistency(REPO);
});

test('plugin header: exact update URL, version within the first 512 bytes, constant in sync', () => {
    const src = fs.readFileSync(path.join(REPO, 'risustand.js'), 'utf8');
    assert.deepEqual(src.match(/^\/\/@update-url\b[^\r\n]*$/gm), [`//@update-url ${UPDATE_URL}`]);
    const at = src.indexOf('//@version');
    assert.ok(Buffer.byteLength(src.slice(0, at)) < 400);
    const version = src.match(/^\/\/@version (\S+)$/m)[1];
    assert.equal(src.match(/const RISUSTAND_VERSION = '([^']+)';/)[1], version);
});

test('applyReleaseVersion bumps every location and refuses non-increasing versions', () => {
    const dir = makeInstall();
    const cur = rv.readCurrentVersion(dir);
    const next = rv.nextPatchVersion(cur);
    const r = rv.applyReleaseVersion(dir, next);
    assert.equal(r.version, next);
    assert.deepEqual(r.changedFiles, [...rv.VERSION_TRANSACTION_FILES].sort());
    rv.verifyVersionConsistency(dir, next);
    assert.throws(() => rv.applyReleaseVersion(dir, next), /version_must_increase/);
    assert.throws(() => rv.applyReleaseVersion(dir, cur), /version_must_increase/);
});

test('version drift is detected', () => {
    const dir = makeInstall();
    const f = path.join(dir, 'risustand-relay-server.js');
    fs.writeFileSync(f, fs.readFileSync(f, 'utf8').replace(/const RELAY_VERSION = '[^']+';/, "const RELAY_VERSION = '0.0.1';"));
    assert.throws(() => rv.verifyVersionConsistency(dir), /RELAY_VERSION/);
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

test('builder output is reproducible and accepted by the shipped updater', () => {
    const src = makeInstall();
    const a = build({ check: true, outputDir: tmpDir(), root: src, generatedAt: '2026-11-26T00:00:00Z' });
    const b = build({ check: true, outputDir: tmpDir(), root: src, generatedAt: '2026-11-26T00:00:00Z' });
    assert.equal(a.report.archiveSha256, b.report.archiveSha256);
    const zip = fs.readFileSync(a.zipPath);
    const v = rv.readCurrentVersion(src);
    const verified = updater.verifyReleaseArchive(zip, { expectedVersion: v });
    assert.equal(verified.manifest.repository, 'rusinus12-droid/RisuStand');
    for (const sh of updater.EXECUTABLE_FILES) {
        assert.equal(verified.modes.get(sh), 0o755);
    }
    assert.throws(() => build({ check: true, outputDir: path.dirname(a.zipPath), root: src }), /refusing_to_overwrite/);
});

test('secrets never ship: git ignores them and the builder refuses leaked values', () => {
    const { execFileSync } = require('node:child_process');
    let ignored = null;
    try {
        ignored = execFileSync('git', ['check-ignore', '.risustand-token', '.risustand-config.json', '.update/journal.json', 'dist/x.zip'], { cwd: REPO, encoding: 'utf8' });
    } catch (_) {}
    if (ignored !== null) assert.equal(ignored.trim().split(/\r?\n/).length, 4);

    const src = makeInstall();
    const token = 'tok_' + 'abcdef0123456789';
    fs.writeFileSync(path.join(src, '.risustand-token'), token);
    const zip = fs.readFileSync(build({ check: true, outputDir: tmpDir(), root: src }).zipPath);
    assert.ok(!zip.includes(Buffer.from(token)), 'token file is not packaged');
    assert.ok(!updater.readZip(zip).some((e) => /\.risustand-/.test(e.name)));

    fs.appendFileSync(path.join(src, 'README.md'), `\n${token}\n`);
    assert.throws(() => build({ check: true, outputDir: tmpDir(), root: src }), /secret_value_in_payload:README\.md/);
});

test('prebuilt CI release (if provided) passes updater verification', { skip: !process.env.RISUSTAND_PREBUILT_RELEASE_DIR }, () => {
    const dir = process.env.RISUSTAND_PREBUILT_RELEASE_DIR;
    const zipName = fs.readdirSync(dir).find((n) => updater.parseAssetVersion(n));
    const v = updater.parseAssetVersion(zipName);
    assert.equal(v, rv.readCurrentVersion(REPO));
    updater.verifyReleaseArchive(fs.readFileSync(path.join(dir, zipName)), { expectedVersion: v });
});

test('assertPayloadDependencies rejects missing relative require targets', () => {
    assert.doesNotThrow(() => {
        assertPayloadDependencies([
            { rel: 'a.js', data: Buffer.from("require('./b.cjs');\n") },
            { rel: 'b.cjs', data: Buffer.from('module.exports = {};\n') },
        ]);
    });
    assert.throws(
        () => assertPayloadDependencies([{ rel: 'a.js', data: Buffer.from("require('./missing.cjs');\n") }]),
        /payload_missing_dependency:a\.js->\.\/missing\.cjs/
    );
});

test('extracted release ZIP boots standalone relay server, Leave preset, and Lua WASM engine', async () => {
    const { spawnSync } = require('node:child_process');
    const prebuiltDir = process.env.RISUSTAND_PREBUILT_RELEASE_DIR;
    let zipBuf;
    let v;
    if (prebuiltDir) {
        const zipName = fs.readdirSync(prebuiltDir).find((n) => updater.parseAssetVersion(n));
        v = updater.parseAssetVersion(zipName);
        zipBuf = fs.readFileSync(path.join(prebuiltDir, zipName));
    } else {
        const outDir = tmpDir('rs-smoke-build-');
        const built = build({ check: true, outputDir: outDir });
        v = built.report.packageVersion;
        zipBuf = fs.readFileSync(built.zipPath);
        fs.rmSync(outDir, { recursive: true, force: true });
    }
    const verified = updater.verifyReleaseArchive(zipBuf, { expectedVersion: v });
    const appDir = tmpDir('rs-smoke-app-');
    try {
        for (const [rel, data] of verified.files) {
            if (updater.META_FILES.includes(rel)) continue;
            const dest = path.join(appDir, rel);
            fs.mkdirSync(path.dirname(dest), { recursive: true });
            fs.writeFileSync(dest, data);
        }
        const smokeScript = [
            "const relay = require('./risustand-relay-server.js');",
            "const mod = require('./risustand-module-adapter.cjs');",
            "const plug = require('./risustand-plugin-adapter.cjs');",
            "const tts = require('./risustand-tts-provider.cjs');",
            "const img = require('./risustand-image-provider.cjs');",
            "const admin = require('./risustand-admin.cjs');",
            "if (typeof plug.createPluginAdapter !== 'function' || typeof tts.createTtsProvider !== 'function' || typeof tts.normalizeVoiceProfiles !== 'function' || typeof img.createImageProvider !== 'function' || typeof admin.rotateToken !== 'function') throw new Error('missing_runtime_exports');",
            "if (typeof relay.restoreSlidingStrippedAssistantTags !== 'function' || typeof relay.normalizePostChatBotInjections !== 'function' || typeof relay.pruneStaleArayaPendingHooks !== 'function') throw new Error('missing_prompt_cache_exports');",
            "(async () => {",
            "  const srv = relay.createRelayServer({ token: 'smoke-test-token-1234' });",
            "  await new Promise((r) => srv.listen(0, '127.0.0.1', r));",
            "  const port = srv.address().port;",
            "  const status = await fetch('http://127.0.0.1:' + port + '/api/update/status', {",
            "    headers: { 'X-RisuStand-Token': 'smoke-test-token-1234' },",
            "  }).then((r) => r.json());",
            `  if (!status || status.available !== true || status.relayVersion !== ${JSON.stringify(v)}) throw new Error('update_status_invalid');`,
            "  const leave = await fetch('http://127.0.0.1:' + port + '/api/presets/leave', {",
            "    headers: { 'X-RisuStand-Token': 'smoke-test-token-1234' },",
            "  }).then((r) => r.json());",
            "  if (!leave || leave.ok !== true || leave.filename !== 'Leave_RisuAI_Preset.risup') throw new Error('leave_preset_unavailable');",
            "  const ttsScripts = await fetch('http://127.0.0.1:' + port + '/api/tts/scripts', {",
            "    headers: { 'X-RisuStand-Token': 'smoke-test-token-1234' },",
            "  }).then((r) => r.json());",
            "  if (!ttsScripts || ttsScripts.ok !== true || !Array.isArray(ttsScripts.scripts)) throw new Error('tts_scripts_unavailable');",
            "  const ma = mod.createModuleAdapter({ hostRpc: null });",
            "  await ma.prepareTurn({ charIndex: 0, chatIndex: 0, charObj: { name: 'Bot', triggerscript: [{ effect: [{ type: 'triggerlua', code: 'function onStart() return true end' }] }] }, chatObj: { message: [] } });",
            "  await ma.runTriggerMode('start');",
            "  ma.dispose();",
            "  await new Promise((r) => srv.close(r));",
            "})().catch((e) => { console.error(e); process.exit(1); });",
        ].join('\n');
        const res = spawnSync(process.execPath, ['-e', smokeScript], { cwd: appDir, encoding: 'utf8', timeout: 30000 });
        assert.equal(res.status, 0, res.stderr || res.stdout);
    } finally {
        fs.rmSync(appDir, { recursive: true, force: true });
    }
});

test('manual-release workflow uses Node 24 actions and RUNNER_TEMP metadata path', () => {
    const wf = fs.readFileSync(path.join(REPO, '.github', 'workflows', 'manual-release.yml'), 'utf8');
    assert.ok(wf.includes('uses: actions/checkout@v7'));
    assert.ok(wf.includes('uses: actions/setup-node@v7'));
    assert.ok(wf.includes('uses: actions/upload-artifact@v7'));
    assert.ok(wf.includes('node-version: 24'));
    assert.ok(!wf.includes('/tmp/risustand-release.json'));
});
