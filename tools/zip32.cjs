// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
'use strict';
/** Minimal deterministic ZIP32 writer/reader (UTF-8 names, deflate) used by the release builder. */

const zlib = require('node:zlib');

const SIG_LOCAL_FILE_HEADER = 0x04034b50;
const SIG_CENTRAL_DIRECTORY = 0x02014b50;
const SIG_END_OF_CENTRAL_DIRECTORY = 0x06054b50;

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
        lh.writeUInt32LE(SIG_LOCAL_FILE_HEADER, 0);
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
        ch.writeUInt32LE(SIG_CENTRAL_DIRECTORY, 0);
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
    eocd.writeUInt32LE(SIG_END_OF_CENTRAL_DIRECTORY, 0);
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
        if (buf.readUInt32LE(i) === SIG_END_OF_CENTRAL_DIRECTORY) { eocd = i; break; }
    }
    if (eocd < 0) throw new Error('zip_invalid_eocd');
    const count = buf.readUInt16LE(eocd + 10);
    const cdSize = buf.readUInt32LE(eocd + 12);
    const cdOffset = buf.readUInt32LE(eocd + 16);
    if (cdOffset + cdSize > eocd) throw new Error('zip_invalid_cd');
    const entries = [];
    let p = cdOffset;
    for (let i = 0; i < count; i += 1) {
        if (buf.readUInt32LE(p) !== SIG_CENTRAL_DIRECTORY) throw new Error('zip_invalid_entry');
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

module.exports = { crc32, dosDateTime, writeZip, readZip };
