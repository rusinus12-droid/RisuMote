// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
        function renderSettingsUI() {
            document.onkeydown = null;
            const unpersistedList = Array.from(unpersistedChars.values());
            const failedWalList = unpersistedList.filter((u) => u && u.walFailed);
            const protectedWalList = unpersistedList.filter((u) => u && !u.walFailed);
            const formatUnpersistedLabel = (u) => escapeHtml(
                (u.charName || u.chaId) + (u.chatName ? ` (${u.chatName})` : '')
            );
            const persistenceBoxHtml = failedWalList.length
                ? `<div style="margin:8px 0 6px; padding:10px 12px; border-radius:10px; border:1px solid rgba(245,158,11,0.45); background:rgba(245,158,11,0.12); color:#fbbf24; font-size:12px; line-height:1.5;">
                        <b>⚠️ PC 디스크(database.bin) 미반영 봇/채팅 ${failedWalList.length}건:</b> ${failedWalList.map(formatUnpersistedLabel).join(', ')}<br>
                        <span style="color:var(--tx2);">RisuAI 저장소(WAL) 쓰기에 실패했습니다. 새로고침 전 PC 화면에서 해당 봇을 1회 열어주세요.</span>
                    </div>`
                : (protectedWalList.length
                    ? `<div style="margin:8px 0 6px; padding:10px 12px; border-radius:10px; border:1px solid rgba(20,184,166,0.42); background:rgba(20,184,166,0.10); color:#5eead4; font-size:12px; line-height:1.5;">
                        <b>🛡️ 자동 영구 동기화 보호 중 (${protectedWalList.length}건):</b> ${protectedWalList.map(formatUnpersistedLabel).join(', ')}<br>
                        <span style="color:var(--tx2);">RisuAI 저장소에 안전하게 보관되어 재시작 시 자동 복구됩니다. PC에서 봇을 열면 database.bin에 자동 병합됩니다.</span>
                    </div>`
                    : '');
            document.body.innerHTML = `
                <style>
                    ${buildPanelChromeCSS()}
                    .wrap { max-width:560px; margin:28px auto; background:var(--bg1); border:1px solid var(--line); border-radius:20px; padding:22px; box-shadow:0 30px 80px -20px rgba(0,0,0,0.7); }
                    .ttl { display:flex; align-items:center; gap:12px; margin-bottom:16px; }
                    .ttl .logo { width:38px; height:38px; border-radius:11px; display:flex; align-items:center; justify-content:center; color:var(--acc); background:var(--acc-soft); border:1px solid var(--acc-line); flex-shrink:0; }
                    .ttl .logo svg { width:24px; height:24px; display:block; }
                    h2 { margin:0; font-size:17px; font-weight:800; letter-spacing:-0.01em; }
                    .sub { font-size:12px; color:var(--tx2); margin-top:2px; line-height:1.5; }
                    .status { padding:11px 13px; border-radius:12px; background:var(--bg0); border:1px solid var(--line); font-size:13px; margin-bottom:6px; display:flex; justify-content:space-between; align-items:center; gap:10px; }
                    .status .st-dot { width:8px; height:8px; border-radius:50%; background:${cfg.enabled ? 'var(--ok)' : 'var(--tx3)'}; box-shadow:0 0 0 3px ${cfg.enabled ? 'rgba(74,222,128,0.18)' : 'transparent'}; flex-shrink:0; }
                    .status .st-l { display:flex; align-items:center; gap:9px; min-width:0; }
                    .status .st-l span:last-child { overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
                    label { display:block; font-size:12px; font-weight:600; color:var(--tx2); margin:14px 0 6px; }
                    .chk { display:flex; align-items:center; justify-content:space-between; gap:12px; margin:0; padding:12px 0; font-size:13.5px; font-weight:500; color:var(--tx); cursor:pointer; border-bottom:1px solid var(--line); }
                    .btns { display:flex; gap:8px; margin-top:20px; }
                    .btns button { flex:1; }
                    .tip { margin-top:16px; font-size:12px; color:var(--tx2); line-height:1.6; background:var(--bg0); padding:12px 14px; border-radius:12px; border:1px solid var(--line); }
                    .tip b { color:var(--tx); }
                    code { background:var(--bg3); padding:1px 6px; border-radius:5px; color:var(--acc); font-family:ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; font-size:11.5px; word-break:break-all; }
                    @media (max-width: 600px) {
                        .wrap { margin:0; border-radius:0; border:none; min-height:100%; padding:calc(18px + env(safe-area-inset-top)) 16px calc(18px + env(safe-area-inset-bottom)); }
                        .btns { flex-wrap:wrap; }
                        .btns .btn-primary { flex-basis:100%; }
                    }
                </style>
                <div class="wrap">
                    <div class="ttl">
                        <span class="logo">${RM_REMOTE_ICON_SVG}</span>
                        <div>
                            <h2>RisuMote Remote Bridge</h2>
                            <div class="sub">봇/방 전환 · 모듈 · 페르소나 · 파라미터 · 릴레이 모델 라우터 연동</div>
                        </div>
                    </div>
                    <div class="status">
                        <span class="st-l"><span class="st-dot"></span><span id="stText">${escapeHtml(lastStatus)}</span></span>
                        <span style="color:var(--tx3); font-size:12px; flex-shrink:0;">${escapeHtml(lastSyncTime || '-')}</span>
                    </div>
                    ${persistenceBoxHtml}
                    <label class="chk">
                        <span>원격 브릿지 활성화</span>
                        <input type="checkbox" id="enabled" ${cfg.enabled ? 'checked' : ''} />
                    </label>
                    <label>중계 서버 주소 (PC 로컬)</label>
                    <input type="text" id="relayUrl" value="${escapeHtml(cfg.relayUrl)}" placeholder="http://127.0.0.1:8787" />
                    <label>보안 접속 토큰 (PC 터미널에 출력된 값)</label>
                    <input type="password" id="token" value="${escapeHtml(cfg.token)}" placeholder="토큰 붙여넣기" />
                    <label class="chk" style="margin-top:6px;">
                        <span>최근 메시지의 캐릭터 에셋 이미지 함께 전송</span>
                        <input type="checkbox" id="includeImages" ${cfg.includeImages ? 'checked' : ''} />
                    </label>
                    <label>폴링 주기 (ms, 기본 1800)</label>
                    <input type="number" id="pollIntervalMs" value="${escapeHtml(cfg.pollIntervalMs)}" min="1200" max="10000" />
                    <div class="btns">
                        <button class="btn btn-primary" id="saveBtn">저장 및 연결</button>
                        <button class="btn btn-ghost" id="syncBtn">전체 동기화</button>
                        <button class="btn btn-ghost" id="permBtn">🔐 권한 요청</button>
                        <button class="btn btn-ghost" id="closeBtn">닫기</button>
                    </div>
                    <div class="tip">
                        <b>릴레이 모델 라우터 &amp; 원격 라우팅 안내</b><br>
                        • PC RisuAI 모델 설정(Reverse Proxy / OpenAI 호환)의 URL을 <code>http://127.0.0.1:8787/v1/chat/completions</code>, API 키에 위 <b>보안 접속 토큰</b>, 모델 이름에 <code>risumote-router</code>를 지정하면 휴대폰에서 모델·프롬프트·번역을 실시간 제어할 수 있습니다. (PC 로컬 접속은 기존 키도 동작하지만 원격 프록시 호출에는 토큰이 필요합니다.)<br>
                        • <b>PC 활성 vs 원격 라우팅</b>: PC RisuAI에 현재 열려 있는 봇(<code>PC 활성</code>)은 <code>risuai.sendChat()</code>을 통해 동작합니다. PC가 홈 화면이거나 다른 봇을 열어 둔 상태(<code>원격 라우팅</code>)에서는 모바일 <b>[모듈/설정]</b>의 <b>백엔드 플러그인 어댑터</b>에서 켠 RisuAI v3 플러그인들이 RisuAI <code>pluginStorage</code>·<code>DB</code>에 직접 연결되어 동일하게 작동합니다.
                    </div>
                </div>
            `;
    
            document.getElementById('saveBtn').onclick = async () => {
                cfg.enabled = document.getElementById('enabled').checked;
                cfg.relayUrl = document.getElementById('relayUrl').value.trim() || 'http://127.0.0.1:8787';
                cfg.token = document.getElementById('token').value.trim();
                cfg.includeImages = document.getElementById('includeImages').checked;
                cfg.pollIntervalMs = Number(document.getElementById('pollIntervalMs').value) || 1800;
                await saveCfg();
                if (cfg.enabled) {
                    await requestAllPermissionsOnce(false);
                }
                lastSnapSig = '';
                lastCatalogSig = '';
                restartPolling();
                setTimeout(renderSettingsUI, 700);
            };
    
            document.getElementById('syncBtn').onclick = async () => {
                lastSnapSig = '';
                lastCatalogSig = '';
                await pollOnce(true);
                renderSettingsUI();
            };

            document.getElementById('permBtn').onclick = async () => {
                await requestAllPermissionsOnce(true);
                lastStatus = '🔐 권한 요청 완료';
                renderSettingsUI();
            };
    
            document.getElementById('closeBtn').onclick = () => {
                risuai.hideContainer();
            };
        }
    
        await loadCfg();
        try {
            await reconcileChatWalOnBoot();
        } catch (walBootErr) {
            console.warn('[RisuMote] WAL boot reconcile error:', walBootErr && walBootErr.message ? walBootErr.message : walBootErr);
        }
    
        await risuai.registerButton(
            {
                name: 'RisuMote 원격 접속',
                icon: RM_REMOTE_ICON_SVG,
                iconType: 'html',
                location: 'hamburger',
                id: 'risumote-remote-btn',
            },
            async () => {
                renderSettingsUI();
                await risuai.showContainer('fullscreen');
            }
        );
    
        await risuai.registerSetting('RisuMote 원격 접속 (Remote)', async () => {
            renderSettingsUI();
            await risuai.showContainer('fullscreen');
        }, RM_REMOTE_ICON_SVG, 'html', 'risumote-remote-setting');
    
