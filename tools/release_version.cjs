// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
'use strict';
// Version source of truth: VERSION. A release bumps every declared location with
// exact-count replacements so a drifted file fails loudly instead of shipping stale.

const fs = require('node:fs');
const path = require('node:path');

const SEMVER = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;

const WORKSPACE_CRATES = Object.freeze([
  'risumote-core',
  'risumote-media',
  'risumote-modules',
  'risumote-plugins',
  'risumote-prompt',
  'risumote-router',
  'risumote-server',
  'risumote-updater',
]);

function parseVersion(value, code = 'version_invalid') {
  const text = String(value || '').trim().replace(/^v/i, '');
  const match = text.match(SEMVER);
  if (!match) throw new Error(`${code}:${value}`);
  return { text, parts: match.slice(1).map(Number) };
}

function compareVersions(left, right) {
  const a = parseVersion(left).parts;
  const b = parseVersion(right).parts;
  for (let i = 0; i < 3; i += 1) if (a[i] !== b[i]) return a[i] > b[i] ? 1 : -1;
  return 0;
}

function nextPatchVersion(current) {
  const p = parseVersion(current).parts;
  return `${p[0]}.${p[1]}.${p[2] + 1}`;
}

const esc = (v) => v.replace(/\./g, '\\.');

// Every place that carries the package version, relative to the repo root.
// `pattern(v)` must match exactly `count` times for version v.
const VERSION_LOCATIONS = [
  { file: 'risumote.js', pattern: (v) => new RegExp(`^//@version ${esc(v)}$`, 'gm'), render: (v) => `//@version ${v}`, count: 1 },
  { file: 'risumote.js', pattern: (v) => new RegExp(`^    const RISUMOTE_VERSION = '${esc(v)}';$`, 'gm'), render: (v) => `    const RISUMOTE_VERSION = '${v}';`, count: 1 },
  { file: 'Cargo.toml', pattern: (v) => new RegExp(`^version = "${esc(v)}"$`, 'gm'), render: (v) => `version = "${v}"`, count: 1 },
  { file: 'README.md', pattern: (v) => new RegExp(`^# 📡 RisuMote v${esc(v)} \\(리수모트\\)$`, 'gm'), render: (v) => `# 📡 RisuMote v${v} (리수모트)`, count: 1 },
];

// Files a release commit may touch ("chore(release): vX.Y.Z").
const VERSION_TRANSACTION_FILES = Object.freeze([
  'VERSION',
  'release-policy.json',
  'Cargo.toml',
  'Cargo.lock',
  'risumote.js',
  'README.md',
]);

function readCurrentVersion(root) {
  return parseVersion(fs.readFileSync(path.join(root, 'VERSION'), 'utf8'), 'version_file_invalid').text;
}

function verifyCargoLock(root, version, problems) {
  const lockPath = path.join(root, 'Cargo.lock');
  if (!fs.existsSync(lockPath)) return;
  const src = fs.readFileSync(lockPath, 'utf8');
  for (const crateName of WORKSPACE_CRATES) {
    const re = new RegExp(
      `\\[\\[package\\]\\]\\r?\\nname = "${esc(crateName)}"\\r?\\nversion = "${esc(version)}"`,
      'g'
    );
    const n = [...src.matchAll(re)].length;
    if (n !== 1) {
      problems.push(`Cargo.lock: expected 1 entry for ${crateName} v${version}, found ${n}`);
    }
  }
}

function bumpCargoLock(root, current, target, writeFn) {
  const lockPath = path.join(root, 'Cargo.lock');
  if (!fs.existsSync(lockPath)) return;
  let src = fs.readFileSync(lockPath, 'utf8');
  for (const crateName of WORKSPACE_CRATES) {
    const re = new RegExp(
      `(\\[\\[package\\]\\]\\r?\\nname = "${esc(crateName)}"\\r?\\nversion = ")${esc(current)}(")`,
      'g'
    );
    src = src.replace(re, `$1${target}$2`);
  }
  writeFn('Cargo.lock', src);
}

// Throws unless every declared location carries `version` exactly as expected.
function verifyVersionConsistency(root, version = readCurrentVersion(root)) {
  const problems = [];
  for (const loc of VERSION_LOCATIONS) {
    const src = fs.readFileSync(path.join(root, loc.file), 'utf8');
    const n = [...src.matchAll(loc.pattern(version))].length;
    if (n !== loc.count) problems.push(`${loc.file}: expected ${loc.count} match(es) of ${loc.render(version)}, found ${n}`);
  }
  verifyCargoLock(root, version, problems);
  const policy = JSON.parse(fs.readFileSync(path.join(root, 'release-policy.json'), 'utf8'));
  if (policy.version !== version) problems.push(`release-policy.json: version ${policy.version} != ${version}`);
  if (problems.length) throw new Error(`version_inconsistent:\n  ${problems.join('\n  ')}`);
  return version;
}

function applyReleaseVersion(root, targetVersion) {
  const current = verifyVersionConsistency(root);
  const target = parseVersion(targetVersion).text;
  if (compareVersions(target, current) <= 0) throw new Error(`version_must_increase:${current}->${target}`);
  const changed = new Set();
  const write = (rel, text) => { fs.writeFileSync(path.join(root, rel), text, 'utf8'); changed.add(rel); };

  write('VERSION', `${target}\n`);
  const byFile = new Map();
  for (const loc of VERSION_LOCATIONS) {
    const src = byFile.get(loc.file) ?? fs.readFileSync(path.join(root, loc.file), 'utf8');
    byFile.set(loc.file, src.replace(loc.pattern(current), loc.render(target)));
  }
  for (const [rel, text] of byFile) write(rel, text);
  bumpCargoLock(root, current, target, write);
  const policyPath = path.join(root, 'release-policy.json');
  const policy = JSON.parse(fs.readFileSync(policyPath, 'utf8'));
  policy.version = target;
  write('release-policy.json', `${JSON.stringify(policy, null, 2)}\n`);

  verifyVersionConsistency(root, target);
  return { previousVersion: current, version: target, changedFiles: [...changed].sort() };
}

module.exports = {
  SEMVER, parseVersion, compareVersions, nextPatchVersion,
  WORKSPACE_CRATES, VERSION_LOCATIONS, VERSION_TRANSACTION_FILES,
  readCurrentVersion, verifyVersionConsistency, applyReleaseVersion,
};
