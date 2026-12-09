// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
  // ---------- Remote update ----------
  let updPolling = null;
  function cmpVer(a, b) {
    const pa = String(a || '0').split('.').map(Number), pb = String(b || '0').split('.').map(Number);
    for (let i = 0; i < 3; i++) { const d = (pa[i] || 0) - (pb[i] || 0); if (d) return d > 0 ? 1 : -1; }
    return 0;
  }
  function renderUpdate(u) {
    if (!u) return;
    const busy = ['checking', 'downloading', 'verifying', 'installing', 'restarting'].includes(u.phase);
    const latest = u.latest;
    document.getElementById('updRelay').textContent = 'v' + u.relayVersion;
    document.getElementById('updPlugin').textContent = u.pluginVersion ? 'v' + u.pluginVersion : '연결 대기';
    document.getElementById('updLatest').textContent = latest && latest.version ? 'v' + latest.version : '-';
    const badge = document.getElementById('updBadge');
    const msg = document.getElementById('updMsg');
    const applyBtn = document.getElementById('updApplyBtn');
    const checkBtn = document.getElementById('updCheckBtn');
    const link = document.getElementById('updNotesLink');
    const notes = document.getElementById('updNotes');
    let text = '', cls = '';
    if (!u.available) { badge.textContent = '사용 불가'; badge.className = 'badge'; text = '이 실행 환경에서는 자동 업데이트를 사용할 수 없습니다. 릴리즈 ZIP을 직접 받아 덮어써 주세요.'; }
    else if (busy) { badge.textContent = '진행 중'; badge.className = 'badge'; text = '<span class="upd-spin"></span>' + esc(u.message || u.phase) + (u.target ? ' (v' + esc(u.target) + ')' : ''); }
    else if (u.phase === 'error') { badge.textContent = '실패'; badge.className = 'badge'; cls = 'err'; text = esc(u.message) + '<br><small>' + esc(u.error || '') + '</small>'; }
    else if (latest && latest.updateAvailable) { badge.textContent = '새 버전'; badge.className = 'badge pc'; cls = 'ok'; text = 'v' + esc(latest.version) + ' 업데이트를 설치할 수 있습니다.' + (latest.hasAsset ? '' : '<br><small>이 릴리즈에는 검증 가능한 업데이트 ZIP이 없어 자동 설치할 수 없습니다.</small>'); }
    else if (latest) { badge.textContent = '최신'; badge.className = 'badge pc'; text = '최신 버전을 사용 중입니다.'; }
    else { badge.textContent = '확인 전'; badge.className = 'badge'; }
    if (!busy && u.pluginVersion && cmpVer(u.pluginVersion, u.relayVersion) < 0) {
      text += (text ? '<br>' : '') + '⚠️ PC 플러그인이 서버보다 오래되었습니다. PC RisuAI → 설정 → 플러그인에서 업데이트해 주세요.';
    }
    if (!busy && u.lastRollback && u.lastRollback.failedVersion && !(latest && cmpVer(latest.version, u.lastRollback.failedVersion) > 0)) {
      text += (text ? '<br>' : '') + '⚠️ v' + esc(u.lastRollback.failedVersion) + ' 설치 후 서버가 시작되지 않아 v' + esc(u.lastRollback.restoredVersion) + '(으)로 자동 복구했습니다. PC 콘솔 로그를 확인해 주세요.';
      if (cls !== 'err') cls = 'err';
    }
    if (u.stagedLaunchers && u.stagedLaunchers.length) {
      text += (text ? '<br>' : '') + '런처 변경됨: ' + u.stagedLaunchers.map((x) => esc(x) + '.new').join(', ') + ' 파일을 확인 후 덮어써 주세요.';
    }
    msg.innerHTML = text;
    msg.className = 'upd-msg' + (text ? ' show' : '') + (cls ? ' ' + cls : '');
    applyBtn.style.display = latest && latest.updateAvailable && latest.hasAsset && u.available ? '' : 'none';
    applyBtn.disabled = busy;
    checkBtn.disabled = busy || !u.available;
    if (latest && latest.htmlUrl) { link.href = latest.htmlUrl; link.style.display = ''; } else link.style.display = 'none';
    if (latest && latest.updateAvailable && latest.notes) { notes.textContent = latest.notes; notes.style.display = ''; } else notes.style.display = 'none';
  }
  async function refreshUpdateStatus() {
    try { const u = await api('/api/update/status'); renderUpdate(u); return u; } catch (_) { return null; }
  }
  document.getElementById('updCheckBtn').onclick = async () => {
    const btn = document.getElementById('updCheckBtn');
    btn.disabled = true;
    try { renderUpdate(await api('/api/update/check', { method: 'POST', body: '{}' })); }
    catch (e) { toast('확인 실패: ' + e.message); btn.disabled = false; }
  };
  document.getElementById('updApplyBtn').onclick = async () => {
    if (!confirm('릴레이 서버를 최신 버전으로 업데이트할까요?\n잠시 연결이 끊겼다가 자동으로 다시 연결됩니다.')) return;
    try { renderUpdate(await api('/api/update/apply', { method: 'POST', body: '{}' })); }
    catch (e) { toast('업데이트 시작 실패: ' + e.message); return; }
    watchUpdate();
  };
  function watchUpdate() {
    clearInterval(updPolling);
    let target = null, sawRestart = false;
    const deadline = Date.now() + 180000;
    updPolling = setInterval(async () => {
      if (Date.now() > deadline) { clearInterval(updPolling); toast('업데이트 상태를 확인하지 못했습니다. PC 콘솔을 확인해 주세요.'); return; }
      let u = null;
      try { u = await api('/api/update/status'); } catch (_) { sawRestart = true; }
      if (u) {
        if (u.target) target = u.target;
        if (u.phase === 'restarting') sawRestart = true;
        if (sawRestart && u.phase === 'idle') {
          clearInterval(updPolling);
          if (target && u.relayVersion === target) { toast('v' + target + ' 업데이트 완료 — 화면을 새로 불러옵니다'); setTimeout(() => location.reload(), 900); }
          else { renderUpdate(u); toast('새 버전이 시작되지 못해 v' + u.relayVersion + '(으)로 되돌렸습니다.'); }
          return;
        }
        if (u.phase === 'error') { clearInterval(updPolling); renderUpdate(u); return; }
        renderUpdate(u);
      } else {
        const msg = document.getElementById('updMsg');
        msg.className = 'upd-msg show';
        msg.innerHTML = '<span class="upd-spin"></span>서버 재시작 대기 중...';
      }
    }, 1500);
  }

