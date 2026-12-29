<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./assets/readme/hero-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="./assets/readme/hero-light.svg">
    <img src="./assets/readme/hero-light.svg" width="100%" alt="gh-pr-comments-fetch: GitHub PR 댓글을 Markdown으로 내보내는 CLI">
  </picture>
</p>

<p align="center"><a href="./README.md">English</a> · <strong>한국어</strong></p>

`gh-pr-comments-fetch`는 GitHub 풀 리퀘스트의 모든 댓글 유형을 댓글별 Markdown 파일로 내보내는 Rust CLI입니다. 인라인 리뷰 댓글, 최상위 리뷰 요약, Conversation 탭 토론 댓글을 병렬로 수집하고, 각 파일에 원본 REST API JSON과 시간순 `index.md`, `AGENTS.md`, `CLAUDE.md` 응답 가이드를 함께 기록합니다.

## 동작 방식

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./assets/readme/how-it-works-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="./assets/readme/how-it-works-light.svg">
    <img src="./assets/readme/how-it-works-light.svg" width="100%" alt="gh-pr-comments-fetch 동작 흐름: URL 검증, 병렬 REST 수집, 임시 스테이징 후 교체">
  </picture>
</p>

CLI는 풀 리퀘스트 URL을 파싱하고 `--force` 없이 기존 출력 디렉터리를 덮어쓰지 않도록 확인한 뒤 `gh auth status`를 검사합니다. 이어서 PR 메타데이터를 읽고 3개 스레드로 `/pulls/{n}/comments`, `/pulls/{n}/reviews`, `/issues/{n}/comments`를 병렬 페이지네이션합니다. 필터링된 댓글과 `index.md`, `AGENTS.md`, `CLAUDE.md`는 임시 디렉터리에 먼저 기록하고, `--force` 교체 중 오류가 나면 백업을 복구해 이전 결과를 보존합니다.

## 빠른 시작

요구 사항: Rust 1.89 이상, 대상 저장소 접근 권한으로 인증된 [GitHub CLI](https://cli.github.com/)(`gh auth login`).

```sh
just install
just run https://github.com/OWNER/REPO/pull/123
```

`just --choose`로 레시피를 대화형으로 선택하거나, `just` 없이 Cargo로 직접 실행할 수 있습니다.

```sh
cargo build --release --locked
./target/release/gh-pr-comments-fetch https://github.com/OWNER/REPO/pull/123
```

## 사용법과 출력

기본 출력 경로는 `./pr-comments`입니다. 기존 디렉터리는 `--force`를 지정하지 않으면 덮어쓰지 않습니다.

```sh
gh-pr-comments-fetch https://github.com/OWNER/REPO/pull/123 \
  --output ./another-directory \
  --force
```

| 옵션 | 기본값 | 설명 |
|---|---|---|
| `<PR_URL>` | 필수 | 전체 GitHub PR URL (`https://github.com/OWNER/REPO/pull/123`) |
| `-o`, `--output <DIR>` | `pr-comments` | Markdown 내보내기 대상 디렉터리 |
| `--force` | `false` | 새 내보내기 스테이징이 끝난 뒤 기존 디렉터리를 교체 |

주요 `just` 레시피:

| 레시피 | 동작 |
|---|---|
| `just build` / `just release` | `--locked`로 디버그 또는 릴리스 바이너리 빌드 |
| `just run <PR_URL> [output]` | 지정 경로로 내보내기(기본값: `pr-comments`) |
| `just run-force <PR_URL> [output]` | 기존 출력 디렉터리를 교체하며 내보내기 |
| `just run-release <PR_URL> [output]` | 릴리스 빌드로 내보내기 |
| `just install` / `just uninstall` | Cargo 전역 bin 디렉터리에 설치 또는 제거 |
| `just verify` | `fmt-check`, `lint`(`clippy -D warnings`), `test` 실행 |

먼저 `pr-comments/index.md`를 여십시오. 각 행은 GitHub 원본 링크와 유형·API 댓글 ID가 포함된 로컬 파일로 연결됩니다.

- `inline-ID.md`: 인라인 리뷰 댓글과 답글
- `review-ID.md`: `APPROVED`, `CHANGES_REQUESTED` 리뷰와 본문이 있는 `COMMENTED` 리뷰(기각·대기·빈 래퍼 리뷰 제외)
- `discussion-ID.md`: Conversation 탭 이슈 댓글
- `bot-meta-ID.md`: Greptile, CodeRabbit 요약·인덱스 댓글(탐색용 분리 분류)

각 댓글 파일에는 작성자, 시각, URL, 유형, 상태, 커밋 ID, 경로·라인·사이드 정보, diff 발췌(있는 경우), 본문 전체, 스레드·리뷰 맥락, 유형에 맞는 `gh` 답글 명령, 원본 REST API JSON 전체가 담깁니다.

제한 사항: GraphQL `reviewThreads.isResolved`는 조회하지 않습니다. action queue에 미응답으로 표시된 인라인 루트 스레드가 GitHub UI에서는 이미 해결된 상태일 수 있습니다.

## 개발과 라이선스

변경 전 포맷 검사, Clippy, 테스트를 실행하십시오.

```sh
just verify
```

MIT (`Cargo.toml`에 선언되어 있으며, 저장소에 별도 `LICENSE` 파일은 없습니다.)
