# 中文模型 A/B 实验

本目录比较 SenseVoice-small 与 Paraformer + FSMN-VAD + CT-Punc。两套方案读取同一个 `fixtures/sample.wav`，使用同一段参考文本，并在 CPU 上按固定线程数运行。

## 复现

```sh
bash experiments/model-ab/fetch-models.sh
/Volumes/LEGION_PSSD/toolchain/venvs/concat-model-ab/bin/python experiments/model-ab/run-ab.py
```

`fetch-models.sh` 创建隔离环境、下载模型、生成 20 秒样本并写入 `model-sha256.txt`。`run-ab.py` 以 Fa-zh 强制对齐作为字级时间戳参考，输出 `results.json` 与 `results.md`。

模型已缓存时，`fetch-models.sh` 直接复用本地快照，不访问网络；下载与探测输出追加到 `download.log`。

环境路径可覆盖：

```sh
CONCAT_MODEL_AB_VENV=/path/to/venv \
MODELSCOPE_CACHE=/path/to/modelscope-cache \
bash experiments/model-ab/fetch-models.sh
```

样本由 macOS Tingting TTS 合成，固定文本包含「呃」「那个」口语词与逗号、句号、问号。该实验保证两套模型面对完全相同的音频和文本，适合做同条件取舍；真人录音与噪声环境的泛化需要另做验证。

## 结论

转写与标点选 SenseVoice-small：口语词保留 3/3，标点 F1 0.727，模型体积 896.5 MiB，热推理中位数 3.98 秒。Paraformer 加 FSMN-VAD 加 CT-Punc 的口语词保留同为 3/3，标点 F1 0.636，体积 1134.4 MiB，热推理中位数 10.13 秒；它只在时间戳上更好（MAE 127.1 对 173.3 ms），但仍超过逐字裁剪需要的一百毫秒目标。

因此默认链路用 SenseVoice-small 出转写与标点，逐字边界再用 Fa-zh 强制对齐精修。上述数值来自一段 TTS 合成语音，真人素材仍需复核。
