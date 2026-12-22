# peektree

에이전트가 워크트리마다 고친 코드를 터미널에서 읽고 검토하는 도구입니다. 저장소를 바꾸지 않고 읽기만 하며, 어떤 파일도 남기지 않습니다.

- 모든 워크트리를 최근에 고친 순서로 보여 주고, 에이전트가 고치면 바로 따라 바뀝니다.
- 커밋하지 않은 변경, 커밋 하나, main이나 staging에서 갈라진 뒤의 전체 변경을 나란히 보여 줍니다.
- Python 이름을 누르면 정의로 가고, 정의에서 누르면 사용하는 곳이 나옵니다. [ty](https://docs.astral.sh/ty/)가 답합니다.
- 브랜치, 원격, stash, 태그, 서브모듈, 커밋 그래프를 폴더에 꺼내지 않고 읽습니다.

## 설치

[Rust](https://rustup.rs)와 git이 필요합니다. Windows에서는 Visual Studio의 C++ 빌드 도구, WSL에서는 `build-essential`도 필요합니다.

```bash
cargo install --locked --git https://github.com/chawanghyeon/peektree
```

정의로 이동하려면 ty가 있어야 합니다. 저장소의 `.venv`, `PATH`, VS Code의 ty 확장 순서로 찾습니다. 없으면 설치합니다.

```bash
uv tool install ty
```

## 실행

```bash
peektree
```

지금 폴더가 들어 있는 저장소를 엽니다. 다른 저장소는 `peektree 폴더`로 엽니다.

| 입력 | 하는 일 |
| --- | --- |
| Cmd+클릭 (Windows, WSL은 Ctrl+클릭) | 정의로 이동, 정의에서는 사용하는 곳 |
| Ctrl+P | 파일 찾기 |
| Backspace, Alt+← | 뒤로 |
| Tab, 1~5 | 메뉴 바꾸기 |
| ↑ ↓ ← → Enter | 목록에서 옮기고, 접고 펼치고, 고르기 |
| Space, PageUp, PageDown, Home, End, J, K | 코드 넘기기 |
| Q, Ctrl+C | 끝내기 |

터미널이 Cmd+클릭을 직접 쓰는 경우에는 Option(Alt)+클릭도 같은 일을 합니다. 글자를 골라 복사하려면 Shift를 누른 채 끕니다. macOS 기본 터미널에서는 Fn을 누릅니다.

## 알아 둘 것

- WSL에서는 저장소를 `/mnt/c`가 아니라 WSL 안에 두는 편이 좋습니다. `/mnt/c`에서는 변경 알림이 오지 않아 몇 초마다 다시 읽습니다.
- 가상환경이 없는 워크트리는 메인 폴더의 `.venv`로 외부 패키지를 찾습니다.
- 글꼴은 터미널 설정을 따릅니다. D2Coding을 권합니다.
