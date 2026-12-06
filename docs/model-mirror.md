# 中文语音模型镜像

模型选型来自 `experiments/model-ab/`。默认识别链使用 SenseVoiceSmall 完成转写和标点，再用 Fa-zh 强制对齐精修逐字边界。两者都通过 Concat 自己的 release 分发，不依赖 ModelScope 路径长期可达。

## 分发位置

镜像基址在 `src/crates/concat-host/src/models.rs`，当前仓库是 `gongshangzheng/Concat`，release 标签是 `models-v1`。引擎先请求这个 release，失败后才尝试 `models/manifest.toml` 中的 `upstream`。无论从哪一处取得文件，安装前都会按引擎表的 `sha256` 校验；摘要为空或不匹配时下载失败。

中文模型由多个文件组成。权重、配置、分词器和前端统计量分别作为扁平 release asset 发布，行定义在 `models/manifest.toml` 的 `vedit` family；引擎侧对应 `CHINESE_SPEECH_MODELS`。`local` 字段说明文件安装后的名字，因此两个模型都可以使用原名 `model.pt`、`config.yaml` 和 `tokens.json`。

| 模型 | Release 文件 | 本地文件 | 用途 |
| --- | --- | --- | --- |
| SenseVoiceSmall | `sensevoice-small-model.pt` | `model.pt` | 声学模型权重 |
| SenseVoiceSmall | `sensevoice-small-config.yaml` | `config.yaml` | FunASR 模型配置 |
| SenseVoiceSmall | `sensevoice-small-configuration.json` | `configuration.json` | ModelScope 元数据 |
| SenseVoiceSmall | `sensevoice-small-am.mvn` | `am.mvn` | 前端均值与方差 |
| SenseVoiceSmall | `sensevoice-small-tokens.json` | `tokens.json` | 输出词表 |
| SenseVoiceSmall | `sensevoice-small-tokens.model` | `chn_jpn_yue_eng_ko_spectok.bpe.model` | 多语种 SentencePiece 模型 |
| Fa-zh | `fa-zh-model.pt` | `model.pt` | 强制对齐权重 |
| Fa-zh | `fa-zh-config.yaml` | `config.yaml` | FunASR 模型配置 |
| Fa-zh | `fa-zh-configuration.json` | `configuration.json` | ModelScope 元数据 |
| Fa-zh | `fa-zh-am.mvn` | `am.mvn` | 前端均值与方差 |
| Fa-zh | `fa-zh-tokens.json` | `tokens.json` | 对齐词表 |
| Fa-zh | `fa-zh-seg-dict` | `seg_dict` | 分词词典 |

两个模型都使用 Apache-2.0 许可。发布的是 A/B 实验实际读取的原始权重与运行时旁文件，不是重新量化或重新导出的副本。

## 一次运行

`bash models/mirror.sh` 读取 manifest，按 SHA-256 校验外置盘上的 ModelScope 缓存，把文件放入 release 暂存目录，查询 GitHub release，按需创建并上传缺失资产，然后从独立的下载目录重新拉取 release 资产。一次传输中断时保留半成品并断点续传；新一轮干净验证前可先删除该下载目录。

下载完成后，脚本先逐个核对大小和 SHA-256，再用错误摘要验证拒绝路径。报告写到 `models/mirror-report.md`。临时缓存默认位于 `/Volumes/LEGION_PSSD/toolchain/models/concat-vedit/`，可用 `CONCAT_VEDIT_MODEL_CACHE` 覆盖；ModelScope 源缓存可用 `CONCAT_MODEL_AB_CACHE` 覆盖。

上传需要已登录的 `gh`。脚本不保存令牌，也不会在认证失败时假装发布成功。已有 release 且资产齐全时，脚本跳过上传，只做清空后的下载与校验。
