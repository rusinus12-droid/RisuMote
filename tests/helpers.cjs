'use strict';
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const REPO = path.resolve(__dirname, '..');
const br = require('../tools/build_release.cjs');

function fakeBinaryFor(platform, marker = 'test') {
    let head;
    if (platform.startsWith('windows')) {
        head = Buffer.alloc(64, 0);
        head[0] = 0x4d;
        head[1] = 0x5a;
    } else if (platform.startsWith('linux')) {
        head = Buffer.alloc(32, 0);
        head[0] = 0x7f;
        head[1] = 0x45;
        head[2] = 0x4c;
        head[3] = 0x46;
    } else {
        head = Buffer.alloc(32, 0);
        head.writeUInt32LE(0xfeedfacf, 0);
    }
    return Buffer.concat([head, Buffer.from(marker, 'utf8')]);
}

function findRealHostBinary(root = REPO) {
    const plat = br.detectHostPlatform();
    const binName = br.binaryNameForPlatform(plat);
    const triple = br.TARGET_FOR_PLATFORM[plat];
    const candidates = [
        path.join(root, 'target', 'release', binName),
        triple ? path.join(root, 'target', triple, 'release', binName) : null,
        path.join(root, 'target', 'debug', binName),
        triple ? path.join(root, 'target', triple, 'debug', binName) : null,
    ].filter(Boolean);
    return candidates.find((p) => fs.existsSync(p)) || null;
}

/** Copies the versioned & shippable files into a fresh temp dir (never touches the repo). */
function makeInstall(prefix = 'rs-test-', { platform = br.detectHostPlatform(), useFakeBinary = true } = {}) {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
    const files = [...br.COMMON_ASSETS, ...br.LAUNCHER_FILES, 'Cargo.toml', 'Cargo.lock'];
    for (const rel of files) {
        const src = path.join(REPO, rel);
        if (!fs.existsSync(src)) continue;
        const dest = path.join(dir, rel);
        fs.mkdirSync(path.dirname(dest), { recursive: true });
        fs.copyFileSync(src, dest);
    }
    const binName = br.binaryNameForPlatform(platform);
    const destBin = path.join(dir, binName);
    const realBin = !useFakeBinary ? findRealHostBinary(REPO) : null;
    if (realBin && platform === br.detectHostPlatform()) {
        fs.copyFileSync(realBin, destBin);
    } else {
        fs.writeFileSync(destBin, fakeBinaryFor(platform, '1.3.0'));
    }
    return { dir, binPath: destBin, platform };
}

function tmpDir(prefix = 'rs-out-') {
    return fs.mkdtempSync(path.join(os.tmpdir(), prefix));
}

module.exports = { REPO, fakeBinaryFor, findRealHostBinary, makeInstall, tmpDir };
