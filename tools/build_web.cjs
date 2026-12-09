#!/usr/bin/env node
// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
'use strict';
/**
 * Assembles the single-file web UI `web/index.html` (embedded by the server via `include_str!`)
 * from the ordered parts listed in `web/src/manifest.json`.
 *
 *   node tools/build_web.cjs          # write web/index.html
 *   node tools/build_web.cjs --check  # verify web/index.html is up to date (exit 1 if stale)
 *
 * `.js` parts start with the LIBRA license header, which is stripped during assembly.
 * The combined inline `<script>` is syntax-checked (compile only) with placeholder tokens
 * (`__RS_*__`) substituted by inert JSON literals.
 */

const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const ROOT = path.resolve(__dirname, '..');
const SRC_DIR = path.join(ROOT, 'web', 'src');
const MANIFEST = path.join(SRC_DIR, 'manifest.json');
const LICENSE_LINES = 3;
const LICENSE_FIRST_LINE = '// Copyright (c) 2026 rusinus12-droid';

function readManifest(manifestPath = MANIFEST) {
    const m = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
    if (!m || typeof m.output !== 'string' || !Array.isArray(m.parts) || m.parts.length === 0) {
        throw new Error('invalid_web_manifest');
    }
    return m;
}

function readPart(rel, srcDir = SRC_DIR) {
    const text = fs.readFileSync(path.join(srcDir, rel), 'utf8').replace(/\r\n/g, '\n');
    if (!rel.endsWith('.js')) return text;
    if (!text.endsWith('\n')) throw new Error(`part_missing_trailing_newline:${rel}`);
    const lines = text.split('\n');
    if (!lines[0].startsWith(LICENSE_FIRST_LINE)) throw new Error(`missing_license_header:${rel}`);
    return lines.slice(LICENSE_LINES).join('\n');
}

function checkInlineScriptSyntax(html) {
    const open = html.indexOf('\n<script>\n');
    const close = html.lastIndexOf('\n</script>\n');
    if (open < 0 || close < open) throw new Error('inline_script_not_found');
    const js = html.slice(open + '\n<script>\n'.length, close).replace(/__RS_[A-Z0-9_]+__/g, 'null');
    new vm.Script(js, { filename: 'web/index.html#script' });
}

function assemble({ srcDir = SRC_DIR, manifest = readManifest() } = {}) {
    const html = manifest.parts.map((rel) => readPart(rel, srcDir)).join('');
    checkInlineScriptSyntax(html);
    return html;
}

function main(argv = process.argv.slice(2)) {
    const manifest = readManifest();
    const output = path.join(ROOT, manifest.output);
    const built = assemble({ manifest });
    const current = fs.existsSync(output) ? fs.readFileSync(output, 'utf8').replace(/\r\n/g, '\n') : null;
    if (argv.includes('--check')) {
        if (current !== built) {
            console.error(`[build_web] ${manifest.output} is stale. Run: node tools/build_web.cjs`);
            process.exit(1);
        }
        console.log(`[build_web] OK (${manifest.parts.length} parts, ${built.length} chars)`);
        return;
    }
    if (current === built) {
        console.log(`[build_web] ${manifest.output} already up to date`);
        return;
    }
    fs.writeFileSync(output, built, 'utf8');
    console.log(`[build_web] wrote ${manifest.output} (${manifest.parts.length} parts)`);
}

if (require.main === module) main();

module.exports = { assemble, readManifest };
