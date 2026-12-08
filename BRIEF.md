# 任务（原 orch 任务体，改由 agy 执行）

工作区就是当前目录（orch 的 worktree，分支已在）。只改本任务 :FILES: 内的文件；不重构、不动公共 API 形状、不改 openspec/** 与 AGENTS.md。
构建：`source .cargo-env.sh`、`export CARGO_BUILD_JOBS=2`、`export CARGO_TARGET_DIR=/Volumes/LEGION_PSSD/code/concat/src/target`；等 cargo 文件锁是正常的。
收尾：把报告写进 `.orch/report/<task-id>.md`，并在最后用 `hc send mac/t1cy` 发一行结论。

* DOING M5 工程生命周期与代理
:PROPERTIES:
:ID: 1d5ecb9f-1ddf-4db9-88cf-4ef6596c1293
:FILES: src/crates/concat/src/studio/project_files.rs src/crates/concat-host/src/proxy.rs
:RESOURCES: studio-host
:END:

本条目的清单（每条必须先过证据门）：

- #6 release_project 不重置 analysis/review（切项目后分析卡死、旧转写误剪新项目）
- #10 sweep 删掉正在编码的 .part.mp4

证据门怎么过：#6 打开项目 A 起分析、切到 B，断言 analysis 已重置且 job 被取消；#10 让 write() 停在写出 .part.mp4 的位置再调 sweep，断言文件仍在。

只改本任务 :FILES: 内的文件；不重构、不动公共 API 形状、不改 openspec/** 与 AGENTS.md。
闸门：`source .cargo-env.sh`、`export CARGO_BUILD_JOBS=2`、`export CARGO_TARGET_DIR=/Volumes/LEGION_PSSD/code/concat/src/target`（共用主检出的热 target，别让每个 worktree 长出自己的 7 GB）、`cargo test --profile quick -p <crate>`；不要 `-p concat` 全量构建。等 cargo 的文件锁是正常的。
** Acceptance Criteria
两条各有红→绿用例或 REJECTED 反例；切项目后 analysis 重置、sweep 不删在写分片。
** Evidence
*** [BLOCKED] 2026-12-08T08:26:45.304Z orch blocked: evidence contract missing Conclusion, Evidence, Uncovered
:PROPERTIES:
:RESULT: blocked
:CRITERIA_SHA256: 807dd7e3dff880ae4735b48f460178c1ec54a9ce8cc6d45b22e788f03e336eec
:RECORDED_AT: 2026-12-08T08:26:45.304Z
:END:
[orch:1d5ecb9f-1ddf-4db9-88cf-4ef6596c1293:blocked:t1ym]
Outcome: success
Terminal: t1ym
Evidence contract: incomplete (Conclusion, Evidence, Uncovered); recorded as blocked instead of pass.

Conclusion: (missing)
Evidence: (missing)
Uncovered: (missing)

Result summary:
Herdr outcome: success; status: status idle
(no terminal output)

* DONE M6 导出拒绝坏输入
:PROPERTIES:
:ID: 03f3c7ca-4d6e-4680-9f94-46beb04d3ba7
:FILES: src/crates/concat-export/**
:RESOURCES: export
:END:

本条目的清单（每条必须先过证据门）：

- #15 负时长 clip 未拦、超大 track 序号直接分配（panic / OOM）
- #14 导出侧对裸相对输出路径的目录处理

证据门怎么过：反序列化一条负时长 clip 与一条 track 很大的请求，断言返回错误而不是 panic/OOM；裸文件名输出应成功。

只改本任务 :FILES: 内的文件；不重构、不动公共 API 形状、不改 openspec/** 与 AGENTS.md。
闸门：`source .cargo-env.sh`、`export CARGO_BUILD_JOBS=2`、`export CARGO_TARGET_DIR=/Volumes/LEGION_PSSD/code/concat/src/target`（共用主检出的热 target，别让每个 worktree 长出自己的 7 GB）、`cargo test --profile quick -p <crate>`；不要 `-p concat` 全量构建。等 cargo 的文件锁是正常的。
** Acceptance Criteria
负时长与大 track 返回错误而非 panic/OOM；裸文件名输出成功；有红→绿或 REJECTED 证据。
** Evidence
*** [BLOCKED] 2026-12-08T05:38:46.685Z orch blocked: evidence contract missing Conclusion, Evidence, Uncovered
:PROPERTIES:
:RESULT: blocked
:CRITERIA_SHA256: 4686b465d826dc8a4c3b5999d3846f665baf4a6bf24d3e998d88183f83e7a020
:RECORDED_AT: 2026-12-08T05:38:46.685Z
:END:
[orch:03f3c7ca-4d6e-4680-9f94-46beb04d3ba7:blocked:t1x8]
Outcome: success
Terminal: t1x8
Evidence contract: incomplete (Conclusion, Evidence, Uncovered); recorded as blocked instead of pass.

Conclusion: (missing)
Evidence: (missing)
Uncovered: (missing)

Result summary:
Herdr outcome: success; status: status idle
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────

────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
~/.worktrees/concat/orch-fix-ponytail-audit-6 (orch/fix-ponytail-audit/6)
0.0%/1.0M (auto)                                                                                                                                                  opencode-go/deepseek-v4.1-flash • high
*** [PASS] 2026-12-08T08:21:50.065Z executor report + planner's own test run on the merged tree
:PROPERTIES:
:RESULT: pass
:CRITERIA_SHA256: 4686b465d826dc8a4c3b5999d3846f665baf4a6bf24d3e998d88183f83e7a020
:RECORDED_AT: 2026-12-08T08:21:50.065Z
:END:
# M6 导出拒绝坏输入 — executor report

- Change: `fix-ponytail-audit`, task id `03f3c7ca-4d6e-4680-9f94-46beb04d3ba7` (position 6)
- Workspace: `/Users/zhengxinyu/.worktrees/concat/orch-fix-ponytail-audit-6`
- Branch: `orch/fix-ponytail-audit/6`
- Commit: `f638b073 export: refuse a clip of negative length and a track the stack cannot hold`
- Run-id: `fix-ponytail-audit-6-f2a39dd6-3645-4af6-9085-ad68d914d9c8`

## 结论

条目 #15 确认成立并修掉（两个真实 panic，已复现）；条目 #14 **REJECTED**——导出侧对裸相对输出路径的处理本来就是对的，
实测一次裸名导出成功，加了一条整段导出用例把它钉住。没有改公共 API 形状，没有动 `openspec/**` 与 `AGENTS.md`。

## #15 负时长 clip、超大 track（红 → 绿）

### 红（改之前，先写的用例）

`cargo test --profile quick -p concat-export --lib -- a_request_`：

```
running 2 tests
test tests::a_request_naming_an_enormous_track_is_refused ... FAILED
test tests::a_request_with_a_clip_of_negative_length_is_refused ... FAILED

---- tests::a_request_naming_an_enormous_track_is_refused stdout ----
thread '...' panicked at crates/concat-export/src/resolve.rs:350:51:
index out of bounds: the len is 0 but the index is 18446744073709551615

---- tests::a_request_with_a_clip_of_negative_length_is_refused stdout ----
thread '...' panicked at crates/concat-core/src/time.rs:445:9:
TimeRange duration must not be negative

test result: FAILED. 0 passed; 2 failed
```

因果链（读代码确认，不靠猜）：

1. `render_on` 只查了 `clips.is_empty()`、帧率、帧尺寸；`ExportClip.duration` 与 `.track` 从 JSON 直接进引擎。
2. 负时长：`resolve::clip_end` 把结束时间量化成 `Rational` 后减起点，得到负 `duration`；
   `build_timeline` 里 `if duration.is_zero()` 放行负值，`concat_core::timeline::Clip::new` 收下它，
   引擎在构造 `TimeRange` 时**断言 panic**（`concat-core/src/time.rs:445`）。
3. 超大 track：`build_timeline` 先算
   `let lanes = visible.iter().map(|c| c.track).max().unwrap_or(0) + 1;` 再 `(0..lanes).map(add_track).collect()`。
   于是 `track = 1_000_000` 要建一百万个 track（OOM 路径）；`track = usize::MAX` 在 release（`quick` 继承 release，
   overflow-checks 关）里 `+1` 回绕成 0，`tracks[usize::MAX]` 直接 index panic（上面那条）。
4. `resolve_transitions_at` 里的 `next_lane = max + 1` 与 `on_their_own_lanes` 的 `clip.track *= 2` 是同一族的
   加/乘溢出，
Report: /Users/zhengxinyu/.worktrees/concat/orch-fix-ponytail-audit-6/.orch/report/03f3c7ca-4d6e-4680-9f94-46beb04d3ba7.md (8893 bytes, 163 lines)

* DONE M7 脚本与门禁不再说谎
:PROPERTIES:
:ID: 75c5f46e-efd4-4aa7-8930-2cee3237b93b
:FILES: models/mirror.sh scripts/orch-gate.sh experiments/e2e/run.ps1 scripts/windows-edited-export.ps1 scripts/windows-zh-smoke.ps1
:RESOURCES: scripts
:END:

本条目的清单（每条必须先过证据门）：

- #11 mirror.sh 分片实参错位却报 PASS
- #12 orch-gate.sh crate 名单手写、缺 vedit-speech、has_package 精确匹配失效
- #18 run.ps1 仍用 Get-FileHash（兄弟脚本已修）

证据门怎么过：#11 用本地 http 服务 + 一个 >16 MiB 的假资产跑分片路径；#12 断言 gate 覆盖 vedit-speech（或改成从 cargo metadata 推导后跑一遍 verify）；#18 在 PowerShell 5.1 裸壳里跑 run.ps1 的哈希函数。

只改本任务 :FILES: 内的文件；不重构、不动公共 API 形状、不改 openspec/** 与 AGENTS.md。
闸门：`source .cargo-env.sh`、`export CARGO_BUILD_JOBS=2`、`export CARGO_TARGET_DIR=/Volumes/LEGION_PSSD/code/concat/src/target`（共用主检出的热 target，别让每个 worktree 长出自己的 7 GB）、`cargo test --profile quick -p <crate>`；不要 `-p concat` 全量构建。等 cargo 的文件锁是正常的。
** Acceptance Criteria
三条各有可复核证据；gate 覆盖 vedit-speech（或改为 cargo metadata 推导）；mirror 分片失败时非零退出。
** Evidence
*** [BLOCKED] 2026-12-08T05:33:02.582Z orch blocked: Herdr outcome: needs-human; status: status blocked
:PROPERTIES:
:RESULT: blocked
:CRITERIA_SHA256: dcebdf0615880e386cc39f451dfce4ff403d9b07bcae9a05b6caaa15696509a2
:RECORDED_AT: 2026-12-08T05:33:02.582Z
:END:
[orch:75c5f46e-efd4-4aa7-8930-2cee3237b93b:blocked:t1x5]
Outcome: needs-human
Terminal: t1x5
Permission block (host-blocked): Herdr outcome: needs-human; status: status blocked
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────

 Trust project folder?
 /Users/zhengxinyu/.worktrees/concat/orch-fix-ponytail-audit-7

 This allows pi to load .pi settings and resources, install missing project packages, and execute project extensions.

 → Trust
   Trust parent folder (/Users/zhengxinyu/.worktrees/concat)
   Trust (this session only)
   Do not trust
   Do not trust (this session only)

 ↑↓ navigate  enter select  escape/ctrl+c cancel

──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────── Herdr worker executor-7-fix-ponytail-audit finished with outcome needs-human. Role 'executor' defaults to a pane-less background helper (no terminal.keep or pane.rename).
Permission request: task=id:75c5f46e-efd4-4aa7-8930-2cee3237b93b attempt="fix-ponytail-audit-7-776620ac-f16d-4621-88ae-e018f565e3c7" terminal="t1x5" action=unknown scope=unknown approval=unknown; no approval was given by orch.
Evidence contract: incomplete (Conclusion, Evidence, Uncovered).

Conclusion: (missing)
Evidence: (missing)
Uncovered: (missing)

Result summary:
Herdr outcome: needs-human; status: status blocked
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────

 Trust project folder?
 /Users/zhengxinyu/.worktrees/concat/orch-fix-ponytail-audit-7

 This allows pi to load .pi settings and resources, install missing project packages, and execute project extensions.

 → Trust
   Trust parent folder (/Users/zhengxinyu/.worktrees/concat)
   Trust (this session only)
   Do not trust
   Do not trust (this session only)

 ↑↓ navigate  enter select  escape/ctrl+c cancel

────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
*** [PASS] 2026-12-08T08:21:50.326Z executor report + planner's own test run on the merged tree
:PROPERTIES:
:RESULT: pass
:CRITERIA_SHA256: dcebdf0615880e386cc39f451dfce4ff403d9b07bcae9a05b6caaa15696509a2
:RECORDED_AT: 2026-12-08T08:21:50.326Z
:END:
# M7 脚本与门禁不再说谎 — 执行报告

- 任务：id:75c5f46e-efd4-4aa7-8930-2cee3237b93b（fix-ponytail-audit，第 7 位）
- 工作区：`/Users/zhengxinyu/.worktrees/concat/orch-fix-ponytail-audit-7`
- 分支：`orch/fix-ponytail-audit/7`
- 角色：executor（planner-executor 同会话）
- 只改了 `:FILES:` 白名单内的 3 个文件：`models/mirror.sh`、`scripts/orch-gate.sh`、`experiments/e2e/run.ps1`。
  `scripts/windows-edited-export.ps1`（早已改成 .NET SHA256）与
  `scripts/windows-zh-smoke.ps1`（根本不做哈希）确认无需改动，未触碰。
- 未改 `openspec/**`、`AGENTS.md`、`models/manifest.toml`，未动公共 API 形状。
  `.orch/` 由 `.git/info/exclude` 排除，工作树只有上面 3 个 M 文件。

## 结论

三条都已红→绿，且各有可复核证据：

| 条目 | 结论 | 一句话证据 |
| --- | --- | --- |
| #11 分片实参错位却报 PASS | 已修 | 旧脚本对同一 17 MiB 资产发出 **0** 个 HTTP 请求并 rc=1；新脚本发出 3 个正确 range，拼接后 sha256 == 服务端 sha256，rc=0；错位计划/返回错长度时 `fail` 非零退出 |
| #12 手写 crate 名单 + has_package 失效 | 已修 | 旧 `has_package` 对四个 crate 全部 false，`typecheck` 退化成无 `-p` 的全工作区检查；新脚本从 `cargo metadata` 推导，真实 `verify` 26.7 s 退出 0，覆盖行含 `vedit-speech` |
| #18 run.ps1 仍用 Get-FileHash | 已修 | 函数体内命令调用数 2 → 0；在没有任何 cmdlet 的 shell 里 `Get-FileHash` 抛 `CommandNotFoundException`、旧函数拿不到摘要，新函数返回与 `shasum` 一致的摘要 |

闸门：`ORCH_CARGO_JOBS=2 bash scripts/orch-gate.sh verify` 在真实 cargo、真实工作区上
运行 **exit 0**，wall 26.7 s（cargo 22.48 s + 测试链接 2.43 s），
`templates_bundled_fonts` 1 passed。日志：`.orch/notes/gate/real-verify.log`。

---

## #11 `models/mirror.sh` 分片实参错位却报 PASS

### 根因

`fetch_range` 的签名是 `(url, dir, index, start, end, deadline)`（6 个位置参数），
而 `fetch_asset` 的并行调用是：

```bash
xargs -P 6 -L 1 bash -c 'fetch_range "$0" "$1" $2 $3 $4 $5' "$url" "$dir" "$deadline"
```

`bash -c` 的 `$0/$1/$2` 是脚本名之后的三个初始实参（url、dir、**deadline**），
xargs 追加的 `index start end` 落在 `$3/$4/$5`。于是每个 worker 收到的是

```
index = deadline(约 1.7e9)   start = index(0/1/2)   end = start(0/8388608/16777216)   deadline = end(8388607/16777215/17825791)
```

`want = end - start + 1` 变成 1 或负数，`deadline` 是 1970 年的 epoch，`while (( $(date +%s) < deadline ))`
一次都不执行 —— **一个字节都没下载，一次 HTTP 请求都没发**，worker 直接 `return 1`。
旧的校验只看 part 文件长度（不存在 → `full=0`），于是 `fetch_asset` 返回 1，
调用方把它当作"网络太慢"记进 `short[]`
Report: /Users/zhengxinyu/.worktrees/concat/orch-fix-ponytail-audit-7/.orch/report/75c5f46e-efd4-4aa7-8930-2cee3237b93b.md (17684 bytes, 307 lines)
