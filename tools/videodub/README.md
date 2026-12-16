# videodub — 翻译配音、封面与投稿物料工具链

`tools/videodub/` 是 Concat fork 的外部 Python 工具链（独立 `pyproject.toml` 与测试），**不侵入 Concat 的 Rust 核心**：不改 `src/**`、`models/manifest.toml`、`assets/**`，也不要求先构建 Concat。它在任何装有 Python 3.12 + `uv` 的机器上独立运行。

管线把一段外文视频或音频变成中文配音成片：`yt-dlp → faster-whisper → 分段修复(fix) → LLM 翻译 → IndexTTS-2.5 克隆音色/继承语气 → Demucs 保留背景乐 → 混音/响度 → 双语字幕 → 双平台文案与横竖封面 → 视频封装`，并支持导出发布包。

分段修复（`fix`）阶段在 ASR 与翻译之间运行：读取 `02_asr.json`（含词级时间 `words`），由 LLM 审阅分段后只做两类操作——`merge` 合并相邻碎段（≤12 秒、≤110 字符）与 `split` 按原文子串拆分长段，时间由代码用词级时间重算并校验；非法操作或 LLM 失败只记 warning，不中断管线，结果写入 `02_segments.json`，翻译阶段优先使用它。

## 依赖与首次安装

项目依赖写在 `pyproject.toml`（`yt-dlp`、`faster-whisper`、`openai`、`pillow`、`numpy`、`soundfile`、`requests`）。首次同步环境：

```powershell
uv sync --directory tools/videodub
```

需要背景乐人声分离（Demucs）时安装可选 extra：

```powershell
uv sync --directory tools/videodub --extra bgm
```

`--no-bgm` 运行不需要 demucs，只保留人声配音。测试依赖在 dev 组（`pytest>=8`）。

## 命令

### 运行完整管线

```powershell
uv run --directory tools/videodub python dub.py run <url|file> [选项]
```

`<url|file>` 可以是本地视频/音频文件，也可以是受支持的 YouTube / B 站 URL。产物写入 `--work-root` 下的视频子目录（默认 `tools/videodub/work/<视频名>/`）；传 `--work-dir <path>` 时直接使用该目录，不再按 `<work-root>/<视频名>` 计算。

#### 机器可读事件（`--events <file>`）

给 `--events <jsonl>` 时，`dub.py run` 在运行开始时清空/新建该文件，每写一行立刻 flush，每行一个 JSON 对象：

| 事件 | 行格式 | 说明 |
|---|---|---|
| 工作目录 | `{"event":"work","path":"<绝对 workdir 路径>"}` | 首行，先于任何阶段事件 |
| 阶段开始 | `{"event":"stage","name":"<name>","state":"start"}` | 每个阶段进入前一行 |
| 阶段完成 | `{"event":"stage","name":"<name>","state":"done","seconds":<float>}` | 阶段结束后一行 |
| 完成 | `{"event":"done","path":"<绝对 final 路径>"}` | 成功收尾的末行，`final` 为成片路径 |

阶段名沿用现有管线：`fetch, asr, fix, translate, tts, assemble, subtitles, trim, burn, materials, covers`（`trim` 仅在 `--trim-silence` 时出现，`burn`/`materials`/`covers` 按选项与输入条件出现）。`tts_failed` 非空而失败的运行只写已发生的阶段事件，不写 `done` 末行（由退出码表达失败）；不传 `--events` 时不创建任何事件文件，stdout 与产物不变。

### 导出投稿包

```powershell
uv run --directory tools/videodub python dub.py export-bundle <workdir>
```

检查工作目录里的成片与横竖封面，结合 `06_materials.json` 写出 `publish.json`（只含相对文件名，供发布流程审阅使用）；缺成片、封面或物料时非零退出并指明缺失文件。

### 环境诊断（`doctor`）

```powershell
uv run --directory tools/videodub python dub.py doctor [--json]
```

检查 `uv`、项目 `.venv`、IndexTTS 目录与 checkpoint（`config.yaml`/`gpt.pth`/`s2mel.pth`）、whisper 模型缓存目录、LLM 网关（对 `{base_url}/models` 做 2 秒探测）、`ffmpeg` 与 `ffprobe`。`--json` 输出 `{"ok": bool, "checks": [{"name", "ok", "detail"}]}`；人类模式逐行打印 `[ok]/[missing] name: detail`。无论缺失项多少，命令都以退出码 0 输出报告，由调用方决定是否继续；Concat 的 Dubbing 面板在预检通过后后台调用它逐项显示。

## 选项（`run`）

| 选项 | 默认 | 说明 |
|---|---|---|
| `--work-root` | `./work` | 输出根目录；每个视频一个子目录 |
| `--work-dir` | 无 | 显式工作目录，覆盖 `<work-root>/<视频名>` 计算 |
| `--events` | 无 | 机器可读 JSONL 事件文件（每行一个 JSON 对象，写后 flush；格式见上文「机器可读事件」） |
| `--lang` | `ZH` | IndexTTS 目标语言代码（`ZH`/`EN`/`JA`/`ES`/`AR`） |
| `--src-lang` | 自动 | 强制 ASR 源语言（如 `en`） |
| `--asr-model` | `large-v3-turbo` | faster-whisper 模型名 |
| `--emo-alpha` | `1.0` | 原句情绪对配音的影响强度 0~1 |
| `--bgm-gain` | `0.45` | 背景乐增益（说话时再 ducking） |
| `--no-bgm` | 关 | 跳过 Demucs 人声分离，只保留配音 |
| `--burn-sub` | 关 | 按 `--subtitle-layout` 烧录单行中文字幕（重编码） |
| `--subtitle-layout` | `overlay` | 烧录字幕布局：`overlay` 直接叠加画面；`bar` 在画面底部加黑边并把字幕居中打在黑边内 |
| `--cookies-from-browser` | 无 | yt-dlp 浏览器 cookies，如 `chrome` / `edge` |
| `--cover-theme` | `tech-grid` | 封面主题，见下节合法值 |
| `--cover-ratios` | `4:3,3:4` | 逗号分隔的封面比例，可选 `4:3`/`3:4`/`16:9`/`9:16` |
| `--no-segment-fix` | 关 | 跳过分段修复的 LLM 调用，`02_segments.json` 写原分段直拷贝（`fixed=false`） |
| `--trim-silence` | 关 | 用纯人声轨 `05_dub.wav` 检测并裁掉内部长静音（保留首尾与边距），重编码成片并重映射两份 SRT |
| `--silence-db` | `-40` | `--trim-silence` 的人声静音阈值（dBFS，-80..0） |
| `--silence-min` | `1.0` | 裁切的最小静音秒数（0.1..60） |
| `--silence-margin` | `0.15` | 每次裁切两端保留的秒数（0..5） |
| `--force-stage` | 空 | 逗号分隔的要重跑阶段：`fetch,asr,fix,translate,tts,assemble,mux,trim,materials`（如 `--force-stage fix` 重跑分段修复） |
| `--force` | 关 | 忽略全部缓存重跑 |
| `--max-segments` | 不限 | 只合成前 N 句（快速试听） |
| `--no-materials` | 关 | 跳过文案与封面生成 |
| `--max-height` | `1080` | 下载视频的最大高度 |
| `--cover-time` | 自动选帧 | 指定封面取帧秒数（保留参数） |

封面主题合法值（非法值解析时报错并列出合法主题）：

- `editorial-dark`：深色胶片压暗 + 白字 + 琥珀 accent
- `clean-light`：浅色卡片 + 深墨字 + 细边线
- `tech-grid`：暗底细网格 + 青色 accent（默认）
- `warm-card`：暖米色底板 + 深棕字 + 圆角相框感

## 产物（`<workdir>/`）

| 文件 | 内容 |
|---|---|
| `final.mp4` | 中文配音成片（原视频流 + AAC 混音；纯音频源则交付 `final.mp3`） |
| `final.mp3` | 纯音频源的配音成片 |
| `subs/zh.srt` | 中文字幕（中文按 28 字/行换行，标点达到行宽 80% 时才优先断） |
| `subs/bilingual.srt` | 中英双语字幕 |
| `subs/zh.single.srt` | 烧录用单行字幕：按显示宽度上限 64 半宽单位（约 32 汉字）生成；超过时优先按标点拆成多段顺序 cue，按显示宽度比例分配原段时间；`trim` 时随其余两份 SRT 一起重映射 |
| `subs/zh.bar.ass` | `--subtitle-layout bar` 烧录时生成的 ASS 文档（显式 PlayRes 与黑边内居中样式） |
| `05_mix.wav` | 混音后的纯音频成品（立体声 44.1k，loudnorm） |
| `05_dub.wav` | 纯配音轨（峰值归一到 0.9，供 `--trim-silence` 做静音检测） |
| `07_trim.json` | 启用 `--trim-silence` 时记录裁切参数、被裁区间与时长统计；`summary.json` 的 `trim` 为同类摘要 |
| `04_tts/seg_*.wav` | 每句的克隆配音（可单独替换/重录） |
| `06_materials.json` | 5 个候选标题、B 站/抖音结构化文案、标签、`covers`、`cover_frames`、来源与参考来源 |
| `cover_4x3.png` | 横版封面 1200×900 |
| `cover_3x4.png` | 竖版封面 1200×1600 |
| `publish.json` | `export-bundle` 导出的投稿包清单（相对文件名） |
| `summary.json` | 各阶段耗时、最终路径、`subtitle_layout`、封面、`tts_failed`、`segment_fix` 摘要等诊断信息 |
| `00_meta.json` / `02_asr.json` / `02_segments.json` / `03_translate.json` / `04_tts/index.json` | 中间元数据、转写（含词级时间）、分段修复结果（`fixed`/`operations_applied`/`warnings`）、翻译与 TTS 索引 |

请求额外比例 `16:9` / `9:16` 时还会产出 `cover_16x9.png`（1920×1080）与 `cover_9x16.png`（1080×1920）。纯音频（无视频轨）输入跳过封面阶段并记录 warning，不产出 PNG。

## 失败语义

- 源路径不存在且不是受支持 URL：明确报错并非零退出。
- 烧录布局：`--burn-sub` 默认 `--subtitle-layout overlay`，使用 `subs/zh.single.srt` 的单行 cue 叠在画面上（超过行宽的字幕已在字幕阶段拆成顺序 cue，不再出现两行叠加）。`bar` 用 ffmpeg 在画面底部补黑边（高约画面高度 14%，取偶像素，1080p 约 152px），输出尺寸变为 `宽 × (高 + 黑边高)`，并用 `subs/zh.bar.ass` 把同一单行 cue 垂直居中烧在黑边内；音轨 copy，成片仍名 `final_subbed.mp4`，`summary.json.final` 照旧指向它。纯音频输入不适用 `bar`。
- `--trim-silence` 只检测 `05_dub.wav` 的内部静音（首尾静音不动，避免裁掉片头/片尾音乐），两端各留 `--silence-margin`；按 `ffprobe` 得到的成片时长生成保留区间，裁完后按裁切映射重写 `subs/zh.srt`、`subs/bilingual.srt` 与 `subs/zh.single.srt`。缓存命中时复用 `07_trim.json` 的裁切区间但每次仍从新鲜生成的 SRT 重新映射；`--force` 或 `--force-stage trim` 重新检测与裁切。不启用 `--trim-silence` 时默认产物与阶段事件完全不变（若工作目录里留有上次的 `07_trim.json`，会从混音重新 mux 未裁剪的 `final` 并移除该标记）。
- 多音字：`zh` 可包含 IndexTTS-2.5 的发音标注 `<文字|读音>`（如 `采样<率|LV4>`，拼音合法值见 IndexTTS `checkpoints/pinyin.vocab`）；TTS 阶段把标注原样交给 IndexTTS，字幕阶段在生成 `subs/*.srt` 时剥掉标注只显示文字。修改 `03_translate.json` 中带标注的句子后删除对应 `04_tts/seg_*.wav` 即可只重合成这些句子。
- 某句配音没有可用 wav（`04_tts/index.json` 中 `exists` 为假或带 `error`）：仍跑完装配/字幕/封面/物料并写出 `summary.json` 保留诊断产物，`summary.json` 的 `tts_failed` 列出失败句子 id，随后 `pipeline.run` 抛 `RuntimeError`，`dub.py run` 以退出码 `1` 结束，输出包含失败 id。有失败句子的运行不会呈现为完整成品。
- fetch / asr / translate 异常直接抛出，不吞错。
- `fix`（分段修复）例外：LLM 调用失败、返回非 JSON 或操作全部非法时不抛异常，写出原分段直拷贝的 `02_segments.json`（`fixed=false`、`operations_applied=0`）并记录 warning，管线继续。

## 环境变量

| 变量 | 作用 |
|---|---|
| `INDEXTTS_DIR` | IndexTTS-2.5 官方仓库与 uv 环境目录（默认 `D:\code\IndexTTS`） |
| `INDEXTTS_CKPT` | IndexTTS 权重目录（默认 `$INDEXTTS_DIR/checkpoints`） |
| `VDUB_WORK` | 默认输出根目录（覆盖 `tools/videodub/work`） |
| `VDUB_WHISPER_DIR` | faster-whisper 模型缓存目录（默认 `D:\models\whisper`） |
| `VDUB_ASR_MODEL` | 默认 ASR 模型名 |
| `VDUB_ASR_DEVICE` | ASR 设备选择（CUDA / CPU） |
| `VDUB_LLM_BASE_URL` | OpenAI 兼容翻译/文案网关地址（覆盖本机默认网关） |
| `VDUB_LLM_API_KEY` | 上述网关的 API key |
| `VDUB_LLM_MODEL` | 上述网关的模型名 |

此外 `FFMPEG` / `FFPROBE` / `UV` 可覆盖可执行文件名。

## 限制与注意

- **单音色**：当前版本全片使用同一克隆音色，多人对话会共用同一声音；分角色需要额外说话人分离。
- **IndexTTS 许可**：权重为 bilibili Model Use License，**仅限非商用**；商用需联系 `indexspeech@bilibili.com`。搬运内容请自行确认授权。
- **显存**：IndexTTS-2.5 (bf16) 加载后约占 7.5 GB 显存，需独占 GPU；与其它常驻 GPU 服务并行会掉进共享内存、速度急剧恶化。
- **翻译与文案依赖 OpenAI 兼容网关**：无可用网关/密钥时翻译阶段会失败；文案 LLM 失败时会自动走本地回退文本（仍满足字数与「原视频：<链接>」约束），但翻译本身不静默回退。
- **首次权重下载**：IndexTTS 辅助模型与 ASR 模型首次加载需要网络（可用镜像）；不要同时启动两个 IndexTTS 进程下载同一缓存。
- **封面渲染离线**：仅依赖本地 Pillow/numpy 与本地字体，不调用网络服务；真实端到端（下载→识别→配音→混音）需要 GPU 与网络，不在离线测试覆盖内。
- **Concat 面板不随带依赖**：Concat 的 Dubbing 面板只是薄桥，Python/`uv`/IndexTTS 权重/ASR 模型/LLM 网关都需本机配置；`doctor` 只做存在性与短探测，不代替真实运行。IndexTTS 权重为非商用许可，不得随安装包分发。
