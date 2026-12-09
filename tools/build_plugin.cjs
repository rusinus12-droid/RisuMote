#!/usr/bin/env node
// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
'use strict';
/**
 * Assembles the RisuAI plugin bundle `risumote.js` from `plugin/src/NN_*.js` parts.
 *
 *   node tools/build_plugin.cjs          # write risumote.js
 *   node tools/build_plugin.cjs --check  # verify risumote.js is up to date (exit 1 if stale)
 *
 * Parts are concatenated in filename order. Every part after the first starts with the
 * LIBRA license header, which is stripped during assembly (the bundle carries it once).
 * The `//@version` header and `RISUMOTE_VERSION` constant are stamped from `VERSION`.
 */

const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const ROOT = path.resolve(__dirname, '..');
const SRC_DIR = path.join(ROOT, 'plugin', 'src');
const OUTPUT = path.join(ROOT, 'risumote.js');
const LICENSE_LINES = 3;
const LICENSE_FIRST_LINE = '// Copyright (c) 2026 rusinus12-droid';
const VERSION_HEADER_RE = /^\/\/@version .*$/m;
const VERSION_CONST_RE = /^    const RISUMOTE_VERSION = '[^']*';$/m;

function readVersion(root = ROOT) {
    const v = fs.readFileSync(path.join(root, 'VERSION'), 'utf8').trim();
    if (!/^\d+\.\d+\.\d+$/.test(v)) throw new Error(`invalid_version:${v}`);
    return v;
}

function listParts(srcDir = SRC_DIR) {
    return fs.readdirSync(srcDir)
        .filter((f) => /^\d{2}_[\w-]+\.js$/.test(f))
        .sort();
}

function stripLicense(text, file) {
    const lines = text.split('\n');
    if (!lines[0].startsWith(LICENSE_FIRST_LINE)) throw new Error(`missing_license_header:${file}`);
    return lines.slice(LICENSE_LINES).join('\n');
}

function assemble({ srcDir = SRC_DIR, version = readVersion() } = {}) {
    const parts = listParts(srcDir);
    if (parts.length === 0) throw new Error('no_plugin_parts');
    let out = '';
    parts.forEach((file, idx) => {
        const text = fs.readFileSync(path.join(srcDir, file), 'utf8').replace(/\r\n/g, '\n');
        if (!text.endsWith('\n')) throw new Error(`part_missing_trailing_newline:${file}`);
        out += idx === 0 ? text : stripLicense(text, file);
    });
    if (!VERSION_HEADER_RE.test(out)) throw new Error('missing_version_header');
    if (!VERSION_CONST_RE.test(out)) throw new Error('missing_version_const');
    out = out
        .replace(VERSION_HEADER_RE, `//@version ${version}`)
        .replace(VERSION_CONST_RE, `    const RISUMOTE_VERSION = '${version}';`);
    // Syntax check (compile only; never executed).
    new vm.Script(out, { filename: 'risumote.js' });
    return out;
}

function main(argv = process.argv.slice(2)) {
    const check = argv.includes('--check');
    const built = assemble();
    const current = fs.existsSync(OUTPUT) ? fs.readFileSync(OUTPUT, 'utf8').replace(/\r\n/g, '\n') : null;
    if (check) {
        if (current !== built) {
            console.error('[build_plugin] risumote.js is stale. Run: node tools/build_plugin.cjs');
            process.exit(1);
        }
        console.log(`[build_plugin] OK (${listParts().length} parts, ${built.length} chars)`);
        return;
    }
    if (current === built) {
        console.log('[build_plugin] risumote.js already up to date');
        return;
    }
    fs.writeFileSync(OUTPUT, built, 'utf8');
    console.log(`[build_plugin] wrote risumote.js (${listParts().length} parts)`);
}

if (require.main === module) main();

module.exports = { assemble, listParts, readVersion };
