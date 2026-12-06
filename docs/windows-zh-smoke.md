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
| `-SilenceMethod` | `vedit.silenceCandidates` | **待定名**：契约里还没有这个方法（见下） |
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
- `stated` 是 FAIL 当且仅当有 FAIL；`skipped` 是 SKIP 的步数。今天这一版跑出来是
  `stated=PASS skipped=2`、退出码 2。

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
| `open` | ① `project.create` + `project.open` 都有回包且无 `error`；② `result.project` 非空、带至少一条 sequence；③ CLI 退出码 0；④ `<ProjectDir>\concat.json` 落盘；⑤ 引擎日志里**没有**提到这个工程的 `WARN`/`ERROR` | 现在就能跑 | `project` 为 null 或缺 sequence → 契约/序列化变了；`refused` + "is held by a window" → 那个工程被窗口或另一个进程占着（关闭它，或换 `-ProjectDir`）；退出码 −1073741515（`0xC0000135`）→ PATH 上没有 `D:\concat-deps\ffmpeg\bin`，脚本开头就会发现；`method not found` 不会出现（`project.open` 一定有），真出现说明 `-ConcatCli` 指到了别的二进制 |
| `setup` | ① `media.probe` 报出的时长 ≥ `-Seconds + 0.5`；② `media.import` 给出 `createdId`；③ `addClipAtFirstFree` 给出 clip id；④ 裁剪后时间线长度与 `-Seconds` 相差 ≤ 0.05 s | 现在就能跑 | 素材太短（下面「素材」一节）；素材编码这台 FFmpeg 解不了；时间线长度算错 → `trimClip` 的 `delta` 是负秒数，`edge` 取 `end` |
| `transcribe` | ① `models.list` 里有 `downloaded=true` 的转写模型（否则 SKIP）；② 方法存在（`unknown variant` → SKIP）；③ 拿到 `captions.done` 且 `segments` 非空；④ 每段都有 `start`/`end` 且 `end > start` | **等 3.4** → SKIP | 方法不存在 → SKIP（不是 FAIL）；`model tiny is not downloaded` → SKIP；`busy` → 上一次转写还没收尾（脚本每步都有超时，正常不会）；超时/无回包 → FAIL |
| `silence` | ① 第 3 步 PASS（否则级联 SKIP）；② 方法存在（`unknown variant` → SKIP）；③ 候选数 > 0；④ 每个候选 `end > start` 且 `end` 不超过素材时长 | **等 3.5** → SKIP | 契约里现在没有任何静音/气口方法，所以默认名 `vedit.silenceCandidates` 一定回 `unknown variant`；3.5 落地后按它真实的名字传 `-SilenceMethod`，判据里的"不跨句"要在那时按返回体确认（脚本现在把句子区间一起发过去，见下） |
| `export` | ① `export.done` 事件（或 `export.failed` 即 FAIL）；② 输出文件存在且 > 100 KB；③ `ffprobe` 量出时长落在 9.5–10.5 s；④ 打印分辨率/编码（`ffprobe` 的 `codec_name,width,height,pix_fmt`，只记录不断言） | 现在就能跑 | 超时 → FAIL 并打印最后一次 `export.progress`；`busy` → 上一个导出还占着；`0xC0000135` 同上；`export.failed` 里带 `cancelled` 说明被取消了 |

`silence` 这一版发给后端的是 `{path, clipId, sentences:[{start,end}, ...]}`：
句子区间来自第 3 步的 `captions.done`，这样 3.5 落地时"不跨句"能在同一份输入下判断。
返回体脚本按"`result` 里第一个数组属性、每项有 `start`/`end`"来读——这是**待定契约**，
3.5 落地时应按真实形状收窄，并在这里更新。

## 为什么第 2、3 步现在必然 SKIP

- **3.4 还没交付。** 中文转写要接的是 ModelScope 上的 PyTorch 权重，而引擎里跑 ASR 的
  路径是 `ort` 载 **ONNX 图**（`src/crates/*` 里 ONNX Runtime 是构建期依赖，
  `D:\concat-deps\onnxruntime-win-x64-1.28.0`）。ONNX 导出这一步还没做，所以这台机器上
  没有任何可用的中文转写后端。`models.list` 现在报 6 个转写模型、**0 个已下载**——
  运行时下载模型不在本脚本的职责里（不联网），所以第 3 步在下载之前就 SKIP。
- **3.5 依赖 3.4。** 气口/静音候选是"在逐字稿的句间找静音"，没有逐字稿就没有候选。
  更重要的是：契约里现在根本没有这个方法名，`concat-api/src/contract.rs` 的
  `reply_schema` 里没有、`Request` 的 `oneof` 里也没有，所以任何名字都会回来
  `unknown variant ...`。脚本把这种情况判成 SKIP（能力未就绪）而不是 FAIL，
  并且**不伪造候选**。

SKIP 的条件都写在 `[STEP] ... SKIP <原因>` 里：模型没下载、方法不存在、上游步骤是 SKIP。
放在 `[RESULT]` 里的数字就是这些 SKIP 的步数。等 3.4 落地，第 3 步会因为
"有已下载的多语种模型"而真的跑一遍；3.5 落地时改 `-SilenceMethod` 即可。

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

## 本次实测（2026-12-06，这台机器）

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

## 与任务书的一处偏差（写在明处）

任务书要求第 1 步的判据包含"日志里出现工程打开相关行"。这一版做不到，因为
**0.2.13 打开工程时不打任何日志**：`concat-api` 里没有一处 `log::*`，`concat-host` 只在
文档迁移/损坏时 `WARN`。`concat-cli` 的引擎日志（stderr）在启动时只有 build / system /
cpu / memory / log / templates 六行。

所以脚本的第 1 步改成三条可观测判据，并且都在 `[STEP] open` 的明细里：退出码、
`result.project`（含 sequence）、以及 `<ProjectDir>\concat.json` 真的落盘；日志这一条
反过来查——**没有**提到这个工程的 `WARN`/`ERROR`。等哪天打开工程有了解析行
（例如 `project: opened …`），在这一行加回正则匹配即可，判据不会变松。
