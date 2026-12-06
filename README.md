# 📡 RisuMote v2.0.0 (리수모트)

> **집에 두고 온 RisuAI를, 주머니에서 꺼내 쓰는 원격 리모트.**

PC에 설치한 **순정 로컬 RisuAI**를 아이폰 · 아이패드 · 안드로이드에서 그대로 이어 쓰게 해 주는 원격 접속 키트입니다.
RisuAI 원본 소스는 한 줄도 고치지 않습니다. 공식 **Plugin API v3.0** 플러그인(`risumote.js`) 하나와 **단일 네이티브 바이너리(`risumote` / `risumote.exe`)**만으로 동작하며, Node.js 설치가 필요하지 않습니다.

- 📦 저장소: <https://github.com/rusinus12-droid/RisuMote>
- ⬇️ 최신 릴리즈 (Windows · Linux · macOS): <https://github.com/rusinus12-droid/RisuMote/releases/latest>

---

## ✨ 주요 기능

### 1. 어디서든 내 PC의 RisuAI로 (원격 접속)
- **순정 로컬 RisuAI를 원격에서**: 클라우드 동기화나 서버 이전 없이 PC의 RisuAI에 휴대폰 브라우저로 접속합니다.
- **Tailscale로 안전하게**: 포트포워딩 없이 내 기기끼리만 연결되는 사설망(Tailscale)과 보안 토큰으로 접속합니다.
- **봇 · 채팅방 · 에셋 그대로**: 봇 검색, 채팅방 전환, 새 방 만들기, 메시지 수정 · 삭제, 인라인 에셋 및 인레이(`{{inlay::...}}`)를 표시합니다.
- **백엔드 모듈 · 플러그인 엔진**: Lua 5.4 (`mlua`), 정규식 스크립트, QuickJS-NG 기반 RisuAI v3 백엔드 플러그인(`beforeRequest`/`bodyIntercepter`/`afterRequest`/`editDisplay`/Live GUI), TTS · 이미지 생성(NovelAI/ComfyUI)까지 단일 Rust 바이너리에 내장되어 있습니다.
- **외출 모드 · 모바일 웹앱 10종 테마**: 모바일 원격 웹 UI에서 에셋 표시 제어, Gemini/Claude/ChatGPT 테마, EPUB 세피아/다크 3D 책장 넘김 지원.
- **원격 업데이트 & 자동 롤백**: `🧩 모듈/설정` 탭에서 공식 GitHub 릴리즈를 원클릭 적용하며, 기동 실패 시 이전 버전으로 자동 복구됩니다.

---

## 📦 구성 파일

| 파일 | 설명 |
|---|---|
| `risumote.exe` / `risumote` | 단일 Rust 릴리즈 바이너리 (중계 서버 · 모바일 웹앱 · 모델 라우터 · Lua/QuickJS/TTS/이미지 엔진 · CLI · 업데이터 내장) |
| `risumote.js` | PC RisuAI에 설치하는 원격 브릿지 플러그인 (API v3.0). RisuAI가 자동 업데이트를 확인합니다. |
| `01-start-risumote-remote.bat` / `.sh` | 중계 서버 실행 런처 (토큰 자동 생성 + Tailscale IP 표시) |
| `02-stop-risumote-remote.bat` / `.sh` | 실행 중인 중계 서버를 찾아 종료하는 런처 (`risumote stop`) |
| `03-update-risumote.bat` / `.sh` | 서버를 끈 상태에서 PC에서 직접 업데이트하는 런처 (`risumote update --apply`) |
| `04-change-risumote-port.bat` / `.sh` | 중계 서버 포트를 변경 · 초기화하는 툴 (`risumote admin port`) |
| `05-rotate-risumote-token.bat` / `.sh` | 기존 보안 토큰을 폐기 · 재발급 · 직접 변경하는 툴 (`risumote admin token`) |
| `prompt/Leave_RisuAI_Preset.risup` / `.html` | 내장 **Leave r2** 프리셋 및 HTML 가이드 |

---

## 🚀 처음 설치하기

### 1단계 — PC RisuAI에 플러그인 설치
1. [최신 릴리즈](https://github.com/rusinus12-droid/RisuMote/releases/latest)에서 OS에 맞는 패키지(`RisuMote-x.y.z-windows-x86_64.zip`, `linux-x86_64.zip`, `macos-arm64.zip`, `macos-x86_64.zip`)를 받아 압축을 풉니다.
2. PC RisuAI → **설정 → 플러그인 → 플러그인 추가**에서 `risumote.js`를 불러옵니다.
3. 햄버거 메뉴(☰)에 **`RisuMote 원격 접속`** 아이콘이 생기고, 설정 목록에 **`RisuMote 원격 접속 (Remote)`**이 보이면 완료입니다.

### 2단계 — PC에서 중계 서버 켜기
1. 압축을 푼 폴더에서 `01-start-risumote-remote.bat`(macOS/Linux는 `./01-start-risumote-remote.sh`) 또는 `./risumote serve`를 실행합니다.
   - 기본 포트는 `8787`이며, `04-change-risumote-port` 또는 `risumote admin port set 9000`으로 변경할 수 있습니다.
   - 토큰 관리는 `05-rotate-risumote-token` 또는 `risumote admin token --rotate`를 사용합니다.
2. 창에 표시되는 **`Security Token`**을 복사합니다.
3. PC RisuAI → 설정 → **`RisuMote 원격 접속 (Remote)`**(햄버거 메뉴의 휴대폰 아이콘도 같은 화면) → `원격 브릿지 활성화` ON, 주소 `http://127.0.0.1:8787` 및 토큰 입력 후 **저장 및 연결**을 누릅니다.

### 3단계 — Tailscale로 휴대폰 연결하기
1. PC와 휴대폰에 [Tailscale](https://tailscale.com/download)을 설치하고 **같은 계정**으로 로그인합니다.
2. 휴대폰 브라우저에서 `http://<PC-Tailscale-IP>:8787`에 접속해 보안 토큰을 입력합니다.
   - **Windows 방화벽** 필요 시(관리자 PowerShell):
     ```powershell
     netsh advfirewall firewall add rule name="RisuMote Relay 8787" dir=in action=allow protocol=TCP localport=8787
     ```

### 4단계 — (선택) 휴대폰에서 모델 실시간 전환
1. PC RisuAI → **설정 → 모델 → `Custom API`**:
   - **URL**: `http://127.0.0.1:8787/v1/chat/completions`
   - **API 키**: `Security Token`
   - **모델 이름**: `risumote-router`

---

## 🔄 업데이트

| 대상 | 방법 |
|---|---|
| **중계 서버** (`risumote` / `risumote.exe`) | 휴대폰 `🧩 모듈/설정` → **🔄 업데이트** → `서버 업데이트`, 또는 서버 중지 후 `03-update-risumote.bat`(`.sh`) 실행 |
| **플러그인** (`risumote.js`) | RisuAI가 `//@update-url`로 새 버전을 확인해 업데이트합니다. |

업데이터는 [공식 릴리즈](https://github.com/rusinus12-droid/RisuMote/releases)만 받아 아래 검증을 모두 통과한 뒤에만 파일을 교체합니다.

1. GitHub 정식 릴리즈의 OS/아키텍처별 파일 `RisuMote-x.y.z-<platform>.zip` (HTTPS 공식 URL만 허용)
2. GitHub 릴리즈 `sha256:` 다이제스트 대조
3. ZIP 구조 · 경로 트래버설 · CRC32 · 크기 상한 검증
4. `update-manifest.json` (`risumote.update-manifest.v2`) 플랫폼 · 버전 · 태그 · 정책 검증
5. `SHA256SUMS.txt` 전 파일 해시 검증 및 실행 바이너리 헤더(PE/ELF/Mach-O) 확인

교체 전 `.update/backups/`에 백업을 생성하며, 새 버전 기동이 20초 내 비정상 종료되면 자동으로 이전 버전으로 롤백합니다. `.risumote-token`, `.risumote-config.json` 등 사용자 데이터는 건드리지 않으며, 기존 RisuStand(`.risustand-*`) 설정·토큰·플러그인 저장소도 자동으로 읽어 이어서 사용합니다.

---

## 🏷️ 릴리즈 만들기 (관리자용)

`.github/workflows/manual-release.yml` — GitHub Actions에서 **Windows · Linux · macOS (ARM64/x86_64)** 4개 바이너리를 동시 빌드 · 검증 · 패키징하여 단일 GitHub Release로 배포합니다.

로컬 개발/검증:
```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release --bin risumote
node tools/build_release.cjs --check
node --test "tests/release_tools_test.cjs"
```

---

## 🔒 보안 · 개인정보
- `.risumote-token`, `.risumote-config.json` 등 개인 설정 파일은 `.gitignore`에 의해 추적에서 제외되며, 릴리즈 빌더는 비밀 값 포함 시 빌드를 거부합니다.
- 모든 API는 `X-RisuMote-Token`(레거시 `X-RisuStand-Token` 호환) 또는 `Authorization: Bearer` 헤더 인증만 허용합니다.
- 브라우저는 신뢰된 출처만 CORS 허용하며, 60초 내 로그인 실패 15회 시 IP를 일시 차단(`429`)합니다.

## 📄 라이선스

[LIBRA 라이선스 1.0](LICENSE.txt)을 따릅니다. 오픈소스 라이선스가 아닙니다.
원작자의 명시적 허가 없이 리버스 엔지니어링, 분석, 개조, 재배포를 할 수 없습니다.
허가를 받은 사람은 그 증거를 보관하고, 요구가 있으면 제시해야 합니다.

- 공식 원문: <https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt>
- 허가 요청: <https://github.com/rusinus12-droid/LIBRA-License/issues>
- 이전 배포본: 구 RisuStand `v1.4.0`까지 `PolyForm Noncommercial License 1.0.0`으로 배포된 사본은 수령인에 대하여 계속 해당 라이선스를 따릅니다.
