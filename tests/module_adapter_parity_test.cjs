'use strict';

// RisuAI parity of the backend module (Lua) adapter: host APIs Lightboard relies on,
// generateImage semantics, the display pass order (Lua editDisplay before display regex),
// display-pass lorebooks, and the display pass never clobbering a running turn.

const test = require('node:test');
const assert = require('node:assert/strict');

const { evalPresetCbs } = require('../risustand-relay-server.js');
const { createModuleAdapter } = require('../risustand-module-adapter.cjs');

function luaModule({ id, name = id, lowLevelAccess = true, code, regex = [], lorebook = undefined }) {
    const mod = {
        id,
        name,
        lowLevelAccess,
        trigger: [{ effect: [{ type: 'triggerlua', code }] }],
        regex,
    };
    if (lorebook) mod.lorebook = lorebook;
    return mod;
}

function baseChar() {
    return { chaId: 'c1', name: 'Hina', desc: 'A student.', chats: [], additionalAssets: [], emotionImages: [] };
}

function baseChat(messages) {
    return { id: 'chat-1', name: 'Chat 1', scriptstate: {}, localLore: [], message: messages };
}

test('Lua host APIs used by Lightboard: persona description, character name, token estimate', async () => {
    const mod = luaModule({
        id: 'probe',
        code: `
        onButtonClick = async(function(tid, code)
            setChatVar(tid, 'persona', getPersonaDescription(tid))
            setChatVar(tid, 'cname', getCharacterName(tid))
            setChatVar(tid, 'tok', tostring(getTokens(tid, 'hello world 안녕'):await()))
            return true
        end)
        `,
    });
    const adapter = createModuleAdapter({ evalCbs: evalPresetCbs });
    try {
        const res = await adapter.runInteraction({
            charIndex: 0,
            chatIndex: 0,
            charObj: baseChar(),
            chatObj: baseChat([{ role: 'char', data: 'hi', chatId: 'm0' }]),
            modulesOverride: [mod],
            personaName: 'Mina',
            personaPrompt: 'Mina is a quiet photographer.',
            kind: 'button',
            code: 'probe',
        });
        const vars = res.chatObj.scriptstate;
        assert.equal(vars.$persona, 'Mina is a quiet photographer.');
        assert.equal(vars.$cname, 'Hina');
        assert.ok(Number(vars.$tok) > 0, `getTokens must return a positive count, got ${vars.$tok}`);
    } finally {
        adapter.dispose();
    }
});

test('generateImage follows RisuAI: nothing without low-level access, alertError + error string on failure, inlay token on success', async () => {
    const notices = [];
    let failNext = false;
    const adapter = createModuleAdapter({
        evalCbs: evalPresetCbs,
        onTriggerNotice: (n) => notices.push(n),
        imageProvider: {
            generateInlay: async ({ positive }) => {
                if (failNext) throw new Error('NovelAI API 키가 설정되지 않았습니다.');
                return { inlayToken: `{{inlay::img-${positive}}}` };
            },
        },
    });
    const code = `
        onButtonClick = async(function(tid, code)
            local img = generateImage(tid, 'pos', 'neg'):await()
            if img == nil then
                setChatVar(tid, 'img', 'NIL')
            else
                setChatVar(tid, 'img', img)
            end
            return true
        end)
    `;
    const run = (mod) => adapter.runInteraction({
        charIndex: 0,
        chatIndex: 0,
        charObj: baseChar(),
        chatObj: baseChat([{ role: 'char', data: 'hi', chatId: 'm0' }]),
        modulesOverride: [mod],
        kind: 'button',
        code: 'go',
    });
    try {
        const noLow = await run(luaModule({ id: 'img-nolow', lowLevelAccess: false, code }));
        assert.equal(noLow.chatObj.scriptstate.$img, 'NIL', 'without low-level access generateImage returns nothing');
        assert.equal(notices.length, 0);

        const ok = await run(luaModule({ id: 'img-ok', code }));
        assert.equal(ok.chatObj.scriptstate.$img, '{{inlay::img-pos}}');
        assert.equal(notices.length, 0);

        failNext = true;
        const failed = await run(luaModule({ id: 'img-fail', code }));
        assert.match(failed.chatObj.scriptstate.$img, /^Error: NovelAI API 키가/);
        assert.equal(notices.length, 1, 'a failed generation must be surfaced to the user');
        assert.equal(notices[0].kind, 'alert_error');
        assert.match(notices[0].message, /NovelAI API 키가 설정되지 않았습니다/);
    } finally {
        adapter.dispose();
    }
});

function fakeHostRpc(handlers) {
    return {
        isConnected: () => true,
        invoke: async (op, args) => {
            const h = handlers[op];
            if (!h) throw new Error(`unexpected rpc ${op}`);
            return h(...(args || []));
        },
    };
}

test('Display pass runs Lua editDisplay on the stored message before the display regex (RisuAI order) and reads module lorebooks', async () => {
    // Lightboard-style: Lua renders <x-node>…</x-node> into markup that contains <x-icon />;
    // the regex turns <x-icon /> into an svg and hides any <x-node> the Lua did not render.
    const displayMod = luaModule({
        id: 'disp',
        code: `
        listenEdit('editDisplay', function(tid, data, meta)
            local books = getLoreBooks(tid, 'disp-label')
            local label = (books and books[1] and books[1].content) or 'NO_LORE'
            return (data:gsub('<x%-node>(.-)</x%-node>', function(inner)
                return '<div class="rendered" data-label="' .. label .. '"><x-icon />' .. inner .. '</div>'
            end))
        end)
        `,
        regex: [
            { comment: 'Hide Unparsed', type: 'editdisplay', in: '<x-node>[\\s\\S]*?</x-node>', out: '', flag: 'g' },
            { comment: 'Icon', type: 'editdisplay', in: '<x-icon />', out: '<svg class="icon"></svg>', flag: 'g' },
        ],
        lorebook: [{ comment: 'disp-label', key: '', content: 'FROM_LORE' }],
    });
    const slimMod = { ...displayMod };
    delete slimMod.lorebook; // the display bundle omits module lorebooks
    const charObj = baseChar();
    const chatObj = baseChat([
        { role: 'char', data: 'Before <x-node>filled</x-node> after', chatId: 'm0' },
        { role: 'user', data: 'plain text', chatId: 'm1' },
    ]);
    const adapter = createModuleAdapter({
        evalCbs: evalPresetCbs,
        hostRpc: fakeHostRpc({
            'db.getDisplayLuaBundle': () => ({
                charObj,
                chatObj,
                modules: [slimMod],
                globalChatVariables: {},
                globalDisplayScripts: [
                    { comment: 'Global', type: 'editdisplay', in: 'after', out: 'AFTER_GLOBAL', flag: 'g' },
                ],
            }),
            'db.getActiveModules': () => ({ modules: [displayMod], globalChatVariables: {} }),
        }),
    });
    try {
        const snap = {
            charIndex: 0,
            chatIndex: 0,
            totalMessages: 2,
            messages: [
                // html as the bridge produced it: the display regex already hid the node.
                { index: 0, role: 'char', chatId: 'm0', raw: 'Before <x-node>filled</x-node> after', html: 'Before  AFTER_GLOBAL' },
                { index: 1, role: 'user', chatId: 'm1', raw: 'plain text', html: 'plain text' },
            ],
        };
        const res = await adapter.runDisplayLuaForSnapshot(snap);
        assert.ok(res && res.htmlByIndex, 'display pass must produce html');
        const html = res.htmlByIndex[0];
        assert.ok(html.includes('<div class="rendered" data-label="FROM_LORE">'), `Lua must see the raw node and the module lorebook: ${html}`);
        assert.ok(html.includes('<svg class="icon"></svg>filled'), `display regex must run on the Lua output: ${html}`);
        assert.ok(!html.includes('<x-icon'), html);
        assert.ok(html.includes('AFTER_GLOBAL'), `global display regex must be re-applied: ${html}`);
        assert.equal(Object.prototype.hasOwnProperty.call(res.htmlByIndex, 1), false, 'messages the Lua leaves alone keep the bridge html');
    } finally {
        adapter.dispose();
    }
});

test('A display pass that overlaps a turn start never clobbers the turn context', async () => {
    let releaseBundle;
    const bundleGate = new Promise((r) => { releaseBundle = r; });
    const mod = luaModule({
        id: 'race',
        code: `
        listenEdit('editDisplay', function(tid, data, meta)
            return data .. ' [D]'
        end)
        `,
    });
    const charObj = baseChar();
    const chatObj = baseChat([{ role: 'char', data: 'hello', chatId: 'm0' }]);
    const adapter = createModuleAdapter({
        evalCbs: evalPresetCbs,
        hostRpc: fakeHostRpc({
            'db.getDisplayLuaBundle': async () => {
                await bundleGate;
                return { charObj, chatObj, modules: [mod], globalChatVariables: {} };
            },
        }),
    });
    try {
        const snap = { charIndex: 0, chatIndex: 0, totalMessages: 1, messages: [{ index: 0, role: 'char', chatId: 'm0', raw: 'hello', html: 'hello' }] };
        const displayPromise = adapter.runDisplayLuaForSnapshot(snap);
        await new Promise((r) => setImmediate(r));
        // A turn starts while the display pass is still fetching its metadata.
        await adapter.prepareTurn({ charIndex: 0, chatIndex: 0, charObj, chatObj, modulesOverride: [mod] });
        releaseBundle();
        const displayRes = await displayPromise;
        assert.equal(displayRes, null, 'the display pass yields to the running turn');

        // The turn context is still the turn's: edit handlers still run against it.
        const out = await adapter.runEditPhase('editDisplay', 'turn text');
        assert.equal(out, 'turn text [D]');
        adapter.endTurn();

        // Once the turn ended, the display pass runs normally again.
        const after = await adapter.runDisplayLuaForSnapshot(snap);
        assert.ok(after && after.htmlByIndex && after.htmlByIndex[0] === 'hello [D]');
    } finally {
        adapter.dispose();
    }
});
