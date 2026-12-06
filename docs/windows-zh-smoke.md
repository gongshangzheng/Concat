# Windows 上的中文口播冒烟：`scripts/windows-zh-smoke.ps1`

一句话：它按真实中文口播的四步流程（打开工程 → 转写 → 气口/静音候选 → 导出 10 秒成片）
走一遍，每一步给出一条带判据和实测值的 `[STEP]` 行，最后一行 `[RESULT]`，用退出码区分
"全过 / 有失败 / 只是能力未就绪"。

和 `scripts/ci/smoke-windows.ps1` 的区别：

| | `scripts/ci/smoke-windows.ps1` | `scripts/windows-zh-smoke.ps1` |
|---|---|---|
| 对象 | 打好的安装包/便携包 | 开发构建（`quick` profile 的两个 exe） |
| 问的问题 | 包里的 DLL 齐不齐、程序能不能起 | 中文口播的编辑流程走不走得通 |
| 依赖 | 一个装好的包 | `D:\concat-deps` 的 FFmpeg + 已构建的 `concat-cli.exe` |
| 结果 | 通过/失败 | 通过 / 失败 / **跳过**（能力未交付，明确计数） |

## 用法

```powershell
# 先把这个 shell 的准备做好（MSVC 不需要，FFmpeg 的 bin 需要在 PATH 上）
. D:\concat-deps\build-env.ps1

# 全部默认值来一次：临时工程 + 自动生成的 15 秒素材 + 10 秒导出
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\windows-zh-smoke.ps1

# 用真实中文素材，产物留在指定目录
scripts\windows-zh-smoke.ps1 -Media D:\clips\zh-intro.mp4 -Out D:\smoke\zh

# 只要用法
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\windows-zh-smoke.ps1 -Help
```

`concat-cli.exe` 不在仓库里现成放着，先构建（复用 `concat.exe` 已经编好的依赖，几十秒）：

```powershell
. D:\concat-deps\build-env.ps1
cd D:\code\concat\src
$env:CARGO_BUILD_JOBS = '4'
cargo build --profile quick -p concat-cli
```

参数（`-Help` 也会打印同一张表）：

| 参数 | 默认值 | 说明 |
|---|---|---|
| `-ConcatCli` | `<repo>\src\target\quick\concat-cli.exe` | 在 stdin 上讲 API 的那个二进制 |
| `-Concat` | `<repo>\src\target\quick\concat.exe` | 窗口 exe，只打印名字和大小做记录，不启动 |
| `-Media` | 空 → 在 `-Out` 里生成 15 秒素材 | 要转写/导出的素材；必须 ≥ `-Seconds + 0.5` 秒 |
| `-ProjectDir` | `<-Out>\project\zh-smoke` | 新建的工程目录（每次跑先删再建） |
| `-Out` | `%TEMP%\concat-zh-smoke-<yyyyMMdd-HHmmss>` | 所有中间产物；结束保留并打印路径 |
| `-Ffmpeg` | `D:\concat-deps\ffmpeg\bin\ffmpeg.exe` | 生成测试素材 |
| `-Ffprobe` | `D:\concat-deps\ffmpeg\bin\ffprobe.exe` | 量导出的时长 |
| `-TranscribeMethod` | `captions.transcribe` | 转写方法名（`concat-api/src/contract.rs` 里的真实名字） |
| `-SilenceMethod` | `speech.candidates` | 气口/静音/呼吸候选的方法名：3.5 交付的真实名字 |
| `-TranscriptFile` | 空 | 直接喂给第 4 步的逐字稿，形状即 API 的 `transcript`（见下） |
| `-EnvelopeFile` | 空 | 直接喂给第 4 步的能量包络，形状即 API 的 `envelope`（见下） |
| `-EnvelopeRate` | `16000` | 这里量包络用的采样率；包络由调用侧量，API 不解码 |
| `-ZhTranscribe` | 空 | `vedit-speech` 的 `zh-transcribe` 示例 exe：没有 `-TranscriptFile` 时用它造逐字稿 |
| `-ModelRoot` | 空 | 上面那个示例要打开的模型 bundle（如 `D:\models\vedit\speech-bundle`） |
| `-Language` | `zh` | 交给转写调用的语言 |
| `-Seconds` | `10` | 时间线长度，也是导出的判据中心（9.5–10.5 s） |
| `-Width` / `-Height` | `1280` / `720` | 工程画幅（默认 1080p 的导出在这台机器上没必要） |
| `-TimeoutSec` | `600` | 单次等待上限（一次调用等到回包，或导出等到结束事件） |
| `-PrependFfmpegBin` | 关 | 默认缺 `D:\concat-deps\ffmpeg\bin` 直接报错，给这个开关才自动补 |
| `-Help` | | 打印用法，退出 0 |

输出与退出码：

```
[STEP] <name> <PASS|FAIL|SKIP> <判据与实测值>
...
[RESULT] stated=PASS|FAIL skipped=N
```

- 退出码 `0`：每步都 PASS。
- 退出码 `1`：至少一步 FAIL。
- 退出码 `2`：没有 FAIL，但有 SKIP（能力未就绪）。**SKIP 永远显式**，不是静默通过。
- `stated` 是 FAIL 当且仅当有 FAIL；`skipped` 是 SKIP 的步数。今天这一版给了 `-TranscriptFile`
  跑出来是 `stated=PASS skipped=1`（只剩 transcribe），退出码 2；不给它、也不给
  `-ZhTranscribe`/`-ModelRoot` 时是 `skipped=2`。

脚本自己起的两个 API 会话：第 1 步一个进程（这样退出码和引擎日志都属于这一步），
其余步骤一个进程。会话里按行写 JSON-RPC、按行读回包，事件顺便收着；等待都有上限，
超时就把进程杀掉并报 FAIL。

中间产物只落在 `-Out`；唯一的例外是工程一旦 `project.open`，`concat-cli` 会把这个临时
工程记进它自己的最近列表（`%APPDATA%\app.concat.editor`），和窗口打开一个工程时一样。
临时工程结束时会被下一次跑删除，最近列表里留下一条指向已删目录的条目，无副作用。

## 每一步的判据

`[STEP] setup` 是任务书四步之外的第五行：它把素材导入、放到时间线上、把时间线裁到
`-Seconds`，是第 3、4 步的前提，所以单列一行而不是藏在别的步骤里。

| 步骤 | 判据（全部要满足） | 现状 | 失败时最可能的原因 / 已知坑 |
|---|---|---|---|
| `open` | ① `project.create` + `project.open` 都有回包且无 `error`；② `result.project` 非空、带至少一条 sequence；③ CLI 退出码 0；④ `<ProjectDir>\concat.json` 落盘；⑤ **另一个进程`project.open` 同一目录被拒绝且点名持有者**（`is open in another Concat process`）；⑥ 引擎日志里**没有**提到这个工程的 `WARN`/`ERROR` | 现在就能跑 | `project` 为 null 或缺 sequence → 契约/序列化变了；`refused` + "is held by a window" → 那个工程被窗口或另一个进程占着（关闭它，或换 `-ProjectDir`）；退出码 −1073741515（`0xC0000135`）→ PATH 上没有 `D:\concat-deps\ffmpeg\bin`，脚本开头就会发现；⑤ 没过说明锁没拿到（例如目录不可写，`LockError::Io` 被当成"不锁也能开"），这时**确实没有证明它开着**，报 FAIL |
| `setup` | ① `media.probe` 报出的时长 ≥ `-Seconds + 0.5`；② `media.import` 给出 `createdId`；③ `addClipAtFirstFree` 给出 clip id；④ 裁剪后时间线长度与 `-Seconds` 相差 ≤ 0.05 s | 现在就能跑 | 素材太短（下面「素材」一节）；素材编码这台 FFmpeg 解不了；时间线长度算错 → `trimClip` 的 `delta` 是负秒数，`edge` 取 `end` |
| `transcribe` | ① `models.list` 里有 `downloaded=true` 的转写模型（否则 SKIP）；② 方法存在（`unknown variant` → SKIP）；③ 拿到 `captions.done` 且 `segments` 非空；④ 每段都有 `start`/`end` 且 `end > start` | SKIP（本机 0 个已下载模型） | 方法不存在 → SKIP（不是 FAIL）；`model tiny is not downloaded` → SKIP；`busy` → 上一次转写还没收尾（脚本每步都有超时，正常不会）；超时/无回包 → FAIL。注意 `captions.transcribe` 跑的是 `concat-speech` 的 whisper 模型，不是 3.4 交付的 `vedit-speech` 中文链 |
| `silence` | ① 第 2 步 PASS（否则级联 SKIP）；② 能拼出逐字稿与包络（拼不出则 SKIP 并点名缺哪一半）；③ 方法存在（`unknown variant` → SKIP）；④ 候选数 > 0；⑤ 每个候选 `endMs > startMs`、`endMs` 不超过素材时长、`suggested` 落在自己的 `source` 里、`breath` 带 `energyDb`；⑥ **不跨句**：每个候选的 `source` 覆盖的句子数 ≤ 1（用返回体的 `identity.sentences` 逐句算重叠），`sentence` 索引在范围内 | 3.5 已交付，现在就能跑 | 方法不存在 → SKIP；`the transcript cannot be analysed` → 逐字稿的时间不是时间、或逆序，报错点名第几个字符；`the energy envelope cannot be used` → 包络点乱序或含 NaN，报错点名第几个点；候选数 0 → 输入里真的没有超过阈值的空隙，**这是 FAIL 而不是 SKIP**，空数组不得冒充"没有气口" |
| `export` | ① `export.done` 事件（或 `export.failed` 即 FAIL）；② 输出文件存在且 > 100 KB；③ `ffprobe` 量出时长落在 9.5–10.5 s；④ 打印分辨率/编码（`ffprobe` 的 `codec_name,width,height,pix_fmt`，只记录不断言） | 现在就能跑 | 超时 → FAIL 并打印最后一次 `export.progress`；`busy` → 上一个导出还占着；`0xC0000135` 同上；`export.failed` 里带 `cancelled` 说明被取消了 |

### `silence` 发的两个输入，以及为什么是调用侧拼

`speech.candidates` 是**纯函数**：输入是逐字稿（字级时间）与可选的能量包络，输出是候选。它
不解码音频、不开模型、不写盘——所以在 API 这一层没有任何"从 clip 拿 PCM"的路径，也不需要
（`concat-api` 没有 `concat-media` 依赖，加它会把解码器拖进只回答"哪里有空隙"的方法里）。
两个输入于是由调用侧拼好、随请求递过去，响应把两者的身份原样回声，好让两次运行能逐字段比对。

逐字稿按以下顺序拼，拼得出哪个就用哪个，都不行就 SKIP 并说清楚：

1. `-TranscriptFile <json>`：形状就是 API 的 `transcript`，`vedit-speech` 的
   `zh-transcribe --json` 写出来的就是它；
2. `-ZhTranscribe <exe> -ModelRoot <bundle>`：脚本自己跑 3.4 的示例，在 `-Out` 里造一份；
3. 第 3 步的 `captions.done` segments：把每段的字均摊到该段区间，`timing` 标 `coarse`。

包络由本机 FFmpeg 量（也可以 `-EnvelopeFile` 递入），10 ms 一块的 RMS，单位 dBFS：

```
ffmpeg -v error -nostdin -i <素材> -map 0:a:0 \
  -af "aresample=16000,asetnsamples=n=160:p=0,astats=metadata=1:reset=1,\
       ametadata=mode=print:key=lavfi.astats.Overall.RMS_level:file=astats.txt" \
  -f null -
```

`astats` 对整块数字静音会打 `-inf`；脚本把它写成 `vedit-audio` 自己的地板 `-120 dBFS`，否则一个
非有限数会让 API 拒掉整个包络（它会点名第几个点，这是故意的）。

两个输入都是**源时间毫秒**（与逐字稿同一时钟），不是帧号。

## 为什么第 3 步现在仍然 SKIP，而第 4 步不再跟着 SKIP

- **第 3 步仍然 SKIP，但原因换了。** 3.4 已交付（`vedit-speech`，中文两张 ONNX 图），但
  `captions.transcribe` 走的是 `concat-speech` 的 whisper 路径，而 `models.list` 在这台机器上报
  **0 个已下载**的转写模型；运行时下载不在本脚本的职责里（不联网）。所以第 3 步照旧 SKIP。
- **第 4 步不再挂在第 3 步上。** 3.5 刚落地，而它的输入可以由文件或由 `zh-transcribe` 直接提供，
  所以一个没有下载任何 whisper 模型的机器也能把气口链路跑通：`-TranscriptFile`（或
  `-ZhTranscribe`+`-ModelRoot`）加 FFmpeg 量的包络就够。只给默认参数时（既没有文件也没有示例
  exe）它仍然 SKIP，并在原因里写明三个输入都没拿到。

SKIP 的条件都写在 `[STEP] ... SKIP <原因>` 里：模型没下载、方法不存在、上游步骤 SKIP、
输入拼不出。放在 `[RESULT]` 里的数字就是这些 SKIP 的步数。

## 素材从哪来

默认不下载任何东西，用本机 FFmpeg 现造一个 15 秒的小素材（看图 + 440 Hz 正弦）：

```powershell
D:\concat-deps\ffmpeg\bin\ffmpeg.exe -y -hide_banner -loglevel error `
  -f lavfi -i "testsrc2=size=640x360:rate=30:duration=15" `
  -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=15" `
  -c:v libopenh264 -pix_fmt yuv420p -c:a aac -b:a 96k -shortest `
  zh-smoke-source.mp4
```

用 `libopenh264` 而不是 `libx264`：`D:\concat-deps` 里这套是 BtbN 的 **LGPL** 共享版，
没有 x264/x265。640×360 是偶数尺寸（`libopenh264` 要求），产物约 3.9 MB，
10 秒 1280×720 的导出约 2.6 MB——都远超 100 KB 的判据。

仓库里现成的素材都不能直接用：`assets/templates/dashi-*-zh/assets/background.mp4` 只有
8 秒（比 10 秒判据短），`src/crates/concat-media/fixtures/*.mp4` 只有几 KB 的构造样本。
要验真实中文口播，就 `-Media <那条素材>`；素材短于 `-Seconds + 0.5` 会明确 FAIL 在 `setup`。

## 已知的 Windows 环境坑

完整清单在 `docs/windows-build.md`；这一节只列这个脚本会踩到的几条：

1. **`0xC0000135`（`STATUS_DLL_NOT_FOUND`）。** 开发构建不把 FFmpeg 的 DLL 拷到
   `concat.exe` 旁边，靠 `D:\concat-deps\ffmpeg\bin` 在 PATH 上。脚本开头就查这一条，
   缺了直接报错退出 1（否则后面每一步都只是"进程立刻死了"）。`docs/windows-build.md`
   的 "Nothing at launch: `0xC0000135`" 一节。
2. **PowerShell 5.1 没有 .NET Core 的那几个 API。** `ProcessStartInfo` 在这里**没有**
   `StandardInputEncoding`（写进 stdin 的编码跟着控制台代码页走，中文路径会被写坏），
   所以脚本把每一行 JSON 里的非 ASCII 字符转成 `\uXXXX` 再写——同一份 JSON，不需要
   两端约定编码。`ArgumentList` 和 `Process.Kill(bool)` 同样不存在，脚本用
   `Arguments` 字符串和 `Kill()`。`docs/windows-build.md` 的 "Windows PowerShell 5.1 has
   no `ArgumentList` and no `Kill(bool)`" 一节。
3. **`Start-Process -PassThru` 的 `ExitCode` 是空的**，除非进程退出后刷新对象。脚本不用
   `Start-Process`，直接用 `System.Diagnostics.Process`，退出码从 `ExitCode` 读。
4. **MSVC 的偶发编译错误。** 本次为跑这个脚本新构建 `concat-cli` 时，
   `whisper-rs-sys` 的 cmake 构建挂过一次：
   `ggml-cpu.c(1,1): error C1056: 无法更新 …obj 中的时间日期戳字段`，没有任何真正的编译
   诊断。重跑即过（这次把 `CARGO_BUILD_JOBS` 从 8 降到 4）。`docs/windows-build.md`
   的 "A cc-rs flake in `concat-stretch`" 一节是同类现象：先重跑，再找原因。
5. **磁盘。** `src\target` 在 `quick` profile 下已经 17 GB 量级；每次跑脚本留下的
   `-Out` 目录约 7 MB（素材 3.9 MB + 10 秒成片 2.6 MB + 工程），默认在 `%TEMP%`，
   脚本不会自己删。

## 3.5 的实测（2026-12-06，这台机器）

一、先把两个输入做出来（都是可粘贴的）：

```powershell
. D:\concat-deps\build-env.ps1

# (a) 3.4 的中文链写出逐字稿：形状就是 API 的 `transcript`
cd D:\code\worktrees\concat\orch-migrate-vedit-features-to-concat-3.5\src
cargo run --profile quick -p vedit-speech --example zh-transcribe -- `
  --root D:\models\vedit\speech-bundle `
  --wav ..\experiments\model-ab\fixtures\sample.wav `
  --json D:\concat-deps\work-3.5\transcript.json

# (b) 能量包络：10 ms 一块的 RMS，dBFS
D:\concat-deps\ffmpeg\bin\ffmpeg.exe -v error -nostdin `
  -i ..\experiments\model-ab\fixtures\sample.wav -map 0:a:0 `
  -af "aresample=16000,asetnsamples=n=160:p=0,astats=metadata=1:reset=1,ametadata=mode=print:key=lavfi.astats.Overall.RMS_level:file=astats.txt" `
  -f null -
```

二、跑冒烟（-TranscriptFile 把 (a) 的结果递进去，包络由脚本自己量）：

```
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\windows-zh-smoke.ps1 `
  -Media ...\experiments\model-ab\fixtures\sample.wav -TranscriptFile D:\concat-deps\work-3.5\transcript.json

[STEP] open PASS project=zh-smoke sequences=tl1 concat.json=138B exit=0 log=6 lines, no WARN/ERROR naming it; a second process was refused it
[STEP] setup PASS media=20.000s id=m6 clip=c7 timeline=10.000s
[STEP] transcribe SKIP no transcriber model is downloaded (models.list: 6 known, 0 downloaded); 3.4's zh chain lives in vedit-speech and is not what captions.transcribe runs, and this run downloads nothing
[STEP] silence PASS candidates=11 (pause=5 silence=6), transcript=file D:\concat-deps\work-3.5\transcript.json, envelope=ffmpeg astats, measured here; first silence 770-1130 ms suggests 830-1070; every candidate lasts, stays inside the media, and covers at most one sentence
[STEP] export PASS export.done says 1280x720; file=268293 B > 102400 B; duration=10.000s in 9.5-10.5 s; stream=h264,1280,720,yuv420p

[RESULT] stated=PASS skipped=1     (exit 2)
```

`silence` 从 3.4 那一版的 SKIP 变成了 PASS，`-SilenceMethod` 也换成了真实方法名
`speech.candidates`；剩下的唯一 SKIP 是第 3 步，因为这台机器一个 whisper 模型也没下载。

## 本次实测（3.4 那一版，2026-12-06）

```
> . D:\concat-deps\build-env.ps1
> cargo build --profile quick -p concat-cli      (src\, CARGO_BUILD_JOBS=4)
> powershell -NoProfile -ExecutionPolicy Bypass -File scripts\windows-zh-smoke.ps1

windows-zh-smoke: the Chinese speech four-step smoke test
  concat-cli : D:\code\concat\src\target\quick\concat-cli.exe
  out        : D:\Temp\concat-zh-smoke-20261206-210951

  window     : D:\code\concat\src\target\quick\concat.exe (237,464,064 bytes)
  media      : generating D:\Temp\concat-zh-smoke-20261206-210951\zh-smoke-source.mp4
  media      : D:\Temp\concat-zh-smoke-20261206-210951\zh-smoke-source.mp4 (3,944,812 bytes)
  project    : D:\Temp\concat-zh-smoke-20261206-210951\project\zh-smoke

[STEP] open PASS project=zh-smoke sequences=tl1 concat.json=138B exit=0 log=6 lines, no WARN/ERROR naming it
[STEP] setup PASS media=15.000s id=m6 clip=c7 timeline=10.000s
[STEP] transcribe SKIP no transcriber model is downloaded (models.list: 6 known, 0 downloaded); the zh backend lands with 3.4 (ONNX export of the ModelScope weights) and this run downloads nothing
[STEP] silence SKIP depends on transcribe (which was SKIP); no candidates are invented
[STEP] export PASS export.done says 1280x720; file=2618550 B > 102400 B; duration=10.000s in 9.5-10.5 s; stream=h264,1280,720,yuv420p

kept: D:\Temp\concat-zh-smoke-20261206-210951
[RESULT] stated=PASS skipped=2
```

退出码 2，整轮 3 秒（导出本身约 2 秒：300 帧 1280×720，NVENC）。

反面也跑过：`-Media` 给一条 5 秒素材，`setup` FAIL
（`the media is 5.000 s long; the export is judged at 9.5-10.5 s, so it needs at least 10.5 s`），
后面三步级联 SKIP，`[RESULT] stated=FAIL skipped=3`，退出码 1。PATH 上缺
`D:\concat-deps\ffmpeg\bin` 时脚本在开头就停，退出码 1。

## 第 1 步：锁是真判据，日志不是

任务书要求第 1 步的判据不能只是"退出码 + `result.project` + `concat.json` 落盘 + 日志无
WARN/ERROR"——那几样都是**弱判据**，它们只说明"这个调用回了一句看着对的话"，不说明引擎真的把
工程开着。3.5 加了第四条，是硬信号：

> 第 1 步那个进程还开着工程时，脚本再起一个 `concat-cli api` 进程，
> 对**同一个目录**发 `project.open`。它必须被拒绝，且消息里点明持有者
> （`<path> is open in another Concat process (process N). Close it there first`）。

为什么这比日志行硬：`OpenProjects::claim` 在打开时拿 `lock::ProjectLock`，锁随进程存在而存在、
随进程死亡而释放，所以"被拒绝"不是一句话，是一个 OS 层面被强制的事实；反过来，如果第二个进程
也能打开，那说明锁没拿到（例如目录不可写，`lock::LockError::Io` 会被当成"不锁也能开"），那时
**确实没有任何东西证明它开着**，所以脚本判 FAIL，而不是含糊过关。

日志行这条路走不通，不是没找：**0.2.13 打开工程时不打任何日志**。`concat-api` 里没有一处
`log::*`，`concat-host` 只在文档迁移/损坏时 `WARN`；`concat-cli` 的引擎日志（stderr）启动时只有
build / system / cpu / memory / log / templates 六行。所以"日志里出现 opened"在这个版本上不存在，
不是脚本没读到。

剩下的三条（退出码、`result.project` 带 sequence、`concat.json` 落盘）继续留在判据里，但它们是
**辅助**：单独任何一条都不足以说明打开了，它们只是把"锁被拿到"这个结论细化到具体产物。脚本
不再把"日志里没有 WARN/ERROR"当成打开的证据，只当成"没有报错"的旁证。
