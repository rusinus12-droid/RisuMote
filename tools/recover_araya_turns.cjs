#!/usr/bin/env node
'use strict';
/**
 * RisuStand ARAYA Dormant Tail Turn Recovery CLI
 *
 * Usage:
 *   node tools/recover_araya_turns.cjs --list
 *   node tools/recover_araya_turns.cjs --chat-key 0cd810275aa2 --export .risustand-hyeyeon-recovered-turns.json
 *   node tools/recover_araya_turns.cjs --chat-key 0cd810275aa2 --apply [--char-index N] [--chat-index M] [--dry-run]
 */

const fs = require('node:fs');
const path = require('node:path');
const http = require('node:http');
const crypto = require('node:crypto');

const ROOT = path.resolve(__dirname, '..');
const {
    loadSavedPort,
    extractArayaRecoverableChats,
    hashChatMsgDigest,
    computeUATurnStats,
} = require('../risustand-relay-server.js');

function parseArgs(argv) {
    const out = {
        list: false,
        apply: false,
        dryRun: false,
        chatKey: '',
        exportPath: '',
        charIndex: -1,
        chatIndex: -1,
        storagePath: path.join(ROOT, '.risustand-plugin-storage.json'),
        port: null,
        token: '',
    };
    for (let i = 0; i < argv.length; i += 1) {
        const a = argv[i];
        if (a === '--list') out.list = true;
        else if (a === '--apply') out.apply = true;
        else if (a === '--dry-run') out.dryRun = true;
        else if (a === '--chat-key' && argv[i + 1]) out.chatKey = String(argv[++i]);
        else if (a === '--export' && argv[i + 1]) out.exportPath = String(argv[++i]);
        else if (a === '--char-index' && argv[i + 1]) out.charIndex = Number(argv[++i]);
        else if (a === '--chat-index' && argv[i + 1]) out.chatIndex = Number(argv[++i]);
        else if (a === '--storage' && argv[i + 1]) out.storagePath = path.resolve(argv[++i]);
        else if (a === '--port' && argv[i + 1]) out.port = Number(argv[++i]);
        else if (a === '--token' && argv[i + 1]) out.token = String(argv[++i]);
    }
    return out;
}

function readToken(rootDir) {
    const tokPath = path.join(rootDir, '.risustand-token');
    if (!fs.existsSync(tokPath)) return '';
    return fs.readFileSync(tokPath, 'utf8').trim();
}

function requestJson(port, { method = 'GET', reqPath = '/', token = '', body = null } = {}) {
    return new Promise((resolve, reject) => {
        const headers = { 'X-RisuStand-Token': token };
        let payload = null;
        if (body !== null) {
            payload = JSON.stringify(body);
            headers['Content-Type'] = 'application/json';
            headers['Content-Length'] = Buffer.byteLength(payload);
        }
        const req = http.request({ host: '127.0.0.1', port, method, path: reqPath, headers, timeout: 10000 }, (res) => {
            const chunks = [];
            res.on('data', (c) => chunks.push(c));
            res.on('end', () => {
                const text = Buffer.concat(chunks).toString('utf8');
                let json = null;
                try { json = JSON.parse(text); } catch (_) {}
                resolve({ status: res.statusCode, text, json });
            });
        });
        req.on('timeout', () => { req.destroy(new Error('HTTP request timeout')); });
        req.on('error', reject);
        if (payload !== null) req.write(payload);
        req.end();
    });
}

async function main() {
    const args = parseArgs(process.argv.slice(2));
    const list = extractArayaRecoverableChats(args.storagePath);

    if (args.list || (!args.chatKey && !args.exportPath && !args.apply)) {
        if (!list.length) {
            console.log('복구 가능한 ARAYA 유실 턴(dormant tail)이 없습니다.');
            return;
        }
        console.log(`복구 가능한 ARAYA 채팅 ${list.length}개:`);
        for (const item of list) {
            const firstTs = item.turns[0] && item.turns[0].createdAt ? new Date(item.turns[0].createdAt).toLocaleString() : '-';
            const lastTs = item.turns[item.turns.length - 1] && item.turns[item.turns.length - 1].createdAt
                ? new Date(item.turns[item.turns.length - 1].createdAt).toLocaleString()
                : '-';
            console.log(`- [${item.arayaChatKey}] ${item.label}`);
            console.log(`  active: ${item.activeCount}턴 (max turnIdx=${item.maxActiveTurnIdx}), 복구 가능: ${item.recoverableTurnCount}턴 (turnIdx ${item.firstRecoverableTurnIdx}..${item.lastRecoverableTurnIdx})`);
            console.log(`  기간: ${firstTs} ~ ${lastTs}`);
        }
        if (!args.chatKey) return;
    }

    const target = list.find((x) => x.arayaChatKey === args.chatKey);
    if (!target) {
        console.error(`오류: chatKey '${args.chatKey}' 에 해당하는 복구 가능 ARAYA 데이터를 찾지 못했습니다.`);
        process.exit(1);
    }

    if (args.exportPath) {
        const outPath = path.resolve(args.exportPath);
        const exportObj = {
            exportedAt: new Date().toISOString(),
            arayaChatKey: target.arayaChatKey,
            label: target.label,
            baseCharName: target.baseCharName,
            activeCount: target.activeCount,
            maxActiveTurnIdx: target.maxActiveTurnIdx,
            firstRecoverableTurnIdx: target.firstRecoverableTurnIdx,
            lastRecoverableTurnIdx: target.lastRecoverableTurnIdx,
            recoverableTurnCount: target.recoverableTurnCount,
            turns: target.turns,
        };
        fs.writeFileSync(outPath, JSON.stringify(exportObj, null, 2), 'utf8');
        console.log(`백업 내보내기 완료: ${outPath} (${target.recoverableTurnCount}턴)`);
    }

    if (!args.apply) return;

    const port = args.port || loadSavedPort(ROOT);
    const token = args.token || readToken(ROOT);
    if (!token) {
        console.error('오류: .risustand-token 을 찾지 못했습니다.');
        process.exit(1);
    }

    let stRes;
    try {
        stRes = await requestJson(port, { method: 'GET', reqPath: '/api/state', token });
    } catch (err) {
        console.error(`중계 서버(http://127.0.0.1:${port})에 연결할 수 없습니다: ${err.message}`);
        console.error('중계 서버와 PC RisuAI가 실행 중인 상태에서 다시 시도하거나, 웹 UI에서 [ARAYA 유실 턴 복구] 버튼을 눌러 주세요.');
        process.exit(2);
    }
    if (stRes.status !== 200 || !stRes.json) {
        console.error(`중계 서버 상태 조회 실패 (HTTP ${stRes.status}): ${stRes.text}`);
        process.exit(2);
    }
    const st = stRes.json;
    if (!st.pcConnected) {
        console.error('PC RisuAI 브릿지가 현재 연결되어 있지 않습니다. PC RisuAI가 켜져 있는지 확인한 뒤 다시 시도해 주세요.');
        process.exit(2);
    }

    const chars = (st.catalog && Array.isArray(st.catalog.characters)) ? st.catalog.characters : [];
    let charIndex = Number.isInteger(args.charIndex) && args.charIndex >= 0 ? args.charIndex : -1;
    let chatIndex = Number.isInteger(args.chatIndex) && args.chatIndex >= 0 ? args.chatIndex : -1;
    let matchedChar = null;
    if (charIndex >= 0) {
        matchedChar = chars.find((c) => c && Number(c.index) === charIndex) || null;
    } else {
        const base = String(target.baseCharName || '').toLowerCase();
        matchedChar = chars.find((c) => c && String(c.name || '').trim().toLowerCase() === base)
            || chars.find((c) => c && base && String(c.name || '').trim().toLowerCase().includes(base))
            || null;
        if (matchedChar) charIndex = Number(matchedChar.index);
    }
    if (charIndex < 0) {
        console.error(`대상 캐릭터 '${target.baseCharName}' 를 카탈로그에서 찾지 못했습니다.`);
        process.exit(1);
    }
    if (chatIndex < 0) {
        const chats = (matchedChar && Array.isArray(matchedChar.chats)) ? matchedChar.chats : [];
        const hitChat = chats.find((ch) => ch && Number(ch.turnCount) === Number(target.activeCount))
            || chats[matchedChar && typeof matchedChar.chatPage === 'number' ? matchedChar.chatPage : 0]
            || chats[0];
        chatIndex = hitChat ? Number(hitChat.index) : 0;
    }

    // Try new relay endpoint first
    const recRes = await requestJson(port, {
        method: 'POST',
        reqPath: '/api/chat-journal/recover-araya',
        token,
        body: {
            arayaChatKey: target.arayaChatKey,
            charIndex,
            chatIndex,
            dryRun: args.dryRun,
        },
    });
    if (recRes.status !== 404) {
        if (recRes.status !== 200 || !recRes.json || !recRes.json.ok) {
            console.error(`복구 요청 실패 (HTTP ${recRes.status}): ${recRes.text}`);
            process.exit(1);
        }
        console.log(JSON.stringify(recRes.json, null, 2));
        return;
    }

    // Fallback for older running relay server (before server restart): select target, inspect snapshot, append_messages
    console.log(`구버전 중계 서버 감지(v${st.relayVersion || '?'}) — select_target + append_messages 안전 경로로 진행합니다.`);
    await requestJson(port, {
        method: 'POST',
        reqPath: '/api/command',
        token,
        body: { type: 'select_target', payload: { charIndex, chatIndex } },
    });

    let snap = null;
    for (let attempt = 0; attempt < 20; attempt += 1) {
        await new Promise((r) => setTimeout(r, 250));
        const pollRes = await requestJson(port, { method: 'GET', reqPath: '/api/state', token });
        if (pollRes.json && pollRes.json.snapshot && Number(pollRes.json.snapshot.charIndex) === charIndex && Number(pollRes.json.snapshot.chatIndex) === chatIndex) {
            snap = pollRes.json.snapshot;
            break;
        }
    }
    if (!snap) {
        console.error('대상 채팅방 스냅샷 동기화 대기 시간 초과.');
        process.exit(1);
    }

    const snapMsgs = Array.isArray(snap.messages) ? snap.messages : [];
    const existingIds = new Set(snapMsgs.map((m) => String((m && m.chatId) || '')).filter(Boolean));
    const existingDigests = new Set(snapMsgs.map((m) => hashChatMsgDigest(m && m.role, m && (m.raw ?? m.text ?? ''))));
    const missingTurns = [];
    for (const t of target.turns) {
        const uId = (t.msgChatIds && t.msgChatIds[0]) ? String(t.msgChatIds[0]) : '';
        const aId = (t.msgChatIds && t.msgChatIds[1]) ? String(t.msgChatIds[1]) : '';
        const uDigest = t.rawU ? hashChatMsgDigest('user', t.rawU) : '';
        const aDigest = t.rawA ? hashChatMsgDigest('char', t.rawA) : '';
        const idDup = (uId && existingIds.has(uId)) || (aId && existingIds.has(aId));
        const digestDup = (uDigest && existingDigests.has(uDigest)) && (aDigest && existingDigests.has(aDigest));
        if (idDup || digestDup) continue;
        missingTurns.push(t);
    }

    const summary = {
        charIndex,
        chatIndex,
        charName: snap.charName,
        chatName: snap.chatName,
        isPcActive: Boolean(snap.isPcActive),
        currentTotalMessages: snap.totalMessages,
        currentTotalTurns: snap.totalTurns,
        appendTurnsCount: missingTurns.length,
        firstTurnIdx: missingTurns.length ? missingTurns[0].turnIdx : null,
        lastTurnIdx: missingTurns.length ? missingTurns[missingTurns.length - 1].turnIdx : null,
    };

    if (args.dryRun) {
        console.log('DRY RUN:', JSON.stringify(summary, null, 2));
        return;
    }

    if (!missingTurns.length) {
        console.log('이미 모든 복구 대상 턴이 채팅에 존재합니다. 추가 작업 없음.');
        return;
    }

    const messagesToAppend = [];
    for (const t of missingTurns) {
        if (t.rawU) {
            messagesToAppend.push({
                role: 'user',
                data: String(t.rawU),
                chatId: (t.msgChatIds && t.msgChatIds[0]) ? String(t.msgChatIds[0]) : crypto.randomUUID(),
            });
        }
        if (t.rawA) {
            messagesToAppend.push({
                role: 'char',
                data: String(t.rawA),
                chatId: (t.msgChatIds && t.msgChatIds[1]) ? String(t.msgChatIds[1]) : crypto.randomUUID(),
            });
        }
    }

    const cmdRes = await requestJson(port, {
        method: 'POST',
        reqPath: '/api/command',
        token,
        body: {
            type: 'append_messages',
            payload: { charIndex, chatIndex, messages: messagesToAppend },
        },
    });
    if (cmdRes.status !== 200 || !cmdRes.json || !cmdRes.json.ok) {
        console.error(`append_messages 전송 실패 (HTTP ${cmdRes.status}): ${cmdRes.text}`);
        process.exit(1);
    }

    let verifiedTotal = null;
    for (let attempt = 0; attempt < 20; attempt += 1) {
        await new Promise((r) => setTimeout(r, 300));
        const pollRes = await requestJson(port, { method: 'GET', reqPath: '/api/state', token });
        if (pollRes.json && pollRes.json.snapshot && Number(pollRes.json.snapshot.totalMessages) >= Number(snap.totalMessages || 0) + messagesToAppend.length) {
            verifiedTotal = pollRes.json.snapshot.totalMessages;
            break;
        }
    }
    console.log(JSON.stringify({
        ok: true,
        ...summary,
        appendedMessages: messagesToAppend.length,
        verifiedTotalMessages: verifiedTotal,
        needsPcOpen: !snap.isPcActive,
    }, null, 2));
    if (!snap.isPcActive) {
        console.log('⚠️ 현재 PC RisuAI에서 해당 봇이 열려 있지 않습니다. database.bin 영구 반영을 위해 PC RisuAI에서 혜연봇을 1회 열어 주세요!');
    }
}

main().catch((e) => {
    console.error(e && e.stack ? e.stack : String(e));
    process.exit(1);
});
