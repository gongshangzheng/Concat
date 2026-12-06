# migrate-vedit-features-to-concat — 收尾与归档说明

写于 2026-12-07，`vedit-zh` = `8995d099`。状态：26 个任务里 23 个 DONE（全部带有效 pass 证据）、
2 个 CANCELLED（2.1、2.2 两个效果包）、1 个 TODO（本任务 5.4，写本文即关闭）。

## 1. 这条变更交付了什么

七个月的活压成一句话：**让 Concat 能剪中文口播，并且在一个 Windows 真机上从头到尾跑通。**

| 里程碑 | 交付 | 合并 |
| --- | --- | --- |
| M0 基线与隔离 | fork、双远端、可复现构建、上游漂移守门 | 早于本页记录 |
| 2.3 模板包打样 | 三个中文模板包，首次启动播种 | `54c0e3c`（早） |
| 3.1 中文模型 A/B | SenseVoice-small vs Paraformer 三模型，逐字时间戳、标点、口语词全部量化 | 早 |
| 3.2 模型镜像 | `models-v1` release，12 个资产，清单与 sha256 逐条校验 | `7c2bb38a` |
| 3.3 ONNX 导出 | 两个 PyTorch 权重导出为 ONNX 并镜像，12/12 位对位校验 | 早 |
| 3.4 转写后端 | 两个 ONNX 图真的跑起来：fbank/LFR/CMVN、CTC、Fa-zh 对齐、`Transcript::fuse` | `a79a0053` |
| 3.5 气口候选 | 静音/停顿/呼吸候选，同步只读 API `speech.candidates`，MCP 工具可见 | `4b11969d` |
| 3.6 分析面板 | 窗口里的口播分析面板：三段真实进度、取消无残留、`Fail::Missing` 可重试 | `3e21fcee` |
| 3.7 Windows 验证 | 真机构建 + 起窗记录，`docs/windows-build.md`，四步冒烟脚本 | 早 |
| 3.8 时间单位 | 「导入时长 0.7056」是 tick 当纳秒读的幻影；交付跨容器单位回归测试 | `059c293d` |
| 4.1 逐字裁剪 | `vedit-editorial`：选中的字/气口 → 一份 `Vec<Command>`，一个 `Batch` 一次撤销 | `85c7fba2` |
| 4.2 稿件对照 | 稿件与转录对齐，四类差异各有两侧锚点；非 1.0 倍速按名拒绝 | `cde46bd3` |
| 4.3 词表校对 | 术语表 → 建议列表；只有人选中的那条才会被改，假阳性留给人工拒绝 | `f1b184d6` |
| 4.4 审片反馈 | 工程目录旁 `review.json` sidecar，API 与 MCP 双向读写 | `06b9b0cc` |
| 4.5 端到端 | 素材→转写→候选→裁剪→导出 10 s，一条脚本，五步判据 | `07dc59f8` |
| 5.1 ducking | 原型成立，结论是回退到外部 bed | 早 |
| 5.3 上游清单 | `docs/upstream-prs.md`：三档分类，各带证据指针 | `935e6f72` |

## 2. 值得记住的数字（都在对应任务的 evidence 里）

- 转写：`sample.wav` 20.000 s，54 字在 50 ms 内，裸 SenseVoice 时间 vs A/B 记录 worst **60.0 ms**（线 100），
  融合后 vs Fa-zh 参考 worst **20.0 ms**（线 50）。
- 气口：20 s 素材 **11 条**（pause=5 silence=6），precision/recall **1.00**；160 s 素材 **89 条**。
- 裁剪：11 条候选 → 11 刀、20.000 → **18.180 s**、**22 条命令一个 Batch**、一次 undo 精确回 20.000 s。
- 导出：**1 252 985 B**、10.000 s ±1 帧、640×360 h264、300 帧，三次运行**逐字节相同**。
- 词表：真素材上只报 1 条（`在→再`，置信度 0.35，不预选）——假阳性被设计成由人拒绝。
- 端到端整轮：**118.983 s**（Architect 复跑），`stated=PASS skipped=0`。

## 3. 已知限制与未完成（汇总各任务 Uncovered，不隐藏）

1. **面板**：3.6 的候选行点击跳播放头未验成（一次点击被另一个窗口挡住）；主界面无实拍截图；
   tray 最小宽度未实拍；一次分析后进程常驻约 19 线程 / 1.1 GB（重复分析不增长），压下它要动 Studio/host。
2. **呼吸候选**：没有带真实呼吸的素材可标定绝对 dB 带，两段素材都是 0 条 breath；只验了形态与「无包络不出候选」。
3. **时间覆盖类验收**：4.1 的「剩余字幕仍覆盖语音」在 3.8 之后仍未重跑完整 e2e（只证明两者同一把尺）；
   4.5 里本工程无字幕轨，故「字幕随裁剪重计时」只由 4.1 的单测覆盖。
4. **稿件对照 / 词表校对**：目前只有库函数，没有 API 面，因此 4.5 的端到端没有覆盖它们（如实记录）。
5. **长素材**：160 s 素材没有参考对齐，100 ms 的字级偏差只在 20 s 素材上量过。
6. **审片反馈**：`Missing.now` 语义有实现无端到端证据；工程外素材仍记绝对路径（换机器失效，刻意取舍）；
   `review.json` 的并发写不在保护范围；时间戳精度到秒（人读粒度）。
7. **CI**：`build-app.yml` 的 Windows 矩阵逐条读过、本机没有触发过；`--profile app`、安装包与签名未构建。
8. **整树**：`--workspace` 全量测试与 clippy 未跑；只跑了被改动 crate 与它们的测试。
9. **上游**：`docs/upstream-prs.md` 的二档形状是设计推断，未与上游评审对齐（没开 issue）。

## 4. 复现入口

| 想验什么 | 命令 |
| --- | --- |
| Windows 构建与起窗 | `docs/windows-build.md`（含五个坑与修复） |
| 中文转写与偏差 | `cargo run --profile quick -p vedit-speech --example zh-transcribe -- --root D:\models\vedit\speech-bundle --wav … --verify` |
| 四步中文冒烟 | `scripts/windows-zh-smoke.ps1`（`[STEP]` 判据，退出码 0/1/2） |
| 端到端五步 | `experiments/e2e/run.ps1`（`[RESULT] stated=… skipped=…`） |
| 单位回归 | `cargo test --profile quick -p concat-host media_duration_tests` |
| 编辑语义 | `cargo test --profile quick -p vedit-editorial`（133 条） |

## 5. 这条线是怎么跑的（交接用）

上游 Linux 主线的 planner 在 2026-12-06 晚掉线后，Windows 侧改为 **Architect + Planner + Executor** 三层：

- **Architect** 独占 `openspec task start/evidence/done`、合并 `vedit-zh`、push；每个合并都自己复跑闸门，
  不采信执行者或 planner 的自述。
- **Planner** 一任务一条线，写任务书、派执行者、独立验收，交出 merge request 后停下。
- **Executor** 在自己的 worktree 里写代码，`commit -s`，push 自己的 `orch/…` 分支。

两件必须记住的教训：

1. **DONE 任务上的 `partial` 证据会让它变成「DONE 但未验证」**，从而阻塞所有依赖方的 `task start`
   （`unsatisfied_dependency`）。正确做法是补一条 `pass` 并指回 partial，不要删历史。
2. **叶子任务正文里以 `** ` 开头的行长会被当子标题**，静默偷走 Acceptance Criteria，`task evidence` 会报
   `missing_criteria`。散文不要用标题语法。

流程事故一处：有一轮合并、状态提交与 push 由某个 cwd 在主 checkout 的会话完成，归属未能确定
（作者字段同日同机同账号，时间早于该 planner 的 MR 约 40 分钟）。结构原因是所有 planner 的 cwd 都在主 checkout；
修复是把 planner 的 cwd 挪到 `D:\concat-deps\planner-*`，仓库对它们只读。详见 `D:\concat-deps\win-line-log.md`。

## 6. 现场

- 分支：`vedit-zh` = `8995d099`，全部推送；`origin/orch/migrate-vedit-features-to-concat/<task>` 各自留存。
- 外部记录（不入库）：`D:\concat-deps\win-line-log.md`（逐日流水）、`merge-request-4.x.md`（各任务的 MR）、
  `orch-windows-repro.md`（orch 在 Windows 上登记不了 worktree 的最小复现）、`planner-36\shots\`（面板截图）。
