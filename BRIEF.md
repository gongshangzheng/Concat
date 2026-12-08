# 任务（原 orch 任务体，改由 agy 执行）

工作区就是当前目录（orch 的 worktree，分支已在）。只改本任务 :FILES: 内的文件；不重构、不动公共 API 形状、不改 openspec/** 与 AGENTS.md。
构建：`source .cargo-env.sh`、`export CARGO_BUILD_JOBS=2`、`export CARGO_TARGET_DIR=/Volumes/LEGION_PSSD/code/concat/src/target`；等 cargo 文件锁是正常的。
收尾：把报告写进 `.orch/report/<task-id>.md`，并在最后用 `hc send mac/t1cy` 发一行结论。

* DOING M4 语音与音频的边界与代价
:PROPERTIES:
:ID: 4b29b989-2ef1-4f88-a6dd-39e2b18e6c3c
:FILES: src/crates/vedit-speech/** src/crates/vedit-audio/**
:RESOURCES: audio-speech
:END:

本条目的清单（每条必须先过证据门）：

- #9 apply_lfr 内层减法下溢（短音频）
- #17 ducking 在 depth_db < 0 时 clamp(min>max) panic
- #19 vedit-speech/sha256.rs 与 sha2 依赖重复
- #20 包络前缀和 2× 内存、NaN 污染后续窗口

证据门怎么过：#9 用 400–719 样本的 16 kHz 音频跑 apply_lfr（debug 下现在 panic，修后不 panic 且尾部补齐）；#17 depth_db = -3.0 跑一次；#20 一个 NaN 样本后所有窗口不得全变 -120 dB。

只改本任务 :FILES: 内的文件；不重构、不动公共 API 形状、不改 openspec/** 与 AGENTS.md。
闸门：`source .cargo-env.sh`、`export CARGO_BUILD_JOBS=2`、`export CARGO_TARGET_DIR=/Volumes/LEGION_PSSD/code/concat/src/target`（共用主检出的热 target，别让每个 worktree 长出自己的 7 GB）、`cargo test --profile quick -p <crate>`；不要 `-p concat` 全量构建。等 cargo 的文件锁是正常的。
** Acceptance Criteria
四条各有红→绿用例或 REJECTED 反例；短音频不 panic、depth_db<0 不 panic、NaN 不污染后续窗口；`cargo test -p vedit-speech -p vedit-audio` 绿。
** Evidence
*** [BLOCKED] 2026-12-08T08:26:09.930Z orch blocked: Herdr outcome: needs-human; status: message
:PROPERTIES:
:RESULT: blocked
:CRITERIA_SHA256: 4ddf08bea3de3129b78bc59152ad78777e070a881bba07bdc3183f1e35ffd5f0
:RECORDED_AT: 2026-12-08T08:26:09.930Z
:END:
[orch:4b29b989-2ef1-4f88-a6dd-39e2b18e6c3c:blocked:t1yk]
Outcome: needs-human
Terminal: t1yk
Permission block (host-blocked): Herdr outcome: needs-human; status: message
(no terminal output) Herdr worker executor-4-fix-ponytail-audit finished with outcome needs-human. Role 'executor' defaults to a pane-less background helper (no terminal.keep or pane.rename). hc read returned no terminal output.
Permission request: task=id:4b29b989-2ef1-4f88-a6dd-39e2b18e6c3c attempt="fix-ponytail-audit-4-e9f46d87-043d-4f3e-87da-9c34a134a886" terminal="t1yk" action=unknown scope=unknown approval=unknown; no approval was given by orch.
Evidence contract: incomplete (Conclusion, Evidence, Uncovered).

Conclusion: (missing)
Evidence: (missing)
Uncovered: (missing)

Result summary:
Herdr outcome: needs-human; status: message
(no terminal output)
