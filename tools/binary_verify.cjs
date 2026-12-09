// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
'use strict';
/** Native executable header checks (PE / ELF / Mach-O magic + target architecture). */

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

module.exports = { verifyBinaryMagic };
