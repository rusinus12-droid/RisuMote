// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
        function base64ToUint8(b64) {
            const clean = String(b64 || '').replace(/\s+/g, '');
            if (!clean) return new Uint8Array(0);
            if (typeof atob === 'function') {
                const bin = atob(clean);
                const out = new Uint8Array(bin.length);
                for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
                return out;
            }
            return new Uint8Array(Buffer.from(clean, 'base64'));
        }

        function isMutatingHostRpcOp(op) {
            const s = String(op || '');
            return /(?:^|\.)(?:set|remove|clear|save|create|reload|post|delete|update|write)/i.test(s);
        }

        async function runHostRpcBatch(calls) {
            if (!Array.isArray(calls) || !calls.length || !cfg.enabled || !cfg.relayUrl || !cfg.token) return;
            const results = new Array(calls.length);
            const hasMutation = calls.some((c) => isMutatingHostRpcOp(c && c.op));
            const runOne = async (idx) => {
                const c = calls[idx];
                try {
                    const value = await executeHostRpcCall(c.op, c.args);
                    results[idx] = { id: c.id, ok: true, value };
                } catch (err) {
                    results[idx] = { id: c.id, ok: false, error: err && err.message ? err.message : String(err) };
                }
            };
            if (hasMutation || calls.length <= 1) {
                for (let i = 0; i < calls.length; i++) {
                    await runOne(i);
                }
            } else {
                const workerCount = Math.min(12, calls.length);
                let nextIdx = 0;
                await Promise.all(Array.from({ length: workerCount }, async () => {
                    while (true) {
                        const i = nextIdx++;
                        if (i >= calls.length) break;
                        await runOne(i);
                    }
                }));
            }
            const resEndpoint = cfg.relayUrl.replace(/\/+$/, '') + '/api/pc/rpc-result';
            try {
                const postResp = await risuai.nativeFetch(resEndpoint, {
                    method: 'POST',
                    headers: {
                        'Content-Type': 'application/json',
                        'X-RisuMote-Token': cfg.token,
                    },
                    body: JSON.stringify({ results }),
                    logFetch: false,
                });
                if (!postResp || !postResp.ok) {
                    throw new Error(`HTTP ${postResp ? postResp.status : 'unknown'}`);
                }
            } catch (postErr) {
                try {
                    const errMsg = `PC 브릿지 RPC 응답 전송 실패: ${postErr && postErr.message ? postErr.message : String(postErr)}`;
                    await risuai.nativeFetch(resEndpoint, {
                        method: 'POST',
                        headers: {
                            'Content-Type': 'application/json',
                            'X-RisuMote-Token': cfg.token,
                        },
                        body: JSON.stringify({
                            results: calls.map((c) => ({ id: c.id, ok: false, error: errMsg })),
                        }),
                        logFetch: false,
                    });
                } catch (_) {}
            }
        }

        function startHostRpcLoop() {
            if (rpcLoopRunning || !cfg.enabled || !cfg.relayUrl || !cfg.token || !hostRpcSupported) return;
            rpcLoopRunning = true;
            const myNonce = ++rpcLoopNonce;
            const activeRpcBatches = new Set();
            void (async () => {
                try {
                    while (rpcLoopNonce === myNonce && cfg.enabled && cfg.relayUrl && cfg.token && hostRpcSupported) {
                        if (activeRpcBatches.size >= 4) {
                            await Promise.race(activeRpcBatches).catch(() => {});
                            continue;
                        }
                        try {
                            const waitEndpoint = cfg.relayUrl.replace(/\/+$/, '') + '/api/pc/rpc-wait';
                            const resp = await risuai.nativeFetch(waitEndpoint, {
                                method: 'POST',
                                headers: {
                                    'Content-Type': 'application/json',
                                    'X-RisuMote-Token': cfg.token,
                                },
                                body: JSON.stringify({ timeoutMs: 12000 }),
                                logFetch: false,
                            });
                            if (!resp || !resp.ok) {
                                await new Promise((r) => setTimeout(r, 1500));
                                continue;
                            }
                            const payload = await resp.json();
                            if (Array.isArray(payload && payload.calls) && payload.calls.length) {
                                const hasMutation = payload.calls.some((c) => isMutatingHostRpcOp(c && c.op));
                                const batchPromise = runHostRpcBatch(payload.calls).finally(() => {
                                    activeRpcBatches.delete(batchPromise);
                                });
                                activeRpcBatches.add(batchPromise);
                                if (hasMutation) await batchPromise;
                            }
                        } catch (_) {
                            if (rpcLoopNonce !== myNonce || !cfg.enabled) break;
                            await new Promise((r) => setTimeout(r, 1500));
                        }
                    }
                } finally {
                    await Promise.allSettled([...activeRpcBatches]);
                    if (rpcLoopNonce === myNonce) rpcLoopRunning = false;
                }
            })();
        }

        async function pollOnce(forceFull = false) {
            if (!cfg.enabled || !cfg.relayUrl || !cfg.token) return;
            if (isPolling) {
                if (forceFull) pendingForcePoll = true;
                return;
            }
            isPolling = true;
            try {
                const endpoint = cfg.relayUrl.replace(/\/+$/, '') + '/api/pc/poll';
                const catRes = await buildCatalog(forceFull);
                const snapRes = await buildSnapshot(forceFull);
                const pcPersistNow = await reconcilePcActivePersistence();
                if (!pendingTriggerEvent) {
                    const pcAlert = await pollPcNativeAlert();
                    if (pcAlert) pendingTriggerEvent = pcAlert;
                }
                const triggerEvent = pendingTriggerEvent;
    
                const commitBatch = Array.from(pendingJournalCommits.values());
                const res = await risuai.nativeFetch(endpoint, {
                    method: 'POST',
                    headers: {
                        'Content-Type': 'application/json',
                        'X-RisuMote-Token': cfg.token,
                    },
                    body: JSON.stringify({
                        bridgeVersion: RISUMOTE_VERSION,
                        pluginVersion: RISUMOTE_VERSION,
                        generating: isGenerating,
                        supportsBatchCommands: true,
                        pcCharIndex: pcPersistNow.pcCharIdx,
                        pcCharId: pcPersistNow.pcCharId,
                        unpersistedChars: Array.from(unpersistedChars.values()),
                        journalCommits: commitBatch,
                        catalog: catRes ? catRes.catalog : null,
                        snapshot: snapRes ? snapRes.snapshot : null,
                        triggerEvent,
                    }),
                    logFetch: false,
                });
    
                if (!res || !res.ok) {
                    lastStatus = `연결 오류 (HTTP ${res ? res.status : '?'})`;
                    return;
                }
                for (const jc of commitBatch) {
                    const cur = pendingJournalCommits.get(jc.key);
                    if (cur && cur.updatedAt === jc.updatedAt) {
                        pendingJournalCommits.delete(jc.key);
                    }
                }
                if (catRes && catRes.catalog) lastCatalogSig = catRes.sig;
                if (snapRes && snapRes.snapshot) lastSnapSig = snapRes.sig;
                if (triggerEvent && pendingTriggerEvent && pendingTriggerEvent.id === triggerEvent.id) {
                    pendingTriggerEvent = null;
                }
    
                const data = await res.json();
                lastStatus = data && data.relayVersion ? `🟢 중계 서버 v${data.relayVersion} 연결됨` : '🟢 중계 서버 연결됨';
                lastSyncTime = new Date().toLocaleTimeString();

                if (!forceFull && data && data.needFullSync) {
                    lastCatalogSig = '';
                    lastSnapSig = '';
                    setTimeout(() => pollOnce(true), 120);
                }
                if (Array.isArray(data && data.rpcCalls) && data.rpcCalls.length) {
                    void runHostRpcBatch(data.rpcCalls);
                }
                if (data && data.supportsHostRpc) {
                    hostRpcSupported = true;
                    startHostRpcLoop();
                }
    
                const cmds = Array.isArray(data && data.commands)
                    ? data.commands
                    : (data && data.command ? [data.command] : []);
                for (const cmd of cmds) {
                    try {
                        await handleCommand(cmd);
                    } catch (cmdErr) {
                        const msg = cmdErr && cmdErr.message ? cmdErr.message : String(cmdErr || '명령 처리 실패');
                        lastStatus = `⚠️ ${msg}`;
                        if (!pendingTriggerEvent) {
                            pendingTriggerEvent = {
                                id: makeUuid(),
                                at: Date.now(),
                                kind: 'error',
                                message: msg,
                            };
                        }
                    }
                }
            } catch (err) {
                lastStatus = `🔴 연결 실패 (${err && err.message ? err.message : '네트워크 오류'})`;
            } finally {
                isPolling = false;
                if (pendingForcePoll) {
                    pendingForcePoll = false;
                    setTimeout(() => pollOnce(true), 60);
                }
            }
        }
    
        function restartPolling() {
            if (pollTimer) {
                clearInterval(pollTimer);
                pollTimer = null;
            }
            if (!cfg.enabled) {
                hostRpcSupported = false;
                rpcLoopNonce += 1;
                lastStatus = '꺼짐';
                startWalSettleWatcherIfNeeded();
                return;
            }
            stopWalSettleWatcher();
            const ms = Math.max(1200, Math.min(10000, Number(cfg.pollIntervalMs) || 1800));
            pollOnce(true);
            pollTimer = setInterval(() => pollOnce(false), ms);
        }
    
