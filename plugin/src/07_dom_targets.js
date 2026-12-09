// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
        async function readSafeElementText(el) {
            if (!el) return '';
            for (const fn of ['getTextContent', 'getInnerText']) {
                if (typeof el[fn] === 'function') {
                    try {
                        const v = await el[fn]();
                        if (typeof v === 'string') return v;
                    } catch (_) {}
                }
            }
            if (typeof el.getInnerHTML === 'function') {
                try {
                    const html = await el.getInnerHTML();
                    if (typeof html === 'string') {
                        return html
                            .replace(/<br\s*\/?>/gi, '\n')
                            .replace(/<[^>]+>/g, '')
                            .replace(/&nbsp;/gi, ' ')
                            .replace(/&amp;/gi, '&')
                            .replace(/&lt;/gi, '<')
                            .replace(/&gt;/gi, '>')
                            .replace(/&quot;/gi, '"')
                            .replace(/&#39;/gi, "'");
                    }
                } catch (_) {}
            }
            return '';
        }

        async function findSafePcAlertModal() {
            if (!rootDoc || typeof rootDoc.querySelector !== 'function') return null;
            try {
                const card = await rootDoc.querySelector('.bg-darkbg.break-any.rounded-md');
                if (!card) return null;

                const h2 = await card.querySelector('h2');
                const heading = h2 ? (await readSafeElementText(h2)).trim() : '';
                if (heading !== '' && heading !== 'Error') return null;

                if (typeof card.querySelector === 'function') {
                    const interactive = await card.querySelector('input, iframe, select');
                    if (interactive) return null;
                }

                const mainSpan = (await card.querySelector('span.whitespace-pre-wrap')) || (await card.querySelector('.chattext.prose'));
                const msg = mainSpan ? (await readSafeElementText(mainSpan)).trim() : '';
                const subSpan = await card.querySelector('span.text-sm');
                const submsg = subSpan ? (await readSafeElementText(subSpan)).trim() : '';
                const combinedMsg = submsg ? `${msg}\n\n${submsg}` : msg;
                if (!combinedMsg.trim()) return null;

                let okBtn = null;
                if (typeof card.querySelectorAll === 'function') {
                    const btns = await unwrapArray(await card.querySelectorAll('button'));
                    for (const btn of btns) {
                        const txt = (await readSafeElementText(btn)).trim().toUpperCase();
                        if (txt === 'OK') {
                            okBtn = btn;
                            break;
                        }
                    }
                }
                if (!okBtn) return null;

                return {
                    heading,
                    message: combinedMsg,
                    okBtn,
                    sig: `${heading}|${combinedMsg}`,
                };
            } catch (_) {
                return null;
            }
        }

        async function pollPcNativeAlert() {
            const modal = await findSafePcAlertModal();
            if (!modal) {
                lastPcAlertSig = '';
                return null;
            }
            if (modal.sig === lastPcAlertSig) return null;
            lastPcAlertSig = modal.sig;
            return {
                id: makeUuid(),
                at: Date.now(),
                kind: modal.heading === 'Error' ? 'alert_error' : 'notice',
                title: modal.heading === 'Error' ? 'Error' : '',
                message: modal.message,
                source: 'pc_alert',
            };
        }

        async function runBotTrigger(cIdx, chIdx, triggerName, promptAnswers = [], opts = {}) {
            const charObj = await risuai.getCharacterFromIndex(cIdx);
            const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
            if (!charObj || !chatObj) {
                return { kind: 'error', message: '캐릭터 또는 채팅방을 찾을 수 없습니다.' };
            }
            if (!chatObj.scriptstate || typeof chatObj.scriptstate !== 'object') {
                chatObj.scriptstate = {};
            }

            let db = null;
            let enabledModules = [];
            try {
                db = await risuai.getDatabase(['modules', 'enabledModules', 'personas', 'selectedPersona', 'globalChatVariables']);
                if (db && Array.isArray(db.modules)) {
                    const enSet = new Set([
                        ...(Array.isArray(db.enabledModules) ? db.enabledModules.map(String) : []),
                        ...(Array.isArray(chatObj.modules) ? chatObj.modules.map(String) : []),
                    ]);
                    enabledModules = db.modules.filter((m) => m && enSet.has(String(m.id)));
                }
            } catch (_) {}

            let pcCharIdx = -1;
            try { pcCharIdx = await risuai.getCurrentCharacterIndex(); } catch (_) {}

            // Layer 1: Try native RisuAI API or live DOM click if available on active PC chat
            if (!opts.skipNativeLayer1 && typeof risuai.runTrigger === 'function' && cIdx === pcCharIdx) {
                try {
                    await risuai.runTrigger(triggerName);
                    lastSnapSig = '';
                    return { kind: 'ok' };
                } catch (_) {}
            }

            // Collect non-Lua manual triggers and isolated Lua trigger code groups
            const luaGroups = [];
            const allTriggers = [];
            const extractLuaCodes = (trList) => {
                const codes = [];
                for (const tr of trList || []) {
                    if (!tr || !Array.isArray(tr.effect)) continue;
                    for (const ef of tr.effect) {
                        if (ef && ef.type === 'triggerlua' && ef.code) {
                            codes.push(String(ef.code));
                        }
                    }
                }
                return codes;
            };
            if (Array.isArray(charObj.triggerscript)) {
                allTriggers.push(...charObj.triggerscript);
                const charLua = extractLuaCodes(charObj.triggerscript);
                if (charLua.length) luaGroups.push({ source: charObj.name || 'character', codes: charLua });
            }
            for (const m of enabledModules) {
                if (m && Array.isArray(m.trigger)) {
                    allTriggers.push(...m.trigger);
                    const modLua = extractLuaCodes(m.trigger);
                    if (modLua.length) luaGroups.push({ source: m.name || m.id || 'module', codes: modLua });
                }
            }

            // Layer 2: Non-Lua manual trigger matching comment/name
            for (const tr of allTriggers) {
                if (!tr || tr.type !== 'manual') continue;
                if (tr.comment === triggerName || tr.id === triggerName) {
                    let applied = false;
                    for (const ef of tr.effect || []) {
                        if (!ef) continue;
                        if ((ef.type === 'setvar' || ef.type === 'v2SetVar') && ef.var) {
                            const key = String(ef.var).startsWith('$') ? String(ef.var).slice(1) : String(ef.var);
                            if (ef.operator === '+=') {
                                chatObj.scriptstate['$' + key] = String((Number(chatObj.scriptstate['$' + key]) || 0) + (Number(ef.value) || 0));
                            } else if (ef.operator === '-=') {
                                chatObj.scriptstate['$' + key] = String((Number(chatObj.scriptstate['$' + key]) || 0) - (Number(ef.value) || 0));
                            } else {
                                chatObj.scriptstate['$' + key] = String(ef.value ?? '');
                            }
                            applied = true;
                        }
                    }
                    if (applied) {
                        await writeChatVerified(cIdx, chIdx, chatObj, charObj);
                        return { kind: 'ok' };
                    }
                }
            }

            // Layer 3: Execute Lua trigger script groups independently
            if (!luaGroups.length) {
                if (cIdx === pcCharIdx && rootDoc) {
                    try {
                        const el = await rootDoc.querySelector(`[risu-trigger="${String(triggerName).replace(/"/g, '\\"')}"]`);
                        if (el && typeof el.click === 'function') {
                            await el.click();
                            lastSnapSig = '';
                            return { kind: 'ok' };
                        }
                    } catch (_) {}
                }
                return { kind: 'error', message: `트리거 '${triggerName}' 를 실행할 스크립트를 찾지 못했습니다.` };
            }

            let dirty = false;
            const notices = [];
            let promptCursor = 0;
            const answers = Array.isArray(promptAnswers) ? promptAnswers : [];
            const globalVars = {
                ...(db && db.globalChatVariables ? db.globalChatVariables : {}),
                ...(chatObj.useLocallySetGlobalVariables && chatObj.GLGlobalVariables ? chatObj.GLGlobalVariables : {}),
            };
            let personaName = 'User';
            if (db && Array.isArray(db.personas)) {
                const per = db.personas[db.selectedPersona || 0];
                if (per && per.name) personaName = per.name;
            }

            const luaValueToJs = (val, depth = 0) => {
                if (val === null || val === undefined || depth > 12) return null;
                if (val instanceof LuaTable) {
                    const arrLen = val.length();
                    if (arrLen > 0 && arrLen === val.map.size) {
                        const arr = [];
                        for (let i = 1; i <= arrLen; i++) arr.push(luaValueToJs(val.get(i), depth + 1));
                        return arr;
                    }
                    const obj = {};
                    for (const [k, v] of val.map.entries()) {
                        obj[String(k)] = luaValueToJs(v, depth + 1);
                    }
                    return obj;
                }
                return val;
            };

            const hostApi = {
                getChatVar: (_tid, k) => {
                    const clean = String(k || '').replace(/^\$/, '');
                    const key = '$' + clean;
                    if (!Object.prototype.hasOwnProperty.call(chatObj.scriptstate, key)) return null;
                    const v = chatObj.scriptstate[key];
                    return typeof v === 'object' && v !== null ? toLuaValue(v) : v;
                },
                getState: (_tid, k) => {
                    const clean = String(k || '').replace(/^\$/, '');
                    const key = '$' + clean;
                    if (!Object.prototype.hasOwnProperty.call(chatObj.scriptstate, key)) return null;
                    const v = chatObj.scriptstate[key];
                    if (typeof v === 'object' && v !== null) return toLuaValue(v);
                    if (typeof v === 'string' && ((v.startsWith('{') && v.endsWith('}')) || (v.startsWith('[') && v.endsWith(']')))) {
                        try { return toLuaValue(JSON.parse(v)); } catch (_) {}
                    }
                    return v;
                },
                setChatVar: (_tid, k, v) => {
                    const clean = String(k || '').replace(/^\$/, '');
                    if (v === null || v === undefined) chatObj.scriptstate['$' + clean] = '';
                    else if (v instanceof LuaTable) chatObj.scriptstate['$' + clean] = JSON.stringify(luaValueToJs(v));
                    else chatObj.scriptstate['$' + clean] = String(v);
                    dirty = true;
                },
                setState: (_tid, k, v) => {
                    const clean = String(k || '').replace(/^\$/, '');
                    const key = '$' + clean;
                    if (v === null || v === undefined) delete chatObj.scriptstate[key];
                    else chatObj.scriptstate[key] = luaValueToJs(v);
                    dirty = true;
                },
                getGlobalVar: (_tid, k) => {
                    const key = String(k || '');
                    if (Object.prototype.hasOwnProperty.call(globalVars, key)) return globalVars[key];
                    if (Object.prototype.hasOwnProperty.call(globalVars, 'toggle_' + key)) return globalVars['toggle_' + key];
                    return null;
                },
                listenEdit: () => {},
                getName: () => charObj.name || 'Character',
                getPersonaName: () => personaName,
                getFullChat: () => {
                    const list = Array.isArray(chatObj.message) ? chatObj.message : [];
                    return toLuaValue(list.map((m) => ({ role: m.role || 'char', data: String(m.data || '') })));
                },
                getChat: (_tid, idx) => {
                    const list = Array.isArray(chatObj.message) ? chatObj.message : [];
                    const m = list[Number(idx)];
                    return m ? toLuaValue({ role: m.role || 'char', data: String(m.data || '') }) : null;
                },
                getChatLength: () => (Array.isArray(chatObj.message) ? chatObj.message.length : 0),
                setChat: (_tid, idx, data) => {
                    if (!Array.isArray(chatObj.message)) chatObj.message = [];
                    const i = Number(idx);
                    if (i >= 0 && chatObj.message[i]) {
                        chatObj.message[i].data = String(data ?? '');
                        dirty = true;
                    }
                },
                addChat: (_tid, role, data) => {
                    if (!Array.isArray(chatObj.message)) chatObj.message = [];
                    chatObj.message.push({ role: role === 'user' ? 'user' : 'char', data: String(data ?? ''), time: Date.now() });
                    dirty = true;
                },
                removeChat: (_tid, idx) => {
                    if (!Array.isArray(chatObj.message)) return;
                    const i = Number(idx);
                    if (i >= 0 && i < chatObj.message.length) {
                        chatObj.message.splice(i, 1);
                        dirty = true;
                    }
                },
                getAuthorsNote: () => String(chatObj.note || ''),
                setAuthorsNote: (_tid, note) => { chatObj.note = String(note ?? ''); dirty = true; },
                getLoreBooks: () => toLuaValue([]),
                upsertLocalLoreBook: () => {},
                reloadDisplay: () => { dirty = true; },
                reloadChat: () => { dirty = true; },
                stopChat: () => {},
                alertNormal: (_tid, msg) => { notices.push({ kind: 'notice', message: String(msg ?? '') }); },
                alertError: (_tid, msg) => { notices.push({ kind: 'error', message: String(msg ?? '') }); },
                alertConfirm: (_tid, msg) => {
                    if (promptCursor < answers.length) return answers[promptCursor++] === '0';
                    throw new LuaPromptPause({
                        kind: 'prompt_select',
                        message: String(msg ?? '계속할까요?'),
                        options: ['확인', '취소'],
                        trigger: triggerName,
                        charIndex: cIdx,
                        chatIndex: chIdx,
                        answersSoFar: answers.slice(),
                    });
                },
                alertInput: (_tid, msg) => {
                    if (promptCursor < answers.length) return String(answers[promptCursor++] ?? '');
                    throw new LuaPromptPause({
                        kind: 'prompt_input',
                        message: String(msg ?? '값을 입력하세요'),
                        options: [],
                        trigger: triggerName,
                        charIndex: cIdx,
                        chatIndex: chIdx,
                        answersSoFar: answers.slice(),
                    });
                },
                alertSelect: (_tid, options, msg) => {
                    if (promptCursor < answers.length) return String(answers[promptCursor++] ?? '0');
                    throw new LuaPromptPause({
                        kind: 'prompt_select',
                        message: String(msg ?? '항목을 선택하세요'),
                        options: luaTableToArray(options),
                        trigger: triggerName,
                        charIndex: cIdx,
                        chatIndex: chIdx,
                        answersSoFar: answers.slice(),
                    });
                },
            };

            let ran = false;
            let lastLuaErr = null;
            for (const grp of luaGroups) {
                try {
                    const res = await executeRisuLuaTrigger(grp.codes, triggerName, hostApi);
                    if (res.pause) {
                        return res.pause;
                    }
                    if (res.ran) {
                        ran = true;
                        if (!opts.runAllGroups) break;
                    }
                } catch (err) {
                    lastLuaErr = err;
                }
            }
            if (!ran) {
                if (opts.quietMissing) {
                    return { kind: 'ok' };
                }
                if (lastLuaErr) {
                    return { kind: 'error', message: `트리거 오류: ${lastLuaErr && lastLuaErr.message ? lastLuaErr.message : String(lastLuaErr)}` };
                }
                return { kind: 'error', message: `트리거 함수 '${triggerName}' 를 찾지 못했습니다.` };
            }
            if (dirty) {
                await writeChatVerified(cIdx, chIdx, chatObj, charObj);
            }
            if (notices.length) {
                const lastNotice = notices[notices.length - 1];
                return {
                    kind: notices.some((n) => n.kind === 'error') ? 'alert_error' : 'notice',
                    message: lastNotice.message,
                    notices: notices.map((n) => ({ message: n.message, isError: n.kind === 'error' })),
                };
            }
            return { kind: 'ok' };
        }
    
        function applyTargetSelection(nextChar, nextChat) {
            if (!Number.isInteger(nextChar) || nextChar < 0) return false;
            viewCharIndex = nextChar;
            viewChatIndex = Number.isInteger(nextChat) && nextChat >= 0 ? nextChat : 0;
            lastSnapSig = '';
            lastCatalogSig = '';
            pendingForcePoll = true;
            setTimeout(() => pollOnce(true), 40);
            void (async () => {
                try {
                    const pcCharIdx = await risuai.getCurrentCharacterIndex();
                    if (viewCharIndex === pcCharIdx) {
                        const charObj = await risuai.getCharacterFromIndex(viewCharIndex);
                        if (charObj && Array.isArray(charObj.chats) && viewChatIndex < charObj.chats.length && charObj.chatPage !== viewChatIndex) {
                            charObj.chatPage = viewChatIndex;
                            await risuai.setCharacterToIndex(viewCharIndex, charObj);
                        }
                    }
                } catch (_) {}
            })();
            return true;
        }

        async function handleCommand(cmd) {
            const type = cmd.type;
            const p = cmd.payload || {};
    
            if (type === 'sync_chat' || type === 'sync_all') {
                lastSnapSig = '';
                lastCatalogSig = '';
                pendingForcePoll = true;
                setTimeout(() => pollOnce(true), 80);
                return;
            }
    
            if (type === 'select_target') {
                applyTargetSelection(Number(p.charIndex), Number(p.chatIndex));
                return;
            }
    
            if (type === 'create_chat') {
                const cIdx = Number(p.charIndex);
                if (Number.isNaN(cIdx) || cIdx < 0) return;
                const charObj = await risuai.getCharacterFromIndex(cIdx);
                if (!charObj) return;
                if (!Array.isArray(charObj.chats)) charObj.chats = [];
                const newName = String(p.name || '').trim() || `New Chat ${charObj.chats.length + 1}`;
                charObj.chats.unshift({
                    message: [],
                    note: '',
                    name: newName,
                    localLore: [],
                    fmIndex: -1,
                    scriptstate: {},
                    id: makeUuid(),
                });
                charObj.chatPage = 0;
                const persistInfo = await writeCharacterVerified(cIdx, charObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: 0,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'create_chat',
                    chatObj: charObj.chats[0],
                });
                viewCharIndex = cIdx;
                viewChatIndex = 0;
                lastSnapSig = '';
                lastCatalogSig = '';
                setTimeout(() => pollOnce(true), 150);
                return;
            }

            if (type === 'delete_chat' || type === 'branch_chat') {
                const reportChatOpError = (message) => {
                    lastStatus = `⚠️ ${message}`;
                    pendingTriggerEvent = { id: makeUuid(), at: Date.now(), kind: 'error', message };
                    lastSnapSig = '';
                    lastCatalogSig = '';
                    setTimeout(() => pollOnce(true), 120);
                };
                const opLabel = type === 'delete_chat' ? '채팅방 삭제' : '채팅 분기';
                try {
                    const cIdx = Number(p.charIndex);
                    if (!Number.isInteger(cIdx) || cIdx < 0) return;
                    const charObj = await risuai.getCharacterFromIndex(cIdx);
                    if (!charObj || !Array.isArray(charObj.chats) || !charObj.chats.length) {
                        reportChatOpError(`${opLabel} 실패: 캐릭터를 찾을 수 없습니다.`);
                        return;
                    }
                    // Resolve by chat id first so a stale index (list changed meanwhile) never hits the wrong room.
                    const wantId = String(p.chatId || '').trim();
                    let chIdx = -1;
                    if (wantId) {
                        chIdx = charObj.chats.findIndex((c) => c && String(c.id || '') === wantId);
                    } else {
                        const hinted = Number(p.chatIndex);
                        if (Number.isInteger(hinted) && hinted >= 0 && hinted < charObj.chats.length) chIdx = hinted;
                    }
                    if (chIdx < 0) {
                        reportChatOpError(`${opLabel} 실패: 대상 채팅방을 찾을 수 없습니다. 목록을 새로고침해 주세요.`);
                        return;
                    }
                    const cid = String(charObj.chaId || cIdx);
                    const srcChat = charObj.chats[chIdx];
                    const srcChatKey = String((srcChat && srcChat.id) || chIdx);

                    if (type === 'delete_chat') {
                        if (charObj.chats.length <= 1) {
                            reportChatOpError('채팅방 삭제 실패: 마지막 남은 채팅방은 삭제할 수 없습니다.');
                            return;
                        }
                        const prevPage = typeof charObj.chatPage === 'number' ? charObj.chatPage : 0;
                        charObj.chats.splice(chIdx, 1);
                        let nextPage = prevPage;
                        if (prevPage > chIdx) nextPage = prevPage - 1;
                        else if (prevPage === chIdx) nextPage = Math.min(chIdx, charObj.chats.length - 1);
                        charObj.chatPage = Math.max(0, Math.min(nextPage, charObj.chats.length - 1));
                        await writeCharacterVerified(cIdx, charObj);
                        if (srcChat && srcChat.id) {
                            try { await clearChatWalForChar(cid, [String(srcChat.id)]); } catch (_) {}
                            unpersistedChars.delete(makeChatWalKey(cid, String(srcChat.id)));
                        }
                        unpersistedChars.delete(cid);
                        const swPrefix = `${cid}:${srcChatKey}:`;
                        let swDirty = false;
                        for (const k of Object.keys(swipeHistory)) {
                            if (k.startsWith(swPrefix)) { delete swipeHistory[k]; swDirty = true; }
                        }
                        if (swDirty) await saveSwipeHistory();
                        if (viewCharIndex === cIdx) {
                            if (viewChatIndex === chIdx) viewChatIndex = charObj.chatPage;
                            else if (viewChatIndex > chIdx) viewChatIndex -= 1;
                        }
                    } else {
                        const msgs = Array.isArray(srcChat && srcChat.message) ? srcChat.message : [];
                        const mIdx = Number(p.msgIndex);
                        if (!Number.isInteger(mIdx) || mIdx < 0 || mIdx >= msgs.length) {
                            reportChatOpError('채팅 분기 실패: 분기 지점 메시지를 찾을 수 없습니다.');
                            return;
                        }
                        const branch = JSON.parse(JSON.stringify(srcChat));
                        branch.message = branch.message.slice(0, mIdx + 1);
                        branch.id = makeUuid();
                        const baseName = String((srcChat && srcChat.name) || `Chat ${chIdx + 1}`);
                        branch.name = String(p.name || '').trim() || `${baseName} · 분기 #${mIdx + 1}`;
                        charObj.chats.unshift(branch);
                        charObj.chatPage = 0;
                        const persistInfo = await writeCharacterVerified(cIdx, charObj);
                        queuePendingJournalCommit({
                            charIndex: cIdx,
                            chatIndex: 0,
                            chaId: persistInfo.chaId,
                            charName: persistInfo.charName,
                            persistedToDisk: persistInfo.persistedToDisk,
                            source: 'branch_chat',
                            chatObj: branch,
                        });
                        // Carry reroll/swipe history over for the copied messages.
                        const fromPrefix = `${cid}:${srcChatKey}:`;
                        const toPrefix = `${cid}:${branch.id}:`;
                        let swDirty = false;
                        for (let k = 0; k <= mIdx; k++) {
                            const entry = swipeHistory[`${fromPrefix}${k}`];
                            if (entry) {
                                swipeHistory[`${toPrefix}${k}`] = JSON.parse(JSON.stringify(entry));
                                swDirty = true;
                            }
                        }
                        if (swDirty) await saveSwipeHistory();
                        viewCharIndex = cIdx;
                        viewChatIndex = 0;
                    }
                    lastSnapSig = '';
                    lastCatalogSig = '';
                    setTimeout(() => pollOnce(true), 150);
                } catch (err) {
                    reportChatOpError(`${opLabel} 오류: ${err && err.message ? err.message : '실패'}`);
                }
                return;
            }

            if (type === 'send_chat') {
                const msgText = String(p.text ?? '');
                const targetChar = typeof p.charIndex === 'number' ? p.charIndex : viewCharIndex;
                const targetChat = typeof p.chatIndex === 'number' ? p.chatIndex : viewChatIndex;
                const pcCharIdx = await risuai.getCurrentCharacterIndex();

                if (targetChar === pcCharIdx && pcCharIdx >= 0) {
                    if (isGenerating) return;
                    isGenerating = true;
                    void (async () => {
                        try {
                            const charObj = await risuai.getCharacterFromIndex(pcCharIdx);
                            const effChatIdx = (typeof targetChat === 'number' && targetChat >= 0)
                                ? targetChat
                                : ((charObj && typeof charObj.chatPage === 'number' && charObj.chatPage >= 0) ? charObj.chatPage : 0);
                            if (charObj && typeof targetChat === 'number' && targetChat >= 0 && charObj.chatPage !== targetChat) {
                                charObj.chatPage = targetChat;
                                await risuai.setCharacterToIndex(pcCharIdx, charObj);
                            }
                            await risuai.sendChat(msgText);
                            try {
                                const afterChar = await risuai.getCharacterFromIndex(pcCharIdx);
                                const afterChat = await risuai.getChatFromIndex(pcCharIdx, effChatIdx);
                                if (afterChat && Array.isArray(afterChat.message)) {
                                    const persistInfo = await trackCharPersistence(pcCharIdx, effChatIdx, afterChat, afterChar);
                                    queuePendingJournalCommit({
                                        charIndex: pcCharIdx,
                                        chatIndex: effChatIdx,
                                        chaId: persistInfo.chaId,
                                        charName: persistInfo.charName,
                                        persistedToDisk: persistInfo.persistedToDisk,
                                        source: 'pc_native_send',
                                        chatObj: afterChat,
                                    });
                                }
                            } catch (_) {}
                        } catch (err) {
                            const errMsg = `전송 오류: ${err && err.message ? err.message : '실패'}`;
                            lastStatus = `⚠️ ${errMsg}`;
                            pendingTriggerEvent = {
                                id: makeUuid(),
                                at: Date.now(),
                                kind: 'error',
                                message: errMsg,
                            };
                        } finally {
                            isGenerating = false;
                            lastSnapSig = '';
                            lastCatalogSig = '';
                            setTimeout(() => pollOnce(true), 250);
                        }
                    })();
                }
                return;
            }
    
            if (type === 'append_messages') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                const list = Array.isArray(p.messages) ? p.messages : [];
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx) || !list.length) return;
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj) return;
                if (!Array.isArray(chatObj.message)) chatObj.message = [];
                if (!chatObj.id) chatObj.id = makeUuid();
                for (const m of list) {
                    chatObj.message.push({
                        role: m.role === 'user' ? 'user' : 'char',
                        data: String(m.data || ''),
                        chatId: String(m.chatId || makeUuid()),
                        time: Date.now(),
                    });
                }
                const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'append_messages',
                    chatObj,
                });
                if (list.some((m) => m.role !== 'user')) {
                    try {
                        const ev = await runBotTrigger(cIdx, chIdx, 'onOutput', [], {
                            skipNativeLayer1: true,
                            runAllGroups: true,
                            quietMissing: true,
                        });
                        if (ev && (ev.kind === 'notice' || ev.kind === 'alert_error') && ev.message) {
                            pendingTriggerEvent = { id: makeUuid(), at: Date.now(), ...ev, source: 'lua_output' };
                        }
                    } catch (_) {}
                }
                lastSnapSig = '';
                lastCatalogSig = '';
                setTimeout(() => pollOnce(true), 150);
                return;
            }

            if (type === 'run_output_trigger') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                if (!Number.isNaN(cIdx) && !Number.isNaN(chIdx)) {
                    try {
                        const ev = await runBotTrigger(cIdx, chIdx, 'onOutput', [], {
                            skipNativeLayer1: true,
                            runAllGroups: true,
                            quietMissing: true,
                        });
                        if (ev && (ev.kind === 'notice' || ev.kind === 'alert_error') && ev.message) {
                            pendingTriggerEvent = { id: makeUuid(), at: Date.now(), ...ev, source: 'lua_output' };
                        }
                    } catch (_) {}
                    lastSnapSig = '';
                    setTimeout(() => pollOnce(true), 120);
                }
                return;
            }

            if (type === 'dismiss_pc_alert') {
                try {
                    const modal = await findSafePcAlertModal();
                    if (modal && modal.okBtn && typeof modal.okBtn.click === 'function') {
                        await modal.okBtn.click();
                        lastPcAlertSig = '';
                    }
                } catch (_) {}
                return;
            }
    
            if (type === 'edit_message') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                const mIdx = Number(p.msgIndex);
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx) || Number.isNaN(mIdx) || mIdx < 0) return;
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj || !Array.isArray(chatObj.message) || !chatObj.message[mIdx]) return;
                chatObj.message[mIdx].data = String(p.text || '');
                const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'edit_message',
                    chatObj,
                });
                return;
            }

            if (type === 'set_author_note') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx)) return;
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj) return;
                chatObj.note = String(p.note ?? '');
                const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'set_author_note',
                    chatObj,
                });
                return;
            }

            if (type === 'set_char_global_note') {
                const cIdx = Number(p.charIndex);
                if (Number.isNaN(cIdx) || cIdx < 0) return;
                const charObj = await risuai.getCharacterFromIndex(cIdx);
                if (!charObj) return;
                charObj.replaceGlobalNote = String(p.replaceGlobalNote ?? '');
                await writeCharacterVerified(cIdx, charObj);
                return;
            }
    
            if (type === 'delete_message') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                const mIdx = Number(p.msgIndex);
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx) || Number.isNaN(mIdx) || mIdx < 0) return;
                const charObj = await risuai.getCharacterFromIndex(cIdx);
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj || !Array.isArray(chatObj.message) || !chatObj.message[mIdx]) return;
                const prevLen = chatObj.message.length;
                chatObj.message.splice(mIdx, 1);
                const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj, charObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'delete_message',
                    chatObj,
                });
                const prefix = `${(charObj && charObj.chaId) || cIdx}:${(chatObj && chatObj.id) || chIdx}:`;
                delete swipeHistory[`${prefix}${mIdx}`];
                for (let k = mIdx + 1; k < prevLen; k++) {
                    if (swipeHistory[`${prefix}${k}`]) {
                        swipeHistory[`${prefix}${k - 1}`] = swipeHistory[`${prefix}${k}`];
                        delete swipeHistory[`${prefix}${k}`];
                    }
                }
                await saveSwipeHistory();
                return;
            }

            if (type === 'truncate_chat') {
                // Rollback: keep messages [0..msgIndex] and drop everything after it.
                const reportRollbackError = (message) => {
                    lastStatus = `⚠️ ${message}`;
                    pendingTriggerEvent = { id: makeUuid(), at: Date.now(), kind: 'error', message };
                    lastSnapSig = '';
                    setTimeout(() => pollOnce(true), 120);
                };
                try {
                    const cIdx = Number(p.charIndex);
                    const chIdx = Number(p.chatIndex);
                    if (!Number.isInteger(cIdx) || cIdx < 0 || !Number.isInteger(chIdx) || chIdx < 0) return;
                    const charObj = await risuai.getCharacterFromIndex(cIdx);
                    const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                    if (!chatObj || !Array.isArray(chatObj.message)) {
                        reportRollbackError('롤백 실패: 채팅방을 찾을 수 없습니다.');
                        return;
                    }
                    const wantChatId = String(p.chatId || '').trim();
                    if (wantChatId && String(chatObj.id || '') !== wantChatId) {
                        reportRollbackError('롤백 실패: 채팅방 목록이 바뀌었습니다. 새로고침 후 다시 시도해 주세요.');
                        return;
                    }
                    // Resolve the anchor by message chatId so a stale index never cuts at the wrong place.
                    const wantMsgId = String(p.msgChatId || '').trim();
                    let mIdx = -1;
                    if (wantMsgId) {
                        mIdx = chatObj.message.findIndex((m) => m && String(m.chatId || '') === wantMsgId);
                    } else {
                        const hinted = Number(p.msgIndex);
                        if (Number.isInteger(hinted) && hinted >= 0 && hinted < chatObj.message.length) mIdx = hinted;
                    }
                    if (mIdx < 0) {
                        reportRollbackError('롤백 실패: 기준 메시지를 찾을 수 없습니다. 새로고침 후 다시 시도해 주세요.');
                        return;
                    }
                    const prevLen = chatObj.message.length;
                    if (mIdx >= prevLen - 1) return;
                    chatObj.message.splice(mIdx + 1);
                    const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj, charObj);
                    queuePendingJournalCommit({
                        charIndex: cIdx,
                        chatIndex: chIdx,
                        chaId: persistInfo.chaId,
                        charName: persistInfo.charName,
                        persistedToDisk: persistInfo.persistedToDisk,
                        source: 'truncate_chat',
                        chatObj,
                    });
                    const prefix = `${(charObj && charObj.chaId) || cIdx}:${(chatObj && chatObj.id) || chIdx}:`;
                    let swDirty = false;
                    for (let k = mIdx + 1; k < prevLen; k++) {
                        if (swipeHistory[`${prefix}${k}`]) {
                            delete swipeHistory[`${prefix}${k}`];
                            swDirty = true;
                        }
                    }
                    if (swDirty) await saveSwipeHistory();
                } catch (err) {
                    reportRollbackError(`롤백 오류: ${err && err.message ? err.message : '실패'}`);
                }
                return;
            }

            if (type === 'swipe_message') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                const mIdx = Number(p.msgIndex);
                const delta = Number(p.delta) || 0;
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx) || Number.isNaN(mIdx) || mIdx < 0 || !delta) return;
                const charObj = await risuai.getCharacterFromIndex(cIdx);
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj || !Array.isArray(chatObj.message) || !chatObj.message[mIdx]) return;
                const key = makeSwipeKey(charObj, cIdx, chatObj, chIdx, mIdx);
                const entry = swipeHistory[key];
                if (!entry || !Array.isArray(entry.swipes) || entry.swipes.length <= 1) return;
                const nextIdx = (entry.index + delta + entry.swipes.length) % entry.swipes.length;
                entry.index = nextIdx;
                chatObj.message[mIdx].data = String(entry.swipes[nextIdx] || '');
                const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj, charObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'swipe_message',
                    chatObj,
                });
                await saveSwipeHistory();
                return;
            }

            if (type === 'replace_message_with_swipe') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                const mIdx = Number(p.msgIndex);
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx) || Number.isNaN(mIdx) || mIdx < 0) return;
                const charObj = await risuai.getCharacterFromIndex(cIdx);
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj || !Array.isArray(chatObj.message) || !chatObj.message[mIdx]) return;
                const prevData = String(chatObj.message[mIdx].data || '');
                const newData = String(p.newData || '');
                if (!newData) return;
                const key = makeSwipeKey(charObj, cIdx, chatObj, chIdx, mIdx);
                recordSwipeVersion(key, prevData, newData);
                chatObj.message[mIdx].data = newData;
                const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj, charObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'replace_message_with_swipe',
                    chatObj,
                });
                await saveSwipeHistory();
                return;
            }

            if (type === 'reroll_message') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                const mIdx = Number(p.msgIndex);
                const pcCharIdx = await risuai.getCurrentCharacterIndex();
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx) || Number.isNaN(mIdx) || mIdx < 0) return;
                if (cIdx !== pcCharIdx || pcCharIdx < 0) return;
                if (isGenerating) return;

                const charObj = await risuai.getCharacterFromIndex(cIdx);
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!charObj || !chatObj || !Array.isArray(chatObj.message) || !chatObj.message[mIdx]) return;
                if (chatObj.message[mIdx].role === 'user' || mIdx !== chatObj.message.length - 1) return;

                const prevMsg = { ...chatObj.message[mIdx] };
                const key = makeSwipeKey(charObj, cIdx, chatObj, chIdx, mIdx);
                recordSwipeVersion(key, prevMsg.data);
                isGenerating = true;
                void (async () => {
                    try {
                        if (charObj.chatPage !== chIdx) {
                            charObj.chatPage = chIdx;
                            await risuai.setCharacterToIndex(cIdx, charObj);
                        }
                        chatObj.message.splice(mIdx, 1);
                        await risuai.setChatToIndex(cIdx, chIdx, chatObj);
                        await risuai.sendChat('');
                        const afterChat = await risuai.getChatFromIndex(cIdx, chIdx);
                        if (afterChat && Array.isArray(afterChat.message) && afterChat.message[mIdx] && afterChat.message[mIdx].role !== 'user' && String(afterChat.message[mIdx].data || '').trim()) {
                            recordSwipeVersion(key, prevMsg.data, afterChat.message[mIdx].data);
                        } else if (afterChat && Array.isArray(afterChat.message) && afterChat.message.length <= mIdx) {
                            afterChat.message.push(prevMsg);
                            await risuai.setChatToIndex(cIdx, chIdx, afterChat);
                        }
                        await saveSwipeHistory();
                        try {
                            const finalChat = await risuai.getChatFromIndex(cIdx, chIdx);
                            if (finalChat && Array.isArray(finalChat.message)) {
                                const persistInfo = await trackCharPersistence(cIdx, chIdx, finalChat, charObj);
                                queuePendingJournalCommit({
                                    charIndex: cIdx,
                                    chatIndex: chIdx,
                                    chaId: persistInfo.chaId,
                                    charName: persistInfo.charName,
                                    persistedToDisk: persistInfo.persistedToDisk,
                                    source: 'pc_native_reroll',
                                    chatObj: finalChat,
                                });
                            }
                        } catch (_) {}
                    } catch (err) {
                        try {
                            const fallbackChat = await risuai.getChatFromIndex(cIdx, chIdx);
                            if (fallbackChat && Array.isArray(fallbackChat.message) && fallbackChat.message.length <= mIdx) {
                                fallbackChat.message.push(prevMsg);
                                await risuai.setChatToIndex(cIdx, chIdx, fallbackChat);
                            }
                        } catch (_) {}
                        pendingTriggerEvent = {
                            id: makeUuid(),
                            at: Date.now(),
                            kind: 'error',
                            message: `리롤 오류: ${err && err.message ? err.message : '실패'}`,
                        };
                    } finally {
                        isGenerating = false;
                        lastSnapSig = '';
                        lastCatalogSig = '';
                        setTimeout(() => pollOnce(true), 250);
                    }
                })();
                return;
            }
    
            if (type === 'toggle_module' && p.moduleId) {
                const modId = String(p.moduleId);
                if (p.scope === 'chat') {
                    const cIdx = Number.isNaN(Number(p.charIndex)) ? viewCharIndex : Number(p.charIndex);
                    const chIdx = Number.isNaN(Number(p.chatIndex)) ? viewChatIndex : Number(p.chatIndex);
                    if (cIdx < 0 || chIdx < 0) return;
                    const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                    if (!chatObj) return;
                    const set = new Set(Array.isArray(chatObj.modules) ? chatObj.modules.map(String) : []);
                    if (p.enabled) set.add(modId);
                    else set.delete(modId);
                    chatObj.modules = Array.from(set);
                    const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'toggle_module',
                    chatObj,
                });
                } else {
                    const db = await risuai.getDatabase(['enabledModules']);
                    if (!db) return;
                    const set = new Set(Array.isArray(db.enabledModules) ? db.enabledModules.map(String) : []);
                    if (p.enabled) set.add(modId);
                    else set.delete(modId);
                    await risuai.setDatabaseLite({ enabledModules: Array.from(set) });
                }
                lastCatalogSig = '';
                lastSnapSig = '';
                setTimeout(() => pollOnce(true), 150);
                return;
            }
    
            if (type === 'select_persona') {
                const idx = Number(p.personaIndex);
                if (Number.isNaN(idx) || idx < 0) return;
                await risuai.setDatabaseLite({ selectedPersona: idx });
                lastCatalogSig = '';
                lastSnapSig = '';
                setTimeout(() => pollOnce(true), 150);
                return;
            }
    
            if (type === 'set_custom_toggle' && p.key) {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx)) return;
                const charObj = await risuai.getCharacterFromIndex(cIdx);
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj) return;
                const fullKey = String(p.key).startsWith('toggle_') ? String(p.key) : ('toggle_' + String(p.key));
                const useGlobal = p.scope === 'global' || (p.scope !== 'local' && !chatObj.useLocallySetGlobalVariables);
                if (useGlobal) {
                    const db = await risuai.getDatabase(['globalChatVariables']);
                    const nextGlobal = (db && db.globalChatVariables && typeof db.globalChatVariables === 'object') ? { ...db.globalChatVariables } : {};
                    if (p.value === null || p.value === undefined || p.value === '') {
                        delete nextGlobal[fullKey];
                    } else {
                        nextGlobal[fullKey] = String(p.value);
                    }
                    await risuai.setDatabaseLite({ globalChatVariables: nextGlobal });
                } else {
                    chatObj.useLocallySetGlobalVariables = true;
                    if (!chatObj.GLGlobalVariables || typeof chatObj.GLGlobalVariables !== 'object') {
                        chatObj.GLGlobalVariables = {};
                    }
                    if (p.value === null || p.value === undefined || p.value === '') {
                        delete chatObj.GLGlobalVariables[fullKey];
                    } else {
                        chatObj.GLGlobalVariables[fullKey] = String(p.value);
                    }
                    await writeChatVerified(cIdx, chIdx, chatObj, charObj);
                }
                lastSnapSig = '';
                setTimeout(() => pollOnce(true), 120);
                return;
            }

            if (type === 'set_local_toggle_mode') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx)) return;
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj) return;
                const nextEnabled = Boolean(p.enabled);
                chatObj.useLocallySetGlobalVariables = nextEnabled;
                if (nextEnabled && (!chatObj.GLGlobalVariables || Object.keys(chatObj.GLGlobalVariables).length === 0)) {
                    try {
                        const db = await risuai.getDatabase(['globalChatVariables']);
                        if (db && db.globalChatVariables && typeof db.globalChatVariables === 'object') {
                            chatObj.GLGlobalVariables = {};
                            for (const [gk, gv] of Object.entries(db.globalChatVariables)) {
                                if (String(gk).startsWith('toggle_') && gv !== undefined && gv !== null) {
                                    chatObj.GLGlobalVariables[gk] = String(gv);
                                }
                            }
                        }
                    } catch (_) {}
                }
                const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'set_local_toggle_mode',
                    chatObj,
                });
                return;
            }

            if (type === 'set_first_message') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx)) return;
                const charObj = await risuai.getCharacterFromIndex(cIdx);
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!charObj || !chatObj) return;
                const altCount = Array.isArray(charObj.alternateGreetings) ? charObj.alternateGreetings.length : 0;
                const nextFm = Math.max(-1, Math.min(altCount - 1, Number(p.fmIndex)));
                if (Number.isNaN(nextFm)) return;
                chatObj.fmIndex = nextFm;
                await writeChatVerified(cIdx, chIdx, chatObj, charObj);
                return;
            }

            if (type === 'set_chat_var' && p.key) {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx)) return;
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj) return;
                if (!chatObj.scriptstate || typeof chatObj.scriptstate !== 'object') {
                    chatObj.scriptstate = {};
                }
                const cleanKey = String(p.key).startsWith('$') ? String(p.key).slice(1) : String(p.key);
                if (p.value === null || p.value === undefined) {
                    delete chatObj.scriptstate['$' + cleanKey];
                } else {
                    chatObj.scriptstate['$' + cleanKey] = String(p.value);
                }
                const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'set_chat_var',
                    chatObj,
                });
                return;
            }

            if (type === 'run_trigger' && p.trigger) {
                const cIdx = Number.isNaN(Number(p.charIndex)) ? viewCharIndex : Number(p.charIndex);
                const chIdx = Number.isNaN(Number(p.chatIndex)) ? viewChatIndex : Number(p.chatIndex);
                try {
                    const ev = await runBotTrigger(cIdx, chIdx, String(p.trigger), p.promptAnswers || []);
                    if (ev && ev.kind !== 'ok') {
                        pendingTriggerEvent = { id: makeUuid(), at: Date.now(), ...ev };
                    }
                } catch (err) {
                    pendingTriggerEvent = {
                        id: makeUuid(),
                        at: Date.now(),
                        kind: 'error',
                        message: `트리거 오류: ${err && err.message ? err.message : String(err)}`,
                    };
                }
                setTimeout(() => pollOnce(true), 80);
                return;
            }

            if (type === 'update_params') {
                const patch = {};
                if (typeof p.temperature === 'number' && !Number.isNaN(p.temperature)) patch.temperature = p.temperature;
                if (typeof p.maxContext === 'number' && !Number.isNaN(p.maxContext)) patch.maxContext = p.maxContext;
                if (typeof p.maxResponse === 'number' && !Number.isNaN(p.maxResponse)) patch.maxResponse = p.maxResponse;
                if (Object.keys(patch).length) {
                    await risuai.setDatabaseLite(patch);
                    lastCatalogSig = '';
                    setTimeout(() => pollOnce(true), 150);
                }
                return;
            }
        }
    
