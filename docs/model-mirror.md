# 中文语音模型镜像

模型选型来自 `experiments/model-ab/`。默认识别链使用 SenseVoiceSmall 完成转写和标点，再用 Fa-zh 强制对齐精修逐字边界。两者都通过 Concat 自己的 release 分发，不依赖 ModelScope 路径长期可达。

## 分发位置

镜像基址在 `src/crates/concat-host/src/models.rs`，当前仓库是 `gongshangzheng/Concat`，release 标签是 `models-v1`。引擎先请求这个 release，失败后才尝试 `models/manifest.toml` 中的 `upstream`。无论从哪一处取得文件，安装前都会按引擎表的 `sha256` 校验；摘要为空或不匹配时下载失败。

中文模型由多个文件组成。权重图、配置、分词器和前端统计量分别作为扁平 release asset 发布，行定义在 `models/manifest.toml` 的 `vedit` family；引擎侧对应 `CHINESE_SPEECH_MODELS`。`local` 字段说明文件安装后的名字，因此两个模型都可以使用原名 `model.onnx`、`config.yaml` 和 `tokens.json`。

引擎用 `ort` 载入推理，所以镜像里放的是 ONNX 图，不是 ModelScope 发布的 PyTorch 检查点。两个图的来源不同：SenseVoice 用 sherpa-onnx 已有的导出，Fa-zh 没有现成导出，由 `models/export-fa-zh-onnx.py` 在这里导出，细节见下一节。

| 模型 | Release 文件 | 本地文件 | 用途 |
| --- | --- | --- | --- |
| SenseVoiceSmall | `sensevoice-small-model.onnx` | `model.onnx` | 声学模型（ONNX 图，fp32） |
| SenseVoiceSmall | `sensevoice-small-config.yaml` | `config.yaml` | FunASR 模型配置（LFR 参数） |
| SenseVoiceSmall | `sensevoice-small-configuration.json` | `configuration.json` | ModelScope 元数据 |
| SenseVoiceSmall | `sensevoice-small-am.mvn` | `am.mvn` | 前端均值与方差 |
| SenseVoiceSmall | `sensevoice-small-tokens.json` | `tokens.json` | 输出词表（CTC 解码用，25055 项） |
| SenseVoiceSmall | `sensevoice-small-tokens.model` | `chn_jpn_yue_eng_ko_spectok.bpe.model` | 多语种 SentencePiece 模型 |
| Fa-zh | `fa-zh-model.onnx` | `model.onnx` | 强制对齐图（ONNX，fp32） |
| Fa-zh | `fa-zh-config.yaml` | `config.yaml` | FunASR 模型配置 |
| Fa-zh | `fa-zh-configuration.json` | `configuration.json` | ModelScope 元数据 |
| Fa-zh | `fa-zh-am.mvn` | `am.mvn` | 前端均值与方差 |
| Fa-zh | `fa-zh-tokens.json` | `tokens.json` | 对齐词表 |
| Fa-zh | `fa-zh-seg-dict` | `seg_dict` | 分词词典 |

两个模型都使用 Apache-2.0 许可。SenseVoice 的图是 sherpa-onnx 按上游权重导出的同名产物，Fa-zh 的图由本仓导出，两边都没有重新量化。

清单与引擎表在这两行上暂时不一致：`concat-host` 的 `CHINESE_SPEECH_MODELS` 与 `vedit-speech` 的 `FILES` 仍写着 `model.pt`（3.2 交付时的形态），本任务只改镜像与清单，引擎表随 3.4（中文转写后端接入 concat-speech）一起切到 `model.onnx`。在 3.4 落地前，`scripts/models.py --check` 与 `vedit-speech` 的清单测试会就这两行报差异，这是预期状态。旧的 `.pt` 资产不与镜像冲突，仍留在 release 上，供 0.2.x 与当前分支的引擎表使用。

## ONNX 图从哪来

**SenseVoiceSmall**：直接采用 sherpa-onnx 发布的导出（`csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17`，按 commit `2365baea` 固定）。它是 fp32 的 `model.onnx`，输入 `x`（帧数 × 560 的 LFR 特征）、`x_length`、`language`、`text_norm`，输出 `logits`（25055 词表）；图的 metadata 里带 `lfr_window_size=7`、`lfr_window_shift=6`、`neg_mean`、`inv_stddev`、`lang_zh=3`、`with_itn=14`，引擎要按这些值做 LFR 与 CMVN。词表用镜像里已有的 `tokens.json` 即可：它与 sherpa 的 `tokens.txt` 逐项相同（25055 项，顺序一致）。

**Fa-zh**：ModelScope 只发 `model.pt`，Hugging Face 也没有现成 ONNX，所以自己导出。导出器是 FunASR 自己的可追踪 CIF 预测器（`CifPredictorV3Export`，其 `cif_wo_hidden_export` 把积分循环展开成算子）套在模型原有的 SAN-M 编码器上，opset 17，`do_constant_folding`。前端留在图外，与 `parakeet.rs` 和 sherpa 的导出习惯一致：

    /Volumes/LEGION_PSSD/toolchain/venvs/concat-model-ab/bin/python models/export-fa-zh-onnx.py \
        --model-dir <v2.0.4 snapshot> --out <cache>/onnx/fa-zh-model.onnx

图签名：

| 名称 | 形状 | 类型 | 含义 |
| --- | --- | --- | --- |
| `speech` | `[N, T, 560]` | float32 | LFR（7/6）+ `am.mvn` 归一化后的特征 |
| `speech_lengths` | `[N]` | int32 | 每句帧数 |
| `token_num` | `[N]` | int32 | 该句字数 + 1 |
| `us_alphas` | `[N, 3T]` | float32 | 上采样后的 CIF 权重 |
| `us_peaks` | `[N, 3T]` | float32 | CIF 触发位置 |

字级时间戳由 `ts_prediction_lfr6_standard`（FunASR 同一个函数）从这两个输出算出，不放进图里：它有时间轴上的回退逻辑，放进图只会把可变长度写死。一次调用一句；图里的填充掩码按 `speech_lengths.max()` 生成，语料里若有补齐到更长帧数的批，需要按句拆开跑（否则乘法会报形状不匹配，不会静默错位）。

导出脚本自带核对：导出后在两个不同帧数上跑 onnxruntime，与 PyTorch 的 `us_peaks` 触发位置比对，不一致就不落盘。

## 数值核对

`models/verify-chinese-onnx.py` 把同一段音频分别过 PyTorch 与 ONNX 两条链：SenseVoice 出字符序列，Fa-zh 出字级时间戳，然后逐字比对。样本是 `experiments/model-ab/fixtures/sample.wav`（20 秒中文口播，含「呃」「那个」与三种标点）。

    MODELSCOPE_CACHE=/Volumes/LEGION_PSSD/toolchain/models/modelscope \\
        /Volumes/LEGION_PSSD/toolchain/venvs/concat-model-ab/bin/python \\
        models/verify-chinese-onnx.py --onnx-dir <cache>/onnx \\
        --out <cache>/onnx/verify-chinese-onnx.json

结果（`models/mirror-report.md` 随镜像记录同一组数字）：

| 项目 | 结果 |
| --- | --- |
| 字符序列（54 个实词字符） | PyTorch 与 ONNX 完全一致 |
| SenseVoice logits | 最大绝对差 1.4e-4，argmax 逐帧 0 处不同 |
| 字级时间戳 | 54 个字，起止最大偏差 0.0 ms（阈值 50 ms） |
| Fa-zh 张量 | `us_alphas` 最大差 1.4e-6，`us_peaks` 最大差 8.5e-6，触发位置完全一致 |

核对固定了两件事，否则结论不可重复：前端 `dither` 置 0（FunASR 默认 1.0，会给每帧 fbank 加噪声，这段音频里「在/再」两个 token 的 logit 只差 0.08，带噪声时逐次解码结果不同），两侧都用单线程（ONNX Runtime 不同归约顺序能差 1e-4）。带 dither 的 `generate()` 在这段音频上会把该字解成「再」，无噪声的前向解成「在」；两条链自洽，但与默认前端差一个同音字，3.4 接推理时按无噪声前端为准。


## 一次运行

`bash models/mirror.sh` 读取 manifest，按 SHA-256 校验外置盘上的 ModelScope 缓存与 ONNX 图（`<cache>/onnx/`，默认 `/Volumes/LEGION_PSSD/toolchain/models/concat-vedit/onnx/`），把文件放入 release 暂存目录，查询 GitHub release，按需上传缺失资产（已有的 1 GB 图不会重传），然后从独立的下载目录重新拉取 release 资产。大文件按 8 MiB 分段并行取（release 主机对单连接只有几十 KB/s，1 GB 的图单连接要跑几小时），分段失败会就地续传，拼回后再按 SHA-256 校验；新一轮干净验证前可先删除该下载目录。

下载完成后，脚本先逐个核对大小和 SHA-256，再用错误摘要验证拒绝路径。报告写到 `models/mirror-report.md`。临时缓存默认位于 `/Volumes/LEGION_PSSD/toolchain/models/concat-vedit/`，可用 `CONCAT_VEDIT_MODEL_CACHE` 覆盖；ModelScope 源缓存可用 `CONCAT_MODEL_AB_CACHE` 覆盖。

上传需要已登录的 `gh`。脚本不保存令牌，也不会在认证失败时假装发布成功。已有 release 且资产齐全时，脚本跳过上传，只做清空后的下载与校验。
