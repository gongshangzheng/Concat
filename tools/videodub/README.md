# VideoDub — 视频翻译 + 音色/语气克隆配音管线

把英文（或任意语言）视频/音频变成中文配音版本：**yt-dlp → faster-whisper → LLM 翻译 → IndexTTS-2.5（克隆原声 + 继承原语气 + 语速对齐）→ Demucs 保留背景乐 → 混音/响度 → 字幕 + 投稿物料**。

## 目录

| 路径 | 作用 |
|---|---|
| `D:\code\IndexTTS` | IndexTTS-2.5 官方仓库 + uv 环境 + 权重 (`checkpoints/`, 5.1 GB) |
| `tools\videodub` | 本管线（uv 项目，独立于 Concat Rust 核心） |
| `tools\videodub\work\<视频>` | 每个视频的中间产物与成品 |
| `D:\models\whisper` | faster-whisper 模型缓存 |

## 用法

```powershell
uv run --directory tools/videodub dub.py run "https://www.youtube.com/watch?v=XXXX" --cookies-from-browser chrome
```

本地文件也可以直接跑（会走完整流程，只是不下载）：

```powershell
uv run dub.py run "D:\videos\test.mp4" --no-materials
```

常用选项：

| 选项 | 说明 |
|---|---|
| `--no-bgm` | 不做 Demucs 人声分离，只保留配音（首次需要装 `uv sync --extra bgm`） |
| `--bgm-gain 0.45` | 背景乐增益（默认 0.45，人声说话时再压低 45%） |
| `--emo-alpha 1.0` | 原句情绪对配音的影响强度（0~1，默认 1.0；0.7~0.8 更稳） |
| `--burn-sub` | 把中文字幕烧进画面（重编码） |
| `--force-stage tts` | 只重跑某阶段：`fetch,asr,translate,tts,assemble,mux,materials` |
| `--force` | 全部重跑 |
| `--max-segments N` | 只合成前 N 句（快速试听） |
| `--no-materials` | 跳过标题/简介/封面生成 |
| `--cover-time 12.5` | 指定封面取自第几秒的画面 |

## 产物（`work\<视频>\`）

| 文件 | 内容 |
|---|---|
| `final.mp4` / `final_subbed.mp4` | 成品视频（中文配音 + 原背景乐） |
| `subs/zh.srt` | 中文字幕 |
| `subs/bilingual.srt` | 中英双语字幕 |
| `05_mix.wav` | 纯音频成品（立体声 44.1k，-16 LUFS） |
| `cover.jpg` | B 站封面 1146×717 |
| `06_materials.json` | 5 个候选标题、简介、标签 |
| `02_asr.json` / `03_translate.json` | 逐句原文/译文 + 时间轴 |
| `04_tts/seg_*.wav` | 每句的克隆配音（可单独替换/重录） |
| `summary.json` | 各阶段耗时与最终路径 |

## 工作流程细节

1. **fetch** — `yt-dlp` 下载 ≤1080p 的 mp4（YouTube 需要登录/反爬时加 `--cookies-from-browser chrome|edge`），抽 16k 单声道给 ASR、44.1k 立体声给 BGM 分离。
2. **asr** — `faster-whisper large-v3-turbo`（GPU fp16 + VAD + 词级时间戳），按标点和 11s / 110 字符切成适合配音与字幕的短句。
3. **translate** — 调用本机 pi 的 OpenAI 兼容网关（`~/.pi/agent/models.json` 里的 magpie，`http://127.0.0.1:3425/v1`），带视频标题/简介/前文做上下文，分块 40 句，严格按 id 返回 JSON。可用环境变量 `VDUB_LLM_BASE_URL / VDUB_LLM_API_KEY / VDUB_LLM_MODEL` 换成任意 OpenAI 兼容服务。
4. **tts** — IndexTTS-2.5 (`use_bf16=True`, `use_qwen_emo=False`)：
   - 扬声器参考 `ref.wav`：从原视频前 10~12 秒干净语音拼出，克隆**音色**；
   - 情绪参考 `emo/seg_XXXX.wav`：**每一句原声**的对应切片，继承**语气**；
   - 第一遍自然语速合成；超出该句时间槽的句子第二遍用 `duration_factor` 加速（下限 0.72），仍超出由合成阶段用 `atempo` 最多 1.45× 兜底。
5. **assemble** — 按原时间轴把配音铺回；Demucs `htdemucs` 两轨分离出去掉人声的 `no_vocals` 作为背景乐，说话时自动压低；`loudnorm` 归一到 -16 LUFS。
6. **subtitles** — 中文 / 中英双语 SRT。
7. **materials** — LLM 生成 5 个标题候选 + 简介 + 标签；PIL 取视频帧打标题生成封面。
8. **mux** — 原视频流直拷 + AAC 192k 混音，`+faststart`。

## 约束与注意

- **显存（重要）**：IndexTTS-2.5 (bf16) 加载后占约 7.5 GB 显存。不要和其它常驻 GPU 服务同时跑（本机 AmphionLive 占 8.4 GB，两者相加超 16 GB 后会掉进共享内存，实测 RTF 从 ~0.9 恶化到 13）；配音前先停掉它们。
- **速度**：RTX 5060 Ti 16 GB 独占时 RTF ≈ 0.9（约 1 分钟音频 → 1 分钟合成，另加 ~15 s 模型加载）；Demucs CPU 分离约 0.3 倍实时。
- **首次加载的辅助模型**：IndexTTS 会把 `hf_cache/w2v-bert-2.0`（4.4 GB）、`semantic_codec`（169 MB）、`campplus_cn_common.bin`（27 MB）、`bigvgan` 下载到 `D:\code\IndexTTS\checkpoints\hf_cache`；不要同时开两个 IndexTTS 进程去下这些文件（会互相写坏，本机踩过 `w2v-bert-2.0` 损坏的坑，删目录重下即可）。
- **许可证**：IndexTTS 权重为 *bilibili Model Use License*（非商用；商用联系 `indexspeech@bilibili.com`）。搬运 YouTube 视频到 B 站请自行确认内容授权。
- **多人对话**：当前版本对全片使用同一个音色（单人/双人访谈中另一人也会用同一音色）；需要分角色时再扩展说话人分离。
- **无 OpenAI key 时**：翻译阶段依赖本机 magpie 网关（pi 正在运行时可用）；否则设置 `VDUB_LLM_BASE_URL/API_KEY/MODEL`。
- **网络**：HuggingFace 直连超时，ASR 模型走 `hf-mirror.com`（`HF_ENDPOINT=https://hf-mirror.com`）；IndexTTS 权重走 ModelScope。
- **Windows Defender**：已把 `D:\code`、`D:\DevCache`、`D:\models`、`D:\miniconda3` 加入排除目录（缓解 uv 解压/模型加载被逐文件扫描）。
