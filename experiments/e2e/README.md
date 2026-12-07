# 中文口播端到端验收：`experiments/e2e/run.ps1`

一句话：在真机上把「素材 → 转写 → 气口候选 → 裁剪 → 字幕随裁剪重计时 → 导出 10 秒」这条链跑一遍，每一步给出一条
带判据和实测值的 `[STEP]` 行，最后一行 `[RESULT]`，用退出码区分「全过 / 有失败 / 只是未覆盖」。

这是整条线的验收，不是新功能：脚本只调用已经合进 `vedit-zh` 的能力（`vedit-speech` 的中文链、
`speech.candidates`、`editorial.cut`、`edit.apply`/`edit.undo`、`captions.place`/`captions.list`、
`export.run`），一行生产代码都不改。

| 东西 | 位置 |
|---|---|
| 脚本 | `experiments/e2e/run.ps1` |
| 这一次真机跑的实测报告 | `experiments/e2e/report-2026-12-07.md` |
| 素材清单 | 本文件「素材从哪来」一节 |
| 机器可读的每步结果 | `<-Out>\steps.json`（默认 `%TEMP%` 下，不进仓库） |

## 环境前提

```powershell
# 1. MSVC + FFmpeg 头/库 + LLVM + ONNX Runtime，一次就好
. D:\concat-deps\build-env.ps1

# 2. FFmpeg 的 DLL 必须在 PATH 上（build-env.ps1 自己拼的 PATH 就带上了；
#    如果你手工设过 PATH，把这一条放到最前面）
$env:PATH = (@("$env:FFMPEG_DIR\bin") + ($env:PATH -split ';' | Where-Object { $_ })) -join ';'

# 3. 16 GB 的机器上不要让它起十个 rustc
$env:CARGO_BUILD_JOBS = '4'
```

缺了 `D:\concat-deps\ffmpeg\bin`，任何编出来的 exe 一启动就退 `0xC0000135`
（`STATUS_DLL_NOT_FOUND`），`run.ps1` 在 preflight 就把这一条报出来并退出 1。

| 东西 | 默认路径 | 说明 |
|---|---|---|
| `concat-cli.exe` | `<repo>\src\target\quick\concat-cli.exe` | 在 stdin 上讲 API 的二进制 |
| `zh-transcribe.exe` | `<repo>\src\target\quick\examples\zh-transcribe.exe` | `vedit-speech` 的中文链示例 |
| 模型 bundle | `D:\models\vedit\speech-bundle` | `sensevoice-small\` + `fa-zh\`，**12 个文件**，preflight 会数 |
| ffmpeg / ffprobe | `D:\concat-deps\ffmpeg\bin\` | LGPL 共享版，没有 `libx264`/`libx265` |
| 短素材 | `<repo>\experiments\model-ab\fixtures\sample.wav` | 20.000 s，16 kHz mono `pcm_s16le` |
| 长素材 | `D:\concat-deps\planner-36\fixture\sample-long.wav` | 160.000 s，同上格式；不在时现场合成 |
| 参考对齐 | `<repo>\experiments\model-ab\results.json` | 100 ms 判据就是拿它比的 |

### 构建（新 worktree 是冷构建，20–40 分钟量级）

```powershell
. D:\concat-deps\build-env.ps1
$env:PATH = (@("$env:FFMPEG_DIR\bin") + ($env:PATH -split ';' | Where-Object { $_ })) -join ';'
$env:CARGO_BUILD_JOBS = '4'
cd <repo>\src
cargo build --profile quick -p concat-cli
cargo build --profile quick -p vedit-speech --example zh-transcribe
```

`run.ps1 -Build` 就是这两条（它自己 dot-source `build-env.ps1`，并把 `CARGO_BUILD_JOBS` 设成 4）。

## 怎么跑

```powershell
# 全部默认值，产物落在 %TEMP%\concat-e2e-<yyyyMMdd-HHmmss>，跑完保留并打印路径
powershell -NoProfile -ExecutionPolicy Bypass -File experiments\e2e\run.ps1

# 先构建再跑
.\experiments\e2e\run.ps1 -Build

# 换一条真实中文口播、换落盘目录
.\experiments\e2e\run.ps1 -LongWav D:\clips\zh-long.wav -Out D:\e2e\run1

# 只要用法
.\experiments\e2e\run.ps1 -Help
```

参数：

| 参数 | 默认值 | 说明 |
|---|---|---|
| `-Out` | `%TEMP%\concat-e2e-<yyyyMMdd-HHmmss>` | 所有中间产物（三个工程、包裹成片、逐字稿、包络、导出、JSON）；脚本不删 |
| `-ConcatCli` | `<repo>\src\target\quick\concat-cli.exe` | |
| `-ZhTranscribe` | `<repo>\src\target\quick\examples\zh-transcribe.exe` | |
| `-ModelRoot` | `D:\models\vedit\speech-bundle` | 12 个文件的 bundle |
| `-ShortWav` | `<repo>\experiments\model-ab\fixtures\sample.wav` | 100 ms 判据只在这条上量（本机唯一有参考对齐的） |
| `-LongWav` | `D:\concat-deps\planner-36\fixture\sample-long.wav` | 不在时把 `-ShortWav` 平铺 8 次合成 160 s（见下） |
| `-Reference` | `<repo>\experiments\model-ab\results.json` | `reference_alignment.chars` |
| `-Seconds` | `10` | 导出时长 |
| `-Ffmpeg` / `-Ffprobe` | `D:\concat-deps\ffmpeg\bin\` | |
| `-TimeoutSec` | `600` | 单次等待上限（一次回包、一次导出） |
| `-Build` | 关 | 先跑两条 cargo build |
| `-BreakCaptions` | 关 | `captions` 步的反向自检：把最后一条 cue 的 end 往前挪 200 ms，这一步必须 FAIL |
| `-Json` | `<-Out>\steps.json` | 每步的名称、状态、关键数字、耗时 |
| `-Help` | | 打印用法，退出 0 |

退出码：`0` 每步 PASS；`1` 至少一步 FAIL；`2` 没有 FAIL 但有 SKIP。
**SKIP 永远显式并写清原因**，不是静默通过；`[RESULT]` 里的 `skipped=` 就是 SKIP 的步数。

一次 API 会话（`concat-cli api`，stdin 一行一条 JSON-RPC）跑完步 3–6（三个工程都在这一条会话里），
`zh-transcribe` 和 `FFmpeg` 各是它们自己的进程——包络和逐字稿本来就是调用侧量的，API 不解码。

## 每一步的判据

| 步骤 | 判据（全部要满足 → PASS） |
|---|---|
| `material` | ① 短素材存在、**sha256 = `8525e2b9…90db9`**（脚本自校验；换一条素材这个 100 ms 数就没有意义）；② `ffprobe` 时长 20.000 ± 0.001 s；③ 16 kHz / mono / `pcm_s16le`；④ 长素材存在（或现场合成成功）且时长 ≥ 120 s，记下它的 sha256 与时长；⑤ 影像包裹 `wrap-20s.mp4` 生成成功，时长 20.000 ± 0.034 s，有 `v:0`（h264 640x360）与 `a:0` |
| `transcribe` | 短素材：`zh-transcribe` 输出行 `fused_vs_reference: N characters compared by position, M within 50 ms, worst X ms` 里 **X ≤ 100.0 ms**（这就是任务验收里的「字级时间戳偏差不超过一百毫秒」），并打印 N / M / X、`text:` 的字数与标点数、`fused:` 的字数与句数、`# timings:` 的四个耗时；长素材：退出码 0、`--json` 文件存在、chars > 0、句数 > 0。**长素材没有参考对齐，上面不谈 100 ms 判据** |
| `candidates` | 四条全过：① 候选数 > 0（不是空数组冒充「没有气口」）；② **不跨句**——每条候选的 `source` 与 `identity.sentences[]` 的交叠只落在 1 句内，`sentence` 索引合法，`suggested` 落在自己的 `source` 内，`source.endMs > startMs`，不越过素材时长，`breath` 必须带 `energyDb`；③ **确定性**——同一请求连发两次，两次 `candidates` 逐字段相同；④ **匹配率 ≥ 0.90**，两个方向都算，`breath` 不参与打分（本机没有带真实呼吸的素材，标定不了绝对 dB 带）|
| `cut` | ① 关掉 linkage 后 `editorial.cut` 出 `EditorialPlan`（同步只读，不写盘）；② 回包的 `batch` 原样交给 `edit.apply` 无 `error`；③ 回包 `canUndo == true`；④ 回包 `project` 算出的时间线长度与 `duration.after` 相差 ≤ 1 帧（1/30 s）；⑤ **一次** `edit.undo` 时间线精确回到 `duration.before`（≤ 0.001 s）、`canUndo == false`、`canRedo == true`（需要两次才回来 = 批量没做成一个事务 = FAIL）；⑥ 用 `edit.redo`（被拒则再 `edit.apply` 同一份 batch）把这一刀放回去，时间线又回到 `duration.after` |
| `export` | ① 时间线被裁到正好 10.000 s（± 0.001 s）；② 等到 `export.done`（`export.failed` 即 FAIL，600 s 超时并打印最后一次 `export.progress` 的 frame/total）；③ `ffprobe` 时长 10.000 s ± 1 帧（9.967–10.034 s）；④ 分辨率 = 工程/时间线的宽高（这次 640x360），且与 `export.done` 自报的 `width`/`height` 一致；⑤ `codec_name == h264`、`pix_fmt == yuv420p`；⑥ 文件 > 100 KB，打印精确字节数与 sha256。**削尾路线（机制，不是判据）**：字幕轨落下之后，尾部的 cue 会先把 clip 末端挡住——把画面 clip 砍到 10 s，时间线只挪了 0.060 s（`follow_heard` 把 `editorial.cut` 搬过、改过字的 cue 当手动摆放的，不再跟着画面走），所以这一步要么**多砍几刀**、要么把砍不动的那条**整条拿掉**才能到 10.000 s；旧口径「一次 `trimClip` 必须正好砍掉 X 秒」在带字幕的工程上会把**正确结果报成 FAIL**（2.2 的 `run2` 就挂在这里）。路线与次数直接印在 `[STEP] export` 与它那条 `[NOTE]` 里——`once: 1 trimClip, no removal` / `repeated: N trimClip (M of them short), K removeClips (…)` / `whole-clip removal only: …`——不静默走兜底，否则兜底就是假绿 |
| `captions` | 字幕轨在 `cut` 之前用同一份逐字稿落下，裁剪之后逐条对账，四条全过：① **每条 cue 的 `[start, end)` 覆盖它所说的字的语音时间**——字取自逐字稿，语音时间按这一次裁剪的 `cuts[]` 搬到裁剪后的时间轴上，超出一帧（1/30 s = 33.3 ms @30fps）即 FAIL 并点名哪条 cue、差多少毫秒；② **被删的字不在任何 cue 的文字里**（0 处残留，按字在逐字稿里的位置判定，不是按字面）；③ **被删掉整条字的那一剪之后 cue 条数减少**；④ **cue 两两不重叠**。①②④ 在两个工程上都量（短素材工程的气口裁剪、`e2e-captions` 工程的字范围裁剪），③ 只能在字范围裁剪上判——气口裁剪只剪静音，一个字符都不带走，cue 不可能整条消失，这一点脚本每次都写进 `[NOTE]` |

`canUndo == false` 只有在**这一刀是历史里唯一一步**时才成立：建工程、导入、放到时间线、关 linkage 每一步都是一条 undo。
所以 `cut` 在规划之前先 `project.save` → `project.close` → `project.open`（文档不变，历史清空），
测出来的 `canUndo` 才是「这一刀退干净了」而不是「前面还有别的步」。没清成功时脚本会打出这一条，
并改用 `canRedo == true` + 时间线精确回落来判（见 `steps.json` 的 `history_cleared`）。

导出前的裁剪：`editorial.cut` 把一条画面 clip 切成了若干段，所以脚本每次取**结束时间最靠后**的那个 clip：
它整个都在 10 s 之后时用 `removeClips` 整段拿掉（clip 不能被改成零长），否则用
`trimClip {edge:"end", delta: 10.0 - 当前秒数, ripple:false}` 把尾巴裁到 10.000 s。
跑了几次写在 `steps.json` 的 `trims` / `removals` 里。

### 匹配率（precision / recall）的定义

用**逐字稿自己**当独立口径，两个方向都算，`breath` 不参与打分：

- **精度**：`pause` / `silence` 类候选里，`source` 区间内**不压任何字**（与任何 `chars[]` 区间
  交叠 ≤ 1 ms）的比例。
- **召回**：从 `chars[]` 逐对相邻字取「洞」（前一字 `endMs` → 后一字 `startMs`），洞长达到
  **回包里实际生效的** `limits` 的那一些，必须被某条候选覆盖 ≥ 90%。分母是这些洞的数量，
  被覆盖的比例就是召回。`limits` 一律用回包里的值，脚本不写死阈值。
  洞按方法自己的定义分类（`vedit-speech` 的 `candidates.rs` 模块文档）：同一句内，
  `minPauseMs` ≤ 洞长 < `minSilenceMs` 是 `pause`，更长的是 `silence`；跨句只有 `silence`。
  脚本两种算法都打印：`recall`（被任一 `pause`/`silence` 候选覆盖，判据用这个）和
  `recall_declared_kind`（只认该洞按定义该是的那一类）。两者不同的原因只可能是「长洞被判成
  `silence` 而不是 `pause`」，报告里会点名。

PASS 条件：精度 ≥ 0.90 **且** 召回 ≥ 0.90。低于 0.90 就照实 FAIL，并把差的那几条列出来。

### 字幕轨怎么加的，`captions` 这一步判什么

为什么之前没跑到：4.5 那次 e2e 的工程只有画面和人声，**没有字幕轨**，它自己的 Uncovered
写着「本工程无字幕轨故字幕随裁剪重计时未跑到」；更早的 3.8 之前 `media.import` 把时长记成真实
值的 0.7056，`captions.place` 按错的 speed 把 cue 压短，那条判据本身也就 partial。

- 逐字稿用**同一份** `<-Out>\transcript-20s.json`（`transcribe` 步 zh-transcribe 的输出，每个字
  带 `startMs`/`endMs`）。
- cue 由脚本自己切：逐字稿的字按 **8 个一组**，每组一个 segment
  `{ start: 首字 startMs/1000, end: 末字 endMs/1000, text: "这 8 个字" }`。请求是

  ```json
  {"jsonrpc":"2.0","id":N,"method":"captions.place",
   "params":{"path":"<proj>","clipId":"<wrapped clip>","segments":[…],
             "placement":"bottom","size":"medium"}}
  ```

  不带 `words` 的 segment 被 `resplit` 原样落成一条 cue，所以「一条 cue 说的是哪些字、这些字的
  语音时间是多少」在调用侧就是确定的，不用从标题里反推。
- `captions.place` 在 `cut` **之前**跑，所以 `editorial.cut` 的那一刀带着字幕轨：cue 被搬早、
  被截短、被改字、被整条拿掉，都是 `vedit-editorial` 的 `cut_caption` 做的。
- 判据里的「字的语音时间」是逐字稿的，按这一刀自己的 `cuts[]` 搬到裁剪后的时间轴上（剪掉的
  时长扣掉，和 `trimmed_to` 用的是同一个算式），cue 的 `[start, end)` 必须包住它。容差取
  **1 帧**不是随手取的：工程是 30 fps，cue 的边界落在帧上，字幕对上语音最多也只能到帧的精度，
  33.3 ms 也正是 4.1「剩余字幕仍覆盖语音」的口径。
- 「被删的字」按**位置**判：先在光标量上取这一刀 `cuts[]` 覆盖到的字（有长度的字按区间相交，
  标点这种零长度的字按瞬间落在窗口内），再拿这些字在逐字稿里的下标去查有没有哪条 cue 还写着
  它们——同一个字在别处出现不算残留。
- 「条数减少」只有字范围裁剪能满足：气口裁剪剪的是静音，`suggested` 落在两个字的空隙里，一个
  字符都不带走，cue 只会被搬早/截短，不会消失。所以脚本多开一个 `e2e-captions` 工程（同一个
  `wrap-20s.mp4`、同一份逐字稿、同一批 cue），用
  `editorial.cut {by:"chars", from:8, to:22}`（`to` 含，实际剪掉字符 8..21 共 14 个）剪掉一整段字，
  再判「cue 少了没有、被删的字还在不在、两边的 cue 有没有贴回自己的语音」。短素材工程那一刀照旧
  按气口候选剪，两条证据都进 `steps.json`。

`-BreakCaptions` 是这一步的反向自检，不进默认路径：`e2e-captions` 工程的最后一条 cue 用
`trimClip {edge:"end", delta:-0.2}` 截短 200 ms，`captions` 步必须 FAIL 并点名是哪条 cue、差
多少毫秒；关掉开关复绿。

字幕轨留在短素材工程上，`export` 步就得多走几圈：它把时间线裁到 10 s 的办法是反复砍「结束最靠
后」的那条 clip，而 `editorial.cut` 搬过、改过字的 cue 不再跟着画面走（`follow_heard` 把这一批
自己动过的 cue 当手动摆放的，不再重排），所以把画面 clip 砍短不会再顺带带走它后面的 cue。此时
砍下来的时长会少于要的时长（日志里那句 `trimming c19 (lane t2) by 1.230 s moved the timeline by
0.060 s`），循环照旧往下走：找出现在最靠后的那条（往往就是那条 cue），整条拿掉，直到时间线正好
10.000 s。

### 长素材上只问两件事

第二个工程、第二个 clip、长素材自己的逐字稿与包络，判据只有两条：**退出码 0、候选数 > 0**。
160 s 的输入不炸、不超时就是这一步的价值；**不拿它去凑短素材的判据**，它的条数与分类只做记录。

## 素材从哪来

| 素材 | 来源 | sha256 | 时长 | 进仓库？ |
|---|---|---|---|---|
| `sample.wav` | 仓库里已有（`experiments/model-ab/fixtures/`，3.6 那次 A/B 的样本） | `8525e2b95a491ea7387d74c6958c4e5019154dbdb97a32f6f80e3bd863f90db9` | 20.000 s | 已在，不动 |
| `sample-long.wav` | 默认引用 `D:\concat-deps\planner-36\fixture\sample-long.wav`（3.6 分析用的同一条） | `1c0053ff54beb8aa09a2e411a54013a18134c85f295d0fb30cac4943091723bc` | 160.000 s | 不进 |
| 合成的长素材 | 文件不在时，`run.ps1` 把短素材平铺 8 次成 `<-Out>\sample-long.wav` | 由短素材决定 | 160.000 s | 不进 |
| `wrap-20s.mp4` | 现场生成：`testsrc2` 画面 + **就是** `sample.wav` 的声音 | 每次不同 | 20.000 s | 不进（4–5 MB） |
| `e2e-10s.mp4` | 现场导出 | 每次不同 | 10.000 s | 不进 |

平铺的命令（脚本里就是这一条，只是路径换成了实际值）：

```powershell
# 8 行 file '…\sample.wav' 写进 long-tile.txt，再交给 concat demuxer
D:\concat-deps\ffmpeg\bin\ffmpeg.exe -y -hide_banner -loglevel error `
  -f concat -safe 0 -i <-Out>\long-tile.txt -c copy <-Out>\sample-long.wav
```

影像包裹的命令（`libopenh264` 这台机器才有；宽高必须是偶数）：

```powershell
D:\concat-deps\ffmpeg\bin\ffmpeg.exe -y -hide_banner -loglevel error `
  -f lavfi -i "testsrc2=size=640x360:rate=30:duration=20" `
  -i <sample.wav> -map 0:v -map 1:a `
  -c:v libopenh264 -pix_fmt yuv420p -c:a aac -b:a 96k -shortest <-Out>\wrap-20s.mp4
```

≥ 1 MB 的一律不提交：`experiments/e2e/.gitignore` 忽略 `out/`、`*.mp4`、`*.wav`、`*.json`、`*.log`。

## 已知的坑

1. **`0xC0000135`**：`build-env.ps1` 之后必须把 `FFMPEG_DIR\bin` 放到 PATH 最前面，否则 exe
   一启动就退 `0xC0000135`（`STATUS_DLL_NOT_FOUND`），什么都跑不到。preflight 会先报错退出 1。
2. **PowerShell 5.1 没有 `ProcessStartInfo.StandardInputEncoding`**：写进 stdin 的中文会被控制台
   代码页写坏。每一行 JSON 先过 `ConvertTo-AsciiJson`（非 ASCII → `\uXXXX`），还是同一份 JSON，
   两端不需要约定编码。`ArgumentList`、`Process.Kill(bool)` 同样没有，脚本用 `Arguments` 字符串
   和 `Kill()`。读回来的 stdout/stderr 显式按 UTF-8 解码，否则中文逐字稿读成乱码。
3. **`ConvertTo-Json` 默认 `-Depth 2`**：`editorial.cut` 回包里的 `batch.commands[]` 会被压成
   `System.Object[]`，拿去 `edit.apply` 必然失败。脚本一律 `-Depth 100`，并且在应用前断言
   `batch.commands` 是带 `op` 的对象数组。
4. **`editorial.cut` 要求 linkage 关闭**：序列连动打开时它按名拒绝（每条 lane 它自己定位，
   连动的 lane 会被 ripple 再推一次）。先 `setTimelineLinkage {on:false}`。
5. **`trimClip` 的 `delta` 是秒、可以是负数**，`edge` 取 `"end"`、`ripple` 显式 `false`。
   裁剪后时间线上可能不止一个 clip：脚本取**结束时间最靠后**的那个，整段都在目标之后就用
   `removeClips` 拿掉（clip 不能被裁成零长），否则裁它的尾巴。裁了几次记在 `steps.json` 的
   `trims` / `removals`。
6. **`astats` 的 `-inf`**：整块数字静音会打 `-inf`，写成 `vedit-audio` 自己的地板 `-120 dBFS`，
   否则非有限值会让 API 整包拒掉（它会点名第几个点）。
7. **本机 FFmpeg 是 LGPL 共享版**：没有 `libx264`/`libx265`，只能用 `libopenh264`，且宽高必须是偶数。
8. **MSVC 偶发编译错误**（`cc-rs` / `C1056` 时间日期戳之类，没有真正的诊断）：原样重跑一次即可；
   同一个错误连红两次就要当真的。
9. **`cargo` 一次只跑一个**，`CARGO_BUILD_JOBS` 别超过 4（16 GB 机器）。
10. **冷构建**：新 worktree 第一次 `cargo build --profile quick` 是 20–40 分钟量级，不是卡死；
    `src\target` 在 `quick` profile 下接近 17 GB。
11. **大文件不进仓库**：`-Out` 默认在 `%TEMP%` 下，一次跑约 10 MB（包裹 4–5 MB + 成片 + 工程），
    脚本不删，自己按需清理。
