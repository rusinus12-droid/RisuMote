// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
  // ---- Browser actions requested by plugins running in the backend VM ----
  // A plugin GUI shown through the live view cannot save files, copy text or open the file
  // dialog itself (it runs on the PC), so the server hands those requests to this page.
  async function saveLiveGuiDownload(r) {
    const url = String(r.url || '');
    if (url.indexOf('/api/plugins/vm-download/') !== 0 || url.indexOf('..') >= 0) return;
    const filename = String(r.filename || 'download');
    try {
      const res = await fetch(url, { headers: { 'X-RisuMote-Token': token } });
      if (!res.ok) throw new Error('HTTP ' + res.status);
      const buf = await res.arrayBuffer();
      const blob = new Blob([buf], { type: String(r.mime || 'application/octet-stream') });
      const href = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = href;
      a.download = filename;
      a.rel = 'noopener';
      a.style.display = 'none';
      document.body.appendChild(a);
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(href), 60000);
      toast('파일 저장: ' + filename);
    } catch (e) {
      toast('파일 저장 실패: ' + (e && e.message ? e.message : '오류'));
    }
  }

  async function writeClipboardText(text, selectEl) {
    try {
      if (navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
        await navigator.clipboard.writeText(text);
        return true;
      }
    } catch (_) {}
    try {
      const ta = selectEl || document.createElement('textarea');
      if (!selectEl) {
        ta.value = text;
        ta.setAttribute('readonly', '');
        ta.style.position = 'fixed';
        ta.style.top = '0';
        ta.style.opacity = '0';
        document.body.appendChild(ta);
      }
      ta.focus();
      ta.select();
      const ok = typeof document.execCommand === 'function' && document.execCommand('copy');
      if (!selectEl) ta.remove();
      return Boolean(ok);
    } catch (_) {
      return false;
    }
  }

  function showManualCopyDialog(text) {
    const prev = document.getElementById('rsManualCopy');
    if (prev) prev.remove();
    const wrap = document.createElement('div');
    wrap.id = 'rsManualCopy';
    wrap.className = 'rs-host-dialog';
    wrap.innerHTML =
      '<div class="rs-host-dialog-box" role="dialog" aria-label="복사">' +
        '<div class="rs-host-dialog-title">플러그인이 복사한 내용</div>' +
        '<textarea readonly></textarea>' +
        '<div class="rs-host-dialog-actions">' +
          '<button type="button" class="pill active" data-rs-copy-now="1">📋 복사</button>' +
          '<button type="button" class="pill" data-rs-host-close="1">닫기</button>' +
        '</div>' +
      '</div>';
    const ta = wrap.querySelector('textarea');
    ta.value = text;
    wrap.addEventListener('click', async (e) => {
      const t = e.target;
      if (t === wrap || (t.closest && t.closest('[data-rs-host-close]'))) {
        wrap.remove();
        return;
      }
      if (t.closest && t.closest('[data-rs-copy-now]')) {
        const ok = await writeClipboardText(text, ta);
        toast(ok ? '클립보드에 복사했습니다' : '복사하지 못했습니다. 텍스트를 직접 선택해 복사해 주세요.');
        if (ok) wrap.remove();
      }
    });
    document.body.appendChild(wrap);
    try { ta.focus(); ta.select(); } catch (_) {}
  }

  async function copyLiveGuiText(text) {
    if (await writeClipboardText(text, null)) {
      toast('클립보드에 복사했습니다');
      return;
    }
    // The browser refused (no user gesture left after the round trip): let the user copy.
    showManualCopyDialog(text);
  }

  function readFileAsBase64(file) {
    return new Promise((resolve, reject) => {
      const fr = new FileReader();
      fr.onload = () => {
        const s = String(fr.result || '');
        const comma = s.indexOf(',');
        resolve(comma >= 0 ? s.slice(comma + 1) : '');
      };
      fr.onerror = () => reject(fr.error || new Error('read failed'));
      fr.readAsDataURL(file);
    });
  }

  const LIVE_GUI_FILES_MAX_BYTES = 16 * 1024 * 1024;

  async function sendLiveGuiFiles(pluginName, nodeId, fileList) {
    const files = Array.from(fileList || []).slice(0, 16);
    if (!files.length) return;
    let total = 0;
    for (const f of files) total += Number(f.size) || 0;
    if (total > LIVE_GUI_FILES_MAX_BYTES) {
      toast('선택한 파일이 너무 큽니다 (최대 16MB)');
      return;
    }
    try {
      const payload = [];
      for (const f of files) {
        payload.push({ name: f.name, type: f.type || '', lastModified: f.lastModified || 0, dataB64: await readFileAsBase64(f) });
      }
      const res = await api('/api/plugins/live-gui-files', {
        method: 'POST',
        body: JSON.stringify({ pluginName, nodeId, files: payload, rev: liveGuiViewFor(pluginName).rev, stylesRev: liveGuiViewFor(pluginName).stylesRev }),
      });
      applyLiveGuiResponseFor(pluginName, res);
    } catch (e) {
      toast('파일 전달 실패: ' + (e && e.message ? e.message : '오류'));
    }
  }

  function openLiveGuiFilePicker(r) {
    const pluginName = String(r.pluginName || '');
    const nodeId = Number(r.nodeId) || 0;
    if (!pluginName || !nodeId) return;
    const prev = document.getElementById('rsFilePick');
    if (prev) prev.remove();
    const plg = backendPluginsCache.find((p) => p && p.name === pluginName);
    const label = (plg && plg.displayName) || pluginName;
    const wrap = document.createElement('div');
    wrap.id = 'rsFilePick';
    wrap.className = 'rs-host-dialog';
    wrap.innerHTML =
      '<div class="rs-host-dialog-box" role="dialog" aria-label="파일 선택">' +
        '<div class="rs-host-dialog-title">' + esc(label) + '에서 파일을 요청했습니다</div>' +
        '<div class="rs-host-dialog-actions">' +
          '<label class="pill active rs-host-file-btn">📂 파일 선택…<input type="file" style="display:none;"></label>' +
          '<button type="button" class="pill" data-rs-host-close="1">취소</button>' +
        '</div>' +
      '</div>';
    const input = wrap.querySelector('input[type="file"]');
    if (r.accept) input.setAttribute('accept', String(r.accept));
    if (r.multiple) input.multiple = true;
    input.addEventListener('change', () => {
      const chosen = input.files;
      wrap.remove();
      if (chosen && chosen.length) void sendLiveGuiFiles(pluginName, nodeId, chosen);
    });
    input.addEventListener('cancel', () => wrap.remove());
    wrap.addEventListener('click', (e) => {
      const t = e.target;
      if (t === wrap || (t.closest && t.closest('[data-rs-host-close]'))) wrap.remove();
    });
    document.body.appendChild(wrap);
    // Opens the system file dialog right away while the user's click still counts as a
    // gesture; the button stays as a fallback where the browser blocks that.
    try { input.click(); } catch (_) {}
  }

  function processLiveGuiHostRequests(list) {
    const arr = Array.isArray(list) ? list : [];
    for (const r of arr) {
      if (!r || typeof r !== 'object') continue;
      if (r.kind === 'download') void saveLiveGuiDownload(r);
      else if (r.kind === 'clipboard') void copyLiveGuiText(String(r.text ?? ''));
      else if (r.kind === 'filePick') openLiveGuiFilePicker(r);
    }
  }

  // Applies a live-GUI response (event, poll, file selection) to whichever viewer shows that plugin.
  function applyLiveGuiResponseFor(pluginName, res) {
    if (!res) return;
    if (pluginContainerState.open && pluginContainerState.pluginName === pluginName) {
      applyPluginContainerResponse(pluginName, res);
      return;
    }
    if (pluginGuiState.open && pluginGuiState.pluginName === pluginName && pluginGuiState.viewMode === 'live') {
      applyPluginGuiLiveResponse(pluginName, res);
      return;
    }
    processLiveGuiHostRequests(res.hostRequests);
  }

