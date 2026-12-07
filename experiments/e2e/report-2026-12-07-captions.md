# 字幕随裁剪重计时端到端验收 — 2026-12-07（任务 2.2）

任务：`connect-editorial-actions` 2.2（字幕随裁剪重计时 e2e）。这是一次**验收运行**：
`experiments/e2e/run.ps1` 新增 `captions` 一步，把「字幕轨随 `editorial.cut` 重计时」这条此前
没被跑到過的判据放到真机上跑一遍。`src/**` 一行未改，改动只在 `experiments/e2e/**`。

```
Conclusion: 六步全 PASS，exit 0，skipped=0，整轮 95.666 s
            — 字幕轨在 cut 之前用同一份逐字稿落下（63 字 -> 8 条 cue），气口裁剪后 8->8 条、
              每条 cue 与它所说的字的语音时间偏差 worst 0.0 ms（容差 1 帧 = 33.3 ms）；
              字范围裁剪（字符 8..21，共 14 字）后 8->7 条，被删的 14 个字在任何 cue 里都不再出现，
              两两不重叠，偏差仍 worst 0.0 ms；
              反向自检 -BreakCaptions 把最后一条 cue 截短 200 ms，这一步按预期 FAIL 并点名 c15 / 200.0 ms
```

## 怎么跑的

```powershell
# 冷构建本 worktree 的两个二进制（profile quick，CARGO_BUILD_JOBS=2）
powershell -NoProfile -ExecutionPolicy Bypass -File D:\concat-deps\build-e2e-2.2.ps1

# 正跑，与反向自检各一次
powershell -NoProfile -ExecutionPolicy Bypass -File D:\concat-deps\run-e2e-2.2.ps1 -Out D:\concat-deps\e2e-2.2\run3
powershell -NoProfile -ExecutionPolicy Bypass -File D:\concat-deps\run-e2e-2.2.ps1 -Out D:\concat-deps\e2e-2.2\break1 -Extra '-BreakCaptions'
```

- worktree：`D:\code\worktrees\concat\connect-editorial-actions-2.2`
- 分支：`orch/connect-editorial-actions/2.2`
- 二进制：`src\target\quick\concat-cli.exe`（48,800,768 B）、`src\target\quick\examples\zh-transcribe.exe`
  （839,168 B），profile `quick`、MSVC 14.50.35717；本 worktree 冷构建约 24 分钟（中途被终端重启打断过一次，
  增量重跑 180 s 补齐），未触发 swap
- 产物：正跑 `D:\concat-deps\e2e-2.2\run3`，反向自检 `D:\concat-deps\e2e-2.2\break1`，
  各带 `steps.json`
- `run-e2e-2.2.ps1` 只是 dot-source `build-env.ps1` + 把 `%FFMPEG_DIR%\bin` 放到 PATH 前面，
  再用固定参数调 `run.ps1`；`run.ps1` 本身不依赖这些包装脚本
- 本次 worker 由 `hc` 启动，orch 的 spawn 与 lease 层未参与（与 3.4/3.5/4.1/4.5 同一条已记账的偏差）

正跑退出码 **0**，`[RESULT] stated=PASS skipped=0`。

### 六条 [STEP] 行（原样）

```
[STEP] material PASS short=20.000s sha256=8525e2b95a491ea7 16kHz mono pcm_s16le; long=160.000s sha256=1c0053ff54beb8aa (the recorded long clip); wrap=20.000s h264,640,360,yuv420p + a:0  t=1.421
[STEP] transcribe PASS short: worst 20.0 ms of 100.0 ms (54/54 within 50 ms), 63 chars / 2 sentences / 63 tokens, punctuation 9, timings cold 3.43 s / bare 1.21 s / chain 1.15 s / hot 1.24 s; long: exit 0, 492 chars / 23 sentences  t=87.611
[STEP] candidates PASS short 11 (pause=5 silence=6); precision 1.00 recall 1.00; two runs identical True; sentences 2, chars 63; long 89 (pause=35 silence=54) in 0.114 s  t=3.190
[STEP] cut PASS 11 candidates -> 11 cuts, 20.000 s -> 18.180 s (removed 1.820 s); 35 commands in one batch; canUndo true; one undo back to 20.000 s with canUndo False and canRedo True; put back with edit.redo -> 18.180 s  t=0.132
[STEP] captions PASS short 8->8 cue(s) across 11 silence cut(s), worst 0.0 ms of 33.3 ms; a cut of characters 8-21: 8->7 cue(s), worst 0.0 ms, deleted characters absent in every cue, overlaps 0  t=0.165
[STEP] export PASS 1268748 B, sha256 dbfbda3b15ebeac6; 10.000 s +/- 1 frame, 640x360 h264 yuv420p; 300 frames in 2.649 s  t=2.877
```

`cut` 这一步的 batch 从 4.5 那次报告的 22 条命令变成 35 条：字幕轨在 cut 之前就落下了，这一刀
多了「搬 cue、截 cue、改 cue 的字」的那些命令。

### 字幕这一步的 [NOTE]（原样）

```
[NOTE] captions: 8 segment(s) of the transcript placed as 8 cue(s) over the wrapped clip, before the cut
[NOTE] captions: short project 8 cue(s) before -> 8 cue(s) after 11 cut(s) that took 0 character(s) out (none); worst cue-to-speech gap 0.0 ms, residual 0, overlaps 0
[NOTE] captions: the short project's cut is silence, so 0 of 8 cue(s) went with it; the count clause is judged where characters are cut, below
[NOTE] captions: the character cut takes characters 8 to 21 ('想跟大家聊聊口播剪辑那个我们'), 20.0 -> 16.32 s, 7 cue(s) changed
[NOTE] captions: captions project 8 cue(s) before -> 7 cue(s) after a cut of 14 character(s) ('想跟大家聊聊口播剪辑那个我们'); the cut's own cuts[].text says 想跟大家聊聊口播剪辑那个我们; worst cue-to-speech gap 0.0 ms, residual 0, overlaps 0
[NOTE] export: trimming c19 (lane t2) by 1.230 s moved the timeline by 0.060 s, because a clip that ends further along holds it
[NOTE] export: the timeline is 10.000 s after 2 tail trim(s) and 4 whole clip(s) taken out
```

## 字幕这一步判了什么

- **cue 从哪来**：`captions.list` 不接受「一条 cue 说的是哪些字」这种问题，只给时间与文本；而
  「字幕对不对」必须拿字来对。所以 cue 由脚本自己切：`transcribe` 步那份
  `<-Out>\transcript-20s.json` 的 63 个字，**8 个一组**（`$script:CueChars`），每组一个
  `{start: 首字 startMs/1000, end: 末字 endMs/1000, text: "这 8 个字"}`，不带 `words`。
  concat-api 的 `resplit` 把不带 words 的 segment 原样落成一条 cue，于是「一条 cue 说的是哪些字、
  这些字在逐字稿里的哪一段」在调用侧就是确定的。63 字 -> 8 条，末条含尾部的 3.2 s 静音。
- **落字的位置**：`captions.place` 在 `cut` **之前**跑，落在 `addClipAtFirstFree` 之后的同一个
  候选 setup 块里，所以 `editorial.cut` 那一刀是带着字幕轨剪的。它自己的失败不进 `candidates`
  步（那一步的五条判据一个字没动），只记进 `$script:CaptionWhy`，由 `captions` 步点名。
- **判据 ①「cue 覆盖它所说的字」**：字的语音时间按这一刀自己的 `plan.cuts[]`（秒）搬到裁剪后的
  时间轴上——剪掉的时长按 `min(t, hi) - lo` 逐窗扣掉，和 `trimmed_to` 同一个算式——然后要求
  cue 的 `[start, end)` 包住整段的 **run**（首字搬后的开始、末字搬后的结束）。容差 1 帧
  （33.3 ms @30fps）：cue 的边界落在帧上，字幕对上语音最多也只能到帧的精度。逐字比 `from -
  cueStart` 是错的——中间那些字本来就起在 cue 里面——这一点本轮踩到过，见下节。
- **判据 ②「被删的字不在任何 cue 里」**：按**位置**判。先在字的量上取这一刀 `cuts[]` 覆盖到的
  字（有长度的字按区间相交，标点这种零长度的字按瞬间落在 `(lo, hi]` 内），再拿这些字在逐字稿
  里的**下标**去查还有没有 cue 写着它们；同一个字在别处出现不算残留。
- **判据 ③「条数减少」只在字范围裁剪上判**：气口裁剪剪的是静音，`suggested` 落在两个字的空隙
  里，一个字符都不带走，cue 只会被搬早/截短，不可能整条消失。所以另开一个 `e2e-captions` 工程
  （同一个 `wrap-20s.mp4`、同一份逐字稿、同一批 cue、linkage 关），用
  `editorial.cut {by:"chars", from:8, to:22}`（`to` 含，实际剪掉字符 8..21 共 14 个）剪掉一整段
  字：8 -> 7 条，被删的 14 个字 0 残留，两边的 cue 贴回自己的语音（worst 0.0 ms）。短素材工程
  那一刀照旧按气口候选剪，两条证据都进 `steps.json`。
- **判据 ④「cue 两两不重叠」**：按 `start` 排序后相邻两条不得重叠（> 1 ms 才算）。

`steps.json` 的 `captions.numbers` 记着这一步的每一条账：`short_before`、`short_after`、
`short_cuts`、`short_deleted_chars`、`short_worst_ms`、`short_residual`、`short_overlaps`、
`chars_from`、`chars_to`、`cut_before`、`cut_after`、`cut_deleted_chars`、`cut_deleted_text`、
`cut_worst_ms`、`cut_residual`、`cut_overlaps`、`cues`、`tolerance_ms`、`frame`、`self_check`、
`project`（另有 `short_worst_cue`、`cut_worst_cue` 两个被点名的 cue）。

## 双向证据

`-BreakCaptions` 不进默认路径，是这一步自己的反向自检：`e2e-captions` 工程里最后一条 cue 用
`trimClip {edge:"end", delta:-0.2}` 截短 200 ms，然后重读 `captions.list` 再量一遍，**这一步必须
FAIL**：

```
[NOTE] captions: -BreakCaptions shortens cue c15 11.170-14.385 s by 200 ms and the step has to fail
[STEP] captions FAIL the reverse self-check -BreakCaptions shortened cue c15 by 200 ms, and cue c15 效果反而更好。 no longer holds its speech: 200.0 ms past the cue, one frame is 33.3 ms
[RESULT] stated=FAIL skipped=0 t=87.468        (exit 1)
```

即：判据不是「只要跑完就算过」，它明确知道自己被破坏、点名哪条 cue、差多少毫秒，量出来的
200.0 ms 与塞进去的 200 ms 一致。同一轮的 `material`/`transcribe`/`candidates`/`cut`/`export`
都还是 PASS，只有 `captions` FAIL——这一步的失败不牵连别的步。

## 本轮修掉的四处脚本自身问题

都在 `experiments/e2e/run.ps1` 里，`src/**` 未动；每一处都是先被真机跑挂，再改，再复跑：

1. **`segments` 发成了 `[[{…}]]`**。`New-CaptionSegments` 用 `return , $array` 保住单条 segment
   不被 PowerShell 摊平，调用侧又写了 `@(...)`，于是 JSON 里 `segments` 是嵌套一层的数组，API
   回 `invalid invalid type: map, expected f64`。第一次真机跑（`run1`）就挂在这里。
2. **`$before` 把参数 `$Before` 遮蔽了**。重叠检查的循环里用 `$before` 当「前一条 cue」，
   PowerShell 变量名大小写不敏感，返回对象的 `Before = @($Before).Count` 读到的是最后一条 cue，
   于是「8 条 cue 之前」被记成 1 条（`run2` 的 `short_before=1`）。改成 `$earlier`，并在函数
   开头就把条数取下来。
3. **偏差按字算而不是按 run 算**。原来的式子对每个字比 `from - cueStart`，中间那些字天生起在
   cue 里面，于是每条 cue 都「差」1.4–3.2 s（`run2` 的 8 条 FAIL）。改成拿整段 run 搬后的
   `[from, to]` 与 cue 的 `[start, end)` 比。
4. **`export` 的收尾裁剪遇到砍不动的 clip 就直接 FAIL**。原来要求「砍下来的时长必须等于要的
   时长」，字幕轨在时间线上之后这个前提不成立：`editorial.cut` 搬过、改过字的 cue 不再跟着画面
   走（`follow_heard` 把这一批自己动过的 cue 当手动摆放的，`heard = None`，不再重排），所以把
   画面 clip 砍短不会再顺带带走它后面的 cue。`run2` 挂在
   `trimClip of c19 took 0.060 s off, and 1.230 s were asked for`。现在：砍下来少了但动了，就继续
   下一圈（下一圈挑的会是被露出来的那条）；一点都砍不动的整条拿掉。判据仍然是「时间线正好
   10.000 ± 0.001 s」，正跑与反转跑都回到 10.000 s。

前三处是我这边对 API 形状与 PowerShell 语义的错，第四处是字幕轨存在后 `export` 步的真实新情况，
两者都记在这里而不是埋进代码。

## 没有覆盖的

- **导出的画面里字幕文字有没有真的烧上去**：只判了时间线、时长、编码、分辨率、文件大小与
  帧数，没有对导出的 300 帧做 OCR 或像素比对。「字幕在时间线上且被裁剪重计时」是本轮的判据，
  「字幕在像素上」不在。
- **`plan.captions[]`**：`editorial.cut` 的回包里自带 `{was, now, removedChars, start, len, gone}`。
  脚本没有拿它和自己算的账互相对照（两边是同一个算式的另一种实现），只用自己算的。
- **`captions.import`（.srt 导入）造出来的字幕轨**没有走到；本轮只走 `captions.place`。
- **长素材（160 s）没有字幕轨**，它的两步判据照旧只有「退出码 0、候选数 > 0」。
- **`words` 带时间的 segment**（由 `resplit` 按样式重排的那种）没有走到；本轮全部是不带 `words`
  的 segment，一条 segment = 一条 cue。
- 本轮 `export` 步把尾部的 cue 整条拿掉了（4 条整条移除里有 cue），所以导出的最后约 1.2 s
  没有字幕——这是时间线被裁到 10 s 的必然结果，不是缺陷，但值得记一笔。

## 偏差与声明

1. 改动只在 `experiments/e2e/**`（`run.ps1`、`README.md`、本报告），`src/**` 未改，`openspec`
   状态由 planner 写回，本 worker 未跑 `task done` / `task evidence`。
2. `export` 步的**循环语义**改了（第 4 条），判据文本没变。这是为了让 `captions` 的加入不把
   一个本来绿着的步骤弄红；同样是「时间线正好 10.000 s」的证据，收集方式不同。
3. 构建环境：`CARGO_BUILD_JOBS=2`（16 GB 机器，默认 10 个 rustc 会进 swap）。本 worktree 冷构建
   被终端重启打断一次，旧 wrapper 被杀但 cargo 仍在跑；随后的增量重跑 180 s 补齐，产物与
   `cargo build --profile quick` 正常结束一致（`BUILD OK` + 两个二进制的尺寸）。
4. 机器可读对账：`D:\concat-deps\e2e-2.2\run3\steps.json` 与 `break1\steps.json`。
5. 本轮没发现 `src/**` 的 bug，因此没有「发现但不修」的条目。
