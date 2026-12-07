# connect-editorial-actions — 收尾与归档说明

写于 2026-12-07，`vedit-zh` = `ce2baa04`。状态：8 个叶子，7 个 DONE（都带有效 pass 证据）、
1 个（3.2 本任务）写本文即关闭。

## 1. 这条变更交付了什么

一句话：**上一轮把审片能力做成了库函数，这一轮把它变成按得下去的东西——API 上两个方法、MCP 上三个工具、窗口里两个面板，
外加三条一直欠着的验证债。**

| 里程碑 | 交付 | 合并 |
| --- | --- | --- |
| 1.1 稿件对照与词表校对的 API 面 | `script.compare`、`vocab.suggest` 上线；wire 类型新立在 `message.rs`，库类型不外泄；三种拒绝（非 1× 锚点、超 `max_cells`、坏词表行）原样回 crate 的句子 | `c34fd82e` |
| 1.2 审片动作的 MCP 工具面 | `editorial_cut`、`script_compare`、`vocab_suggest` 三个只读工具；schema 由 API 方法生成，不手抄 | `92c1cd81` |
| 1.3 审片反馈入口与选中即裁面板 | `review.json` sidecar 在窗口内读写（增删改、标完成、重开仍在、素材缺失按名点名）；分析面板加勾选与一个按钮，勾中的候选走一条 `Command::Batch`，**一次**撤销复原 | `2db300ad` |
| 2.1 逐字稿 fixture 的常驻用例 | 4.1 留下的真转写 fixture 终于有人读：63 字 / 2 句 / 9 标点逐项对，再拿它跑 `compare` 与 `vocab::suggest` | `7648095d` |
| 2.2 字幕随裁剪重计时 | e2e 第六步 `captions`：每条 cue 覆盖它所说的字的语音时间（1 帧内）、被删字不残留、整条消失导致条数减少、两两不重叠；`-BreakCaptions` 把一条 cue 挪 200 ms 必须红 | `7828f292` |
| 2.3 编辑过工程的 Windows 导出 | 可重放脚本：建工程 → 中文标题 → 真效果包 → 一次裁剪 → 导出 → ffprobe + 像素判据；三次独立运行同 sha256 | `a84eafe8` |
| 3.1 漂移守门两类判据 | 代码注册点仍是 20 行跳闸；`models/manifest.toml` 改判只增不改；`*.sh text eol=lf`；首行自报「判提交不判工作区」 | `93339c94` |

## 2. 值得记住的数字（都在各任务的 evidence 里）

- **API**：49 个请求变体、replies 具名；`--schema` 272 726 bytes（原始 stdout，非 CRLF 落盘）。
- **MCP**：55 个工具；三个新工具的 `$defs` 展开后与 API 逐字段相同（7/7、5/5、5/5）。
- **面板**：一次性分析 `320 000 samples → 63 字 / 2 句 → 11 条候选`；勾 2 条裁剪 `removed 0.420 s · 20.000 s → 19.580 s`，一条 batch、**一次**撤销回 `00:00:20:00`。
- **批注**：`at 6.750 s`、`id n1`；跨进程重开后 `1 note(s), 0 open`，点击回跳 6.750 s。
- **e2e**：六步 `stated=PASS skipped=0`，export `1 268 748 B`、sha256 `dbfbda3b15ebeac6`，两台不同 `-Out`、两次进程逐字节相同；削尾路线 `repeated: 2 trimClip (1 short), 4 removeClips (4 for ending past the window)`。
- **导出（Windows）**：`4 059 465 B`、sha256 `2dbf075d…7a19`、18.000 s / 540 帧 / 640x360 / h264 yuv420p；标题墨迹 192x36 落在 `clips.bounds` 预测的 194x42 内（框内 45.67、框外 0.27）。
- **守门**：`panes/mod.rs` 从 21 行（判退）降到 **14 行**；五个注册点全部在预算内。

## 3. 已知限制与未完成（汇总各任务 Uncovered，不隐藏）

1. **可用性事实**：分析面板有焦点时 `Ctrl+Z` 到不了编辑动作（要走 `Edit › Undo` 或先点时间线）；撤销会连带清空候选列表，要再裁需重新 Analyse。二者都不是「一次撤销」语义失效。
2. **`version.capabilities` 的 `gpu`** 描述的是服务 `preview.frame` 的那个 monitor，不是机器、也不是导出路径；客户端拿它判断能不能导出会误判。修在 `concat-api/src/message.rs`，本轮不做。
3. **裁剪之后字幕不跟随画面**：`follow_heard` 把搬过的 cue 当手动摆放。产品语义问题，未裁决。
4. **模型清单的数据完整性**（每条条目都有 `mirror-report.md` 的 digest、镜像资产真实存在）是另一个检查，与漂移守门不合并。
5. **首跑分析后进程常驻约 19 线程 / 1.1 GB**：压下它要动 Studio/host，超出审片范围。
6. **`app` profile 是 `panic = "abort"`**：`analysis.rs` 的 `guarded()` 只在会 unwind 的 `quick`/`dev` 构建里有效。
7. **单机单窗口、30 fps、20 s 素材**：GUI 证据全在一个分辨率与一个窗口上；`zh-Hans` 之外 26 个语言的文案未逐项核对（`locales.py --check` 0 missing 0 stale，但「翻译得好不好」没人看）。
8. **`concat-mcp` 的参数 schema 与 API 的 `$defs` 展开后相同**，但 MCP 交给客户端的是自包含 schema——比对脚本按 `$defs` 展开才成立，这一点写进了 evidence 而非代码。
9. **`src/Cargo.toml` 只剩 2 行余量**（+18/-0，阈值 20）：下一轮若要新增 workspace 成员，先决定要不要跟上游谈，不要调阈值。

## 4. 复现入口

| 想验什么 | 命令 |
| --- | --- |
| API 两个新方法 | `cargo test --profile quick -p concat-api --features schema`；`cargo run --profile quick -p concat -- --schema` |
| MCP 三个新工具 | `cargo test --profile quick -p concat-mcp`；`python D:\concat-deps\probe-1.2-parity.py <concat-mcp.exe> <schema.json>` |
| 面板与裁剪（真机） | `arch13-launch.ps1` + `arch13-step.ps1`（Architect 这套；驱动库 `acc13-drive.ps1`），产物落 `D:\concat-deps\shots\arch13\` |
| 编辑语义 | `cargo test --profile quick -p vedit-editorial` |
| 端到端六步 | `experiments/e2e/run.ps1`（**用 `pwsh` 7**，`powershell` 5.1 会因 `Get-FileHash` 缺席假红） |
| 编辑过工程的导出 | `scripts/windows-edited-export.ps1`（含 `-BreakEvidenceTool` 失败路径自检） |
| 漂移守门 | `& 'D:\Programs\Git\bin\bash.exe' scripts/check-upstream-drift.sh` |

## 5. 这条线是怎么跑的（交接用）

Architect + Planner + Executor 三层，与上一轮相同；这一轮新增的六条规则全部来自实际事故，已写进 `design.org` 的验证策略：

1. **自述的绿不算绿，换环境跑出来的绿才算**——2.3 三次同 sha256 都发生在 `Get-FileHash` 能解析的 shell 里，换个调用方式就露了。
2. **缺工具时必须指名失败**；记录失败的那一步不许「消失」——`Add-Step` 不再抛出，`detail` 空安全。
3. **失败路径必须是能跑的一条路**——`-BreakEvidenceTool` 存在的意义是每次改动后能重跑一次。
4. **别信句柄，信产物**——executor 核 exe/mtime/target，planner 用分支与报告 watcher；pi 重启会静默带走后台 job。
5. **起窗失败可能表现成 0 CPU、无窗口标题、零日志行的无窗口进程**——起窗后第一件事是验日志，对齐是四元（commit / exe mtime / 日志时间戳 / 首图）。
6. **GUI 取证命令写「保留窗口直到我复查」**；证据丢失是历史而非未覆盖；一个已经失败两次的会话不再拿第三个窗口——那一次由 Architect 亲自跑。

## 6. 现场

- 分支：`vedit-zh` = `ce2baa04`，全部推送；七个任务分支在 `origin/orch/connect-editorial-actions/<task>` 各自留存。
- 外部记录（不入库）：`D:\concat-deps\arch13-evidence.md`（Architect 的窗口证据）、`shots\arch13\`（22 张截图）、`merge-request-connect-editorial-actions.md`（对账材料）、`exec-*-report.md`（各执行者报告）、`architect-brief-next.md`（本轮任务来源）。
- 上游：本轮顺手把 A1（Windows 构建文档）以 draft 形式提到 `jub0t/Concat#991`，与本文无关，不计入本变更。
