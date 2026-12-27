# Whathis

[English summary](#english)

화면의 한 부분을 골라 번역하거나 질문하는 Windows 트레이 앱입니다. Rust와 Win32만 쓰는 실행 파일 하나입니다.

## 내려받기

1. [Releases](https://github.com/motemoa96/whathis/releases)에서 `whathis-<버전>-windows-x64.zip`과 `.sha256` 파일을 받습니다.
2. PowerShell에서 해시를 구해 `.sha256` 파일에 적힌 값과 같은지 봅니다.

   ```powershell
   Get-FileHash .\whathis-0.1.0-windows-x64.zip
   ```

3. 압축을 풀고 `whathis.exe`를 실행합니다. 설치 과정은 없고, 트레이에 아이콘이 생깁니다.

- 코드 서명이 없어 "Windows의 PC 보호" 창이 뜰 수 있습니다. 해시가 같으면 [추가 정보] → [실행]을 누릅니다.
- "VCRUNTIME140.dll이(가) 없어 코드 실행을 진행할 수 없습니다"라는 오류가 보이면 [Microsoft Visual C++ 재배포 패키지(x64)](https://aka.ms/vc14/vc_redist.x64.exe)를 설치하고 다시 실행합니다. 이 패키지는 ZIP에 넣지 않았습니다([Microsoft 안내](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist)).

## Ollama 준비

이 PC에서만 처리하려면 그림을 읽는 모델이 든 로컬 서버가 필요합니다. [Ollama](https://ollama.com/download)를 설치하고 모델을 받습니다.

```powershell
ollama pull gemma4
```

Ollama가 켜져 있으면 whathis의 `로컬 LLM` 연결(`http://127.0.0.1:11434/v1`)에서 [목록 갱신]을 눌러 모델을 고를 수 있습니다.
모델을 메모리에 올리는 첫 답변은 느립니다. 시험한 PC에서 짧은 글은 첫 답변이 약 10초, 그다음은 1초 안쪽이었습니다.

## 쓰는 법

1. 처음 켜면 안내를 확인합니다. 확인하면 `로컬 LLM` 연결이 하나 만들어집니다.
2. 설정 창에서 모델을 고르고 [적용]을 누른 뒤 [시험하기]로 확인합니다.
3. `Ctrl+Shift+Q`를 누르거나 마우스 오른쪽 단추를 길게 눌러 화면을 고릅니다.
4. 질문 없이 보내면 번역하고, 질문을 적으면 답합니다. 이어서 물을 수 있습니다.

번역과 답변 언어, 단축키, 지시문, 대화 저장(Markdown과 PNG)은 설정 창에서 바꿉니다. 화면 언어는 한국어, 영어,
일본어, 중국어입니다.

## 연결

- **서버**: OpenAI 호환 주소. Ollama 같은 이 PC의 서버나 `https` 서비스
- **명령**: 이 PC에 설치한 AI 명령줄 프로그램. 실행하는 방법과 답을 읽는 방법을 JSON 파일로 정합니다.

연결은 `%LOCALAPPDATA%\whathis\connections`에 파일로 저장됩니다. 규격은 [docs/connections.md](https://github.com/motemoa96/whathis/blob/HEAD/docs/connections.md)에 있습니다.

실제로 시험한 서버와 모델은 Windows 11(64비트)의 Ollama와 `gemma4:latest`입니다.

## 전송과 키

- 보내기를 누를 때만 고른 화면, 질문, 지시문, 이전 문답을 고른 연결 하나로 보냅니다. 질문 없이 번역할 때는 이전 문답을 보내지 않습니다.
- 서버가 추론 끄기나 온도 같은 선택 항목을 거절하면 그 항목을 빼고 같은 주소로 많아야 두 번 더 보냅니다.
- 모델 목록은 [목록 갱신]을 누를 때와 하루에 한 번 요청합니다. 화면과 질문은 보내지 않습니다.
- 처음 쓰는 주소와 프로그램은 먼저 동의를 받습니다. 서버는 스킴, 호스트, 포트가 같으면 다시 묻지 않습니다. 설정 창에서 철회할 수 있습니다.
- 이 PC의 서버도 외부 모델로 넘길 수 있습니다. 알아낼 수 있으면 "외부 전송"으로 표시합니다. 트레이 메뉴에서는 이 PC 밖의 서버, 명령 연결, 갈 곳을 알 수 없는 연결에도 표시합니다.
- 서버 키는 Windows 사용자 계정으로 암호화해 저장합니다. 연결 파일이나 설정 파일에는 적지 않습니다. 저장한 키는 경로까지 같은 주소에만 보냅니다.
- [목록 갱신]은 입력칸에 적은 키가 있으면 저장하기 전이라도 그 키를 보냅니다.
- 서비스의 약관과 요금은 사용자 책임입니다.
- 개발자에게 오는 자료는 없습니다. 자세한 내용은 [PRIVACY.md](PRIVACY.md)에 있습니다.

## 알려진 한계

- 파일 이름이나 폴더 이름도 번역할 수 있습니다.
- 아주 작은 글자가 30줄 넘게 든 화면은 몇 줄이 빠질 수 있습니다. 나눠서 골라 보세요.
- 모델의 답은 틀릴 수 있습니다. 같은 글도 고른 범위가 조금 다르면 번역이 달라질 수 있습니다.
- 1024×768처럼 작은 화면에서는 설정 창이 화면 밖으로 조금 나갈 수 있습니다.
- 서버의 응답에 저장한 키가 섞여 있으면 가리지만, 8자보다 짧은 키는 가리지 않습니다.
- 명령 연결로 실행한 프로그램이 스스로 하는 일은 막지 못합니다.

## 지우기

트레이 메뉴에서 앱을 종료하고 `whathis.exe`와 `%LOCALAPPDATA%\whathis` 폴더를 지웁니다. 폴더를 지우면 설정, 연결, 키, 기본 위치에
저장한 대화가 함께 지워집니다. 다른 폴더에 저장한 대화와 Ollama, Ollama의 모델은 따로 지웁니다.

## 빌드

[Rust](https://rustup.rs)와 Visual Studio Build Tools의 C++ 도구가 필요합니다. 릴리스는 Rust 1.100.1로 만듭니다.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
.\target\release\whathis.exe
```

그냥 `cargo build --release`로 만들면 사용자 폴더 이름이 든 라이브러리 소스 경로가 `whathis.exe`에 남습니다.
만든 파일을 다른 사람에게 줄 때는 위의 스크립트를 쓰세요. 경로를 바꿔 빌드하고, 남은 경로가 없는지 검사합니다.

시험은 두 번에 나눠 돌립니다. 보이지 않는 데스크톱에서 돌므로 화면에 창이 뜨지 않습니다.

```powershell
cargo test --locked -- --skip timed_
cargo test --locked -- --test-threads=1 timed_
```

시간 상한을 직접 판정하는 시험은 다른 시험과 함께 돌면 늦어질 수 있어 하나씩 돌립니다. 새로 만드는 시험도 그렇다면 이름을 `timed_`로 시작하세요.

## 문서

- [개인정보 안내](PRIVACY.md)
- [보안 제보](https://github.com/motemoa96/whathis/blob/HEAD/SECURITY.md): 공개 Issue에 키나 캡처 화면을 올리지 마세요.
- [연결 파일 규격](https://github.com/motemoa96/whathis/blob/HEAD/docs/connections.md)
- [다른 저작물 고지](THIRD_PARTY_NOTICES.md)
- 문의와 오류 제보: [GitHub Issues](https://github.com/motemoa96/whathis/issues)

[MIT 라이선스](LICENSE)로 배포합니다.

## English

Whathis is a small Windows tray app. Select part of the screen to translate it, or ask a question about it.
The interface is available in Korean, English, Japanese and Chinese.

- **Install**: download the ZIP from [Releases](https://github.com/motemoa96/whathis/releases), compare its SHA-256 with the `.sha256` file,
  unzip it and run `whathis.exe`. The file is not code-signed, so Windows SmartScreen may show a warning.
  If Windows says "The code execution cannot proceed because VCRUNTIME140.dll was not found", install the
  [Microsoft Visual C++ Redistributable (x64)](https://aka.ms/vc14/vc_redist.x64.exe). It is not included in the ZIP.
- **Model**: you need a model that can read images. Tested with [Ollama](https://ollama.com/download) and `gemma4:latest` on 64-bit Windows 11.
  The first answer is slow while the model loads.
- **Where your data goes**: the selected area, your question, your instructions and earlier messages go only to the server or program you choose.
  If the server rejects an optional setting, the request is sent to the same address again, at most two more times.
  The app asks for consent once per scheme, host and port. A saved key is sent only to the exact address it was saved for, but
  [Refresh list] sends a key you have typed even before you save it. The model list is also requested once a day.
  Nothing is sent to the developer. Saved keys are encrypted for your Windows account, and saving conversations is off by default.
  A program you connect may keep its own copies. See [PRIVACY.md](PRIVACY.md) (Korean).
- **Remove**: quit from the tray menu, then delete `whathis.exe` and `%LOCALAPPDATA%\whathis`.
- **Licence**: [MIT](LICENSE). Third-party notices are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
