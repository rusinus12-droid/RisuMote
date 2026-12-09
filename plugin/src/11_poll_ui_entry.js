// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
        const remoteChatOutputListener = async () => {
            try {
                const pcCharIdx = await risuai.getCurrentCharacterIndex();
                const pcChatIdx = pcCharIdx >= 0 ? await risuai.getCurrentChatIndex() : -1;
                if (pcCharIdx >= 0 && pcChatIdx >= 0) {
                    const charObj = await risuai.getCharacterFromIndex(pcCharIdx).catch(() => null);
                    const chatObj = await risuai.getChatFromIndex(pcCharIdx, pcChatIdx).catch(() => null);
                    if (chatObj && Array.isArray(chatObj.message)) {
                        const persistInfo = await trackCharPersistence(pcCharIdx, pcChatIdx, chatObj, charObj);
                        queuePendingJournalCommit({
                            charIndex: pcCharIdx,
                            chatIndex: pcChatIdx,
                            chaId: persistInfo.chaId,
                            charName: persistInfo.charName,
                            persistedToDisk: persistInfo.persistedToDisk,
                            source: 'pc_chat_output',
                            chatObj,
                        });
                    }
                }
            } catch (_) {}
            lastSnapSig = '';
            lastCatalogSig = '';
            setTimeout(() => pollOnce(true), 250);
        };
        try {
            await risuai.addRisuChatListener('output', remoteChatOutputListener);
        } catch (_) {}
    
        if (cfg.enabled && cfg.token) {
            restartPolling();
        }
    
        return async () => {
            hostRpcSupported = false;
            rpcLoopNonce += 1;
            stopWalSettleWatcher();
            if (pollTimer) {
                clearInterval(pollTimer);
                pollTimer = null;
            }
            try { await risuai.removeRisuChatListener('output', remoteChatOutputListener); } catch (_) {}
        };
    }

    let stopRemoteBridge = null;
    try {
        stopRemoteBridge = await initIntegratedRemoteBridge();
    } catch (e) {
        console.warn('[RisuMote] Remote bridge init error:', e);
    }

    await risuai.onUnload(async () => {
        if (typeof stopRemoteBridge === 'function') await stopRemoteBridge();
    });

    console.log(`[RisuMote] v${RISUMOTE_VERSION} initialized`);
})();
