'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const http = require('node:http');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const relay = require('../risustand-relay-server.js');
const { REPO } = require('./helpers.cjs');

function requestHttp(port, { method = 'GET', path: reqPath = '/', headers = {}, body = null } = {}) {
    return new Promise((resolve, reject) => {
        const req = http.request({ host: '127.0.0.1', port, method, path: reqPath, headers }, (res) => {
            const chunks = [];
            res.on('data', (c) => chunks.push(c));
            res.on('end', () => resolve({
                status: res.statusCode,
                headers: res.headers,
                body: Buffer.concat(chunks).toString('utf8'),
            }));
        });
        req.on('error', reject);
        if (body !== null) req.write(body);
        req.end();
    });
}

test('helper unit checks: parseOptionalNumber, applyPromptOverride, normalizeTurnMessages, safeTokenEqual', () => {
    assert.equal(relay.parseOptionalNumber(0), 0);
    assert.equal(relay.parseOptionalNumber('0'), 0);
    assert.equal(relay.parseOptionalNumber(''), undefined);
    assert.equal(relay.parseOptionalNumber(null), undefined);
    assert.equal(relay.parseOptionalNumber('abc'), undefined);

    const msgs = [
        { role: 'system', content: 'Base' },
        { role: 'user', content: 'Hi' },
    ];
    assert.equal(relay.applyPromptOverride(msgs, { overrideMode: 'append', systemOverride: 'Extra' })[0].content, 'Base\n\nExtra');
    assert.deepEqual(relay.applyPromptOverride(msgs, { overrideMode: 'replace', systemOverride: 'Only' }), [
        { role: 'system', content: 'Only' },
        { role: 'user', content: 'Hi' },
    ]);

    const normAnthropic = relay.normalizeTurnMessages([
        { role: 'system', content: 'Sys' },
        { role: 'assistant', content: 'First' },
        { role: 'assistant', content: 'Second' },
        { role: 'user', content: 'U1' },
        { role: 'user', content: 'U2' },
    ], { assistantRole: 'assistant', ensureUserFirst: true });
    assert.deepEqual(normAnthropic.sysParts, ['Sys']);
    assert.deepEqual(normAnthropic.turns, [
        { role: 'user', text: '[Start]' },
        { role: 'assistant', text: 'First\n\nSecond' },
        { role: 'user', text: 'U1\n\nU2' },
    ]);

    const normGemini = relay.normalizeTurnMessages([
        { role: 'assistant', content: 'A1' },
        { role: 'assistant', content: 'A2' },
    ], { assistantRole: 'model', ensureUserFirst: false });
    assert.deepEqual(normGemini.turns, [{ role: 'model', text: 'A1\n\nA2' }]);

    assert.equal(relay.safeTokenEqual('abc123', 'abc123'), true);
    assert.equal(relay.safeTokenEqual('abc123', 'abc124'), false);
    assert.equal(relay.safeTokenEqual('', ''), false);

    assert.equal(relay.isLoopbackAddress('127.0.0.1'), true);
    assert.equal(relay.isLoopbackAddress('::1'), true);
    assert.equal(relay.isLoopbackAddress('::ffff:127.0.0.1'), true);
    assert.equal(relay.isLoopbackAddress('100.64.0.5'), false);

    assert.equal(relay.isTrustedOrigin('http://localhost:8787', 'localhost:8787'), true);
    assert.equal(relay.isTrustedOrigin('http://100.64.0.5:8787', '100.64.0.5:8787'), true);
    assert.equal(relay.isTrustedOrigin('https://evil.example', '100.64.0.5:8787'), false);

    const san = relay.sanitizeConfigForClient();
    assert.equal(Array.isArray(san.profiles), true);
    assert.equal(san.translator.apiKey, undefined);
});

test('relay server auth: headers accepted, ?token= query param rejected, rate limit triggers 429', async () => {
    const server = relay.createRelayServer({ token: 'secret-test-token' });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        const noAuth = await requestHttp(port, { path: '/api/state' });
        assert.equal(noAuth.status, 401);

        const queryTok = await requestHttp(port, { path: '/api/state?token=secret-test-token' });
        assert.equal(queryTok.status, 401);

        const headerTok = await requestHttp(port, {
            path: '/api/state',
            headers: { 'X-RisuStand-Token': 'secret-test-token' },
        });
        assert.equal(headerTok.status, 200);

        const bearerTok = await requestHttp(port, {
            path: '/api/state',
            headers: { Authorization: 'Bearer secret-test-token' },
        });
        assert.equal(bearerTok.status, 200);

        // Trigger rate limit (15 failures in window -> 429)
        let lastRes = null;
        for (let i = 0; i < 16; i++) {
            lastRes = await requestHttp(port, {
                path: '/api/state',
                headers: { 'X-RisuStand-Token': 'wrong-token' },
            });
        }
        assert.equal(lastRes.status, 429);
        assert.equal(lastRes.headers['retry-after'], '60');
    } finally {
        await new Promise((r) => server.close(r));
    }
});

test('relay proxy & CORS: untrusted Origin blocked on loopback, never emits Access-Control-Allow-Origin: *', async () => {
    const server = relay.createRelayServer({ token: 'secret-test-token' });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        // Loopback without Origin (like RisuAI / local client) is permitted for /v1/models
        const localModels = await requestHttp(port, { path: '/v1/models' });
        assert.equal(localModels.status, 200);
        assert.equal(localModels.headers['access-control-allow-origin'], undefined);

        // Untrusted browser Origin on loopback is blocked with 403
        const evilOrigin = await requestHttp(port, {
            path: '/v1/models',
            headers: { Origin: 'https://evil.example' },
        });
        assert.equal(evilOrigin.status, 403);
        assert.equal(evilOrigin.headers['access-control-allow-origin'], undefined);

        // Trusted localhost Origin receives exact Origin echo (never *)
        const okOrigin = await requestHttp(port, {
            path: '/v1/models',
            headers: { Origin: 'http://localhost:5173' },
        });
        assert.equal(okOrigin.status, 200);
        assert.equal(okOrigin.headers['access-control-allow-origin'], 'http://localhost:5173');
        assert.notEqual(okOrigin.headers['access-control-allow-origin'], '*');

        // Web UI HTML escapes single quotes in esc(), compiles cleanly, and has no wildcard CORS
        const html = await requestHttp(port, { path: '/' });
        assert.equal(html.status, 200);
        assert.match(html.body, /&#39;/);
        const scriptMatch = html.body.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch, 'rendered HTML must contain inline script');
        new vm.Script(scriptMatch[1], { filename: 'webapp-inline.js' });
        assert.ok(!fs.readFileSync(path.join(REPO, 'risustand-relay-server.js'), 'utf8').includes("'Access-Control-Allow-Origin': '*'"));
    } finally {
        await new Promise((r) => server.close(r));
    }
});

test('relay /v1/chat/completions forwards non-stream and stream requests without premature Client disconnected', async () => {
    const upstream = http.createServer((req, res) => {
        const chunks = [];
        req.on('data', (c) => chunks.push(c));
        req.on('end', () => {
            const reqBody = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}');
            if (reqBody.stream) {
                res.writeHead(200, { 'Content-Type': 'text/event-stream; charset=utf-8' });
                res.write(`data: ${JSON.stringify({ id: 's1', object: 'chat.completion.chunk', choices: [{ index: 0, delta: { content: 'hello stream' }, finish_reason: null }] })}\n\n`);
                res.write('data: [DONE]\n\n');
                res.end();
                return;
            }
            res.writeHead(200, { 'Content-Type': 'application/json; charset=utf-8' });
            res.end(JSON.stringify({
                id: 'c1',
                model: reqBody.model || 'mock-model',
                choices: [{ index: 0, message: { role: 'assistant', content: 'hello non-stream' }, finish_reason: 'stop' }],
                usage: { prompt_tokens: 3, completion_tokens: 2, total_tokens: 5 },
            }));
        });
    });
    await new Promise((r) => upstream.listen(0, '127.0.0.1', r));
    const upstreamPort = upstream.address().port;

    const server = relay.createRelayServer({
        token: 'proxy-test-token',
        configOverride: {
            activeProfileId: 'mock-openai',
            presetToggles: [],
            profiles: [{
                id: 'mock-openai',
                name: 'Mock OpenAI',
                providerType: 'openai_compat',
                baseUrl: `http://127.0.0.1:${upstreamPort}/v1/chat/completions`,
                apiKey: 'mock-key',
                model: 'deepseek-test',
                temperature: '',
                maxTokens: '',
                overrideMode: 'off',
                systemOverride: '',
            }],
            translator: { enabled: false, useActiveProfile: true },
        },
    });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();

    try {
        const nonStream = await requestHttp(port, {
            method: 'POST',
            path: '/v1/chat/completions',
            headers: {
                'Content-Type': 'application/json',
                Authorization: 'Bearer proxy-test-token',
            },
            body: JSON.stringify({ model: 'risustand-router', stream: false, messages: [{ role: 'user', content: 'hi' }] }),
        });
        assert.equal(nonStream.status, 200);
        const nonStreamJson = JSON.parse(nonStream.body);
        assert.equal(nonStreamJson.choices[0].message.content, 'hello non-stream');

        const streamed = await requestHttp(port, {
            method: 'POST',
            path: '/v1/chat/completions',
            headers: {
                'Content-Type': 'application/json',
                Authorization: 'Bearer proxy-test-token',
            },
            body: JSON.stringify({ model: 'risustand-router', stream: true, messages: [{ role: 'user', content: 'hi' }] }),
        });
        assert.equal(streamed.status, 200);
        assert.match(streamed.body, /hello stream/);
        assert.match(streamed.body, /\[DONE\]/);
    } finally {
        await new Promise((r) => server.close(r));
        await new Promise((r) => upstream.close(r));
    }
});

test('bundled Leave preset & AI provider model loader APIs (including 22 Ollama Cloud models)', async () => {
    const upstream = http.createServer((req, res) => {
        if (req.url === '/v1/models') {
            res.writeHead(200, { 'Content-Type': 'application/json; charset=utf-8' });
            res.end(JSON.stringify({ data: [{ id: 'live-model-1' }, { id: 'live-model-2' }] }));
            return;
        }
        res.writeHead(404);
        res.end();
    });
    await new Promise((r) => upstream.listen(0, '127.0.0.1', r));
    const upstreamPort = upstream.address().port;

    const server = relay.createRelayServer({ token: 'preset-loader-token' });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        // 1) Auth required on Leave & model loader routes
        assert.equal((await requestHttp(port, { path: '/api/presets/leave' })).status, 401);
        assert.equal((await requestHttp(port, { path: '/api/presets/leave/download' })).status, 401);
        assert.equal((await requestHttp(port, { path: '/api/presets/leave/guide' })).status, 401);
        assert.equal((await requestHttp(port, { method: 'POST', path: '/api/router/models', body: '{}' })).status, 401);

        const authHdr = { 'X-RisuStand-Token': 'preset-loader-token' };

        // 2) Bundled Leave r1.1 preset metadata, download .risup binary, and guide HTML
        const meta = await requestHttp(port, { path: '/api/presets/leave', headers: authHdr });
        assert.equal(meta.status, 200);
        const metaJson = JSON.parse(meta.body);
        assert.equal(metaJson.id, 'preset-leave-r1.1');
        assert.equal(metaJson.filename, 'Leave_RisuAI_Preset.risup');
        assert.ok(metaJson.toggleSyntax.includes('ooc_mode='));
        assert.ok(metaJson.toggleSyntax.includes('bianca_inject=비앙카 투입 (기본: 꺼짐)=select='));
        assert.ok(metaJson.toggleSyntax.includes('bianca_love_frame=비앙카 러브 프레임 (기본: 꺼짐)=select='));
        assert.ok(metaJson.toggleSyntax.includes('DeepSeek 계열'));
        assert.equal(metaJson.hasGuide, true);

        const dl = await new Promise((resolve, reject) => {
            http.get({ host: '127.0.0.1', port, path: '/api/presets/leave/download', headers: authHdr }, (res) => {
                const chunks = [];
                res.on('data', (c) => chunks.push(c));
                res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, buf: Buffer.concat(chunks) }));
            }).on('error', reject);
        });
        assert.equal(dl.status, 200);
        assert.equal(dl.headers['content-type'], 'application/octet-stream');
        assert.match(dl.headers['content-disposition'] || '', /Leave_RisuAI_Preset\.risup/);
        assert.notEqual(dl.buf[0], 0x7b, 'Downloaded preset must be binary .risup, not raw JSON');
        const decodedPreset = relay.decodeRisupPreset(dl.buf);
        assert.equal(decodedPreset.name, 'Leave — Wandering Librarian Engine r1.1');
        assert.equal(decodedPreset.promptTemplate.length, 24);
        assert.ok(decodedPreset.promptTemplate[8].text.includes('BIANCA WRITING DISCIPLINE — PROSE CRAFT, EDITORIAL CHECKS & MATURE REGISTER ONLY'));
        assert.ok(decodedPreset.promptTemplate[8].text.includes('BIANCA WORKSPACE PERSONA — this module governs prose voice'));
        assert.ok(decodedPreset.promptTemplate[9].name.includes('08-C. 비앙카 러브 프레임'));
        assert.ok(decodedPreset.promptTemplate[17].name.includes('ARAYA 장기기억 슬롯'));
        assert.ok(decodedPreset.promptTemplate[20].name.includes('09-P. 비앙카 러브 앵커'));
        assert.equal(decodedPreset.promptTemplate[20].role, 'bot');
        assert.ok(decodedPreset.promptTemplate[23].text.includes('STEP 3 — CHARACTER-CARD STATUS LINE'));

        const guide = await requestHttp(port, { path: '/api/presets/leave/guide', headers: authHdr });
        assert.equal(guide.status, 200);
        assert.match(guide.body, /Leave/i);

        // 3) Ollama Cloud model loader includes all 22 requested models even without live key
        const expectedOllamaModels = [
            'deepseek-v4.1-flash:1017-cloud',
            'glm-5.3:cloud',
            'glm-5.3-flash:cloud',
            'hy4:cloud',
            'kimi-k3.1-pro:cloud',
            'inkling-2-small:cloud',
            'minimax-m3:cloud',
            'beam:cloud',
            'glm-5.2:cloud',
            'minimax-m3.1-flash:cloud',
            'kimi-k2.7-code:cloud',
            'kimi-k3:cloud',
            'nemotron-3-ultra:cloud',
            'mistral-large-4:cloud',
            'muse-spark-open:cloud',
            'mimo-v2.6-flash:cloud',
            'mimo-v2.6-pro:cloud',
            'gemma4:31b-cloud',
            'nemotron-3-super:120b',
            'deepseek-v4-pro:0813-cloud',
            'kimi-k2.6:cloud',
            'gpt-oss:120b-cloud',
        ];
        const ollamaRes = await requestHttp(port, {
            method: 'POST',
            path: '/api/router/models',
            headers: { ...authHdr, 'Content-Type': 'application/json' },
            body: JSON.stringify({ provider: 'ollama_cloud', baseUrl: 'https://ollama.com/v1/chat/completions' }),
        });
        assert.equal(ollamaRes.status, 200);
        const ollamaIds = JSON.parse(ollamaRes.body).models.map((m) => m.id);
        for (const id of expectedOllamaModels) {
            assert.ok(ollamaIds.includes(id), `Expected Ollama Cloud model: ${id}`);
        }

        // 4) Live OpenAI-compatible /v1/models lookup against local upstream mock
        const liveRes = await requestHttp(port, {
            method: 'POST',
            path: '/api/router/models',
            headers: { ...authHdr, 'Content-Type': 'application/json' },
            body: JSON.stringify({
                provider: 'custom',
                providerType: 'openai_compat',
                baseUrl: `http://127.0.0.1:${upstreamPort}/v1/chat/completions`,
            }),
        });
        assert.equal(liveRes.status, 200);
        assert.deepEqual(JSON.parse(liveRes.body).models.map((m) => m.id), ['live-model-1', 'live-model-2']);

        // 5) Rendered HTML includes provider selector, model loader, Leave buttons, and compiles cleanly
        const html = await requestHttp(port, { path: '/' });
        assert.equal(html.status, 200);
        for (const marker of ['edProvider', 'edLoadModelsBtn', 'edModelPick', 'trProvider', 'installBundledLeaveToggle', 'downloadLeavePreset', 'RISUP 받기']) {
            assert.ok(html.body.includes(marker), `Expected UI marker: ${marker}`);
        }
        const scriptMatch = html.body.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-presets-inline.js' });
    } finally {
        await new Promise((r) => server.close(r));
        await new Promise((r) => upstream.close(r));
    }
});

test('risustand-admin: token rotation/revocation and port file management', () => {
    const admin = require('../risustand-admin.cjs');
    const { tmpDir } = require('./helpers.cjs');
    const dir = tmpDir('rs-admin-');
    try {
        // Default state
        assert.equal(admin.readTokenFile(dir), '');
        assert.equal(admin.readPortFile(dir), 8787);
        assert.equal(relay.loadSavedPort(dir), 8787);

        // Random token rotation
        const r1 = admin.rotateToken(dir);
        assert.equal(r1.previous, '');
        assert.match(r1.token, /^[a-f0-9]{32}$/);
        assert.equal(admin.readTokenFile(dir), r1.token);

        const r2 = admin.rotateToken(dir);
        assert.equal(r2.previous, r1.token);
        assert.notEqual(r2.token, r1.token);
        assert.equal(admin.readTokenFile(dir), r2.token);

        // Custom token validation
        assert.throws(() => admin.rotateToken(dir, { customToken: 'short' }), /8자 이상/);
        assert.throws(() => admin.rotateToken(dir, { customToken: 'has space 1234' }), /공백/);
        const r3 = admin.rotateToken(dir, { customToken: 'my-secure-token-99' });
        assert.equal(r3.token, 'my-secure-token-99');
        assert.equal(admin.readTokenFile(dir), 'my-secure-token-99');

        // Revocation
        const rev = admin.revokeToken(dir);
        assert.equal(rev.existed, true);
        assert.equal(admin.readTokenFile(dir), '');
        assert.equal(admin.revokeToken(dir).existed, false);

        // Port management
        assert.throws(() => admin.writePortFile(dir, 80), /1024~65535/);
        assert.throws(() => admin.writePortFile(dir, 70000), /1024~65535/);
        assert.throws(() => admin.writePortFile(dir, 'abc'), /올바른 포트 번호/);

        assert.equal(admin.writePortFile(dir, '9090'), 9090);
        assert.equal(admin.readPortFile(dir), 9090);
        assert.equal(relay.loadSavedPort(dir), 9090);

        assert.equal(admin.resetPortFile(dir), 8787);
        assert.equal(admin.readPortFile(dir), 8787);
        assert.equal(relay.loadSavedPort(dir), 8787);
    } finally {
        fs.rmSync(dir, { recursive: true, force: true });
    }
});

test('pc poll needFullSync signal & risustand.js trash filtering / post-ACK signature commit', async () => {
    const server = relay.createRelayServer({ token: 'sync-check-token' });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        const hdrs = { 'X-RisuStand-Token': 'sync-check-token', 'Content-Type': 'application/json' };

        // Empty relay asks PC bridge for full sync (both batch and legacy mode)
        const emptyPoll = await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({ supportsBatchCommands: true, catalog: null, snapshot: null }),
        });
        assert.equal(emptyPoll.status, 200);
        assert.equal(JSON.parse(emptyPoll.body).needFullSync, true);

        // Catalog present, snapshot missing -> still needs full sync
        const catOnlyPoll = await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({
                supportsBatchCommands: false,
                catalog: { characters: [{ index: 0, name: 'Bot', chats: [] }] },
                snapshot: null,
            }),
        });
        assert.equal(catOnlyPoll.status, 200);
        assert.equal(JSON.parse(catOnlyPoll.body).needFullSync, true);

        // Once both catalog (non-empty characters) and snapshot are populated -> needFullSync is false
        const populatedPoll = await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({
                supportsBatchCommands: true,
                catalog: { characters: [{ index: 0, name: 'Bot', chats: [{ index: 0, id: 'c1', name: 'Chat 1', msgCount: 0 }] }] },
                snapshot: { charIndex: 0, chatIndex: 0, charName: 'Bot', chatName: 'Chat 1', messages: [] },
            }),
        });
        assert.equal(populatedPoll.status, 200);
        assert.equal(JSON.parse(populatedPoll.body).needFullSync, false);

        // Verify inline webapp compiles after client JS edits & includes aligned bot menu FAB styles
        const html = await requestHttp(port, { path: '/' });
        assert.equal(html.status, 200);
        assert.ok(html.body.includes('lastBotsSyncAt'));
        assert.ok(html.body.includes('align-items:center; justify-content:center;'));
        assert.ok(html.body.includes('bmf-ic'));
        assert.ok(html.body.includes('--bot-fab-w'));
        assert.ok(html.body.includes('.trig-alert-card'));
        assert.ok(html.body.includes('.trig-ok-btn'));
        assert.ok(html.body.includes('dismiss_pc_alert'));
        assert.ok(html.body.includes("tev.kind === 'notice' || tev.kind === 'alert_error'"));
        assert.ok(html.body.includes('lastToggleChatKey'));
        assert.ok(html.body.includes("scope: curUseLocal ? 'local' : 'global'"));
        assert.ok(html.body.includes('openToggleGroups.clear()'));
        assert.ok(html.body.includes('/^(SELECT|INPUT|TEXTAREA)$/i.test(activeEl.tagName)'));
        assert.ok(!html.body.includes('}, 6000);'), 'Floating bot menu should not auto-hide on a 6s timer');
        assert.ok(html.body.includes('bookDesiredSpreadIdx'));
        assert.ok(html.body.includes('fromLayout = false'));
        assert.ok(html.body.includes('bookAnchorMode'));
        assert.ok(html.body.includes('armPendingReplyFollow'));
        assert.ok(html.body.includes('pendingReplyTarget'));
        assert.ok(html.body.includes('pendingScrollToLastUser'));
        assert.ok(html.body.includes('function scopeBotCss'));
        assert.ok(html.body.includes('scopeBotCss(sanitizeBotCss('));
        assert.ok(html.body.includes('class="rs-bg-host rs-bot-html"'));
        assert.ok(html.body.includes('#refreshAllBtn'));
        assert.ok(html.body.includes('.book-img-preview'));
        assert.ok(html.body.includes('openBookImgPreview'));
        assert.ok(html.body.includes('closeBookImgPreview'));
        assert.ok(html.body.includes('bookImgPreview'));
        assert.ok(html.body.includes('findExpandableBotAsset'));
        assert.ok(html.body.includes('extractCssBgImageUrl'));
        assert.ok(html.body.includes('data-rs-bg-img'));
        assert.ok(html.body.includes('scrollImgPreview'));
        assert.ok(html.body.includes('chatImgLightbox'));
        assert.ok(html.body.includes('openChatImgLightbox'));
        assert.ok(html.body.includes('bookColOffsets'));
        assert.ok(html.body.includes('getBookSpreadScrollLeft'));
        assert.ok(html.body.includes('setBookViewportScrollLeft'));
        assert.ok(html.body.includes('bookEndPad'));
        assert.ok(html.body.includes('botWidgetHtml'));
        assert.ok(html.body.includes('extractFixedFromContainer'));
        assert.ok(html.body.includes('#botBgHost.rs-bg-host'));
        assert.ok(html.body.includes('contain:layout paint !important'));
        assert.ok(html.body.includes('body:not(.tab-chat-active)'));
        assert.ok(html.body.includes('tab-chat-active'));
        assert.ok(html.body.includes('stripUnsafeRootDecls'));
        const sigMatch = html.body.match(/const sig = JSON\.stringify\(\[snap\.charIndex,[\s\S]*?\]\);/);
        assert.ok(sigMatch && !sigMatch[0].includes('st.generating') && !sigMatch[0].includes('st.directGenerating'), 'lastChatRenderSig should not include generating flags');
        const sendMatch = html.body.match(/async function sendMessage\(\) \{[\s\S]*?document\.getElementById\('sendBtn'\)/);
        assert.ok(sendMatch && !sendMatch[0].includes('bookSpreadIdx = -1'), 'sendMessage should preserve current bookSpreadIdx');
        const scriptMatch = html.body.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-bots-sync-inline.js' });

        // Verify extractCssBgImageUrl behavior in VM
        const bgFnMatch = scriptMatch[1].match(/function extractCssBgImageUrl[\s\S]*?function ensureBotAssetRatio/);
        assert.ok(bgFnMatch);
        const bgCtx = {};
        vm.runInNewContext(bgFnMatch[0].replace(/function ensureBotAssetRatio$/, ''), bgCtx);
        assert.equal(bgCtx.extractCssBgImageUrl('url("/api/asset/abc")'), '/api/asset/abc');
        assert.equal(bgCtx.extractCssBgImageUrl("url('https://example.com/a.png')"), 'https://example.com/a.png');
        assert.equal(bgCtx.extractCssBgImageUrl('linear-gradient(135deg, #fff, #000)'), '');
        assert.equal(bgCtx.extractCssBgImageUrl('none'), '');

        // Verify sanitizeBotCss, scopeBotCss, and stripBotFixedMenuNodes behavior directly
        const fnMatch = scriptMatch[1].match(/function sanitizeBotCss[\s\S]*?function sanitizeBotNode/);
        assert.ok(fnMatch);
        const scopeCtx = {};
        vm.runInNewContext(fnMatch[0].replace(/function sanitizeBotNode$/, ''), scopeCtx);
        const scopedBtn = scopeCtx.scopeBotCss('.btn { width: 44px; border-radius: 50%; }');
        assert.match(scopedBtn, /^\s*\.rs-bot-html \.btn\s*\{/);
        const scopedKf = scopeCtx.scopeBotCss('@keyframes spin { from { opacity: 0; } to { opacity: 1; } }');
        assert.ok(scopedKf.includes('@keyframes spin') && !scopedKf.includes('.rs-bot-html from'));
        const scopedMedia = scopeCtx.scopeBotCss('@media (max-width: 768px) { .btn { width: 40px; } }');
        assert.ok(scopedMedia.includes('@media (max-width: 768px)') && scopedMedia.includes('.rs-bot-html .btn'));
        const scopedRoot = scopeCtx.scopeBotCss(':root { --x: 1; position: fixed; }');
        assert.ok(scopedRoot.includes('.rs-bot-html{') || scopedRoot.includes('.rs-bot-html {'));
        assert.ok(scopedRoot.includes('--x: 1') && !/position\s*:/i.test(scopedRoot));
        const scopedBodyOverlay = scopeCtx.scopeBotCss('html, body { position: fixed !important; inset: 0; height: 100vh; z-index: 99999; overflow: hidden; display: block; background: linear-gradient(135deg, #faf8f5, #efe7d8); color: #333; }');
        assert.ok(scopedBodyOverlay.includes('#botBgHost'), 'bare html/body rules should target #botBgHost');
        assert.ok(scopedBodyOverlay.includes('linear-gradient(135deg, #faf8f5, #efe7d8)'));
        assert.ok(scopedBodyOverlay.includes('color: #333'));
        assert.ok(!/(?:position|inset|height|z-index|overflow|display)\s*:/i.test(scopedBodyOverlay), 'viewport-hijacking props must be stripped from html/body');
        const scopedDescendant = scopeCtx.scopeBotCss('body .card { position: relative; color: red; }');
        assert.ok(scopedDescendant.includes('.rs-bot-html .card') && scopedDescendant.includes('position: relative'));
        const scopedIs = scopeCtx.scopeBotCss(':is(.a, .b) { color: red; }');
        assert.ok(scopedIs.includes('.rs-bot-html :is(.a, .b)'));

        // .x-risu- prefix alias expansion (class & attribute selectors)
        const scopedRisuCls = scopeCtx.scopeBotCss('.x-risu-cg-card .x-risu-cg-item { display: flex; }');
        assert.ok(scopedRisuCls.includes('.rs-bot-html .x-risu-cg-card .x-risu-cg-item'));
        assert.ok(scopedRisuCls.includes('.rs-bot-html .cg-card .cg-item'));
        const scopedRisuAttr = scopeCtx.scopeBotCss('[class^="x-risu-cg-"] { color: #111; }');
        assert.ok(scopedRisuAttr.includes('.rs-bot-html [class^="x-risu-cg-"]'));
        assert.ok(scopedRisuAttr.includes('.rs-bot-html [class^="cg-"]'));

        // Unquoted Google Fonts @import with semicolons inside url(...) must not break downstream rules
        const gfontCss = '@import url(https://fonts.googleapis.com/css2?family=Noto+Sans+KR:wght@400;700&display=swap); .cg-card { display: flex; }';
        const scopedGfont = scopeCtx.scopeBotCss(gfontCss);
        assert.ok(scopedGfont.includes('@import url(https://fonts.googleapis.com/css2?family=Noto+Sans+KR:wght@400;700&display=swap);'));
        assert.ok(scopedGfont.includes('.rs-bot-html .cg-card{ display: flex; }') || scopedGfont.includes('.rs-bot-html .cg-card { display: flex; }') || scopedGfont.includes('.rs-bot-html .cg-card{'));

        // sanitizeBotCss allows quoted https @import and cleanly strips unsafe http @import
        const sanAllowed = scopeCtx.sanitizeBotCss('@import "https://fonts.googleapis.com/css2?family=Inter:wght@400;700"; .ok { color: green; }');
        assert.ok(sanAllowed.includes('@import "https://fonts.googleapis.com/css2?family=Inter:wght@400;700";'));
        const sanBlocked = scopeCtx.sanitizeBotCss('@import url(http://evil.example/x.css); .ok { color: green; }');
        assert.ok(!sanBlocked.includes('evil.example') && sanBlocked.includes('.ok { color: green; }'));

        // Custom properties on html/body propagate to .rs-bot-html as well as #botBgHost
        const scopedBodyVars = scopeCtx.scopeBotCss('body { --cg-accent: #ff0; background: #fff; position: fixed; }');
        assert.ok(scopedBodyVars.includes('#botBgHost{') && scopedBodyVars.includes('background: #fff') && !/position\s*:/i.test(scopedBodyVars));
        assert.ok(scopedBodyVars.includes('.rs-bot-html{--cg-accent: #ff0}'));

        // stripBotFixedMenuNodes preserves <style>, status card checkboxes, and .cg-bg-overlay while stripping real fixed menus
        const fixedMatch = scriptMatch[1].match(/const BOT_FIXED_CLASS_SEL[\s\S]*?function syncBotBackground/);
        assert.ok(fixedMatch);
        const fixedCtx = {};
        vm.runInNewContext(fixedMatch[0].replace(/function syncBotBackground$/, ''), fixedCtx);
        const makeEl = (tag, { cls = '', style = '', type = '', text = '' } = {}) => ({
            nodeType: 1,
            tagName: tag.toUpperCase(),
            className: cls,
            type,
            textContent: text,
            children: [],
            parentElement: null,
            getAttribute(k) { return k === 'style' ? style : (k === 'class' ? cls : null); },
            appendChild(c) { c.parentElement = this; this.children.push(c); return c; },
            remove() {
                if (this.parentElement) {
                    this.parentElement.children = this.parentElement.children.filter((x) => x !== this);
                    this.parentElement = null;
                }
            },
            querySelectorAll(sel) {
                const out = [];
                const parts = sel.split(',').map((s) => s.trim());
                const matchesOne = (node, s) => {
                    if (s === 'style') return node.tagName === 'STYLE';
                    if (s === '.floating') return node.className.split(/\s+/).includes('floating');
                    const attrMatch = s.match(/^\[class\*="([^"]+)"/i);
                    if (attrMatch) return node.className.toLowerCase().includes(attrMatch[1].toLowerCase());
                    const tagStyleMatch = s.match(/^([a-z]+)\[style\]$/i);
                    if (tagStyleMatch) return node.tagName === tagStyleMatch[1].toUpperCase() && Boolean(node.getAttribute('style'));
                    return false;
                };
                const walk = (node) => {
                    for (const c of node.children) {
                        if (parts.some((p) => matchesOne(c, p))) out.push(c);
                        walk(c);
                    }
                };
                walk(this);
                return out;
            },
            querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
        });
        const cardContainer = makeEl('div');
        const cardStyle = cardContainer.appendChild(makeEl('style', { text: '.cg-modal{position:fixed;} .cg-card{display:flex;}' }));
        const cardChk = cardContainer.appendChild(makeEl('input', { type: 'checkbox' }));
        const cardOverlay = cardContainer.appendChild(makeEl('div', { cls: 'cg-bg-overlay' }));
        assert.equal(fixedCtx.containerHasBotFixedMenu(cardContainer), false);
        fixedCtx.stripBotFixedMenuNodes(cardContainer);
        assert.deepEqual(cardContainer.children, [cardStyle, cardChk, cardOverlay]);

        const menuContainer = makeEl('div');
        const menuStyle = menuContainer.appendChild(makeEl('style', { text: '.buttons-container{position:fixed;}' }));
        menuContainer.appendChild(makeEl('input', { type: 'checkbox' }));
        menuContainer.appendChild(makeEl('div', { cls: 'buttons-container' }));
        menuContainer.appendChild(makeEl('div', { cls: 'side-panel' }));
        menuContainer.appendChild(makeEl('div', { cls: 'menu-overlay' }));
        assert.equal(fixedCtx.containerHasBotFixedMenu(menuContainer), true);
        fixedCtx.stripBotFixedMenuNodes(menuContainer);
        assert.deepEqual(menuContainer.children, [menuStyle]);
    } finally {
        await new Promise((r) => server.close(r));
    }

    const pluginSrc = fs.readFileSync(path.join(REPO, 'risustand.js'), 'utf8');
    assert.ok(pluginSrc.includes('function isTrashedEntry('));
    assert.ok(pluginSrc.includes('Boolean(item.trashTime)'));
    assert.ok(pluginSrc.includes('findFirstActiveCharIndex'));
    assert.ok(pluginSrc.includes('if (isTrashedEntry(c)) continue;'));
    assert.ok(pluginSrc.includes('if (isTrashedEntry(ch)) continue;'));
    assert.ok(pluginSrc.includes('x.chats.map((ch) => [ch.index, ch.id, ch.name, ch.msgCount])'));
    assert.ok(pluginSrc.includes('if (catRes && catRes.catalog) lastCatalogSig = catRes.sig;'));
    assert.ok(pluginSrc.includes('if (snapRes && snapRes.snapshot) lastSnapSig = snapRes.sig;'));
    assert.ok(pluginSrc.includes('data && data.needFullSync'));
    assert.ok(pluginSrc.includes('findSafePcAlertModal'));
    assert.ok(pluginSrc.includes('pollPcNativeAlert'));
    assert.ok(pluginSrc.includes("if (heading !== '' && heading !== 'Error') return null;"));
    assert.ok(pluginSrc.includes("if (type === 'dismiss_pc_alert')"));
    assert.ok(pluginSrc.includes("runBotTrigger(cIdx, chIdx, 'onOutput'"));
    assert.ok(pluginSrc.includes('globalToggleValues'));
    assert.ok(pluginSrc.includes('setDatabaseLite({ globalChatVariables: nextGlobal })'));
    assert.ok(pluginSrc.includes('CATALOG_POLL_INTERVAL_MS'));
    assert.ok(pluginSrc.includes('cachedSnapDb'));
});

test('OOM optimizations: /api/asset binary cache, cookie auth, and /api/state revision delta polling', async () => {
    const server = relay.createRelayServer({ token: 'oom-opt-token' });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        const hdrs = { 'X-RisuStand-Token': 'oom-opt-token', 'Content-Type': 'application/json' };
        const pngBytes = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x01, 0x02, 0x03, 0x04]);
        const dataUri = 'data:image/png;base64,' + pngBytes.toString('base64');

        // 1) PC poll with base64 in assetMap and deduplicated [[RSASSET:a0]] token in messages[0].images
        const poll1 = await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({
                supportsBatchCommands: true,
                catalog: { characters: [{ index: 0, name: 'Bot', chats: [{ index: 0, id: 'c0', name: 'Chat 1', msgCount: 1 }] }] },
                snapshot: {
                    charIndex: 0,
                    chatIndex: 0,
                    charName: 'Bot',
                    chatName: 'Chat 1',
                    assetMap: { a0: dataUri },
                    messages: [{ index: 0, role: 'char', text: 'hi', html: '<img src="[[RSASSET:a0]]">', images: ['[[RSASSET:a0]]'] }],
                },
            }),
        });
        assert.equal(poll1.status, 200);

        // 2) Full /api/state returns externalized /api/asset/<32hex> URLs and sets rs_asset_sid HttpOnly cookie
        const st1Res = await requestHttp(port, { path: '/api/state', headers: { 'X-RisuStand-Token': 'oom-opt-token' } });
        assert.equal(st1Res.status, 200);
        const setCookie = [].concat(st1Res.headers['set-cookie'] || []).join('; ');
        assert.match(setCookie, /rs_asset_sid=[a-f0-9]{32}/);
        assert.match(setCookie, /HttpOnly/);
        const st1 = JSON.parse(st1Res.body);
        assert.ok(typeof st1.catalogVersion === 'number' && st1.catalogVersion > 0);
        assert.ok(typeof st1.snapshotVersion === 'number' && st1.snapshotVersion > 0);
        const assetUrl = st1.snapshot.assetMap.a0;
        assert.match(assetUrl, /^\/api\/asset\/[a-f0-9]{32}$/);
        assert.equal(st1.snapshot.messages[0].images[0], assetUrl);

        // 3) /api/asset/<id> requires token header or rs_asset_sid cookie
        const unauthAsset = await requestHttp(port, { path: assetUrl });
        assert.equal(unauthAsset.status, 401);

        const cookiePair = setCookie.match(/rs_asset_sid=[a-f0-9]{32}/)[0];
        const assetBin = await new Promise((resolve, reject) => {
            http.get({ host: '127.0.0.1', port, path: assetUrl, headers: { Cookie: cookiePair } }, (res) => {
                const chunks = [];
                res.on('data', (c) => chunks.push(c));
                res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, buf: Buffer.concat(chunks) }));
            }).on('error', reject);
        });
        assert.equal(assetBin.status, 200);
        assert.equal(assetBin.headers['content-type'], 'image/png');
        assert.match(assetBin.headers['cache-control'] || '', /immutable/);
        assert.deepEqual(assetBin.buf, pngBytes);

        // 4) Unchanged revision poll omits catalog and snapshot
        const stDelta = await requestHttp(port, {
            path: `/api/state?cv=${st1.catalogVersion}&sv=${st1.snapshotVersion}`,
            headers: { 'X-RisuStand-Token': 'oom-opt-token' },
        });
        assert.equal(stDelta.status, 200);
        const deltaJson = JSON.parse(stDelta.body);
        assert.equal('catalog' in deltaJson, false);
        assert.equal('snapshot' in deltaJson, false);

        // 5) Snapshot-only update increments snapshotVersion without catalog
        await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({
                catalog: null,
                snapshot: { charIndex: 0, chatIndex: 0, charName: 'Bot', chatName: 'Chat 1', assetMap: {}, messages: [] },
            }),
        });
        const stSnapOnly = await requestHttp(port, {
            path: `/api/state?cv=${st1.catalogVersion}&sv=${st1.snapshotVersion}`,
            headers: { 'X-RisuStand-Token': 'oom-opt-token' },
        });
        const snapOnlyJson = JSON.parse(stSnapOnly.body);
        assert.equal('catalog' in snapOnlyJson, false);
        assert.equal('snapshot' in snapOnlyJson, true);
        assert.equal(snapOnlyJson.snapshotVersion, st1.snapshotVersion + 1);

        // 6) Client webapp includes in-flight poll guard, revision params, /api/asset support, and compiles
        const htmlRes = await requestHttp(port, { path: '/' });
        assert.equal(htmlRes.status, 200);
        for (const marker of ['isStatePolling', 'knownCatalogVer', 'knownSnapshotVer', String.raw`\/api\/asset\/`]) {
            assert.ok(htmlRes.body.includes(marker), `Expected client OOM marker: ${marker}`);
        }
        const scriptMatch = htmlRes.body.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-oom-inline.js' });
    } finally {
        await new Promise((r) => server.close(r));
    }
});

test('On-demand PC asset proxy resolves pcpath: and pcinlay: via hostRpc and caches into assetStore', async () => {
    const server = relay.createRelayServer({ token: 'pc-asset-token' });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    const baseUrl = `http://127.0.0.1:${port}`;
    const hdrs = { 'X-RisuStand-Token': 'pc-asset-token', 'Content-Type': 'application/json' };
    const bigPng = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x11, 0x22, 0x33, 0x44]);
    const inlayPng = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x55, 0x66, 0x77, 0x88]);
    let stopRpc = false;
    let rpcLoopPromise = null;
    const rpcAbort = new AbortController();

    try {
        await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({
                catalog: { characters: [{ index: 0, name: 'Bot', chats: [{ index: 0, id: 'c0', name: 'Chat 1', msgCount: 1 }] }] },
                snapshot: {
                    charIndex: 0,
                    chatIndex: 0,
                    charName: 'Bot',
                    chatName: 'Chat 1',
                    assetMap: {
                        a0: 'pcpath:assets/big_portrait.png',
                        a1: 'pcinlay:inlay-9',
                    },
                    messages: [{
                        index: 0,
                        role: 'char',
                        text: 'hi',
                        html: '<img src="[[RSASSET:a0]]"><img src="[[RSASSET:a1]]">',
                        images: ['[[RSASSET:a0]]', '[[RSASSET:a1]]'],
                    }],
                },
            }),
        });

        const stRes = await requestHttp(port, { path: '/api/state', headers: { 'X-RisuStand-Token': 'pc-asset-token' } });
        assert.equal(stRes.status, 200);
        const setCookie = [].concat(stRes.headers['set-cookie'] || []).join('; ');
        const cookiePair = setCookie.match(/rs_asset_sid=[a-f0-9]{32}/)[0];
        const stJson = JSON.parse(stRes.body);
        const a0Url = stJson.snapshot.assetMap.a0;
        const a1Url = stJson.snapshot.assetMap.a1;
        assert.match(a0Url, /^\/api\/asset\/[a-f0-9]{32}$/);
        assert.match(a1Url, /^\/api\/asset\/[a-f0-9]{32}$/);

        // Disconnected PC RPC -> 503 with Cache-Control: no-store
        const disRes = await fetch(`${baseUrl}${a0Url}`, { headers: { Cookie: cookiePair } });
        assert.equal(disRes.status, 503);
        assert.equal(disRes.headers.get('cache-control'), 'no-store');

        // Start mock PC Host RPC loop
        let readImageCalls = 0;
        let readInlayCalls = 0;
        rpcLoopPromise = (async () => {
            while (!stopRpc) {
                try {
                    const wResp = await fetch(`${baseUrl}/api/pc/rpc-wait`, {
                        method: 'POST',
                        headers: hdrs,
                        body: JSON.stringify({ timeoutMs: 2000 }),
                        signal: rpcAbort.signal,
                    });
                    if (!wResp.ok) break;
                    const data = await wResp.json();
                    if (Array.isArray(data.calls) && data.calls.length) {
                        const results = data.calls.map((c) => {
                            if (c.op === 'asset.readImage' && c.args[0] === 'assets/big_portrait.png') {
                                readImageCalls += 1;
                                return { id: c.id, ok: true, value: { __b64: bigPng.toString('base64'), mime: 'image/png' } };
                            }
                            if (c.op === 'asset.readInlay' && c.args[0] === 'inlay-9') {
                                readInlayCalls += 1;
                                return { id: c.id, ok: true, value: { data: 'data:image/png;base64,' + inlayPng.toString('base64') } };
                            }
                            return { id: c.id, ok: false, error: 'unexpected op' };
                        });
                        await fetch(`${baseUrl}/api/pc/rpc-result`, {
                            method: 'POST',
                            headers: hdrs,
                            body: JSON.stringify({ results }),
                            signal: rpcAbort.signal,
                        });
                    }
                } catch (_) {
                    if (stopRpc) break;
                }
            }
        })();
        // Wait briefly for rpc-wait to mark rpcClientActive = true
        await new Promise((r) => setTimeout(r, 40));

        const resA0 = await fetch(`${baseUrl}${a0Url}`, { headers: { Cookie: cookiePair } });
        assert.equal(resA0.status, 200);
        assert.equal(resA0.headers.get('content-type'), 'image/png');
        assert.deepEqual(Buffer.from(await resA0.arrayBuffer()), bigPng);
        assert.equal(readImageCalls, 1);

        // Second request served from assetStore cache without another RPC
        const resA0Cached = await fetch(`${baseUrl}${a0Url}`, { headers: { Cookie: cookiePair } });
        assert.equal(resA0Cached.status, 200);
        assert.deepEqual(Buffer.from(await resA0Cached.arrayBuffer()), bigPng);
        assert.equal(readImageCalls, 1);

        const resA1 = await fetch(`${baseUrl}${a1Url}`, { headers: { Cookie: cookiePair } });
        assert.equal(resA1.status, 200);
        assert.equal(resA1.headers.get('content-type'), 'image/png');
        assert.deepEqual(Buffer.from(await resA1.arrayBuffer()), inlayPng);
        assert.equal(readInlayCalls, 1);
    } finally {
        stopRpc = true;
        rpcAbort.abort();
        if (rpcLoopPromise) await rpcLoopPromise.catch(() => {});
        await new Promise((r) => server.close(r));
    }
});

test('request logs API records proxy non-stream, stream & error calls, redacts secrets, and serves UI', async () => {
    const upstream = http.createServer((req, res) => {
        if (req.method === 'POST' && req.url === '/v1/chat/completions') {
            const chunks = [];
            req.on('data', (c) => chunks.push(c));
            req.on('end', () => {
                const body = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}');
                const lastText = Array.isArray(body.messages) && body.messages.length
                    ? String(body.messages[body.messages.length - 1].content || '')
                    : '';
                if (lastText.includes('FORCE_ERR')) {
                    res.writeHead(429, { 'Content-Type': 'application/json' });
                    res.end(JSON.stringify({ error: { message: 'Rate limited upstream' } }));
                    return;
                }
                if (body.stream) {
                    res.writeHead(200, {
                        'Content-Type': 'text/event-stream; charset=utf-8',
                        'Cache-Control': 'no-cache',
                    });
                    res.write('data: ' + JSON.stringify({
                        id: 'c1',
                        model: 'mock-gpt-stream',
                        choices: [{ index: 0, delta: { role: 'assistant', content: 'Hello ' }, finish_reason: null }],
                    }) + '\n\n');
                    res.write('data: ' + JSON.stringify({
                        id: 'c1',
                        model: 'mock-gpt-stream',
                        choices: [{ index: 0, delta: { content: 'streamed world!' }, finish_reason: 'stop' }],
                        usage: { prompt_tokens: 9, completion_tokens: 3, total_tokens: 12 },
                    }) + '\n\n');
                    res.write('data: [DONE]\n\n');
                    res.end();
                    return;
                }
                res.writeHead(200, { 'Content-Type': 'application/json' });
                res.end(JSON.stringify({
                    id: 'c0',
                    model: 'mock-gpt',
                    choices: [{ index: 0, message: { role: 'assistant', content: 'Non-stream hello' }, finish_reason: 'stop' }],
                    usage: { prompt_tokens: 12, completion_tokens: 5, total_tokens: 17 },
                }));
            });
            return;
        }
        res.writeHead(404).end();
    });
    await new Promise((r) => upstream.listen(0, '127.0.0.1', r));
    const { port: upstreamPort } = upstream.address();

    const secretApiKey = 'sk-top-secret-key-9999';
    const tok = 'log-test-token-42';
    const server = relay.createRelayServer({
        token: tok,
        configOverride: {
            activeProfileId: 'p1',
            presetToggles: [],
            profiles: [{
                id: 'p1',
                name: 'TestMock',
                provider: 'custom',
                providerType: 'openai_compat',
                baseUrl: `http://127.0.0.1:${upstreamPort}/v1/chat/completions`,
                apiKey: secretApiKey,
                model: 'mock-gpt',
                temperature: '',
                maxTokens: '',
                overrideMode: 'off',
                systemOverride: '',
            }],
            translator: {
                useActiveProfile: true,
                autoTranslateOutput: false,
                autoTranslateInput: false,
            },
        },
    });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        const authHdr = { 'X-RisuStand-Token': tok, 'Content-Type': 'application/json' };

        // 1) Auth guard
        const unauthLogs = await requestHttp(port, { path: '/api/logs' });
        assert.equal(unauthLogs.status, 401);

        // Start clean
        const clr0 = await requestHttp(port, { method: 'DELETE', path: '/api/logs', headers: authHdr });
        assert.equal(clr0.status, 200);

        // 2) Non-stream proxy call
        const nonStreamRes = await requestHttp(port, {
            method: 'POST',
            path: '/v1/chat/completions',
            headers: { Authorization: `Bearer ${tok}`, 'Content-Type': 'application/json' },
            body: JSON.stringify({
                model: 'risustand-router',
                stream: false,
                messages: [
                    { role: 'system', content: 'You are a test system.' },
                    { role: 'user', content: 'Say hi cleanly' },
                ],
            }),
        });
        assert.equal(nonStreamRes.status, 200);
        assert.equal(JSON.parse(nonStreamRes.body).choices[0].message.content, 'Non-stream hello');

        const list1 = JSON.parse((await requestHttp(port, { path: '/api/logs', headers: authHdr })).body);
        assert.equal(list1.logs.length, 1);
        assert.equal(list1.logs[0].ok, true);
        assert.equal(list1.logs[0].status, 200);
        assert.equal(list1.logs[0].source, 'proxy');
        assert.equal(list1.logs[0].stream, false);
        assert.equal(list1.logs[0].usage.total_tokens, 17);

        const detail1Res = await requestHttp(port, {
            path: `/api/logs/${encodeURIComponent(list1.logs[0].id)}`,
            headers: authHdr,
        });
        assert.equal(detail1Res.status, 200);
        assert.ok(!detail1Res.body.includes(secretApiKey), 'API key must not leak in request log detail');
        const detail1 = JSON.parse(detail1Res.body).log;
        assert.equal(detail1.headers.Authorization, 'Bearer [REDACTED]');
        assert.equal(detail1.responseText, 'Non-stream hello');
        assert.equal(detail1.messages.length, 2);
        assert.equal(detail1.messages[1].content, 'Say hi cleanly');

        // 3) Stream passthrough proxy call
        const streamRes = await requestHttp(port, {
            method: 'POST',
            path: '/v1/chat/completions',
            headers: { Authorization: `Bearer ${tok}`, 'Content-Type': 'application/json' },
            body: JSON.stringify({
                model: 'risustand-router',
                stream: true,
                messages: [{ role: 'user', content: 'Stream something' }],
            }),
        });
        assert.equal(streamRes.status, 200);
        assert.ok(streamRes.body.includes('streamed world!'));

        const list2 = JSON.parse((await requestHttp(port, { path: '/api/logs', headers: authHdr })).body);
        assert.equal(list2.logs.length, 2);
        assert.equal(list2.logs[0].stream, true);
        assert.equal(list2.logs[0].ok, true);
        assert.equal(list2.logs[0].status, 200);
        const detail2Res = await requestHttp(port, {
            path: `/api/logs/${encodeURIComponent(list2.logs[0].id)}`,
            headers: authHdr,
        });
        assert.ok(!detail2Res.body.includes(secretApiKey));
        const detail2 = JSON.parse(detail2Res.body).log;
        assert.equal(detail2.responseText, 'Hello streamed world!');
        assert.equal(detail2.usage.total_tokens, 12);

        // 4) Error upstream call
        const errRes = await requestHttp(port, {
            method: 'POST',
            path: '/v1/chat/completions',
            headers: { Authorization: `Bearer ${tok}`, 'Content-Type': 'application/json' },
            body: JSON.stringify({
                model: 'risustand-router',
                stream: false,
                messages: [{ role: 'user', content: 'FORCE_ERR' }],
            }),
        });
        assert.equal(errRes.status, 502);

        const list3 = JSON.parse((await requestHttp(port, { path: '/api/logs', headers: authHdr })).body);
        assert.equal(list3.logs.length, 3);
        assert.equal(list3.logs[0].ok, false);
        assert.equal(list3.logs[0].status, 429);
        assert.ok(list3.logs[0].error.includes('Rate limited upstream'));

        // 5) Clear logs
        const clr1 = await requestHttp(port, { method: 'DELETE', path: '/api/logs', headers: authHdr });
        assert.equal(clr1.status, 200);
        const list4 = JSON.parse((await requestHttp(port, { path: '/api/logs', headers: authHdr })).body);
        assert.equal(list4.logs.length, 0);

        // 6) Web UI includes Request Log viewer markers & compiles
        const htmlRes = await requestHttp(port, { path: '/' });
        assert.equal(htmlRes.status, 200);
        for (const marker of ['reqLogQuickBtn', 'reqLogModal', 'reqLogCard', 'reqLogList', 'loadRequestLogs', 'openRequestLogDetail', '.req-log-body > * { flex-shrink:0; }', 'reqLogMsgSearch', 'data-copy-msg-idx', 'data-log-expand-all']) {
            assert.ok(htmlRes.body.includes(marker), `Expected Request Log UI marker: ${marker}`);
        }
        const scriptMatch = htmlRes.body.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-reqlogs-inline.js' });
    } finally {
        await new Promise((r) => server.close(r));
        await new Promise((r) => upstream.close(r));
    }
});

test('CBS evaluator & Leave r1.1 direct prompt builder honor global and local toggles', () => {
    const cbsCtx = {
        charName: 'Alice',
        personaName: 'Bob',
        globalVars: {
            toggle_ooc_mode: '0',
            toggle_bianca_inject: '1',
            toggle_flag_a: '0',
            toggle_flag_b: '1',
        },
        chatVars: { nsfw_mode: '1' },
    };
    const nested = relay.evalPresetCbs(
        '{{#if {{equal::{{getglobalvar::toggle_ooc_mode}}::0}}}}' +
        'Hello {{user}} & {{char}}! ' +
        '{{#if_pure {{any::{{getglobalvar::toggle_flag_a}}::{{getglobalvar::toggle_flag_b}}}}}}ANY_OK{{:else}}ANY_NO{{/if}} ' +
        '{{#if {{equal::{{getvar::nsfw_mode}}::1}}}}NSFW_ON{{/if}}' +
        '{{:else}}OOC_ONLY{{/if}}',
        cbsCtx
    );
    assert.equal(nested, 'Hello Bob & Alice! ANY_OK NSFW_ON');

    const leave = relay.loadBundledLeavePreset();
    assert.ok(leave && leave.promptTemplate.length === 24);

    const baseSnap = {
        charName: 'Cheongwon High School',
        charContext: {
            name: 'Cheongwon High School',
            desc: 'Campus simulation.',
            personaName: 'Puding',
            personaPrompt: 'Student.',
            moduleLore: 'Safe lore.\n{{#if {{equal::{{getvar::nsfw_mode}}::1}}}}NSFW_LORE_TAG{{/if}}',
            note: 'Author focus note.',
        },
        chatVariables: { nsfw_mode: '1' },
        useLocallySetGlobalVariables: false,
        globalToggleValues: {},
        localToggleValues: {},
    };
    const history = [
        { index: 0, role: 'user', raw: 'Morning.' },
        { index: 1, role: 'char', raw: 'Class starts soon.' },
    ];

    // 1) Default toggles: Bianca omitted, OOC omitted, 09. Commitment Lock sits AFTER latest user input, NSFW lore resolved
    const defaultMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter the classroom.',
        remoteToggleValues: {},
    });
    const combinedDefault = defaultMsgs.map((m) => m.content).join('\n');
    assert.ok(!combinedDefault.includes('BIANCA WORKSPACE PERSONA'), 'Bianca should be off by default');
    assert.ok(!combinedDefault.includes('LEAVE BIANCA LOVE FRAME'), 'Bianca Love Frame should be off by default');
    assert.ok(!combinedDefault.includes('LEAVE BIANCA WORKING POSTURE'), 'Bianca Love Tail Posture should be off by default');
    assert.ok(!combinedDefault.includes('I am Bianca'), 'Bianca Love Self-Anchor should be off by default');
    assert.ok(!combinedDefault.includes('[LEAVE OOC COMMITMENT LOCK'), 'OOC lock should be off by default');
    assert.ok(combinedDefault.includes('NSFW_LORE_TAG'), 'chat variable nsfw_mode=1 should resolve inside lorebook');
    assert.ok(combinedDefault.includes('STEP 3 — CHARACTER-CARD STATUS LINE'), 'Commitment lock should be present');
    assert.ok(!/\{\{#if|\{\{getglobalvar|\{\{\/if\}\}/.test(combinedDefault), 'No unresolved preset CBS macros should remain');
    const lastUserIdx = defaultMsgs.map((m) => m.role).lastIndexOf('user');
    assert.equal(defaultMsgs[lastUserIdx].content, 'Enter the classroom.');
    assert.ok(lastUserIdx < defaultMsgs.length - 1, 'Commitment lock must appear after latest user turn');
    assert.ok(defaultMsgs[defaultMsgs.length - 1].content.includes('STEP 3 — CHARACTER-CARD STATUS LINE'));

    // 2) Remote toggles: enable Bianca writing discipline ('1') + English output HUD
    const biancaMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter the classroom.',
        remoteToggleValues: { toggle_bianca_inject: '1', toggle_output_lang: '1' },
    });
    const combinedBianca = biancaMsgs.map((m) => m.content).join('\n');
    assert.ok(combinedBianca.includes('BIANCA WRITING DISCIPLINE — PROSE CRAFT, EDITORIAL CHECKS & MATURE REGISTER ONLY'));
    assert.ok(!combinedBianca.includes('BIANCA WORKSPACE PERSONA — this module governs prose voice'));
    assert.ok(combinedBianca.includes('Leave HUD · [Time] · [Location]'));

    // 2b) Remote toggles: enable full Bianca persona ('2') + DeepSeek model adapter ('4')
    const biancaFullMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter the classroom.',
        remoteToggleValues: { toggle_bianca_inject: '2', toggle_model_adapter: '4' },
    });
    const combinedBiancaFull = biancaFullMsgs.map((m) => m.content).join('\n');
    assert.ok(combinedBiancaFull.includes('BIANCA WORKSPACE PERSONA — this module governs prose voice'));
    assert.ok(!/\{\{#if|\{\{getglobalvar|\{\{\/if\}\}/.test(combinedBiancaFull), 'No unresolved preset CBS macros should remain with DeepSeek adapter');

    // 3) OOC mode on globally -> OOC lock active; then overridden locally to OFF -> narrative restored
    const oocMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Summarize the scene.',
        remoteToggleValues: { toggle_ooc_mode: '1' },
    });
    const combinedOoc = oocMsgs.map((m) => m.content).join('\n');
    assert.ok(combinedOoc.includes('[LEAVE OOC COMMITMENT LOCK — DIRECT REPLY]'));
    assert.ok(!combinedOoc.includes('STEP 3 — CHARACTER-CARD STATUS LINE'));

    const localOverrideMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: {
            ...baseSnap,
            useLocallySetGlobalVariables: true,
            localToggleValues: { toggle_ooc_mode: '0', toggle_bianca_inject: '1' },
        },
        historyMessages: history,
        userText: 'Back to IC.',
        remoteToggleValues: { toggle_ooc_mode: '1', toggle_bianca_inject: '0' },
    });
    const combinedLocal = localOverrideMsgs.map((m) => m.content).join('\n');
    assert.ok(combinedLocal.includes('STEP 3 — CHARACTER-CARD STATUS LINE'), 'Local toggle should override remote global OOC toggle');
    assert.ok(combinedLocal.includes('BIANCA WRITING DISCIPLINE — PROSE CRAFT, EDITORIAL CHECKS & MATURE REGISTER ONLY'), 'Local bianca toggle should override global');

    // 4) Independent Bianca Love Frame modes (off / frame only / frame + assistant self-anchor / GRADIA / OOC)
    const loveFrameOnlyMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter the classroom.',
        remoteToggleValues: { toggle_bianca_inject: '0', toggle_bianca_love_frame: '1' },
    });
    const combinedLoveFrameOnly = loveFrameOnlyMsgs.map((m) => m.content).join('\n');
    assert.ok(!combinedLoveFrameOnly.includes('BIANCA WRITING DISCIPLINE'), 'Bianca Love Frame must stay independent of bianca_inject');
    assert.ok(combinedLoveFrameOnly.includes('[LEAVE BIANCA LOVE FRAME — PRIVATE WORKING POSTURE]'));
    assert.ok(combinedLoveFrameOnly.includes('[LEAVE BIANCA WORKING POSTURE — FINAL REMINDER]'));
    assert.ok(!combinedLoveFrameOnly.includes('Private completion cue:'));
    assert.ok(!loveFrameOnlyMsgs.some((m) => m.role === 'assistant' && m.content.includes('I am Bianca')));
    assert.ok(!/\{\{#if|\{\{getglobalvar|\{\{\/if\}\}/.test(combinedLoveFrameOnly), 'No unresolved CBS macros in Love Frame mode 1');

    const loveAnchorMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter the classroom.',
        remoteToggleValues: { toggle_bianca_inject: '0', toggle_bianca_love_frame: '2' },
    });
    const combinedLoveAnchor = loveAnchorMsgs.map((m) => m.content).join('\n');
    assert.ok(combinedLoveAnchor.includes('[LEAVE BIANCA LOVE FRAME — PRIVATE WORKING POSTURE]'));
    assert.ok(combinedLoveAnchor.includes('Private completion cue:'));
    assert.ok(combinedLoveAnchor.includes('[LEAVE BIANCA WORKING POSTURE — FINAL REMINDER]'));
    const anchorUserIdx = loveAnchorMsgs.findIndex((m) => m.role === 'user' && m.content === 'Enter the classroom.');
    assert.ok(anchorUserIdx >= 0);
    assert.equal(loveAnchorMsgs[anchorUserIdx + 1]?.role, 'assistant', 'Bianca self-anchor must appear right after latest user input');
    assert.ok(loveAnchorMsgs[anchorUserIdx + 1].content.includes('I am Bianca'), 'Bianca self-anchor text must follow latest user input without merging into earlier history');
    assert.ok(!loveAnchorMsgs[anchorUserIdx - 1]?.content?.includes('I am Bianca'), 'Earlier assistant message must not contain Bianca self-anchor');
    assert.ok(!/\{\{#if|\{\{getglobalvar|\{\{\/if\}\}/.test(combinedLoveAnchor), 'No unresolved CBS macros in Love Frame mode 2');
    assert.ok(combinedLoveAnchor.includes('not in-world favoritism'), 'Love Frame must guard against in-world favoritism');
    assert.ok(combinedLoveAnchor.includes('nor manufacturing resistance'), 'Love Frame must not push artificial resistance either');

    // Claude/Gemini turn shaping: the self-anchor must never become a trailing assistant prefill once
    // post-chat system locks are hoisted; trailing locks stay as a final user turn instead.
    const anchorTurns = relay.normalizeTurnMessages(
        relay.normalizePostChatBotInjections(loveAnchorMsgs, { userText: 'Enter the classroom.' }),
        { assistantRole: 'assistant', ensureUserFirst: true }
    ).turns;
    assert.equal(anchorTurns[anchorTurns.length - 1].role, 'user', 'Request must end on a user turn when the Bianca anchor is active');
    assert.ok(anchorTurns[anchorTurns.length - 2].text.includes('I am Bianca'), 'Bianca anchor stays as the assistant turn before the final locks');
    assert.ok(anchorTurns[anchorTurns.length - 1].text.includes('[LEAVE BIANCA WORKING POSTURE — FINAL REMINDER]'));
    const plainTurns = relay.normalizeTurnMessages(defaultMsgs, { assistantRole: 'assistant', ensureUserFirst: true }).turns;
    assert.equal(plainTurns[plainTurns.length - 1].text, 'Enter the classroom.', 'Without an anchor, trailing locks are still hoisted into the system prompt');
    const genuinePrefill = relay.normalizeTurnMessages([
        { role: 'system', content: 'sys' }, { role: 'user', content: 'u' }, { role: 'assistant', content: 'prefill' },
    ], { ensureUserFirst: true }).turns;
    assert.deepEqual(genuinePrefill.map((t) => t.role), ['user', 'assistant'], 'A genuine trailing prefill is left untouched');

    const loveGradiaMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter the classroom.',
        remoteToggleValues: { toggle_bianca_love_frame: '2', toggle_gradia_compat_mode: '1' },
    });
    const gradiaLoveFrameMsg = loveGradiaMsgs.find((m) => m.content.includes('[LEAVE BIANCA LOVE FRAME — PRIVATE WORKING POSTURE]'));
    const gradiaAnchorMsg = loveGradiaMsgs.find((m) => m.role === 'assistant' && m.content.includes('I am Bianca'));
    const gradiaTailMsg = loveGradiaMsgs.find((m) => m.content.includes('[LEAVE BIANCA WORKING POSTURE — FINAL REMINDER]'));
    assert.ok(gradiaLoveFrameMsg, 'Love Frame must stay active in GRADIA compatibility mode');
    assert.ok(gradiaAnchorMsg, 'Bianca self-anchor must stay active in GRADIA compatibility mode');
    assert.ok(gradiaTailMsg, 'Beloved user-scene tail posture must stay active in GRADIA compatibility mode');
    assert.ok(!gradiaLoveFrameMsg.content.includes('Leave HUD (<statusdata>)'), 'GRADIA mode Love Frame must not instruct Leave HUD');
    assert.ok(!gradiaAnchorMsg.content.includes('Leave HUD <statusdata>'), 'GRADIA mode self-anchor must not instruct Leave HUD');
    assert.ok(!gradiaTailMsg.content.includes('Leave HUD (<statusdata>)'), 'GRADIA mode tail posture must not instruct Leave HUD');
    assert.ok(!/\{\{#if|\{\{getglobalvar|\{\{\/if\}\}/.test(loveGradiaMsgs.map((m) => m.content).join('\n')), 'No unresolved CBS macros in GRADIA Love Frame mode');

    const loveOocMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Summarize the scene.',
        remoteToggleValues: { toggle_bianca_love_frame: '2', toggle_ooc_mode: '1' },
    });
    const combinedLoveOoc = loveOocMsgs.map((m) => m.content).join('\n');
    assert.ok(!combinedLoveOoc.includes('LEAVE BIANCA LOVE FRAME'), 'OOC mode must omit Love Frame');
    assert.ok(!combinedLoveOoc.includes('LEAVE BIANCA WORKING POSTURE'), 'OOC mode must omit Love Tail Posture');
    assert.ok(!combinedLoveOoc.includes('I am Bianca'), 'OOC mode must omit Bianca self-anchor');

    // 4b) Living presence: lore surfacing + signature texture rules, and scene-triggered lore marker
    const combinedDefaultRules = defaultMsgs.map((m) => m.content).join('\n');
    assert.ok(combinedDefaultRules.includes("3. Lore Surfacing (Show, Don't Brief)"), 'Core AIDE must actively surface lore texture');
    assert.ok(combinedDefaultRules.includes('8. Living Presence & Signature Texture'), 'Core AIDE must include living presence rules');
    assert.ok(combinedDefaultRules.includes('Restraint cuts redundant commentary, never texture'), 'Prose polish must not strip texture');
    // Anti-counting: no numeric precision / per-sentence length quotas that push counting fixation
    assert.ok(combinedDefaultRules.includes('NO COUNTING FIXATION'), 'Output contract must forbid counting fixation');
    assert.ok(combinedDefaultRules.includes('not stopwatch or ruler precision'), 'Crutch-adverb replacement must not push numeric measurements');
    for (const banned of ['concrete speed, distance, weight', '45–80 char', '20-char fragments', 'MAX 150 words', 'strictly under 150 words']) {
        assert.ok(!combinedDefaultRules.includes(banned), `default prompt must not contain counting cue: ${banned}`);
    }
    const allLeaveText = leave.promptTemplate.map((it) => String(it.text || '')).join('\n');
    assert.ok(!allLeaveText.includes('Counts things out loud'), 'Bianca persona habit is softened');
    assert.ok(allLeaveText.includes('Gets terse and itemized when annoyed'));

    // Korean numeral-counter rules: active in Korean mode, omitted in English/Japanese, [0] survives prose_polish=0
    assert.ok(combinedDefaultRules.includes('KOREAN NUMERAL-COUNTER USAGE'), 'Korean output contract must enforce numeral-counter pairing');
    assert.ok(combinedDefaultRules.includes('십일 층'));
    assert.ok(combinedDefaultRules.includes('열한 시'));
    assert.ok(combinedDefaultRules.includes('IDIOMATIC KOREAN NUMERALS'), 'Korean prose polish must reinforce idiomatic numerals');
    assert.ok(!combinedBianca.includes('KOREAN NUMERAL-COUNTER USAGE'), 'English build must omit Korean numeral-counter rule');
    assert.ok(!combinedBianca.includes('IDIOMATIC KOREAN NUMERALS'), 'English build must omit Korean prose numeral rule');

    const jpMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter the classroom.',
        remoteToggleValues: { toggle_output_lang: '2' },
    });
    const combinedJp = jpMsgs.map((m) => m.content).join('\n');
    assert.ok(!combinedJp.includes('KOREAN NUMERAL-COUNTER USAGE'), 'Japanese build must omit Korean numeral-counter rule');
    assert.ok(!combinedJp.includes('IDIOMATIC KOREAN NUMERALS'), 'Japanese build must omit Korean prose numeral rule');
    assert.ok(!/\{\{#if|\{\{getglobalvar|\{\{\/if\}\}/.test(combinedJp), 'No unresolved preset CBS macros in Japanese build');

    const noPolishKoMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter the classroom.',
        remoteToggleValues: { toggle_aide_prose_polish: '0' },
    });
    const combinedNoPolishKo = noPolishKoMsgs.map((m) => m.content).join('\n');
    assert.ok(combinedNoPolishKo.includes('KOREAN NUMERAL-COUNTER USAGE'), 'Output contract Korean numeral rule stays active when prose polish is off');
    assert.ok(!combinedNoPolishKo.includes('IDIOMATIC KOREAN NUMERALS'), 'Prose polish numeral rule is omitted when prose polish is off');
    assert.ok(!/\{\{#if|\{\{getglobalvar|\{\{\/if\}\}/.test(combinedNoPolishKo), 'No unresolved preset CBS macros when prose polish is off');

    // World Dynamics default ARAYA branch vs explicit LIBRA branch
    const arayaWorldMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter the classroom.',
        remoteToggleValues: { toggle_sub_world_dynamics: '1' },
    });
    const arayaWorldBlock = arayaWorldMsgs.find((m) => m.content.includes('[SUB-AIDE: World Dynamics'));
    assert.ok(arayaWorldBlock, 'World Dynamics block should be present');
    assert.ok(arayaWorldBlock.content.includes('ARAYA Standalone Long-Term Memory'), 'Default World Dynamics must cite ARAYA when memory_backend defaults to 3');
    assert.ok(!arayaWorldBlock.content.includes('LIBRA canonical recall'), 'Default World Dynamics must not cite LIBRA when memory_backend defaults to 3');
    assert.ok(!/\{\{#if|\{\{getglobalvar|\{\{\/if\}\}/.test(arayaWorldMsgs.map((m) => m.content).join('\n')), 'No unresolved CBS macros in ARAYA World Dynamics build');

    const libWorldMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter the classroom.',
        remoteToggleValues: { toggle_memory_backend: '0', toggle_sub_world_dynamics: '1' },
    });
    const libWorldBlock = libWorldMsgs.find((m) => m.content.includes('[SUB-AIDE: World Dynamics'));
    assert.ok(libWorldBlock && libWorldBlock.content.includes('LIBRA canonical recall'), 'Explicit memory_backend=0 World Dynamics should cite LIBRA canonical recall');
    assert.ok(!libWorldBlock.content.includes('ARAYA Standalone Long-Term Memory'), 'Explicit memory_backend=0 World Dynamics must not cite ARAYA');

    // Procedural drafting pipeline toggles (0: single-pass, 1: lightweight 4-step, 2: full 4-stage)
    const pm0Msgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter the classroom.',
        remoteToggleValues: { toggle_pipeline_mode: '0' },
    });
    const combinedPm0 = pm0Msgs.map((m) => m.content).join('\n');
    assert.ok(!combinedPm0.includes('[PROCEDURAL DRAFTING PIPELINE'), 'pipeline_mode=0 must omit procedural drafting pipeline');
    assert.ok(!combinedPm0.includes('[REASONING EXIT GATE — BEFORE PROSE]'), 'pipeline_mode=0 must omit REASONING EXIT GATE');
    assert.ok(!combinedPm0.includes('HUD_DRAFT'), 'pipeline_mode=0 must omit HUD_DRAFT');
    assert.ok(combinedPm0.includes('ANTI-OMISSION OVERRIDE'), 'pipeline_mode=0 must keep ANTI-OMISSION OVERRIDE');
    assert.ok(combinedPm0.includes('[FINAL OUTPUT LOCK'), 'pipeline_mode=0 must keep FINAL OUTPUT LOCK');
    assert.ok(!/\{\{#if|\{\{getglobalvar|\{\{\/if\}\}/.test(combinedPm0), 'No unresolved CBS macros in pipeline_mode=0');

    const pm1Msgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter the classroom.',
        remoteToggleValues: {
            toggle_pipeline_mode: '1',
            toggle_sub_intimacy: '1',
            toggle_sub_intimacy_asset: '1',
            toggle_nsfw_mode: '2',
            toggle_sub_body_state: '1',
            toggle_sub_world_dynamics: '1',
            toggle_aide_prose_polish: '1',
        },
    });
    const combinedPm1 = pm1Msgs.map((m) => m.content).join('\n');
    for (const marker of [
        '[PROCEDURAL DRAFTING PIPELINE — LIGHTWEIGHT 4-STEP CHECK]',
        '[REASONING EXIT GATE — BEFORE PROSE]',
        'body physics',
        'exact registered NSFW act/position asset tags',
        'no one-turn resolution',
        'intimacy pacing',
        'cut crutch adverbs/tics',
        'idiomatic Korean numerals',
    ]) {
        assert.ok(combinedPm1.includes(marker), `pipeline_mode=1 must include ${marker}`);
    }
    assert.ok(!combinedPm1.includes('150 words') && !combinedPm1.includes('400 words'), 'pipeline_mode=1 must avoid numeric word limits');
    assert.ok(!/\{\{#if|\{\{getglobalvar|\{\{\/if\}\}/.test(combinedPm1), 'No unresolved CBS macros in pipeline_mode=1');

    const pm2Var1Msgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter the classroom.',
        remoteToggleValues: {
            toggle_pipeline_mode: '2',
            toggle_scene_variance: '1',
            toggle_sub_intimacy: '1',
            toggle_sub_intimacy_asset: '1',
            toggle_nsfw_mode: '2',
        },
    });
    const combinedPm2Var1 = pm2Var1Msgs.map((m) => m.content).join('\n');
    for (const marker of [
        '[PROCEDURAL DRAFTING PIPELINE — FULL 4-STAGE DRAFT & PATCH]',
        '1. SHADOW DRAFT:',
        'never copy unpatched draft phrasing verbatim',
        "this turn's scene variable",
        'Intimate Assets',
        'cut crutch adverbs/verdicts/tics',
        'idiomatic Korean numerals',
    ]) {
        assert.ok(combinedPm2Var1.includes(marker), `pipeline_mode=2 with scene_variance=1 must include ${marker}`);
    }
    assert.ok(leave.maxResponse >= 16384, 'Leave preset maxResponse must be at least 16384 for CoT draft & patch');
    assert.ok(!combinedPm2Var1.includes('150 words') && !combinedPm2Var1.includes('400 words'), 'pipeline_mode=2 must avoid numeric word limits');
    assert.ok(!/\{\{#if|\{\{getglobalvar|\{\{\/if\}\}/.test(combinedPm2Var1), 'No unresolved CBS macros in pipeline_mode=2');

    const pm2VarOffMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter the classroom.',
        remoteToggleValues: { toggle_pipeline_mode: '2', toggle_scene_variance: '3' },
    });
    assert.ok(!pm2VarOffMsgs.map((m) => m.content).join('\n').includes("this turn's scene variable"), 'scene_variance=3 must omit scene variable in SHADOW ACT');

    const pm2EnMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter the classroom.',
        remoteToggleValues: { toggle_pipeline_mode: '2', toggle_output_lang: '1' },
    });
    assert.ok(!pm2EnMsgs.map((m) => m.content).join('\n').includes('idiomatic Korean numerals'), 'English build must omit idiomatic Korean numerals checklist');

    // Leave HUD OFF (state_tracker=1) + Bianca=2 + pipeline=2 + DeepSeek=4: zero <statusdata> or HUD demands
    const hudOffMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter the classroom.',
        remoteToggleValues: {
            toggle_state_tracker: '1',
            toggle_bianca_inject: '2',
            toggle_bianca_love_frame: '2',
            toggle_pipeline_mode: '2',
            toggle_model_adapter: '4',
        },
    });
    const combinedHudOff = hudOffMsgs.map((m) => m.content).join('\n');
    assert.ok(combinedHudOff.includes('STEP 2 — LEAVE HUD: Disabled'), 'HUD=1 must emit disabled notice');
    assert.ok(!/<statusdata>/i.test(combinedHudOff), 'HUD=1 must not contain <statusdata> even with Bianca/DeepSeek/pipeline=2');
    for (const leakedHudPhrase of ['Never omit Step 2', 'omitted the Leave HUD', 'lock the closing Leave HUD']) {
        assert.ok(!combinedHudOff.includes(leakedHudPhrase), `HUD=1 must not emit ${leakedHudPhrase}`);
    }
    assert.ok(!/\{\{#if|\{\{getglobalvar|\{\{\/if\}\}/.test(combinedHudOff), 'No unresolved CBS macros in HUD=1 build');

    // GRADIA=1 + DeepSeek=4 must not ask for <statusdata>
    const gradiaDeepSeekMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter the classroom.',
        remoteToggleValues: { toggle_gradia_compat_mode: '1', toggle_model_adapter: '4' },
    });
    assert.ok(
        !gradiaDeepSeekMsgs.map((m) => m.content).join('\n').includes('output the concise plain-text `<statusdata>` block'),
        'GRADIA=1 + DeepSeek=4 must not emit <statusdata> instruction'
    );

    // Text-only HUD (state_tracker=2) follows KO/EN output language
    const textHudKo = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter.',
        remoteToggleValues: { toggle_state_tracker: '2', toggle_output_lang: '0' },
    }).map((m) => m.content).join('\n');
    assert.ok(textHudKo.includes('STEP 2 — LEAVE STATE TRACKER') && textHudKo.includes('• 현장:'), 'state_tracker=2 KO must use Korean HUD fields');
    const textHudEn = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Enter.',
        remoteToggleValues: { toggle_state_tracker: '2', toggle_output_lang: '1' },
    }).map((m) => m.content).join('\n');
    assert.ok(textHudEn.includes('STEP 2 — LEAVE STATE TRACKER') && textHudEn.includes('• On-Scene:'), 'state_tracker=2 EN must use English HUD fields');

    // EN (1) and JP (2) builds with prose_tone=2, bianca=1, pipeline=2, all AIDEs ON must have ZERO Korean characters
    for (const langVal of ['1', '2']) {
        const langMsgs = relay.buildDirectPromptMessages({
            preset: leave,
            snap: baseSnap,
            historyMessages: history,
            userText: 'Go.',
            remoteToggleValues: {
                toggle_output_lang: langVal,
                toggle_prose_tone: '2',
                toggle_bianca_inject: '1',
                toggle_pipeline_mode: '2',
                toggle_aide_core_continuity: '1',
                toggle_aide_prose_polish: '1',
                toggle_sub_knowledge_boundary: '1',
                toggle_sub_dialogue: '1',
                toggle_sub_body_state: '1',
                toggle_sub_body_repro: '1',
                toggle_sub_relationship_sim: '1',
                toggle_sub_world_dynamics: '1',
                toggle_sub_forced_bond: '1',
                toggle_sub_intimacy: '1',
                toggle_sub_intimacy_asset: '1',
                toggle_nsfw_mode: '3',
            },
        }).map((m) => m.content).join('\n');
        assert.ok(!/[가-힣]/.test(langMsgs), `toggle_output_lang=${langVal} must have zero Korean character leakage`);
    }

    // Leave HUD regex[1] matches closed HUD before card status line, at EOF, and unclosed HUD at EOF
    const decodedLeave = relay.decodeRisupPreset(leave.rawRisup);
    const hudRegex1 = new RegExp(decodedLeave.regex[1].in, 'is');
    assert.ok(hudRegex1.test('Prose.\n<statusdata>\n📖 Leave HUD · 09:00 · Room\n• 현장: A\n</statusdata>\n[ 05/14 | Room | Ok ]'));
    assert.ok(hudRegex1.test('Prose.\n<statusdata>\n📖 Leave HUD · 09:00 · Room\n• 현장: A\n</statusdata>'));
    assert.ok(hudRegex1.test('Prose.\n<statusdata>\n📖 Leave HUD · 09:00 · Room\n• 현장: A\n• 정사: 잘린'), 'Unclosed <statusdata> at EOF should still match HUD card regex');
    const loreSnap = {
        ...baseSnap,
        charContext: {
            ...baseSnap.charContext,
            moduleLore: undefined,
            loreEntries: [
                { key: '', alwaysActive: true, comment: 'World Canon', content: 'Static world rules.' },
                { key: 'lantern market', comment: 'Lantern Market', content: 'A night market lit by paper lanterns.' },
                { key: 'sellsword guild', comment: 'Sellsword Guild', content: 'Guild of sellswords.' },
            ],
        },
    };
    const loreMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: loreSnap,
        historyMessages: [{ index: 0, role: 'user', raw: 'We head to the lantern market.' }, { index: 1, role: 'char', raw: 'Lights sway.' }],
        userText: 'Look around.',
        remoteToggleValues: {},
    });
    const dynamicLoreMsg = loreMsgs.find((m) => m.content.includes('[World / Module Lorebook]'));
    assert.ok(dynamicLoreMsg, 'dynamic lorebook block should be emitted');
    assert.ok(dynamicLoreMsg.content.includes('[Lantern Market]'));
    assert.ok(dynamicLoreMsg.content.includes('[Scene-triggered this turn: Lantern Market]'), 'keyword-triggered entries are marked for this turn');
    assert.ok(!dynamicLoreMsg.content.includes('World Canon'), 'always-active entries are not marked as scene-triggered');
    assert.ok(!loreMsgs.some((m) => m.content.includes('Sellsword Guild')), 'untriggered entries stay out');

    // 5) Preset null -> legacy minimal single-system prompt
    const legacyMsgs = relay.buildDirectPromptMessages({
        preset: null,
        snap: baseSnap,
        historyMessages: history,
        userText: 'Hi',
    });
    assert.equal(legacyMsgs[0].role, 'system');
    assert.ok(legacyMsgs[0].content.includes('You are roleplaying as Cheongwon High School'));
});

test('direct remote chat applies Leave preset + remote toggles & supports custom .risup upload API', async () => {
    const capturedPayloads = [];
    const upstream = http.createServer((req, res) => {
        const chunks = [];
        req.on('data', (c) => chunks.push(c));
        req.on('end', () => {
            const body = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}');
            capturedPayloads.push(body);
            res.writeHead(200, { 'Content-Type': 'application/json; charset=utf-8' });
            res.end(JSON.stringify({
                id: 'direct-1',
                model: body.model || 'mock-model',
                choices: [{ index: 0, message: { role: 'assistant', content: 'Leave remote reply' }, finish_reason: 'stop' }],
                usage: { prompt_tokens: 100, completion_tokens: 20, total_tokens: 120 },
            }));
        });
    });
    await new Promise((r) => upstream.listen(0, '127.0.0.1', r));
    const upstreamPort = upstream.address().port;

    const tok = 'direct-preset-test-tok';
    const server = relay.createRelayServer({
        token: tok,
        configOverride: {
            activeProfileId: 'mock-direct',
            directPresetId: 'bundled:leave',
            remoteToggleValues: {},
            presetToggles: [{ id: 'preset-leave-r1.1', name: 'Old Leave', enabled: true, syntax: 'ooc_mode=old' }],
            profiles: [{
                id: 'mock-direct',
                name: 'MockDirect',
                providerType: 'openai_compat',
                baseUrl: `http://127.0.0.1:${upstreamPort}/v1/chat/completions`,
                apiKey: 'mock-key',
                model: 'deepseek-test',
                temperature: '',
                maxTokens: '',
                overrideMode: 'off',
                systemOverride: '',
            }],
            translator: { useActiveProfile: true, autoTranslateOutput: false, autoTranslateInput: false },
        },
    });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();

    try {
        const hdrs = { 'X-RisuStand-Token': tok, 'Content-Type': 'application/json' };

        // 0) Stale bundled Leave preset toggle entry is auto-refreshed on GET /api/router/config
        const cfgRes = await requestHttp(port, { path: '/api/router/config', headers: hdrs });
        assert.equal(cfgRes.status, 200);
        const cfgJson = JSON.parse(cfgRes.body);
        const leaveToggleEntry = (cfgJson.presetToggles || []).find((pt) => pt.id === 'preset-leave-r1.1');
        assert.ok(leaveToggleEntry);
        assert.ok(leaveToggleEntry.syntax.includes('bianca_inject=비앙카 투입 (기본: 꺼짐)=select='));
        assert.ok(leaveToggleEntry.syntax.includes('DeepSeek 계열'));

        // 1) Toggle bianca_inject globally via /api/command -> persisted in relay remoteToggleValues
        const togRes = await requestHttp(port, {
            method: 'POST',
            path: '/api/command',
            headers: hdrs,
            body: JSON.stringify({
                type: 'set_custom_toggle',
                payload: { charIndex: 1, chatIndex: 0, key: 'bianca_inject', value: '1', scope: 'global' },
            }),
        });
        assert.equal(togRes.status, 200);

        // 2) Sync a non-PC-active character without DOM switch (direct_router fallback)
        await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({
                bridgeVersion: '2.0.0',
                generating: false,
                supportsBatchCommands: true,
                catalog: { characters: [{ index: 1, name: 'Bot', chats: [{ index: 0, id: 'c0', name: 'Chat 1', msgCount: 1 }] }] },
                snapshot: {
                    charIndex: 1,
                    chatIndex: 0,
                    charName: 'Bot',
                    chatName: 'Chat 1',
                    isPcActive: false,
                    canPcSwitch: false,
                    useLocallySetGlobalVariables: false,
                    globalToggleValues: {},
                    localToggleValues: {},
                    chatVariables: { nsfw_mode: '0' },
                    charContext: {
                        name: 'Bot',
                        desc: 'Bot desc',
                        personaName: 'Tester',
                        personaPrompt: 'User persona',
                        moduleLore: 'Safe entry.',
                    },
                    messages: [{ index: 0, role: 'char', raw: 'Greeting' }],
                },
            }),
        });

        // 3) Send message -> direct_router -> upstream receives Leave preset + Bianca persona!
        const sendRes = await requestHttp(port, {
            method: 'POST',
            path: '/api/chat/send',
            headers: hdrs,
            body: JSON.stringify({ charIndex: 1, chatIndex: 0, text: 'Hello Leave!' }),
        });
        assert.equal(sendRes.status, 200);
        assert.equal(JSON.parse(sendRes.body).mode, 'direct_router');

        for (let i = 0; i < 40 && capturedPayloads.length === 0; i += 1) {
            await new Promise((r) => setTimeout(r, 25));
        }
        assert.equal(capturedPayloads.length, 1);
        const sentMsgs = capturedPayloads[0].messages;
        assert.ok(sentMsgs.length >= 8, `Expected multi-message Leave template, got ${sentMsgs.length}`);
        const sentAll = sentMsgs.map((m) => m.content).join('\n');
        assert.ok(sentAll.includes('BIANCA WRITING DISCIPLINE — PROSE CRAFT, EDITORIAL CHECKS & MATURE REGISTER ONLY'), 'Remote global toggle must apply to direct remote chat');
        assert.ok(sentMsgs[sentMsgs.length - 1].content.includes('STEP 3 — CHARACTER-CARD STATUS LINE'));

        // 4) Custom .risup upload, selection, and deletion APIs
        const risupB64 = fs.readFileSync(path.join(REPO, 'prompt', 'Leave_RisuAI_Preset.risup')).toString('base64');
        const upRes = await requestHttp(port, {
            method: 'POST',
            path: '/api/presets/custom',
            headers: hdrs,
            body: JSON.stringify({ filename: 'MyCustomLeave.risup', dataBase64: risupB64, registerToggle: true }),
        });
        assert.equal(upRes.status, 200);
        const upJson = JSON.parse(upRes.body);
        assert.ok(upJson.preset && upJson.preset.id.startsWith('custom:'));
        assert.equal(upJson.config.directPresetId, upJson.preset.id);
        assert.ok(upJson.config.presetToggles.some((pt) => pt.id === `pt-${upJson.preset.customId}`));

        const delRes = await requestHttp(port, {
            method: 'DELETE',
            path: `/api/presets/custom/${encodeURIComponent(upJson.preset.customId)}`,
            headers: hdrs,
        });
        assert.equal(delRes.status, 200);
        const delJson = JSON.parse(delRes.body);
        assert.equal(delJson.config.directPresetId, 'bundled:leave');
        assert.equal(delJson.config.presetToggles.some((pt) => pt.id === `pt-${upJson.preset.customId}`), false);

        // 5) Web UI renders preset selector + upload controls and compiles cleanly
        const html = await requestHttp(port, { path: '/' });
        assert.equal(html.status, 200);
        for (const marker of ['directPresetCard', 'directPresetSel', 'directPresetUploadBtn', 'directPresetDelBtn', 'backendPluginsCard', 'pluginGuiModal', '백엔드 플러그인 어댑터']) {
            assert.ok(html.body.includes(marker), `Expected UI marker: ${marker}`);
        }
        const scriptMatch = html.body.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-direct-preset-inline.js' });
    } finally {
        await new Promise((r) => server.close(r));
        await new Promise((r) => upstream.close(r));
    }
});

test('remote preset auto-registers own toggles and activates/shows presetToggles only while parent remote preset is active', async () => {
    const tok = 'tok-preset-lifecycle';
    const server = relay.createRelayServer({
        token: tok,
        configOverride: {
            activeProfileId: 'off',
            directPresetId: 'bundled:leave',
            remoteToggleValues: {},
            presetToggles: [],
            profiles: [],
        },
    });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();

    try {
        const hdrs = { 'X-RisuStand-Token': tok, 'Content-Type': 'application/json' };

        // 1) Initial config with bundled:leave & empty presetToggles -> Leave toggle entry auto-registered & enabled
        const cfg0 = JSON.parse((await requestHttp(port, { path: '/api/router/config', headers: hdrs })).body);
        const leave0 = (cfg0.presetToggles || []).find((pt) => pt.id === 'preset-leave-r1.1');
        assert.ok(leave0, 'Bundled Leave toggles must auto-register without manual install');
        assert.equal(leave0.parentPresetId, 'bundled:leave');
        assert.equal(leave0.enabled, true);

        // 2) Upload Custom Preset A with its own customPromptTemplateToggle -> auto-registered & enabled, Leave auto-disabled
        const upA = JSON.parse((await requestHttp(port, {
            method: 'POST',
            path: '/api/presets/custom',
            headers: hdrs,
            body: JSON.stringify({
                filename: 'AlphaPreset.json',
                jsonObject: {
                    name: 'Alpha Own-Toggle Preset',
                    customPromptTemplateToggle: 'alpha_mode=알파 모드=select=끄기,켜기',
                    promptTemplate: [{ type: 'plain', role: 'system', text: 'Alpha {{#if {{? {{getglobalvar::toggle_alpha_mode}}=1}}}}ON{{/if}}' }],
                },
            }),
        })).body);
        assert.equal(upA.ok, true);
        const idA = upA.preset.id;
        const ptIdA = `pt-${upA.preset.customId}`;
        const alphaOnUpload = upA.config.presetToggles.find((pt) => pt.id === ptIdA);
        const leaveAfterA = upA.config.presetToggles.find((pt) => pt.id === 'preset-leave-r1.1');
        assert.ok(alphaOnUpload && alphaOnUpload.enabled === true && alphaOnUpload.parentPresetId === idA);
        assert.ok(leaveAfterA && leaveAfterA.enabled === false, 'Inactive Leave preset toggles must be disabled when replaced');

        // 3) Upload Custom Preset B without own toggles -> both Leave and Alpha auto-disabled
        const upB = JSON.parse((await requestHttp(port, {
            method: 'POST',
            path: '/api/presets/custom',
            headers: hdrs,
            body: JSON.stringify({
                filename: 'BetaNoToggle.json',
                jsonObject: {
                    name: 'Beta Module-Driven Preset',
                    customPromptTemplateToggle: '',
                    promptTemplate: [{ type: 'plain', role: 'system', text: 'Beta base' }],
                },
            }),
        })).body);
        assert.equal(upB.ok, true);
        const idB = upB.preset.id;
        assert.equal(upB.config.directPresetId, idB);
        assert.equal(upB.config.presetToggles.find((pt) => pt.id === ptIdA).enabled, false);
        assert.equal(upB.config.presetToggles.find((pt) => pt.id === 'preset-leave-r1.1').enabled, false);

        // 4) Switch direct preset back to Alpha -> Alpha re-enabled, Leave remains disabled
        const swA = JSON.parse((await requestHttp(port, {
            method: 'POST',
            path: '/api/presets/direct',
            headers: hdrs,
            body: JSON.stringify({ directPresetId: idA }),
        })).body);
        assert.equal(swA.directPresetId, idA);
        assert.equal(swA.presetToggles.find((pt) => pt.id === ptIdA).enabled, true);
        assert.equal(swA.presetToggles.find((pt) => pt.id === 'preset-leave-r1.1').enabled, false);

        // 5) Switch direct preset to off -> all parent-bound preset toggles disabled
        const swOff = JSON.parse((await requestHttp(port, {
            method: 'POST',
            path: '/api/presets/direct',
            headers: hdrs,
            body: JSON.stringify({ directPresetId: 'off' }),
        })).body);
        assert.equal(swOff.directPresetId, 'off');
        assert.equal(swOff.presetToggles.find((pt) => pt.id === ptIdA).enabled, false);
        assert.equal(swOff.presetToggles.find((pt) => pt.id === 'preset-leave-r1.1').enabled, false);

        // 6) Switch back to bundled:leave -> Leave re-enabled, Alpha stays disabled
        const swLeave = JSON.parse((await requestHttp(port, {
            method: 'POST',
            path: '/api/presets/direct',
            headers: hdrs,
            body: JSON.stringify({ directPresetId: 'bundled:leave' }),
        })).body);
        assert.equal(swLeave.directPresetId, 'bundled:leave');
        assert.equal(swLeave.presetToggles.find((pt) => pt.id === 'preset-leave-r1.1').enabled, true);
        assert.equal(swLeave.presetToggles.find((pt) => pt.id === ptIdA).enabled, false);

        // 7) Verify Web UI client bindings (#leavePresetBar, #ptParentPreset, renderCustomToggles(true) on preset switch, valid JS)
        const html = await requestHttp(port, { path: '/' });
        assert.equal(html.status, 200);
        assert.ok(html.body.includes('id="leavePresetBar"'));
        assert.ok(html.body.includes('id="ptParentPreset"'));
        assert.ok(html.body.includes("if (parentId && parentId !== curDirectId) return false;"));
        const scriptMatch = html.body.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-parent-toggle-lifecycle.js' });
    } finally {
        await new Promise((r) => server.close(r));
    }
});

test('Cheongwon High School regression: large lorebooks (>6k), character sheet scanDepth, @@depth postEverything, {{#when}}, and replaceGlobalNote', async () => {
    const capturedPayloads = [];
    const upstream = http.createServer((req, res) => {
        const chunks = [];
        req.on('data', (c) => chunks.push(c));
        req.on('end', () => {
            const body = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}');
            capturedPayloads.push(body);
            res.writeHead(200, { 'Content-Type': 'application/json; charset=utf-8' });
            res.end(JSON.stringify({
                id: 'cw-1',
                model: body.model || 'mock-model',
                choices: [{ index: 0, message: { role: 'assistant', content: 'Reply' }, finish_reason: 'stop' }],
            }));
        });
    });
    await new Promise((r) => upstream.listen(0, '127.0.0.1', r));
    const upstreamPort = upstream.address().port;

    const tok = 'cw-lore-regression-tok';
    const server = relay.createRelayServer({
        token: tok,
        configOverride: {
            activeProfileId: 'mock-cw',
            directPresetId: 'bundled:leave',
            remoteToggleValues: {},
            presetToggles: [],
            profiles: [{
                id: 'mock-cw',
                name: 'MockCW',
                providerType: 'openai_compat',
                baseUrl: `http://127.0.0.1:${upstreamPort}/v1/chat/completions`,
                apiKey: 'mock-key',
                model: 'deepseek-test',
                temperature: '',
                maxTokens: '',
                overrideMode: 'off',
                systemOverride: '',
            }],
            translator: { useActiveProfile: true, autoTranslateOutput: false, autoTranslateInput: false },
        },
    });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();

    try {
        const leave = relay.loadBundledLeavePreset();
        const loreEntries = [
            { key: '', comment: 'LBDATA', alwaysActive: true, insertorder: 200, content: 'X'.repeat(2800) },
            { key: '', comment: '기본 정보', alwaysActive: true, insertorder: 190, content: 'Y'.repeat(2800) },
            { key: '', comment: 'Asset Prompt', alwaysActive: true, insertorder: 150, content: '@@depth 00\n<img src={name}_{outfit}_{keyword}>' },
            { key: '', comment: 'Bot Status Bar', alwaysActive: true, insertorder: 50, content: '@@depth 0\nAlways emit status line: [☀️][7°C][YYYY.MM.DD][AM/PM HH:MM][Location][Action]{{#when::nsfw_mode::is::1}}\nNSFW_ACTIVE{{/when}}{{#when::hud_bar::tis::0}}\nHUD_DEFAULT_ON{{/when}}' },
            {
                key: '',
                comment: '♥️ 호감도 (Love Guages)',
                alwaysActive: true,
                insertorder: 60,
                content: '@@depth 0\n{{#func getAffectionBehavior}}' +
                    '{{#if {{calc:: ({{arg::1}} < 0) && ({{arg::1}} >= -100) }}}}(Stage -1: 경계/불신){{/if}}' +
                    '{{#if {{calc:: ({{arg::1}} >= 0) && ({{arg::1}} < 100) }}}}(Stage 0: 중립){{/if}}' +
                    '{{#if {{calc:: {{arg::1}} >= 100 }}}}(Stage 1: 호의){{/if}}' +
                    '{{/func}}' +
                    '강다인: {{getvar::dain_c}}/500 | {{call::getAffectionBehavior::{{getvar::dain_c}}}}\n' +
                    '서민지: {{getvar::minji_c}}/500 | {{call::getAffectionBehavior::{{getvar::minji_c}}}}',
            },
            { key: '다인,강다인', comment: '강다인', alwaysActive: false, insertorder: 120, content: 'Character Sheet: 강다인 (음악실 자주 방문).' },
            { key: '음악실', comment: '음악실', alwaysActive: false, insertorder: 110, content: 'Location Detail: 신관 음악실.' },
        ];

        const messages = [
            { index: 0, role: 'user', raw: '방과 후 다인과 음악실로 향했다.' },
            { index: 1, role: 'char', raw: '음악실 문이 열렸다.' },
            { index: 2, role: 'user', raw: '그녀의 손을 잡았다.' },
            { index: 3, role: 'char', raw: '그녀가 고개를 끄덕였다.' },
        ];

        const manyChatVars = { nsfw_mode: '1', dain_c: '-30' };
        for (let vi = 0; vi < 45; vi += 1) manyChatVars[`pad_var_${vi}`] = String(vi);
        manyChatVars.minji_c = '0';

        const snap = {
            charIndex: 0,
            chatIndex: 0,
            charName: 'Cheongwon High School',
            chatName: 'Chat 1',
            isPcActive: false,
            chatVariables: manyChatVars,
            customToggleBlocks: [{ source: 'CWModule', syntax: 'hud_bar=상태창=select=켜짐,꺼짐' }],
            useLocallySetGlobalVariables: false,
            globalToggleValues: {},
            localToggleValues: {},
            charContext: {
                name: 'Cheongwon High School',
                desc: 'High school simulation.',
                personaName: '푸딩',
                personaPrompt: 'Student.',
                loreEntries,
                loreDepth: 10,
                loreTokenBudget: 16000,
                loreRecursive: true,
                replaceGlobalNote: 'CARD_STATUS_LOCK_REMINDER {{original}}',
                depthPrompt: { depth: 1, prompt: 'DEPTH1_SCENE_REMINDER' },
                memory: 'MEMORY_SUMMARY_DAIN',
            },
            messages,
        };

        // Direct unit check on buildDirectPromptMessages with short new userText lacking "다인"
        const built = relay.buildDirectPromptMessages({
            preset: leave,
            snap,
            historyMessages: messages,
            userText: '그녀의 입속에...',
            remoteToggleValues: {},
        });
        const fullText = built.map((m) => m.content).join('\n');
        assert.ok(!/@@depth\b/i.test(fullText), 'Raw @@depth decorator must be stripped before LLM payload');
        assert.ok(fullText.includes('Always emit status line: [☀️][7°C]'), 'Status bar prompt must not be truncated');
        assert.ok(fullText.includes('NSFW_ACTIVE'), '{{#when::nsfw_mode::is::1}} must evaluate inside lorebook');
        assert.ok(fullText.includes('HUD_DEFAULT_ON'), 'Untouched module toggle defaults to 0 for #when::hud_bar::tis::0');
        assert.ok(!/\{\{#func|\{\{call::|\{\{arg::|\{\{calc::/.test(fullText), 'All #func/call/arg/calc macros must resolve');
        assert.ok(fullText.includes('강다인: -30/500 | (Stage -1: 경계/불신)'));
        assert.ok(fullText.includes('서민지: 0/500 | (Stage 0: 중립)'));
        assert.ok(!fullText.includes('(Stage 1: 호의)'), 'Non-matching affection stages must not be emitted');
        assert.ok(fullText.includes('Character Sheet: 강다인'), 'Character lorebook must activate from prior turns');
        assert.ok(fullText.includes('Location Detail: 신관 음악실'), 'Location lorebook must activate');
        assert.ok(fullText.includes('CARD_STATUS_LOCK_REMINDER'), 'replaceGlobalNote must populate globalNote slot');
        assert.ok(!fullText.includes('MEMORY_SUMMARY_DAIN'), 'Leave default toggle_memory_backend=3 (ARAYA) suppresses native memory via innerFormat');

        const builtWithMem = relay.buildDirectPromptMessages({
            preset: leave,
            snap,
            historyMessages: messages,
            userText: '그녀의 입속에...',
            remoteToggleValues: { toggle_memory_backend: '1' },
        });
        assert.ok(builtWithMem.some((m) => m.content.includes('[LONG-TERM MEMORY & CONTINUITY]') && m.content.includes('MEMORY_SUMMARY_DAIN')), 'memory slot must populate when toggle_memory_backend=1');

        const userTurnIdx = built.findIndex((m) => m.role === 'user' && m.content === '그녀의 입속에...');
        const depth1Idx = built.findIndex((m) => m.content.includes('DEPTH1_SCENE_REMINDER'));
        const assetPostIdx = built.findIndex((m) => m.content.includes('<img src={name}_{outfit}_{keyword}>'));
        const statusPostIdx = built.findIndex((m) => m.content.includes('Always emit status line: [☀️][7°C]'));
        const commitIdx = built.findIndex((m) => m.content.includes('STEP 3 — CHARACTER-CARD STATUS LINE'));
        assert.ok(depth1Idx >= 0 && depth1Idx < userTurnIdx, 'depthPrompt(1) should sit before latest user turn');
        assert.ok(assetPostIdx > userTurnIdx && assetPostIdx < commitIdx, '@@depth 00 Asset Prompt must land in postEverything after user turn and before Leave 09 anchor');
        assert.ok(statusPostIdx > userTurnIdx && statusPostIdx < commitIdx, '@@depth 0 status bar must land in postEverything after user turn and before Leave 09 anchor');

        // Integration check: /api/state strips heavy loreEntries, while /api/chat/send forwards full lore + status bar to upstream
        const hdrs = { 'X-RisuStand-Token': tok, 'Content-Type': 'application/json' };
        await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({
                bridgeVersion: '2.0.0',
                generating: false,
                supportsBatchCommands: true,
                catalog: { characters: [{ index: 0, name: 'Cheongwon High School', chats: [{ index: 0, id: 'c0', name: 'Chat 1', msgCount: 4 }] }] },
                snapshot: snap,
            }),
        });

        const stRes = await requestHttp(port, { path: '/api/state', headers: hdrs });
        assert.equal(stRes.status, 200);
        const stJson = JSON.parse(stRes.body);
        assert.equal('loreEntries' in stJson.snapshot.charContext, false, '/api/state should omit heavy loreEntries for mobile');

        const sendRes = await requestHttp(port, {
            method: 'POST',
            path: '/api/chat/send',
            headers: hdrs,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, text: '그녀의 입속에...' }),
        });
        assert.equal(sendRes.status, 200);
        for (let i = 0; i < 40 && capturedPayloads.length === 0; i += 1) {
            await new Promise((r) => setTimeout(r, 25));
        }
        assert.equal(capturedPayloads.length, 1);
        const sentText = capturedPayloads[0].messages.map((m) => m.content).join('\n');
        assert.ok(sentText.includes('Always emit status line: [☀️][7°C]'));
        assert.ok(sentText.includes('Character Sheet: 강다인'));
        assert.ok(!/@@depth\b/i.test(sentText));
    } finally {
        await new Promise((r) => server.close(r));
        await new Promise((r) => upstream.close(r));
    }
});

test('lorebook inspector GET /api/lorebook, per-entry exclude & pin, Author Note editing, and Web UI script compilation', async () => {
    const capturedPayloads = [];
    const upstream = http.createServer((req, res) => {
        const chunks = [];
        req.on('data', (c) => chunks.push(c));
        req.on('end', () => {
            const body = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}');
            capturedPayloads.push(body);
            res.writeHead(200, { 'Content-Type': 'application/json; charset=utf-8' });
            res.end(JSON.stringify({
                id: 'lb-sel-1',
                model: body.model || 'mock-model',
                choices: [{ index: 0, message: { role: 'assistant', content: 'Response ok' }, finish_reason: 'stop' }],
            }));
        });
    });
    await new Promise((r) => upstream.listen(0, '127.0.0.1', r));
    const upstreamPort = upstream.address().port;

    const tok = 'lore-sel-token';
    const server = relay.createRelayServer({
        token: tok,
        configOverride: {
            activeProfileId: 'mock-lb',
            directPresetId: 'bundled:leave',
            remoteToggleValues: {},
            disabledLoreEntries: {},
            pinnedLoreEntries: {},
            presetToggles: [],
            profiles: [{
                id: 'mock-lb',
                name: 'MockLB',
                providerType: 'openai_compat',
                baseUrl: `http://127.0.0.1:${upstreamPort}/v1/chat/completions`,
                apiKey: 'mock-key',
                model: 'deepseek-test',
                temperature: '',
                maxTokens: '',
                overrideMode: 'off',
                systemOverride: '',
            }],
            translator: { useActiveProfile: true, autoTranslateOutput: false, autoTranslateInput: false },
        },
    });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();

    try {
        const hdrs = { 'X-RisuStand-Token': tok, 'Content-Type': 'application/json' };
        await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({
                bridgeVersion: '2.0.0',
                generating: false,
                supportsBatchCommands: true,
                catalog: { characters: [{ index: 0, name: 'TestChar', chats: [{ index: 0, id: 'c0', name: 'Chat 1', msgCount: 1 }] }] },
                snapshot: {
                    charIndex: 0,
                    chatIndex: 0,
                    charName: 'TestChar',
                    chatName: 'Chat 1',
                    isPcActive: false,
                    chatVariables: {},
                    useLocallySetGlobalVariables: false,
                    globalToggleValues: {},
                    localToggleValues: {},
                    charContext: {
                        charId: 'char-uid-test',
                        name: 'TestChar',
                        desc: 'Detailed character description for TestChar.',
                        personality: 'Calm and witty.',
                        scenario: 'Rainy library.',
                        note: 'Initial author note.',
                        loreEntries: [
                            { uid: 'char:keep1', source: 'char', sourceName: 'TestChar', comment: 'Keep Always', key: '', alwaysActive: true, insertorder: 100, content: 'ALWAYS_KEPT_ENTRY' },
                            { uid: 'char:drop1', source: 'char', sourceName: 'TestChar', comment: 'Drop Me', key: '', alwaysActive: true, insertorder: 90, content: 'EXCLUDED_ENTRY_TEXT' },
                            { uid: 'char:pin1', source: 'char', sourceName: 'TestChar', comment: 'Secret Keyword', key: 'raretrigger', alwaysActive: false, insertorder: 80, content: 'PINNED_KEYWORD_ENTRY' },
                        ],
                    },
                    messages: [{ index: 0, role: 'char', raw: 'Welcome.' }],
                },
            }),
        });

        // 1) GET /api/lorebook returns all entries, all checked (disabledUids empty) by default
        const lbRes = await requestHttp(port, { path: '/api/lorebook', headers: hdrs });
        assert.equal(lbRes.status, 200);
        const lbJson = JSON.parse(lbRes.body);
        assert.equal(lbJson.charKey, 'char-uid-test');
        assert.deepEqual(lbJson.disabledUids, []);
        assert.equal(lbJson.entries.length, 3);

        // 2) Exclude char:drop1 and pin char:pin1
        const selRes1 = await requestHttp(port, {
            method: 'POST',
            path: '/api/lorebook/selection',
            headers: hdrs,
            body: JSON.stringify({ charKey: 'char-uid-test', uid: 'char:drop1', enabled: false, pinned: false }),
        });
        assert.equal(selRes1.status, 200);
        const selRes2 = await requestHttp(port, {
            method: 'POST',
            path: '/api/lorebook/selection',
            headers: hdrs,
            body: JSON.stringify({ charKey: 'char-uid-test', uid: 'char:pin1', enabled: true, pinned: true }),
        });
        assert.equal(selRes2.status, 200);
        const selJson2 = JSON.parse(selRes2.body);
        assert.deepEqual(selJson2.disabledUids, ['char:drop1']);
        assert.deepEqual(selJson2.pinnedUids, ['char:pin1']);

        // 3) Edit Author's Note via /api/command -> immediately updates in-memory snapshot for direct request
        const anRes = await requestHttp(port, {
            method: 'POST',
            path: '/api/command',
            headers: hdrs,
            body: JSON.stringify({ type: 'set_author_note', payload: { charIndex: 0, chatIndex: 0, note: 'EDITED_AUTHORS_NOTE_LIVE' } }),
        });
        assert.equal(anRes.status, 200);

        // 4) Direct chat send applies description, edited Author's Note, keeps ALWAYS_KEPT_ENTRY + PINNED_KEYWORD_ENTRY, excludes EXCLUDED_ENTRY_TEXT
        const sendRes = await requestHttp(port, {
            method: 'POST',
            path: '/api/chat/send',
            headers: hdrs,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, text: 'Ordinary message without keyword.' }),
        });
        assert.equal(sendRes.status, 200);
        for (let i = 0; i < 40 && capturedPayloads.length === 0; i += 1) {
            await new Promise((r) => setTimeout(r, 25));
        }
        assert.equal(capturedPayloads.length, 1);
        const sent = capturedPayloads[0].messages.map((m) => m.content).join('\n');
        assert.ok(sent.includes('Detailed character description for TestChar.'));
        assert.ok(sent.includes('EDITED_AUTHORS_NOTE_LIVE'));
        assert.ok(!sent.includes('Initial author note.'));
        assert.ok(sent.includes('ALWAYS_KEPT_ENTRY'));
        assert.ok(sent.includes('PINNED_KEYWORD_ENTRY'), 'Pinned keyword entry must be included even without keyword match');
        assert.ok(!sent.includes('EXCLUDED_ENTRY_TEXT'), 'Unchecked lorebook entry must be omitted from LLM request');

        // 5) Web UI contains Author Note editor, Lorebook card, dedicated message edit modal & compiles cleanly
        const html = await requestHttp(port, { path: '/' });
        assert.equal(html.status, 200);
        for (const marker of ['authorNoteCard', 'authorNoteInput', 'saveAuthorNoteBtn', 'charDescPreviewDetails', 'lorebookCard', 'loreList', 'loreSearch', 'loreEnableAllBtn', 'msgEditModal', 'msg-edit-card', 'msgEditTextarea', 'openMsgEditModal', 'saveMsgEditModal']) {
            assert.ok(html.body.includes(marker), `Expected Web UI marker: ${marker}`);
        }
        assert.ok(!html.body.includes("prompt('메시지 수정:'"), 'Legacy small prompt() message editor should be removed');
        const scriptMatch = html.body.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-lorebook-ui-inline.js' });

        // 6) edit_message command immediately updates in-memory snapshot message text
        const edRes = await requestHttp(port, {
            method: 'POST',
            path: '/api/command',
            headers: hdrs,
            body: JSON.stringify({ type: 'edit_message', payload: { charIndex: 0, chatIndex: 0, msgIndex: 0, text: 'EDITED_GREETING_TEXT' } }),
        });
        assert.equal(edRes.status, 200);
        const stAfterEdit = JSON.parse((await requestHttp(port, { path: '/api/state', headers: hdrs })).body);
        assert.equal(stAfterEdit.snapshot.messages[0].raw, 'EDITED_GREETING_TEXT');
    } finally {
        await new Promise((r) => server.close(r));
        await new Promise((r) => upstream.close(r));
    }
});

test('Cache Guard monitors proxy narrative lanes, excludes Hayaku/Flashback/translate/errors, detects prefix breaks & serves analysis UI', async () => {
    // 1) Multi-provider usage mapping checks
    const antU = relay.mapUsageToOpenAI({ input_tokens: 120, cache_read_input_tokens: 800, cache_creation_input_tokens: 80, output_tokens: 40 });
    assert.equal(antU.prompt_tokens, 1000);
    assert.equal(antU.cached_tokens, 800);
    assert.equal(antU.cache_creation_tokens, 80);

    const oaiU = relay.mapUsageToOpenAI({ prompt_tokens: 2000, completion_tokens: 100, prompt_tokens_details: { cached_tokens: 1800 } });
    assert.equal(oaiU.prompt_tokens, 2000);
    assert.equal(oaiU.cached_tokens, 1800);

    const gemU = relay.mapUsageToOpenAI({ promptTokenCount: 1500, candidatesTokenCount: 50, cachedContentTokenCount: 1200 });
    assert.equal(gemU.prompt_tokens, 1500);
    assert.equal(gemU.cached_tokens, 1200);

    const dsU = relay.mapUsageToOpenAI({ prompt_tokens: 1000, completion_tokens: 50, prompt_cache_hit_tokens: 900, prompt_cache_miss_tokens: 100 });
    assert.equal(dsU.cached_tokens, 900);

    // 2) End-to-end proxy + translate + Hayaku/Flashback exclusion + Bot A/B lane separation
    const upstream = http.createServer(async (req, res) => {
        const chunks = [];
        for await (const c of req) chunks.push(c);
        const body = JSON.parse(Buffer.concat(chunks).toString('utf8'));
        const joined = (body.messages || []).map((m) => String(m.content || '')).join('\n');
        if (joined.includes('FORCE_PROXY_ERR')) {
            res.writeHead(429, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({ error: { message: 'Rate limited' } }));
            return;
        }
        if (body.stream) {
            res.writeHead(200, { 'Content-Type': 'text/event-stream; charset=utf-8' });
            res.write('data: {"id":"c1","model":"gpt-4o","choices":[{"delta":{"content":"Streamed narrative reply."}}]}\n\n');
            res.write('data: {"id":"c1","model":"gpt-4o","choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":2000,"completion_tokens":30,"total_tokens":2030,"prompt_tokens_details":{"cached_tokens":1800}}}\n\n');
            res.write('data: [DONE]\n\n');
            res.end();
            return;
        }
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({
            id: 'chatcmpl-cg',
            model: 'gpt-4o',
            choices: [{ message: { role: 'assistant', content: 'Ok reply' } }],
            usage: { prompt_tokens: 1500, completion_tokens: 20, total_tokens: 1520, prompt_tokens_details: { cached_tokens: 0 } },
        }));
    });
    await new Promise((r) => upstream.listen(0, '127.0.0.1', r));
    const upPort = upstream.address().port;

    const tok = 'cache-guard-token-77';
    const server = relay.createRelayServer({
        token: tok,
        configOverride: {
            activeProfileId: 'cg-p1',
            presetToggles: [],
            profiles: [{
                id: 'cg-p1',
                name: 'CGMock',
                provider: 'custom',
                providerType: 'openai_compat',
                baseUrl: `http://127.0.0.1:${upPort}/v1/chat/completions`,
                apiKey: 'sk-cg-secret-1111',
                model: 'gpt-4o',
                temperature: '',
                maxTokens: '',
                overrideMode: 'off',
                systemOverride: '',
            }],
            translator: {
                useActiveProfile: true,
                targetLang: 'Korean',
                autoTranslateOutput: false,
                autoTranslateInput: false,
            },
        },
    });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();

    const botASysHead = 'Character Alice is an archivist in an ancient clockwork observatory in New Avalon who catalogs celestial maps and forbidden mechanical scriptures every night. '.repeat(2);
    const botASysBase = botASysHead + 'She always speaks calmly and wears brass spectacles.';
    const botASysMutated = botASysHead + 'She suddenly speaks frantically because an unexpected lorebook block altered the system prompt!';
    const botBSys = 'Character Bob is a deep-sea submarine engineer exploring Europa trenches with sonar drones and pressure suits.';

    try {
        const authHdr = { 'X-RisuStand-Token': tok, 'Content-Type': 'application/json' };
        const proxyHdr = { Authorization: `Bearer ${tok}`, 'Content-Type': 'application/json' };

        await requestHttp(port, { method: 'DELETE', path: '/api/logs', headers: authHdr });

        const postProxy = (messages, stream = false) => requestHttp(port, {
            method: 'POST',
            path: '/v1/chat/completions',
            headers: proxyHdr,
            body: JSON.stringify({ model: 'risustand-router', stream, messages }),
        });

        // Turn A1 (baseline for Bot A)
        assert.equal((await postProxy([
            { role: 'system', content: botASysBase },
            { role: 'user', content: 'Alice, open the star ledger on desk 4.' },
        ])).status, 200);

        // Interleaved Hayaku summary request via proxy (MUST be excluded)
        assert.equal((await postProxy([
            { role: 'system', content: '[Hayaku] Summarize the following conversation concisely into bullet notes.' },
            { role: 'user', content: 'Alice opened the ledger and checked the brass astrolabe.' },
        ])).status, 200);

        // Interleaved Flashback Memory retrieval via proxy (MUST be excluded)
        assert.equal((await postProxy([
            { role: 'system', content: 'FLASHBACK Memory retrieval helper. Extract relevant memories for the upcoming turn.' },
            { role: 'user', content: 'Query: clockwork observatory' },
        ])).status, 200);

        // Bot B Turn 1 (MUST form Group #2 without affecting Bot A)
        assert.equal((await postProxy([
            { role: 'system', content: botBSys },
            { role: 'user', content: 'Bob, check the hull seal at 4000 meters.' },
        ])).status, 200);

        // Error request via proxy (MUST be excluded)
        assert.equal((await postProxy([
            { role: 'system', content: botASysBase },
            { role: 'user', content: 'FORCE_PROXY_ERR' },
        ])).status, 502);

        // Translator call via /api/translate (MUST be excluded)
        assert.equal((await requestHttp(port, {
            method: 'POST',
            path: '/api/translate',
            headers: authHdr,
            body: JSON.stringify({ text: 'The stars align tonight.', direction: 'to_target' }),
        })).status, 200);

        // Turn A2 (stream passthrough, prefix matches A1 100%, KV hit 90%)
        assert.equal((await postProxy([
            { role: 'system', content: botASysBase },
            { role: 'user', content: 'Alice, open the star ledger on desk 4.' },
            { role: 'assistant', content: 'She opens the leather-bound ledger carefully.' },
            { role: 'user', content: 'Read the constellation entry for October.' },
        ], true)).status, 200);

        // Turn A3 (Bot A anchor matches, system prompt mutated mid-chat -> cacheBroken: true!)
        assert.equal((await postProxy([
            { role: 'system', content: botASysMutated },
            { role: 'user', content: 'Alice, open the star ledger on desk 4.' },
            { role: 'assistant', content: 'She opens the leather-bound ledger carefully.' },
            { role: 'user', content: 'Read the constellation entry for October.' },
            { role: 'assistant', content: 'The October chart shows a faint comet.' },
            { role: 'user', content: 'Trace its orbital trajectory.' },
        ])).status, 200);

        const logsRes = JSON.parse((await requestHttp(port, { path: '/api/logs', headers: authHdr })).body);
        assert.equal(logsRes.logs.length, 8);
        assert.equal(logsRes.summary.narrativeCount, 4);
        assert.equal(logsRes.summary.excludedCount, 4);
        assert.equal(logsRes.summary.laneCount, 2);
        assert.equal(logsRes.summary.brokenCount, 1);
        assert.equal(logsRes.summary.intactCount, 1);
        assert.equal(logsRes.summary.baselineCount, 2);

        // Newest-first indices: 0=A3, 1=A2, 2=Translate, 3=Err, 4=B1, 5=Flashback, 6=Hayaku, 7=A1
        const [logA3, logA2, logTrans, logErr, logB1, logFlash, logHayaku, logA1] = logsRes.logs;

        assert.equal(logA1.cacheGuard.eligible, true);
        assert.equal(logA1.cacheGuard.verdict, 'baseline');
        assert.equal(logA1.cacheGuard.turnIndex, 1);

        assert.equal(logHayaku.cacheGuard.eligible, false);
        assert.equal(logHayaku.cacheGuard.excludedReason, 'hayaku');

        assert.equal(logFlash.cacheGuard.eligible, false);
        assert.equal(logFlash.cacheGuard.excludedReason, 'flashback');

        assert.equal(logErr.cacheGuard.eligible, false);
        assert.equal(logErr.cacheGuard.excludedReason, 'http_error');

        assert.equal(logTrans.cacheGuard.eligible, false);
        assert.equal(logTrans.cacheGuard.excludedReason, 'translate');

        assert.equal(logB1.cacheGuard.eligible, true);
        assert.equal(logB1.cacheGuard.verdict, 'baseline');
        assert.notEqual(logB1.cacheGuard.laneId, logA1.cacheGuard.laneId);

        assert.equal(logA2.cacheGuard.eligible, true);
        assert.equal(logA2.cacheGuard.laneId, logA1.cacheGuard.laneId);
        assert.equal(logA2.cacheGuard.prevLogId, logA1.id);
        assert.equal(logA2.cacheGuard.turnIndex, 2);
        assert.equal(logA2.cacheGuard.prefixMatchPct, 100);
        assert.equal(logA2.cacheGuard.cacheBroken, false);
        assert.equal(logA2.cacheGuard.verdict, 'ok');
        assert.equal(logA2.cacheGuard.serverHitPct, 90);

        assert.equal(logA3.cacheGuard.eligible, true);
        assert.equal(logA3.cacheGuard.laneId, logA1.cacheGuard.laneId);
        assert.equal(logA3.cacheGuard.prevLogId, logA2.id);
        assert.equal(logA3.cacheGuard.turnIndex, 3);
        assert.equal(logA3.cacheGuard.cacheBroken, true);
        assert.equal(logA3.cacheGuard.verdict, 'broken');
        assert.ok(logA3.cacheGuard.prefixMatchPct < 98);

        // Detail endpoint returns segmentMap & firstDiff without leaking internal raw buffers
        const detailA3Res = JSON.parse((await requestHttp(port, {
            path: `/api/logs/${encodeURIComponent(logA3.id)}`,
            headers: authHdr,
        })).body);
        assert.ok(detailA3Res.log.cacheGuard.firstDiff);
        assert.ok(detailA3Res.log.cacheGuard.firstDiff.currSnippet.includes('unexpected lorebook block') || detailA3Res.log.cacheGuard.firstDiff.currSnippet.includes('frantically'));
        assert.ok(Array.isArray(detailA3Res.log.cacheGuard.segmentMap));
        assert.equal(detailA3Res.log._cgRawBody, undefined);

        // Web UI compiles & contains Cache Guard markers
        const html = await requestHttp(port, { path: '/' });
        assert.equal(html.status, 200);
        for (const marker of ['reqLogCgSummary', 'reqLogGroupToggle', 'data-log-filter="narrative"', 'data-log-filter="broken"', 'renderReqLogCacheTabHtml', 'buildCacheGuardSummaryHtml']) {
            assert.ok(html.body.includes(marker), `Expected Cache Guard UI marker: ${marker}`);
        }
        const scriptMatch = html.body.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-cacheguard-inline.js' });

        await requestHttp(port, { method: 'DELETE', path: '/api/logs', headers: authHdr });
    } finally {
        await new Promise((r) => server.close(r));
        await new Promise((r) => upstream.close(r));
    }
});

test('Zen minibar visibility on all tabs, horizontal touch-scroll CSS, bot menu theme dedup & /api/plugins/reload-pc resilience', async () => {
    const tok = 'ui-fix-token-99';
    const server = relay.createRelayServer({
        token: tok,
        configOverride: { activeProfileId: '', presetToggles: [], profiles: [] },
    });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        const authHdr = { 'X-RisuStand-Token': tok, 'Content-Type': 'application/json' };

        // 1) POST /api/plugins/reload-pc succeeds even when PC bridge RPC is offline
        const relRes = await requestHttp(port, {
            method: 'POST',
            path: '/api/plugins/reload-pc',
            headers: authHdr,
            body: '{}',
        });
        assert.equal(relRes.status, 200);
        const relBody = JSON.parse(relRes.body);
        assert.equal(relBody.ok, true);
        assert.ok(Array.isArray(relBody.plugins));

        // 2) Web UI HTML/CSS/JS invariants
        const htmlRes = await requestHttp(port, { path: '/' });
        assert.equal(htmlRes.status, 200);
        const html = htmlRes.body;

        assert.ok(!html.includes('body:not(.tab-chat-active) #rsMiniBar'), 'Zen minibar must remain visible across non-chat tabs');
        assert.ok(html.includes('body:not(.rs-zen-mode) #rsMiniBar { display:none !important; }'));
        assert.ok(html.includes('#rsMiniBar.expanded { padding:5px 10px; font-size:12px; font-weight:600; touch-action:pan-x; }'));
        assert.ok(html.includes('BOT_FIXED_CLASS_SEL'));
        assert.ok(html.includes('function isBotFixedMenuElement('));
        assert.ok(html.includes('__rsGuiReloadPlugin'));
        assert.ok(html.includes('#tab-chat { gap:18px; z-index:auto; isolation:auto; }'));
        assert.ok(!html.includes('.book-frame {\n    flex:1; display:flex; flex-direction:column;\n    background:var(--book-bg); border:1px solid var(--border); border-radius:12px;\n    box-shadow: var(--shadow); overflow:hidden; position:relative;\n    perspective:1800px;'));
        assert.ok(html.includes('@keyframes rsFlipNext { 0% { opacity:0.32; transform:translate3d(0,0,0) scaleX(1); }'));
        assert.ok(html.includes('html body #bookBotOverlay {\n    position:fixed !important; inset:0 !important; z-index:42 !important;'));
        assert.ok(html.includes('#botMenuFab {\n    position:fixed; right:12px; top:62px; z-index:44;'));
        assert.ok(html.includes('!/(?:side-panel|drawer|modal)/i.test(fallbackBar.className'));
        assert.ok(html.includes("el.querySelector('button, a, input, select, textarea, label, [risu-trigger], [risu-btn]')"));

        const setThemeMatch = html.match(/function setTheme\(key\)\s*\{[\s\S]*?\n  \}/);
        assert.ok(setThemeMatch && setThemeMatch[0].includes("lastChatRenderSig = ''"), 'setTheme must reset lastChatRenderSig before re-rendering');

        const scriptMatch = html.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-ui-fixes-inline.js' });
    } finally {
        await new Promise((r) => server.close(r));
    }
});

test('U+A turn recognition matches Hayaku & Flashback pairing rules across plugin and relay UI', () => {
    assert.deepEqual(relay.computeUATurnStats([]), { completedTurns: 0, pendingTurn: 0, turnByIndex: [] });

    // Leading greeting / prologue before first user turn is Turn 0
    const greetingOnly = relay.computeUATurnStats([
        { role: 'char', isFirstMessage: true, data: 'Greeting' },
        { role: 'char', data: 'Prologue narration' },
    ]);
    assert.equal(greetingOnly.completedTurns, 0);
    assert.equal(greetingOnly.pendingTurn, 0);
    assert.deepEqual(greetingOnly.turnByIndex, [0, 0]);

    // Standard U+A pairs + consecutive assistant continuations + consecutive user inputs
    const mixed = relay.computeUATurnStats([
        { role: 'char', isFirstMessage: true, data: 'Greeting' },
        { role: 'user', data: 'U1' },
        { role: 'char', data: 'A1 part 1' },
        { role: 'assistant', data: 'A1 part 2' },
        { role: 'user', data: 'U2a (unanswered)' },
        { role: 'user', data: 'U2b (combined before reply)' },
        { role: 'char', data: 'A2' },
        { role: 'char', disabled: true, data: 'disabled note' },
        { role: 'user', isComment: true, data: 'comment note' },
        { role: 'user', data: 'U3 pending' },
    ]);
    assert.equal(mixed.completedTurns, 2);
    assert.equal(mixed.pendingTurn, 3);
    assert.deepEqual(mixed.turnByIndex, [0, 1, 1, 1, 2, 2, 2, 0, 0, 3]);

    const pluginSrc = fs.readFileSync(path.join(REPO, 'risustand.js'), 'utf8');
    assert.ok(pluginSrc.includes('function computeUATurnStats('));
    assert.ok(pluginSrc.includes('turnCount: computeUATurnStats('));
    assert.ok(pluginSrc.includes('totalTurns: uaStats.completedTurns'));
    assert.ok(pluginSrc.includes('✦ 프롤로그'));
});

test('Cache Guard recognizes remote-prompt requests (direct Leave preset & proxy Leave) as main narrative', async () => {
    let callCount = 0;
    const upstream = http.createServer(async (req, res) => {
        const chunks = [];
        for await (const c of req) chunks.push(c);
        const body = JSON.parse(Buffer.concat(chunks).toString('utf8'));
        callCount += 1;
        const cached = callCount === 2 ? 2200 : 0;
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({
            id: `chatcmpl-remote-${callCount}`,
            model: body.model || 'gpt-4o',
            choices: [{ message: { role: 'assistant', content: `Remote narrative reply #${callCount}` } }],
            usage: { prompt_tokens: 2600, completion_tokens: 45, total_tokens: 2645, prompt_tokens_details: { cached_tokens: cached } },
        }));
    });
    await new Promise((r) => upstream.listen(0, '127.0.0.1', r));
    const upPort = upstream.address().port;

    const tok = 'remote-cg-token-88';
    const server = relay.createRelayServer({
        token: tok,
        configOverride: {
            activeProfileId: 'rm-p1',
            directPresetId: 'bundled:leave',
            presetToggles: [],
            profiles: [{
                id: 'rm-p1',
                name: 'RemoteMock',
                provider: 'custom',
                providerType: 'openai_compat',
                baseUrl: `http://127.0.0.1:${upPort}/v1/chat/completions`,
                apiKey: 'sk-remote-mock',
                model: 'gpt-4o',
                temperature: '',
                maxTokens: '',
                overrideMode: 'off',
                systemOverride: '',
            }],
        },
    });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        const hdrs = { 'X-RisuStand-Token': tok, 'Content-Type': 'application/json' };
        const proxyHdr = { Authorization: `Bearer ${tok}`, 'Content-Type': 'application/json' };

        await requestHttp(port, { method: 'DELETE', path: '/api/logs', headers: hdrs });

        // Seed PC snapshot containing [HAYAKU] & [FLASHBACK] memory blocks in lore/history
        await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({
                supportsBatchCommands: true,
                catalog: { characters: [{ index: 0, name: 'Elena', chats: [{ index: 0, id: 'c-elena', name: 'Room 1', msgCount: 2, turnCount: 1 }] }] },
                snapshot: {
                    charIndex: 0,
                    chatIndex: 0,
                    charName: 'Elena',
                    chatName: 'Room 1',
                    isPcActive: false,
                    charContext: {
                        charId: 'elena-1',
                        name: 'Elena',
                        desc: 'Elena is a quiet librarian.',
                        note: 'Keep atmospheric tone.',
                        memory: '[HAYAKU] Turn 1 summary: Elena greeted the traveler.\n[FLASHBACK] Past memory of the rain.',
                        loreEntries: [],
                    },
                    messages: [
                        { index: 0, role: 'user', raw: 'Good evening, Elena.' },
                        { index: 1, role: 'char', raw: 'Welcome back to the archive.' },
                    ],
                },
            }),
        });

        const waitForLogs = async (expectedCount) => {
            for (let i = 0; i < 60; i += 1) {
                const res = JSON.parse((await requestHttp(port, { path: '/api/logs', headers: hdrs })).body);
                if (res.logs.length >= expectedCount) return res;
                await new Promise((r) => setTimeout(r, 25));
            }
            return JSON.parse((await requestHttp(port, { path: '/api/logs', headers: hdrs })).body);
        };

        // Turn 1 via direct remote chat (Leave preset)
        assert.equal((await requestHttp(port, {
            method: 'POST',
            path: '/api/chat/send',
            headers: hdrs,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, text: 'Let us inspect the upper shelf.' }),
        })).status, 200);
        await waitForLogs(1);

        // Sync snapshot after Turn 1 (matching PC bridge append_messages sync)
        await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({
                supportsBatchCommands: true,
                catalog: { characters: [{ index: 0, name: 'Elena', chats: [{ index: 0, id: 'c-elena', name: 'Room 1', msgCount: 4, turnCount: 2 }] }] },
                snapshot: {
                    charIndex: 0,
                    chatIndex: 0,
                    charName: 'Elena',
                    chatName: 'Room 1',
                    isPcActive: false,
                    charContext: {
                        charId: 'elena-1',
                        name: 'Elena',
                        desc: 'Elena is a quiet librarian.',
                        note: 'Keep atmospheric tone.',
                        memory: '[HAYAKU] Turn 1 summary: Elena greeted the traveler.\n[FLASHBACK] Past memory of the rain.',
                        loreEntries: [],
                    },
                    messages: [
                        { index: 0, role: 'user', raw: 'Good evening, Elena.' },
                        { index: 1, role: 'char', raw: 'Welcome back to the archive.' },
                        { index: 2, role: 'user', raw: 'Let us inspect the upper shelf.' },
                        { index: 3, role: 'char', raw: 'Remote narrative reply #1' },
                    ],
                },
            }),
        });

        // Turn 2 via direct remote chat (intact prefix + normal post-history tail shift + KV hit reported)
        assert.equal((await requestHttp(port, {
            method: 'POST',
            path: '/api/chat/send',
            headers: hdrs,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, text: 'Pull out the brass lantern.' }),
        })).status, 200);
        await waitForLogs(2);

        // Mutate Author's Note so Turn 3 mutates system/authornote prefix -> MUST stay in same lane & report cacheBroken
        assert.equal((await requestHttp(port, {
            method: 'POST',
            path: '/api/command',
            headers: hdrs,
            body: JSON.stringify({ type: 'set_author_note', payload: { charIndex: 0, chatIndex: 0, note: 'MUTATED_AUTHOR_NOTE_BREAKS_CACHE' } }),
        })).status, 200);
        assert.equal((await requestHttp(port, {
            method: 'POST',
            path: '/api/chat/send',
            headers: hdrs,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, text: 'Open the locked folio.' }),
        })).status, 200);
        await waitForLogs(3);

        // Turn 4 via proxy carrying Leave Engine prompt mentioning HAYAKU/Flashback -> MUST also be recognized as main narrative
        assert.equal((await requestHttp(port, {
            method: 'POST',
            path: '/v1/chat/completions',
            headers: proxyHdr,
            body: JSON.stringify({
                model: 'risustand-router',
                stream: false,
                messages: [
                    { role: 'system', content: '[LEAVE ENGINE — OUTPUT CONTRACT & BASE QUALITY FLOOR]\nCross-check LIBRA, HAYAKU, Flashback blocks if present.' },
                    { role: 'user', content: 'Hello from proxy Leave.' },
                ],
            }),
        })).status, 200);

        const logsRes = await waitForLogs(4);
        assert.equal(logsRes.logs.length, 4);
        assert.equal(logsRes.summary.narrativeCount, 4);
        assert.equal(logsRes.summary.excludedCount, 0);

        // Newest-first: [proxyLeave, directT3, directT2, directT1]
        const [logProxy, logT3, logT2, logT1] = logsRes.logs;

        assert.equal(logT1.source, 'direct_chat');
        assert.equal(logT1.remotePrompt, true);
        assert.equal(logT1.cacheGuard.eligible, true);
        assert.equal(logT1.cacheGuard.isRemotePrompt, true);
        assert.equal(logT1.cacheGuard.verdict, 'baseline');
        assert.equal(logT1.cacheGuard.turnIndex, 1);

        assert.equal(logT2.cacheGuard.eligible, true);
        assert.equal(logT2.cacheGuard.isRemotePrompt, true);
        assert.equal(logT2.cacheGuard.laneId, logT1.cacheGuard.laneId);
        assert.equal(logT2.cacheGuard.turnIndex, 2);
        assert.equal(logT2.cacheGuard.cacheBroken, false);
        assert.ok(logT2.cacheGuard.serverHitPct > 80);

        assert.equal(logT3.cacheGuard.eligible, true);
        assert.equal(logT3.cacheGuard.isRemotePrompt, true);
        assert.equal(logT3.cacheGuard.laneId, logT1.cacheGuard.laneId);
        assert.equal(logT3.cacheGuard.turnIndex, 3);
        assert.equal(logT3.cacheGuard.cacheBroken, true);
        assert.equal(logT3.cacheGuard.verdict, 'broken');

        assert.equal(logProxy.source, 'proxy');
        assert.equal(logProxy.cacheGuard.eligible, true);
        assert.equal(logProxy.cacheGuard.isRemotePrompt, true);

        const htmlRes = await requestHttp(port, { path: '/' });
        assert.equal(htmlRes.status, 200);
        assert.ok(htmlRes.body.includes('🍃 원격 서사'));
        assert.ok(htmlRes.body.includes('function computeUATurnStats('));
        const scriptMatch = htmlRes.body.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-ua-remote-cg-inline.js' });

        await requestHttp(port, { method: 'DELETE', path: '/api/logs', headers: hdrs });
    } finally {
        await new Promise((r) => server.close(r));
        await new Promise((r) => upstream.close(r));
    }
});

test('module lorebooks are separated from character/chat lorebooks and disabled by default (opt-in only)', async () => {
    const capturedPayloads = [];
    const upstream = http.createServer((req, res) => {
        const chunks = [];
        req.on('data', (c) => chunks.push(c));
        req.on('end', () => {
            capturedPayloads.push(JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}'));
            res.writeHead(200, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({
                id: 'chatcmpl-modlore',
                model: 'deepseek-test',
                choices: [{ message: { role: 'assistant', content: 'ok' } }],
            }));
        });
    });
    await new Promise((r) => upstream.listen(0, '127.0.0.1', r));
    const upPort = upstream.address().port;

    const tok = 'modlore-sep-token-55';
    const server = relay.createRelayServer({
        token: tok,
        configOverride: {
            activeProfileId: 'ml-p1',
            directPresetId: 'off',
            disabledLoreEntries: {},
            enabledModuleLoreEntries: {},
            pinnedLoreEntries: {},
            profiles: [{
                id: 'ml-p1',
                name: 'MockML',
                providerType: 'openai_compat',
                baseUrl: `http://127.0.0.1:${upPort}/v1/chat/completions`,
                apiKey: 'mock-key',
                model: 'deepseek-test',
                temperature: '',
                maxTokens: '',
                overrideMode: 'off',
                systemOverride: '',
            }],
        },
    });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();

    try {
        const hdrs = { 'X-RisuStand-Token': tok, 'Content-Type': 'application/json' };
        await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({
                supportsBatchCommands: true,
                catalog: { characters: [{ index: 0, name: 'CharA', chats: [{ index: 0, id: 'c0', name: 'Chat 1', msgCount: 1 }] }] },
                snapshot: {
                    charIndex: 0,
                    chatIndex: 0,
                    charName: 'CharA',
                    chatName: 'Chat 1',
                    isPcActive: false,
                    charContext: {
                        charId: 'char-mod-sep',
                        name: 'CharA',
                        desc: 'Base description.',
                        loreEntries: [
                            { uid: 'char:c1', source: 'char', sourceName: 'CharA', comment: 'Char Always', key: '', alwaysActive: true, insertorder: 100, content: 'CHAR_LORE_ACTIVE' },
                            { uid: 'local:l1', source: 'local', sourceName: '이 채팅방', comment: 'Local Room', key: 'lantern', alwaysActive: false, insertorder: 95, content: 'LOCAL_LORE_ACTIVE' },
                            { uid: 'module:m1', source: 'module', sourceName: 'HeavyModule', comment: 'Mod Always', key: '', alwaysActive: true, insertorder: 90, content: 'MODULE_ALWAYS_SHOULD_DEFAULT_OFF' },
                            { uid: 'module:m2', source: 'module', sourceName: 'HeavyModule', comment: 'Mod Keyword', key: 'lantern', alwaysActive: false, insertorder: 85, content: 'MODULE_KEYWORD_SHOULD_DEFAULT_OFF' },
                        ],
                    },
                    messages: [{ index: 0, role: 'char', raw: 'Hello.' }],
                },
            }),
        });

        // 1) GET /api/lorebook separates charEntries & moduleEntries and reports enabledModuleUids: []
        const lbRes = JSON.parse((await requestHttp(port, { path: '/api/lorebook', headers: hdrs })).body);
        assert.equal(lbRes.charEntries.length, 2);
        assert.equal(lbRes.moduleEntries.length, 2);
        assert.deepEqual(lbRes.enabledModuleUids, []);

        // 2) Default chat send: char + local active; BOTH module lorebooks excluded despite alwaysActive & keyword match
        const sendAndWait = async (text) => {
            const before = capturedPayloads.length;
            const r = await requestHttp(port, {
                method: 'POST',
                path: '/api/chat/send',
                headers: hdrs,
                body: JSON.stringify({ charIndex: 0, chatIndex: 0, text }),
            });
            assert.equal(r.status, 200);
            for (let i = 0; i < 60 && capturedPayloads.length === before; i += 1) {
                await new Promise((resolve) => setTimeout(resolve, 20));
            }
            return capturedPayloads[capturedPayloads.length - 1].messages.map((m) => m.content).join('\n');
        };

        const sentDefault = await sendAndWait('Hold up the lantern.');
        assert.ok(sentDefault.includes('CHAR_LORE_ACTIVE'));
        assert.ok(sentDefault.includes('LOCAL_LORE_ACTIVE'));
        assert.ok(!sentDefault.includes('MODULE_ALWAYS_SHOULD_DEFAULT_OFF'));
        assert.ok(!sentDefault.includes('MODULE_KEYWORD_SHOULD_DEFAULT_OFF'));

        // 3) Opt-in ONLY module:m2 -> module:m2 included, module:m1 still excluded
        const optInRes = JSON.parse((await requestHttp(port, {
            method: 'POST',
            path: '/api/lorebook/selection',
            headers: hdrs,
            body: JSON.stringify({ charKey: 'char-mod-sep', uid: 'module:m2', enabled: true }),
        })).body);
        assert.deepEqual(optInRes.enabledModuleUids, ['module:m2']);

        const sentOptIn = await sendAndWait('Hold up the lantern.');
        assert.ok(!sentOptIn.includes('MODULE_ALWAYS_SHOULD_DEFAULT_OFF'));
        assert.ok(sentOptIn.includes('MODULE_KEYWORD_SHOULD_DEFAULT_OFF'));

        // 4) Character "전체 반영" (disabledUids: []) must NOT touch enabledModuleUids
        await requestHttp(port, {
            method: 'POST',
            path: '/api/lorebook/selection',
            headers: hdrs,
            body: JSON.stringify({ charKey: 'char-mod-sep', disabledUids: [] }),
        });
        const lbAfterCharAll = JSON.parse((await requestHttp(port, { path: '/api/lorebook', headers: hdrs })).body);
        assert.deepEqual(lbAfterCharAll.enabledModuleUids, ['module:m2']);

        // 5) "전체 비활성" clears enabledModuleUids -> module:m2 excluded again
        await requestHttp(port, {
            method: 'POST',
            path: '/api/lorebook/selection',
            headers: hdrs,
            body: JSON.stringify({ charKey: 'char-mod-sep', enabledModuleUids: [] }),
        });
        const sentDisabledAll = await sendAndWait('Hold up the lantern.');
        assert.ok(!sentDisabledAll.includes('MODULE_ALWAYS_SHOULD_DEFAULT_OFF'));
        assert.ok(!sentDisabledAll.includes('MODULE_KEYWORD_SHOULD_DEFAULT_OFF'));

        // 6) Web UI separates #moduleLorebookCard, removes module filter from #loreFilters, and compiles cleanly
        const htmlRes = await requestHttp(port, { path: '/' });
        assert.equal(htmlRes.status, 200);
        assert.ok(htmlRes.body.includes('id="moduleLorebookCard"'));
        assert.ok(htmlRes.body.includes('id="modLoreList"'));
        assert.ok(htmlRes.body.includes('id="modLoreDisableAllBtn"'));
        assert.ok(!htmlRes.body.includes('data-lore-src="module"'));
        assert.ok(!htmlRes.body.includes('id="pluginGuiTabs"'));
        assert.ok(!htmlRes.body.includes('plg-gui-tabs'));
        assert.ok(htmlRes.body.includes('function renderModuleLorebookList('));
        const scriptMatch = htmlRes.body.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-module-lore-sep-inline.js' });
    } finally {
        await new Promise((r) => server.close(r));
        await new Promise((r) => upstream.close(r));
    }
});

test('CBS negative-number comparisons, keywords, and Leave Preset r1.1 AIDE/encoder upgrades', () => {
    const ctx = {
        charName: 'Char',
        personaName: 'User',
        globalVars: { toggle_bianca_inject: '1', toggle_prose_tone: '4', toggle_ooc_mode: '0' },
        chatVars: { aff_sieun: '-85', aff_dain: '-50', aff_minji: '120' },
    };

    assert.equal(
        relay.evalPresetCbs('{{#when::var::aff_sieun::lt::0}}NEG{{:else}}ZERO_PLUS{{/when}}', ctx),
        'NEG'
    );
    assert.equal(
        relay.evalPresetCbs('{{#when::var::aff_dain::gte::0}}STAGE_0{{:else}}HOSTILE{{/when}}', ctx),
        'HOSTILE'
    );
    assert.equal(
        relay.evalPresetCbs('{{#when::var::aff_dain::lte::-50}}AT_OR_BELOW_NEG50{{:else}}ABOVE{{/when}}', ctx),
        'AT_OR_BELOW_NEG50'
    );
    assert.equal(
        relay.evalPresetCbs('{{lt::-85::0}}|{{lte::-50::-50}}|{{gt::-10::-50}}|{{gte::0::0}}|{{eq::-85::-85}}|{{neq::-85::0}}', ctx),
        '1|1|1|1|1|1'
    );
    assert.equal(
        relay.evalPresetCbs('{{? -85 < 0 and -50 < 0 and not (0 < 0)}}', ctx),
        '1'
    );
    assert.equal(
        relay.evalPresetCbs('{{#if {{greater_equal::{{getvar::aff_sieun}}::0}}}}Stage0{{:else}}Hostile({{getvar::aff_sieun}}){{/if}}', ctx),
        'Hostile(-85)'
    );

    // .risup encoder round-trip
    const sampleObj = {
        name: 'RoundTrip Test Preset',
        temperature: 85,
        maxResponse: 4096,
        promptTemplate: [{ type: 'plain', role: 'system', text: '한국어 UTF-8 테스트' }],
    };
    const encoded = relay.encodeRisupPreset(sampleObj);
    assert.deepEqual(relay.decodeRisupPreset(encoded), sampleObj);

    // Upgraded bundled Leave preset checks
    const leave = relay.loadBundledLeavePreset();
    assert.equal(leave.temperature, 0.8);
    assert.equal(leave.maxResponse, 16384);
    assert.ok(leave.defaultVariables.includes('toggle_pipeline_mode=1'));
    assert.ok(leave.defaultVariables.includes('toggle_sub_body_state=1'));
    assert.ok(leave.defaultVariables.includes('toggle_sub_relationship_sim=1'));
    assert.ok(leave.defaultVariables.includes('toggle_sub_world_dynamics=1'));
    assert.ok(leave.toggleSyntax.includes('sub_body_state=상태 AIDE (부상 · 피로 · 신체 상태 · 수면)'));

    const msgsWithBiancaConflict = relay.buildDirectPromptMessages({
        preset: leave,
        snap: { charName: 'TestChar', charContext: { name: 'TestChar', desc: 'World.' } },
        historyMessages: [{ index: 0, role: 'user', raw: '안녕' }],
        userText: '계속해.',
        remoteToggleValues: { toggle_bianca_inject: '1', toggle_prose_tone: '4' },
        modelName: 'deepseek-v4.1-flash:1017-cloud',
    });
    const combinedBianca = msgsWithBiancaConflict.map((m) => m.content).join('\n');
    assert.ok(combinedBianca.includes('[PROCEDURAL DRAFTING PIPELINE — LIGHTWEIGHT 4-STEP CHECK]'), 'Default pipeline_mode=1 should be active');
    assert.ok(combinedBianca.includes('FAIL (impersonation):'));
    assert.ok(combinedBianca.includes('Terminal-First Continuity Lock'));
    assert.ok(combinedBianca.includes('FAIL (echo-loop):'));
    assert.ok(combinedBianca.includes('FAIL (crutch chop):'));
    assert.ok(combinedBianca.includes('[PROSE VOICE PRIORITY]'));
    assert.ok(!combinedBianca.includes('[LEAVE PROSE TONE — LIVELY LIGHT-NOVEL'), 'BIANCA active must suppress contradictory prose_tone=4');
    assert.ok(/DeepSeek/i.test(combinedBianca), 'Auto model_adapter must inject DeepSeek adapter when modelName contains deepseek');
    assert.ok(combinedBianca.includes('STRICT ORDER: Prose -> Step 2'));
    assert.ok(combinedBianca.includes('[SUB-AIDE: Status (Physical & Sleep)]'));
    assert.ok(combinedBianca.includes('No Fabricated Readings'));
    assert.ok(combinedBianca.includes('• 상태:'));
    assert.ok(!combinedBianca.includes('• 몸·수면:'));
    assert.ok(!combinedBianca.includes('수면 0-100'));
    assert.ok(msgsWithBiancaConflict.some((m) => m._cachePoint === true), 'Leave cache template entries must tag _cachePoint');
    assert.ok(!/\{\{#if|\{\{getglobalvar|\{\{\/if\}\}/.test(combinedBianca));

    // EN & JP localized Leave AIDE checks (zero Korean leakage in AIDE blocks)
    const msgsEn = relay.buildDirectPromptMessages({
        preset: leave,
        snap: { charName: 'Alice', charContext: { name: 'Alice', desc: 'Room.' } },
        historyMessages: [{ index: 0, role: 'user', raw: 'Hi' }],
        userText: 'Go',
        remoteToggleValues: { toggle_output_lang: '1' },
    });
    const bodyEn = msgsEn.slice(0, -1).map((m) => m.content).join('\n');
    const combinedEn = msgsEn.map((m) => m.content).join('\n');
    assert.ok(!/[가-힣]/.test(bodyEn), 'English Leave AIDE blocks must not leak Korean Hangul');
    assert.ok(bodyEn.includes('FAIL (impersonation): "When the guard handed over the folder'));
    assert.ok(bodyEn.includes('FAIL (echo-loop): User: "Still don\'t feel it?"'));
    assert.ok(bodyEn.includes('FAIL (crutch chop): "She very slowly looked up.'));
    assert.ok(combinedEn.includes('• Status:'));
    assert.ok(!combinedEn.includes('• Body & Sleep:'));
    assert.ok(!combinedEn.includes('wakefulness 0-100'));
    assert.ok(!/\{\{#if|\{\{getglobalvar|\{\{\/if\}\}/.test(combinedEn));

    const msgsJp = relay.buildDirectPromptMessages({
        preset: leave,
        snap: { charName: 'Alice', charContext: { name: 'Alice', desc: 'Room.' } },
        historyMessages: [{ index: 0, role: 'user', raw: 'Hi' }],
        userText: 'Go',
        remoteToggleValues: { toggle_output_lang: '2' },
    });
    const bodyJp = msgsJp.slice(0, -1).map((m) => m.content).join('\n');
    const combinedJp = msgsJp.map((m) => m.content).join('\n');
    assert.ok(!/[가-힣]/.test(bodyJp), 'Japanese Leave AIDE blocks must not leak Korean Hangul');
    assert.ok(bodyJp.includes('FAIL (impersonation): 「警備員が書類を差し出すと'));
    assert.ok(bodyJp.includes('FAIL (echo-loop): User: 「まだ実感わかない？」'));
    assert.ok(bodyJp.includes('FAIL (crutch chop): 「彼女はとてもゆっくり顔を上げた。'));
    assert.ok(combinedJp.includes('• 状態:'));
    assert.ok(!combinedJp.includes('• 身体・睡眠:'));
    assert.ok(!combinedJp.includes('覚醒 0-100'));
    assert.ok(!/\{\{#if|\{\{getglobalvar|\{\{\/if\}\}/.test(combinedJp));

    const msgsTextTracker = relay.buildDirectPromptMessages({
        preset: leave,
        snap: { charName: 'Alice', charContext: { name: 'Alice', desc: 'Room.' } },
        historyMessages: [{ index: 0, role: 'user', raw: 'Hi' }],
        userText: 'Go',
        remoteToggleValues: { toggle_state_tracker: '2' },
    });
    const combinedTextTracker = msgsTextTracker.map((m) => m.content).join('\n');
    assert.ok(combinedTextTracker.includes('• 상태:'));
    assert.ok(!combinedTextTracker.includes('• 몸·수면:'));
    assert.ok(!combinedTextTracker.includes('각성 0-100'));

    const msgsTextTrackerEn = relay.buildDirectPromptMessages({
        preset: leave,
        snap: { charName: 'Alice', charContext: { name: 'Alice', desc: 'Room.' } },
        historyMessages: [{ index: 0, role: 'user', raw: 'Hi' }],
        userText: 'Go',
        remoteToggleValues: { toggle_state_tracker: '2', toggle_output_lang: '1' },
    });
    const combinedTextTrackerEn = msgsTextTrackerEn.map((m) => m.content).join('\n');
    assert.ok(combinedTextTrackerEn.includes('• Status:'));
    assert.ok(!combinedTextTrackerEn.includes('- Body & Sleep:'));
    assert.ok(!combinedTextTrackerEn.includes('wakefulness 0-100'));
});

test('selectCacheFriendlyHistory preserves prefix across 5 turns & reconcileLeaveHayakuFooterContract fixes </statusdata>', () => {
    const makeMsgs = (count) => Array.from({ length: count }, (_, idx) => ({
        index: idx,
        role: idx % 2 === 0 ? 'user' : 'char',
        raw: `msg-${idx}`,
    }));

    const startIndices = [32, 34, 36, 38, 40].map((len) => relay.selectCacheFriendlyHistory(makeMsgs(len), { mode: 'chunked' })[0].index);
    assert.deepEqual(startIndices, [10, 10, 10, 10, 10], 'Prefix start index must stay locked at 10 across 5 U+A turns');
    assert.equal(relay.selectCacheFriendlyHistory(makeMsgs(42), { mode: 'chunked' })[0].index, 20);
    assert.equal(relay.selectCacheFriendlyHistory(makeMsgs(50), { mode: 'full' }).length, 50);
    assert.equal(relay.selectCacheFriendlyHistory(makeMsgs(40), { mode: 'sliding_30' })[0].index, 10);
    assert.equal(relay.selectCacheFriendlyHistory(makeMsgs(34), { mode: 'sliding_30' })[0].index, 4);

    // Footer conflict reconciliation & duplicate status-line cleanup
    const conflicting = [
        { role: 'system', content: '[LEAVE FINAL EXECUTION CHECK]\n- STEP 3 — CHARACTER-CARD STATUS LINE\n<statusdata>\n• 현장: A\n</statusdata>' },
        { role: 'system', content: '[HAYAKU SIDE-WRITE FINAL REMINDER]\nWrap raw JSON between <!-- HAYAKU_STATE_PACKET_START --> and <!-- HAYAKU_STATE_PACKET_END --> IMMEDIATELY BEFORE </statusdata>. FINAL CONTENT MUST END WITH: </statusdata>', _cachePoint: true },
    ];
    const reconciled = relay.reconcileLeaveHayakuFooterContract(conflicting);
    assert.ok(reconciled[1].content.includes('Place the entire HAYAKU packet AFTER </statusdata> and any character-card status line'));
    assert.ok(!reconciled[1].content.includes('IMMEDIATELY BEFORE </statusdata>. FINAL CONTENT MUST END WITH: </statusdata>'));
    assert.equal(reconciled[1]._cachePoint, true);

    const nonLeave = [{ role: 'system', content: 'Plain prompt' }, conflicting[1]];
    assert.equal(relay.reconcileLeaveHayakuFooterContract(nonLeave)[1].content, conflicting[1].content);

    // Multi-plugin tail shift (Leave + Lorebook + HAYAKU head [user] + Flashback + Leave Final + HAYAKU Reminder) & TTL miss
    const baseIntroMsgs = [
        { role: 'system', content: '[LEAVE ENGINE] System contract' },
        { role: 'system', content: '[Static World Lorebook]\nCampus Guide V1' },
        { role: 'user', content: 'Intro user greeting message long enough for lane sig.' },
        { role: 'assistant', content: 'Intro assistant reply message long enough for lane sig.' },
    ];
    const multiTailLogs = [
        // Turn 4 (newest): static lore mutated -> broken!
        {
            id: 'mt-4', source: 'direct_chat', ok: true, status: 200, model: 'deepseek-v4.1-flash:1017-cloud',
            remotePrompt: true, narrativeScopeKey: '0:0', charName: 'Cheongwon',
            usage: { prompt_tokens: 49000, cached_tokens: 1000, completion_tokens: 500, cache_reported: true },
            messages: [
                { role: 'system', content: '[LEAVE ENGINE] System contract' },
                { role: 'system', content: '[Static World Lorebook]\nMUTATED_STATIC_GUIDE' },
                { role: 'user', content: 'Intro user greeting message long enough for lane sig.' },
                { role: 'assistant', content: 'Intro assistant reply message long enough for lane sig.' },
                { role: 'user', content: 'U1 first turn content here.' }, { role: 'assistant', content: 'A1 first assistant reply.' },
                { role: 'user', content: 'U2 second turn content here.' }, { role: 'assistant', content: 'A2 second assistant reply.' },
                { role: 'user', content: 'U3 third turn content here.' }, { role: 'assistant', content: 'A3 third assistant reply.' },
                { role: 'user', content: 'U4 fourth turn content here.' },
                { role: 'system', content: '[LEAVE FINAL EXECUTION CHECK]\nDone' },
            ],
        },
        // Turn 3: intact prefix + +2 turn growth, but server reported cached_tokens=0 (TTL expired)
        {
            id: 'mt-3', source: 'direct_chat', ok: true, status: 200, model: 'deepseek-v4.1-flash:1017-cloud',
            remotePrompt: true, narrativeScopeKey: '0:0', charName: 'Cheongwon',
            usage: { prompt_tokens: 47261, cached_tokens: 0, completion_tokens: 500, cache_reported: true },
            messages: [
                ...baseIntroMsgs,
                { role: 'user', content: 'U1 first turn content here.' }, { role: 'assistant', content: 'A1 first assistant reply.' },
                { role: 'user', content: 'U2 second turn content here.' }, { role: 'assistant', content: 'A2 second assistant reply.' },
                { role: 'system', content: '[World / Module Lorebook]\nDYNAMIC_SCENE_LORE_T3' },
                { role: 'user', content: '[HAYAKU 활성 장면 헤드]\nScene T3' },
                { role: 'system', content: '[ACTIVE CONTINUITY EVIDENCE]\nEvidence T3' },
                { role: 'user', content: 'U3 third turn content here.' },
                { role: 'system', content: '[♥️ 호감도]\n-160' },
                { role: 'system', content: '[LEAVE FINAL EXECUTION CHECK]\nDone' },
                { role: 'system', content: '[HAYAKU SIDE-WRITE FINAL REMINDER]\nPacket' },
            ],
        },
        // Turn 2: intact prefix + +2 turn growth + multi-plugin tail shifted -> cacheBroken MUST be false!
        {
            id: 'mt-2', source: 'direct_chat', ok: true, status: 200, model: 'deepseek-v4.1-flash:1017-cloud',
            remotePrompt: true, narrativeScopeKey: '0:0', charName: 'Cheongwon',
            usage: { prompt_tokens: 45754, cached_tokens: 29184, completion_tokens: 500, cache_reported: true },
            messages: [
                ...baseIntroMsgs,
                { role: 'user', content: 'U1 first turn content here.' }, { role: 'assistant', content: 'A1 first assistant reply.' },
                { role: 'system', content: '[World / Module Lorebook]\nDYNAMIC_SCENE_LORE_T2' },
                { role: 'user', content: '[HAYAKU 활성 장면 헤드]\nScene T2' },
                { role: 'system', content: '[ACTIVE CONTINUITY EVIDENCE]\nEvidence T2' },
                { role: 'user', content: 'U2 second turn content here.' },
                { role: 'system', content: '[♥️ 호감도]\n-150' },
                { role: 'system', content: '[LEAVE FINAL EXECUTION CHECK]\nDone' },
                { role: 'system', content: '[HAYAKU SIDE-WRITE FINAL REMINDER]\nPacket' },
            ],
        },
        // Turn 1: baseline
        {
            id: 'mt-1', source: 'direct_chat', ok: true, status: 200, model: 'deepseek-v4.1-flash:1017-cloud',
            remotePrompt: true, narrativeScopeKey: '0:0', charName: 'Cheongwon',
            usage: { prompt_tokens: 39738, cached_tokens: 0, completion_tokens: 500, cache_reported: true },
            messages: [
                ...baseIntroMsgs,
                { role: 'system', content: '[World / Module Lorebook]\nDYNAMIC_SCENE_LORE_T1' },
                { role: 'user', content: '[HAYAKU 활성 장면 헤드]\nScene T1' },
                { role: 'system', content: '[ACTIVE CONTINUITY EVIDENCE]\nEvidence T1' },
                { role: 'user', content: 'U1 first turn content here.' },
                { role: 'system', content: '[♥️ 호감도]\n-145' },
                { role: 'system', content: '[LEAVE FINAL EXECUTION CHECK]\nDone' },
                { role: 'system', content: '[HAYAKU SIDE-WRITE FINAL REMINDER]\nPacket' },
            ],
        },
    ];
    relay.recomputeRequestLogsCacheGuard(multiTailLogs);
    const [mt4, mt3, mt2, mt1] = multiTailLogs;
    assert.equal(mt1.cacheGuard.verdict, 'baseline');
    assert.equal(mt2.cacheGuard.cacheBroken, false, 'Normal multi-plugin tail shift must NOT falsely flag lorebook_removed');
    assert.equal(mt2.cacheGuard.causeCode, 'tail_post_history_shift');
    assert.equal(mt2.cacheGuard.verdict, 'ok');
    assert.equal(mt3.cacheGuard.cacheBroken, true);
    assert.equal(mt3.cacheGuard.causeCode, 'server_cache_miss', 'Zero cached_tokens on intact multi-plugin turn shift should report TTL/server_cache_miss');
    assert.equal(mt4.cacheGuard.cacheBroken, true, 'Mutating static lore prefix must still be caught');
    assert.notEqual(mt4.cacheGuard.causeCode, 'tail_post_history_shift');

    const dupFooter = [
        '본문 서사입니다.',
        '',
        '<statusdata>',
        '📖 Leave HUD · 2025.03.04 PM 01:32 · 뒷산',
        '• 현장: 시은',
        '</statusdata>',
        '',
        '[☀️][7°C][2025.03.04][PM 01:32][뒷산][접촉]',
        '',
        ' ',
        '[☀️][7°C][2025.03.04][PM 01:32][뒷산][접촉]',
        '',
        'HAYAKU_STATE_PACKET_START',
        '{"ok":true}',
        'HAYAKU_STATE_PACKET_END',
    ].join('\n');
    const deduped = relay.dedupeTrailingStatusLines(dupFooter);
    assert.equal(deduped.match(/\[☀️\]\[7°C\]\[2025\.03\.04\]\[PM 01:32\]\[뒷산\]\[접촉\]/g).length, 1);
    assert.ok(deduped.includes('<statusdata>\n📖 Leave HUD'));
    assert.ok(deduped.includes('HAYAKU_STATE_PACKET_START'));

    const auditExpandedCrutch = relay.auditDraftWithDeterministicGuards(
        '손가락이 아주 작게 움직였고 아주 얇게 배어 나오더니 아주 조금 흔들렸다.',
        { isRpMode: false }
    );
    assert.ok(auditExpandedCrutch.issues.some((i) => i.code === 'crutch_adverb_overuse'));

    const auditTwoCrutch = relay.auditDraftWithDeterministicGuards(
        '그녀가 아주 작게 숨을 내쉬더니 아주 조금 뒤로 물러섰다.',
        { isRpMode: false }
    );
    assert.ok(auditTwoCrutch.issues.some((i) => i.code === 'crutch_adverb_overuse'), '2 crutch adverbs must trigger crutch_adverb_overuse');

    const auditOneCrutch = relay.auditDraftWithDeterministicGuards(
        '그녀가 아주 작게 숨을 내쉬고 창밖을 보았다.',
        { isRpMode: false }
    );
    assert.ok(!auditOneCrutch.issues.some((i) => i.code === 'crutch_adverb_overuse'), '1 crutch adverb must be allowed');

    const auditDialogueEcho = relay.auditDraftWithDeterministicGuards(
        '"열한 층."\n\n"……열한 층."\n\n세연이 컵을 내려놓았다.',
        { isRpMode: false }
    );
    assert.ok(auditDialogueEcho.issues.some((i) => i.code === 'dialogue_echo_loop'), 'Verbatim ellipsis echo dialogue must trigger dialogue_echo_loop');

    const auditNoFalseEcho = relay.auditDraftWithDeterministicGuards(
        '{"a":0.95,"b":0.95}\n\n"네."\n\n"……네."',
        { isRpMode: false }
    );
    assert.ok(!auditNoFalseEcho.issues.some((i) => i.code === 'dialogue_echo_loop'), 'JSON scores and trivial backchannels must not trigger dialogue_echo_loop');

    // Footer order violation must detect [ MM/DD ... ], ◈CG, and <hy-status .../> before <statusdata>
    for (const statusSample of [
        'Prose.\n\n[ 05/14 (Wed) 04:52 | 2층 | 계속 ]\n\n<statusdata>\n📖 Leave HUD\n</statusdata>',
        'Prose.\n\n◈CG\n◈\n\n<statusdata>\n📖 Leave HUD\n</statusdata>',
        'Prose.\n\n<hy-status time="2027-04-07 23:27" user_place="거실"/>\n\n<statusdata>\n📖 Leave HUD\n</statusdata>',
    ]) {
        const orderAudit = relay.auditDraftWithDeterministicGuards(statusSample, { isRpMode: false });
        assert.ok(orderAudit.issues.some((i) => i.code === 'footer_order_violation'), `footer_order_violation expected for: ${statusSample.slice(0, 40)}`);
    }

    const auditEn = relay.auditDraftWithDeterministicGuards(
        'She said "Still don\'t feel it?" and nodded. Jin smiled as she very slowly, faintly slightly, ever so quietly stepped back.',
        { userText: '"Still don\'t feel it?" Jin asked.', personaName: 'Jin', isRpMode: true }
    );
    const enCodes = new Set(auditEn.issues.map((i) => i.code));
    assert.ok(enCodes.has('rp_impersonation'));
    assert.ok(enCodes.has('crutch_adverb_overuse'));
    assert.ok(enCodes.has('user_quote_echo'));

    // Static vs Dynamic Lorebook Cache-Tier Separation (Leave preset puts lorebook after chat)
    const leave = relay.loadBundledLeavePreset();
    const tieredMsgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: {
            charName: 'Cheongwon',
            charContext: {
                name: 'Cheongwon',
                desc: 'School campus.',
                loreEntries: [
                    { uid: 'c-static', source: 'char', comment: '🏫 기본 정보', key: '', alwaysActive: true, insertorder: 100, content: 'STATIC_CAMPUS_WORLD_GUIDE' },
                    { uid: 'c-dyn-macro', source: 'char', comment: '♥️ 호감도', key: '', alwaysActive: true, insertorder: 90, content: 'AFFECTION_DYNAMIC={{getvar::aff_sieun}}' },
                    { uid: 'c-dyn-kw', source: 'char', comment: '주시은 시트', key: '시은', alwaysActive: false, insertorder: 80, content: 'DYNAMIC_SIEUN_SHEET' },
                ],
            },
            chatVariables: { aff_sieun: '-160' },
        },
        historyMessages: [{ index: 0, role: 'user', raw: '안녕' }],
        userText: '시은아.',
    });
    const staticIdx = tieredMsgs.findIndex((m) => m.content.includes('STATIC_CAMPUS_WORLD_GUIDE'));
    const firstChatMsgIdx = tieredMsgs.findIndex((m) => m.role === 'user' && m.content === '안녕');
    const dynMacroIdx = tieredMsgs.findIndex((m) => m.content.includes('AFFECTION_DYNAMIC=-160'));
    const dynKwIdx = tieredMsgs.findIndex((m) => m.content.includes('DYNAMIC_SIEUN_SHEET'));
    assert.ok(staticIdx >= 0 && staticIdx < firstChatMsgIdx, 'Static alwaysActive lorebook must sit BEFORE chat in cached prefix');
    assert.ok(tieredMsgs[staticIdx]._cachePoint === true || tieredMsgs.slice(0, firstChatMsgIdx).some((m) => m._cachePoint === true));
    assert.ok(dynMacroIdx > firstChatMsgIdx, 'Macro-dependent alwaysActive lorebook must stay AFTER chat');
    assert.ok(dynKwIdx > firstChatMsgIdx, 'Keyword lorebook must stay AFTER chat');

    const auditJp = relay.auditDraftWithDeterministicGuards(
        '「まだ実感わかない？」彼は封筒を受け取り、とてもゆっくり、ごくわずかに、ほんの少し後ろへ下がった。',
        { userText: '「まだ実感わかない？」とレンは聞いた。', personaName: 'レン', isRpMode: true }
    );
    const jpCodes = new Set(auditJp.issues.map((i) => i.code));
    assert.ok(jpCodes.has('rp_impersonation'));
    assert.ok(jpCodes.has('crutch_adverb_overuse'));
    assert.ok(jpCodes.has('user_quote_echo'));
});

test('Anthropic cache_control + preset sampling fallback, deterministic guards, and Two-Pass 2-stage pipeline', async () => {
    const capturedAnthropic = [];
    const anthropicUpstream = http.createServer((req, res) => {
        const chunks = [];
        req.on('data', (c) => chunks.push(c));
        req.on('end', () => {
            const parsed = JSON.parse(Buffer.concat(chunks).toString('utf8'));
            capturedAnthropic.push(parsed);
            res.writeHead(200, { 'Content-Type': 'application/json; charset=utf-8' });
            res.end(JSON.stringify({
                id: 'msg_test',
                model: parsed.model,
                content: [{ type: 'text', text: 'Anthropic cached reply.' }],
                usage: { input_tokens: 100, cache_read_input_tokens: 800, cache_creation_input_tokens: 50, output_tokens: 40 },
            }));
        });
    });
    await new Promise((r) => anthropicUpstream.listen(0, '127.0.0.1', r));
    const antPort = anthropicUpstream.address().port;

    const capturedOai = [];
    const oaiUpstream = http.createServer((req, res) => {
        const chunks = [];
        req.on('data', (c) => chunks.push(c));
        req.on('end', () => {
            const parsed = JSON.parse(Buffer.concat(chunks).toString('utf8'));
            capturedOai.push(parsed);
            const isDraftPass = parsed.messages.some((m) => String(m.content || '').includes('[TWO-PASS DRAFT ENGINE — PASS 1'));
            const replyText = isDraftPass
                ? '그가 서류를 받아 들고 아주 천천히 고개를 들었다. 아주 짧게 숨을 삼키더니 아주 낮게 중얼거렸다. "아직 느낌이 안 와?"'
                : '문고리가 철컥 잠기는 소리가 복도 끝에서 먼저 끊겼다.\n<statusdata>\n📖 Leave HUD · 오후 · 음악실\n• 현장: 강다인\n• 다음 씨앗: 잠긴 문\n</statusdata>';
            res.writeHead(200, { 'Content-Type': 'application/json; charset=utf-8' });
            res.end(JSON.stringify({
                id: 'oai_test',
                model: parsed.model,
                choices: [{ index: 0, message: { role: 'assistant', content: replyText }, finish_reason: 'stop' }],
                usage: { prompt_tokens: 500, completion_tokens: 80, prompt_cache_hit_tokens: isDraftPass ? 0 : 400 },
            }));
        });
    });
    await new Promise((r) => oaiUpstream.listen(0, '127.0.0.1', r));
    const oaiPort = oaiUpstream.address().port;

    try {
        // Unit checks on extractTerminalSceneTail & auditDraftWithDeterministicGuards
        const tail = relay.extractTerminalSceneTail([
            { role: 'user', raw: '문 열어.' },
            { role: 'char', raw: '<thinking>plan</thinking>\n강다인이 빗장을 손끝으로 눌렀다.\n<statusdata>\nHUD\n</statusdata>\n[☀️][7°C][2025.03.03]\n<!-- HAYAKU_STATE_PACKET_START -->{}<!-- HAYAKU_STATE_PACKET_END -->' },
        ], 2400);
        assert.equal(tail, '강다인이 빗장을 손끝으로 눌렀다.');

        const guardAudit = relay.auditDraftWithDeterministicGuards(
            '[☀️][7°C]\n<statusdata>\nHUD\n</statusdata>\n강다인이 빗장을 손끝으로 눌렀다. 강다인이 빗장을 손끝으로 눌렀다.\n진우가 조용히 웃었다. 아주 천천히, 아주 짧게, 아주 낮게 대답했다. "아직 느낌이 안 와?"',
            {
                prevAssistantText: '강다인이 빗장을 손끝으로 눌렀다. 음악실 문틈 사이로 차가운 복도 공기가 흘러들어오고 있었다.',
                userText: '"아직 느낌이 안 와?" 진우는 가만히 물었다.',
                personaName: '진우',
                isRpMode: true,
            }
        );
        const issueCodes = new Set(guardAudit.issues.map((i) => i.code));
        assert.equal(guardAudit.ok, false);
        assert.ok(issueCodes.has('prior_turn_regression'));
        assert.ok(issueCodes.has('rp_impersonation'));
        assert.ok(issueCodes.has('crutch_adverb_overuse'));
        assert.ok(issueCodes.has('user_quote_echo'));
        assert.ok(issueCodes.has('footer_order_violation'));

        // 1) Anthropic cache_control + Leave sampling fallback
        const tok1 = 'ant-cache-token';
        const srv1 = relay.createRelayServer({
            token: tok1,
            configOverride: {
                activeProfileId: 'prof-ant',
                directPresetId: 'bundled:leave',
                profiles: [{
                    id: 'prof-ant',
                    name: 'Claude Blank Sampling',
                    providerType: 'anthropic',
                    baseUrl: `http://127.0.0.1:${antPort}/v1/messages`,
                    apiKey: 'sk-ant-test',
                    model: 'claude-sonnet-4-20250514',
                    temperature: '',
                    maxTokens: '',
                }],
            },
        });
        await new Promise((r) => srv1.listen(0, '127.0.0.1', r));
        const port1 = srv1.address().port;
        try {
            const hdrs1 = { 'X-RisuStand-Token': tok1, 'Content-Type': 'application/json' };
            await requestHttp(port1, {
                method: 'POST',
                path: '/api/pc/poll',
                headers: hdrs1,
                body: JSON.stringify({
                    catalog: { characters: [{ index: 0, name: 'CharA', chats: [{ index: 0, id: 'c0', name: 'Chat 1', msgCount: 2 }] }] },
                    snapshot: {
                        charIndex: 0,
                        chatIndex: 0,
                        charName: 'CharA',
                        chatName: 'Chat 1',
                        isPcActive: false,
                        charContext: { name: 'CharA', desc: 'Campus room.' },
                        messages: [{ index: 0, role: 'user', raw: 'Hi' }, { index: 1, role: 'char', raw: 'Hello there.' }],
                    },
                }),
            });
            const sendAnt = await requestHttp(port1, {
                method: 'POST',
                path: '/api/chat/send',
                headers: hdrs1,
                body: JSON.stringify({ charIndex: 0, chatIndex: 0, text: 'Continue cleanly.' }),
            });
            assert.equal(sendAnt.status, 200);
            for (let i = 0; i < 60 && capturedAnthropic.length === 0; i += 1) await new Promise((r) => setTimeout(r, 20));
            assert.equal(capturedAnthropic.length, 1);
            const antBody = capturedAnthropic[0];
            assert.equal(antBody.temperature, 0.8, 'Leave preset temperature 0.8 should apply when profile leaves it blank');
            assert.equal(antBody.max_tokens, 16384, 'Leave preset maxResponse 16384 should apply when profile leaves it blank');
            assert.ok(Array.isArray(antBody.system), 'Anthropic system should serialize as content-block array when cachePoint is active');
            assert.ok(antBody.system.some((b) => b.cache_control && b.cache_control.type === 'ephemeral'));
        } finally {
            await new Promise((r) => srv1.close(r));
        }

        // 2) Two-pass pipeline end-to-end + Web UI script & config API
        const tok2 = 'two-pass-token';
        const srv2 = relay.createRelayServer({
            token: tok2,
            configOverride: {
                activeProfileId: 'prof-oai',
                directPresetId: 'bundled:leave',
                directHistoryMode: 'chunked',
                directPipelineMode: 'two_pass',
                profiles: [{
                    id: 'prof-oai',
                    name: 'DeepSeek Main',
                    providerType: 'openai_compat',
                    baseUrl: `http://127.0.0.1:${oaiPort}/v1/chat/completions`,
                    apiKey: 'sk-oai-test',
                    model: 'deepseek-v4.1-flash:1017-cloud',
                    temperature: '0.6',
                    maxTokens: '2048',
                }],
            },
        });
        await new Promise((r) => srv2.listen(0, '127.0.0.1', r));
        const port2 = srv2.address().port;
        try {
            const hdrs2 = { 'X-RisuStand-Token': tok2, 'Content-Type': 'application/json' };
            await requestHttp(port2, {
                method: 'POST',
                path: '/api/pc/poll',
                headers: hdrs2,
                body: JSON.stringify({
                    catalog: { characters: [{ index: 0, name: 'CharA', chats: [{ index: 0, id: 'c0', name: 'Chat 1', msgCount: 2 }] }] },
                    snapshot: {
                        charIndex: 0,
                        chatIndex: 0,
                        charName: 'CharA',
                        chatName: 'Chat 1',
                        isPcActive: false,
                        charContext: { name: 'CharA', personaName: '진우', desc: 'Campus room.' },
                        messages: [{ index: 0, role: 'user', raw: '문 열어.' }, { index: 1, role: 'char', raw: '강다인이 빗장을 손끝으로 눌렀다.\n<statusdata>\nHUD\n</statusdata>' }],
                    },
                }),
            });
            const send2 = await requestHttp(port2, {
                method: 'POST',
                path: '/api/chat/send',
                headers: hdrs2,
                body: JSON.stringify({ charIndex: 0, chatIndex: 0, text: '"아직 느낌이 안 와?" 진우는 가만히 물었다.' }),
            });
            assert.equal(send2.status, 200);
            for (let i = 0; i < 80 && capturedOai.length < 2; i += 1) await new Promise((r) => setTimeout(r, 20));
            assert.equal(capturedOai.length, 2, 'Two-pass mode must issue Pass 1 draft + Pass 2 polish');
            assert.equal(capturedOai[1].temperature, 0.6, 'Explicit profile temperature must override Leave preset');
            assert.equal(capturedOai[1].max_tokens, 2048, 'Explicit profile maxTokens must override Leave preset');
            assert.ok(!capturedOai[1].messages.some((m) => '_cachePoint' in m), '_cachePoint metadata must be stripped for OpenAI payloads');
            const pass2Text = capturedOai[1].messages.map((m) => m.content).join('\n');
            assert.ok(pass2Text.includes('[TWO-PASS EDITORIAL POLISH — PASS 2 FINISHING]'));
            assert.ok(pass2Text.includes('crutch_adverb_overuse'));
            assert.ok(pass2Text.includes('user_quote_echo'));
            assert.ok(pass2Text.includes('rp_impersonation'));

            const logsRes = JSON.parse((await requestHttp(port2, { path: '/api/logs', headers: hdrs2 })).body);
            const pass2Log = logsRes.logs.find((l) => l.source === 'direct_chat');
            const pass1Log = logsRes.logs.find((l) => l.source === 'direct_draft');
            assert.ok(pass2Log && pass2Log.cacheGuard.eligible === true);
            assert.ok(pass1Log && pass1Log.cacheGuard.eligible === false, 'Pass 1 direct_draft must be excluded from main Cache Guard lane');

            const cfgRes = JSON.parse((await requestHttp(port2, {
                method: 'POST',
                path: '/api/router/config',
                headers: hdrs2,
                body: JSON.stringify({ directHistoryMode: 'full', directPipelineMode: 'single' }),
            })).body);
            assert.equal(cfgRes.directHistoryMode, 'full');
            assert.equal(cfgRes.directPipelineMode, 'single');

            const htmlRes = await requestHttp(port2, { path: '/' });
            assert.ok(htmlRes.body.includes('id="directHistoryModeSel"'));
            assert.ok(htmlRes.body.includes('id="directPipelineModeSel"'));
            const scriptMatch = htmlRes.body.match(/<script>([\s\S]*?)<\/script>/);
            assert.ok(scriptMatch);
            new vm.Script(scriptMatch[1], { filename: 'webapp-two-pass-inline.js' });
        } finally {
            await new Promise((r) => srv2.close(r));
        }
    } finally {
        if (typeof anthropicUpstream.closeAllConnections === 'function') anthropicUpstream.closeAllConnections();
        if (typeof oaiUpstream.closeAllConnections === 'function') oaiUpstream.closeAllConnections();
        await new Promise((r) => anthropicUpstream.close(r));
        await new Promise((r) => oaiUpstream.close(r));
    }
});

test('home tab UI and bot thumbnail endpoints (custom upload, default reset, auth, uncached asset rejection)', async () => {
    const tok = 'home-thumb-test-token';
    const server = relay.createRelayServer({ token: tok, configOverride: {} });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    const requestBinary = (reqPath, headers = {}) => new Promise((resolve, reject) => {
        const req = http.request({ host: '127.0.0.1', port, method: 'GET', path: reqPath, headers }, (res) => {
            const chunks = [];
            res.on('data', (c) => chunks.push(c));
            res.on('end', () => resolve({
                status: res.statusCode,
                headers: res.headers,
                buf: Buffer.concat(chunks),
            }));
        });
        req.on('error', reject);
        req.end();
    });
    try {
        const htmlRes = await requestHttp(port, { path: '/' });
        assert.equal(htmlRes.status, 200);
        assert.ok(htmlRes.body.includes('id="tab-home"'));
        assert.ok(htmlRes.body.includes('data-tab="home"'));
        assert.ok(htmlRes.body.includes('id="thumbPickerModal"'));
        assert.ok(htmlRes.body.includes('tab-chat-active'));
        assert.ok(!htmlRes.body.includes('data-tab="bots"'));

        const unauthThumb = await requestBinary('/api/asset/bot-thumb/c1');
        assert.equal(unauthThumb.status, 401);

        // Tiny valid 1x1 transparent PNG
        const pngB64 = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=';
        const expectedPng = Buffer.from(pngB64, 'base64');
        const hdrs = { 'X-RisuStand-Token': tok, 'Content-Type': 'application/json' };

        const postCustom = await requestHttp(port, {
            method: 'POST',
            path: '/api/bot-thumb',
            headers: hdrs,
            body: JSON.stringify({
                chaId: 'c1',
                source: 'custom',
                dataUri: 'data:image/png;base64,' + pngB64,
            }),
        });
        assert.equal(postCustom.status, 200);
        const postCustomJson = JSON.parse(postCustom.body);
        assert.equal(postCustomJson.ok, true);
        assert.equal(postCustomJson.botThumbs.c1.source, 'custom');

        const getCustom = await requestBinary('/api/asset/bot-thumb/c1', { 'X-RisuStand-Token': tok });
        assert.equal(getCustom.status, 200);
        assert.equal(getCustom.headers['content-type'], 'image/png');
        assert.deepEqual(getCustom.buf, expectedPng);

        const stateRes = await requestHttp(port, { path: '/api/state', headers: { 'X-RisuStand-Token': tok } });
        assert.equal(stateRes.status, 200);
        const stateJson = JSON.parse(stateRes.body);
        assert.equal(stateJson.botThumbs.c1.source, 'custom');

        const postDefault = await requestHttp(port, {
            method: 'POST',
            path: '/api/bot-thumb',
            headers: hdrs,
            body: JSON.stringify({ chaId: 'c1', source: 'default' }),
        });
        assert.equal(postDefault.status, 200);

        const afterReset = await requestBinary('/api/asset/bot-thumb/c1', { 'X-RisuStand-Token': tok });
        assert.equal(afterReset.status, 404);

        const uncachedAsset = await requestHttp(port, {
            method: 'POST',
            path: '/api/bot-thumb',
            headers: hdrs,
            body: JSON.stringify({ chaId: 'c1', charIndex: 0, source: 'asset', assetIndex: 0 }),
        });
        assert.equal(uncachedAsset.status, 400);

        // Regression checks for /favicon.ico, mobile-web-app-capable meta, postMessage null guard, and idle count CSS
        const favRes = await requestHttp(port, { path: '/favicon.ico' });
        assert.equal(favRes.status, 204);
        assert.ok(htmlRes.body.includes('name="mobile-web-app-capable"'));
        assert.ok(htmlRes.body.includes("document.getElementById('pluginGuiFrame') === frame && frame.contentWindow"));
        assert.ok(htmlRes.body.includes('.rs-pfm-stage [data-am-count-region][x-am-count-visible="false"]'));
        assert.ok(htmlRes.body.includes('id="chatPinnedPluginCtrl"'));
        assert.ok(htmlRes.body.includes('data-pfm-opt-show'));
        assert.ok(htmlRes.body.includes('data-pfm-opt-place'));
        assert.ok(htmlRes.body.includes('data-pfm-opt-align'));
        assert.ok(htmlRes.body.includes('data-pfm-opt-nudge'));
        assert.ok(htmlRes.body.includes('renderChatFloatingControls'));
        assert.ok(htmlRes.body.includes('id="pluginSurfaceStyleHost"'));
        assert.ok(htmlRes.body.includes('function syncPluginSurfaceStyles('));
        assert.ok(htmlRes.body.includes('#pluginFloatingModal.is-action-overlay .plg-float-dialog'));
        assert.ok(htmlRes.body.includes("'data-am-viewer-action'"));
        assert.ok(htmlRes.body.includes('pluginSurfaceStyles'));
        assert.ok(htmlRes.body.includes('extractFixedMenuSelectorsFromStyles'));
        assert.ok(htmlRes.body.includes('appendMdProseSegment'));
        assert.ok(htmlRes.body.includes('pluginModalRules'));
        assert.ok(htmlRes.body.includes('shouldOpenPluginOverlay'));
        assert.ok(htmlRes.body.includes('data-pfm-modal-rule'));
        assert.ok(htmlRes.body.includes('data-pfm-suppress-modal'));
        assert.ok(!htmlRes.body.includes('id="pluginFloatingDock"'));
        assert.ok(!htmlRes.body.includes('id="pluginRootFloatingHost"'));
        assert.ok(!htmlRes.body.includes('data-pfm-open-gui'));
        const uiScript = htmlRes.body.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(uiScript);
        new vm.Script(uiScript[1], { filename: 'webapp-floating-ui-regression.js' });

        // CSS-scoped RisuAI chat container selectors and style-declared fixed bot menu detection
        const cssScopeMatch = uiScript[1].match(/function sanitizeBotCss[\s\S]*?function sanitizeBotNode/);
        assert.ok(cssScopeMatch);
        const cssScopeCtx = {};
        vm.runInNewContext(cssScopeMatch[0].replace(/function sanitizeBotNode$/, ''), cssScopeCtx);
        const scopedChat = cssScopeCtx.scopeBotCss('.chattext p { color: #123; } .risu-chat em { font-style: italic; }');
        assert.ok(scopedChat.includes('.rs-bot-html p') && scopedChat.includes('color: #123;'));
        assert.ok(scopedChat.includes('.rs-bot-html em') && scopedChat.includes('font-style: italic;'));

        const fixedFnMatch = uiScript[1].match(/const BOT_FIXED_CLASS_SEL[\s\S]*?function syncBotBackground/);
        assert.ok(fixedFnMatch);
        const fixedMenuCtx = {};
        vm.runInNewContext(fixedFnMatch[0].replace(/function syncBotBackground$/, ''), fixedMenuCtx);
        const mkNode = (tag, { cls = '', style = '', text = '' } = {}) => ({
            nodeType: 1,
            tagName: tag.toUpperCase(),
            className: cls,
            textContent: text,
            children: [],
            parentElement: null,
            getAttribute(k) { return k === 'style' ? style : (k === 'class' ? cls : null); },
            appendChild(c) { c.parentElement = this; this.children.push(c); return c; },
            remove() {
                if (this.parentElement) {
                    this.parentElement.children = this.parentElement.children.filter((x) => x !== this);
                    this.parentElement = null;
                }
            },
            querySelectorAll(sel) {
                const out = [];
                const parts = sel.split(',').map((s) => s.trim());
                const matchesOne = (node, s) => {
                    if (s === 'style') return node.tagName === 'STYLE';
                    if (s.startsWith('.')) return node.className.split(/\s+/).includes(s.slice(1));
                    const attrMatch = s.match(/^\[class\*="([^"]+)"/i);
                    if (attrMatch) return node.className.toLowerCase().includes(attrMatch[1].toLowerCase());
                    return false;
                };
                const walk = (n) => { for (const c of n.children) { if (parts.some((p) => matchesOne(c, p))) out.push(c); walk(c); } };
                walk(this);
                return out;
            },
            querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
        });
        const badgeContainer = mkNode('div');
        badgeContainer.appendChild(mkNode('style', { text: '.slogm-badge { position: fixed; top: 14px; right: 14px; }' }));
        badgeContainer.appendChild(mkNode('label', { cls: 'slogm-badge', text: '플래그 0' }));
        assert.equal(fixedMenuCtx.containerHasBotFixedMenu(badgeContainer), true, 'CSS-declared fixed label badge must be detected');

        // Cross-container detection: backgroundHTML <style> declaring .hy-float { position: fixed; } + msg .hy-ui wrapper
        const bgStyleHost = mkNode('div');
        bgStyleHost.appendChild(mkNode('style', { text: '.hy-float { position: fixed; right: 18px; top: 88px; } .hy-panel { position: fixed; right: 0; }' }));
        const hyMsgContainer = mkNode('div');
        const hyUi = hyMsgContainer.appendChild(mkNode('div', { cls: 'hy-ui' }));
        hyUi.appendChild(mkNode('button', { cls: 'hy-float', text: '유혜연' }));
        hyUi.appendChild(mkNode('div', { cls: 'hy-panel', text: '패널' }));
        assert.equal(fixedMenuCtx.containerHasBotFixedMenu(hyMsgContainer, bgStyleHost), true, 'backgroundHTML style fixed rule must detect .hy-ui/.hy-float in message');
        assert.ok(fixedMenuCtx.isSelfContainedFixedUiWrapper(hyUi, fixedMenuCtx.extractFixedMenuSelectorsFromStyles(hyMsgContainer, bgStyleHost)));
        fixedMenuCtx.stripBotFixedMenuNodes(hyMsgContainer, bgStyleHost);
        assert.equal(hyMsgContainer.children.length, 0, 'stripped self-contained .hy-ui wrapper leaves no duplicate in bubble');
    } finally {
        await new Promise((r) => server.close(r));
    }
});

test('select_target prioritizes ahead of sync_all, supports fast Host RPC switch & fallback, and web selectTarget script compiles', async () => {
    const tok = 'select-target-priority-tok';
    const server = relay.createRelayServer({ token: tok, configOverride: {} });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    const hdrs = { 'X-RisuStand-Token': tok, 'Content-Type': 'application/json' };
    try {
        // Verify client selectTarget / clearPendingTargetSwitch script compiles cleanly
        const htmlRes = await requestHttp(port, { path: '/' });
        assert.equal(htmlRes.status, 200);
        const uiScript = htmlRes.body.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(uiScript);
        new vm.Script(uiScript[1], { filename: 'webapp-select-target.js' });
        assert.ok(uiScript[1].includes('clearPendingTargetSwitch'));
        assert.ok(uiScript[1].includes('fastSwitch') || uiScript[1].includes('res.snapshot'));
        assert.ok(htmlRes.body.includes('id="afCompact"') && htmlRes.body.includes('id="afOriginal"'));
        assert.ok(uiScript[1].includes('setAssetFit') && uiScript[1].includes('applyCompactBotAssetFit'));
        assert.ok(htmlRes.body.includes('asset-fit-compact'));

        // Drain any leftover module-level state.commandQueue entries from earlier tests
        for (let d = 0; d < 6; d += 1) {
            const drainRes = JSON.parse((await requestHttp(port, {
                method: 'POST',
                path: '/api/pc/poll',
                headers: hdrs,
                body: JSON.stringify({ supportsBatchCommands: true }),
            })).body);
            if (!Array.isArray(drainRes.commands) || drainRes.commands.length === 0) break;
        }

        // Queue sync_all first, then select_target; verify sync_all is dropped and select_target is delivered first
        const sRes = await requestHttp(port, { method: 'POST', path: '/api/command', headers: hdrs, body: JSON.stringify({ type: 'sync_all' }) });
        assert.equal(sRes.status, 200);
        const tRes = await requestHttp(port, { method: 'POST', path: '/api/command', headers: hdrs, body: JSON.stringify({ type: 'select_target', payload: { charIndex: 2, chatIndex: 3 } }) });
        assert.equal(tRes.status, 200);

        const pollRes1 = await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({
                supportsBatchCommands: true,
                snapshot: { charIndex: 0, chatIndex: 0, charName: 'Bot0', chatName: 'C0', isPcActive: true, totalMessages: 1, messages: [{ index: 0, role: 'char', raw: 'hi', html: 'hi', text: 'hi' }] },
            }),
        });
        assert.equal(pollRes1.status, 200);
        const pollBody1 = JSON.parse(pollRes1.body);
        assert.equal(pollBody1.commands.length, 1);
        assert.equal(pollBody1.commands[0].type, 'select_target');
        assert.deepEqual(pollBody1.commands[0].payload, { charIndex: 2, chatIndex: 3 });

        // Helper that pumps /api/pc/rpc-wait, replying [] to background db.listPluginsMeta
        // until the target RPC op arrives and is answered cleanly.
        const pumpRpcUntil = async (targetOp, respondFn) => {
            for (let attempt = 0; attempt < 6; attempt += 1) {
                const waitRes = JSON.parse((await requestHttp(port, {
                    method: 'POST',
                    path: '/api/pc/rpc-wait',
                    headers: hdrs,
                    body: JSON.stringify({ timeoutMs: 1500 }),
                })).body);
                const calls = Array.isArray(waitRes.calls) ? waitRes.calls : [];
                if (!calls.length) continue;
                let matchedCall = null;
                const results = [];
                for (const c of calls) {
                    if (c.op === targetOp && !matchedCall) {
                        matchedCall = c;
                        results.push(respondFn(c));
                    } else if (c.op === 'db.listPluginsMeta') {
                        results.push({ id: c.id, ok: true, value: [] });
                    } else {
                        results.push({ id: c.id, ok: true, value: null });
                    }
                }
                await requestHttp(port, {
                    method: 'POST',
                    path: '/api/pc/rpc-result',
                    headers: hdrs,
                    body: JSON.stringify({ results }),
                });
                if (matchedCall) return matchedCall;
            }
            return null;
        };

        // 1) Fast switch via bridge.selectTarget
        const pumpPromise1 = pumpRpcUntil('bridge.selectTarget', (c) => ({
            id: c.id,
            ok: true,
            value: { ok: true, charIndex: c.args[0], chatIndex: c.args[1] },
        }));
        await new Promise((r) => setTimeout(r, 40));
        const fastCmdPromise = requestHttp(port, {
            method: 'POST',
            path: '/api/command',
            headers: hdrs,
            body: JSON.stringify({ type: 'select_target', payload: { charIndex: 1, chatIndex: 2 } }),
        });
        const rpcCall1 = await pumpPromise1;
        assert.ok(rpcCall1, 'select_target must invoke bridge.selectTarget when Host RPC is active');
        assert.deepEqual(rpcCall1.args, [1, 2]);
        await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({
                snapshot: { charIndex: 1, chatIndex: 2, charName: 'Bot1', chatName: 'Room 2', isPcActive: false, totalMessages: 1, messages: [{ index: 0, role: 'char', raw: 'ok', html: 'ok', text: 'ok' }] },
            }),
        });
        const fastResBody = JSON.parse((await fastCmdPromise).body);
        assert.equal(fastResBody.ok, true);
        assert.equal(fastResBody.fastSwitch, true);
        assert.equal(fastResBody.snapshot.charIndex, 1);
        assert.equal(fastResBody.snapshot.chatIndex, 2);

        // 2) Legacy plugin returning Unsupported host RPC op falls back to queued select_target
        const pumpPromise2 = pumpRpcUntil('bridge.selectTarget', (c) => ({
            id: c.id,
            ok: false,
            error: 'Unsupported host RPC op: bridge.selectTarget',
        }));
        await new Promise((r) => setTimeout(r, 40));
        const fallbackCmdPromise = requestHttp(port, {
            method: 'POST',
            path: '/api/command',
            headers: hdrs,
            body: JSON.stringify({ type: 'select_target', payload: { charIndex: 0, chatIndex: 1 } }),
        });
        const rpcCall2 = await pumpPromise2;
        assert.ok(rpcCall2);
        const fbBody = JSON.parse((await fallbackCmdPromise).body);
        assert.equal(fbBody.ok, true);
        const pollFb = JSON.parse((await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({ supportsBatchCommands: true }),
        })).body);
        assert.equal(pollFb.commands[0].type, 'select_target');
        assert.deepEqual(pollFb.commands[0].payload, { charIndex: 0, chatIndex: 1 });
    } finally {
        if (typeof server.closeAllConnections === 'function') server.closeAllConnections();
        await new Promise((r) => server.close(r));
    }
});

test('2-page book pagination guards atomic polaroid assets, relaxes tall text blocks, and fixes risustand.js spreadIdx', async () => {
    const server = relay.createRelayServer({ token: 'book-pagination-token' });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        const htmlRes = await requestHttp(port, { path: '/' });
        assert.equal(htmlRes.status, 200);
        const html = htmlRes.body;

        for (const marker of [
            '--book-col-h',
            'prepareBookPaginationBlocks',
            'data-rs-book-atomic',
            'data-rs-book-breakable',
            'data-rs-book-flow',
            'orphans:2; widows:2;',
            'padding:12px 0',
            'ResizeObserver',
        ]) {
            assert.ok(html.includes(marker), `Expected ${marker} in relay web UI`);
        }

        const scriptMatch = html.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-book-pagination-inline.js' });

        const bgFnMatch = scriptMatch[1].match(/function extractCssBgImageUrl[\s\S]*?function ensureBotAssetRatio/);
        const prepFnMatch = scriptMatch[1].match(/function prepareBookPaginationBlocks[\s\S]*?function layoutBookSpreads/);
        assert.ok(bgFnMatch && prepFnMatch, 'Expected extractCssBgImageUrl and prepareBookPaginationBlocks functions');

        const makeEl = (tag, opts = {}) => {
            const attrs = new Map();
            const classes = (opts.className || '').split(/\s+/).filter(Boolean);
            const el = {
                tagName: tag.toUpperCase(),
                children: [],
                parentElement: null,
                style: { ...(opts.style || {}) },
                offsetHeight: opts.offsetHeight || 0,
                scrollHeight: opts.scrollHeight || opts.offsetHeight || 0,
                _text: opts.text || '',
                _cs: opts.cs || {},
                classList: {
                    contains: (c) => classes.includes(c),
                },
                getAttribute: (k) => (attrs.has(k) ? attrs.get(k) : null),
                setAttribute: (k, v) => attrs.set(k, String(v)),
                removeAttribute: (k) => attrs.delete(k),
                hasAttribute: (k) => attrs.has(k),
                append(...kids) {
                    for (const k of kids) {
                        k.parentElement = el;
                        el.children.push(k);
                    }
                    return el;
                },
                get textContent() {
                    return el._text + el.children.map((c) => c.textContent).join('');
                },
            };
            if (opts.attrs) {
                for (const [k, v] of Object.entries(opts.attrs)) attrs.set(k, String(v));
            }
            const matchSimple = (node, simple) => {
                let s = simple.trim();
                if (!s) return false;
                const tagM = s.match(/^[a-zA-Z0-9_-]+/);
                if (tagM) {
                    if (node.tagName.toLowerCase() !== tagM[0].toLowerCase()) return false;
                    s = s.slice(tagM[0].length);
                }
                while (s.length) {
                    if (s[0] === '.') {
                        const cm = s.slice(1).match(/^[a-zA-Z0-9_-]+/);
                        if (!cm || !node.classList.contains(cm[0])) return false;
                        s = s.slice(1 + cm[0].length);
                    } else if (s[0] === '[') {
                        const end = s.indexOf(']');
                        if (end < 0) return false;
                        const inner = s.slice(1, end);
                        const eqIdx = inner.indexOf('=');
                        if (eqIdx >= 0) {
                            const attrName = inner.slice(0, eqIdx).trim();
                            const attrVal = inner.slice(eqIdx + 1).trim().replace(/^["']|["']$/g, '');
                            if (node.getAttribute(attrName) !== attrVal) return false;
                        } else if (!node.hasAttribute(inner.trim())) {
                            return false;
                        }
                        s = s.slice(end + 1);
                    } else {
                        return false;
                    }
                }
                return true;
            };
            const matchSingle = (node, sel) => {
                const parts = sel.trim().split(/\s+/).filter(Boolean);
                if (!parts.length) return false;
                if (!matchSimple(node, parts[parts.length - 1])) return false;
                let cur = node.parentElement;
                for (let i = parts.length - 2; i >= 0; i -= 1) {
                    while (cur && !matchSimple(cur, parts[i])) cur = cur.parentElement;
                    if (!cur) return false;
                    cur = cur.parentElement;
                }
                return true;
            };
            el.matches = (selList) => selList.split(',').some((s) => matchSingle(el, s));
            el.closest = (selList) => {
                let cur = el;
                while (cur) {
                    if (cur.matches(selList)) return cur;
                    cur = cur.parentElement;
                }
                return null;
            };
            el.querySelectorAll = (selList) => {
                const out = [];
                const walk = (node) => {
                    for (const ch of node.children) {
                        if (ch.matches(selList)) out.push(ch);
                        walk(ch);
                    }
                };
                walk(el);
                return out;
            };
            el.querySelector = (selList) => el.querySelectorAll(selList)[0] || null;
            return el;
        };

        const cols = makeEl('div', { className: 'book-columns' });
        const botBlock = makeEl('div', { className: 'book-char-block' });
        const botHtml = makeEl('div', { className: 'rs-bot-html' });

        // 1) CLAUGEM-style polaroid card with <img>, tape, and footer
        const polaroidWrap = makeEl('div', { className: 'polaroid-wrap', offsetHeight: 280 });
        const polaroidCard = makeEl('div', { className: 'polaroid-card', offsetHeight: 260 });
        const tape = makeEl('div', { className: 'polaroid-tape' });
        const img = makeEl('img', { attrs: { src: '/api/asset/a.webp' }, offsetHeight: 190 });
        const footer = makeEl('div', { className: 'polaroid-footer', text: 'CLAUGEM' });
        polaroidCard.append(tape, img, footer);
        polaroidWrap.append(polaroidCard);

        // Prose & divider inside the same .rs-bot-html
        const hr = makeEl('hr');
        const proseSeg = makeEl('span', { className: 'rs-prose-seg', text: '욕조 가장자리에서 하연이 일어섰다. '.repeat(8) });

        // 2) CSS background-image polaroid card
        const bgWrap = makeEl('div', { className: 'bg-polaroid-wrap', offsetHeight: 240 });
        const bgCard = makeEl('div', { className: 'bg-polaroid-photo', cs: { backgroundImage: 'url("/api/asset/b.webp")' }, offsetHeight: 200 });
        const bgFooter = makeEl('div', { className: 'polaroid-footer', text: 'CLAUGEM' });
        bgWrap.append(bgCard, bgFooter);

        // 3) Tall overflow:hidden prose wrapper
        const tallProseWrap = makeEl('div', {
            className: 'prose-shell',
            text: '긴 본문 텍스트 '.repeat(30),
            offsetHeight: 540,
            scrollHeight: 680,
            cs: { overflow: 'hidden', overflowY: 'hidden', display: 'block' },
        });

        // 4) Oversized polaroid taller than column
        const giantWrap = makeEl('div', { className: 'giant-polaroid', offsetHeight: 620, scrollHeight: 620 });
        const giantImg = makeEl('img', { attrs: { src: '/api/asset/giant.webp' }, offsetHeight: 580 });
        giantWrap.append(giantImg);

        botHtml.append(polaroidWrap, hr, proseSeg, bgWrap, tallProseWrap, giantWrap);
        botBlock.append(botHtml);

        // 5) Tall .book-user-block
        const tallUserBlock = makeEl('div', {
            className: 'book-user-block',
            text: '유저 입력 '.repeat(40),
            offsetHeight: 520,
            scrollHeight: 520,
        });

        cols.append(botBlock, tallUserBlock);

        const ctx = {
            getComputedStyle: (el) => ({ display: 'block', overflow: 'visible', overflowY: 'visible', contain: 'none', flexDirection: 'row', ...(el._cs || {}) }),
        };
        vm.runInNewContext(
            bgFnMatch[0].replace(/function ensureBotAssetRatio$/, '') + '\n' +
            prepFnMatch[0].replace(/function layoutBookSpreads$/, ''),
            ctx
        );

        const colH = 540;
        ctx.prepareBookPaginationBlocks(cols, colH);

        assert.equal(polaroidWrap.getAttribute('data-rs-book-atomic'), '1', 'Polaroid wrapper around <img> + tape + CLAUGEM footer should be atomic');
        assert.equal(botHtml.getAttribute('data-rs-book-atomic'), null, '.rs-bot-html boundary must not be marked atomic');
        assert.equal(proseSeg.getAttribute('data-rs-book-atomic'), null, 'Prose segment must not be marked atomic');
        assert.equal(bgWrap.getAttribute('data-rs-book-atomic'), '1', 'CSS background-image polaroid wrapper should be atomic');
        assert.equal(tallUserBlock.getAttribute('data-rs-book-breakable'), '1', 'Tall .book-user-block must become breakable');
        assert.equal(tallProseWrap.getAttribute('data-rs-book-flow'), '1', 'Tall overflow:hidden prose wrapper must become breakable flow');
        assert.equal(giantWrap.getAttribute('data-rs-book-scaled'), '1', 'Oversized atomic polaroid must be scaled down to fit colH');
        assert.ok(Number(giantWrap.style.zoom) > 0 && Number(giantWrap.style.zoom) < 1, 'Oversized atomic polaroid zoom must be < 1');

        const goToMatch = scriptMatch[1].match(/function goToBookSpread[\s\S]*?function prepareBookPaginationBlocks/);
        assert.ok(goToMatch, 'Expected goToBookSpread function in relay web UI');
        assert.ok(!goToMatch[0].includes('flipLeaf.offsetWidth'), 'goToBookSpread must not force synchronous offsetWidth reflow');
        assert.ok(!goToMatch[0].includes('bookFlipMidTimer'), 'goToBookSpread must update scrollLeft immediately without bookFlipMidTimer delay');
        assert.ok(html.includes('contain: layout style;') && !/\.book-viewport\s*\{[^}]*will-change:\s*scroll-position/.test(html), 'book-viewport should isolate layout/style without giant will-change scroll layer');
    } finally {
        if (typeof server.closeAllConnections === 'function') server.closeAllConnections();
        await new Promise((r) => server.close(r));
    }

    const pluginSrc = fs.readFileSync(path.join(REPO, 'risustand.js'), 'utf8');
    assert.ok(pluginSrc.includes('prepareEpubPaginationBlocks'), 'risustand.js must include prepareEpubPaginationBlocks');
    assert.ok(pluginSrc.includes('--epub-col-h'), 'risustand.js must set --epub-col-h');
    assert.ok(!/\bspreadIdx\b/.test(pluginSrc), 'risustand.js must not reference undefined spreadIdx');
    const epubGoToMatch = pluginSrc.match(/const goToSpread = [\s\S]*?const extractEpubBgUrl =/);
    assert.ok(epubGoToMatch, 'Expected goToSpread in risustand.js');
    assert.ok(!epubGoToMatch[0].includes('flipLeaf.offsetWidth'), 'risustand.js goToSpread must not force synchronous offsetWidth reflow');
    assert.ok(!epubGoToMatch[0].includes('flipMidTimer'), 'risustand.js goToSpread must not delay vp.scrollLeft behind flipMidTimer');
});

test('Leave lorebook expands {{user}}/{{char}} in comments & variables and prevents alwaysActive/statusdata cascade bloat', () => {
    const leave = relay.loadBundledLeavePreset();
    const loreEntries = [
        {
            key: '',
            comment: '{{user}}',
            alwaysActive: true,
            insertorder: 200,
            content: 'Member {{user}} travels with {{char}}.',
        },
        {
            key: '',
            comment: 'Quick Ref',
            alwaysActive: true,
            insertorder: 190,
            content: 'Cast: 정현석, 이지원, 천하연.',
        },
        {
            key: '',
            comment: '🖼️ ASSET',
            alwaysActive: true,
            insertorder: 180,
            content: '{{#when::toggle_asset_nsfw::is::1}}NSFW_ASSET_TAG{{/when}}',
        },
        {
            key: '',
            comment: '✈️ TRIP',
            alwaysActive: true,
            insertorder: 170,
            content: 'Plan: {{getvar::trip_plan}}',
        },
        {
            key: '정현석,현석',
            comment: '정현석',
            alwaysActive: false,
            insertorder: 120,
            content: 'Character Sheet: Jeong Hyeonseok (off-scene member).',
        },
        {
            key: '이지원,지원',
            comment: '이지원',
            alwaysActive: false,
            insertorder: 110,
            content: 'Character Sheet: Lee Jiwon.',
        },
        {
            key: '천하연,하연',
            comment: '천하연',
            alwaysActive: false,
            insertorder: 100,
            content: 'Character Sheet: Cheon Hayeon (lives in 천호동).',
        },
        {
            key: '천호동',
            comment: '천호동 장소',
            alwaysActive: false,
            insertorder: 90,
            content: 'Location Detail: 천호동 자매 아파트.',
        },
    ];

    const messages = [
        {
            index: 0,
            role: 'user',
            raw: '지원과 하연과 함께 방에 있었다.',
        },
        {
            index: 1,
            role: 'char',
            raw: '하연이 웃으며 지원의 어깨를 쳤다.\n\n<statusdata>\n📖 Leave HUD · 09:00 · 방\n• 현장: 지원, 하연\n• 장면 밖: 정현석 — 1층 추정\n</statusdata>',
        },
    ];

    const snap = {
        charIndex: 0,
        chatIndex: 0,
        charName: '클로젬 여행동아리',
        chatName: 'Chat 1',
        isPcActive: false,
        chatVariables: { trip_plan: "Follow {{user}}'s lead with {{char}}" },
        useLocallySetGlobalVariables: false,
        globalToggleValues: { toggle_asset_nsfw: '1' },
        localToggleValues: {},
        charContext: {
            name: '클로젬 여행동아리',
            desc: 'Ensemble simulation.',
            personaName: '푸딩',
            personaPrompt: 'Member.',
            loreEntries,
            loreDepth: 10,
            loreTokenBudget: 16000,
            loreRecursive: true,
        },
        messages,
    };

    const built = relay.buildDirectPromptMessages({
        preset: leave,
        snap,
        historyMessages: messages,
        userText: '계속 진행하자.',
        remoteToggleValues: {},
    });

    const staticMsg = built.find((m) => m.role === 'system' && m.content.startsWith('[Static World Lorebook]'));
    const dynamicMsg = built.find((m) => m.role === 'system' && m.content.startsWith('[World / Module Lorebook]'));
    assert.ok(staticMsg, 'Static World Lorebook message must be emitted');
    assert.ok(dynamicMsg, 'World / Module Lorebook message must be emitted');

    // 1) {{user}} & {{char}} expanded in comment header and getvar-returned text
    assert.ok(staticMsg.content.includes('[푸딩]\nMember 푸딩 travels with 클로젬 여행동아리.'), 'alwaysActive comment {{user}} and content must expand');
    assert.ok(dynamicMsg.content.includes("Plan: Follow 푸딩's lead with 클로젬 여행동아리"), 'Variable-returned {{user}} and {{char}} must expand');
    assert.ok(!staticMsg.content.includes('{{user}}') && !dynamicMsg.content.includes('{{user}}'), 'No unexpanded {{user}} may remain in lorebooks');
    assert.ok(!staticMsg.content.includes('{{char}}') && !dynamicMsg.content.includes('{{char}}'), 'No unexpanded {{char}} may remain in lorebooks');

    // 2) Static toggle-gated alwaysActive entry stays cached in [Static World Lorebook]
    assert.ok(staticMsg.content.includes('NSFW_ASSET_TAG'), 'Static global-toggle #when entry must stay in [Static World Lorebook]');
    assert.ok(!dynamicMsg.content.includes('NSFW_ASSET_TAG'), 'Static global-toggle #when entry must not leak into [World / Module Lorebook]');

    // 3) Off-scene 정현석 mentioned only in [Quick Ref] and <statusdata> must NOT activate
    assert.ok(!dynamicMsg.content.includes('Character Sheet: Jeong Hyeonseok'), 'alwaysActive [Quick Ref] and <statusdata> off-scene lines must not trigger off-scene character sheet');

    // 4) On-scene 지원, 하연 and recursive keyword 천호동 DO activate
    assert.ok(dynamicMsg.content.includes('Character Sheet: Lee Jiwon.'), 'On-scene keyword entry 이지원 must activate');
    assert.ok(dynamicMsg.content.includes('Character Sheet: Cheon Hayeon'), 'On-scene keyword entry 천하연 must activate');
    assert.ok(dynamicMsg.content.includes('Location Detail: 천호동 자매 아파트.'), 'Keyword-to-keyword recursive lorebook chain must still activate');
});

test('Relay web UI includes multi-entry plugin GUI switcher bar and compiles cleanly', async () => {
    const server = relay.createRelayServer({ token: 'plg-gui-switcher-tok' });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        const htmlRes = await requestHttp(port, { path: '/' });
        assert.equal(htmlRes.status, 200);
        const html = htmlRes.body;
        for (const marker of [
            'pluginGuiEntriesBar',
            'renderPluginGuiEntriesBar',
            '__rsGuiItems',
            '__rsGuiActiveEntry',
            'data-plg-gui-entry',
            '스토리지 기록 상태',
            'storageWrites',
            'recentStorageKeys',
            'pluginGuiLiveToggleBtn',
            'pluginGuiLiveFrame',
            'openLivePluginGuiView',
            '__rsLiveGuiEvent',
            '/api/plugins/live-gui-open',
        ]) {
            assert.ok(html.includes(marker), `Expected ${marker} in relay web UI`);
        }
        const scriptMatch = html.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-plugin-gui-switcher-inline.js' });

        // Verify renderPluginGuiEntriesBar deduplicates identical labels (e.g. 3x 'GRADIA 설정' -> 1)
        const fnMatch = scriptMatch[1].match(/function renderPluginGuiEntriesBar\(\)\s*\{[\s\S]*?\n  \}/);
        assert.ok(fnMatch, 'Expected renderPluginGuiEntriesBar function in inline script');
        const barMock = { style: {}, innerHTML: '' };
        const sandbox = {
            document: { getElementById: (id) => (id === 'pluginGuiEntriesBar' ? barMock : null) },
            esc: (s) => String(s ?? '').replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;').replace(/'/g, '&#39;'),
            pluginGuiState: {
                entryId: 'ui_set_1',
                uiItems: [
                    { id: 'ui_btn_1', kind: 'button', location: 'action', name: 'GRADIA로 인풋 작성하기' },
                    { id: 'ui_set_1', kind: 'setting', location: 'setting', name: 'GRADIA 설정' },
                    { id: 'ui_btn_2', kind: 'button', location: 'hamburger', name: 'GRADIA 설정' },
                    { id: 'ui_btn_3', kind: 'button', location: 'action', name: 'GRADIA 설정' },
                ],
            },
        };
        vm.runInNewContext(`${fnMatch[0]}\nrenderPluginGuiEntriesBar();`, sandbox);
        const btnMatches = barMock.innerHTML.match(/data-plg-gui-entry=/g) || [];
        assert.equal(btnMatches.length, 2, 'Duplicate GRADIA 설정 entries must collapse into 1 pill');
        assert.ok(barMock.innerHTML.includes('data-plg-gui-entry="ui_set_1"'));
    } finally {
        if (typeof server.closeAllConnections === 'function') server.closeAllConnections();
        await new Promise((r) => server.close(r));
    }
});

test('Leave Novel mode strengthens active protagonist guidance across GRADIA compat, pure Leave, and two_pass Pass 1', async () => {
    const leave = relay.loadBundledLeavePreset();
    assert.ok(leave, 'Bundled Leave preset must load');

    const baseSnap = {
        charName: '클로젬 여행동아리',
        charContext: {
            name: '클로젬 여행동아리',
            personaName: '푸딩',
            personaPrompt: 'Active male lead.',
            desc: 'Ensemble modern story.',
        },
    };
    const history = [{ index: 0, role: 'user', raw: '안녕.' }, { index: 1, role: 'char', raw: '지원이 고개를 들었다.' }];

    // 1) GRADIA compat ON + Novel mode ON: hides RP prohibition & injects active protagonist rule
    const gradiaNovelText = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: '지원에게 다가갔다.',
        remoteToggleValues: { toggle_gradia_compat_mode: '1', toggle_writing_mode: '1' },
    }).map((m) => m.content).join('\n');
    assert.ok(!gradiaNovelText.includes('never invent unperformed'), 'GRADIA compat + Novel mode must hide RP prohibition');
    assert.ok(gradiaNovelText.includes('NOVEL MODE — ACTIVE FULL-CAST PROTAGONIST'));
    assert.ok(gradiaNovelText.includes('Novel-mode full-cast authorship'));

    // 2) GRADIA compat ON + RP mode: preserves RP prohibition & omits Novel protagonist rule
    const gradiaRpText = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: '지원에게 다가갔다.',
        remoteToggleValues: { toggle_gradia_compat_mode: '1', toggle_writing_mode: '0' },
    }).map((m) => m.content).join('\n');
    assert.ok(gradiaRpText.includes('never invent unperformed'));
    assert.ok(gradiaRpText.includes('RP player-agency boundaries'));
    assert.ok(!gradiaRpText.includes('NOVEL MODE — ACTIVE FULL-CAST PROTAGONIST'));

    // 3) Pure Leave (GRADIA compat OFF) + Novel mode ON: includes ACTIVE PROTAGONIST PRESENCE rule
    const pureNovelText = relay.buildDirectPromptMessages({
        preset: leave,
        snap: baseSnap,
        historyMessages: history,
        userText: '지원에게 다가갔다.',
        remoteToggleValues: { toggle_gradia_compat_mode: '0', toggle_writing_mode: '1' },
    }).map((m) => m.content).join('\n');
    assert.ok(pureNovelText.includes('ACTIVE PROTAGONIST PRESENCE (NO RP SILENCE HABIT)'));
    assert.ok(!pureNovelText.includes('RP MODE — THE PERSONA'));

    // 4) Two-pass Novel Pass 1 prompt includes ACTIVE FULL-CAST FICTION with persona name
    const captured = [];
    const mockLlm = http.createServer((req, res) => {
        let body = '';
        req.on('data', (c) => { body += c; });
        req.on('end', () => {
            captured.push(JSON.parse(body));
            res.writeHead(200, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({
                choices: [{ message: { content: '푸딩이 웃으며 답했다. "괜찮아."' } }],
                usage: { prompt_tokens: 10, completion_tokens: 8, total_tokens: 18 },
            }));
        });
    });
    await new Promise((r) => mockLlm.listen(0, '127.0.0.1', r));
    const llmPort = mockLlm.address().port;
    const tok = 'novel-twopass-tok';
    const srv = relay.createRelayServer({
        token: tok,
        configOverride: {
            activeProfileId: 'prof-oai',
            directPresetId: 'bundled:leave',
            directHistoryMode: 'chunked',
            directPipelineMode: 'two_pass',
            remoteToggleValues: { toggle_writing_mode: '1' },
            profiles: [{
                id: 'prof-oai',
                name: 'Mock Novel Model',
                providerType: 'openai_compat',
                baseUrl: `http://127.0.0.1:${llmPort}/v1/chat/completions`,
                apiKey: 'sk-test',
                model: 'mock-model',
            }],
        },
    });
    await new Promise((r) => srv.listen(0, '127.0.0.1', r));
    const srvPort = srv.address().port;
    try {
        const hdrs = { 'X-RisuStand-Token': tok, 'Content-Type': 'application/json' };
        await requestHttp(srvPort, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({
                catalog: { characters: [{ index: 0, name: '클럽', chats: [{ index: 0, id: 'c0', name: 'Chat 1', msgCount: 2 }] }] },
                snapshot: {
                    charIndex: 0,
                    chatIndex: 0,
                    charName: '클럽',
                    chatName: 'Chat 1',
                    isPcActive: false,
                    charContext: { name: '클럽', personaName: '푸딩', personaPrompt: 'Active male lead.', desc: 'Club.' },
                    messages: history,
                },
            }),
        });
        const sendRes = await requestHttp(srvPort, {
            method: 'POST',
            path: '/api/chat/send',
            headers: hdrs,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, text: '지원을 바라보았다.' }),
        });
        assert.equal(sendRes.status, 200);
        for (let i = 0; i < 80 && captured.length < 2; i += 1) await new Promise((r) => setTimeout(r, 20));
        assert.equal(captured.length, 2, 'Two-pass Novel mode must invoke Pass 1 and Pass 2');
        const pass1Sys = captured[0].messages[0].content;
        assert.ok(pass1Sys.includes('NOVEL MODE (ACTIVE FULL-CAST FICTION)'));
        assert.ok(pass1Sys.includes('Treat 푸딩 as an active, full lead character'));
        assert.ok(!pass1Sys.includes('RP AGENCY LOCK'));
    } finally {
        if (typeof srv.closeAllConnections === 'function') srv.closeAllConnections();
        await new Promise((r) => srv.close(r));
        await new Promise((r) => mockLlm.close(r));
    }
});

test('2-page book transition stability: tap-zone cursor isolation, relayout debounce, and exact spread alignment past inset polaroids', async () => {
    const server = relay.createRelayServer({ token: 'book-transition-stability-tok' });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        const htmlRes = await requestHttp(port, { path: '/' });
        assert.equal(htmlRes.status, 200);
        const html = htmlRes.body;

        // 1) CSS & relayout debounce checks
        assert.ok(html.includes('.book-frame.book-zone-cursor { cursor:pointer; }'));
        assert.ok(!/\.book-viewport\s*\{[^}]*will-change:\s*scroll-position/.test(html), '.book-viewport must not pin giant will-change compositing layer');
        assert.ok(!/if \(isBookMode\(\) && typeof layoutBookSpreads === 'function'\) layoutBookSpreads\(false\);\s*\}, \{ once: true \}/.test(html), 'image load must use debounced scheduleBookRelayout');
        assert.ok(html.includes('if (isBookMode() && typeof scheduleBookRelayout === \'function\') scheduleBookRelayout();'));

        const scriptMatch = html.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        const script = scriptMatch[1];
        new vm.Script(script, { filename: 'webapp-book-stability-inline.js' });

        // 2) Extract isInteractiveBookTarget, getBookSpreadScrollLeft, layoutBookSpreads
        const interactiveFn = script.match(/function isInteractiveBookTarget\(target, rootEl\)\s*\{[\s\S]*?\n  \}/);
        const scrollLeftFn = script.match(/function getBookSpreadScrollLeft\(spreadIdx\)\s*\{[\s\S]*?\n  \}/);
        const layoutFn = script.match(/function layoutBookSpreads\(jumpAuto = false\)\s*\{[\s\S]*?\n  \}/);
        assert.ok(interactiveFn && scrollLeftFn && layoutFn, 'Expected book functions in inline script');

        const mkNode = (tagName, { id = '', className = '', cursor = '' } = {}) => {
            const clsSet = new Set(className ? className.split(/\s+/).filter(Boolean) : []);
            const node = {
                nodeType: 1,
                tagName: tagName.toUpperCase(),
                id,
                parentElement: null,
                children: [],
                style: { setProperty(k, v) { this[k] = v; } },
                _cursor: cursor,
                _rects: [],
                classList: {
                    contains: (c) => clsSet.has(c),
                    add: (...cs) => cs.forEach((c) => clsSet.add(c)),
                    remove: (...cs) => cs.forEach((c) => clsSet.delete(c)),
                    toggle: (c, f) => (f ? clsSet.add(c) : clsSet.delete(c)),
                },
                append(...kids) {
                    for (const k of kids) {
                        k.parentElement = node;
                        node.children.push(k);
                    }
                    return node;
                },
                closest(sel) {
                    const tokens = sel.split(',').map((s) => s.trim()).filter(Boolean);
                    let cur = node;
                    while (cur) {
                        for (const t of tokens) {
                            if (t.startsWith('.') && cur.classList.contains(t.slice(1))) return cur;
                            if (/^[a-z0-9_-]+$/i.test(t) && cur.tagName.toLowerCase() === t.toLowerCase()) return cur;
                        }
                        cur = cur.parentElement;
                    }
                    return null;
                },
                getBoundingClientRect() { return node._rects[0] || { left: 0, width: 0, height: 0 }; },
                getClientRects() { return node._rects; },
                querySelectorAll(sel) {
                    const classes = sel.split(',').map((s) => s.trim().replace(/^\./, ''));
                    const out = [];
                    const walk = (n) => {
                        for (const ch of n.children) {
                            if (classes.some((c) => ch.classList.contains(c))) out.push(ch);
                            walk(ch);
                        }
                    };
                    walk(node);
                    return out;
                },
                querySelector() { return null; },
            };
            return node;
        };

        const frame = mkNode('div', { id: 'bookFrame', className: 'book-frame book-zone-cursor' });
        const vp = mkNode('div', { id: 'bookViewport', className: 'book-viewport' });
        const cols = mkNode('div', { id: 'bookColumns', className: 'book-columns' });
        const charBlock = mkNode('div', { className: 'book-char-block' });
        const botHtml = mkNode('div', { className: 'rs-bot-html' });
        const proseEl = mkNode('p');
        const customBtnSpan = mkNode('span', { cursor: 'pointer' });
        const realButton = mkNode('button');
        botHtml.append(proseEl, customBtnSpan, realButton);
        charBlock.append(botHtml);
        cols.append(charBlock);
        vp.append(cols);
        frame.append(vp);

        const sandbox = {
            window: {
                getComputedStyle(el) {
                    let cur = el;
                    while (cur) {
                        if (cur._cursor) return { cursor: cur._cursor };
                        if (cur.classList.contains('book-zone-cursor')) return { cursor: 'pointer' };
                        cur = cur.parentElement;
                    }
                    return { cursor: 'auto' };
                },
            },
            getComputedStyle: () => ({ paddingTop: '12px', paddingBottom: '12px' }),
            document: {
                getElementById: (id) => (id === 'bookFrame' ? frame : (id === 'bookViewport' ? vp : (id === 'bookColumns' ? cols : null))),
                createElement: (tag) => mkNode(tag),
            },
            uiPref: { font: 'serif', fsize: 15.5, lh: 1.75, assetFit: 'compact' },
            bookAnchorMode: 'manual',
            bookDesiredSpreadIdx: 70,
            bookSpreadIdx: 70,
            bookSinglePage: false,
            bookColOffsets: [],
            bookColStep: 1,
            bookSpreadStride: 1,
            bookTotalPages: 1,
            bookTotalSpreads: 1,
            lastBookLayoutSig: '',
            cachedBookFrameRect: null,
            lastState: null,
            prepareBookPaginationBlocks: () => {},
            goToBookSpread: (idx) => { sandbox.bookSpreadIdx = idx; },
        };

        vm.runInNewContext(`${interactiveFn[0]}\n${scrollLeftFn[0]}\n${layoutFn[0]}`, sandbox);

        // Tap-zone inherited cursor:pointer must NOT make prose/viewport count as interactive
        assert.equal(sandbox.isInteractiveBookTarget(vp, frame), false, 'Viewport inside book-zone-cursor must still allow tap flip');
        assert.equal(sandbox.isInteractiveBookTarget(proseEl, frame), false, 'Prose inside book-zone-cursor must still allow tap flip');
        assert.equal(sandbox.isInteractiveBookTarget(realButton, frame), true, 'Buttons remain interactive');
        assert.equal(sandbox.isInteractiveBookTarget(customBtnSpan, frame), true, 'Bot element with own cursor:pointer remains interactive');
        assert.equal(frame.classList.contains('book-zone-cursor'), true, 'book-zone-cursor must be restored after check');

        // 3) Column alignment with colW=540, colGap=84 -> theoColStep=624; inject a +25px inset polaroid at col 140
        const frameW = 1248; // colW = floor((1248 - 84 - 84)/2 / 4) * 4 = 540, colGap = 84 -> step = 624
        frame.clientWidth = frameW;
        frame._rects = [{ left: 0, width: frameW, height: 620 }];
        vp.clientWidth = 1164;
        vp.clientHeight = 580;
        vp.scrollLeft = 0;
        vp._rects = [{ left: 42, width: 1164, height: 580 }];
        cols.scrollWidth = 144 * 624;

        const insetPolaroidBlock = mkNode('div', { className: 'book-char-block' });
        insetPolaroidBlock._rects = [
            { left: 42 + 139 * 624, width: 540, height: 540 },
            { left: 42 + 140 * 624 + 25, width: 490, height: 280 }, // inset polaroid +25px at col 140
            { left: 42 + 141 * 624, width: 540, height: 540 },
        ];
        charBlock._rects = [
            { left: 42 + 0 * 624, width: 540, height: 540 },
            { left: 42 + 2 * 624, width: 540, height: 540 },
            { left: 42 + 142 * 624, width: 540, height: 540 },
        ];
        cols.append(insetPolaroidBlock);

        sandbox.layoutBookSpreads(true);
        assert.equal(sandbox.bookColStep, 624, 'Column step must stay exact at 624px');
        assert.equal(sandbox.bookColOffsets[140], undefined, 'Inset polaroid rect (+25px, width 490) must be ignored in bookColOffsets');
        assert.equal(sandbox.getBookSpreadScrollLeft(70), 140 * 624, 'Spread 70 (cols 140-141) must align at exact 140*624 without +25px drift');
    } finally {
        if (typeof server.closeAllConnections === 'function') server.closeAllConnections();
        await new Promise((r) => server.close(r));
    }
});

test('Leave sub_intimacy_asset option injects sex/position asset alignment only when enabled alongside sub_intimacy and nsfw_mode', () => {
    const leave = relay.loadBundledLeavePreset();
    assert.ok(leave, 'Bundled Leave preset must load');
    assert.ok(leave.toggleSyntax.includes('sub_intimacy_asset=↳ 정사 세부: 성교 중 성교·체위 에셋 우선 사용'));
    assert.ok(leave.defaultVariables.includes('toggle_sub_intimacy_asset=0'));

    const snap = {
        charName: 'Alice',
        charContext: { name: 'Alice', desc: 'Room.' },
    };
    const history = [{ index: 0, role: 'user', raw: '안녕' }];
    const buildText = (remoteToggleValues) => relay.buildDirectPromptMessages({
        preset: leave,
        snap,
        historyMessages: history,
        userText: '계속.',
        remoteToggleValues,
    }).map((m) => m.content).join('\n');

    // 1) Pure Leave: nsfw=2, sub_intimacy=1, sub_intimacy_asset=1 -> enabled cleanly in both Block 4 & recency lock Block 20
    const pureOn = buildText({
        toggle_gradia_compat_mode: '0',
        toggle_nsfw_mode: '2',
        toggle_sub_intimacy: '1',
        toggle_sub_intimacy_asset: '1',
    });
    assert.ok(pureOn.includes('Intimate Asset & Position Tag Alignment (MANDATORY DURING SEXUAL BEATS)'));
    assert.ok(pureOn.includes('INTIMATE ASSET LOCK (RECENCY CHECK)'));
    assert.ok(pureOn.includes('sole source of truth'));
    assert.ok(pureOn.includes('authorized NSFW outfit segment'));
    assert.ok(pureOn.includes('single-entry keyword'));
    assert.ok(pureOn.includes('double spaces'));
    assert.ok(!pureOn.includes('clothed/casual/home segment + act tag'));
    assert.ok(!/\{\{#if|\{\{getglobalvar|\{\{\/if\}\}/.test(pureOn), 'Pure Leave prompt must have zero unexpanded CBS tags');

    // 2) Pure Leave: turning off any of the 3 gates omits both directives
    const pureOff = buildText({ toggle_gradia_compat_mode: '0', toggle_nsfw_mode: '2', toggle_sub_intimacy: '1', toggle_sub_intimacy_asset: '0' });
    assert.ok(!pureOff.includes('Intimate Asset & Position Tag Alignment'));
    assert.ok(!pureOff.includes('INTIMATE ASSET LOCK'));
    assert.ok(!buildText({ toggle_gradia_compat_mode: '0', toggle_nsfw_mode: '2', toggle_sub_intimacy: '0', toggle_sub_intimacy_asset: '1' }).includes('Intimate Asset & Position Tag Alignment'));
    assert.ok(!buildText({ toggle_gradia_compat_mode: '0', toggle_nsfw_mode: '0', toggle_sub_intimacy: '1', toggle_sub_intimacy_asset: '1' }).includes('Intimate Asset & Position Tag Alignment'));

    // 3) GRADIA compat ON: respects sub_intimacy_asset toggle as well
    const gradiaOn = buildText({
        toggle_gradia_compat_mode: '1',
        toggle_nsfw_mode: '2',
        toggle_sub_intimacy: '1',
        toggle_sub_intimacy_asset: '1',
    });
    assert.ok(gradiaOn.includes('Intimate Asset & Position Tag Alignment (MANDATORY)'));
    assert.ok(!/\{\{#if|\{\{getglobalvar|\{\{\/if\}\}/.test(gradiaOn), 'GRADIA compat prompt must have zero unexpanded CBS tags');

    const gradiaOff = buildText({
        toggle_gradia_compat_mode: '1',
        toggle_nsfw_mode: '2',
        toggle_sub_intimacy: '1',
        toggle_sub_intimacy_asset: '0',
    });
    assert.ok(!gradiaOff.includes('Intimate Asset & Position Tag Alignment'));
});

test('intimateAssetMode triggers intimate_asset_sfw_fallback guard on SFW emotion tags during sex and accepts registered act/position/cum tags', async () => {
    const sexProseBase = '그가 그녀의 허리를 붙잡고 깊이 삽입했다. 질내로 밀려 들어오는 열기에 그녀의 호흡이 가빠졌다.';

    // 1) Unit checks on auditDraftWithDeterministicGuards
    const sfwFallbackAudit = relay.auditDraftWithDeterministicGuards(
        `${sexProseBase}\n<img cmd="Jiwon_nude_flustered">\n<img cmd="Jiwon_nude_serious">`,
        { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true }
    );
    assert.equal(sfwFallbackAudit.ok, false);
    assert.ok(sfwFallbackAudit.issues.some((it) => it.code === 'intimate_asset_sfw_fallback'));

    // 2) All 39 registered act/position/toy/climax/group/lesbian tags pass cleanly
    const all39Tags = 'aftercum, analbeads, analsex, blowjob, breast grabbed, mfm.bukkake, cowgirl, cowgirl.cum, cunnilingus, dildo, doggysex, doggysex.cum, fingering pussy, footjob, fullnelson, fullnelson.cum, mfm.groupsex, handjob, irrumatio, kiss, masturbation, matingpress, matingpress.cum, missionary, missionary.cum, nipple stimulation, paizuri, restrained mfm.groupsex, spanking, spooningsex, spooningsex.cum, standingsex, standingsex.cum, suspended congress, upright straddle, vibrator, 69position, lesbian doubledildo sex, lesbian tribadism sex'.split(', ');
    for (const tag of all39Tags) {
        const validCmd = `Jiwon_casual_${tag}`;
        const okAudit = relay.auditDraftWithDeterministicGuards(
            `${sexProseBase}\n<img cmd="${validCmd}">`,
            { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true }
        );
        assert.ok(!okAudit.issues.some((it) => it.code === 'intimate_asset_sfw_fallback'), `Expected ${validCmd} to pass intimate_asset_sfw_fallback`);
    }

    // 2b) Royal Character protocol NSFW tags pass cleanly, and all 17 SFW1 tags (including standing) trigger intimate_asset_sfw_fallback
    const royalNsfwTags = [
        'hh negligee breast_caress.png',
        'yy negligee masturbation.png',
        'yy negligee masturbation2.png',
        'aa negligee sleepsex 1.png',
        'aa negligee sleepsex 2.png',
        'aa negligee sleepsex 3.png',
        'aa negligee sleepsex 4.png',
        'hh maid handjob 2.png',
        'hh negligee fellatio 2.png',
        'aa negligee paizuri 3.png',
        'aa negligee paizuri2 4.png',
        'aa negligee soft_cowgirl 1.png',
        'aa negligee soft_reverse_cowgirl2 2.png',
        'aa negligee rough_reverse_cowgirl 3.png',
        'aa negligee soft_doggystyle 2.png',
        'aa negligee rough_doggystyle2 3.png',
        'aa negligee soft_missionary 1.png',
        'aa negligee rough_missionary2 4.png',
        'zz negligee gangbang 2.png',
        'zz negligee gangbang2 3.png',
        'aa pregnant pm_2.png',
        'aa pregnant pd_3.png',
        'aa pregnant pc_4.png',
        'aa_pm_2.png',
    ];
    for (const tag of royalNsfwTags) {
        const okAudit = relay.auditDraftWithDeterministicGuards(
            `${sexProseBase}\n<img cmd="${tag}">`,
            { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true }
        );
        assert.ok(!okAudit.issues.some((it) => it.code === 'intimate_asset_sfw_fallback'), `Expected ${tag} to pass intimate_asset_sfw_fallback`);
    }

    const royalSfw1Keywords = [
        'angry', 'annoyed', 'aroused', 'attractiveness', 'crying', 'disgusting',
        'happy', 'sad', 'shy', 'shy2', 'sleep', 'smirk', 'standing',
        'surprised', 'thinking', 'wink', 'worried',
    ];
    for (const kw of royalSfw1Keywords) {
        const sfwCmd = `hh casual ${kw}.png`;
        const badAudit = relay.auditDraftWithDeterministicGuards(
            `${sexProseBase}\n<img cmd="${sfwCmd}">`,
            { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true }
        );
        assert.ok(badAudit.issues.some((it) => it.code === 'intimate_asset_sfw_fallback'), `Expected SFW1 tag ${sfwCmd} to trigger intimate_asset_sfw_fallback`);
    }

    // 2c) <img="..."> and {{img::...}} tag syntaxes + sleepsex/gangbang/breast-caress prose triggers
    const shortImgSfw = relay.auditDraftWithDeterministicGuards(
        `${sexProseBase}\n<img="hh casual standing.png">`,
        { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true }
    );
    assert.ok(shortImgSfw.issues.some((it) => it.code === 'intimate_asset_sfw_fallback'));

    const macroImgSfw = relay.auditDraftWithDeterministicGuards(
        `${sexProseBase}\n{{img::hh casual shy.png}}`,
        { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true }
    );
    assert.ok(macroImgSfw.issues.some((it) => it.code === 'intimate_asset_sfw_fallback'));

    const shortImgNsfw = relay.auditDraftWithDeterministicGuards(
        `${sexProseBase}\n<img="aa negligee fellatio 2.png">`,
        { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true }
    );
    assert.ok(!shortImgNsfw.issues.some((it) => it.code === 'intimate_asset_sfw_fallback'));

    for (const prose of [
        '잠든 틈을 탄 수면간이 이어졌다.',
        '여러 남자가 달라붙는 윤간 장면이 계속됐다.',
        '그녀의 부드러운 가슴을 쓰다듬으며 입술을 겹쳤다.',
    ]) {
        const proseAudit = relay.auditDraftWithDeterministicGuards(
            `${prose}\n<img cmd="hh casual standing.png">`,
            { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true }
        );
        assert.ok(proseAudit.issues.some((it) => it.code === 'intimate_asset_sfw_fallback'), `Expected prose "${prose}" to trigger intimate_asset_sfw_fallback`);
    }

    // 2d) Toy/spanking prose with SFW emotion tag triggers intimate_asset_sfw_fallback
    const toyFallbackAudit = relay.auditDraftWithDeterministicGuards(
        '바이브를 켜고 진동이 닿자 그녀의 허리가 활처럼 휘었다.\n<img cmd="Jiwon_home_flustered">',
        { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true }
    );
    assert.ok(toyFallbackAudit.issues.some((it) => it.code === 'intimate_asset_sfw_fallback'));

    // 3) Disabled intimateAssetMode never flags SFW tags
    const offAudit = relay.auditDraftWithDeterministicGuards(
        `${sexProseBase}\n<img cmd="Jiwon_nude_flustered">`,
        { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: false }
    );
    assert.ok(!offAudit.issues.some((it) => it.code === 'intimate_asset_sfw_fallback'));

    // 4) Two-pass end-to-end: Pass 1 receives INTIMATE ASSET TAGS and Pass 2 audit receives intimate_asset_sfw_fallback when Pass 1 emits SFW tags during sex
    const captured = [];
    const mockLlm = http.createServer((req, res) => {
        let body = '';
        req.on('data', (c) => { body += c; });
        req.on('end', () => {
            captured.push(JSON.parse(body));
            res.writeHead(200, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({
                choices: [{
                    message: {
                        content: '그가 그녀의 골반을 잡고 뒤로 삽입했다. 뜨거운 숨결이 엉켰다.\n<img cmd="Jiwon_nude_flustered">',
                    },
                }],
                usage: { prompt_tokens: 10, completion_tokens: 12, total_tokens: 22 },
            }));
        });
    });
    await new Promise((r) => mockLlm.listen(0, '127.0.0.1', r));
    const llmPort = mockLlm.address().port;
    const tok = 'intimate-asset-twopass-tok';
    const srv = relay.createRelayServer({
        token: tok,
        configOverride: {
            activeProfileId: 'prof-oai',
            directPresetId: 'bundled:leave',
            directHistoryMode: 'chunked',
            directPipelineMode: 'two_pass',
            remoteToggleValues: {
                toggle_writing_mode: '1',
                toggle_nsfw_mode: '2',
                toggle_sub_intimacy: '1',
                toggle_sub_intimacy_asset: '1',
            },
            profiles: [{
                id: 'prof-oai',
                name: 'Mock Intimate Model',
                providerType: 'openai_compat',
                baseUrl: `http://127.0.0.1:${llmPort}/v1/chat/completions`,
                apiKey: 'sk-test',
                model: 'mock-model',
            }],
        },
    });
    await new Promise((r) => srv.listen(0, '127.0.0.1', r));
    const srvPort = srv.address().port;
    try {
        const hdrs = { 'X-RisuStand-Token': tok, 'Content-Type': 'application/json' };
        await requestHttp(srvPort, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({
                catalog: { characters: [{ index: 0, name: '이지원', chats: [{ index: 0, id: 'c0', name: 'Chat 1', msgCount: 1 }] }] },
                snapshot: {
                    charIndex: 0,
                    chatIndex: 0,
                    charName: '이지원',
                    chatName: 'Chat 1',
                    isPcActive: false,
                    charContext: { name: '이지원', personaName: '푸딩', desc: 'Scene.' },
                    messages: [{ index: 0, role: 'user', raw: '계속한다.' }],
                },
            }),
        });
        const sendRes = await requestHttp(srvPort, {
            method: 'POST',
            path: '/api/chat/send',
            headers: hdrs,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, text: '허리를 움직였다.' }),
        });
        assert.equal(sendRes.status, 200);
        for (let i = 0; i < 80 && captured.length < 2; i += 1) await new Promise((r) => setTimeout(r, 20));
        assert.equal(captured.length, 2);
        const pass1Sys = captured[0].messages[0].content;
        assert.ok(pass1Sys.includes('INTIMATE ASSET TAGS:'));
        const pass2Text = captured[1].messages.map((m) => m.content).join('\n');
        assert.ok(pass2Text.includes('intimate_asset_sfw_fallback'));
    } finally {
        if (typeof srv.closeAllConnections === 'function') srv.closeAllConnections();
        await new Promise((r) => srv.close(r));
        await new Promise((r) => mockLlm.close(r));
    }
});

test('extractTerminalSceneTail strips single-comment HAYAKU & CG status blocks, audit catches cjk_language_leak, and Leave/two_pass include anatomical feasibility', async () => {
    // 1) extractTerminalSceneTail strips both single-comment and raw HAYAKU packets + ◈CG ... ◈
    const msgSingleComment = [
        {
            role: 'user',
            raw: '앞장면',
        },
        {
            role: 'char',
            raw: '그녀의 숨이 가까워졌다. 바람이 풀숲을 스쳤다.\n\n<statusdata>\nHUD 내용\n</statusdata>\n\n◈CG\nTIME|2027.05.29(토)|18:56\nLOC|개울가|none|맑음\n@|이지원\n◈\n\n<!-- HAYAKU_STATE_PACKET_START\n{"meta":{"schema":"hayaku_packet_v1"},"entity":{"secrets":[{"summary":"콘돔 끝에 몰래 구멍"}]}}\nHAYAKU_STATE_PACKET_END -->',
        },
    ];
    const tail1 = relay.extractTerminalSceneTail(msgSingleComment, 2400);
    assert.ok(tail1.includes('그녀의 숨이 가까워졌다.'));
    assert.ok(!tail1.includes('HAYAKU_STATE_PACKET'));
    assert.ok(!tail1.includes('콘돔 끝에 몰래 구멍'));
    assert.ok(!tail1.includes('◈CG'));

    const msgRawMarkers = [
        {
            role: 'char',
            raw: '마지막 문장만 남아야 한다.\nHAYAKU_STATE_PACKET_START\n{"secrets":[{"summary":"숨겨진 비밀"}]}\nHAYAKU_STATE_PACKET_END',
        },
    ];
    const tail2 = relay.extractTerminalSceneTail(msgRawMarkers, 2400);
    assert.equal(tail2, '마지막 문장만 남아야 한다.');

    // 2) cjk_language_leak guard catches stray Chinese characters inside Korean prose, ignores clean Korean & short parenthetical Hanja
    const leakAudit = relay.auditDraftWithDeterministicGuards(
        '그녀의 숨이 짧게 끊겼다. 그녀의 허벅지가他的手 안에서 떨렸다. 바깥쪽에서 소리가 들려왔다.',
        { prevAssistantText: '', userText: '계속 진행.', personaName: '푸딩', isRpMode: false }
    );
    assert.equal(leakAudit.ok, false);
    assert.ok(leakAudit.issues.some((it) => it.code === 'cjk_language_leak'));

    const cleanAudit = relay.auditDraftWithDeterministicGuards(
        '그녀는 대인(大人)스럽게 웃으며 천천히 몸을 일으켰다. 바람이 창문을 흔들며 차가운 밤공기를 들였다.',
        { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false }
    );
    assert.ok(!cleanAudit.issues.some((it) => it.code === 'cjk_language_leak'));

    // 3) Pure Leave includes Anatomical & Physical Feasibility when sub_intimacy=1 & nsfw>=1
    const leave = relay.loadBundledLeavePreset();
    const leaveText = relay.buildDirectPromptMessages({
        preset: leave,
        snap: { charName: '이지원', charContext: { name: '이지원', desc: 'Scene.' } },
        historyMessages: [{ index: 0, role: 'user', raw: '계속' }],
        userText: '움직였다.',
        remoteToggleValues: { toggle_gradia_compat_mode: '0', toggle_nsfw_mode: '2', toggle_sub_intimacy: '1' },
    }).map((m) => m.content).join('\n');
    assert.ok(leaveText.includes('Anatomical & Physical Feasibility'));

    // 4) Two-pass Pass 1 includes ANATOMICAL & SPATIAL FEASIBILITY and OUTPUT LANGUAGE PURITY
    const captured = [];
    const mockLlm = http.createServer((req, res) => {
        let body = '';
        req.on('data', (c) => { body += c; });
        req.on('end', () => {
            captured.push(JSON.parse(body));
            res.writeHead(200, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({
                choices: [{ message: { content: '깨끗한 한국어 초안 문장이다. 그녀가 눈을 감았다.' } }],
                usage: { prompt_tokens: 8, completion_tokens: 8, total_tokens: 16 },
            }));
        });
    });
    await new Promise((r) => mockLlm.listen(0, '127.0.0.1', r));
    const llmPort = mockLlm.address().port;
    const tok = 'feasibility-twopass-tok';
    const srv = relay.createRelayServer({
        token: tok,
        configOverride: {
            activeProfileId: 'prof-oai',
            directPresetId: 'bundled:leave',
            directHistoryMode: 'chunked',
            directPipelineMode: 'two_pass',
            remoteToggleValues: { toggle_writing_mode: '1' },
            profiles: [{
                id: 'prof-oai',
                name: 'Mock Check Model',
                providerType: 'openai_compat',
                baseUrl: `http://127.0.0.1:${llmPort}/v1/chat/completions`,
                apiKey: 'sk-test',
                model: 'mock-model',
            }],
        },
    });
    await new Promise((r) => srv.listen(0, '127.0.0.1', r));
    const srvPort = srv.address().port;
    try {
        const hdrs = { 'X-RisuStand-Token': tok, 'Content-Type': 'application/json' };
        await requestHttp(srvPort, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({
                catalog: { characters: [{ index: 0, name: '테스트', chats: [{ index: 0, id: 'c0', name: 'Chat 1', msgCount: 1 }] }] },
                snapshot: {
                    charIndex: 0,
                    chatIndex: 0,
                    charName: '테스트',
                    chatName: 'Chat 1',
                    isPcActive: false,
                    charContext: { name: '테스트', personaName: '푸딩', desc: 'Scene.' },
                    messages: [{ index: 0, role: 'user', raw: '시작.' }],
                },
            }),
        });
        const sendRes = await requestHttp(srvPort, {
            method: 'POST',
            path: '/api/chat/send',
            headers: hdrs,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, text: '진행한다.' }),
        });
        assert.equal(sendRes.status, 200);
        for (let i = 0; i < 80 && captured.length < 2; i += 1) await new Promise((r) => setTimeout(r, 20));
        assert.equal(captured.length, 2);
        const pass1Sys = captured[0].messages[0].content;
        assert.ok(pass1Sys.includes('ANATOMICAL & SPATIAL FEASIBILITY'));
        assert.ok(pass1Sys.includes('OUTPUT LANGUAGE PURITY'));
    } finally {
        if (typeof srv.closeAllConnections === 'function') srv.closeAllConnections();
        await new Promise((r) => srv.close(r));
        await new Promise((r) => mockLlm.close(r));
    }
});

test('ARAYA relay integration: packet stripping, footer dedup, two-pass, cache guard, and Leave backend=3 slot/OOC', async () => {
    // 1) stripAuxBlocksForLoreScan & stripAuxBlocksFromProse strip plain and fenced ARAYA packets
    const rawTurn = [
        '차가운 밤바람이 창문을 스쳤다.',
        '<statusdata>',
        '• 장면: 밤 | 서고 | 유저, 아린',
        '</statusdata>',
        '<!-- ARAYA_PKT',
        'S: 유저와 아린이 금서고에서 단서를 찾았다.',
        'LOC: 금서고 | TIME: 밤 | CAST: 유저, 아린',
        '-->',
    ].join('\n');
    const fencedTurn = '본문 문장.\n```html\n<!-- ARAYA_PKT\nS: 요약\n-->\n```';
    assert.equal(relay.stripAuxBlocksForLoreScan(rawTurn).trim(), '차가운 밤바람이 창문을 스쳤다.');
    assert.equal(relay.stripAuxBlocksForLoreScan(fencedTurn).trim(), '본문 문장.');
    assert.equal(relay.stripAuxBlocksFromProse(rawTurn), '차가운 밤바람이 창문을 스쳤다.');
    assert.equal(relay.stripAuxBlocksFromProse(fencedTurn), '본문 문장.');

    // 2) dedupeTrailingStatusLines preserves trailing ARAYA packet at the very bottom
    const withDupStatusAndAraya = [
        '대사 한 줄.',
        '<statusdata>',
        '장면: 도서관',
        '</statusdata>',
        '[☀️][12°C][2026.11.29][PM 09:00][도서관][탐색]',
        '[☀️][12°C][2026.11.29][PM 09:00][도서관][탐색]',
        '<!-- ARAYA_PKT',
        'S: 단서를 찾았다.',
        'LOC: 도서관 | TIME: PM 09:00 | CAST: 유저',
        '-->',
    ].join('\n');
    const deduped = relay.dedupeTrailingStatusLines(withDupStatusAndAraya);
    assert.equal(deduped.match(/\[☀️\]\[12°C\]/g).length, 1, 'duplicate card status lines must collapse to 1');
    assert.match(deduped, /\[☀️\]\[12°C\][\s\S]*<!-- ARAYA_PKT[\s\S]*-->$/, 'ARAYA_PKT must stay at the very bottom after status line');

    // 3) buildTwoPassDraftMessages strips [ARAYA_PACKET_GUIDE] while preserving <ARAYA_MEMORY>
    const builtWithCombinedAraya = [
        { role: 'system', content: 'STATIC_SYS_RULE' },
        {
            role: 'system',
            content: '<ARAYA_MEMORY>\n[ACTIVE SCENE]\nS: 중요한 약속\n</ARAYA_MEMORY>\n\n[ARAYA_PACKET_GUIDE]\n<!-- ARAYA_PKT\nS: summary\n-->\n[/ARAYA_PACKET_GUIDE]',
        },
        { role: 'user', content: '다음 행동을 취한다.' },
    ];
    const pass1Msgs = relay.buildTwoPassDraftMessages({
        builtMessages: builtWithCombinedAraya,
        historyMessages: [{ role: 'assistant', raw: '직전 응답\n<!-- ARAYA_PKT\nS: 직전\n-->' }],
        terminalTail: '직전 응답',
        userText: '다음 행동을 취한다.',
        charName: 'Arin',
        personaName: '유저',
    });
    const pass1Sys = pass1Msgs[0].content;
    assert.ok(pass1Sys.includes('<ARAYA_MEMORY>') && pass1Sys.includes('중요한 약속'), 'Pass 1 must keep <ARAYA_MEMORY>');
    assert.ok(!pass1Sys.includes('[ARAYA_PACKET_GUIDE]') && !pass1Sys.includes('ARAYA_PKT'), 'Pass 1 must strip [ARAYA_PACKET_GUIDE]');

    // 4) Cache Guard detectAuxiliaryOrSubRequest classifies ARAYA LLM requests cleanly
    const arayaTurnReq = relay.detectAuxiliaryOrSubRequest({
        source: 'proxy',
        endpoint: '/v1/chat/completions',
        ok: true,
        status: 200,
        segments: [
            { kind: 'system', text: 'You are a precise narrative memory archivist.\nExtract ONLY facts directly grounded in the provided turn.' },
            { kind: 'chat', text: '[PREVIOUS SCENE ANCHOR]\n...\n[USER INPUT]\n안녕\n[ASSISTANT RESPONSE]\n안녕' },
        ],
    });
    assert.equal(arayaTurnReq.eligible, false);
    assert.equal(arayaTurnReq.excludedReason, 'araya');

    const arayaEpReq = relay.detectAuxiliaryOrSubRequest({
        source: 'proxy',
        endpoint: '/v1/chat/completions',
        ok: true,
        status: 200,
        segments: [
            { kind: 'system', text: 'You are a macro narrative archivist consolidating a multi-turn episode into ONE concise episode memory.' },
            { kind: 'chat', text: '[TURN SPAN: T1~T8]\n[EPISODE LOG]\n[T1] S: 시작' },
        ],
    });
    assert.equal(arayaEpReq.eligible, false);
    assert.equal(arayaEpReq.excludedReason, 'araya');

    // 5) Leave preset defaults to memory_backend=3 (ARAYA), placing [ARAYA.memory] after cachePoint & switching guides/OOC
    const leavePreset = relay.loadBundledLeavePreset();
    assert.ok(/\btoggle_memory_backend=3\b/.test(leavePreset.defaultVariables || ''), 'Leave default toggle_memory_backend must be 3 (ARAYA)');
    const baseSnap = {
        charName: 'Arin',
        charContext: { name: 'Arin', personaName: '유저', desc: 'Library setting.' },
    };
    const implicitDefaultMsgs = relay.buildDirectPromptMessages({
        preset: leavePreset,
        snap: baseSnap,
        historyMessages: [{ role: 'user', raw: '과거 대화' }, { role: 'assistant', raw: '과거 응답' }],
        userText: '현재 입력',
        remoteToggleValues: {},
    });
    const implicitJoined = implicitDefaultMsgs.map((m) => m.content).join('\n');
    assert.ok(implicitJoined.includes('ARAYA STANDALONE MEMORY GUIDE'), 'implicit default emits ARAYA guide');
    assert.ok(implicitJoined.includes('ARAYA MEMORY PACKET CONTRACT'), 'implicit default emits ARAYA packet contract');
    assert.ok(implicitDefaultMsgs.some((m) => m.content.includes('[ARAYA.memory]')), 'implicit default emits [ARAYA.memory]');
    assert.ok(!implicitJoined.includes('LIBRA · HAYAKU · FLASHBACK GUIDE'), 'implicit default omits LIB guide');

    const libMsgs = relay.buildDirectPromptMessages({
        preset: leavePreset,
        snap: baseSnap,
        historyMessages: [{ role: 'user', raw: '과거 대화' }, { role: 'assistant', raw: '과거 응답' }],
        userText: '현재 입력',
        remoteToggleValues: { toggle_memory_backend: '0' },
    });
    assert.ok(libMsgs.some((m) => m.content.includes('LIBRA · HAYAKU · FLASHBACK GUIDE')), 'backend=0 emits LIB guide');
    assert.ok(!libMsgs.some((m) => m.content.includes('[ARAYA.memory]')), 'backend=0 suppresses [ARAYA.memory]');

    const arayaMsgs = relay.buildDirectPromptMessages({
        preset: leavePreset,
        snap: baseSnap,
        historyMessages: [{ role: 'user', raw: '과거 대화' }, { role: 'assistant', raw: '과거 응답' }],
        userText: '현재 입력',
        remoteToggleValues: { toggle_memory_backend: '3' },
    });
    const cachePointIdx = arayaMsgs.findIndex((m) => m._cachePoint === true);
    const secondCacheIdx = arayaMsgs.map((m, idx) => (m._cachePoint ? idx : -1)).filter((i) => i >= 0).pop();
    const arayaSlotIdx = arayaMsgs.findIndex((m) => m.content.includes('[ARAYA.memory]'));
    const lastUserIdx = arayaMsgs.length - 2; // last user before postEverything/commitment lock
    assert.ok(cachePointIdx >= 0 && arayaSlotIdx > secondCacheIdx, '[ARAYA.memory] must sit after the prompt cache boundary');
    assert.ok(arayaSlotIdx < lastUserIdx, '[ARAYA.memory] must appear before latest user turn');
    const arayaSysJoined = arayaMsgs.map((m) => m.content).join('\n');
    assert.ok(arayaSysJoined.includes('ARAYA STANDALONE MEMORY GUIDE'), 'backend=3 emits ARAYA guide');
    assert.ok(arayaSysJoined.includes('ARAYA MEMORY PACKET CONTRACT'), 'backend=3 emits ARAYA packet contract');
    assert.ok(!arayaSysJoined.includes('LIBRA · HAYAKU · FLASHBACK GUIDE'), 'backend=3 omits LIB guide');

    const arayaOocMsgs = relay.buildDirectPromptMessages({
        preset: leavePreset,
        snap: baseSnap,
        historyMessages: [],
        userText: '@아라야 지난 에피소드 확인',
        remoteToggleValues: { toggle_memory_backend: '3', toggle_ooc_mode: '1' },
    });
    const oocJoined = arayaOocMsgs.map((m) => m.content).join('\n');
    assert.ok(oocJoined.includes('[LIBRARIAN_OOC_MODE:ACTIVE]'));
    assert.ok(oocJoined.includes('<ARAYA_MEMORY>') && oocJoined.includes('@아라야'));

    // 6) Rendered relay UI HTML inline script compiles cleanly with zero SyntaxError
    const uiSrv = relay.createRelayServer({
        config: {
            token: 'tok-html-check',
            activeProfileId: '',
            profiles: [],
        },
    });
    await new Promise((r) => uiSrv.listen(0, '127.0.0.1', r));
    try {
        const htmlRes = await requestHttp(uiSrv.address().port, { path: '/' });
        assert.equal(htmlRes.status, 200);
        const scripts = [...htmlRes.body.matchAll(/<script\b[^>]*>([\s\S]*?)<\/script>/gi)].map((m) => m[1]).filter((s) => s.trim());
        assert.ok(scripts.length >= 1);
        for (const sc of scripts) {
            new Function(sc);
        }

        // 7) Mobile touch-scroll & iOS Safari compositing optimizations
        assert.ok(!htmlRes.body.includes('background-attachment: fixed'), 'background-attachment: fixed must be removed');
        assert.ok(!htmlRes.body.includes('content-visibility: auto'), 'content-visibility: auto must not be applied to variable-height chat turns on mobile Safari');
        assert.ok(htmlRes.body.includes('body:not(.book-mode) #tab-chat { touch-action: pan-y; overflow-x: hidden; }'));
        assert.ok(htmlRes.body.includes('@media (pointer: coarse), (max-width: 900px)'));
        assert.ok(htmlRes.body.includes('#botMenuFab') && htmlRes.body.includes('#rsMiniBar') && htmlRes.body.includes('#ttsPlayerBar') && htmlRes.body.includes('.rs-bot-html *'));
        assert.ok(htmlRes.body.includes('backdrop-filter: none !important;'));
        assert.ok(htmlRes.body.includes('#tab-chat > .msg-wrap:not(:last-child) .rs-bot-html *'));
        assert.ok(htmlRes.body.includes('id="chatBotStyleHost"') && htmlRes.body.includes('function syncChatBotStyles'));
        assert.ok(htmlRes.body.includes('lastLiveGenBarHtml') && htmlRes.body.includes('lastChatFastKey') && htmlRes.body.includes('isUserActivelyScrollingChat'));
        assert.ok(htmlRes.body.includes("frame.addEventListener('touchstart'") && htmlRes.body.includes("vp.addEventListener('scroll'"));
        assert.ok(htmlRes.body.includes("tabChatEl.addEventListener('touchstart'") && htmlRes.body.includes("window.addEventListener('pointermove'"));
    } finally {
        await new Promise((r) => uiSrv.close(r));
    }
});

test('buildDirectPromptMessages resolves module_assetlist/assetlist and intimateAssetMode checks <img src=...>', async () => {
    const msgs = relay.buildDirectPromptMessages({
        preset: {
            id: 'test-preset',
            promptTemplate: [
                { type: 'lorebook', role: 'system' },
                { type: 'chat', rangeStart: 0, rangeEnd: 'end' },
            ],
        },
        snap: {
            charName: 'Cheongwon High School',
            charContext: {
                name: 'Cheongwon High School',
                personaName: '푸딩',
                charAssetNames: ['char_bg.png'],
                moduleAssetMap: {
                    CWHA: ['sieun_uniform_neutral.png', 'sieun_nude_doggysex.png'],
                    cwha: ['sieun_uniform_neutral.png', 'sieun_nude_doggysex.png'],
                },
                loreEntries: [
                    {
                        uid: 'module:cwha-assets',
                        source: 'module',
                        sourceName: 'CWHA',
                        comment: '에셋 목록',
                        key: '',
                        alwaysActive: true,
                        insertorder: 100,
                        content: 'MOD={{module_assetlist::CWHA}} CHAR={{assetlist}} ALL={{module_assetlist}}',
                    },
                ],
            },
        },
        enabledModuleLoreUids: ['module:cwha-assets'],
        userText: '계속한다.',
    });
    const sysJoined = msgs.filter((m) => m.role === 'system').map((m) => m.content).join('\n');
    assert.ok(sysJoined.includes('MOD=["sieun_uniform_neutral.png","sieun_nude_doggysex.png"]'));
    assert.ok(sysJoined.includes('CHAR=["char_bg.png"]'));
    assert.ok(sysJoined.includes('ALL=["sieun_uniform_neutral.png","sieun_nude_doggysex.png"]'));

    const sexProse = '허리를 잡고 뒤로 삽입했다. 질내로 밀려들며 마찰이 이어졌다.';
    const unquotedSfw = relay.auditDraftWithDeterministicGuards(
        `${sexProse}\n<img src=sieun_uniform_frustrated>`,
        { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true }
    );
    assert.ok(unquotedSfw.issues.some((it) => it.code === 'intimate_asset_sfw_fallback'));

    const quotedSfw = relay.auditDraftWithDeterministicGuards(
        `${sexProse}\n<img src="sieun_uniform_tired">`,
        { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true }
    );
    assert.ok(quotedSfw.issues.some((it) => it.code === 'intimate_asset_sfw_fallback'));

    const nsfwSrc = relay.auditDraftWithDeterministicGuards(
        `${sexProse}\n<img src=sieun_nude_doggysex>`,
        { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true }
    );
    assert.ok(!nsfwSrc.issues.some((it) => it.code === 'intimate_asset_sfw_fallback'));

    const urlImg = relay.auditDraftWithDeterministicGuards(
        `${sexProse}\n<img src="https://example.com/pic.png">`,
        { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true }
    );
    assert.ok(!urlImg.issues.some((it) => it.code === 'intimate_asset_sfw_fallback'));
});

test('collapsed #bookBotOverlay hides & isolates pointer events, resets panels, and scans #chatBotStyleHost', async () => {
    const server = relay.createRelayServer({ token: 'bot-overlay-token' });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        const res = await requestHttp(port, { path: '/' });
        assert.equal(res.status, 200);
        const html = res.body;

        // 1) Collapsed overlay completely removed from layout/compositing/hit-testing
        assert.ok(html.includes('html body #bookBotOverlay.bot-menu-collapsed {\n    display:none !important;\n    pointer-events:none !important;\n    visibility:hidden !important;\n  }'));
        assert.ok(html.includes('html body #bookBotOverlay.bot-menu-collapsed * {\n    pointer-events:none !important;\n  }'));

        // 2) Zero-specificity :where(...) pointer-events:auto instead of high-specificity nested descendant overrides
        assert.ok(html.includes(':where(\n    #bookBotOverlay [data-rs-bot-fab="1"],'));
        assert.ok(!html.includes('html body #bookBotOverlay .side-panel,'));
        assert.ok(!html.includes('html body #bookBotOverlay [risu-trigger],'));

        // 3) Panel checkbox/radio reset on collapse and selectTarget
        assert.ok(html.includes('function collapseBotOverlayPanels(overlay)'));
        assert.ok(html.includes("if (botMenuExpanded) {\n      document.querySelectorAll('#bookBotOverlay .rs-bot-html input[type=\"checkbox\"]:checked, #bookBotOverlay .rs-bot-html input[type=\"radio\"]:checked')"));
        const selectTargetMatch = html.match(/window\.selectTarget = async \(charIndex, chatIndex\) => \{[\s\S]*?\n  \};/);
        assert.ok(selectTargetMatch && selectTargetMatch[0].includes('botMenuExpanded = false;') && selectTargetMatch[0].includes('syncBotMenuVisibility();'));

        // 4) extractFixedMenuSelectorsFromStyles scans #chatBotStyleHost when styles were hoisted out of container
        const scriptMatch = html.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-overlay-regression.js' });
        const fixedMatch = scriptMatch[1].match(/const BOT_FIXED_CLASS_SEL[\s\S]*?function syncBotBackground/);
        assert.ok(fixedMatch);

        const makeEl = (tag, { cls = '', style = '', type = '', text = '' } = {}) => ({
            nodeType: 1,
            tagName: tag.toUpperCase(),
            className: cls,
            type,
            textContent: text,
            children: [],
            parentElement: null,
            getAttribute(k) { return k === 'style' ? style : (k === 'class' ? cls : null); },
            appendChild(c) { c.parentElement = this; this.children.push(c); return c; },
            remove() {
                if (this.parentElement) {
                    this.parentElement.children = this.parentElement.children.filter((x) => x !== this);
                    this.parentElement = null;
                }
            },
            querySelectorAll(sel) {
                const out = [];
                const parts = sel.split(',').map((s) => s.trim());
                const matchesOne = (node, s) => {
                    if (s === 'style') return node.tagName === 'STYLE';
                    if (s.startsWith('.') && /^[\w-]+$/.test(s.slice(1))) return node.className.split(/\s+/).includes(s.slice(1));
                    const attrMatch = s.match(/^\[class\*="([^"]+)"/i);
                    if (attrMatch) return node.className.toLowerCase().includes(attrMatch[1].toLowerCase());
                    const tagStyleMatch = s.match(/^([a-z]+)\[style\]$/i);
                    if (tagStyleMatch) return node.tagName === tagStyleMatch[1].toUpperCase() && Boolean(node.getAttribute('style'));
                    return false;
                };
                const walk = (node) => {
                    for (const c of node.children) {
                        if (parts.some((p) => matchesOne(c, p))) out.push(c);
                        walk(c);
                    }
                };
                walk(this);
                return out;
            },
            querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
        });

        const styleHostEl = makeEl('div');
        styleHostEl.appendChild(makeEl('style', { text: '.rs-bot-html .custom-fixed-hud { position: fixed; right: 12px; }' }));
        const fixedCtx = {
            document: {
                getElementById(id) { return id === 'chatBotStyleHost' ? styleHostEl : null; },
            },
        };
        vm.runInNewContext(fixedMatch[0].replace(/function syncBotBackground$/, ''), fixedCtx);

        const msgContainer = makeEl('div', { cls: 'rs-bot-html' });
        const customHud = msgContainer.appendChild(makeEl('div', { cls: 'custom-fixed-hud' }));
        customHud.appendChild(makeEl('button', { text: '메뉴' }));
        const bodyCard = msgContainer.appendChild(makeEl('div', { cls: 'story-card', text: '본문' }));

        const matched = fixedCtx.extractFixedMenuSelectorsFromStyles(msgContainer);
        assert.ok(matched.has(customHud), 'must match fixed menu element styled via #chatBotStyleHost');
        assert.equal(fixedCtx.containerHasBotFixedMenu(msgContainer), true);
        fixedCtx.stripBotFixedMenuNodes(msgContainer);
        assert.deepEqual(msgContainer.children, [bodyCard]);
    } finally {
        await new Promise((r) => server.close(r));
    }
});

test('CSS lag patches: #botBgHost:empty hidden, conditional will-change, mobile blur/bg, memoized CSS, incremental syncChatBotStyles, and batched asset fit', async () => {
    const server = relay.createRelayServer({ token: 'css-lag-token' });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        const res = await requestHttp(port, { path: '/' });
        assert.equal(res.status, 200);
        const html = res.body;

        // 1) CSS compositing & mobile paint checks
        assert.ok(html.includes('html body #botBgHost.rs-bg-host:empty,\n  html body:not(.tab-chat-active) #botBgHost.rs-bg-host { display:none !important; }'));
        assert.ok(html.includes('.epub-flip-leaf.css-anim { will-change: transform, opacity; }'));
        const flipLeafBaseMatch = html.match(/\.epub-flip-leaf \{[^}]*\}/);
        assert.ok(flipLeafBaseMatch && !flipLeafBaseMatch[0].includes('will-change'));
        assert.ok(!html.includes('transition:all 0.15s;'));
        assert.ok(html.includes('transition:background-color 0.15s ease, height 0.15s ease;'));
        assert.ok(html.includes('#triggerModal,') && html.includes('#msgEditModal,') && html.includes('#botBgHost,'));
        assert.ok(html.includes(':where(#app) > header, :where(#app) > nav.tabbar {\n      background: var(--bg);\n    }'));
        assert.ok(html.includes('function getCachedScopedBotCss(') && html.includes('botScopedCssCache'));
        assert.ok(html.includes('data-rs-bot-imports="1"') && html.includes('data-rs-style-hash'));
        assert.ok(html.includes('function scheduleCompactBotAssetFit(') && html.includes('scheduleCompactBotAssetFit(box);'));

        // 2) Inline script compilation check
        const scriptMatch = html.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-css-lag-regression.js' });

        // 3) VM test of incremental syncChatBotStyles + @import separation
        const hashMatch = scriptMatch[1].match(/function hashStr[\s\S]*?\n  \}/);
        const syncMatch = scriptMatch[1].match(/let lastChatBotStyleSig[\s\S]*?function applyState/);
        assert.ok(hashMatch && syncMatch);

        const makeDomNode = (tag) => {
            const attrs = {};
            const el = {
                tagName: tag.toUpperCase(),
                children: [],
                parentNode: null,
                textContent: '',
                get firstChild() { return this.children[0] || null; },
                set innerHTML(v) {
                    if (v === '') {
                        this.children.forEach((c) => { c.parentNode = null; });
                        this.children = [];
                    }
                },
                get innerHTML() { return ''; },
                setAttribute(k, v) { attrs[k] = String(v); },
                getAttribute(k) { return Object.prototype.hasOwnProperty.call(attrs, k) ? attrs[k] : null; },
                appendChild(c) { c.parentNode = this; this.children.push(c); return c; },
                insertBefore(c, ref) {
                    c.parentNode = this;
                    const idx = ref ? this.children.indexOf(ref) : -1;
                    if (idx >= 0) this.children.splice(idx, 0, c);
                    else this.children.push(c);
                    return c;
                },
                remove() {
                    if (this.parentNode) {
                        this.parentNode.children = this.parentNode.children.filter((x) => x !== this);
                        this.parentNode = null;
                    }
                },
                querySelector(sel) {
                    if (sel === '[data-rs-bot-imports="1"]') {
                        return this.children.find((c) => c.getAttribute('data-rs-bot-imports') === '1') || null;
                    }
                    return null;
                },
                querySelectorAll(sel) {
                    if (sel === 'style[data-rs-style-hash]') {
                        return this.children.filter((c) => c.tagName === 'STYLE' && c.getAttribute('data-rs-style-hash') !== null);
                    }
                    return [];
                },
            };
            return el;
        };

        const hostEl = makeDomNode('div');
        const syncCtx = {
            document: {
                getElementById(id) { return id === 'chatBotStyleHost' ? hostEl : null; },
                createElement(tag) { return makeDomNode(tag); },
            },
        };
        vm.runInNewContext(hashMatch[0] + '\n' + syncMatch[0].replace(/function applyState$/, ''), syncCtx);

        const m1 = new Map([
            ['h1', '@import url(https://fonts.googleapis.com/css2?family=Noto+Sans+KR); .rs-bot-html .a { color: red; }'],
        ]);
        syncCtx.syncChatBotStyles(m1);
        assert.equal(hostEl.children.length, 2);
        const importNodeAfterTurn1 = hostEl.querySelector('[data-rs-bot-imports="1"]');
        const h1NodeAfterTurn1 = hostEl.children.find((c) => c.getAttribute('data-rs-style-hash') === 'h1');
        assert.ok(importNodeAfterTurn1 && importNodeAfterTurn1.textContent.includes('@import url(https://fonts.googleapis.com/css2?family=Noto+Sans+KR);'));
        assert.ok(h1NodeAfterTurn1 && !h1NodeAfterTurn1.textContent.includes('@import'));

        // Add second turn CSS block with same @import -> @import & h1 node references stay preserved!
        const m2 = new Map([
            ['h1', '@import url(https://fonts.googleapis.com/css2?family=Noto+Sans+KR); .rs-bot-html .a { color: red; }'],
            ['h2', '@import url(https://fonts.googleapis.com/css2?family=Noto+Sans+KR); .rs-bot-html .b { color: blue; }'],
        ]);
        syncCtx.syncChatBotStyles(m2);
        assert.equal(hostEl.children.length, 3);
        assert.equal(hostEl.querySelector('[data-rs-bot-imports="1"]'), importNodeAfterTurn1, '@import <style> node must be preserved');
        assert.equal(hostEl.children.find((c) => c.getAttribute('data-rs-style-hash') === 'h1'), h1NodeAfterTurn1, 'existing h1 <style> node must be preserved');
        assert.ok(hostEl.children.find((c) => c.getAttribute('data-rs-style-hash') === 'h2'));

        // Clearing styles removes nodes cleanly
        syncCtx.syncChatBotStyles(null);
        assert.equal(hostEl.children.length, 0);
    } finally {
        await new Promise((r) => server.close(r));
    }
});

test('Cheongwon 5-panel bot menu: panels never get FAB class, read-only panels hoist, :checked CSS extracted, and duplicate inputs removed', async () => {
    const server = relay.createRelayServer({ token: 'cw-menu-token' });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        const res = await requestHttp(port, { path: '/' });
        assert.equal(res.status, 200);
        const html = res.body;

        // 1) CSS checks
        assert.ok(html.includes('#bookBotOverlay [data-rs-bot-fab="1"]:not([data-rs-bot-custom-pos="1"]) { top:100px !important; right:12px !important; gap:8px !important; }'));
        assert.ok(!html.includes('#bookBotOverlay [data-rs-bot-fab="1"] { top:100px !important;'));
        assert.ok(html.includes('position:fixed !important; top:106px !important; right:12px !important; z-index:10001 !important;'));
        assert.ok(html.includes('#bookBotOverlay [data-rs-bot-fab="1"] :is(label, button, a, [risu-trigger], [risu-btn]),'));
        assert.ok(html.includes('#bookBotOverlay [data-rs-bot-panel="1"],'));
        assert.ok(html.includes('checked|hover|focus'));

        // 2) Script compilation & VM DOM behavior test
        const scriptMatch = html.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-cw-menu-regression.js' });

        const hashMatch = scriptMatch[1].match(/function hashStr[\s\S]*?\n  \}/);
        const fixedMatch = scriptMatch[1].match(/const BOT_FIXED_CLASS_SEL[\s\S]*?function syncBotBackground/);
        const hoistMatch = scriptMatch[1].match(/let lastBotOverlaySig[\s\S]*?function isInteractiveBookTarget/);
        assert.ok(hashMatch && fixedMatch && hoistMatch);

        const makeDomEl = (tag, { id = '', cls = '', style = '', type = '', checked = false, text = '', attrs: initAttrs = {} } = {}) => {
            const attrs = { ...initAttrs };
            if (id) attrs.id = id;
            if (cls) attrs.class = cls;
            if (style) attrs.style = style;
            if (type) attrs.type = type;
            const classes = new Set(String(cls || '').split(/\s+/).filter(Boolean));
            const el = {
                nodeType: 1,
                tagName: tag.toUpperCase(),
                id,
                type,
                checked: Boolean(checked),
                defaultChecked: Boolean(checked),
                textContent: text,
                offsetWidth: 50,
                children: [],
                parentElement: null,
                style: {
                    setProperty() {},
                    removeProperty() {},
                },
                get className() { return Array.from(classes).join(' '); },
                set className(v) {
                    classes.clear();
                    String(v || '').split(/\s+/).filter(Boolean).forEach((c) => classes.add(c));
                    attrs.class = Array.from(classes).join(' ');
                },
                classList: {
                    add(c) { classes.add(c); attrs.class = Array.from(classes).join(' '); },
                    remove(c) { classes.delete(c); attrs.class = Array.from(classes).join(' '); },
                    contains(c) { return classes.has(c); },
                    toggle(c, force) {
                        const on = force === undefined ? !classes.has(c) : Boolean(force);
                        if (on) classes.add(c); else classes.delete(c);
                        attrs.class = Array.from(classes).join(' ');
                        return on;
                    },
                },
                set innerHTML(v) {
                    if (v === '') {
                        this.children.forEach((c) => { c.parentElement = null; });
                        this.children = [];
                    }
                },
                get innerHTML() { return ''; },
                setAttribute(k, v) {
                    attrs[k] = String(v);
                    if (k === 'id') this.id = String(v);
                    if (k === 'class') this.className = String(v);
                },
                getAttribute(k) { return Object.prototype.hasOwnProperty.call(attrs, k) ? attrs[k] : null; },
                cloneNode() {
                    const copy = makeDomEl(tag, { id: el.id, cls: el.className, style: attrs.style || '', type: el.type, checked: el.checked, text: el.textContent, attrs });
                    return copy;
                },
                appendChild(c) {
                    if (c.parentElement) c.parentElement.children = c.parentElement.children.filter((x) => x !== c);
                    c.parentElement = this;
                    this.children.push(c);
                    return c;
                },
                remove() {
                    if (this.parentElement) {
                        this.parentElement.children = this.parentElement.children.filter((x) => x !== this);
                        this.parentElement = null;
                    }
                },
                contains(node) {
                    let cur = node;
                    while (cur) {
                        if (cur === this) return true;
                        cur = cur.parentElement;
                    }
                    return false;
                },
                closest(sel) {
                    const parts = sel.split(',').map((s) => s.trim());
                    let cur = this;
                    while (cur) {
                        if (parts.some((p) => matchSimple(cur, p))) return cur;
                        cur = cur.parentElement;
                    }
                    return null;
                },
                querySelectorAll(sel) {
                    const out = [];
                    const parts = sel.split(',').map((s) => s.trim()).filter(Boolean);
                    const walk = (node) => {
                        for (const c of node.children) {
                            if (parts.some((p) => matchComplex(c, p))) out.push(c);
                            walk(c);
                        }
                    };
                    walk(this);
                    return out;
                },
                querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
            };
            const matchSimple = (node, s) => {
                if (!node || node.nodeType !== 1 || !s) return false;
                if (s === '*') return true;
                if (s === '.floating') return node.classList.contains('floating');
                if (/^\[([a-zA-Z0-9_-]+)="([^"]*)"\]$/.test(s)) {
                    const [, k, v] = s.match(/^\[([a-zA-Z0-9_-]+)="([^"]*)"\]$/);
                    return node.getAttribute(k) === v;
                }
                if (/^\[class\*="([^"]+)"/i.test(s)) {
                    const m = s.match(/^\[class\*="([^"]+)"/i);
                    return node.className.toLowerCase().includes(m[1].toLowerCase());
                }
                if (s === '[style*="fixed" i]') {
                    return /fixed/i.test(node.getAttribute('style') || '');
                }
                const parts = s.split(/(?=[.#[])/);
                for (const p of parts) {
                    if (!p) continue;
                    if (p.startsWith('#')) {
                        if (node.id !== p.slice(1)) return false;
                    } else if (p.startsWith('.')) {
                        if (!node.classList.contains(p.slice(1))) return false;
                    } else if (p.startsWith('[')) {
                        const eq = p.match(/^\[([a-zA-Z0-9_-]+)="([^"]*)"(?: i)?\]$/);
                        if (eq) {
                            if (node.getAttribute(eq[1]) !== eq[2]) return false;
                        } else {
                            const attrOnly = p.slice(1, -1);
                            if (attrOnly === 'id') {
                                if (!node.id) return false;
                            } else if (node.getAttribute(attrOnly) === null) return false;
                        }
                    } else if (node.tagName !== p.toUpperCase()) {
                        return false;
                    }
                }
                return true;
            };
            const matchComplex = (node, sel) => {
                if (sel.includes('~')) {
                    const segs = sel.split('~').map((x) => x.trim());
                    return matchSimple(node, segs[segs.length - 1]);
                }
                if (/\s+/.test(sel)) {
                    const segs = sel.split(/\s+/);
                    return matchSimple(node, segs[segs.length - 1]);
                }
                return matchSimple(node, sel);
            };
            return el;
        };

        const overlayEl = makeDomEl('div', { id: 'bookBotOverlay', cls: 'bot-menu-collapsed' });
        const bgHostEl = makeDomEl('div', { id: 'botBgHost' });
        const styleHostEl = makeDomEl('div', { id: 'chatBotStyleHost' });
        const fabEl = makeDomEl('button', { id: 'botMenuFab' });
        const rootEl = makeDomEl('div', { id: 'tab-chat' });

        // Duplicate input #t2 in #botBgHost (mimics backgroundHtml duplicate before overlay)
        bgHostEl.appendChild(makeDomEl('input', { id: 't2', type: 'checkbox' }));

        // Cheongwon-style container with hoisted CSS in #chatBotStyleHost
        styleHostEl.appendChild(makeDomEl('style', {
            text: '.rs-bot-html .buttons-container { position: fixed; right: 12px; }' +
                  '.rs-bot-html .side-panel { position: fixed; right: -400px; }' +
                  '.rs-bot-html #t1:checked ~ .side-panel { right: 0; }' +
                  '.rs-bot-html #t2:checked ~ .calendar-panel { position: fixed; display: block; }' +
                  '.rs-bot-html .achievement-panel { position: fixed; right: -400px; }',
        }));

        const botHtml = rootEl.appendChild(makeDomEl('div', { cls: 'rs-bot-html' }));
        const btns = botHtml.appendChild(makeDomEl('div', { cls: 'buttons-container' }));
        for (let i = 1; i <= 5; i++) {
            btns.appendChild(makeDomEl('label', { attrs: { for: 't' + i }, text: 'M' + i }));
            botHtml.appendChild(makeDomEl('input', { id: 't' + i, type: 'checkbox' }));
        }
        const affectionPanel = botHtml.appendChild(makeDomEl('div', { cls: 'side-panel' }));
        affectionPanel.appendChild(makeDomEl('div', { attrs: { 'risu-trigger': 'aff_hy' }, text: '정하윤' }));
        const calendarPanel = botHtml.appendChild(makeDomEl('div', { cls: 'calendar-panel', text: '달력(읽기전용)' }));
        const achievementPanel = botHtml.appendChild(makeDomEl('div', { cls: 'achievement-panel', text: '업적(읽기전용)' }));
        const menuOverlay = botHtml.appendChild(makeDomEl('div', { cls: 'menu-overlay' }));

        const ctx = {
            currentTab: 'chat',
            botMenuExpanded: false,
            lastChatRenderSig: 'sig-cw-1',
            uiPref: { richHtml: true },
            lastState: { snapshot: { charIndex: 0, chatIndex: 0 } },
            document: {
                createElement(tag) { return makeDomEl(tag); },
                getElementById(id) {
                    if (id === 'bookBotOverlay') return overlayEl;
                    if (id === 'botBgHost') return bgHostEl;
                    if (id === 'chatBotStyleHost') return styleHostEl;
                    if (id === 'botMenuFab') return fabEl;
                    return null;
                },
            },
        };
        vm.runInNewContext(
            hashMatch[0] + '\n' +
            fixedMatch[0].replace(/function syncBotBackground$/, '') + '\n' +
            hoistMatch[0].replace(/function isInteractiveBookTarget$/, ''),
            ctx
        );

        // 1) extractFixedMenuSelectorsFromStyles finds :checked ~ .calendar-panel and .side-panel/.achievement-panel
        const fixedSet = ctx.extractFixedMenuSelectorsFromStyles(botHtml);
        assert.ok(fixedSet.has(affectionPanel));
        assert.ok(fixedSet.has(calendarPanel), 'must match #t2:checked ~ .calendar-panel fixed rule');
        assert.ok(fixedSet.has(achievementPanel));

        // 2) hoistBotFixedWidgets hoists all 5 checkboxes, FAB, all panels (including read-only ones), and menuOverlay
        ctx.hoistBotFixedWidgets(rootEl);
        for (let i = 1; i <= 5; i++) {
            assert.ok(overlayEl.querySelector('#t' + i), 'checkbox #t' + i + ' must be in #bookBotOverlay');
            assert.equal(bgHostEl.querySelector('#t' + i), null, 'duplicate #' + 't' + i + ' in #botBgHost must be removed');
            assert.equal(rootEl.querySelector('#t' + i), null, 'duplicate #' + 't' + i + ' in #tab-chat must be removed');
        }
        const fabEls = overlayEl.querySelectorAll('[data-rs-bot-fab="1"]');
        assert.deepEqual(fabEls, [btns], 'ONLY .buttons-container may receive data-rs-bot-fab="1"');
        assert.equal(affectionPanel.getAttribute('data-rs-bot-fab'), null);
        assert.equal(affectionPanel.getAttribute('data-rs-bot-panel'), '1');
        assert.equal(calendarPanel.getAttribute('data-rs-bot-fab'), null);
        assert.equal(calendarPanel.getAttribute('data-rs-bot-panel'), '1');
        assert.equal(achievementPanel.getAttribute('data-rs-bot-fab'), null);
        assert.equal(achievementPanel.getAttribute('data-rs-bot-panel'), '1');
        assert.equal(menuOverlay.getAttribute('data-rs-bot-fab'), null);
        assert.equal(menuOverlay.getAttribute('data-rs-bot-panel'), '1');
        assert.ok(overlayEl.contains(calendarPanel) && overlayEl.contains(achievementPanel));
        assert.equal(ctx.botMenuExpanded, false, 'Cheongwon closed panels must not force botMenuExpanded=true');
    } finally {
        await new Promise((r) => server.close(r));
    }
});

test('Live GUI modal never stays stuck in #chatPinnedPluginCtrl/#chatEndPluginCtrl across polls or close', async () => {
    const server = relay.createRelayServer({ token: 'live-gui-sticky-token' });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        const res = await requestHttp(port, { path: '/' });
        assert.equal(res.status, 200);
        const html = res.body;

        assert.ok(html.includes('prevWidgets.filter((w) => w && w.fromIdleInclude)'));
        assert.ok(html.includes('const closingPlugin = pluginGuiState.pluginName;'));
        assert.ok(html.includes('latestPluginFloatingUi = res.pluginFloatingUi;') && html.includes('renderChatFloatingControls(true);'));

        const src = fs.readFileSync(path.join(REPO, 'risustand-relay-server.js'), 'utf8');
        assert.ok(src.includes("pathname === '/api/plugins/live-gui-close'") && src.includes('pluginAdapter.getFloatingUiState()'));

        // Compile inline script cleanly
        const scriptMatch = html.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-live-gui-sticky.js' });
    } finally {
        await new Promise((r) => server.close(r));
    }
});

test('restoreSlidingStrippedAssistantTags restores sliding-stripped bot tags while respecting uniform strip and Context Cutter', () => {
    const asst1Full = '첫 턴 본문입니다.\n\n<hy-img outfit="casual3" emotion="smile" place="cafe"/>\n\n<statusdata>\n• 현장: 카페\n</statusdata>\n\n<hy-status time="2026-06-11 19:40" couple="no"/>';
    const asst2Full = '둘째 턴 본문입니다.\n\n<hy-img outfit="casual3" emotion="serious" place="lobby"/>\n\n<statusdata>\n• 현장: 로비\n</statusdata>\n\n<hy-status time="2026-08-17 21:38" couple="no"/>';
    const asst3Full = '셋째 턴 본문입니다.\n\n<hy-img outfit="casual3" emotion="happy" place="busstop"/>\n\n<statusdata>\n• 현장: 정류장\n</statusdata>\n\n<hy-status time="2026-09-08 21:05" couple="no"/>';

    const schemaSys = { role: 'system', content: '[Hyeyeon pictures]\n<hy-img outfit="KEY" emotion="KEY" place="KEY"/>\n<hy-status time="YYYY-MM-DD HH:MM"/>' };

    // 1) Sliding strip: older turns lost <hy-img> and <hy-status>, newest turn kept them -> restore older turns
    const preSliding = [
        schemaSys,
        { role: 'user', content: 'u1', memo: 'u-1' },
        { role: 'assistant', content: asst1Full, memo: 'a-1' },
        { role: 'user', content: 'u2', memo: 'u-2' },
        { role: 'assistant', content: asst2Full, memo: 'a-2' },
        { role: 'user', content: 'u3', memo: 'u-3' },
        { role: 'assistant', content: asst3Full, memo: 'a-3' },
    ];
    const postSliding = [
        schemaSys,
        { role: 'user', content: 'u1', memo: 'u-1' },
        { role: 'assistant', content: '첫 턴 본문입니다.\n\n<statusdata>\n• 현장: 카페\n</statusdata>', memo: 'a-1' },
        { role: 'user', content: 'u2', memo: 'u-2' },
        { role: 'assistant', content: '둘째 턴 본문입니다.\n\n<statusdata>\n• 현장: 로비\n</statusdata>', memo: 'a-2' },
        { role: 'user', content: 'u3', memo: 'u-3' },
        { role: 'assistant', content: asst3Full, memo: 'a-3' },
    ];
    const restored = relay.restoreSlidingStrippedAssistantTags(preSliding, postSliding);
    assert.equal(restored[2].content, asst1Full);
    assert.equal(restored[4].content, asst2Full);
    assert.equal(restored[6].content, asst3Full);

    // 2) Uniform removal on ALL assistant turns (including latest) -> must NOT restore
    const postUniform = [
        schemaSys,
        { role: 'user', content: 'u1', memo: 'u-1' },
        { role: 'assistant', content: '첫 턴 본문입니다.\n\n<statusdata>\n• 현장: 카페\n</statusdata>', memo: 'a-1' },
        { role: 'user', content: 'u2', memo: 'u-2' },
        { role: 'assistant', content: '둘째 턴 본문입니다.\n\n<statusdata>\n• 현장: 로비\n</statusdata>', memo: 'a-2' },
        { role: 'user', content: 'u3', memo: 'u-3' },
        { role: 'assistant', content: '셋째 턴 본문입니다.\n\n<statusdata>\n• 현장: 정류장\n</statusdata>', memo: 'a-3' },
    ];
    const keptUniform = relay.restoreSlidingStrippedAssistantTags(preSliding, postUniform);
    assert.equal(keptUniform[2].content, postUniform[2].content);
    assert.equal(keptUniform[6].content, postUniform[6].content);

    // 3) Optional <hy-img> absent on latest turn while <hy-status> kept on latest, both stripped on older turns
    const asst3NoImg = '셋째 턴 본문입니다.\n\n<statusdata>\n• 현장: 정류장\n</statusdata>\n\n<hy-status time="2026-09-08 21:05" couple="no"/>';
    const preOpt = [
        schemaSys,
        { role: 'user', content: 'u1', memo: 'u-1' },
        { role: 'assistant', content: asst1Full, memo: 'a-1' },
        { role: 'user', content: 'u2', memo: 'u-2' },
        { role: 'assistant', content: asst3NoImg, memo: 'a-3' },
    ];
    const postOpt = [
        schemaSys,
        { role: 'user', content: 'u1', memo: 'u-1' },
        { role: 'assistant', content: '첫 턴 본문입니다.\n\n<statusdata>\n• 현장: 카페\n</statusdata>', memo: 'a-1' },
        { role: 'user', content: 'u2', memo: 'u-2' },
        { role: 'assistant', content: asst3NoImg, memo: 'a-3' },
    ];
    const restoredOpt = relay.restoreSlidingStrippedAssistantTags(preOpt, postOpt);
    assert.equal(restoredOpt[2].content, asst1Full);

    // 4) Context Cutter removed a-1 by memo -> aligns a-2 and a-3 cleanly without re-inserting a-1
    const postCut = [
        schemaSys,
        { role: 'user', content: 'u2', memo: 'u-2' },
        { role: 'assistant', content: '둘째 턴 본문입니다.\n\n<statusdata>\n• 현장: 로비\n</statusdata>', memo: 'a-2' },
        { role: 'user', content: 'u3', memo: 'u-3' },
        { role: 'assistant', content: asst3Full, memo: 'a-3' },
    ];
    const restoredCut = relay.restoreSlidingStrippedAssistantTags(preSliding, postCut);
    assert.equal(restoredCut.length, 5);
    assert.equal(restoredCut[2].content, asst2Full);
});

test('normalizePostChatBotInjections hoists static schemas, demotes synthetic user payloads, and isolates final lock', () => {
    const openingScenario = '[Hyeyeon opening scenario]\n## Scenario-only entry\n' + 'A'.repeat(320);
    const sceneStatus = '[Hyeyeon scene status]\nAt the very end of every reply, write <hy-status time="YYYY-MM-DD HH:MM"/>.\nProfile picture KEYs:\n' + 'B'.repeat(520) + '\nHer KakaoTalk profile picture now: p_sunset.';
    const picturesSchema = '[Hyeyeon pictures in the story]\nPICTURES (KEY: description):\n<hy-img outfit="KEY" emotion="KEY" place="KEY"/>\n' + 'C'.repeat(400);
    const innerState = '[Hyeyeon inner state]\nWeather now in Seoul (2026-09-08 21:05): partly cloudy, 25°C.\nMenstrual cycle: day 27 of 29.';
    const lifeEvents = '[Hyeyeon life events]\nHer situation now: {"exam":"2과목 남음"}\nEvents:\n- 2026-08-12 [work] Reinsurance renewal.';
    const relState = '[Hyeyeon relationship state]\nCommitted affection: 26 (range 0 to 100).\nCurrent event: primary appraisal=rapport.';
    const turningPoint = '[Hyeyeon turning-point evidence]\n{"latest":"distance","quote":"원나잇 어때요?"}';
    const leaveFinal = '[LEAVE FINAL EXECUTION CHECK — COMMITMENT LOCK, PROCEDURAL PIPELINE & NEXT-TURN SEED]\n- HARD STOP CHECK';

    const preEdit = [
        { role: 'system', content: '[LEAVE ENGINE] Base contract' },
        { role: 'system', content: '[Static World Lorebook]\nLore details', _cachePoint: true },
        { role: 'assistant', content: '첫 인사', memo: 'a-0' },
        { role: 'user', content: '"같이 여행 갈래요?"', memo: 'u-real' },
        { role: 'system', content: leaveFinal },
    ];
    const postEdit = [
        ...preEdit,
        { role: 'system', content: openingScenario },
        { role: 'system', content: sceneStatus },
        { role: 'system', content: picturesSchema },
        { role: 'system', content: innerState },
        { role: 'system', content: lifeEvents },
        { role: 'system', content: relState },
        { role: 'user', content: turningPoint },
    ];

    const norm = relay.normalizePostChatBotInjections(postEdit, {
        preEditMessages: preEdit,
        stagedUserChatId: 'u-real',
        userText: '"같이 여행 갈래요?"',
    });

    // Final user message must be the real user input, never the synthetic bot block
    const userMsgs = norm.filter((m) => m.role === 'user');
    assert.equal(userMsgs.length, 1);
    assert.equal(userMsgs[0].content, '"같이 여행 갈래요?"');

    // Static schemas hoisted before first chat turn ('첫 인사') and _cachePoint shifted to last hoisted block
    const firstChatIdx = norm.findIndex((m) => m.role === 'assistant' || m.role === 'user');
    assert.equal(norm[firstChatIdx].content, '첫 인사');
    assert.equal(norm[1]._cachePoint, undefined);
    assert.ok(norm[2].content.startsWith('[Hyeyeon opening scenario]'));
    assert.ok(norm[3].content.startsWith('[Hyeyeon scene status]'));
    assert.ok(!norm[3].content.includes('p_sunset'));
    assert.ok(norm[4].content.startsWith('[Hyeyeon pictures in the story]'));
    assert.equal(norm[4]._cachePoint, true);

    // Dynamic blocks + demoted turning-point + split profile picture line sit between assistant and real user
    const realUserIdx = norm.findIndex((m) => m.role === 'user');
    const between = norm.slice(firstChatIdx + 1, realUserIdx);
    assert.ok(between.every((m) => m.role === 'system'));
    const betweenText = between.map((m) => m.content).join('\n');
    assert.ok(betweenText.includes('Her KakaoTalk profile picture now: p_sunset.'));
    assert.ok(betweenText.includes('[Hyeyeon inner state]'));
    assert.ok(betweenText.includes('[Hyeyeon life events]'));
    assert.ok(betweenText.includes('[Hyeyeon relationship state]'));
    assert.ok(betweenText.includes('[Hyeyeon turning-point evidence]'));

    // Only LEAVE FINAL EXECUTION CHECK remains after the real user message
    const afterUser = norm.slice(realUserIdx + 1);
    assert.equal(afterUser.length, 1);
    assert.equal(afterUser[0].content, leaveFinal);
});

test('pruneStaleArayaPendingHooks removes stale transient [P] hooks while preserving long-term hooks, recent hooks, and static guide', () => {
    const msgs = [
        { role: 'system', content: '[EXTERNAL MEMORY BLOCK — ARAYA STANDALONE MEMORY GUIDE]\n- Read `<ARAYA_MEMORY>` as verified read-only evidence\n- [P] active goals/hooks' },
        { role: 'user', content: 'u1' }, { role: 'assistant', content: 'a1' },
        { role: 'user', content: 'u2' }, { role: 'assistant', content: 'a2' },
        { role: 'user', content: 'u3' }, { role: 'assistant', content: 'a3' },
        { role: 'user', content: 'u4' }, { role: 'assistant', content: 'a4' },
        { role: 'user', content: 'u5' }, { role: 'assistant', content: 'a5' },
        { role: 'user', content: 'u6' }, { role: 'assistant', content: 'a6' },
        { role: 'user', content: 'u7' }, { role: 'assistant', content: 'a7' },
        { role: 'user', content: 'u8' }, { role: 'assistant', content: 'a8' },
        {
            role: 'system',
            content: [
                '<ARAYA_MEMORY>',
                '[ACTIVE SCENE]',
                'LOC: 버스정류장 | TIME: 2026-09-08 21:05 | CAST: 혜연, 사용자',
                '',
                '[AXIS SUMMARY]',
                '[E]',
                '- [T6] 혜연 | 원피스 착용',
                '[P]',
                '- [T5] 혜연은 전송 후 답을 기다리는 중 — 상대가 답장할지',
                '- [T4] 혜연은 신호가 바뀌기를 기다리며 삼 분 거리를 건너려 함',
                '- [T3] 사용자가 계단 아래 혜연을 따라 나와 역까지 동행해야 함',
                '- [T4] 검은 우산을 다음에 돌려주기로 약속함',
                '- [T7] 최근 방금 답을 기다리는 중',
                '</ARAYA_MEMORY>',
            ].join('\n'),
        },
        { role: 'user', content: '"같이 여행 갈래요?"' },
    ];

    const pruned = relay.pruneStaleArayaPendingHooks(msgs);
    assert.equal(pruned[0].content, msgs[0].content, 'Static guide must never be touched');
    const mem = pruned[pruned.length - 2].content;
    assert.ok(!mem.includes('[T5] 혜연은 전송 후 답을 기다리는 중'));
    assert.ok(!mem.includes('[T4] 혜연은 신호가 바뀌기를 기다리며'));
    assert.ok(!mem.includes('[T3] 사용자가 계단 아래 혜연을 따라 나와'));
    assert.ok(mem.includes('[T4] 검은 우산을 다음에 돌려주기로 약속함'), 'Long-term promise must remain');
    assert.ok(mem.includes('[T7] 최근 방금 답을 기다리는 중'), 'Recent hook (turnAge < 3) must remain');

    // When all [P] hooks are stale transient, [P] header itself is removed cleanly
    const allStale = [
        ...msgs.slice(0, -2),
        {
            role: 'system',
            content: '<ARAYA_MEMORY>\n[AXIS SUMMARY]\n[N]\n- [T6] 고백 규칙\n[P]\n- [T5] 혜연은 전송 후 답을 기다리는 중\n- [T3] 사용자가 계단 아래 혜연을 따라 나와 역까지 동행해야 함\n</ARAYA_MEMORY>',
        },
        msgs[msgs.length - 1],
    ];
    const prunedEmptyP = relay.pruneStaleArayaPendingHooks(allStale);
    const memEmptyP = prunedEmptyP[prunedEmptyP.length - 2].content;
    assert.ok(memEmptyP.includes('[N]\n- [T6] 고백 규칙'));
    assert.ok(!memEmptyP.includes('[P]'));
});

test('End-to-end T5 -> T6 normalization keeps prefix unbroken and Cache Guard verdict ok', () => {
    const sysEngine = '[LEAVE ENGINE — OUTPUT CONTRACT]\n' + 'S'.repeat(600);
    const sysLore = '[Static World Lorebook]\n' + 'L'.repeat(1200);
    const openingScenario = '[Hyeyeon opening scenario]\nScenario-only entry\n' + 'O'.repeat(340);
    const sceneStatusT5 = '[Hyeyeon scene status]\nAt the very end of every reply, write <hy-status time="YYYY-MM-DD HH:MM"/>.\nProfile picture KEYs:\n' + 'P'.repeat(550) + '\nHer KakaoTalk profile picture now: p_study.';
    const sceneStatusT6 = '[Hyeyeon scene status]\nAt the very end of every reply, write <hy-status time="YYYY-MM-DD HH:MM"/>.\nProfile picture KEYs:\n' + 'P'.repeat(550) + '\nHer KakaoTalk profile picture now: p_sunset.';
    const picturesSchema = '[Hyeyeon pictures in the story]\nPICTURES (KEY: description):\n<hy-img outfit="KEY" emotion="KEY" place="KEY"/>\n' + 'I'.repeat(800);
    const leaveFinal = '[LEAVE FINAL EXECUTION CHECK — COMMITMENT LOCK]\n' + 'F'.repeat(400);

    const a1 = '카페에서 첫 만남.\n\n<hy-img outfit="casual3" emotion="smile" place="cafe"/>\n\n<statusdata>\n• 현장: 카페\n</statusdata>\n\n<hy-status time="2026-06-11 19:40" couple="no"/>';
    const a2 = '로비에서 야식을 먹었다.\n\n<hy-img outfit="casual3" emotion="exhausted" place="lobby"/>\n\n<statusdata>\n• 현장: 로비\n</statusdata>\n\n<hy-status time="2026-08-17 21:38" couple="no"/>';
    const a3 = '버스 정류장에서 빵을 건넸다.\n\n<hy-img outfit="casual3" emotion="serious" place="busstop"/>\n\n<statusdata>\n• 현장: 버스정류장\n</statusdata>\n\n<hy-status time="2026-09-08 21:05" couple="no"/>';

    const t5Pre = [
        { role: 'system', content: sysEngine },
        { role: 'system', content: sysLore },
        { role: 'assistant', content: '오프닝', memo: 'm0' },
        { role: 'user', content: '"믿음이에요."', memo: 'm1' },
        { role: 'assistant', content: a1, memo: 'm2' },
        { role: 'user', content: '야식을 가져다주었다.', memo: 'm3' },
        { role: 'assistant', content: a2, memo: 'm4' },
        { role: 'user', content: '이후로도 종종 야식을 가져다주었다.', memo: 'm5' },
        { role: 'system', content: leaveFinal },
    ];
    const t5Post = [
        ...t5Pre.slice(0, 2),
        t5Pre[2], t5Pre[3],
        { role: 'assistant', content: '카페에서 첫 만남.\n\n<statusdata>\n• 현장: 카페\n</statusdata>', memo: 'm2' },
        t5Pre[5], t5Pre[6],
        { role: 'system', content: '<ARAYA_MEMORY>\n[ACTIVE SCENE]\nLOC: 로비\n</ARAYA_MEMORY>' },
        t5Pre[7],
        t5Pre[8],
        { role: 'system', content: openingScenario },
        { role: 'system', content: sceneStatusT5 },
        { role: 'system', content: picturesSchema },
        { role: 'system', content: '[Hyeyeon inner state]\nWeather now in Seoul (2026-08-17 21:38): rain.' },
        { role: 'system', content: '[Hyeyeon relationship state]\nCommitted affection: 18.' },
        { role: 'user', content: '[Hyeyeon turning-point evidence]\n{"latest":"distance"}' },
    ];

    const t6Pre = [
        { role: 'system', content: sysEngine },
        { role: 'system', content: sysLore },
        { role: 'assistant', content: '오프닝', memo: 'm0' },
        { role: 'user', content: '"믿음이에요."', memo: 'm1' },
        { role: 'assistant', content: a1, memo: 'm2' },
        { role: 'user', content: '야식을 가져다주었다.', memo: 'm3' },
        { role: 'assistant', content: a2, memo: 'm4' },
        { role: 'user', content: '이후로도 종종 야식을 가져다주었다.', memo: 'm5' },
        { role: 'assistant', content: a3, memo: 'm6' },
        { role: 'user', content: '"같이 여행 갈래요?"', memo: 'm7' },
        { role: 'system', content: leaveFinal },
    ];
    const t6Post = [
        ...t6Pre.slice(0, 2),
        t6Pre[2], t6Pre[3],
        { role: 'assistant', content: '카페에서 첫 만남.\n\n<statusdata>\n• 현장: 카페\n</statusdata>', memo: 'm2' },
        t6Pre[5],
        { role: 'assistant', content: '로비에서 야식을 먹었다.\n\n<statusdata>\n• 현장: 로비\n</statusdata>', memo: 'm4' },
        t6Pre[7], t6Pre[8],
        { role: 'system', content: '<ARAYA_MEMORY>\n[ACTIVE SCENE]\nLOC: 버스정류장\n</ARAYA_MEMORY>' },
        t6Pre[9],
        t6Pre[10],
        { role: 'system', content: openingScenario },
        { role: 'system', content: sceneStatusT6 },
        { role: 'system', content: picturesSchema },
        { role: 'system', content: '[Hyeyeon inner state]\nWeather now in Seoul (2026-09-08 21:05): cloudy.' },
        { role: 'system', content: '[Hyeyeon relationship state]\nCommitted affection: 26.' },
        { role: 'user', content: '[Hyeyeon turning-point evidence]\n{"latest":"distance"}' },
    ];

    const t5Final = relay.pruneStaleArayaPendingHooks(
        relay.normalizePostChatBotInjections(
            relay.restoreSlidingStrippedAssistantTags(t5Pre, t5Post),
            { preEditMessages: t5Pre, stagedUserChatId: 'm5', userText: '이후로도 종종 야식을 가져다주었다.' }
        )
    );
    const t6Final = relay.pruneStaleArayaPendingHooks(
        relay.normalizePostChatBotInjections(
            relay.restoreSlidingStrippedAssistantTags(t6Pre, t6Post),
            { preEditMessages: t6Pre, stagedUserChatId: 'm7', userText: '"같이 여행 갈래요?"' }
        )
    );

    const logs = [
        {
            id: 't6', ts: 2000, source: 'direct_chat', ok: true, status: 200, model: 'deepseek-v4.1-flash:1017-cloud',
            remotePrompt: true, presetName: 'Leave', narrativeScopeKey: '0:0', charName: 'Hyeyeon',
            messages: t6Final,
        },
        {
            id: 't5', ts: 1000, source: 'direct_chat', ok: true, status: 200, model: 'deepseek-v4.1-flash:1017-cloud',
            remotePrompt: true, presetName: 'Leave', narrativeScopeKey: '0:0', charName: 'Hyeyeon',
            messages: t5Final,
        },
    ];
    relay.recomputeRequestLogsCacheGuard(logs, {});
    const cg6 = logs[0].cacheGuard;
    assert.ok(cg6 && cg6.eligible);
    assert.ok(cg6.prefixMatchPct >= 80, `Expected high prefix match, got ${cg6.prefixMatchPct}`);
    assert.equal(cg6.tailShiftOnly, true);
    assert.equal(cg6.cacheBroken, false);
    assert.equal(cg6.verdict, 'ok');
});

test('runDirectRemoteReroll (/api/chat/reroll) isolates chatObj before msgIndex during beforeRequest and commits replacement on completion', async () => {
    const os = require('node:os');
    const upstreamPayloads = [];
    const upstream = http.createServer(async (req, res) => {
        let raw = '';
        for await (const c of req) raw += c;
        const body = JSON.parse(raw || '{}');
        upstreamPayloads.push(body);
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({
            id: 'chatcmpl-reroll-1',
            choices: [{ index: 0, message: { role: 'assistant', content: '새로운 리롤 응답입니다.' }, finish_reason: 'stop' }],
            usage: { prompt_tokens: 40, completion_tokens: 10 },
        }));
    });
    await new Promise((r) => upstream.listen(0, '127.0.0.1', r));
    const llmPort = upstream.address().port;

    const dbState = {
        char: {
            chaId: 'char-reroll-1',
            name: 'Hyeyeon',
            desc: 'Actuarial analyst',
            personality: '',
            scenario: '',
            systemPrompt: '',
            replaceGlobalNote: '',
            lowLevelAccess: false,
            triggerscript: [],
            customscript: [],
            globalLore: [],
            chatPage: 0,
            chats: [],
        },
        chat: {
            id: 'chat-reroll-1',
            name: 'Chat 1',
            note: '',
            modules: [],
            localLore: [],
            scriptstate: {},
            message: [
                { role: 'user', data: '첫 인사', chatId: 'm0' },
                { role: 'char', data: '첫 응답 21:05', chatId: 'm1' },
                { role: 'user', data: '"같이 여행 갈래요?"', chatId: 'm2' },
                { role: 'char', data: 'REJECTED_OLD_REPLY 21:13 몇 박인지 먼저 답하세요.', chatId: 'm3' },
            ],
        },
        pluginStorage: {},
    };
    dbState.char.chats = [dbState.chat];

    const tmpCfgPath = path.join(os.tmpdir(), `rs-reroll-cfg-${Date.now()}.json`);
    const tmpPluginsPath = path.join(os.tmpdir(), `rs-reroll-plug-${Date.now()}.json`);
    const token = 'tok-reroll-isolation';
    const server = relay.createRelayServer({
        token,
        configPath: tmpCfgPath,
        pluginsPath: tmpPluginsPath,
        configOverride: {
            activeProfileId: 'p1',
            directPresetId: 'off',
            remoteDirectOnly: true,
            profiles: [{ id: 'p1', name: 'P1', providerType: 'openai_compat', baseUrl: `http://127.0.0.1:${llmPort}/v1`, apiKey: 'k', model: 'mock-m' }],
        },
    });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const relayPort = server.address().port;
    const baseUrl = `http://127.0.0.1:${relayPort}`;
    const authHeaders = { 'Content-Type': 'application/json', 'X-RisuStand-Token': token };

    let stopRpc = false;
    const rpcLoop = (async () => {
        while (!stopRpc) {
            try {
                const wRes = await requestHttp(relayPort, { method: 'POST', path: '/api/pc/rpc-wait', headers: authHeaders, body: JSON.stringify({ timeoutMs: 2000 }) });
                if (wRes.status !== 200) break;
                const data = JSON.parse(wRes.body || '{}');
                if (Array.isArray(data.calls) && data.calls.length) {
                    const results = [];
                    for (const c of data.calls) {
                        const a = Array.isArray(c.args) ? c.args : [];
                        let value = null;
                        if (c.op === 'pluginStorage.getItem') value = Object.prototype.hasOwnProperty.call(dbState.pluginStorage, a[0]) ? dbState.pluginStorage[a[0]] : null;
                        else if (c.op === 'pluginStorage.setItem') { dbState.pluginStorage[a[0]] = a[1]; value = true; }
                        else if (c.op === 'pluginStorage.keys') value = Object.keys(dbState.pluginStorage);
                        else if (c.op === 'db.getCharacter') value = JSON.parse(JSON.stringify(dbState.char));
                        else if (c.op === 'db.getChat') value = JSON.parse(JSON.stringify(dbState.chat));
                        else if (c.op === 'db.setChat') { dbState.chat = JSON.parse(JSON.stringify(a[2])); dbState.char.chats[0] = dbState.chat; value = true; }
                        else if (c.op === 'db.getDatabase') value = { characters: [dbState.char], modules: [], enabledModules: [], globalChatVariables: {} };
                        else if (c.op === 'db.getPlugins') value = [];
                        else if (c.op === 'db.getActiveModules') value = { modules: [], globalChatVariables: {} };
                        results.push({ id: c.id, ok: true, value });
                    }
                    await requestHttp(relayPort, { method: 'POST', path: '/api/pc/rpc-result', headers: authHeaders, body: JSON.stringify({ results }) });
                }
            } catch (_) {
                if (stopRpc) break;
            }
        }
    })();

    try {
        const pluginScript = `
//@name reroll_spy
//@display-name Reroll Spy
//@api 3.0
//@version 0.1.0
(function () {
  const api = globalThis.risuai;
  api.addRisuReplacer('beforeRequest', async (msgs) => {
    const chat = await api.getChatFromIndex(0, 0);
    const list = Array.isArray(chat && chat.message) ? chat.message : [];
    await api.pluginStorage.setItem('before_len', String(list.length));
    await api.pluginStorage.setItem('before_joined', list.map((m) => m.data).join('\\n'));
    return [...msgs, { role: 'system', content: '[SPY_LEN:' + list.length + ']' }];
  });
  api.addRisuChatListener('output', async (arg) => {
    const list = (arg && arg.chat && arg.chat.message) || [];
    const last = list[list.length - 1];
    await api.pluginStorage.setItem('output_last', last ? String(last.data || '') : '');
  });
})();
`;
        const upPluginRes = await requestHttp(relayPort, {
            method: 'POST',
            path: '/api/plugins/upload',
            headers: authHeaders,
            body: JSON.stringify({ filename: 'reroll_spy.js', script: pluginScript, enabled: true }),
        });
        assert.equal(upPluginRes.status, 200);

        const pollMsgs = dbState.chat.message.map((m, idx) => ({
            index: idx, role: m.role, chatId: m.chatId, text: m.data, html: m.data, raw: m.data, images: [], swipeCount: 1, swipeIndex: 0,
        }));
        const pollRes = await requestHttp(relayPort, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: authHeaders,
            body: JSON.stringify({
                bridgeVersion: '2.0.0', pluginVersion: '1.1.0', generating: false, supportsBatchCommands: true,
                catalog: { pcActiveCharIndex: 0, pcActiveChatIndex: 0, selectedPersona: 0, params: {}, characters: [{ index: 0, name: 'Hyeyeon', activeChatIndex: 0, chats: [{ index: 0, name: 'Chat 1' }] }], modules: [], personas: [{ index: 0, name: 'User' }] },
                snapshot: {
                    charName: 'Hyeyeon', charIndex: 0, chatIndex: 0, chatUuid: 'chat-reroll-1', chatName: 'Chat 1',
                    isPcActive: true, totalMessages: pollMsgs.length, messages: pollMsgs,
                    charContext: { name: 'Hyeyeon', desc: 'Actuarial analyst', personaName: 'User', globalLore: [] },
                },
            }),
        });
        assert.equal(pollRes.status, 200);

        const rerollRes = await requestHttp(relayPort, {
            method: 'POST',
            path: '/api/chat/reroll',
            headers: authHeaders,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, msgIndex: 3 }),
        });
        assert.equal(rerollRes.status, 200);

        for (let i = 0; i < 80; i += 1) {
            if (dbState.pluginStorage.output_last === '새로운 리롤 응답입니다.' && upstreamPayloads.length === 1) {
                const st = JSON.parse((await requestHttp(relayPort, { path: '/api/state', headers: authHeaders })).body);
                if (!st.directGenerating) break;
            }
            await new Promise((r) => setTimeout(r, 40));
        }

        assert.equal(dbState.pluginStorage.before_len, '3', 'beforeRequest must see only messages 0..msgIndex-1');
        assert.ok(!String(dbState.pluginStorage.before_joined || '').includes('REJECTED_OLD_REPLY'), 'Rejected reply must not appear in getChatFromIndex during reroll');
        assert.equal(upstreamPayloads.length, 1);
        const sentJoined = upstreamPayloads[0].messages.map((m) => m.content).join('\n');
        assert.ok(sentJoined.includes('[SPY_LEN:3]'));
        assert.ok(!sentJoined.includes('REJECTED_OLD_REPLY'));
        assert.equal(dbState.chat.message.length, 4);
        assert.equal(dbState.chat.message[3].data, '새로운 리롤 응답입니다.');
        assert.equal(dbState.chat.message[3].chatId, 'm3');
        assert.equal(dbState.pluginStorage.output_last, '새로운 리롤 응답입니다.');
    } finally {
        stopRpc = true;
        if (typeof server.closeAllConnections === 'function') server.closeAllConnections();
        await new Promise((r) => server.close(r));
        await new Promise((r) => upstream.close(r));
        await rpcLoop.catch(() => {});
        try { fs.unlinkSync(tmpCfgPath); } catch (_) {}
        try { fs.unlinkSync(tmpPluginsPath); } catch (_) {}
    }
});

test('app chrome CSS & generic UI classes are scoped away from .rs-bot-html', async () => {
    const server = relay.createRelayServer({ token: 'css-scope-token' });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        const res = await requestHttp(port, { path: '/' });
        assert.equal(res.status, 200);
        const html = res.body;

        const styleMatch = html.match(/<style>([\s\S]*?)<\/style>/);
        assert.ok(styleMatch, 'expected <style> block');
        const css = styleMatch[1];

        const scriptMatch = html.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch, 'expected <script> block');
        new vm.Script(scriptMatch[1], { filename: 'webapp-css-scope-regression.js' });

        // Collect all selector headers recursively across @media / @supports blocks
        const headers = [];
        const walkCss = (text) => {
            let i = 0;
            let stmtStart = 0;
            while (i < text.length) {
                if (text[i] === '/' && text[i + 1] === '*') {
                    const e = text.indexOf('*/', i + 2);
                    i = e === -1 ? text.length : e + 2;
                    continue;
                }
                if (text[i] === ';') {
                    stmtStart = i + 1;
                    i += 1;
                    continue;
                }
                if (text[i] === '{') {
                    const hdr = text.slice(stmtStart, i).replace(/\/\*[\s\S]*?\*\//g, '').trim();
                    let depth = 1;
                    let j = i + 1;
                    while (j < text.length && depth > 0) {
                        if (text[j] === '/' && text[j + 1] === '*') {
                            const e = text.indexOf('*/', j + 2);
                            j = e === -1 ? text.length : e + 2;
                            continue;
                        }
                        if (text[j] === '{') depth += 1;
                        else if (text[j] === '}') depth -= 1;
                        j += 1;
                    }
                    const body = text.slice(i + 1, j - 1);
                    if (/^@(?:media|supports)\b/i.test(hdr)) {
                        walkCss(body);
                    } else if (hdr && !hdr.startsWith('@')) {
                        for (const s of hdr.split(',').map((x) => x.trim()).filter(Boolean)) {
                            headers.push(s);
                        }
                    }
                    i = j;
                    stmtStart = j;
                    continue;
                }
                i += 1;
            }
        };
        walkCss(css);

        // No bare `header` or `body.rs-zen-mode header` selector may leak into .rs-bot-html
        const leakyHeaders = headers.filter((s) => /(?:^|\s)header(?=$|[\s.:#[>+~])/.test(s) && !s.includes(':where(#app) > header'));
        assert.deepEqual(leakyHeaders, [], `unexpected unscoped header selectors: ${leakyHeaders.join(', ')}`);
        assert.ok(headers.some((s) => s === ':where(#app) > header'), 'expected :where(#app) > header rule');
        assert.ok(headers.some((s) => s === 'body.rs-zen-mode :where(#app) > header'), 'expected scoped zen-mode header rule');

        // App tab .panel rules must be scoped to :where(#app) > .panel
        const leakyPanels = headers.filter((s) => /(?:^|\s)\.panel(?:\.active)?(?=$|[\s.:#[>+~])/.test(s) && !s.includes(':where(#app) > .panel'));
        assert.deepEqual(leakyPanels, [], `unexpected unscoped .panel selectors: ${leakyPanels.join(', ')}`);
        assert.ok(headers.some((s) => s === ':where(#app) > .panel'), 'expected :where(#app) > .panel rule');

        // Generic UI classes at top-level (or under [data-theme=...]) must exclude .rs-bot-html * via :where(:not(.rs-bot-html *))
        const genericClasses = ['card', 'badge', 'row', 'btn', 'pill', 'dot', 'hint', 'mono', 'grid-2', 'panel-title'];
        for (const cls of genericClasses) {
            const topLevelRe = new RegExp(`^(?:\\[data-theme[^\\]]*\\]\\s+)?\\.${cls}(?=$|[.:#[\\s>+~])`);
            const matches = headers.filter((s) => topLevelRe.test(s));
            assert.ok(matches.length > 0, `expected top-level selector(s) for .${cls}`);
            const unscoped = matches.filter((s) => !s.includes(':where(:not(.rs-bot-html *))'));
            assert.deepEqual(unscoped, [], `unscoped .${cls} selectors: ${unscoped.join(', ')}`);
        }

        // switchTab must only deactivate #app > .panel
        assert.ok(html.includes("document.querySelectorAll('#app > .panel').forEach"), 'switchTab should scope .panel query to #app > .panel');
        assert.ok(!html.includes("document.querySelectorAll('.panel').forEach"));
    } finally {
        if (typeof server.closeAllConnections === 'function') server.closeAllConnections();
        await new Promise((r) => server.close(r));
    }
});

test('Shadow Journal persists remote commits, detects PC rollback, restores via /api/chat-journal/restore, and respects delete_message', async () => {
    const os = require('node:os');
    const upstream = http.createServer(async (req, res) => {
        for await (const _ of req) {}
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({
            id: 'chatcmpl-journal-1',
            choices: [{ index: 0, message: { role: 'assistant', content: '혜연의 두 번째 응답' }, finish_reason: 'stop' }],
            usage: { prompt_tokens: 20, completion_tokens: 8 },
        }));
    });
    await new Promise((r) => upstream.listen(0, '127.0.0.1', r));
    const llmPort = upstream.address().port;

    const tmpDirPath = fs.mkdtempSync(path.join(os.tmpdir(), 'rs-journal-'));
    const journalPath = path.join(tmpDirPath, 'chat-journal.json');
    const storagePath = path.join(tmpDirPath, 'plugin-storage.json');

    const dbState = {
        char: {
            chaId: 'cha-hyeyeon-1',
            name: '혜연의 여섯 가지 확률',
            desc: '',
            personality: '',
            scenario: '',
            systemPrompt: '',
            replaceGlobalNote: '',
            lowLevelAccess: false,
            triggerscript: [],
            customscript: [],
            globalLore: [],
            chatPage: 0,
            chats: [],
        },
        chat: {
            id: 'chat-hyeyeon-1',
            name: 'New Chat 2',
            note: '',
            modules: [],
            localLore: [],
            scriptstate: {},
            message: [
                { role: 'user', data: '첫 번째 유저 입력', chatId: 'm0' },
                { role: 'char', data: '첫 번째 어시스턴트 응답', chatId: 'm1' },
            ],
        },
    };
    dbState.char.chats = [dbState.chat];

    const token = 'tok-shadow-journal';
    const server = relay.createRelayServer({
        token,
        chatJournalPath: journalPath,
        pluginStoragePath: storagePath,
        configOverride: {
            activeProfileId: 'p1',
            directPresetId: 'off',
            remoteDirectOnly: true,
            profiles: [{ id: 'p1', name: 'P1', providerType: 'openai_compat', baseUrl: `http://127.0.0.1:${llmPort}/v1`, apiKey: 'k', model: 'mock-m' }],
        },
    });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const relayPort = server.address().port;
    const authHeaders = { 'Content-Type': 'application/json', 'X-RisuStand-Token': token };

    let stopRpc = false;
    let simulatePersisted = false;
    const rpcLoop = (async () => {
        while (!stopRpc) {
            try {
                const wRes = await requestHttp(relayPort, { method: 'POST', path: '/api/pc/rpc-wait', headers: authHeaders, body: JSON.stringify({ timeoutMs: 2000 }) });
                if (wRes.status !== 200) break;
                const data = JSON.parse(wRes.body || '{}');
                if (Array.isArray(data.calls) && data.calls.length) {
                    const results = [];
                    for (const c of data.calls) {
                        const a = Array.isArray(c.args) ? c.args : [];
                        let value = null;
                        if (c.op === 'db.getCharacter') value = JSON.parse(JSON.stringify(dbState.char));
                        else if (c.op === 'db.getChat') value = JSON.parse(JSON.stringify(dbState.chat));
                        else if (c.op === 'db.setChat') {
                            dbState.chat = JSON.parse(JSON.stringify(a[2]));
                            dbState.char.chats[0] = dbState.chat;
                            value = {
                                ok: true,
                                pcActive: simulatePersisted,
                                persistedToDisk: simulatePersisted,
                                chaId: dbState.char.chaId,
                                charName: dbState.char.name,
                                messageCount: dbState.chat.message.length,
                                turnCount: 2,
                            };
                        } else if (c.op === 'db.getDatabase') value = { characters: [dbState.char], modules: [], enabledModules: [], globalChatVariables: {} };
                        else if (c.op === 'db.getPlugins') value = [];
                        else if (c.op === 'db.getActiveModules') value = { modules: [], globalChatVariables: {} };
                        results.push({ id: c.id, ok: true, value });
                    }
                    await requestHttp(relayPort, { method: 'POST', path: '/api/pc/rpc-result', headers: authHeaders, body: JSON.stringify({ results }) });
                }
            } catch (_) {
                if (stopRpc) break;
            }
        }
    })();

    const sendPcPoll = async ({ pcActive = false, unpersistedChars = [] } = {}) => {
        const pollMsgs = dbState.chat.message.map((m, idx) => ({
            index: idx, role: m.role, chatId: m.chatId, text: m.data, html: m.data, raw: m.data, images: [], swipeCount: 1, swipeIndex: 0,
        }));
        const res = await requestHttp(relayPort, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: authHeaders,
            body: JSON.stringify({
                bridgeVersion: '2.0.0',
                pluginVersion: '1.2.2',
                generating: false,
                supportsBatchCommands: true,
                pcCharIndex: pcActive ? 0 : -1,
                pcCharId: pcActive ? dbState.char.chaId : '',
                unpersistedChars,
                catalog: {
                    pcActiveCharIndex: pcActive ? 0 : -1,
                    pcActiveChatIndex: pcActive ? 0 : -1,
                    selectedPersona: 0,
                    params: {},
                    characters: [{
                        index: 0,
                        chaId: dbState.char.chaId,
                        name: dbState.char.name,
                        isPcActive: pcActive,
                        chats: [{
                            index: 0,
                            id: dbState.chat.id,
                            name: dbState.chat.name,
                            msgCount: dbState.chat.message.length,
                            turnCount: relay.computeUATurnStats(dbState.chat.message).completedTurns,
                        }],
                    }],
                    modules: [],
                    personas: [{ index: 0, name: 'User' }],
                },
                snapshot: {
                    charName: dbState.char.name,
                    charIndex: 0,
                    chatIndex: 0,
                    chatUuid: dbState.chat.id,
                    chatName: dbState.chat.name,
                    isPcActive: pcActive,
                    totalMessages: pollMsgs.length,
                    totalTurns: relay.computeUATurnStats(dbState.chat.message).completedTurns,
                    messages: pollMsgs,
                    charContext: { charId: dbState.char.chaId, name: dbState.char.name, desc: '', personaName: 'User', globalLore: [] },
                },
            }),
        });
        assert.equal(res.status, 200);
    };

    try {
        await sendPcPoll({ pcActive: false });
        const sendRes = await requestHttp(relayPort, {
            method: 'POST',
            path: '/api/chat/send',
            headers: authHeaders,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, text: '두 번째 유저 입력' }),
        });
        assert.equal(sendRes.status, 200);

        for (let i = 0; i < 80; i += 1) {
            if (dbState.chat.message.length === 4) {
                const st = JSON.parse((await requestHttp(relayPort, { path: '/api/state', headers: authHeaders })).body);
                if (!st.directGenerating) break;
            }
            await new Promise((r) => setTimeout(r, 30));
        }
        assert.equal(dbState.chat.message.length, 4);
        assert.equal(fs.existsSync(journalPath), true, 'Shadow journal file should be persisted to disk');

        // Verify unpersisted tracking before PC opens the bot
        const stBefore = JSON.parse((await requestHttp(relayPort, { path: '/api/state', headers: authHeaders })).body);
        assert.equal(stBefore.chatPersistence.unpersisted.length, 1);
        assert.equal(stBefore.chatPersistence.unpersisted[0].chaId, 'cha-hyeyeon-1');
        assert.equal(stBefore.chatPersistence.rollbacks.length, 0);

        // Simulate PC opening the bot (marks journal entry pcPersisted=true so manual rollback path is deterministically tested)
        await sendPcPoll({ pcActive: true, unpersistedChars: [] });

        // Simulate PC restart rollback back to 2 messages
        dbState.chat.message = dbState.chat.message.slice(0, 2);
        dbState.char.chats[0] = dbState.chat;
        await sendPcPoll({ pcActive: false });

        const stRollback = JSON.parse((await requestHttp(relayPort, { path: '/api/state', headers: authHeaders })).body);
        assert.equal(stRollback.chatPersistence.rollbacks.length, 1);
        const rb = stRollback.chatPersistence.rollbacks[0];
        assert.equal(rb.pcMsgCount, 2);
        assert.equal(rb.journalMsgCount, 4);
        assert.equal(rb.missingMessages, 2);
        assert.equal(rb.prefixVerified, true);

        // Restore via /api/chat-journal/restore
        const restoreRes = await requestHttp(relayPort, {
            method: 'POST',
            path: '/api/chat-journal/restore',
            headers: authHeaders,
            body: JSON.stringify({ key: rb.key }),
        });
        assert.equal(restoreRes.status, 200);
        const restoreJson = JSON.parse(restoreRes.body);
        assert.equal(restoreJson.ok, true);
        assert.equal(restoreJson.messageCount, 4);
        assert.equal(restoreJson.needsPcOpen, true);
        assert.equal(dbState.chat.message.length, 4);
        assert.equal(dbState.chat.message[3].data, '혜연의 두 번째 응답');

        // Simulate PC opening the bot and settling -> unpersisted clears & pcPersisted becomes true
        await sendPcPoll({ pcActive: true, unpersistedChars: [] });
        const stCleared = JSON.parse((await requestHttp(relayPort, { path: '/api/state', headers: authHeaders })).body);
        assert.equal(stCleared.chatPersistence.rollbacks.length, 0);
        assert.equal(stCleared.chatPersistence.unpersisted.length, 0);
        const jStatus = JSON.parse((await requestHttp(relayPort, { path: '/api/chat-journal/status', headers: authHeaders })).body);
        assert.equal(jStatus.journalEntries[0].pcPersisted, true);

        // Intentional delete_message must update journal and NOT trigger false rollback
        const delRes = await requestHttp(relayPort, {
            method: 'POST',
            path: '/api/command',
            headers: authHeaders,
            body: JSON.stringify({ type: 'delete_message', payload: { charIndex: 0, chatIndex: 0, msgIndex: 3 } }),
        });
        assert.equal(delRes.status, 200);
        dbState.chat.message.splice(3, 1);
        await sendPcPoll({ pcActive: true, unpersistedChars: [] });
        const stAfterDel = JSON.parse((await requestHttp(relayPort, { path: '/api/state', headers: authHeaders })).body);
        assert.equal(stAfterDel.chatPersistence.rollbacks.length, 0);

        // Rollback (truncate_chat) rejects a bad anchor, then trims journal + snapshot so it is NOT mistaken for data loss
        const badRb = await requestHttp(relayPort, {
            method: 'POST',
            path: '/api/command',
            headers: authHeaders,
            body: JSON.stringify({ type: 'truncate_chat', payload: { charIndex: 0, chatIndex: 0, msgIndex: -1 } }),
        });
        assert.equal(badRb.status, 400);
        assert.equal(dbState.chat.message.length, 3);
        const rbRes = await requestHttp(relayPort, {
            method: 'POST',
            path: '/api/command',
            headers: authHeaders,
            body: JSON.stringify({ type: 'truncate_chat', payload: { charIndex: 0, chatIndex: 0, chatId: 'chat-hyeyeon-1', msgIndex: 0, msgChatId: 'm0' } }),
        });
        assert.equal(rbRes.status, 200);
        const stOptimistic = JSON.parse((await requestHttp(relayPort, { path: '/api/state', headers: authHeaders })).body);
        assert.equal(stOptimistic.snapshot.totalMessages, 1);
        assert.deepEqual(stOptimistic.snapshot.messages.map((m) => m.index), [0]);
        const jAfterRb = JSON.parse((await requestHttp(relayPort, { path: '/api/chat-journal/status', headers: authHeaders })).body);
        assert.equal(jAfterRb.journalEntries[0].messageCount, 1);
        dbState.chat.message.splice(1);
        await sendPcPoll({ pcActive: true, unpersistedChars: [] });
        await sendPcPoll({ pcActive: false });
        const stAfterRb = JSON.parse((await requestHttp(relayPort, { path: '/api/state', headers: authHeaders })).body);
        assert.equal(stAfterRb.chatPersistence.rollbacks.length, 0, 'intentional rollback must not be flagged for auto-restore');
        assert.equal(dbState.chat.message.length, 1, 'dropped messages must not be replayed back into the PC chat');
    } finally {
        stopRpc = true;
        if (typeof server.closeAllConnections === 'function') server.closeAllConnections();
        await new Promise((r) => server.close(r));
        await new Promise((r) => upstream.close(r));
        await rpcLoop.catch(() => {});
        try { fs.rmSync(tmpDirPath, { recursive: true, force: true }); } catch (_) {}
    }
});

test('ARAYA dormant tail extraction, dryRun/apply idempotent recovery, dismiss, and risustand.js verification', async () => {
    const os = require('node:os');
    const tmpDirPath = fs.mkdtempSync(path.join(os.tmpdir(), 'rs-araya-rec-'));
    const storagePath = path.join(tmpDirPath, 'plugin-storage.json');
    const journalPath = path.join(tmpDirPath, 'chat-journal.json');

    const fakeArayaStorage = {
        version: 1,
        fallbackPluginStore: {
            'araya:v1:chats': JSON.stringify({
                'hyeyeon123': { label: '혜연의 여섯 가지 확률 #1', updatedAt: 2000, activeCount: 2, dormantCount: 3 },
            }),
            'araya:v1:c:hyeyeon123:manifest': JSON.stringify({
                schema: 'araya.manifest.v1',
                chatKey: 'hyeyeon123',
                updatedAt: 2000,
                activeChain: ['rec0', 'rec1'],
                chunkIds: [0],
            }),
            'araya:v1:c:hyeyeon123:chunk:0': JSON.stringify({
                records: [
                    { id: 'rec0', turnIdx: 0, createdAt: 100, msgChatIds: ['u0', 'a0'], rawU: 'U0', rawA: 'A0' },
                    { id: 'rec1', turnIdx: 1, createdAt: 200, msgChatIds: ['u1', 'a1'], rawU: 'U1', rawA: 'A1' },
                    { id: 'rec2', turnIdx: 2, createdAt: 300, msgChatIds: ['u2', 'a2'], rawU: 'U2', rawA: 'A2' },
                    { id: 'rec3_old', turnIdx: 3, createdAt: 400, msgChatIds: ['u3', 'a3_old'], rawU: 'U3', rawA: 'A3_OLD' },
                    { id: 'rec3_new', turnIdx: 3, createdAt: 500, msgChatIds: ['u3', 'a3_new'], rawU: 'U3', rawA: 'A3_NEW' },
                ],
            }),
        },
    };
    fs.writeFileSync(storagePath, JSON.stringify(fakeArayaStorage), 'utf8');

    const extracted = relay.extractArayaRecoverableChats(storagePath);
    assert.equal(extracted.length, 1);
    assert.equal(extracted[0].recoverableTurnCount, 2);
    assert.equal(extracted[0].turns[0].turnIdx, 2);
    assert.equal(extracted[0].turns[1].turnIdx, 3);
    assert.equal(extracted[0].turns[1].rawA, 'A3_NEW', 'Must pick latest reroll version per turnIdx');

    const dbState = {
        char: {
            chaId: 'cha-hy-rec',
            name: '혜연의 여섯 가지 확률',
            chatPage: 0,
            chats: [],
        },
        chat: {
            id: 'chat-hy-rec',
            name: 'New Chat 2',
            message: [
                { role: 'user', data: 'U0', chatId: 'u0' },
                { role: 'char', data: 'A0', chatId: 'a0' },
                { role: 'user', data: 'U1', chatId: 'u1' },
                { role: 'char', data: 'A1', chatId: 'a1' },
            ],
        },
    };
    dbState.char.chats = [dbState.chat];

    const token = 'tok-araya-rec';
    const server = relay.createRelayServer({
        token,
        chatJournalPath: journalPath,
        pluginStoragePath: storagePath,
        configOverride: { activeProfileId: '' },
    });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const relayPort = server.address().port;
    const authHeaders = { 'Content-Type': 'application/json', 'X-RisuStand-Token': token };

    let stopRpc = false;
    const rpcLoop = (async () => {
        while (!stopRpc) {
            try {
                const wRes = await requestHttp(relayPort, { method: 'POST', path: '/api/pc/rpc-wait', headers: authHeaders, body: JSON.stringify({ timeoutMs: 2000 }) });
                if (wRes.status !== 200) break;
                const data = JSON.parse(wRes.body || '{}');
                if (Array.isArray(data.calls) && data.calls.length) {
                    const results = [];
                    for (const c of data.calls) {
                        const a = Array.isArray(c.args) ? c.args : [];
                        let value = null;
                        if (c.op === 'db.getCharacter') value = JSON.parse(JSON.stringify(dbState.char));
                        else if (c.op === 'db.getChat') value = JSON.parse(JSON.stringify(dbState.chat));
                        else if (c.op === 'db.setChat') {
                            dbState.chat = JSON.parse(JSON.stringify(a[2]));
                            dbState.char.chats[0] = dbState.chat;
                            value = { ok: true, pcActive: false, persistedToDisk: false, chaId: dbState.char.chaId, messageCount: dbState.chat.message.length };
                        }
                        results.push({ id: c.id, ok: true, value });
                    }
                    await requestHttp(relayPort, { method: 'POST', path: '/api/pc/rpc-result', headers: authHeaders, body: JSON.stringify({ results }) });
                }
            } catch (_) {
                if (stopRpc) break;
            }
        }
    })();

    try {
        await requestHttp(relayPort, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: authHeaders,
            body: JSON.stringify({
                bridgeVersion: '2.0.0',
                pluginVersion: '1.2.2',
                catalog: {
                    pcActiveCharIndex: -1,
                    pcActiveChatIndex: -1,
                    characters: [{ index: 0, chaId: dbState.char.chaId, name: dbState.char.name, isPcActive: false, chats: [{ index: 0, id: dbState.chat.id, name: dbState.chat.name, msgCount: 4, turnCount: 2 }] }],
                    modules: [],
                    personas: [],
                },
            }),
        });

        const stBefore = JSON.parse((await requestHttp(relayPort, { path: '/api/state', headers: authHeaders })).body);
        assert.equal(stBefore.chatPersistence.arayaRecoverable.length, 1);
        assert.equal(stBefore.chatPersistence.arayaRecoverable[0].recoverableTurnCount, 2);

        const dryRes = await requestHttp(relayPort, {
            method: 'POST',
            path: '/api/chat-journal/recover-araya',
            headers: authHeaders,
            body: JSON.stringify({ arayaChatKey: 'hyeyeon123', dryRun: true }),
        });
        assert.equal(dryRes.status, 200);
        const dryJson = JSON.parse(dryRes.body);
        assert.equal(dryJson.appendTurnsCount, 2);
        assert.equal(dbState.chat.message.length, 4);

        const applyRes = await requestHttp(relayPort, {
            method: 'POST',
            path: '/api/chat-journal/recover-araya',
            headers: authHeaders,
            body: JSON.stringify({ arayaChatKey: 'hyeyeon123' }),
        });
        assert.equal(applyRes.status, 200);
        const applyJson = JSON.parse(applyRes.body);
        assert.equal(applyJson.appendedTurns, 2);
        assert.equal(applyJson.appendedMessages, 4);
        assert.equal(dbState.chat.message.length, 8);
        assert.equal(dbState.chat.message[7].data, 'A3_NEW');
        assert.equal(dbState.chat.message[7].chatId, 'a3_new');

        // Idempotent second call must append 0
        const secondRes = await requestHttp(relayPort, {
            method: 'POST',
            path: '/api/chat-journal/recover-araya',
            headers: authHeaders,
            body: JSON.stringify({ arayaChatKey: 'hyeyeon123' }),
        });
        assert.equal(secondRes.status, 200);
        const secondJson = JSON.parse(secondRes.body);
        assert.equal(secondJson.appendedTurns, 0);
        assert.equal(dbState.chat.message.length, 8);

        // Dismiss endpoint hides arayaRecoverable entry
        const disRes = await requestHttp(relayPort, {
            method: 'POST',
            path: '/api/chat-journal/dismiss',
            headers: authHeaders,
            body: JSON.stringify({ arayaChatKey: 'hyeyeon123' }),
        });
        assert.equal(disRes.status, 200);
        const disJson = JSON.parse(disRes.body);
        assert.equal(disJson.chatPersistence.arayaRecoverable.length, 0);

        // Verify risustand.js writeChatVerified and Web UI renderChatPersistenceUI
        const risustandSrc = fs.readFileSync(path.join(REPO, 'risustand.js'), 'utf8');
        new vm.Script(risustandSrc, { filename: 'risustand.js' });
        assert.ok(risustandSrc.includes('async function writeChatVerified('));
        assert.ok(risustandSrc.includes('risuai.getChatFromIndex(ci, chi)'));
        assert.ok(risustandSrc.includes('unpersistedChars: Array.from(unpersistedChars.values())'));
        const webHtml = (await requestHttp(relayPort, { path: '/' })).body;
        assert.ok(webHtml.includes('function renderChatPersistenceUI('));
        assert.ok(webHtml.includes('chatSyncBanner'));
    } finally {
        stopRpc = true;
        if (typeof server.closeAllConnections === 'function') server.closeAllConnections();
        await new Promise((r) => server.close(r));
        await rpcLoop.catch(() => {});
        try { fs.rmSync(tmpDirPath, { recursive: true, force: true }); } catch (_) {}
    }
});

test('ARAYA lost-turn banner ignores a turn being rerolled/regenerated in the open chat and inherited branch memory, but still offers real losses', async () => {
    const os = require('node:os');
    const tmpDirPath = fs.mkdtempSync(path.join(os.tmpdir(), 'rs-araya-reroll-'));
    const storagePath = path.join(tmpDirPath, 'plugin-storage.json');
    const journalPath = path.join(tmpDirPath, 'chat-journal.json');
    const records = [
        { id: 'r0', turnIdx: 0, createdAt: 100, msgChatIds: ['u0', 'a0'], rawU: 'U0', rawA: 'A0' },
        { id: 'r1', turnIdx: 1, createdAt: 200, msgChatIds: ['u1', 'a1'], rawU: 'U1', rawA: 'A1' },
        // Turn 3 is being written again: ARAYA keeps the previous reply as a dormant record,
        // and drops it from activeChain while the chat has only 2 complete turns.
        { id: 'r2_old', turnIdx: 2, createdAt: 300, msgChatIds: ['u2', 'a2_old'], rawU: 'U2', rawA: 'A2_OLD' },
        // Memory inherited from the branch source (ARAYA's inheritedIds) is active, not lost.
        { id: 'inh', turnIdx: 9, createdAt: 50, origin: 'inherited', msgChatIds: ['src-u', 'src-a'], rawU: 'IU', rawA: 'IA' },
    ];
    fs.writeFileSync(storagePath, JSON.stringify({
        version: 1,
        fallbackPluginStore: {
            'araya:v1:chats': JSON.stringify({ seyeon9: { label: '세연세아 #9', updatedAt: 3000 } }),
            'araya:v1:c:seyeon9:manifest': JSON.stringify({
                schema: 'araya.manifest.v1', chatKey: 'seyeon9', updatedAt: 3000,
                activeChain: ['r0', 'r1'], inheritedIds: ['inh'], chunkIds: [0],
            }),
            'araya:v1:c:seyeon9:chunk:0': JSON.stringify({ records }),
        },
    }), 'utf8');

    const scanned = relay.extractArayaRecoverableChats(storagePath);
    assert.equal(scanned.length, 1);
    assert.deepEqual(scanned[0].turns.map((t) => t.id), ['r2_old'], 'inherited branch memory is never offered as a lost turn');
    assert.equal(scanned[0].maxActiveTurnIdx, 1, 'only the live chain sets how far the chat reaches');
    assert.equal(scanned[0].activeCount, 2);

    const token = 'tok-araya-reroll';
    const server = relay.createRelayServer({
        token,
        chatJournalPath: journalPath,
        pluginStoragePath: storagePath,
        configOverride: { activeProfileId: '' },
    });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const relayPort = server.address().port;
    const authHeaders = { 'Content-Type': 'application/json', 'X-RisuStand-Token': token };
    const msg = (role, chatId) => ({ role, chatId, data: chatId.toUpperCase() });
    const poll = (messages) => requestHttp(relayPort, {
        method: 'POST',
        path: '/api/pc/poll',
        headers: authHeaders,
        body: JSON.stringify({
            bridgeVersion: '2.0.0',
            pluginVersion: '1.2.2',
            catalog: {
                pcActiveCharIndex: -1,
                pcActiveChatIndex: -1,
                characters: [{ index: 0, chaId: 'cha-seyeon', name: '세연세아', isPcActive: false, chats: [{ index: 0, id: 'chat-9', name: 'Chat 9', msgCount: messages.length, turnCount: 2 }] }],
                modules: [],
                personas: [],
            },
            snapshot: {
                charIndex: 0,
                chatIndex: 0,
                charName: '세연세아',
                chatName: 'Chat 9',
                totalMessages: messages.length,
                messages: messages.map((m, i) => ({ index: i, role: m.role, chatId: m.chatId, raw: m.data, html: m.data, text: m.data, images: [] })),
            },
        }),
    });
    const arayaRecoverable = async () => JSON.parse((await requestHttp(relayPort, { path: '/api/state', headers: authHeaders })).body).chatPersistence.arayaRecoverable;
    try {
        // 1) Regenerating turn 3: its user message is still in the open chat -> no banner.
        await poll([msg('user', 'u0'), msg('char', 'a0'), msg('user', 'u1'), msg('char', 'a1'), msg('user', 'u2')]);
        assert.deepEqual(await arayaRecoverable(), [], 'a turn being regenerated is not a lost turn');

        // 2) The chat really lost turn 3 (e.g. PC RisuAI did not persist it) -> still offered.
        await poll([msg('user', 'u0'), msg('char', 'a0'), msg('user', 'u1'), msg('char', 'a1')]);
        const lost = await arayaRecoverable();
        assert.equal(lost.length, 1);
        assert.equal(lost[0].recoverableTurnCount, 1);
        assert.equal(lost[0].firstRecoverableTurnIdx, 2);
        assert.equal(lost[0].lastRecoverableTurnIdx, 2);
    } finally {
        if (typeof server.closeAllConnections === 'function') server.closeAllConnections();
        await new Promise((r) => server.close(r));
        try { fs.rmSync(tmpDirPath, { recursive: true, force: true }); } catch (_) {}
    }
});

test('dismiss_pc_alert and TTL expiration prevent stale pc_alert modal replay on mobile refresh', async () => {
    const token = 'tok-stale-alert';
    const server = relay.createRelayServer({ token, configOverride: { activeProfileId: '' } });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    const headers = { 'Content-Type': 'application/json', 'X-RisuStand-Token': token };

    try {
        // 1) Fresh pc_alert is surfaced in /api/state and cleared by dismiss_pc_alert
        await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers,
            body: JSON.stringify({
                bridgeVersion: '2.0.0',
                triggerEvent: {
                    id: 'ev-fresh-1',
                    at: Date.now(),
                    kind: 'alert_error',
                    title: 'Error',
                    message: "Cannot read properties of undefined (reading 'viewScreen')",
                    source: 'pc_alert',
                },
            }),
        });
        const st1 = JSON.parse((await requestHttp(port, { path: '/api/state', headers })).body);
        assert.equal(st1.lastTriggerEvent.id, 'ev-fresh-1');

        const disRes = await requestHttp(port, {
            method: 'POST',
            path: '/api/command',
            headers,
            body: JSON.stringify({ type: 'dismiss_pc_alert', payload: { eventId: 'ev-fresh-1' } }),
        });
        assert.equal(disRes.status, 200);
        const st2 = JSON.parse((await requestHttp(port, { path: '/api/state', headers })).body);
        assert.equal(st2.lastTriggerEvent, null);

        // 2) Stale triggerEvent (> 2 minutes old) expires automatically in /api/state
        await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers,
            body: JSON.stringify({
                bridgeVersion: '2.0.0',
                triggerEvent: {
                    id: 'ev-stale-2',
                    at: Date.now() - 180000,
                    kind: 'alert_error',
                    title: 'Error',
                    message: 'Old alert',
                    source: 'pc_alert',
                },
            }),
        });
        const st3 = JSON.parse((await requestHttp(port, { path: '/api/state', headers })).body);
        assert.equal(st3.lastTriggerEvent, null);

        // 3) Web UI script compiles and persists rs_last_trigger_ev_id
        const html = (await requestHttp(port, { path: '/' })).body;
        const scriptMatch = html.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-stale-alert.js' });
        assert.ok(html.includes('rs_last_trigger_ev_id'));
        assert.ok(html.includes('ack_trigger_event'));
    } finally {
        if (typeof server.closeAllConnections === 'function') server.closeAllConnections();
        await new Promise((r) => server.close(r));
    }
});

test('isStrictPrefixMessages, Layer-2 Relay Auto-Replay, safety guards, and clean banner suppression', async () => {
    // 1) Unit checks for isStrictPrefixMessages
    const m = (role, data) => ({ role, data });
    assert.equal(relay.isStrictPrefixMessages([m('user', 'a'), m('char', 'b')], [m('user', 'a'), m('char', 'b'), m('user', 'c')]), true);
    assert.equal(relay.isStrictPrefixMessages([], [m('user', 'a')]), true);
    assert.equal(relay.isStrictPrefixMessages([m('user', 'a')], [m('user', 'a')]), false);
    assert.equal(relay.isStrictPrefixMessages([m('user', 'a'), m('char', 'b')], [m('user', 'a')]), false);
    assert.equal(relay.isStrictPrefixMessages([m('user', 'a')], [m('char', 'a'), m('user', 'b')]), false);
    assert.equal(relay.isStrictPrefixMessages([m('user', 'X')], [m('user', 'a'), m('char', 'b')]), false);

    const os = require('node:os');
    const tmpDirPath = fs.mkdtempSync(path.join(os.tmpdir(), 'rs-l2-autoreplay-'));
    const journalPath = path.join(tmpDirPath, 'chat-journal.json');
    const fullChatObj = {
        id: 'chat-l2-1',
        name: '한봄이 방',
        message: [
            { role: 'user', data: 'U1', chatId: 'u1' },
            { role: 'char', data: 'A1', chatId: 'a1' },
            { role: 'user', data: 'U2', chatId: 'u2' },
            { role: 'char', data: 'A2', chatId: 'a2' },
        ],
    };
    const makeJournal = (pcPersisted) => ({
        version: 1,
        entries: {
            'cha-hanbom-1::chat-l2-1': {
                key: 'cha-hanbom-1::chat-l2-1',
                chaId: 'cha-hanbom-1',
                charIndex: 0,
                charName: '한봄이',
                chatIndex: 0,
                chatId: 'chat-l2-1',
                chatName: '한봄이 방',
                messageCount: 4,
                turnCount: 2,
                pcPersisted,
                pcPersistedAt: pcPersisted ? Date.now() : 0,
                updatedAt: Date.now(),
                source: 'direct_chat',
                chatObj: fullChatObj,
            },
        },
        dismissedRollbacks: {},
        dismissedAraya: {},
    });

    const bootRelayWithJournal = async (pcPersisted, pcMessages) => {
        fs.writeFileSync(journalPath, JSON.stringify(makeJournal(pcPersisted)), 'utf8');
        const token = 'tok-l2-' + Math.random().toString(36).slice(2);
        const server = relay.createRelayServer({
            token,
            chatJournalPath: journalPath,
            configOverride: { activeProfileId: '' },
        });
        await new Promise((r) => server.listen(0, '127.0.0.1', r));
        const port = server.address().port;
        const headers = { 'Content-Type': 'application/json', 'X-RisuStand-Token': token };

        const pcDb = {
            char: { chaId: 'cha-hanbom-1', name: '한봄이', chatPage: 0, chats: [] },
            chat: { id: 'chat-l2-1', name: '한봄이 방', message: JSON.parse(JSON.stringify(pcMessages)) },
            rpcCalls: [],
            setChatCalls: 0,
        };
        pcDb.char.chats = [pcDb.chat];

        let stopRpc = false;
        const handleRpcCalls = async (calls) => {
            if (!Array.isArray(calls) || !calls.length) return;
            const results = [];
            for (const c of calls) {
                pcDb.rpcCalls.push(c.op);
                if (c.op === 'db.getChat') {
                    results.push({ id: c.id, ok: true, value: JSON.parse(JSON.stringify(pcDb.chat)) });
                } else if (c.op === 'db.setChat') {
                    pcDb.setChatCalls += 1;
                    pcDb.chat = JSON.parse(JSON.stringify(c.args[2]));
                    pcDb.char.chats[0] = pcDb.chat;
                    results.push({ id: c.id, ok: true, value: { ok: true, pcActive: false, persistedToDisk: false, chaId: 'cha-hanbom-1', messageCount: pcDb.chat.message.length, turnCount: 2 } });
                } else if (c.op === 'db.getPlugins' || c.op === 'db.listPluginsMeta') {
                    results.push({ id: c.id, ok: true, value: [] });
                } else {
                    results.push({ id: c.id, ok: true, value: null });
                }
            }
            await requestHttp(port, { method: 'POST', path: '/api/pc/rpc-result', headers, body: JSON.stringify({ results }) });
        };

        const rpcLoop = (async () => {
            while (!stopRpc) {
                try {
                    const wRes = await requestHttp(port, { method: 'POST', path: '/api/pc/rpc-wait', headers, body: JSON.stringify({ timeoutMs: 1500 }) });
                    if (wRes.status !== 200) break;
                    const data = JSON.parse(wRes.body || '{}');
                    if (Array.isArray(data.calls) && data.calls.length) {
                        await handleRpcCalls(data.calls);
                    }
                } catch (_) {
                    if (stopRpc) break;
                }
            }
        })();

        const sendPoll = async ({ pcActive = false, walProtected = true, walFailed = false } = {}) => {
            const pollMsgs = pcDb.chat.message.map((msg, idx) => ({
                index: idx, role: msg.role, chatId: msg.chatId, text: msg.data, html: msg.data, raw: msg.data, images: [], swipeCount: 1, swipeIndex: 0,
            }));
            const unpersistedChars = !pcActive && (walProtected || walFailed) ? [{
                charIndex: 0, chaId: 'cha-hanbom-1', charName: '한봄이', chatIndex: 0, chatId: 'chat-l2-1', chatName: '한봄이 방',
                messageCount: pcDb.chat.message.length, turnCount: 1, walProtected, walFailed, updatedAt: Date.now(),
            }] : [];
            const pRes = await requestHttp(port, {
                method: 'POST',
                path: '/api/pc/poll',
                headers,
                body: JSON.stringify({
                    bridgeVersion: '2.0.0',
                    pluginVersion: '1.2.3',
                    generating: false,
                    pcCharIndex: pcActive ? 0 : -1,
                    pcCharId: pcActive ? 'cha-hanbom-1' : '',
                    unpersistedChars,
                    catalog: {
                        pcActiveCharIndex: pcActive ? 0 : -1,
                        pcActiveChatIndex: pcActive ? 0 : -1,
                        characters: [{
                            index: 0, chaId: 'cha-hanbom-1', name: '한봄이', isPcActive: pcActive,
                            chats: [{ index: 0, id: 'chat-l2-1', name: '한봄이 방', msgCount: pcDb.chat.message.length, turnCount: relay.computeUATurnStats(pcDb.chat.message).completedTurns }],
                        }],
                        modules: [], personas: [],
                    },
                    snapshot: {
                        charName: '한봄이', charIndex: 0, chatIndex: 0, chatUuid: 'chat-l2-1', chatName: '한봄이 방', isPcActive: pcActive,
                        totalMessages: pollMsgs.length, totalTurns: relay.computeUATurnStats(pcDb.chat.message).completedTurns,
                        messages: pollMsgs, charContext: { charId: 'cha-hanbom-1', name: '한봄이', desc: '', globalLore: [] },
                    },
                }),
            });
            const pJson = JSON.parse(pRes.body || '{}');
            if (Array.isArray(pJson.rpcCalls) && pJson.rpcCalls.length) {
                void handleRpcCalls(pJson.rpcCalls).catch(() => {});
            }
        };

        const close = async () => {
            stopRpc = true;
            if (typeof server.closeAllConnections === 'function') server.closeAllConnections();
            await new Promise((r) => server.close(r));
            await rpcLoop.catch(() => {});
        };

        return { port, headers, pcDb, sendPoll, close };
    };

    try {
        // 2) Layer-2 Auto-Replay succeeds when pcPersisted === false, pcCharIndex === -1, strict prefix
        const envAuto = await bootRelayWithJournal(false, fullChatObj.message.slice(0, 2));
        try {
            await new Promise((r) => setTimeout(r, 40)); // let rpc-wait connect
            await envAuto.sendPoll({ pcActive: false });
            for (let i = 0; i < 60 && envAuto.pcDb.setChatCalls === 0; i += 1) {
                await new Promise((r) => setTimeout(r, 25));
            }
            assert.equal(envAuto.pcDb.setChatCalls, 1, 'Layer-2 must auto-replay db.setChat once without manual /restore');
            assert.equal(envAuto.pcDb.chat.message.length, 4);
            assert.equal(envAuto.pcDb.chat.message[3].data, 'A2');

            const st = JSON.parse((await requestHttp(envAuto.port, { path: '/api/state', headers: envAuto.headers })).body);
            assert.equal(st.chatPersistence.rollbacks.length, 0);
            assert.ok(st.chatPersistence.lastAutoSynced);
            assert.equal(st.chatPersistence.lastAutoSynced.restoredMessages, 2);

            // 3) Check Web UI compiles and suppresses nagging banner for normal WAL-protected unpersisted chats
            const html = (await requestHttp(envAuto.port, { path: '/' })).body;
            const scriptMatch = html.match(/<script>([\s\S]*?)<\/script>/);
            assert.ok(scriptMatch);
            new vm.Script(scriptMatch[1], { filename: 'webapp-persistence-clean-ui.js' });

            const fnMatch = scriptMatch[1].match(/function renderChatPersistenceUI\(st\) \{[\s\S]*?\n  \}/);
            assert.ok(fnMatch, 'renderChatPersistenceUI should be present in served HTML');

            const makeEl = (id) => ({
                id,
                style: { display: '', color: '' },
                innerHTML: '',
                textContent: '',
                classes: new Set(),
                classList: { toggle: (c, on) => (on ? makeEl._c : null) },
                querySelectorAll: () => [],
            });
            const bannerEl = { style: { display: 'none' }, innerHTML: '', classList: { _s: new Set(), toggle(c, on) { if (on) this._s.add(c); else this._s.delete(c); }, remove(c) { this._s.delete(c); } }, querySelectorAll: () => [] };
            const badgeEl = { style: { color: '' }, textContent: '' };
            const bodyEl = { innerHTML: '', querySelectorAll: () => [] };
            const uiCtx = {
                lastChatPersistenceSig: '',
                unpersistedBannerSnoozeSig: '',
                lastState: null,
                esc: (s) => String(s ?? ''),
                wireChatPersistenceButtons: () => {},
                document: {
                    getElementById: (id) => (id === 'chatSyncBanner' ? bannerEl : id === 'chatPersistBadge' ? badgeEl : id === 'chatPersistBody' ? bodyEl : makeEl(id)),
                },
            };
            vm.runInNewContext(`${fnMatch[0]}\n`, uiCtx);

            // Normal WAL-protected unpersisted -> top banner stays hidden, card shows "자동 보호 중"
            uiCtx.renderChatPersistenceUI({
                snapshot: { charIndex: 0, charContext: { charId: 'cha-hanbom-1' } },
                chatPersistence: {
                    rollbacks: [],
                    arayaRecoverable: [],
                    lastAutoSynced: null,
                    unpersisted: [{ charName: '한봄이', chaId: 'cha-hanbom-1', chatName: '한봄이 방', messageCount: 4, turnCount: 2, walProtected: true, walFailed: false }],
                },
            });
            assert.equal(bannerEl.style.display, 'none', 'Top banner must stay hidden for normal WAL-protected remote chats');
            assert.equal(badgeEl.textContent, '자동 보호 중 1봇');
            assert.ok(bodyEl.innerHTML.includes('자동 영구 동기화 보호 중'));

            // walFailed: true -> surfaces amber warning banner
            uiCtx.renderChatPersistenceUI({
                snapshot: { charIndex: 0, charContext: { charId: 'cha-hanbom-1' } },
                chatPersistence: {
                    rollbacks: [],
                    arayaRecoverable: [],
                    lastAutoSynced: null,
                    unpersisted: [{ charName: '한봄이', chaId: 'cha-hanbom-1', chatName: '한봄이 방', messageCount: 4, turnCount: 2, walProtected: false, walFailed: true }],
                },
            });
            assert.equal(bannerEl.style.display, 'flex', 'Warning banner should appear only when walFailed === true');
            assert.equal(badgeEl.textContent, '저장 오류 1봇');
        } finally {
            await envAuto.close();
        }

        // 4a) Safety Guard: pcPersisted === true must NOT auto-replay
        const envPersisted = await bootRelayWithJournal(true, fullChatObj.message.slice(0, 2));
        try {
            await new Promise((r) => setTimeout(r, 40));
            await envPersisted.sendPoll({ pcActive: false, walProtected: false });
            await new Promise((r) => setTimeout(r, 100));
            assert.equal(envPersisted.pcDb.setChatCalls, 0, 'Must NOT auto-replay when entry.pcPersisted === true');
            const stP = JSON.parse((await requestHttp(envPersisted.port, { path: '/api/state', headers: envPersisted.headers })).body);
            assert.equal(stP.chatPersistence.rollbacks.length, 1);
        } finally {
            await envPersisted.close();
        }

        // 4b) Safety Guard: pcActive === true (user actively viewing bot on PC) must NOT auto-replay
        const envActive = await bootRelayWithJournal(false, fullChatObj.message.slice(0, 2));
        try {
            await new Promise((r) => setTimeout(r, 40));
            await envActive.sendPoll({ pcActive: true });
            await new Promise((r) => setTimeout(r, 100));
            assert.equal(envActive.pcDb.setChatCalls, 0, 'Must NOT auto-replay while bot is active on PC');
            const stA = JSON.parse((await requestHttp(envActive.port, { path: '/api/state', headers: envActive.headers })).body);
            assert.equal(stA.chatPersistence.rollbacks.length, 1);
        } finally {
            await envActive.close();
        }

        // 4c) Safety Guard: Diverged PC history must NOT auto-replay
        const envDiverged = await bootRelayWithJournal(false, [
            { role: 'user', data: 'U1_DIFFERENT_ON_PC', chatId: 'u1' },
            { role: 'char', data: 'A1', chatId: 'a1' },
        ]);
        try {
            await new Promise((r) => setTimeout(r, 40));
            await envDiverged.sendPoll({ pcActive: false });
            await new Promise((r) => setTimeout(r, 100));
            assert.equal(envDiverged.pcDb.setChatCalls, 0, 'Must NOT auto-replay when PC chat diverged from journal prefix');
            assert.equal(envDiverged.pcDb.chat.message[0].data, 'U1_DIFFERENT_ON_PC');
            const stD = JSON.parse((await requestHttp(envDiverged.port, { path: '/api/state', headers: envDiverged.headers })).body);
            assert.equal(stD.chatPersistence.rollbacks.length, 1);
        } finally {
            await envDiverged.close();
        }
    } finally {
        try { fs.rmSync(tmpDirPath, { recursive: true, force: true }); } catch (_) {}
    }
});

test('two_pass Pass 1 prioritizes character lore, lorebook, ARAYA memory, and latest continuity snapshot without 14k truncation, and Pass 2 enforces canon override', () => {
    const hugePresetRuleA = `[PRESET RULE A]\n${'R'.repeat(8500)}`;
    const hugePresetRuleB = `[PRESET RULE B]\n${'Q'.repeat(8500)}`;
    const personaBlock = `[USER PERSONA — 푸딩]\n${'P'.repeat(2500)}\nPERSONA_TAIL_MARKER`;
    const charLoreTail = 'KEY_RELATIONSHIP_NEIGHBOR_704_703';
    const charLoreBlock = `[CHARACTER LORE — 한봄이]\n[Character Description]\n${'C'.repeat(8200)}\n${charLoreTail}`;
    const staticLoreTail = 'ROOM_704_ASSET_LIST_END';
    const staticLoreBlock = `[Static World Lorebook]\n[Room 704 & Officetel]\n${'L'.repeat(7200)}\n${staticLoreTail}`;
    const arayaBlock = [
        '<ARAYA_MEMORY>',
        '[ACTIVE SCENE]',
        'LOC: 카페 | NEIGHBOR_FACT: 703호/704호 이웃',
        '</ARAYA_MEMORY>',
        '',
        '[ARAYA_PACKET_GUIDE]',
        '<!-- ARAYA_PKT',
        'S: packet guide should be stripped',
        '-->',
        '[/ARAYA_PACKET_GUIDE]',
    ].join('\n');

    // 1) Preceding rules + persona exceed 14,000 chars, yet full char lore, static lorebook, and ARAYA memory survive
    const pass1Msgs = relay.buildTwoPassDraftMessages({
        builtMessages: [
            { role: 'system', content: hugePresetRuleA },
            { role: 'system', content: hugePresetRuleB },
            { role: 'system', content: personaBlock },
            { role: 'system', content: charLoreBlock },
            { role: 'system', content: staticLoreBlock },
            { role: 'system', content: arayaBlock },
        ],
        historyMessages: [
            {
                role: 'assistant',
                raw: '이전 턴 본문\n<statusdata>\n📖 Leave HUD · 1일차\n• 관계: OLD_STATUS_SNAPSHOT\n</statusdata>',
            },
            { role: 'user', raw: '다음 행동' },
            {
                role: 'assistant',
                raw: '직전 턴 본문\n<statusdata>\n📖 Leave HUD · 2일차 15:12\n• 관계: 한봄이·푸딩 — 이웃 704/703\n</statusdata>',
            },
        ],
        terminalTail: '직전 턴 본문',
        userText: '"집에서 같이 게임하자."',
        charName: '한봄이',
        personaName: '푸딩',
        isRpMode: false,
    });

    const pass1Sys = pass1Msgs[0].content;
    assert.ok(pass1Sys.includes('CANON & LORE FIDELITY'), 'Pass 1 header must include CANON & LORE FIDELITY');
    assert.ok(pass1Sys.includes('PERSONA_TAIL_MARKER'), 'Pass 1 must keep full persona past 14k total');
    assert.ok(pass1Sys.includes(charLoreTail), 'Pass 1 must keep full CHARACTER LORE past 6k and 14k');
    assert.ok(pass1Sys.includes(staticLoreTail), 'Pass 1 must keep full Static World Lorebook past 6k and 14k');
    assert.ok(pass1Sys.includes('<ARAYA_MEMORY>') && pass1Sys.includes('NEIGHBOR_FACT: 703호/704호 이웃'), 'Pass 1 must keep ARAYA_MEMORY');
    assert.ok(!pass1Sys.includes('[ARAYA_PACKET_GUIDE]') && !pass1Sys.includes('ARAYA_PKT'), 'Pass 1 must strip ARAYA_PACKET_GUIDE');

    // 3) Latest <statusdata> extracted into read-only snapshot without raw <statusdata> tags, older ones stripped from chat
    const snapHeader = '[LATEST CONTINUITY SNAPSHOT (READ-ONLY — DO NOT EMIT <statusdata> IN PASS 1)]';
    const snapIdx = pass1Sys.indexOf(snapHeader);
    assert.ok(snapIdx >= 0, 'Pass 1 must include latest continuity snapshot header');
    const snapBody = pass1Sys.slice(snapIdx + snapHeader.length);
    assert.ok(snapBody.includes('이웃 704/703'), 'Latest statusdata snapshot must be included');
    assert.ok(!pass1Sys.includes('OLD_STATUS_SNAPSHOT'), 'Only the most recent statusdata should be injected');
    assert.ok(!/<\/?statusdata>/i.test(snapBody), 'Extracted continuity snapshot body must not contain raw <statusdata> tags');
    for (const m of pass1Msgs.slice(1)) {
        assert.ok(!/<\/?statusdata>/i.test(m.content), 'Chat messages in Pass 1 must still strip <statusdata>');
        assert.ok(!m.content.includes('OLD_STATUS_SNAPSHOT'), 'Older statusdata must be stripped from assistant history');
    }

    // 2) When total system text exceeds 60,000 chars due to huge Tier 3 boilerplate, Tier 1 & Tier 2 survive ahead of Tier 3
    const hugeTier3Msgs = Array.from({ length: 12 }, (_, idx) => ({
        role: 'system',
        content: `[TIER3 BOILERPLATE #${idx}]\n${'X'.repeat(5800)}`,
    }));
    const budgetedMsgs = relay.buildTwoPassDraftMessages({
        builtMessages: [
            ...hugeTier3Msgs,
            { role: 'system', content: personaBlock },
            { role: 'system', content: charLoreBlock },
            { role: 'system', content: staticLoreBlock },
            { role: 'system', content: arayaBlock },
        ],
        historyMessages: [],
        userText: '계속',
        charName: '한봄이',
        personaName: '푸딩',
    });
    const budgetedSys = budgetedMsgs[0].content;
    assert.ok(budgetedSys.includes('PERSONA_TAIL_MARKER'), 'Tier 1 persona must survive 60k budget overflow');
    assert.ok(budgetedSys.includes(charLoreTail), 'Tier 1 character lore must survive 60k budget overflow');
    assert.ok(budgetedSys.includes(staticLoreTail), 'Tier 2 lorebook must survive 60k budget overflow');
    assert.ok(budgetedSys.includes('NEIGHBOR_FACT: 703호/704호 이웃'), 'Tier 1 ARAYA memory must survive 60k budget overflow');
    assert.ok(!budgetedSys.includes('[TIER3 BOILERPLATE #11]'), 'Overflowing Tier 3 boilerplate should be trimmed/dropped first');

    // 4) appendTwoPassPolishDirective emits CANON & CONTINUITY OVERRIDE
    const polished = relay.appendTwoPassPolishDirective(
        [{ role: 'system', content: 'BASE' }],
        { draftText: '초안 본문', terminalTail: '이전 끝', audit: { ok: true, issues: [] } }
    );
    const pass2Dir = polished[polished.length - 1].content;
    assert.ok(pass2Dir.includes('CANON & CONTINUITY OVERRIDE:'), 'Pass 2 directive must include CANON & CONTINUITY OVERRIDE');
    assert.ok(pass2Dir.includes('preserve valid forward plot progress'), 'Pass 2 directive must qualify plot preservation with valid');

    // 5) Real Leave preset with all AIDEs + Bianca + ARAYA keeps all AIDEs intact in Pass 1 while stripping footer locks
    const realLeave = relay.loadBundledLeavePreset();
    const realBuilt = relay.buildDirectPromptMessages({
        preset: realLeave,
        snap: {
            charName: '세연세아',
            charContext: {
                name: '세연세아',
                desc: 'Character sheet.',
                userName: '푸딩',
                userPersona: 'User persona.',
            },
        },
        historyMessages: [{ index: 0, role: 'user', raw: '안녕' }, { index: 1, role: 'char', raw: '안녕.' }],
        userText: '계속',
        remoteToggleValues: {
            toggle_memory_backend: '3',
            toggle_aide_core_continuity: '1',
            toggle_aide_prose_polish: '1',
            toggle_sub_knowledge_boundary: '1',
            toggle_sub_dialogue: '1',
            toggle_sub_body_state: '1',
            toggle_sub_body_repro: '1',
            toggle_sub_relationship_sim: '1',
            toggle_sub_world_dynamics: '1',
            toggle_sub_forced_bond: '1',
            toggle_sub_intimacy: '1',
            toggle_nsfw_mode: '2',
            toggle_bianca_inject: '2',
            toggle_bianca_love_frame: '2',
        },
    });
    const realPass1 = relay.buildTwoPassDraftMessages({
        builtMessages: realBuilt,
        historyMessages: [{ index: 0, role: 'user', raw: '안녕' }, { index: 1, role: 'char', raw: '안녕.' }],
        userText: '계속',
        charName: '세연세아',
        personaName: '푸딩',
        isRpMode: false,
    });
    const realPass1Sys = realPass1[0].content;
    for (const expectedMarker of [
        '[LEAVE ENGINE — OUTPUT CONTRACT',
        'KOREAN NUMERAL-COUNTER USAGE',
        '[LEAVE CORE AIDE',
        '[SUB-AIDE: Knowledge Boundary]',
        '[SUB-AIDE: Dialogue & Speechcraft]',
        '[SUB-AIDE: Status (Physical & Sleep)]',
        '[SUB-AIDE: Intimacy Staging]',
        '[SUB-AIDE: Relationship Simulator]',
        '[SUB-AIDE: World Dynamics',
        'ARAYA Standalone Long-Term Memory',
        '[SUB-AIDE: Forced Bond',
        '[LEAVE AIDE — PROSE POLISH',
        '[LEAVE BIANCA LOVE FRAME',
        'BIANCA WORKSPACE PERSONA',
    ]) {
        assert.ok(realPass1Sys.includes(expectedMarker), `Pass 1 must preserve ${expectedMarker}`);
    }
    assert.ok(!realPass1Sys.includes('[LEAVE FINAL EXECUTION CHECK'), 'Pass 1 must strip trailing execution check');
    assert.ok(!realPass1Sys.includes('STATE HUD CARD:'), 'Pass 1 must strip footer STATE HUD CARD directive');

    // 6) Unclosed truncated <statusdata> is stripped from recent chat history yet recovered into continuity snapshot
    const unclosedPass1 = relay.buildTwoPassDraftMessages({
        builtMessages: [{ role: 'system', content: '[CHARACTER LORE]\nDesc' }],
        historyMessages: [
            { role: 'user', raw: '계속' },
            { role: 'assistant', raw: '이전 본문\n\n<statusdata>\n📖 Leave HUD · 21:00\n• 현장: 세희 | UNCLOSED_SNAP_MARKER' },
        ],
        userText: '다음',
        charName: '세연세아',
        personaName: '푸딩',
    });
    assert.ok(unclosedPass1[0].content.includes('UNCLOSED_SNAP_MARKER'), 'Unclosed <statusdata> should be extracted into LATEST CONTINUITY SNAPSHOT');
    for (const m of unclosedPass1.slice(1)) {
        assert.ok(!m.content.includes('UNCLOSED_SNAP_MARKER') && !/<statusdata>/i.test(m.content), 'Unclosed <statusdata> must be stripped from recent chat turns in Pass 1');
    }

    // 7) Two-Pass is preset-agnostic: custom non-Leave preset & Leave with HUD=OFF do not force <statusdata>
    const customOnlyBuilt = [{ role: 'system', content: 'Custom literary novel engine.' }];
    assert.equal(relay.hasActiveStatusDataContract(customOnlyBuilt), false);
    const customPass1 = relay.buildTwoPassDraftMessages({
        builtMessages: customOnlyBuilt,
        historyMessages: [{ role: 'user', raw: '안녕' }],
        userText: '계속',
        charName: 'Alice',
        personaName: 'Bob',
        isRpMode: null,
    });
    assert.ok(customPass1[0].content.includes('WRITING MODE & AGENCY:'), 'Neutral isRpMode=null must defer to active preset rules');
    assert.ok(!customPass1[0].content.includes('<statusdata>'), 'Pass 1 must not hardcode <statusdata> for non-Leave presets');
    const customPass2 = relay.appendTwoPassPolishDirective(customOnlyBuilt, {
        draftText: '초안',
        terminalTail: '',
        audit: { ok: true, issues: [] },
        isKoreanOutput: false,
    });
    const customPass2Text = customPass2[customPass2.length - 1].content;
    assert.ok(!customPass2Text.includes('Prose -> <statusdata> ->'), 'Pass 2 must not force <statusdata> order on custom presets');
    assert.ok(customPass2Text.includes('do NOT invent an unrequested <statusdata> block'));
    assert.ok(!customPass2Text.includes('십일 층'), 'English Pass 2 must omit Korean numeral reminder');

    const leaveHudOffBuilt = relay.buildDirectPromptMessages({
        preset: realLeave,
        snap: { charName: 'Char', charContext: { name: 'Char', desc: 'Desc', userName: 'User', userPersona: 'Persona' } },
        historyMessages: [{ index: 0, role: 'user', raw: 'hi' }],
        userText: 'go',
        remoteToggleValues: { toggle_state_tracker: '1' },
    });
    assert.equal(relay.hasActiveStatusDataContract(leaveHudOffBuilt), false, 'Leave with HUD=OFF must have hasActiveStatusDataContract=false');
    const leaveHudOffPass2 = relay.appendTwoPassPolishDirective(leaveHudOffBuilt, { draftText: '초안', audit: { ok: true, issues: [] } });
    assert.ok(!leaveHudOffPass2[leaveHudOffPass2.length - 1].content.includes('Prose -> <statusdata> ->'));

    assert.equal(relay.hasActiveStatusDataContract(realBuilt), true, 'Default Leave with HUD=ON must have hasActiveStatusDataContract=true');
    const leaveHudOnPass2 = relay.appendTwoPassPolishDirective(realBuilt, { draftText: '초안', audit: { ok: true, issues: [] } });
    assert.ok(leaveHudOnPass2[leaveHudOnPass2.length - 1].content.includes('Prose -> <statusdata> -> Card Status Line -> External Memory Packet'));
});

test('empty input sends the continuation line, and reply requests can be cancelled (direct router + queued native)', async () => {
    const CONTINUE_TEXT = '직전 상황을 이어서 묘사하세요.';
    const captured = [];
    const pendingTimers = [];
    const upstream = http.createServer((req, res) => {
        const chunks = [];
        req.on('data', (c) => chunks.push(c));
        req.on('end', () => {
            const body = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}');
            captured.push(body);
            const lastUser = [...(body.messages || [])].reverse().find((m) => m && m.role === 'user');
            const reply = () => {
                if (res.writableEnded || res.destroyed) return;
                res.writeHead(200, { 'Content-Type': 'application/json; charset=utf-8' });
                res.end(JSON.stringify({
                    id: 'cancel-test',
                    model: body.model || 'mock-model',
                    choices: [{ index: 0, message: { role: 'assistant', content: 'Continued scene.' }, finish_reason: 'stop' }],
                }));
            };
            if (lastUser && String(lastUser.content || '').includes('SLOW')) pendingTimers.push(setTimeout(reply, 3000));
            else reply();
        });
    });
    await new Promise((r) => upstream.listen(0, '127.0.0.1', r));
    const upstreamPort = upstream.address().port;

    const tok = 'cancel-test-token';
    const server = relay.createRelayServer({
        token: tok,
        configOverride: {
            activeProfileId: 'mock-c',
            directPresetId: 'off',
            remoteDirectOnly: false,
            remoteToggleValues: {},
            presetToggles: [],
            profiles: [{
                id: 'mock-c',
                name: 'MockCancel',
                providerType: 'openai_compat',
                baseUrl: `http://127.0.0.1:${upstreamPort}/v1/chat/completions`,
                apiKey: 'mock-key',
                model: 'mock-model',
                temperature: '',
                maxTokens: '',
                overrideMode: 'off',
                systemOverride: '',
            }],
            translator: { useActiveProfile: true, autoTranslateOutput: false, autoTranslateInput: false },
        },
    });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    const hdrs = { 'X-RisuStand-Token': tok, 'Content-Type': 'application/json' };
    const pcPoll = async (isPcActive, messages = [{ index: 0, role: 'char', raw: 'Welcome.' }]) => JSON.parse((await requestHttp(port, {
        method: 'POST',
        path: '/api/pc/poll',
        headers: hdrs,
        body: JSON.stringify({
            bridgeVersion: '2.0.0',
            generating: false,
            supportsBatchCommands: true,
            catalog: { characters: [{ index: 0, name: 'TestChar', chats: [{ index: 0, id: 'c0', name: 'Chat 1', msgCount: messages.length }] }] },
            snapshot: {
                charIndex: 0,
                chatIndex: 0,
                charName: 'TestChar',
                chatName: 'Chat 1',
                isPcActive,
                chatVariables: {},
                charContext: { name: 'TestChar', desc: '' },
                totalMessages: messages.length,
                messages,
            },
        }),
    })).body);
    const getState = async () => JSON.parse((await requestHttp(port, { path: '/api/state', headers: hdrs })).body);
    const waitIdle = async () => {
        for (let i = 0; i < 100; i += 1) {
            if (!(await getState()).directGenerating) return;
            await new Promise((r) => setTimeout(r, 30));
        }
        throw new Error('direct generation did not finish');
    };
    const post = (p, body) => requestHttp(port, { method: 'POST', path: p, headers: hdrs, body: JSON.stringify(body) });

    try {
        // Web app carries the same continuation text as the relay fallback and detects trailing user turns
        const page = await requestHttp(port, { path: '/' });
        assert.ok(page.body.includes(`const EMPTY_CONTINUE_TEXT = ${JSON.stringify(CONTINUE_TEXT)};`));
        assert.ok(page.body.includes('isSnapshotEndingWithUser'));

        await pcPoll(false);

        // 1) Empty input when ending on char -> model gets a real trailing user turn with the continuation line, and it is persisted
        const sendRes = await post('/api/chat/send', { charIndex: 0, chatIndex: 0, text: '' });
        assert.equal(sendRes.status, 200);
        const sendJson1 = JSON.parse(sendRes.body);
        assert.equal(sendJson1.sentText, CONTINUE_TEXT);
        assert.equal(sendJson1.reusedLastUser, false);
        await waitIdle();
        assert.equal(captured.length, 1);
        const sentMsgs = captured[0].messages;
        assert.equal(sentMsgs[sentMsgs.length - 1].role, 'user');
        assert.equal(sentMsgs[sentMsgs.length - 1].content, CONTINUE_TEXT);
        const poll1 = await pcPoll(false);
        const append1 = (poll1.commands || []).find((c) => c.type === 'append_messages');
        assert.ok(append1, 'continuation turn should be queued for the PC');
        assert.equal(append1.payload.messages[0].role, 'user');
        assert.equal(append1.payload.messages[0].data, CONTINUE_TEXT);

        // 1b) Empty input when already ending on a user turn -> reuse that trailing user message without appending a continuation line
        await pcPoll(false, [
            { index: 0, role: 'char', raw: 'Welcome.' },
            { index: 1, role: 'user', raw: 'Existing user turn.' },
        ]);
        const reuseSendRes = await post('/api/chat/send', { charIndex: 0, chatIndex: 0, text: '' });
        assert.equal(reuseSendRes.status, 200);
        const reuseSendJson = JSON.parse(reuseSendRes.body);
        assert.equal(reuseSendJson.sentText, '');
        assert.equal(reuseSendJson.reusedLastUser, true);
        await waitIdle();
        assert.equal(captured.length, 2);
        const reuseMsgs = captured[1].messages;
        assert.equal(reuseMsgs[reuseMsgs.length - 1].role, 'user');
        assert.equal(reuseMsgs[reuseMsgs.length - 1].content, 'Existing user turn.');
        assert.ok(!reuseMsgs.some((m) => String(m.content || '').includes(CONTINUE_TEXT)), 'reused user turn must not inject continuation text');
        const pollReuse = await pcPoll(false, [
            { index: 0, role: 'char', raw: 'Welcome.' },
            { index: 1, role: 'user', raw: 'Existing user turn.' },
        ]);
        const appendReuse = (pollReuse.commands || []).find((c) => c.type === 'append_messages');
        assert.ok(appendReuse, 'assistant reply should be queued');
        assert.equal(appendReuse.payload.messages.length, 1, 'must only append the assistant reply, not a duplicate user turn');
        assert.equal(appendReuse.payload.messages[0].role, 'char');
        assert.equal(appendReuse.payload.messages[0].data, 'Continued scene.');

        // Reset snapshot to ending on char for the cancel sub-tests below
        await pcPoll(false);

        // 2) Nothing to cancel
        assert.equal((await post('/api/chat/cancel', {})).status, 409);

        // 3) Cancel an in-flight direct-router request: no reply is persisted and no error is surfaced
        assert.equal((await post('/api/chat/send', { charIndex: 0, chatIndex: 0, text: 'SLOW please' })).status, 200);
        for (let i = 0; i < 100 && captured.length < 3; i += 1) await new Promise((r) => setTimeout(r, 20));
        assert.equal(captured.length, 3, 'slow request should reach the model before cancelling');
        const cancelRes = await post('/api/chat/cancel', {});
        assert.equal(cancelRes.status, 200);
        const cancelJson = JSON.parse(cancelRes.body);
        assert.equal(cancelJson.cancelled, true);
        assert.equal(cancelJson.kind, 'chat');
        const stAfter = await getState();
        assert.equal(stAfter.directGenerating, false);
        assert.equal(stAfter.lastDirectError, null);
        assert.equal(stAfter.lastDirectRun.outcome, 'cancelled');
        const poll2 = await pcPoll(false);
        assert.equal((poll2.commands || []).some((c) => c.type === 'append_messages'), false, 'cancelled turn must not be persisted');

        // 4) PC-active native request still in the queue -> dropped
        await pcPoll(true);
        assert.equal(JSON.parse((await post('/api/chat/send', { charIndex: 0, chatIndex: 0, text: 'native hi' })).body).mode, 'native_risu');
        const nCancel = await post('/api/chat/cancel', {});
        assert.equal(nCancel.status, 200);
        const nJson = JSON.parse(nCancel.body);
        assert.deepEqual({ mode: nJson.mode, kind: nJson.kind, cancelled: nJson.cancelled }, { mode: 'native_risu', kind: 'chat', cancelled: true });
        const poll3 = await pcPoll(true);
        assert.equal((poll3.commands || []).some((c) => c.type === 'send_chat'), false, 'cancelled native request must not reach the PC');

        // 5) Once the PC picked it up, it can no longer be cancelled remotely
        await post('/api/chat/send', { charIndex: 0, chatIndex: 0, text: 'native again' });
        const poll4 = await pcPoll(true);
        assert.ok((poll4.commands || []).some((c) => c.type === 'send_chat'));
        const lateCancel = await post('/api/chat/cancel', {});
        assert.equal(lateCancel.status, 409);
        assert.match(JSON.parse(lateCancel.body).error, /PC RisuAI/);
    } finally {
        pendingTimers.forEach((t) => clearTimeout(t));
        if (typeof server.closeAllConnections === 'function') server.closeAllConnections();
        if (typeof upstream.closeAllConnections === 'function') upstream.closeAllConnections();
        await new Promise((r) => server.close(r));
        await new Promise((r) => upstream.close(r));
    }
});

test('asset-fit-original defaults cropped bot assets to top/face framing without affecting #botBgHost', async () => {
    const server = relay.createRelayServer({ token: 'asset-orig-top-token' });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        const res = await requestHttp(port, { path: '/' });
        assert.equal(res.status, 200);
        const html = res.body;

        // 1) CSS includes #tab-chat scoped top-alignment rules and updates .image-container baseline
        assert.ok(html.includes('.rs-bot-html .image-container { max-width:100% !important; min-height:200px; background-size:cover; background-position:center top;'));
        assert.ok(html.includes('html body.asset-fit-original #tab-chat .rs-bot-html .image-container'));
        assert.ok(html.includes('html body.asset-fit-original #tab-chat .rs-bot-html [data-rs-asset-orig-bg="1"]'));
        assert.ok(html.includes('background-position:center top !important;'));
        assert.ok(html.includes('html body.asset-fit-original #tab-chat .rs-bot-html img[data-rs-asset-orig-img="1"]'));
        assert.ok(html.includes('object-position:center top !important;'));
        assert.ok(html.includes('html body.asset-fit-original #tab-chat .rs-bot-html [data-rs-asset-orig-box="1"]'));
        assert.ok(html.includes('align-items:flex-start !important;'));
        assert.ok(html.includes('html body.asset-fit-original #tab-chat .rs-bot-html img[data-rs-asset-orig-realign="1"]'));
        assert.ok(!/html body\.asset-fit-original[^\{]*#botBgHost/.test(html), 'Original framing rules must stay scoped inside #tab-chat and not override #botBgHost');

        // 2) Inline script toggles asset-fit-original, marks data-rs-asset-orig-* attributes, and compiles cleanly
        const scriptMatch = html.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        const script = scriptMatch[1];
        assert.ok(script.includes("document.body.classList.toggle('asset-fit-original', uiPref.assetFit === 'original');"));
        assert.ok(script.includes('data-rs-asset-orig-img'));
        assert.ok(script.includes('data-rs-asset-orig-box'));
        assert.ok(script.includes('data-rs-asset-orig-colbox'));
        assert.ok(script.includes('data-rs-asset-orig-realign'));
        assert.ok(script.includes('data-rs-asset-orig-bg'));
        // 3) Compact mode exposes a persisted size control driven by --rs-fit-scale (hidden in original mode)
        assert.ok(html.includes('id="afScaleRow"') && html.includes('id="afScaleDec"') && html.includes('id="afScaleInc"') && html.includes('id="afScaleReset"'));
        assert.ok(html.includes('max-width:min(calc(320px * var(--rs-fit-scale, 1)), 100%) !important;'));
        assert.ok(html.includes('max-height:calc(280px * var(--rs-fit-scale, 1)) !important;'));
        assert.ok(html.includes('calc(250px * var(--rs-fit-scale, 1)), calc(var(--book-col-h, 540px) - 96px)'), 'book mode still clamps scaled assets to the column height');
        assert.ok(script.includes("document.documentElement.style.setProperty('--rs-fit-scale', String(uiPref.assetFitScale));"));
        assert.ok(script.includes("afScaleRow.style.display = uiPref.assetFit === 'original' ? 'none' : 'flex';"));
        assert.ok(script.includes("localStorage.setItem('rs_asset_fit_scale', String(uiPref.assetFitScale));"));
        assert.ok(script.includes('Math.min(2, Math.max(0.5,'), 'scale is clamped to 50%–200%');
        new vm.Script(script, { filename: 'webapp-asset-fit-original.js' });
    } finally {
        if (typeof server.closeAllConnections === 'function') server.closeAllConnections();
        await new Promise((r) => server.close(r));
    }
});

test('OOC helpers, legacy turn filtering, Two-Pass safety, and cache-safe post-CachePoint-2 injection', () => {
    // 1) Pure helper checks
    assert.equal(relay.isOocAssistantMessage('<ooc>설명입니다.</ooc>'), true);
    assert.equal(relay.isOocAssistantMessage('<thinking>생각</thinking>\n<ooc>답변</ooc>'), true);
    assert.equal(relay.isOocAssistantMessage('<ooc>닫히지 않은 답변'), true);
    assert.equal(relay.isOocAssistantMessage('봄이가 창밖을 보았다.\n<ooc>참고</ooc>'), false);
    assert.equal(relay.isOocAssistantMessage('일반 서사 응답입니다.'), false);

    assert.equal(relay.extractOocInnerText('<Thoughts>x</Thoughts>\n<ooc>핵심 설정\n줄2</ooc>'), '핵심 설정\n줄2');
    assert.equal(relay.stripOocBlocksFromText('본문 앞.\n<ooc>보조 메모</ooc>\n본문 뒤.'), '본문 앞.\n본문 뒤.');

    // 2) filterOocTurnsFromHistory drops pure OOC pairs & strips inline <ooc> from mixed turns
    const mixedHistory = [
        { index: 0, role: 'user', raw: '카페로 들어간다.' },
        { index: 1, role: 'char', raw: '봄이가 커피를 내려놓았다.' },
        { index: 2, role: 'user', raw: '봄이 설정이 뭐였지? 원교인가?' },
        { index: 3, role: 'char', raw: '<ooc>네, 낮에는 왁싱, 밤에는 인콜 설정이에요.</ooc>' },
        { index: 4, role: 'user', raw: '계속 대화한다.' },
        { index: 5, role: 'char', raw: '봄이가 컵을 쥐었다.\n<ooc>인라인 OOC 제거 테스트</ooc>' },
    ];
    const filtered = relay.filterOocTurnsFromHistory(mixedHistory);
    assert.equal(filtered.length, 4);
    assert.deepEqual(filtered.map((m) => m.index), [0, 1, 4, 5]);
    assert.equal(filtered[3].raw, '봄이가 컵을 쥐었다.');

    // 3) extractLegacyOocTurns & extractTerminalSceneTail
    const legacyList = relay.extractLegacyOocTurns([
        { role: 'user', data: '카페 입장', chatId: 'u0' },
        { role: 'char', data: '봄이가 웃었다.', chatId: 'a0' },
        { role: 'user', data: '이 캐릭터 원래 설정 알려줘', chatId: 'u1', time: 1000 },
        { role: 'char', data: '<ooc>원래는 자립준비청년 설정입니다.</ooc>', chatId: 'a1', time: 2000 },
    ]);
    assert.equal(legacyList.length, 1);
    assert.equal(legacyList[0].userMsgIndex, 2);
    assert.equal(legacyList[0].assistantMsgIndex, 3);
    assert.equal(legacyList[0].userChatId, 'u1');
    assert.equal(legacyList[0].assistantChatId, 'a1');
    assert.equal(legacyList[0].question, '이 캐릭터 원래 설정 알려줘');
    assert.equal(legacyList[0].answer, '원래는 자립준비청년 설정입니다.');

    const tail = relay.extractTerminalSceneTail([
        { index: 0, role: 'char', raw: '네온 불빛 아래 봄이가 손을 내밀었다.' },
        { index: 1, role: 'user', raw: 'OOC 질문' },
        { index: 2, role: 'char', raw: '<ooc>이건 OOC 답변이라 장면 꼬리가 되면 안 됩니다.</ooc>' },
    ]);
    assert.equal(tail, '네온 불빛 아래 봄이가 손을 내밀었다.');

    // 4) formatSelectedOocContextBlock & formatRecentOocThreadBlock
    const ctxBlock = relay.formatSelectedOocContextBlock([
        { title: '방향성', question: '어떻게 갈까', answer: '말투는 유지한다.', includeInContext: true },
        { title: '비활성', question: '', answer: '무시', includeInContext: false },
    ]);
    assert.ok(ctxBlock.includes('[OOC DIRECTOR NOTES — ACTIVE USER-PINNED GUIDANCE]'));
    assert.ok(ctxBlock.includes('말투는 유지한다.'));
    assert.ok(!ctxBlock.includes('무시'));
    const threadBlock = relay.formatRecentOocThreadBlock([
        { question: 'Q1', answer: 'A1' },
    ], 6);
    assert.ok(threadBlock.includes('[RECENT OOC CONVERSATION — FOR OOC CONTINUITY ONLY]'));
    assert.ok(threadBlock.includes('User: Q1') && threadBlock.includes('OOC: A1'));

    // 5) buildDirectPromptMessages with Leave preset: strips legacy OOC from history & lorebook scan,
    //    and injects pinned OOC notes AFTER CachePoint 2 (prefix up to CachePoint 2 stays byte-identical)
    const leavePreset = relay.loadBundledLeavePreset();
    assert.ok(leavePreset, 'bundled Leave preset should load');
    const baseSnap = {
        charName: '한봄이',
        charContext: {
            name: '한봄이',
            personaName: '푸딩',
            note: '작가 노트 테스트',
            loreEntries: [
                {
                    uid: 'lore-secret-keyword',
                    comment: 'OOC 키워드 오작동 방지 테스트',
                    key: '원교트리거키워드',
                    alwaysActive: false,
                    insertorder: 100,
                    content: '이 로어북은 OOC 답변 속 단어로는 절대 켜지면 안 됩니다.',
                },
            ],
        },
    };
    const historyWithLegacyOoc = [
        { index: 0, role: 'user', raw: '벤치에 앉았다.' },
        { index: 1, role: 'char', raw: '봄이가 옆자리에 앉았다.' },
        { index: 2, role: 'user', raw: '혹시 원교트리거키워드 설정이야?' },
        { index: 3, role: 'char', raw: '<ooc>네, 원교트리거키워드 관련 설정이에요.</ooc>' },
    ];
    const msgsWithoutPinned = relay.buildDirectPromptMessages({
        preset: leavePreset,
        snap: baseSnap,
        historyMessages: historyWithLegacyOoc,
        userText: '말을 건넨다.',
        selectedOocEntries: [],
    });
    const msgsWithPinned = relay.buildDirectPromptMessages({
        preset: leavePreset,
        snap: baseSnap,
        historyMessages: historyWithLegacyOoc,
        userText: '말을 건넨다.',
        selectedOocEntries: [
            { id: 'e1', title: '순애 방향성', question: '어떻게 전개할까', answer: '말투는 유지하되 내적 애정이 새어 나오게 전개한다.', includeInContext: true },
            { id: 'e2', title: '꺼진 메모', question: '', answer: '반영되면 안 되는 메모', includeInContext: false },
        ],
    });

    const joinedOff = msgsWithoutPinned.map((m) => m.content).join('\n');
    const joinedOn = msgsWithPinned.map((m) => m.content).join('\n');
    assert.ok(!joinedOff.includes('원교트리거키워드'), 'legacy OOC Q&A must be removed from prompt history');
    assert.ok(!joinedOff.includes('이 로어북은 OOC 답변 속 단어로는'), 'legacy OOC text must not trigger lorebook entries');
    assert.ok(joinedOn.includes('[OOC DIRECTOR NOTES — ACTIVE USER-PINNED GUIDANCE]'));
    assert.ok(joinedOn.includes('말투는 유지하되 내적 애정이 새어 나오게 전개한다.'));
    assert.ok(!joinedOn.includes('반영되면 안 되는 메모'));

    const cacheIndices = [];
    msgsWithPinned.forEach((m, idx) => {
        if (m._cachePoint) cacheIndices.push(idx);
    });
    assert.ok(cacheIndices.length >= 2, 'Leave preset must have at least 2 cache points');
    const cp2 = cacheIndices[1];
    const stripMeta = (arr) => arr.map((m) => ({ role: m.role, content: m.content }));
    assert.deepEqual(
        stripMeta(msgsWithoutPinned.slice(0, cp2 + 1)),
        stripMeta(msgsWithPinned.slice(0, cp2 + 1)),
        'Prefix through CachePoint 2 must remain byte-identical when toggling pinned OOC notes'
    );
    const oocIdx = msgsWithPinned.findIndex((m) => m.content.includes('[OOC DIRECTOR NOTES'));
    assert.ok(oocIdx > cp2, 'Pinned OOC block must be placed after CachePoint 2');

    // 6) buildTwoPassDraftMessages skips legacy OOC in recentChat & keeps [OOC DIRECTOR NOTES] in Tier 1
    const pass1Msgs = relay.buildTwoPassDraftMessages({
        builtMessages: msgsWithPinned,
        historyMessages: historyWithLegacyOoc,
        terminalTail: tail,
        userText: '말을 건넨다.',
        charName: '한봄이',
        personaName: '푸딩',
    });
    assert.ok(pass1Msgs[0].content.includes('[OOC DIRECTOR NOTES'), 'Pass 1 must retain pinned OOC notes in Tier 1');
    const pass1ChatJoined = pass1Msgs.slice(1).map((m) => m.content).join('\n');
    assert.ok(!pass1ChatJoined.includes('원교트리거키워드'), 'Pass 1 recentChat must filter legacy OOC turns');
});

test('Per-chatroom OOC Drawer API, persistence, migration (copy & move), main OOC redirect, and Web UI verification', async () => {
    const os = require('node:os');
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'rs-ooc-test-'));
    const oocPath = path.join(tmpDir, '.risustand-ooc-store.json');
    const journalPath = path.join(tmpDir, '.risustand-chat-journal.json');
    const token = 'ooc-drawer-secret-token';
    const captured = [];

    const upstream = http.createServer((req, res) => {
        const chunks = [];
        req.on('data', (c) => chunks.push(c));
        req.on('end', () => {
            const payload = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}');
            captured.push(payload);
            const allTxt = (payload.messages || []).map((m) => m.content).join('\n');
            const isOoc = /LEAVE ENGINE\s*—\s*OOC|RISUSTAND OOC MODE\s*—\s*OUT-OF-CHARACTER ASSISTANT/i.test(allTxt);
            const replyText = isOoc
                ? '<ooc>**이중생활** 설정 확인: 낮에는 왁싱, 밤에는 인콜이며 푸딩만 알고 있습니다.</ooc>'
                : '봄이가 조용히 고개를 끄덕였다.';
            res.writeHead(200, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({
                choices: [{ message: { content: replyText } }],
                usage: { prompt_tokens: 10, completion_tokens: 10, total_tokens: 20 },
            }));
        });
    });
    await new Promise((r) => upstream.listen(0, '127.0.0.1', r));
    const upPort = upstream.address().port;

    const makeCfg = () => ({
        activeProfileId: 'mock-ooc',
        auxProfileId: 'inherit',
        directPresetId: 'bundled:leave',
        directHistoryMode: 'chunked',
        directPipelineMode: 'single',
        remoteToggleValues: { toggle_ooc_mode: '0' },
        remoteDirectOnly: true,
        profiles: [{
            id: 'mock-ooc',
            name: 'MockOOC',
            provider: 'custom',
            providerType: 'openai_compat',
            baseUrl: `http://127.0.0.1:${upPort}/v1/chat/completions`,
            apiKey: 'sk-test',
            model: 'mock-ooc-model',
        }],
    });

    const authHeaders = { 'Content-Type': 'application/json', 'x-risustand-token': token };
    const startServerWithStore = async () => {
        const srv = relay.createRelayServer({
            token,
            configOverride: makeCfg(),
            chatJournalPath: journalPath,
            oocStorePath: oocPath,
        });
        await new Promise((r) => srv.listen(0, '127.0.0.1', r));
        return srv;
    };

    let server = await startServerWithStore();
    try {
        let port = server.address().port;
        const seedPcSnapshot = async (p) => {
            const pollRes = await requestHttp(p, {
                method: 'POST',
                path: '/api/pc/poll',
                headers: authHeaders,
                body: JSON.stringify({
                    catalog: {
                        pcActiveCharIndex: 0,
                        pcActiveChatIndex: 0,
                        characters: [{
                            index: 0,
                            chaId: 'char-bomi-uuid',
                            name: '한봄이',
                            chats: [{ index: 0, id: 'chat-room-uuid-1', name: 'Chat 1' }],
                        }],
                    },
                    snapshot: {
                        charIndex: 0,
                        chatIndex: 0,
                        charName: '한봄이',
                        chatName: 'Chat 1',
                        chatUuid: 'chat-room-uuid-1',
                        isPcActive: false,
                        totalMessages: 4,
                        charContext: { charId: 'char-bomi-uuid', name: '한봄이', personaName: '푸딩' },
                        messages: [
                            { index: 0, role: 'user', chatId: 'm0', raw: '카페에서 마주 앉았다.' },
                            { index: 1, role: 'char', chatId: 'm1', raw: '봄이가 메뉴판을 밀어 놓았다.' },
                            { index: 2, role: 'user', chatId: 'm2', raw: '원교 설정인가?' },
                            { index: 3, role: 'char', chatId: 'm3', raw: '<ooc>맞습니다, 이중생활 설정입니다.</ooc>' },
                        ],
                    },
                }),
            });
            assert.equal(pollRes.status, 200);
            return JSON.parse(pollRes.body);
        };

        await seedPcSnapshot(port);

        // 1) Web UI HTML verification: modal, header button, valid formatOocBodyHtml regex inside vm.Script & execution
        const htmlRes = await requestHttp(port, { path: '/' });
        assert.equal(htmlRes.status, 200);
        assert.ok(htmlRes.body.includes('id="oocDrawerModal"'));
        assert.ok(htmlRes.body.includes('id="oocDrawerQuickBtn"'));
        assert.ok(htmlRes.body.includes('.replace(/\\*\\*([^*\\r\\n]+)\\*\\*/g, \'<strong>$1</strong>\')'));
        const scriptMatch = htmlRes.body.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-ooc-drawer.js' });
        const fmtMatch = scriptMatch[1].match(/function formatOocBodyHtml\(text\)\s*\{[\s\S]*?\n  \}/);
        assert.ok(fmtMatch, 'formatOocBodyHtml function must exist in rendered script');
        const fmtOut = vm.runInNewContext(
            `const esc = (s) => String(s).replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;');\n${fmtMatch[0]}\nformatOocBodyHtml('**핵심**: <script>x</script>')`,
            {}
        );
        assert.equal(fmtOut, '<strong>핵심</strong>: &lt;script&gt;x&lt;/script&gt;');

        // 2) Initial GET /api/state & /api/ooc/entries detect 1 legacy OOC turn
        const st0 = JSON.parse((await requestHttp(port, { path: '/api/state', headers: authHeaders })).body);
        assert.deepEqual(st0.oocSummary, {
            roomKey: 'char-bomi-uuid::chat-room-uuid-1',
            totalCount: 0,
            activeCount: 0,
            legacyCount: 1,
        });

        // 3) POST /api/ooc/ask runs OOC LLM turn, does NOT touch chat.message/commandQueue, saves unwrapped entry
        const askRes = await requestHttp(port, {
            method: 'POST',
            path: '/api/ooc/ask',
            headers: authHeaders,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, question: '이중생활 설정 확인해줘', personaMode: '1' }),
        });
        assert.equal(askRes.status, 200);
        const askJson = JSON.parse(askRes.body);
        assert.equal(askJson.ok, true);
        assert.equal(askJson.entries.length, 1);
        assert.equal(askJson.activeCount, 0);
        assert.equal(askJson.entry.includeInContext, false);
        assert.equal(askJson.entry.answer, '**이중생활** 설정 확인: 낮에는 왁싱, 밤에는 인콜이며 푸딩만 알고 있습니다.');
        assert.equal(captured.length, 1);
        assert.ok(!captured[0].messages.map((m) => m.content).join('\n').includes('원교 설정인가?'), 'OOC ask should also filter legacy <ooc> from narrative chat log');

        const pollAfterAsk = await seedPcSnapshot(port);
        assert.equal((pollAfterAsk.commands || []).some((c) => c.type === 'append_messages'), false, 'OOC ask must never append to chat.message');

        // 4) Manual note save + toggle ON + narrative send uses ONLY toggled-ON entries
        const saveRes = await requestHttp(port, {
            method: 'POST',
            path: '/api/ooc/entry/save',
            headers: authHeaders,
            body: JSON.stringify({
                charIndex: 0,
                chatIndex: 0,
                title: '순애 전개 메모',
                answer: '독설은 유지하되 눈빛과 행동에서 애정을 드러낸다.',
                includeInContext: true,
            }),
        });
        assert.equal(saveRes.status, 200);
        const saveJson = JSON.parse(saveRes.body);
        assert.equal(saveJson.entries.length, 2);
        assert.equal(saveJson.activeCount, 1);

        const chatSendRes = await requestHttp(port, {
            method: 'POST',
            path: '/api/chat/send',
            headers: authHeaders,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, text: '커피를 건넨다.' }),
        });
        assert.equal(chatSendRes.status, 200);
        for (let i = 0; i < 80 && captured.length < 2; i += 1) await new Promise((r) => setTimeout(r, 20));
        for (let i = 0; i < 80; i += 1) {
            const st = JSON.parse((await requestHttp(port, { path: '/api/state', headers: authHeaders })).body);
            if (!st.directGenerating) break;
            await new Promise((r) => setTimeout(r, 20));
        }
        assert.equal(captured.length, 2);
        const narJoined = captured[1].messages.map((m) => m.content).join('\n');
        assert.ok(narJoined.includes('독설은 유지하되 눈빛과 행동에서 애정을 드러낸다.'), 'Pinned OOC note must be injected into narrative prompt');
        assert.ok(!narJoined.includes('낮에는 왁싱, 밤에는 인콜이며 푸딩만 알고 있습니다.'), 'Unpinned OOC entry must NOT be injected');
        assert.ok(!narJoined.includes('맞습니다, 이중생활 설정입니다.'), 'Legacy <ooc> turn must be excluded from narrative prompt');
        await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: authHeaders,
            body: JSON.stringify({ supportsBatchCommands: true }),
        });

        // 5) Migrate legacy turns: copy is idempotent, move queues descending delete_message
        const copy1 = JSON.parse((await requestHttp(port, {
            method: 'POST',
            path: '/api/ooc/migrate',
            headers: authHeaders,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, mode: 'copy', includeInContext: false }),
        })).body);
        assert.equal(copy1.migratedCount, 1);
        assert.equal(copy1.entries.length, 3);

        const copy2 = JSON.parse((await requestHttp(port, {
            method: 'POST',
            path: '/api/ooc/migrate',
            headers: authHeaders,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, mode: 'copy', includeInContext: false }),
        })).body);
        assert.equal(copy2.migratedCount, 0, 'Duplicate legacy copy must be idempotent');
        assert.equal(copy2.entries.length, 3);

        const moveRes = JSON.parse((await requestHttp(port, {
            method: 'POST',
            path: '/api/ooc/migrate',
            headers: authHeaders,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, mode: 'move', includeInContext: false }),
        })).body);
        assert.equal(moveRes.removedCount, 2);
        assert.equal(moveRes.legacyTurns.length, 0);

        const pollAfterMove = await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: authHeaders,
            body: JSON.stringify({ supportsBatchCommands: true }),
        });
        const delCmds = (JSON.parse(pollAfterMove.body).commands || []).filter((c) => c.type === 'delete_message');
        assert.deepEqual(delCmds.map((c) => c.payload.msgIndex), [3, 2], 'Legacy OOC pair must be deleted in descending index order');

        // 6) Restart server and verify persistence from .risustand-ooc-store.json
        if (typeof server.closeAllConnections === 'function') server.closeAllConnections();
        await new Promise((r) => server.close(r));
        server = await startServerWithStore();
        port = server.address().port;
        await seedPcSnapshot(port);

        const entriesAfterRestart = JSON.parse((await requestHttp(port, {
            path: '/api/ooc/entries?charIndex=0&chatIndex=0',
            headers: authHeaders,
        })).body);
        assert.equal(entriesAfterRestart.entries.length, 3);
        assert.equal(entriesAfterRestart.activeCount, 1);

        // 7) Toggle single & delete entry
        const targetId = entriesAfterRestart.entries[0].id;
        const togRes = JSON.parse((await requestHttp(port, {
            method: 'POST',
            path: '/api/ooc/entry/toggle',
            headers: authHeaders,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, id: targetId, includeInContext: true }),
        })).body);
        assert.equal(togRes.activeCount, 2);

        const delRes = JSON.parse((await requestHttp(port, {
            method: 'POST',
            path: '/api/ooc/entry/delete',
            headers: authHeaders,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, id: targetId }),
        })).body);
        assert.equal(delRes.entries.length, 2);
        assert.equal(delRes.activeCount, 1);

        // 8) Main composer /api/chat/send with toggle_ooc_mode: '1' redirects to OOC drawer store without appending to chat.message
        await requestHttp(port, {
            method: 'POST',
            path: '/api/router/config',
            headers: authHeaders,
            body: JSON.stringify({ remoteToggleValues: { toggle_ooc_mode: '1' } }),
        });
        const capBeforeMainOoc = captured.length;
        const mainOocSend = await requestHttp(port, {
            method: 'POST',
            path: '/api/chat/send',
            headers: authHeaders,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, text: '메인 입력창에서 OOC 질문' }),
        });
        assert.equal(mainOocSend.status, 200);
        const mainOocJson = JSON.parse(mainOocSend.body);
        assert.equal(mainOocJson.redirectedToOoc, true);
        assert.equal(mainOocJson.mode, 'ooc_drawer');
        for (let i = 0; i < 80 && captured.length <= capBeforeMainOoc; i += 1) await new Promise((r) => setTimeout(r, 20));
        for (let i = 0; i < 80; i += 1) {
            const st = JSON.parse((await requestHttp(port, { path: '/api/state', headers: authHeaders })).body);
            if (!st.directGenerating && st.oocSummary.totalCount === 3) break;
            await new Promise((r) => setTimeout(r, 20));
        }
        const entriesFinal = JSON.parse((await requestHttp(port, { path: '/api/ooc/entries?charIndex=0&chatIndex=0', headers: authHeaders })).body);
        assert.equal(entriesFinal.entries.length, 3);
        assert.equal(entriesFinal.entries[2].source, 'main_ooc');
        const pollFinal = await requestHttp(port, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: authHeaders,
            body: JSON.stringify({ supportsBatchCommands: true }),
        });
        assert.equal((JSON.parse(pollFinal.body).commands || []).some((c) => c.type === 'append_messages'), false, 'Main OOC redirect must not append to chat.message');

        // 9) Preset-agnostic OOC drawer: works with custom non-Leave preset (without toggle_ooc_mode) via standalone OOC prompt
        assert.equal(relay.presetSupportsNativeOocToggle(relay.loadBundledLeavePreset()), true);
        assert.equal(relay.presetSupportsNativeOocToggle({ promptTemplate: [{ type: 'plain', role: 'system', text: 'Custom RP only.' }] }), false);
        assert.equal(relay.presetSupportsNativeOocToggle(null), false);

        const standaloneMsgs = relay.buildStandaloneOocPromptMessages({
            snap: { charName: '한봄이', charContext: { name: '한봄이', desc: 'Character Lore.' } },
            historyMessages: [{ index: 0, role: 'user', raw: '안녕' }],
            userText: '정리해줘',
            personaMode: '1',
            oocThreadEntries: [{ question: '이전 질문', answer: '이전 답변' }],
        });
        const standaloneAll = standaloneMsgs.map((m) => m.content).join('\n');
        assert.ok(standaloneAll.includes('[RISUSTAND OOC MODE — OUT-OF-CHARACTER ASSISTANT]'));
        assert.ok(standaloneAll.includes('[LIBRARIAN_OOC_MODE:ACTIVE]'));
        assert.ok(standaloneAll.includes('<ooc>...</ooc>'));
        assert.ok(standaloneAll.includes('Character Lore.'));
        assert.ok(standaloneAll.includes('[RECENT OOC CONVERSATION — FOR OOC CONTINUITY ONLY]'));
        assert.ok(!standaloneAll.includes('Wandering Librarian Leave'), 'Standalone OOC must not carry Leave branding');

        const customRpPreset = {
            name: 'Custom RP Preset',
            temperature: 70,
            maxResponse: 4096,
            promptTemplate: [
                { type: 'plain', role: 'system', text: 'CUSTOM_RP_PROSE_ONLY_SYSTEM_MARKER' },
                { type: 'persona' },
                { type: 'description' },
                { type: 'chat' },
            ],
        };
        const customRisupB64 = relay.encodeRisupPreset(customRpPreset).toString('base64');
        const upCustom = await requestHttp(port, {
            method: 'POST',
            path: '/api/presets/custom',
            headers: authHeaders,
            body: JSON.stringify({ filename: 'CustomRp.risup', dataBase64: customRisupB64, registerToggle: false }),
        });
        assert.equal(upCustom.status, 200);
        const capBeforeCustomOoc = captured.length;
        const customOocRes = await requestHttp(port, {
            method: 'POST',
            path: '/api/ooc/ask',
            headers: authHeaders,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, question: '커스텀 프리셋에서 OOC 질문', personaMode: '1' }),
        });
        assert.equal(customOocRes.status, 200);
        const customOocJson = JSON.parse(customOocRes.body);
        assert.equal(customOocJson.ok, true);
        assert.ok(customOocJson.entry.answer.includes('이중생활'));
        assert.equal(captured.length, capBeforeCustomOoc + 1);
        const customOocPayloadText = (captured[captured.length - 1].messages || []).map((m) => m.content).join('\n');
        assert.ok(customOocPayloadText.includes('[RISUSTAND OOC MODE — OUT-OF-CHARACTER ASSISTANT]'), 'Custom preset OOC ask must use standalone OOC prompt');
        assert.ok(!customOocPayloadText.includes('CUSTOM_RP_PROSE_ONLY_SYSTEM_MARKER'), 'Custom preset RP prompt must not override OOC mode');
    } finally {
        if (typeof server.closeAllConnections === 'function') server.closeAllConnections();
        if (typeof upstream.closeAllConnections === 'function') upstream.closeAllConnections();
        await new Promise((r) => server.close(r));
        await new Promise((r) => upstream.close(r));
        fs.rmSync(tmpDir, { recursive: true, force: true });
    }
});

test('segment translations: persistent content-keyed store, marker protocol with fallback, lookup/segments API, and web app wiring', async () => {
    const os = require('node:os');
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'rs-translations-'));
    const storePath = path.join(tmpDir, 'translations.json');

    // 1) Store persists across instances, caps entries, and validates keys
    const storeA = relay.createTranslationStore({ filePath: storePath, maxEntries: 50 });
    assert.equal(storeA.set('bad key!', ['x']), false, 'invalid keys are rejected');
    assert.equal(storeA.set('t1_alpha01', ['안녕', '세계']), true);
    storeA.flush();
    const storeB = relay.createTranslationStore({ filePath: storePath, maxEntries: 50 });
    assert.deepEqual(storeB.get('t1_alpha01'), ['안녕', '세계'], 'translations survive a reload');
    assert.deepEqual(storeB.lookup(['t1_alpha01', 't1_missing']), { t1_alpha01: ['안녕', '세계'] });
    for (let i = 0; i < 60; i += 1) storeB.set(`t1_cap${String(i).padStart(4, '0')}`, [String(i)]);
    assert.equal(storeB.size(), 50, 'store is capped');
    assert.equal(storeB.get('t1_alpha01'), null, 'oldest entries are evicted first');
    const neverLoaded = relay.createTranslationStore({ filePath: storePath });
    neverLoaded.flush();
    assert.ok(fs.readFileSync(storePath, 'utf8').includes('t1_alpha01'), 'flush without pending writes never clobbers the file');

    // 2) Marker parser keeps a strict 1:1 mapping and ignores duplicates/out-of-range markers
    assert.deepEqual(relay.parseMarkedTranslationSegments('⟦1⟧ 하나\n⟦3⟧ 셋\n⟦1⟧ 중복\n⟦9⟧ 범위밖', 3), ['하나', null, '셋']);

    // 3) API: translate segments via a mock LLM (marker 2 dropped -> per-segment fallback), then cached lookup
    const calls = [];
    const upstream = http.createServer((req, res) => {
        const chunks = [];
        req.on('data', (c) => chunks.push(c));
        req.on('end', () => {
            const body = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}');
            const userMsg = [...(body.messages || [])].reverse().find((m) => m.role === 'user');
            const input = String((userMsg && userMsg.content) || '');
            calls.push(input);
            let content;
            if (input.includes('⟦')) {
                content = input.split('\n')
                    .filter((line) => !line.startsWith('⟦2⟧'))
                    .map((line) => line.replace(/^(⟦\d+⟧)\s*(.*)$/, '$1 KO:$2'))
                    .join('\n');
            } else {
                content = `KO1:${input}`;
            }
            res.writeHead(200, { 'Content-Type': 'application/json; charset=utf-8' });
            res.end(JSON.stringify({ id: 'tr', model: 'mock', choices: [{ index: 0, message: { role: 'assistant', content }, finish_reason: 'stop' }] }));
        });
    });
    await new Promise((r) => upstream.listen(0, '127.0.0.1', r));
    const tok = 'translation-store-token';
    const server = relay.createRelayServer({
        token: tok,
        configOverride: {
            activeProfileId: 'mock-tr',
            profiles: [{
                id: 'mock-tr', name: 'MockTr', providerType: 'openai_compat',
                baseUrl: `http://127.0.0.1:${upstream.address().port}/v1/chat/completions`,
                apiKey: 'k', model: 'mock', temperature: '', maxTokens: '', overrideMode: 'off', systemOverride: '',
            }],
            translator: { useActiveProfile: true, autoTranslateOutput: false, autoTranslateInput: false, targetLang: 'Korean' },
        },
    });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    const hdrs = { 'X-RisuStand-Token': tok, 'Content-Type': 'application/json' };
    const post = async (p, body) => {
        const r = await requestHttp(port, { method: 'POST', path: p, headers: hdrs, body: JSON.stringify(body) });
        return { status: r.status, json: JSON.parse(r.body || '{}') };
    };
    try {
        const key = 't1_msgkey01';
        const segments = ['  She smiled.  ', 'HUD: Night', '42 ✨', 'Come here.'];
        const first = await post('/api/translations/segments', { key, segments });
        assert.equal(first.status, 200);
        assert.equal(first.json.cached, false);
        assert.deepEqual(first.json.segments, ['KO:She smiled.', 'KO1:HUD: Night', '42 ✨', 'KO:Come here.'],
            'dropped marker falls back to a single translation; letterless segments are kept as-is');
        assert.equal(calls.length, 2, 'one batched marker call + one fallback call');

        const lookup = await post('/api/translations/lookup', { keys: [key, 't1_unknown1', '!!bad'] });
        assert.deepEqual(lookup.json.found, { [key]: first.json.segments });

        const second = await post('/api/translations/segments', { key, segments });
        assert.equal(second.json.cached, true, 'stored translation is reused without another LLM call');
        assert.equal(calls.length, 2);

        assert.equal((await post('/api/translations/segments', { key: 'bad key', segments })).status, 400);
        assert.equal((await post('/api/translations/segments', { key, segments: [] })).status, 400);

        // 4) Web app: text-node swap rendering, persistent lookup, always-translated option, newest-only auto translate
        const page = await requestHttp(port, { path: '/' });
        const script = page.body.match(/<script>([\s\S]*?)<\/script>/)[1];
        new vm.Script(script, { filename: 'webapp-translation.js' });
        assert.ok(script.includes('function resolveTrView(bodyHtml)'));
        assert.ok(script.includes('function applyTrSegments(bodyHtml, translated)'));
        assert.ok(script.includes("'/api/translations/lookup'") && script.includes("'/api/translations/segments'"));
        assert.ok(script.includes('const wantTr = uiPref.alwaysTranslated ? !flipped : flipped;'), 'always-translated mode shows stored translations without a click');
        assert.ok(script.includes("alwaysTranslated: localStorage.getItem('rs_always_tr') === '1'"));
        assert.ok(page.body.includes('id="alwaysTrBtn"'));
        assert.ok(script.includes('maybeAutoTranslate(trView, autoTr && !isUser && isLatestChar);'), 'auto translate is limited to the newest bot reply');
        assert.ok(!script.includes('tr-box'), 'translation replaces the original instead of appending a box');
        assert.ok(!script.includes('autoFetchTranslation'));
    } finally {
        if (typeof server.closeAllConnections === 'function') server.closeAllConnections();
        if (typeof upstream.closeAllConnections === 'function') upstream.closeAllConnections();
        await new Promise((r) => server.close(r));
        await new Promise((r) => upstream.close(r));
        fs.rmSync(tmpDir, { recursive: true, force: true });
    }
});

test('evaluateLorebookEntries deduplicates identical active lore entries without wasting token budget', () => {
    const leave = relay.loadBundledLeavePreset();
    assert.ok(leave, 'Bundled Leave preset must load');

    const bodyA = '## [MUST FOLLOW!] Royal Character Image Commands\r\nUse NSFW keywords when appropriate.\r\nUniqueMarkerAlpha';
    const bodyALf = '## [MUST FOLLOW!] Royal Character Image Commands\nUse NSFW keywords when appropriate.\nUniqueMarkerAlpha';
    const bodyB = '## Different Lore Body\nUniqueMarkerBeta';
    const hugeFiller = 'X'.repeat(8000);

    // 1) Duplicate identical entries (across char/module, CRLF vs LF, differing titles) collapse to 1 and do not consume extra budget
    const buckets = relay.evaluateLorebookEntries({
        loreEntries: [
            { uid: 'char:dup1', comment: '글노덮', alwaysActive: true, insertorder: 100, content: hugeFiller + '\n' + bodyA },
            { uid: 'module:dup2', source: 'module', comment: '글노덮 (복사본)', alwaysActive: true, insertorder: 110, content: hugeFiller + '\n' + bodyALf },
            { uid: 'char:other', comment: '글노덮', alwaysActive: true, insertorder: 120, content: bodyB },
        ],
        enabledModuleLoreUids: ['module:dup2'],
        loreTokenBudget: 4000, // maxChars = 12000; 2 copies of hugeFiller (~16000) would evict char:other if duplicate consumed budget
    });
    assert.equal(buckets.normal.length, 2, 'Duplicate lore entry should collapse while distinct entry with same title survives');
    assert.ok(buckets.normal[0].content.includes('UniqueMarkerAlpha'));
    assert.ok(buckets.normal[1].content.includes('UniqueMarkerBeta'));

    // 2) Identical content at different @@position / @@depth / @@role targets is NOT collapsed
    const multiTargetBuckets = relay.evaluateLorebookEntries({
        loreEntries: [
            { uid: 'char:t1', comment: 'Shared', alwaysActive: true, insertorder: 10, content: 'SharedRuleBlock' },
            { uid: 'char:t2', comment: 'Shared', alwaysActive: true, insertorder: 20, content: '@@position postEverything\nSharedRuleBlock' },
            { uid: 'char:t3', comment: 'Shared', alwaysActive: true, insertorder: 30, content: '@@depth 2\n@@role user\nSharedRuleBlock' },
        ],
    });
    assert.equal(multiTargetBuckets.normal.length, 1);
    assert.equal(multiTargetBuckets.postEverything.length, 1);
    assert.equal(multiTargetBuckets.depthEntries.length, 1);

    // 3) Integration with buildDirectPromptMessages: [Static World Lorebook] receives [글노덮] only once
    const msgs = relay.buildDirectPromptMessages({
        preset: leave,
        snap: {
            charName: '세연세아',
            charContext: {
                name: '세연세아',
                desc: 'Arjuna cafe.',
                loreEntries: [
                    { uid: 'char:g1', comment: '글노덮', alwaysActive: true, insertorder: 100, content: bodyA },
                    { uid: 'module:g2', source: 'module', comment: '글노덮', alwaysActive: true, insertorder: 100, content: bodyALf },
                ],
                enabledModuleLoreUids: ['module:g2'],
            },
        },
        historyMessages: [{ index: 0, role: 'user', raw: '안녕' }],
        userText: '계속.',
    });
    const sysText = msgs.filter((m) => m.role === 'system').map((m) => m.content).join('\n');
    const occurrences = sysText.split('UniqueMarkerAlpha').length - 1;
    assert.equal(occurrences, 1, '[Static World Lorebook] must emit duplicated [글노덮] content only once');
});

test('lookupAssetTokenWithFallback and intimate_asset_invalid_tag handle double spaces and hallucinated stage digits', () => {
    const registeredMap = {
        'yy negligee masturbation2.png': 'assets/yy_m2.png',
        'yy negligee masturbation2': 'assets/yy_m2.png',
        'aa negligee soft_missionary 3.png': 'assets/aa_sm3.png',
        'aa negligee soft_missionary 3': 'assets/aa_sm3.png',
        'aa negligee soft_missionary.png': 'assets/aa_sm_base.png',
        'jiwon_nude_doggysex.cum': 'assets/jiwon_dcum.png',
    };
    const lookup = (k) => registeredMap[k] || '';

    // 1) Exact match wins for genuine multi-stage tags (never strips " 3")
    assert.equal(relay.lookupAssetTokenWithFallback('aa negligee soft_missionary 3.png', lookup), 'assets/aa_sm3.png');

    // 2) Double-space normalization resolves to exact multi-stage tag
    assert.equal(relay.lookupAssetTokenWithFallback('aa negligee soft_missionary  3.png', lookup), 'assets/aa_sm3.png');

    // 3) Single-entry stage-strip fallback resolves only when single-entry target exists
    assert.equal(relay.lookupAssetTokenWithFallback('yy negligee masturbation2  3.png', lookup), 'assets/yy_m2.png');
    assert.equal(relay.lookupAssetTokenWithFallback('yy negligee masturbation2 3.png', lookup), 'assets/yy_m2.png');
    assert.equal(relay.lookupAssetTokenWithFallback('yy negligee nonexistent  3.png', lookup), '');

    // 4) Meaningful dot suffixes such as ".cum" are never stripped as media extensions
    assert.equal(relay.lookupAssetTokenWithFallback('jiwon_nude_doggysex.cum', lookup), 'assets/jiwon_dcum.png');

    // 5) collectRegisteredAssetNames gathers char/module/assetMap entries cleanly
    const collected = relay.collectRegisteredAssetNames({
        charContext: {
            charAssetNames: ['yy negligee masturbation2.png'],
            emotionNames: ['hh casual happy.png'],
            moduleAssetMap: { mod1: ['aa negligee soft_missionary 3.png'] },
        },
        assetMap: {
            '[[RSASSET:x]]': '/api/asset/1',
            'zz negligee gangbang 2.png': '/api/asset/2',
        },
    });
    assert.deepEqual(collected, [
        'yy negligee masturbation2.png',
        'hh casual happy.png',
        'aa negligee soft_missionary 3.png',
        'zz negligee gangbang 2.png',
    ]);

    // 6) auditDraftWithDeterministicGuards: double space triggers intimate_asset_invalid_tag even without registeredAssets
    const sexProse = '허리를 잡고 삽입을 이어갔다.';
    const doubleSpaceNoReg = relay.auditDraftWithDeterministicGuards(
        `${sexProse}\n<img cmd="yy negligee masturbation2  3.png">`,
        { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true }
    );
    assert.ok(doubleSpaceNoReg.issues.some((it) => it.code === 'intimate_asset_invalid_tag'));

    // 7) With registeredAssets: both double-space and hallucinated single-space stage 3 trigger with suggested fix
    const regList = ['yy negligee masturbation2.png', 'aa negligee soft_missionary 3.png'];
    const doubleSpaceWithReg = relay.auditDraftWithDeterministicGuards(
        `${sexProse}\n<img cmd="yy negligee masturbation2  3.png">`,
        { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true, registeredAssets: regList }
    );
    const issue1 = doubleSpaceWithReg.issues.find((it) => it.code === 'intimate_asset_invalid_tag');
    assert.ok(issue1 && issue1.message.includes('yy negligee masturbation2.png'));

    const badStageWithReg = relay.auditDraftWithDeterministicGuards(
        `${sexProse}\n<img cmd="yy negligee masturbation2 3.png">`,
        { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true, registeredAssets: regList }
    );
    const issue2 = badStageWithReg.issues.find((it) => it.code === 'intimate_asset_invalid_tag');
    assert.ok(issue2 && issue2.message.includes('yy negligee masturbation2.png'));

    // 8) Exact registered tags pass cleanly
    const validSingle = relay.auditDraftWithDeterministicGuards(
        `${sexProse}\n<img cmd="yy negligee masturbation2.png">`,
        { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true, registeredAssets: regList }
    );
    assert.ok(!validSingle.issues.some((it) => it.code === 'intimate_asset_invalid_tag'));

    const validStaged = relay.auditDraftWithDeterministicGuards(
        `${sexProse}\n<img cmd="aa negligee soft_missionary 3.png">`,
        { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false, intimateAssetMode: true, registeredAssets: regList }
    );
    assert.ok(!validStaged.issues.some((it) => it.code === 'intimate_asset_invalid_tag'));
});

test('mobile reroll suppresses false ARAYA lost-turn and rollback alerts across multi-chat, direct, native, and empty-msgChatIds cases', async () => {
    const os = require('node:os');
    const tmpDirPath = fs.mkdtempSync(path.join(os.tmpdir(), 'rs-mobile-reroll-'));
    const storagePath = path.join(tmpDirPath, 'plugin-storage.json');
    const journalPath = path.join(tmpDirPath, 'chat-journal.json');

    const writeAraya = (activeChainIds, extraDormant = []) => {
        const records = [];
        for (let t = 0; t < 24; t += 1) {
            records.push({
                id: `r${t}`,
                turnIdx: t,
                createdAt: 100 + t,
                msgChatIds: [`u${t}`, `a${t}`],
                rawU: `U${t}`,
                rawA: `A${t}`,
            });
        }
        records.push(...extraDormant);
        fs.writeFileSync(storagePath, JSON.stringify({
            version: 1,
            fallbackPluginStore: {
                'araya:v1:chats': JSON.stringify({ '2d1d52a8': { label: '⚔⚔ 세연세아 #9', updatedAt: 5000 } }),
                'araya:v1:c:2d1d52a8:manifest': JSON.stringify({
                    schema: 'araya.manifest.v1',
                    chatKey: '2d1d52a8',
                    updatedAt: 5000,
                    activeChain: activeChainIds,
                    inheritedIds: [],
                    chunkIds: [0],
                }),
                'araya:v1:c:2d1d52a8:chunk:0': JSON.stringify({ records }),
            },
        }), 'utf8');
    };

    // 1) Multi-chat + windowed snapshot + pending-user-text cases
    const all24Ids = Array.from({ length: 24 }, (_, t) => `r${t}`);
    writeAraya(all24Ids, [
        { id: 'r24_old', turnIdx: 24, createdAt: 900, msgChatIds: [], rawU: '마지막 유저 입력', rawA: '이전 응답' },
    ]);

    const tok1 = 'tok-reroll-1';
    const srv1 = relay.createRelayServer({
        token: tok1,
        chatJournalPath: journalPath,
        pluginStoragePath: storagePath,
        configOverride: { activeProfileId: '' },
    });
    await new Promise((r) => srv1.listen(0, '127.0.0.1', r));
    const port1 = srv1.address().port;
    const hdrs1 = { 'Content-Type': 'application/json', 'X-RisuStand-Token': tok1 };
    const getPersistence = async () => JSON.parse((await requestHttp(port1, { path: '/api/state', headers: hdrs1 })).body).chatPersistence;
    try {
        // Multi-chat: Chat 0 has 20 turns, open Chat 1 has 25 turns (even with windowed snapshot missing turn 24 ids)
        await requestHttp(port1, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs1,
            body: JSON.stringify({
                bridgeVersion: '2.0.0',
                pluginVersion: '1.2.2',
                catalog: {
                    pcActiveCharIndex: 0,
                    pcActiveChatIndex: 1,
                    characters: [{
                        index: 0,
                        chaId: 'cha-seyeon',
                        name: '⚔⚔ 세연세아',
                        isPcActive: true,
                        chats: [
                            { index: 0, id: 'chat-0', name: 'Old Copy', msgCount: 40, turnCount: 20 },
                            { index: 1, id: 'chat-1', name: 'New Chat 4', msgCount: 50, turnCount: 25 },
                        ],
                    }],
                    modules: [],
                    personas: [],
                },
                snapshot: {
                    charIndex: 0,
                    chatIndex: 1,
                    charName: '⚔⚔ 세연세아',
                    chatName: 'New Chat 4',
                    chatUuid: 'chat-1',
                    isPcActive: true,
                    totalMessages: 50,
                    messages: [{ index: 48, role: 'user', chatId: 'other-u', raw: '다른 내용', html: '다른 내용', text: '다른 내용', images: [] }],
                },
            }),
        });
        assert.deepEqual((await getPersistence()).arayaRecoverable, [], 'open Chat 1 with 25 turns must not fall back to Chat 0 (20 turns)');

        // Pending user message with empty msgChatIds matching rawU at turnIdx === activeCount (24)
        await requestHttp(port1, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs1,
            body: JSON.stringify({
                catalog: {
                    pcActiveCharIndex: 0,
                    pcActiveChatIndex: 1,
                    characters: [{
                        index: 0,
                        chaId: 'cha-seyeon',
                        name: '⚔⚔ 세연세아',
                        isPcActive: true,
                        chats: [
                            { index: 0, id: 'chat-0', name: 'Old Copy', msgCount: 40, turnCount: 20 },
                            { index: 1, id: 'chat-1', name: 'New Chat 4', msgCount: 49, turnCount: 24 },
                        ],
                    }],
                    modules: [],
                    personas: [],
                },
                snapshot: {
                    charIndex: 0,
                    chatIndex: 1,
                    charName: '⚔⚔ 세연세아',
                    chatName: 'New Chat 4',
                    chatUuid: 'chat-1',
                    isPcActive: true,
                    totalMessages: 49,
                    messages: [
                        { index: 47, role: 'char', chatId: 'a23', raw: 'A23', html: 'A23', text: 'A23', images: [] },
                        { index: 48, role: 'user', chatId: 'u24-new', raw: '마지막 유저 입력', html: '마지막 유저 입력', text: '마지막 유저 입력', images: [] },
                    ],
                },
            }),
        });
        assert.deepEqual((await getPersistence()).arayaRecoverable, [], 'pending user prompt matching rawU must suppress false lost-turn alert even when msgChatIds is empty');

        // Genuine loss (chat ends on turn 23 char message, turn 24 user prompt missing too) IS still reported
        await requestHttp(port1, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs1,
            body: JSON.stringify({
                catalog: {
                    pcActiveCharIndex: 0,
                    pcActiveChatIndex: 1,
                    characters: [{
                        index: 0,
                        chaId: 'cha-seyeon',
                        name: '⚔⚔ 세연세아',
                        isPcActive: true,
                        chats: [
                            { index: 0, id: 'chat-0', name: 'Old Copy', msgCount: 40, turnCount: 20 },
                            { index: 1, id: 'chat-1', name: 'New Chat 4', msgCount: 48, turnCount: 24 },
                        ],
                    }],
                    modules: [],
                    personas: [],
                },
                snapshot: {
                    charIndex: 0,
                    chatIndex: 1,
                    charName: '⚔⚔ 세연세아',
                    chatName: 'New Chat 4',
                    chatUuid: 'chat-1',
                    isPcActive: true,
                    totalMessages: 48,
                    messages: [
                        { index: 47, role: 'char', chatId: 'a23', raw: 'A23', html: 'A23', text: 'A23', images: [] },
                    ],
                },
            }),
        });
        const realLoss = (await getPersistence()).arayaRecoverable;
        assert.equal(realLoss.length, 1);
        assert.equal(realLoss[0].lastRecoverableTurnIdx, 24);
    } finally {
        if (typeof srv1.closeAllConnections === 'function') srv1.closeAllConnections();
        await new Promise((r) => srv1.close(r));
    }

    // 2) Direct remote reroll in flight suppresses arayaRecoverable even when ARAYA record has mismatched IDs/turnIdx
    let releaseLlm = null;
    const llmServer = http.createServer((req, res) => {
        req.on('data', () => {});
        req.on('end', () => {
            releaseLlm = () => {
                res.writeHead(200, { 'Content-Type': 'application/json' });
                res.end(JSON.stringify({ choices: [{ message: { content: '새 응답' } }] }));
            };
        });
    });
    await new Promise((r) => llmServer.listen(0, '127.0.0.1', r));
    const llmPort = llmServer.address().port;
    const tok2 = 'tok-reroll-direct';
    const srv2 = relay.createRelayServer({
        token: tok2,
        chatJournalPath: journalPath,
        pluginStoragePath: storagePath,
        configOverride: {
            activeProfileId: 'p-reroll',
            directPresetId: '',
            profiles: [{
                id: 'p-reroll',
                name: 'RerollMock',
                providerType: 'openai_compat',
                baseUrl: `http://127.0.0.1:${llmPort}/v1/chat/completions`,
                apiKey: 'sk-test',
                model: 'mock-model',
            }],
        },
    });
    await new Promise((r) => srv2.listen(0, '127.0.0.1', r));
    const port2 = srv2.address().port;
    const hdrs2 = { 'Content-Type': 'application/json', 'X-RisuStand-Token': tok2 };
    try {
        await requestHttp(port2, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs2,
            body: JSON.stringify({
                catalog: {
                    pcActiveCharIndex: -1,
                    pcActiveChatIndex: -1,
                    characters: [{ index: 0, chaId: 'cha-seyeon', name: '⚔⚔ 세연세아', isPcActive: false, chats: [{ index: 0, id: 'chat-1', name: 'Chat 1', msgCount: 48, turnCount: 24 }] }],
                    modules: [],
                    personas: [],
                },
                snapshot: {
                    charIndex: 0,
                    chatIndex: 0,
                    charName: '⚔⚔ 세연세아',
                    chatName: 'Chat 1',
                    chatUuid: 'chat-1',
                    isPcActive: false,
                    totalMessages: 48,
                    messages: [
                        { index: 46, role: 'user', chatId: 'u23', raw: 'U23', html: 'U23', text: 'U23', images: [] },
                        { index: 47, role: 'char', chatId: 'a23', raw: 'A23', html: 'A23', text: 'A23', images: [] },
                    ],
                },
            }),
        });
        const rrRes = await requestHttp(port2, {
            method: 'POST',
            path: '/api/chat/reroll',
            headers: hdrs2,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, msgIndex: 47 }),
        });
        assert.equal(rrRes.status, 200);
        for (let i = 0; i < 40 && !releaseLlm; i += 1) await new Promise((r) => setTimeout(r, 15));
        assert.ok(releaseLlm, 'LLM request must be in flight');
        const midState = JSON.parse((await requestHttp(port2, { path: '/api/state', headers: hdrs2 })).body).chatPersistence;
        assert.deepEqual(midState.arayaRecoverable, [], 'active direct reroll must suppress ARAYA lost-turn banner');
        releaseLlm();
        for (let i = 0; i < 40; i += 1) {
            const st = JSON.parse((await requestHttp(port2, { path: '/api/state', headers: hdrs2 })).body);
            if (!st.directGenerating) break;
            await new Promise((r) => setTimeout(r, 15));
        }
        const postState = JSON.parse((await requestHttp(port2, { path: '/api/state', headers: hdrs2 })).body).chatPersistence;
        assert.deepEqual(postState.arayaRecoverable, [], 'post-reroll settle window must keep suppressing transient ARAYA banner');
    } finally {
        if (releaseLlm) try { releaseLlm(); } catch (_) {}
        if (typeof srv2.closeAllConnections === 'function') srv2.closeAllConnections();
        if (typeof llmServer.closeAllConnections === 'function') llmServer.closeAllConnections();
        await new Promise((r) => srv2.close(r));
        await new Promise((r) => llmServer.close(r));
    }

    // 3) Native PC reroll suppresses transient N -> N-1 rollback alert while generating, then real drop triggers rollback
    const tok3 = 'tok-reroll-native';
    const journalPath3 = path.join(tmpDirPath, 'chat-journal-native.json');
    fs.writeFileSync(journalPath3, JSON.stringify({
        version: 1,
        entries: {
            'cha-seyeon::chat-1': {
                key: 'cha-seyeon::chat-1',
                chaId: 'cha-seyeon',
                charIndex: 0,
                charName: '⚔⚔ 세연세아',
                chatIndex: 0,
                chatId: 'chat-1',
                chatName: 'Chat 1',
                messageCount: 4,
                turnCount: 2,
                pcPersisted: true,
                updatedAt: 1000,
                chatObj: {
                    id: 'chat-1',
                    message: [
                        { role: 'user', chatId: 'u0', data: 'U0' },
                        { role: 'char', chatId: 'a0', data: 'A0' },
                        { role: 'user', chatId: 'u1', data: 'U1' },
                        { role: 'char', chatId: 'a1', data: 'A1' },
                    ],
                },
            },
        },
        dismissedRollbacks: {},
        dismissedAraya: {},
    }), 'utf8');
    const srv3 = relay.createRelayServer({
        token: tok3,
        chatJournalPath: journalPath3,
        configOverride: { activeProfileId: '', remoteDirectOnly: false },
    });
    await new Promise((r) => srv3.listen(0, '127.0.0.1', r));
    const port3 = srv3.address().port;
    const hdrs3 = { 'Content-Type': 'application/json', 'X-RisuStand-Token': tok3 };
    const nativePoll = (generating, msgs) => requestHttp(port3, {
        method: 'POST',
        path: '/api/pc/poll',
        headers: hdrs3,
        body: JSON.stringify({
            bridgeVersion: '2.0.0',
            generating,
            catalog: {
                pcActiveCharIndex: 0,
                pcActiveChatIndex: 0,
                characters: [{ index: 0, chaId: 'cha-seyeon', name: '⚔⚔ 세연세아', isPcActive: true, chats: [{ index: 0, id: 'chat-1', name: 'Chat 1', msgCount: msgs.length, turnCount: Math.floor(msgs.length / 2) }] }],
                modules: [],
                personas: [],
            },
            snapshot: {
                charIndex: 0,
                chatIndex: 0,
                charName: '⚔⚔ 세연세아',
                chatName: 'Chat 1',
                chatUuid: 'chat-1',
                isPcActive: true,
                totalMessages: msgs.length,
                messages: msgs.map((m, i) => ({ index: i, role: m.role, chatId: m.chatId, raw: m.data, html: m.data, text: m.data, images: [] })),
            },
        }),
    });
    try {
        const base4 = [
            { role: 'user', chatId: 'u0', data: 'U0' },
            { role: 'char', chatId: 'a0', data: 'A0' },
            { role: 'user', chatId: 'u1', data: 'U1' },
            { role: 'char', chatId: 'a1', data: 'A1' },
        ];
        await nativePoll(false, base4);
        const natRes = await requestHttp(port3, {
            method: 'POST',
            path: '/api/chat/reroll',
            headers: hdrs3,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, msgIndex: 3 }),
        });
        assert.equal(natRes.status, 200);
        assert.equal(JSON.parse(natRes.body).mode, 'native_risu');

        // PC picks up reroll_message, splices msg #3 (msgCount drops 4 -> 3) while generating: true
        await nativePoll(true, base4.slice(0, 3));
        const duringNative = JSON.parse((await requestHttp(port3, { path: '/api/state', headers: hdrs3 })).body).chatPersistence;
        assert.deepEqual(duringNative.rollbacks, [], 'native reroll splice while generating must not fire rollback alert');

        // PC finishes generating (back to 4 msgs)
        await nativePoll(false, base4);
        // Subsequent unexpected non-reroll drop (4 -> 2) MUST still trigger rollback detection
        await nativePoll(false, base4.slice(0, 2));
        const realRollback = JSON.parse((await requestHttp(port3, { path: '/api/state', headers: hdrs3 })).body).chatPersistence;
        assert.equal(realRollback.rollbacks.length, 1);
    } finally {
        if (typeof srv3.closeAllConnections === 'function') srv3.closeAllConnections();
        await new Promise((r) => srv3.close(r));
        try { fs.rmSync(tmpDirPath, { recursive: true, force: true }); } catch (_) {}
    }
});

test('detectForeignLanguageLeaksInKoreanProse and Two-Pass LangRepair catch & fix CJK, kana, and English leaks without false positives', async () => {
    // 1) Unit checks on detectForeignLanguageLeaksInKoreanProse & auditDraftWithDeterministicGuards
    const cjkAndGlued = relay.detectForeignLanguageLeaksInKoreanProse(
        '무릎을他的手 안에 붙잡고 그녀의 手를 끌어당겼다. 차가운 새벽 바람이 열린 창문을 스치며 방 안을 흔들었다.',
        { userText: '계속 진행.', charName: '이세희', personaName: '푸딩' }
    );
    assert.ok(cjkAndGlued.cjkLeaks.includes('他的手'));
    assert.ok(cjkAndGlued.cjkLeaks.includes('手'));

    const kanaLeak = relay.detectForeignLanguageLeaksInKoreanProse(
        '그녀の 손끝이 차가워진 채로 거친 바닥을 짚었다. 방 안은 말없이 조용히 식어 가고 있었다.',
        { userText: '계속.', charName: '이세희', personaName: '푸딩' }
    );
    assert.ok(kanaLeak.cjkLeaks.includes('の'));

    const enLeaks = relay.detectForeignLanguageLeaksInKoreanProse(
        '"……세아야. 엄마 here—" 그녀가 softly 숨을 내쉬었다. Suddenly 복도 쪽 문이 열렸고 방 안의 모든 소리가 멎은 채 정적이 내려앉았다.',
        { userText: '계속.', charName: '이세희', personaName: '푸딩' }
    );
    assert.ok(enLeaks.englishLeaks.includes('here'));
    assert.ok(enLeaks.englishLeaks.includes('softly'));
    assert.ok(enLeaks.englishLeaks.includes('Suddenly'));

    const enAudit = relay.auditDraftWithDeterministicGuards(
        '"……세아야. 엄마 here—" 그녀가 softly 숨을 내쉬었다. 창가의 푸른 빛이 방 안을 천천히 비추고 있었고 세 모녀의 시선이 문 쪽을 향했다.',
        { prevAssistantText: '', userText: '계속.', personaName: '푸딩', isRpMode: false }
    );
    assert.equal(enAudit.ok, false);
    assert.ok(enAudit.issues.some((it) => it.code === 'english_language_leak'));

    // 2) Clean Korean + allowed tokens must NOT trigger false positives
    const cleanText = [
        '그녀는 대인(大人)스럽게 웃으며 TV 앞 소파에 앉았다. iPhone 화면과 YouTube 알람, CCTV 경고등이 떴다.',
        '푸딩과 Alice가 서로를 바라보며 조용히 고개를 끄덕였다. Cafe 메뉴판도 놓여 있었다.',
        '<img cmd="yy negligee soft_missionary 2.png">',
        '<statusdata>\n📖 Leave HUD · 2025-05-14 04:52 · Room\n</statusdata>',
        '[ 05/14 (Wed) 04:52 | 아르주나 2층 | status text ]',
    ].join('\n\n');
    const cleanLeaks = relay.detectForeignLanguageLeaksInKoreanProse(cleanText, {
        userText: 'Cafe 앞에서 기다렸다.',
        charName: 'Alice',
        personaName: '푸딩',
    });
    assert.deepEqual(cleanLeaks.allLeaks, []);

    // 3) Two-Pass E2E: Pass 1 leaks English -> Pass 2 audit receives english_language_leak;
    //    when Pass 2 itself leaks CJK + English, a single surgical repair call fixes it while preserving HUD/img/status.
    const calls = [];
    const mockLlm = http.createServer((req, res) => {
        let body = '';
        req.on('data', (c) => { body += c; });
        req.on('end', () => {
            const parsed = JSON.parse(body);
            calls.push(parsed);
            const idx = calls.length;
            let content = '';
            if (idx === 1) {
                content = '"……세아야. 엄마 here—" 그녀가 조용히 숨을 고르며 방 안을 살폈다. 창가로 푸른 빛이 스며들었다.';
            } else if (idx === 2) {
                content = [
                    '그의 손이 무릎을他的手 아래로 눌렀다. "……세아야. 엄마 here—" 그녀가 창가를 바라보며 숨을 골랐다.',
                    '<img cmd="hh negligee soft_missionary 2.png">',
                    '<statusdata>\n📖 Leave HUD · 05:02 · 방\n</statusdata>',
                    '[ 05/14 (Wed) 05:02 | 아르주나 2층 | 계속 ]',
                ].join('\n\n');
            } else if (idx === 3) {
                content = [
                    '그의 손이 무릎을 그의 손 아래로 눌렀다. "……세아야. 엄마 여기 있어—" 그녀가 창가를 바라보며 숨을 골랐다.',
                    '<img cmd="hh negligee soft_missionary 2.png">',
                    '<statusdata>\n📖 Leave HUD · 05:02 · 방\n</statusdata>',
                    '[ 05/14 (Wed) 05:02 | 아르주나 2층 | 계속 ]',
                ].join('\n\n');
            } else {
                // Second chat turn: Pass 1 & Pass 2 both clean -> must only make 2 calls (no repair call)
                content = '방 안에는 얕은 숨소리만 남았다. 창가 너머로 새벽빛이 조금씩 번져 오기 시작했다.';
            }
            res.writeHead(200, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({ choices: [{ message: { content } }] }));
        });
    });
    await new Promise((r) => mockLlm.listen(0, '127.0.0.1', r));
    const llmPort = mockLlm.address().port;
    const tok = 'tok-lang-repair';
    const srv = relay.createRelayServer({
        token: tok,
        configOverride: {
            activeProfileId: 'p-lang',
            directPresetId: 'bundled:leave',
            directHistoryMode: 'chunked',
            directPipelineMode: 'two_pass',
            profiles: [{
                id: 'p-lang',
                name: 'LangMock',
                providerType: 'openai_compat',
                baseUrl: `http://127.0.0.1:${llmPort}/v1/chat/completions`,
                apiKey: 'sk-test',
                model: 'mock-model',
            }],
        },
    });
    await new Promise((r) => srv.listen(0, '127.0.0.1', r));
    const srvPort = srv.address().port;
    const hdrs = { 'X-RisuStand-Token': tok, 'Content-Type': 'application/json' };
    try {
        await requestHttp(srvPort, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({
                catalog: { characters: [{ index: 0, name: '이세희', chats: [{ index: 0, id: 'c0', name: 'Chat 1', msgCount: 1 }] }] },
                snapshot: {
                    charIndex: 0,
                    chatIndex: 0,
                    charName: '이세희',
                    chatName: 'Chat 1',
                    isPcActive: false,
                    charContext: { name: '이세희', personaName: '푸딩', desc: 'Scene.' },
                    messages: [{ index: 0, role: 'user', raw: '시작.' }],
                },
            }),
        });
        const send1 = await requestHttp(srvPort, {
            method: 'POST',
            path: '/api/chat/send',
            headers: hdrs,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, text: '계속.' }),
        });
        assert.equal(send1.status, 200);
        for (let i = 0; i < 80 && calls.length < 3; i += 1) await new Promise((r) => setTimeout(r, 20));
        assert.equal(calls.length, 3, 'Expected Pass 1 + Pass 2 + 1 surgical LangRepair call');
        const pass2Joined = calls[1].messages.map((m) => m.content).join('\n');
        assert.ok(pass2Joined.includes('english_language_leak'), 'Pass 2 must see Pass 1 english_language_leak audit');
        assert.ok(calls[2].messages[0].content.includes('SURGICAL LANGUAGE-PURITY REPAIR'));

        // Poll queued command to verify repaired text was committed with HUD/img/status intact
        await new Promise((r) => setTimeout(r, 50));
        const pollCmdRes = await requestHttp(srvPort, {
            method: 'POST',
            path: '/api/pc/poll',
            headers: hdrs,
            body: JSON.stringify({ supportsBatchCommands: true }),
        });
        const cmds = JSON.parse(pollCmdRes.body).commands || [];
        const appendCmd = cmds.find((c) => c && c.type === 'append_messages');
        assert.ok(appendCmd, 'Repaired reply must be queued to PC');
        const charMsg = appendCmd.payload.messages.find((m) => m.role === 'char');
        assert.ok(charMsg && charMsg.data.includes('엄마 여기 있어—'));
        assert.ok(!charMsg.data.includes('他的手') && !charMsg.data.includes('here—'));
        assert.ok(charMsg.data.includes('<img cmd="hh negligee soft_missionary 2.png">'));
        assert.ok(charMsg.data.includes('<statusdata>'));
        assert.ok(charMsg.data.includes('[ 05/14 (Wed) 05:02 | 아르주나 2층 | 계속 ]'));

        // Clean turn: Pass 1 & Pass 2 clean -> only 2 more LLM calls (total 5)
        const send2 = await requestHttp(srvPort, {
            method: 'POST',
            path: '/api/chat/send',
            headers: hdrs,
            body: JSON.stringify({ charIndex: 0, chatIndex: 0, text: '다음.' }),
        });
        assert.equal(send2.status, 200);
        for (let i = 0; i < 80 && calls.length < 5; i += 1) await new Promise((r) => setTimeout(r, 20));
        await new Promise((r) => setTimeout(r, 50));
        assert.equal(calls.length, 5, 'Clean Pass 2 must NOT trigger an extra LangRepair call');
    } finally {
        if (typeof srv.closeAllConnections === 'function') srv.closeAllConnections();
        if (typeof mockLlm.closeAllConnections === 'function') mockLlm.closeAllConnections();
        await new Promise((r) => srv.close(r));
        await new Promise((r) => mockLlm.close(r));
    }
});

test('chat-end plugin floating controls dock inside bubble/footer row and pinned floats stay within chat column', async () => {
    const server = relay.createRelayServer({ token: 'float-dock-token' });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    const { port } = server.address();
    try {
        const res = await requestHttp(port, { path: '/' });
        assert.equal(res.status, 200);
        const html = res.body;

        assert.ok(html.includes('.rs-bubble-footer-row'));
        assert.ok(html.includes('.rs-chat-end-float.is-in-bubble'));
        assert.ok(html.includes('.rs-chat-end-float.is-in-footer-row'));
        assert.ok(html.includes('--rs-nav-w'));
        assert.ok(html.includes('--rs-chat-col-w'));
        assert.ok(html.includes('function resolveChatEndFloatHost('));

        const scriptMatch = html.match(/<script>([\s\S]*?)<\/script>/);
        assert.ok(scriptMatch);
        new vm.Script(scriptMatch[1], { filename: 'webapp-float-dock.js' });

        const fnMatch = scriptMatch[1].match(/function resolveChatEndFloatHost\(\)\s*\{[\s\S]*?\n  \}/);
        assert.ok(fnMatch, 'resolveChatEndFloatHost function must be present');

        const mkNode = (id, cls = [], children = []) => ({
            id,
            classList: { contains: (c) => cls.includes(c) },
            children,
        });

        const runResolve = ({ bookMode = false, tabChat = null, bookColumns = null }) => {
            const ctx = {
                isBookMode: () => bookMode,
                document: {
                    getElementById: (id) => {
                        if (id === 'tab-chat') return tabChat;
                        if (id === 'bookColumns') return bookColumns;
                        return null;
                    },
                },
            };
            const out = vm.runInNewContext(`${fnMatch[0]}\nresolveChatEndFloatHost();`, ctx);
            return {
                hostId: out && out.hostEl ? out.hostEl.id : null,
                inBubble: Boolean(out && out.inBubble),
                inFooterRow: Boolean(out && out.inFooterRow),
            };
        };

        // 1. Char bubble with .rs-bubble-footer-row
        const footerRow1 = mkNode('footer1', ['rs-bubble-footer-row']);
        const charBubble1 = mkNode('cb1', ['msg-bubble'], [footerRow1]);
        const tab1 = {
            id: 'tab-chat',
            querySelectorAll: (sel) => (sel === '.msg-wrap.char > .msg-bubble' ? [charBubble1] : [charBubble1]),
        };
        assert.deepEqual(runResolve({ tabChat: tab1 }), {
            hostId: 'footer1',
            inBubble: true,
            inFooterRow: true,
        });

        // 2. Char bubble without .rs-bubble-footer-row
        const charBubble2 = mkNode('cb2', ['msg-bubble'], [mkNode('other', ['msg-txt'])]);
        const tab2 = {
            id: 'tab-chat',
            querySelectorAll: (sel) => (sel === '.msg-wrap.char > .msg-bubble' ? [charBubble2] : [charBubble2]),
        };
        assert.deepEqual(runResolve({ tabChat: tab2 }), {
            hostId: 'cb2',
            inBubble: true,
            inFooterRow: false,
        });

        // 3. Trailing user bubble after char bubble (prefers char bubble)
        const charBubble3 = mkNode('cb3', ['msg-bubble'], []);
        const userBubble3 = mkNode('ub3', ['msg-bubble'], []);
        const tab3 = {
            id: 'tab-chat',
            querySelectorAll: (sel) => {
                if (sel === '.msg-wrap.char > .msg-bubble') return [charBubble3];
                if (sel === '.msg-wrap > .msg-bubble') return [charBubble3, userBubble3];
                return [];
            },
        };
        assert.deepEqual(runResolve({ tabChat: tab3 }), {
            hostId: 'cb3',
            inBubble: true,
            inFooterRow: false,
        });

        // 4. Empty chat fallback to #tab-chat
        const tabEmpty = {
            id: 'tab-chat',
            querySelectorAll: () => [],
        };
        assert.deepEqual(runResolve({ tabChat: tabEmpty }), {
            hostId: 'tab-chat',
            inBubble: false,
            inFooterRow: false,
        });

        // 5. Book mode (#bookColumns)
        const bookCols = mkNode('bookColumns', ['book-columns']);
        assert.deepEqual(runResolve({ bookMode: true, tabChat: tab1, bookColumns: bookCols }), {
            hostId: 'bookColumns',
            inBubble: false,
            inFooterRow: false,
        });
    } finally {
        await new Promise((r) => server.close(r));
    }
});
