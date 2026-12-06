# 向上游提交的能力清单

本页是这条线自己的账本：`orch/migrate-vedit-features-to-concat` 上做出来的东西，
哪些对上游 `jub0t/Concat` 通用、值得提 PR，提的时候动哪些文件，以什么形态提，
哪些是 fork 私有、提不了。

基线：`origin/main`（`d23fe5b1`），本分支领先 91 个提交，其中非合并提交 75 条
（`git log --oneline --no-merges origin/main..HEAD`）。本 worktree 只声明了 `origin`
（`git remote` 只有一行），没有 `upstream` 远端，所以下面所有"上游"判断都以
`origin/main` 镜像为准——AGENTS.md 的「Upstream」一节说 `main` 镜像上游，
`scripts/check-upstream-drift.sh` 自己也是按 `upstream/main` → `origin/main` → `main`
的顺序回退找基线。

## 三档的判定口径

一条能力要进第一档，三个问题全部答"是"：

1. **是否只在中文口播语境下成立？** 中文分词、全角/半角、中文气口默认阈值、
   SenseVoice/Fa-zh 的张量布局，都答"是"，进第三档。
2. **是否依赖 fork 内部约定？** 镜像基址 `gongshangzheng/Concat`、release 标签
   `models-v1`、我们自己的 `openspec/**`、`scripts/orch-*.sh`、`.pi/extensions/orch.ts`，
   以及 `assets/templates/` 里的具体内容，都答"是"，进第三档。
3. **能否不带任何 `vedit-*` crate 独立成补丁？** 一个补丁如果必须连着
   `vedit-speech`、`vedit-editorial`、`vedit-audio`、`vedit-templates` 才能编译，
   就答"否"，进第二档（能力通用但接口是 vedit 形状，要包一层）。

第三档不是"不做"，而是"不进上游"：那些东西的存在意义就是把上游没有的语义
放进 `src/crates/vedit-*`，这样每周合并 `upstream/main` 才是一次追加而不是一次移植。

路径一律相对仓库根。测试名是 `cargo test` 自己报的标识符，可以直接搜到。

---

## 一档 · 可以直接提（通用、与中文无关、零 fork 依赖）

一共 7 条。按建议的提交顺序排：先文档和诊断，再测试，再小修，再 UI。

### A1 · `docs: how Concat builds and starts on Windows`

**一句话价值**：一台真实 Windows 11 机器从干净状态到看见编辑窗口的完整记录——
rustup 组件下载截断的两种成因与缓存手填法、`CARGO_HOME\bin` 里的残留 shim 导致的
回滚、`cc-rs` 在预览版 MSVC 上的一次 flake、cargo 的 artifact 目录文件锁、
`2>&1 | Tee-Object` 把 cargo 的 stderr 变成 `NativeCommandError`、
`build.rs` 把绝对源码路径写进 `$OUT_DIR`、Windows PowerShell 5.1 没有
`ProcessStartInfo.ArgumentList` 和 `Process.Kill(bool)`。这些都是上游的 Windows
用户会踩的坑，与 vedit 无关。

**证据**：`docs/windows-build.md`（788 行）。
两个独立记录合并而成，出处写在文首的 provenance 表里：记录 A 的 `ddd37bd0`，
记录 B 的 `6f6411e4` 与 `536eb6e7`。两个时钟读数（`start done in 1.02 s` /
`1.49 s`）、两套 FFmpeg DLL 计数（6 / 7）、两个启动寿命（40 s / 16.9 s）
并列保留，差异表在「Where the two records diverge」。实测命令与耗时在
「What it measured」：`cargo check --profile quick -p concat` 4m 02s、
`cargo build` 1m 12s、`concat.exe` 237 464 064 字节。

**提交形态**：一个 PR，纯文档。提之前必须删掉四处 fork 内容：
「The template library is seeded once, by a marker」（我们的
`vedit_templates::seed`）、「Checking that it runs」末尾那段
`scripts/windows-zh-smoke.ps1`、「What it measured」里对 `vedit-*` crate 的罗列、
「Orchestration tools on Windows」整节（那是我们的 orch/pi 工作流，不是产品）。
删完之后剩下的是 700 行左右对任何 Windows 用户都成立的记录，符合
`CONTRIBUTING.md`「small PRs land quickly」的尺度。

**风险**：低。`docs/` 下没有索引文件，新增一页不会碰任何注册点。唯一要留意的是
记录里引用了本机路径（`D:\concat-deps`、`C:\Users\xinyu\...`）和我们的提交号——
提 PR 时要么改成通用写法，要么保留并说明这是某台机器某天的读数。

### A2 · `docs: how ONNX Runtime resolves on Windows` + 一个 `ort-sys` 自下载的 issue

**一句话价值**：`onnxruntime.dll` 是 `concat.exe` 的**载入期导入**，不在第一次推理时
`dlopen`；开发构建靠 `ort-sys` 的 `copy-dylibs` 在 exe 旁边建符号链接，打包构建靠
`Stage (Windows)` 复制——`ORT_LIB_LOCATION` 只影响链接期。这条结论上游没有写下来，
而任何一个在 Windows 上碰 ORT 的人都会先猜错一次。

**证据**：`docs/windows-build.md` 的「How ONNX Runtime resolves」与
「The `ort-sys` self-download path」两节。前者有三层证据：`dumpbin /dependents`
列出 `onnxruntime.dll`；仓库外的探针 crate（`ort = "=2.0.0-rc.13"`）让
`OrtCreateEnv` / `OrtCreateSessionOptions` / `OrtCreateSession` 真的跑起来，
用 ORT 1.28.0 自己的 `Failed to load model because protobuf parsing failed.`
证明这不是撞上一个 stub；`cargo test -p concat-infer` 里
`a_missing_model_is_an_error_not_a_panic`（`src/crates/concat-infer/src/lib.rs`）
走过 `Session::builder()`。后者是 `ORT_*` 全不设时的两次失败：一次 exit 1 / 4m 00s，
一次 exit 1 / 11m 18s、build script 子进程 0 % CPU 且无输出，
`%LOCALAPPDATA%\ort.pyke.io\dfbin` 从未被创建。

**提交形态**：拆成两件事。文档进 A1 那个 PR 或单独一个
`docs: how ONNX Runtime resolves on Windows`；`ort-sys` 自下载卡死**先开 issue**
（`CONTRIBUTING.md` 明说大 PR 没人要过就进 backlog，issue 先走一次就按小 PR 评审）。
issue 里给出可复现条件：`ORT_LIB_LOCATION` / `ORT_PREFER_DYNAMIC_LINK` /
`ORT_DIR` 全不设，1.95.0，Windows 11 25H2，源在那个本地 ORT 布局不在时的
自下载路径上。

**风险**：低到中。issue 报的是 `ort-sys` 而不是 Concat，可能被转出去；
文档部分只是给 `scripts/ci/onnxruntime.sh` 的布局补一段解释，与 CI 不冲突。

### A3 · `test(host): pin the probe's seconds to the document's ticks`

**一句话价值**：`concat_media::probe` 报**秒**，文档存 **tick**，
`TICKS_PER_SECOND = 705_600_000`——不是一个 10^9。这个比值被当成纳秒读过一次，
误读一路写进报告，成了"`media.import` 把时长记成真值的 0.7056"这条不存在的缺陷。
三个回归测试让这个误读在下一次无法成立。

**证据**：`src/crates/concat-host/src/media_duration_tests.rs`（256 行），模块文档
把整条误读链从 `14_112_000_000 / 705_600_000 = 20.000000` 写清楚了，三个测试：
`a_wav_imports_at_its_true_length`、
`an_mp4_and_a_mov_of_the_same_frames_report_the_same_length`、
`twenty_seconds_is_14112000000_ticks`（把 tick 数原样写出，改 `TICKS_PER_SECOND`
或在某处除以 10^9 都会当场失败）。接进 crate 只有两行：
`src/crates/concat-host/src/lib.rs` 的 `#[cfg(test)] mod media_duration_tests;`。
测试在提交 `f8c55f12` 上落地。

**提交形态**：一个 PR，两个 hunk（模块文件 + 一行 `mod`）。这是最干净的候选：
不碰注册点、不改生产代码、`cargo test -p concat-host` 就能验。

**风险**：极低。唯一要检查的是上游 `concat-media` 的 `probe` 返回类型在本分支之后
有没有变（变了就改测试的构造，不改断言）。

### A4 · `test(doc): a cross-lane cut is one Batch, and a half-failed Batch leaves nothing`

**一句话价值**：`Command::Batch` 的语义是"命令一条接一条，作为一次编辑"，
但上游的测试里没有一个跨轨的例子。一个"画面、声音、字幕在同一组 tick 上一起裁掉、
一次撤销全部回来"的用例，是 `Batch` 能力最有力的说明书，也是
`Batch` 内部半途失败必须回滚的守门测试。

**证据**：我们的实现在
`src/crates/vedit-editorial/src/plan.rs`（804 行）与
`src/crates/vedit-editorial/tests/plan.rs`，其中
`one_undo_gives_the_whole_project_back`、
`a_batch_that_fails_halfway_leaves_the_document_as_it_was`、
`the_summary_says_why_every_command_is_there` 三个测试只依赖 `concat-doc`
的命令层（`Hist` + `Command::Batch` + `commands::run`），不依赖 vedit 的任何类型。
`Batch` 自己的文档在 `src/crates/concat-doc/src/commands/mod.rs`。

**提交形态**：一个 PR，在 `src/crates/concat-doc/tests/` 下新开一个测试文件
（例如 `batch_across_lanes.rs`）。测试要从 vedit 版本重写：
把 `vedit_speech::Transcript` 换成写死的 tick 常量，把 `vedit_editorial::plan`
换成手写的 `Vec<Command>`。`concat-doc` 已有 `src/crates/concat-doc/tests/command_props.rs` 与
`src/crates/concat-doc/src/history.rs`，挂在同一处。**五个注册点一个都不用动**——这是新文件。

**风险**：低。`commands/mod.rs` 是五个注册点之一，但这个补丁不碰它，
`check-upstream-drift.sh` 那侧没有代价。

### A5 · `fix(media): a volume ride is evaluated per sample, not per audio frame`

**一句话价值**：真 bug，还没修。导出链里 `volume=volume='<curve>':eval=frame`
在输入是 PCM 时**每个音频帧求值一次**，于是一条 80 ms 的 attack 在成品里变成
20.48 秒处的一个 11.73 dB 台阶，不是斜坡。`asetnsamples=n=64` 能恢复斜坡。
这影响所有用音量曲线的导出，与中文无关。

**证据**：诊断在 `src/crates/vedit-audio/README.md` 的「Feasibility result」末尾
与 `src/crates/vedit-audio/src/lib.rs` 的模块文档；测得的数字是
`A-keyframes.mp4` 的 20.48 s 处 11.73 dB 台阶，对比外部 sidechain 的最大台阶
8.55 dB（29.12 s）。触发点在 `src/crates/concat-media/src/audio.rs`：
`volume_expr` 非空时拼 `,volume=volume='{expr}':eval=frame`，
`None` 分支才拼常量 `volume=`。复现与量化脚本是
`src/crates/vedit-audio/scripts/run-ducking-demo.sh` + `compare.rs`。
**注意 `src/crates/concat-media/src/audio.rs` 在本分支上没有任何改动**
（`git log origin/main..HEAD -- src/crates/concat-media/src/audio.rs` 为空）——
这条是"我们发现的上游缺陷"，不是"我们已经改好的代码"，提 PR 时才需要写修复。

**提交形态**：一个 PR，`src/crates/concat-media/src/audio.rs` 里
`eval=frame` 那条链上补一个采样率重采样 + `asetnsamples`，外加一个测试：
同样的曲线，取 10 ms 内的最大跳变，修复前是台阶、修复后是斜坡。修之前**先开 issue**
并把数字贴上去——它会改变所有音频导出的滤波器图，属于 `CONTRIBUTING.md` 说的
"large PR"尺度。

**风险**：中。改的是混音/导出主链，`--smoke-export` 与 `smoke-windows.ps1` 第 3b 步
（`src/crates/concat-media/fixtures/picture-starts-late.mov`）都要过；
上游可能更想按样本求值而不是插一个 `asetnsamples`，需要在 issue 里先对齐形态。

### A6 · `refactor(tray): one constant for the tray's button count`

**一句话价值**：时间轴工具条窄下去时，右边的按钮退出栏位、进 More 菜单。这件事由
**三处必须互相一致**的表决定：每号按钮的累计宽度 `need`、More 菜单的高度
`more-heights`、以及 `shown` 里逐个 `fits(n)` 的加法。三处写死同一个数字，
加一个按钮要同时改七处，而我们这次就是加了一个按钮（`analysis`）。

**证据**：`src/crates/concat/ui/timeline/tray.slint` 的注释本身就是规格说明书：
"A narrow tray keeps every tool… Buttons 1 to 24 are the row's, left to right…
a button 26px, a split button and its chevron 42, a divider 9（一个在 1、3、6、9、
10、12、16、21、24 之前）… 4px between every two children and 8px at each end.
A button added to the row adds a column here." 上游已经有这张表和这段注释
（`git cat-file -e origin/main:src/crates/concat/ui/timeline/tray.slint` 成功），
我们的改动是把它从 23 推到 24（提交 `b34ab0ef`）。

**提交形态**：**不能直接把我们的 hunk 摘出去**——我们那 49 行改动和新按钮是缠在一起的。
要重做成一个独立的小补丁：引入一个 `out property <int> buttons: 23;`（本次加 1），
`need`/`more-heights` 的长度、`shown` 的项数、`root.shown < 23` 那几处判断都从它派生，
再加一个编译期/运行期断言（`need.length == buttons`、`more-heights.length == buttons + 1`）。
这样一个补丁对上游是纯粹的防错改造，不引入任何新按钮。

**风险**：低到中。Slint 的属性数组长度没法在编译期断言，断言只能放在
`init =>` 或一个 `debug` 回调里；`tray.slint` 不在五个注册点里，
但上游改这块的频率不低（More 菜单和工具条是新功能常碰的地方），
基线越旧冲突越多——**先开 issue 问一句再动手**。

### A7 · `feat(models): a verify subcommand for a downloaded file`

**一句话价值**：`scripts/models.py` 能 `--check`（表与引擎是否一致）、能
`mirror`（填镜像）、能 `release-manifest`，但**不能单独核对一个已下载文件**。
17 行的 `verify --file --sha256` 补上这一格，任何一次"下载完了但不确定是不是那批字节"
的排查都直接用得上。

**证据**：`scripts/models.py` 的 `verify` 子命令（提交 `024dd9a1`）：
`digest(file)` 与给定摘要比对，不等就打印期望值并以 1 退出。
`models/mirror.sh` 就是它的第一个调用者（"the digest check, and the deliberate
wrong-digest check"），`models/mirror-report.md` 里留着跑过的输出。

**提交形态**：一个 PR，`scripts/models.py` 一个 hunk。要提的是
`verify` 子命令本身；`TABLES` 里那行 `"vedit": HOST_MODELS`、`record()` 里
`ChineseSpeechModel` 的分支、以及 `REPO` 改成 `gongshangzheng/Concat`
都是 fork 私有，**必须剔掉**（见 C1、C2）。`CONTRIBUTING.md` 要求新增/修改模型时
跑 `python3 scripts/models.py --check`，这个补丁只加子命令、不改表，不影响 CI。

**风险**：低。纯脚本新增，不碰 Rust。上游 `scripts/models.py` 若正在被
`models.yml` 工作流改，冲突面只有 `main()` 末尾那段 `if args.command ==` 链。

---

## 二档 · 要包一层才能提（能力通用，但接口是 vedit 形状）

一共 7 条。每条的"形状"一栏说的是：提 PR 之前要先把接口改成什么样。
`注册点` 指五个受 `scripts/check-upstream-drift.sh` 约束的文件：
`src/Cargo.toml`、`src/crates/concat-api/src/contract.rs`、
`src/crates/concat-doc/src/commands/mod.rs`、`src/crates/concat/src/panes/mod.rs`、
`models/manifest.toml`。

### B1 · 气口/静音候选 → 通用「音频空隙检测」

**一句话价值**：给定一份带时间的稿件和可选的能量包络，报出所有"可以下刀而不丢字"
的空隙：两句之间的静音、一句之内的停顿、包络在空洞里听到的气口。每个候选带
源区间、建议落刀区间、所属句、以及实际生效的阈值。这是审片最基础的一块。

**现在的形状（vedit）**：`src/crates/vedit-speech/src/candidates.rs`（619 行）。
输入是 `Vec<Char>`（**逐字**时间）+ 可选 `EnvelopePoint`（毫秒 + dBFS），
阈值 `Limits` 是八个中文口播默认值（`min_silence_ms` 300、`min_pause_ms` 120、
`min_breath_ms` / `max_breath_ms` / `breath_db_low` / `breath_db_high` / `lead_ms` /
`tail_ms`）。已经是一个只读、无模型的纯函数，并且刻意做成 feature-gated
（`graphs` 关掉两个 ONNX 图，`concat-api` 就拿这个形态），所以 `speech.candidates`
不链接推理运行时。API 侧在 `src/crates/concat-api/src/lib.rs` 的
`fn speech_candidates`，报文在 `src/crates/concat-api/src/message.rs`
（`TranscriptInput` / `EnvelopeInput` / `LimitsChange` / `CandidatesReport`），
MCP 工具 `speech_candidates` 在 `src/crates/concat-mcp/src/tools.rs`。

**要变成的形状**：把"字"换成上游自己的时间单位。上游的 whisper/parakeet 出的是
**词**级时间（`src/crates/concat-speech/src/words.rs` 的 `Word` / `Layout`，
由 `src/crates/concat-speech/src/transcribe.rs` 与
`src/crates/concat-speech/src/parakeet.rs` 填），字幕命令也按词存
（`src/crates/concat-doc/src/commands/captions.rs`）。所以入口应当是
`&[Span]`（有 start/end、有 `Sentence` 或 `Cue` 归属），由调用方把逐字或逐词的
时间喂进来；阈值改名成不带中文语汇的词（`silence` / `pause` / `breath` /
`lead` / `tail` 保留）。`Transcript::sentences` 这个切句概念要变成"调用方给的边界"，
不在这里猜标点。

**动的上游文件**：`src/crates/concat-api/src/message.rs`（新增请求/回复类型）、
`src/crates/concat-api/src/lib.rs`（方法体，~390 行，需要瘦身）、
`src/crates/concat-api/src/contract.rs`（**注册点**，`reply_schema` 里两行）、
`src/crates/concat-mcp/src/tools.rs`（一个 `method(...)` 条目）。
`src/crates/concat-doc/src/commands/mod.rs`（**注册点**）**不用动**——
这是只读分析，不产生命令。

**是否新增 crate**：不新增。落成 `concat-speech` 的一个 `gaps` 模块，
或者 `concat-host` 的 `analysis.rs`；理由是这个能力零依赖、零模型，
塞进已有的 host 层比新开 crate 更容易被接受。

**证据**：`src/crates/vedit-speech/tests/candidates.rs`（487 行，15 个测试）——
`the_gap_between_two_sentences_is_a_silence`、
`a_hole_between_two_characters_of_one_sentence_is_a_pause`、
`an_envelope_turns_a_quiet_hole_into_a_breath`、
`without_an_envelope_no_breath_is_reported`、
`a_candidate_never_crosses_a_sentence_boundary`、
`a_suggestion_stays_inside_its_candidate_and_its_sentence`、
`a_candidate_shorter_than_its_margins_collapses_to_a_point`、
`the_same_inputs_give_the_same_candidates_twice`、
`a_transcript_with_a_time_that_goes_backwards_is_refused`。
API 侧 7 个在 `src/crates/concat-api/src/speech_candidates_tests.rs`，
其中 `the_reply_carries_the_candidates_the_limits_that_applied_and_the_identity`
与 `the_same_request_twice_gives_the_same_reply_field_by_field` 是"报告里必须写清
实际生效的阈值"这条设计的守门。

**风险**：中。上游已有 `concat.loudness` 一类效果包和字幕命令，
评审大概率会问"这为什么不放进字幕轨"。答法：它不改文档，只回答"哪里能下刀"，
且不链接模型。接口改名是主要工作量，逻辑本身可以原样搬。

### B2 · 逐字裁剪的 plan → 通用「按时间轴批量 trim」

**一句话价值**："删掉这几个字"说一次，画面、声音、字幕在**同一组 tick** 上一起被裁，
裁完是一条 lane 的 ripple，整件事是一步撤销。这是审片的核心动作。

**现在的形状（vedit）**：`src/crates/vedit-editorial/src/plan.rs` 与
`src/crates/vedit-editorial/src/captions.rs`。输入是 `Snapshot`（文档时间轴现状）+
`Transcript`（逐字时间）+ `Selection`（字区间或候选序号），输出 `Plan`：
一个 `Vec<Command>` 和每条命令的用途摘要，`plan.batch()` 合成一个 `Command::Batch`。
刻意**不新增文档命令**：`Batch` + `SplitClips` / `RemoveClips` / `TrimClip` /
`MoveClips` / `UpdateClip` 就说完了整件事。两个拒绝是设计的一部分：
`Fail::NotAPlainPace`（clip 不是 1× 常速，时间映射不可推）与"某条 lane 不覆盖这段裁剪"
（按名字报出是哪条）。API 是 `editorial.cut`（只读，回批命令，调用方用 `edit.apply`
落地）。

**要变成的形状**：把选择条件从"字区间"改成"时间区间 + 可选 lane 集合"
（`from_tick..to_tick`，或一组 `(lane, span)`）。字幕的重新计时（`captions.rs`
把留下来的词在新的语音长度上重新摊开）是一个可选步骤，上游的字幕命令已经有
按词的时间，可以留着但改成"调用方声明要不要"。

**动的上游文件**：`src/crates/concat-api/src/message.rs`、
`src/crates/concat-api/src/lib.rs`（`fn editorial_cut`）、
`src/crates/concat-api/src/contract.rs`（**注册点**，两行）、
`src/crates/concat-mcp/src/tools.rs`（一个工具）、
`src/crates/concat-doc/src/commands/mod.rs`（**注册点**——如果决定给 `Batch`
加一个构造辅助或文档，就会多出几行，必须压在一行追加的预算内）。
`src/crates/concat/src/panes/mod.rs`（**注册点**）**不用动**。

**是否新增 crate**：可选。若只做"时间区间 → Batch"，落成一个
`concat-host` 的模块（~300 行）即可；若连快照与拒绝语义一起提，建议
`concat-doc/src/commands/heard.rs` 旁边加一个 `cut.rs`。

**证据**：`src/crates/vedit-editorial/tests/plan.rs`（853 行）：
`a_cut_takes_its_length_out_of_the_picture_and_closes_the_lane_up`、
`the_voice_lane_is_cut_at_the_same_ticks_as_the_picture`、
`one_character_is_taken_out_of_the_picture_the_voice_and_the_caption_and_undone_in_one_step`、
`a_cut_across_two_pieces_takes_the_whole_stretch_out`、
`a_linked_timeline_is_refused_and_says_how_to_unlink_it`、
`a_lane_that_does_not_cover_the_cut_is_refused_by_name`、
`a_cut_that_would_leave_less_than_a_frame_beside_it_is_refused_by_name`、
`one_undo_gives_the_whole_project_back`。
速度拒绝在 `src/crates/vedit-editorial/tests/pace.rs`：
`a_clip_at_one_and_a_half_times_is_refused_by_name`。
API 侧 13 个在 `src/crates/concat-api/src/editorial_tests.rs`，其中
`the_replys_batch_reads_back_and_cuts_the_timeline_when_it_is_applied` 与
`the_batch_speaks_the_wire_vocabulary_for_every_command_a_plan_makes`
把"回的是能落地的批命令"钉住。

**风险**：中到高。这是二审片里最有分量的一块，也是最可能被要求放进
"timeline 操作"而不是一个 API 方法的一块。要先看清两条已有的不变量：
上游的 `src/crates/concat-doc/src/commands/heard.rs` 已经把"字幕跟着它被听到的
那一刻走"做成了文档级不变量（每条命令之后同一个 step 里重新安放），
`captions.rs` 又按词存时间——裁剪入口必须与它们共存，而不是另开一份重计时逻辑。
**必须先开 issue 对齐形态**，否则容易做出一个上游不想要的第二个裁剪入口。

### B3 · 稿件对照 → 通用「转写文本 diff」

**一句话价值**：把"人照着念的稿子"和"转写说听到了什么"对起来，报四种发现：
稿子有而没念（`Missing`）、念了而稿子没有（`Extra`）、半句念了两遍
（`Restarted`，两次都保留、不判对错）、稿子自己故意重复的排比
（`RepeatedInScript`，永不报成多念）。是审片的第一道关。

**现在的形状（vedit）**：`src/crates/vedit-editorial/src/script/`
（`normal.rs` 162 行、`align.rs` 238 行、`mod.rs` 1264 行）。
对齐是两条"说出来的字符流"的最长公共子序列；归一化只做三件事：丢空白、
全角半角统一、别的什么都不做——不做繁简、不做同音、不修错字，因为"猜"在这里
不可撤销。`Missing` 项**没有时间**，改带 `near_before` / `near_after`
（两侧匹配上的区间，各带稿子区间、转写区间、听到的时刻）。阈值（错位容忍、
重启判定、重复判定、两次尝试之间的静音、对齐表上限）全部是参数。

**要变成的形状**：字符流换成**词流**，归一化变成一个可插拔的策略
（现在那三件事是 CJK 味道的；拉丁文需要大小写折叠与标点剥离，
但"不修错字"这条纪律要保留）。`Missing` 的"没有时间"要保持原样——
这是这块设计里最值得上游抄的一点。

**动的上游文件**：`src/crates/concat-api/src/message.rs`、
`src/crates/concat-api/src/lib.rs`、`src/crates/concat-api/src/contract.rs`
（**注册点**，两行）、`src/crates/concat-mcp/src/tools.rs`。
`concat-doc/src/commands/mod.rs` 与 `concat/src/panes/mod.rs` 两个**注册点不用动**
（纯分析 + 一份报告）。

**是否新增 crate**：建议不新增，落成 `concat-speech` 的 `compare` 模块或
`concat-host` 的 `script.rs`。这个算法没有依赖，没有必要新开 crate 去占一个位置。

**证据**：`src/crates/vedit-editorial/tests/script.rs`（376 行）：
`the_sample_was_read_as_written`、`a_clause_left_out_of_the_reading_is_missing`、
`a_clause_the_script_does_not_have_is_extra`、`a_clause_said_twice_is_restarted`、
`a_repetition_the_script_makes_on_purpose_is_repeated_and_never_extra`、
`the_fixtures_are_read_and_never_written`（`compare` 不写文件）、
`a_script_of_two_thousand_characters_is_compared_in_milliseconds`
（对了对齐表上限那条拒绝）。模块文档在
`src/crates/vedit-editorial/README.md` 的「The read-through」。

**风险**：中。归一化策略一旦参数化，就多了一个"上游想不想开放"的决定；
另外 `Extra`/`Missing` 的产品语汇可能与上游的 `captions` 校对想法重合，
先搜 issue 再动手。

### B4 · 模板包自检 → 通用「模板包体检」

**一句话价值**：一个随二进制分发的模板包，能出四种人眼在 diff 里看不见的错：
标题用了包里没有的字体（落到机器上随便什么字体）、字体缺字（画成方框）、
字体没有随包的分发许可、标题跑到画面外面。四种都在**装包/实例化的那一刻**按名字报出来。

**现在的形状（vedit）**：`src/crates/vedit-templates/src/check.rs`（352 行）+
`src/crates/vedit-templates/src/sfnt.rs`（330 行，自己读 SFNT 的字形覆盖）。
`check(&[BundleFile])` 从包自己的文件里判：`template.concat` 是不是文档、
每个字体是否在包内 `assets/` 下、每个标题的 family 是否被声明、该字体是否画得出
标题里的每个字、每个字体旁是否有 `LICENSE-<face>.txt` 且不小于 256 字节、
标题距中心的偏移/字号/文本框是否落在 1920×1080 内。
`src/crates/vedit-templates/src/layout.rs`（410 行）是"每个包声明自己的版式"，
`build.rs` 把 `assets/templates/` 扫进二进制。上游那一侧已经接好了两个钩子
（都在 `src/crates/concat-host/src/templates.rs`）：`instantiate()` 里一行
`check_bundled_fonts(&bundle, &document.fonts)?`，以及首次启动的
`seed_bundled()`。

**要变成的形状**：把 `check` 从 `concat-host` 的视角重写——它现在只认
`vedit_templates::check::BundleFile`，而 `concat-host` 的 `read_info` /
`read_document` 已经在读同一批文件。做法是把 `check.rs` + `sfnt.rs` 挪成
`concat-host` 的 `template_check.rs`（或 `concat-fontcheck`），
`layout.rs` 那种"每个包声明版式"的部分**不提**（那是我们三个包的具体数据，
属第三档 C3）。

**动的上游文件**：`src/crates/concat-host/src/templates.rs`（`instantiate` 里一行、
`seed_bundled` 一节）、`src/crates/concat-host/Cargo.toml`（若单开 crate 要加依赖）。
五个**注册点一个都不用动**——`src/Cargo.toml` 只在单开 crate 时加一行 workspace 成员，
而那正好是"一行追加"的预算内。

**是否新增 crate**：可选。570 行（check + sfnt）单开
`concat-fontcheck` 更干净，因为 SFNT 解析与模板无关，别人也用得上；
塞进 `concat-host` 则不用动 `src/Cargo.toml`。

**证据**：`src/crates/vedit-templates/tests/bundles.rs`（278 行，13 个测试）——
`a_bundle_that_lost_its_face_is_refused_by_family_and_path`、
`a_bundle_that_lost_its_licence_is_refused`、
`a_licence_that_names_another_face_is_not_this_face_s_licence`、
`a_title_in_a_family_the_bundle_does_not_declare_is_refused`、
`a_character_the_face_lacks_is_refused_by_character`、
`a_title_outside_the_frame_is_refused`、
`a_bundle_without_a_document_is_refused`。
上游侧的接线测试是 `src/crates/concat-host/tests/templates_bundled_fonts.rs`
（139 行）：`a_bundle_keeps_its_font_and_instantiation_uses_it`。

**风险**：低到中。它改的是 `instantiate()` 的行为——一个现存的、上游用户手上的
模板包可能在新的检查下不通过（缺许可、字体不在包内）。这既是价值也是兼容性风险，
PR 里要说明"报错而不是静默降级"是有意的，并把它放在 `log::warn!` 还是硬失败上讲清楚。

### B5 · 多文件模型包 → 通用「一个模型是一组文件」

**一句话价值**：上游的模型都是**一个文件**（whisper 的 `ggml-*.bin`、
Kokoro 的 voicebank、cutout 的 onnx）。中文这条链路是一个模型**六个文件**：
权重图、`config.yaml`、`configuration.json`、前端统计量 `am.mvn`、词表
`tokens.json`、SentencePiece 模型——安装后还必须落在同一个目录里、
保持原名（两个模型都能叫 `model.onnx`）。`models/manifest.toml`、
`concat-host/src/models.rs` 的引擎表、`scripts/models.py` 三处都按"一个模型一个文件"
写死了。

**现在的形状（vedit）**：`concat-host/src/models.rs` 的
`ChineseSpeechModel { id, model, local, upstream, bytes, sha256, licence }`
与 12 行的 `CHINESE_SPEECH_MODELS`；`models/manifest.toml` 里多出来的
`vedit` family（**+125 行**）；`scripts/models.py` 的 `TABLES["vedit"]`
与 `record()` 里 `ChineseSpeechModel` 那个分支；
`models/mirror.sh`（423 行）把"发布、干净下载、摘要核对、故意错摘要也要失败"
四件事串成一次调用，报告写进 `models/mirror-report.md`。

**要变成的形状**：`KnownModel` 从一个 `file` 变成 `files: [...]`，每个文件带
`local` 名与自己的摘要；manifest 的 family 不变，只是模型可以有多行；
`scripts/models.py` 的 `record()` 支持"一个模型一组 id"；
`.github/workflows/models.yml` 的 mirror 步骤支持"一组文件一起上传"。

**动的上游文件**：`models/manifest.toml`（**注册点**，注意：这条一旦要动，
必然超过 `check-upstream-drift.sh` 的单文件 20 行预算——见「怎么提」）、
`src/crates/concat-host/src/models.rs`、`scripts/models.py`、
`.github/workflows/models.yml`。`src/Cargo.toml` 与另外三个**注册点不用动**。

**是否新增 crate**：不新增。

**证据**：`docs/model-mirror.md`（分发位置、安装后的 `local` 名、摘要校验失败
即失败）、`models/mirror-report.md`（跑出来的清单）、
`scripts/models.py` 的 `TABLES`/`record` 改动（提交 `024dd9a1`）、
`models/manifest.toml` 的 `vedit` family（提交 `f39eae6b`）。
引擎表与镜像表的一致性有测试守着：`vedit-speech` 的 bundle 测试把三张表
（`models/manifest.toml`、`CHINESE_SPEECH_MODELS`、`vedit_speech::FILES`）
钉在一起，`cargo test -p vedit-speech` 就能跑。

**风险**：高。`models/manifest.toml` 是五注册点之一，125 行远超我们的守门阈值；
`models.yml` 是上游维护者的工作流，改它要他们同意；而且上游可能更想要
"一个模型 = 一个 zip"。**这一条如果提，必须先开 issue 谈形态**，
否则我们只是把自己的开销转给他们。

### B6 · 自动闪避的音量曲线 → 通用「BGM ducking 关键帧」

**一句话价值**：量出人声包络（20 ms 窗 / 10 ms 跳），算出带 attack、lookahead、
hold、release 的增益曲线，用 Ramer-Douglas-Peucker 抽稀，写成一条
`clearClipKeys` + 若干 `setClipKey` 的批命令——于是整条闪避是一次撤销。
用的是文档自己的关键帧，不调 FFmpeg 的 sidechain 压缩器。

**现在的形状（vedit）**：`src/crates/vedit-audio/src/envelope.rs`（184 行）、
`ducking.rs`（397 行）、`keys.rs`（161 行）、`compare.rs`（496 行），
`main.rs` 是一个 `vedit-audio duck` 子命令。实测：31.6 s 素材、44 个关键帧 /
45 条编辑、应用/撤销/重做 44 → 0 → 44 且 `one_step: true`、
包络 + 曲线约 80 ms。

**要变成的形状**：作为一个 API 方法（`audio.duck`，回批命令，调用方 `edit.apply`），
或者更好——作为一个**效果包**，因为上游的效果包目录
（`src/crates/concat-effects/packages/`）本来就不需要注册点、`build.rs` 自己扫。
参数（深度、attack、lookahead、hold、release、抽稀容差）是默认值 + 可覆盖，
不带"中文口播"语汇。

**动的上游文件**：若走 API：`src/crates/concat-api/src/message.rs`、
`src/crates/concat-api/src/lib.rs`、`concat-api/src/contract.rs`（**注册点**）、
`src/crates/concat-mcp/src/tools.rs`。若走效果包：**一个注册点都不动**。
`src/crates/concat-doc/src/commands/mod.rs`（关键帧命令已在，不用动）。

**是否新增 crate**：若走效果包则新增 `concat-effects/packages/ducking/`
（不需要注册）；若走 API 则落成 `concat-host` 的 `ducking.rs`。

**证据**：`src/crates/vedit-audio/README.md` 的「Feasibility result」与
「Decision」——17 个停顿的峰值对比（关键帧中位 −7.10 dB vs 外部 sidechain 0.00 dB）、
语音段 RMS 差 4.29 dB、最坏 22.67 dB、集成响度 A/B/C 都是 −18.4/−18.4/−18.3 LUFS。
复现道具是 `src/crates/vedit-audio/scripts/make-fixture.sh` 与
`src/crates/vedit-audio/scripts/run-ducking-demo.sh`（走真的 `edit.apply`，
撤销重做都跑）。
结论也写在 `openspec/changes/migrate-vedit-features-to-concat/design.org` 的 D5：
**固定深度跟不上外部 sidechain 的动态，硬阈值不能替代一层依赖电平的设计**。

**风险**：高。原因有二：一是上游的评价标准是"不许比现有的差"，而这条曲线
在短停顿上与真 sidechain 不等价（hold 250 ms + release 450 ms 长于
0.17–0.26 s 的停顿）；二是 A5 那个导出分辨率缺陷会让 80 ms 的 attack 在成品里
变成台阶。**先修 A5、再提这一条**；否则提上去的是一条听得出来的坏斜坡。

### B7 · 读稿分析面板 → 通用「候选列表 + 播放头联动」的卡片

**一句话价值**：一个浮在编辑器上的卡片，列出某条 clip 的所有可下刀候选，
点一行把播放头送到那儿，时间轴始终可见；一次分析分四段报进度
（开模型 → 读声音 → 转写 → 找空隙），失败说清原因，取消说"什么都没写"。

**现在的形状（vedit）**：`src/crates/concat/src/panes/analysis.rs`（1000 行，
`AnalysisPane` 的完整状态机）、`src/crates/concat/ui/dialogs/analysis.slint`
（340 行）、工具条按钮与 More 菜单项（`tray.slint`、
`src/crates/concat/ui/workspace/timeline-pane.slint`）；产品语汇是
"Read-aloud analysis / Analyse read-aloud"，20 个 `analysis.*` 词条 +
`tray.analyseReadAloud`。

**要变成的形状**：卡片本身与候选的种类无关，把它改成"一个通用的候选列表卡片"：
`kind` 交给调用方声明（现在写死 `Silence` / `Pause` / `Breath`），
标题与阶段文案走词条而不是写死英文串。**它依赖 B1 的报文形状**，
所以必须排在 B1 之后。

**动的上游文件**：`src/crates/concat/src/panes/mod.rs`（**注册点**，`Msg` 一个变体 +
`activity()` 两条分支，10 行，正好在预算内）、`src/crates/concat/ui/app.slint`（import、
export、Escape 顺序、`AnalysisPanel` 实例化）、
`src/crates/concat/ui/editor.slint`（一个 callback + 一个 `analysis-open`）、
`src/crates/concat/ui/workspace/seat.slint`（一行转发）、
`src/crates/concat/ui/workspace/timeline-pane.slint`（More 菜单一行 + 索引表）、
`src/crates/concat/ui/timeline/tray.slint`（一个新按钮 + 三张表；见 A6）、
`src/crates/concat/src/studio.rs` 与 `studio/keyframes.rs`（`Models` 一个字段、
`publish` 三行）、`src/crates/concat/src/lib.rs`（五个 `on_*` 接线）、
`src/crates/concat/locales/*.json`（**27 个文件**，`scripts/locales.py` 要重跑）。

**是否新增 crate**：不新增，就是一个 pane。

**证据**：`src/crates/concat/src/panes/analysis.rs` 的阶段与拒绝；
`src/crates/concat/ui/dialogs/analysis.slint` 的五行数据模型；
词条在 `src/crates/concat/locales/en.json`（`analysis.decoding` /
`analysis.finding` / `analysis.stopped` / `analysis.nothing` …）。
行为面由 B1 的 API 测试兜住（面板不自己做算术）。

**风险**：高。这是本清单里唯一要碰 27 个 locale 文件和 6 个 UI 文件的一条，
`CONTRIBUTING.md` 说的"a few files and a couple of hundred lines at most
(translations aside)"正好给它开了口子，但评审周期会长。
另一个风险是"第二个卡片面板"——上游已经有 voiceover / captions / speech
三个同类卡片，第四个必须证明它不是第五种交互模式。**跟 B1 一起提，或干脆不提**。

---

## 三档 · 不能提（fork 私有）

一共 8 条。每条一句话理由。

- **C1 镜像基址改成 `gongshangzheng/Concat`。**
  `src/crates/concat-host/src/models.rs` 的 `REPO` 常量与
  `scripts/models.py` 的 `REPO` 都是我们的 fork 名（提交 `024dd9a1`）。
  提 PR 时**必须还原成 `jub0t/Concat`**，否则上游会去请求我们的 release。
  同理 `models/mirror.sh` 里的 `REPOSITORY="gongshangzheng/Concat"` 与
  `RELEASE="models-v1"`。
- **C2 中文语音模型的镜像与权重。**
  `models/export-fa-zh-onnx.py`、`models/verify-chinese-onnx.py`、
  `models/manifest.toml` 的 `vedit` family 里 12 行 sha256、以及
  `models-v1` release 上的 SenseVoiceSmall / Fa-zh 两个 ONNX 图。
  权重不在我们手上、hosting 是我们的 release、拉取依赖 ModelScope 与 Hugging Face，
  上游既没有中文链路也没有理由替我们发 1 GB 资产。证据：
  `docs/model-mirror.md`、`models/mirror-report.md`。
- **C3 三个中文模板包与随包的 CJK 字体。**
  `assets/templates/dashi-chapter-zh/`、`dashi-explainer-zh/`、`dashi-points-zh/`
  下的 `NotoSansCJKsc-Concat.otf`（2 739 080 字节，各包一份）、
  `LICENSE-NotoSansCJK.txt`、`poster.jpg`、`background.mp4`、
  `template.concat`、`template.json`。三个包的内容是我们的产品设计，
  字体随二进制再分发是 AGPL + OFL 的义务，得由我们自己承担。
  （体检的**代码**是 B4；体检的**数据**是这一条。）
- **C4 中文口播的默认阈值与产品文案。**
  `vedit_speech::Limits::default()` 的 300 / 120 / lead / tail、
  `breath_db_low` / `breath_db_high` 这套气口判据、
  以及 `analysis.*` / `tray.analyseReadAloud` 这 21 个词条。
  数值是在 20 秒中文口播上量的（`experiments/model-ab/fixtures/sample.wav`），
  换个语种就失效；"读稿分析"这个词也是我们的产品语汇。
- **C5 四个 `vedit-*` crate 本身。**
  `src/crates/vedit-speech`、`vedit-editorial`、`vedit-audio`、
  `vedit-templates`。它们存在的全部意义是"把上游没有的东西放在上游不碰的文件里"，
  整 crate 提上去就把这条边界自己拆了，也让每周合并回到移植状态。
  AGENTS.md 的「Upstream」一节把这条写成了规则。
- **C6 我们的编排与流程工具。**
  `openspec/**`（含 `changes/migrate-vedit-features-to-concat/**` 与
  `openspec/config.yaml`）、`scripts/check-upstream-drift.sh`、
  `scripts/orch-gate.sh`、`scripts/orch-premerge.sh`、`.pi/extensions/orch.ts`、
  `.orch/workspace.json`、本仓 `AGENTS.md`、`.cargo-env.sh`。
  这些是"我们怎么干活"，不是"产品是什么"；`windows-build.md` 的
  「Orchestration tools on Windows」一节同理（A1 里要删）。
- **C7 中文冒烟与 A/B 实验记录。**
  `scripts/windows-zh-smoke.ps1`（1051 行）、`docs/windows-zh-smoke.md`、
  `experiments/model-ab/`（`run-ab.py` 814 行、`results.json` 1593 行、
  `fixtures/sample.wav` 640 078 字节、`model-sha256.txt`）。
  素材是中文、环境是本地 venv、结论是给我们选型用的。
  （其中"按位置比时间、报 MAE/P95/最坏值"的方法已经在
  `vedit-speech` 的测试里，随 B1/B3 一起走，不必单独提。）
- **C8 SenseVoice/Fa-zh 的具体移植。**
  `src/crates/vedit-speech/src/frontend.rs`（Kaldi filterbank、7/6 低帧率拼接、
  `am.mvn`）、`ctc.rs`（贪心 + 强制对齐）、`aligner.rs`（CIF 峰值）、
  `sensevoice.rs`（事件标签与逐 token 时间）、`session.rs`、`bundle.rs`、`sha256.rs`。
  这些是**那两个模型**的张量布局与 FunASR 行为，上游用的是 whisper / parakeet，
  连时间粒度都不一样（词级 vs 字级）。`examples/front-compare.rs` 是移植核对工具，
  同属这一条。

---

## 怎么提

### 分支与命名

- 每个 PR 从**上游 `main` 的最新提交**拉一条短分支，不要从 `vedit-zh` 或本分支切：
  `CONTRIBUTING.md` 明确要求 "rebased on `main`"。
- 建议前缀就是上游的提交习惯（本仓日志能看出他们的类型词汇）：
  `docs: how Concat builds and starts on Windows`、
  `test(host): pin the probe's seconds to the document's ticks`、
  `fix(media): a volume ride is evaluated per sample`、
  `feat(models): a verify subcommand`。一个 PR 一个主题，标题就是那条提交的标题。
- 一个 PR 只搬一个条目。A1 与 A2 的文档部分可以合并（同一页文档），其余各自独立。
- 提交必须 `-s`（`git commit -s`），署名用真名与可用邮箱；首次 PR 要在
  PR 里回一句确认读过 `CLA.md`（贡献按 MIT-0 授权）。

### 跑哪个 gate

上游的 CI 就是 `CONTRIBUTING.md` 的「Checks」那一组，和我们的不用混：

```sh
cd src && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
python3 scripts/locales.py        # 改了界面上的文案才要
python3 scripts/models.py --check # 动了模型表才要
```

本机上**不要**用这些跑全量：16 GB 内存、`cargo test` 全 workspace 会进 swap。
我们的替代是 `scripts/orch-gate.sh build|typecheck|verify`——它用
`cargo check` 而不是 codegen、`CARGO_BUILD_JOBS=4`、并且用
`cargo metadata` 问"这次合并到底带来了哪些 crate"，所以不会点到一个只在别的分支上的
crate。**但它是为合并 gate 设计的，不是为交付设计的**：给上游的 PR 本地要跑的是
单包测试，例如 A3 跑 `cargo test -p concat-host`、A4 跑
`cargo test -p concat-doc`、B1/B2/B3 各自跑
`cargo test -p vedit-speech` / `-p vedit-editorial`。
Windows 侧的真机验证按 `docs/windows-build.md` 的「Reproducing this」六步走，
判据是日志里的 `the window is up`，不是进程还活着。

### 要不要先开 issue

`CONTRIBUTING.md` 的原话是"Before you write code: open an issue or drop into
Discord first for anything beyond a small fix"，并且"Large PRs nobody asked for
go to the backlog… a large PR that follows such an issue is reviewed like a
small one"。据此：

| 条目 | 先开 issue？ | 为什么 |
| --- | --- | --- |
| A3、A4、A7 | 不用 | 测试与脚本新增，改动面小 |
| A1、A2 的文档 | 不用 | 纯文档 |
| A6 | 建议 | 属于 `tray.slint` 的防错改造，先问一句免得白做 |
| A5 | **必须** | 改混音/导出主链，且形态（逐样本 vs `asetnsamples`）要他们选 |
| B1、B2、B3 | **必须** | 三个都是"新增一个分析入口"，产品边界要他们对齐 |
| B4 | 建议 | 会把现存的模板包变成硬失败，是行为变更 |
| B5 | **必须** | 要改他们的 `models.yml` 工作流 |
| B6 | **必须，且排在 A5 之后** | 现在提上去的是一条听得出来的坏斜坡 |
| B7 | 跟 B1 一起 | 它只是 B1 报文的第四种展示 |

### `check-upstream-drift.sh` 对我们这侧的要求

这个脚本管的是**我们**，不是 PR：它比较基线与 HEAD 在五个注册点上的改动行数，
单文件超过 `LIMIT_PER_FILE`（默认 20）就失败，失败信息是"把逻辑挪进上游没有的 crate，
或者去上游开 issue 把那边的改动落地"。所以任何一档的 PR 落地之后，我们的分支都
应该更瘦，不该更胖。

基线取法：`upstream/main` → `origin/main` → `main` 依次回退（本 worktree 只有
`origin`，所以实际用的是 `origin/main`）。当前状态（`git diff --numstat
origin/main..HEAD -- <file>`）：

| 注册点 | 改动行数 | 结论 |
| --- | --- | --- |
| `src/Cargo.toml` | +18 / −0 | 通过，但**离 20 行只差 2 行** |
| `src/crates/concat-api/src/contract.rs` | +5 / −3（8 行） | 通过 |
| `src/crates/concat-doc/src/commands/mod.rs` | 0 | 未触碰 |
| `src/crates/concat/src/panes/mod.rs` | +10 / −0 | 通过 |
| `models/manifest.toml` | +125 / −0 | **已超阈值**（125 > 20） |

两条现在就要记账的：`models/manifest.toml` 的 125 行已经不是"一行追加"，
这正是 B5 存在的理由——它要么随 B5 一起被上游接走、要么在合并上游时继续制造冲突；
`src/Cargo.toml` 只剩 2 行余量，下一个 `vedit-*` crate 一加就会踩线，
新能力应该优先塞进已有的四个 crate，而不是新开一个。

另外那份守门脚本在本机的 git-bash 上跑不起来（CRLF：
`$'\r': command not found`），要在 WSL 或 Linux 上跑；这一条不影响它作为规则的价值。

---

## 本页的核实记录

- 分支与基线：`git rev-parse --abbrev-ref HEAD` →
  `orch/migrate-vedit-features-to-concat/5.3`；`git merge-base origin/main HEAD` →
  `d23fe5b1`（= `origin/main` 的顶端）；`git log --oneline origin/main..HEAD` → 91 条；
  `git remote` → 只有 `origin`。
- 条目数：一档 7、二档 7、三档 8。
- "上游是否已有这个文件"逐条核过：`git cat-file -e origin/main:<path>`。
  结果写在各条里，例如 `src/crates/concat-host/src/templates.rs` 上游已有
  （所以 B4 是行为改造而不是新文件）、`src/crates/concat-media/src/audio.rs`
  上游已有且**本分支未改动**（所以 A5 是待修的缺陷，不是已修的代码）、
  `docs/windows-build.md`、`models/mirror.sh`、`src/crates/concat-host/src/media_duration_tests.rs`
  是本分支新增。
- 五个注册点的行数来自 `git diff --numstat origin/main..HEAD -- <file>`，
  逐个数出来的，见上一节的表。
- 每个路径都用 `Test-Path` 验过存在，再用 `git ls-files --error-unmatch`
  逐条验过被 git 跟踪：87 个字面路径，0 个失败。另有 4 个通配写法
  （`openspec/**`、`scripts/orch-*.sh`、`src/crates/vedit-*`、
  `src/crates/concat/locales/*.json`），逐个展开核过：
  `scripts/orch-*.sh` → `orch-gate.sh` / `orch-premerge.sh`；
  `src/crates/vedit-*` → 四个 crate 目录；
  `src/crates/concat/locales/*.json` → 27 个文件；`openspec/` 存在。
- 本页只新增这一个文件，`git status` 里没有别的改动。
