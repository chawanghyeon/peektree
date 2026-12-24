# peektree

에이전트가 워크트리마다 고친 코드를 터미널에서 읽고 검토하고 간단히 고치는 도구입니다. 저장을 누른 파일만 바꾸고, git 상태를 바꾸거나 설정 파일을 남기지 않습니다.

- 모든 워크트리를 최근에 고친 순서로 보여 주고, 에이전트가 고치면 바로 따라 바뀝니다.
- 커밋하지 않은 변경, 커밋 하나, main이나 staging에서 갈라진 뒤의 전체 변경을 나란히 보여 줍니다.
- 전체 변경은 다른 브랜치와도 비교합니다. diff 메뉴에서 `다른 브랜치 ▾`를 누르고 이름을 쳐서 고릅니다. 로컬과 원격에 같은 이름이 있으면 한 줄로 합치고, 그중 더 가까운 갈라진 지점부터 비교합니다. 고른 브랜치는 커밋 목록과 Git 메뉴의 ↑↓ 수에도 쓰이고, 껐다 켜면 처음 기준으로 돌아갑니다.
- Python 이름을 누르면 정의로 가고, 정의에서 누르면 사용하는 곳이 나옵니다. [ty](https://docs.astral.sh/ty/)가 답합니다.
- 브랜치, 원격, stash, 태그, 서브모듈, 커밋 그래프를 폴더에 꺼내지 않고 읽습니다.
- 지금 코드를 누르면 바로 고치고 저장할 수 있습니다.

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
| Ctrl+F | 연 파일에서 글자 찾기. Enter나 ↓는 다음, ↑는 이전 맞은 곳 |
| Ctrl+F 두 번 | 보고 있는 워크트리, 브랜치, 커밋의 모든 파일에서 글자 찾기 |
| 줄 번호 클릭, 끌기 | 지금 코드의 위치를 `src/app/main.py:4`, `src/app/main.py:4-9`처럼 복사 |
| 휠 클릭, 오른쪽 클릭, Backspace, Alt+← | 뒤로 |
| Tab, 1~5 | 메뉴 바꾸기(Git, 파일, diff, 미커밋, 커밋). 지금 메뉴를 다시 고르면 목록 접기 |
| ↑ ↓ ← → Enter | 목록이나 커밋 그래프에서 옮기고, 접고 펼치고, 고르기. 그래프에서 ←는 왼쪽 목록으로, 목록의 커밋 그래프에서 →는 그래프로 |
| Space, PageUp, PageDown, Home, End, J, K | 코드 넘기기 |
| N, Shift+N | diff에서 다음 변경, 이전 변경. 파일의 끝에서는 목록의 다음 파일, 앞 파일로 넘어가기 |
| Q, Ctrl+C | 끝내기 |

지금 파일의 코드나 diff의 오른쪽을 누르면 커서가 생기고, 그동안 키는 글자로 들어갑니다.

| 고치는 동안 | 하는 일 |
| --- | --- |
| Ctrl+S | 저장 |
| Esc | 그만두기. 저장하지 않은 글자는 Esc를 두 번 눌러야 버립니다 |
| Tab | 들여쓰기. 탭을 쓰는 파일에는 탭, 나머지에는 빈칸 넷 |
| Ctrl+D, Ctrl+U | 코드 넘기기 |
| 휠 클릭, 오른쪽 클릭, Alt+← | 뒤로 |

- 저장하지 않고 다른 파일로 가거나 끝내려 하면 멈추고 알립니다.
- 고치는 사이 에이전트가 같은 파일을 바꾸면 저장하지 않고 알립니다. 한 번 더 누르면 덮어씁니다.
- 되돌리기(Ctrl+Z)와 글자 범위 선택은 없습니다.
- 지난 커밋, 브랜치, stash, 외부 패키지, UTF-8이 아닌 파일, 링크 파일, 빈 파일은 고칠 수 없습니다.

터미널이 Cmd+클릭을 직접 쓰는 경우에는 Option(Alt)+클릭도 같은 일을 합니다. 글자를 골라 복사하려면 Shift를 누른 채 끕니다. macOS 기본 터미널에서는 Fn을 누릅니다.

## 알아 둘 것

- WSL에서는 저장소를 `/mnt/c`가 아니라 WSL 안에 두는 편이 좋습니다. `/mnt/c`에서는 변경 알림이 오지 않아 몇 초마다 다시 읽습니다.
- 가상환경이 없는 워크트리는 메인 폴더의 `.venv`로 외부 패키지를 찾습니다.
- 줄 위치는 macOS에서는 `pbcopy`, Windows와 WSL에서는 `clip.exe`(한글이 든 경로는 PowerShell)로 복사합니다. 그 밖의 Linux에서는 터미널에 맡기므로(OSC 52) 이를 받지 않는 터미널에서는 복사되지 않습니다.
- 글꼴은 터미널 설정을 따릅니다. D2Coding을 권합니다.
- 트리의 그림은 sixel이나 kitty 방식으로 그림을 그리는 터미널(Windows Terminal 1.22 이상, WezTerm, Ghostty, kitty 등)에서 나옵니다. 나머지 터미널과 Windows용 peektree에서는 이모지가 폴더와 파일 종류를 알려 주고, 메뉴는 글자로 나옵니다.

## 그림의 출처

폴더와 파일 그림은 [Material Icon Theme](https://github.com/material-extensions/vscode-material-icon-theme) 5.41.0에서 가져왔습니다. MIT 라이선스이고 전문은 [src/icons/LICENSE](src/icons/LICENSE)에 있습니다.

메뉴와 Git 목록의 선 그림은 직접 그렸습니다.
