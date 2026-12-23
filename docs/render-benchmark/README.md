# 全量渲染对比（2026-12-23）

本文记录 core/engine CLI（`opencat render`）与原始 HyperFrames CLI（`npx --yes hyperframes@0.9.72 render`）对 `hyperframes-launches` 全部项目做全片渲染后的 MAE、PSNR 与 SSIM 对比结果。复现脚本为 `scripts/render-compare.py`，原始逐项目数据写入 `out/render-compare/summary.json`。

## 方法

- 项目：`/Users/solaren/Projects/hyperframes-launches` 下全部含 `index.html` 的项目，共 24 个（顶层 19 个，`heygen-apple-motion/` 下 5 个）。
- 素材：参考仓库的 LFS 指针已全部还原为真实文件；`liquid-brand-refraction` 按 `package-lock.json` 执行 `npm ci` 安装 `three@0.181.2`。
- HyperFrames：`hyperframes@0.9.72`，默认 `looks` 质量并显式使用 `--crf 18`，使用 Chrome Headless Shell 158.0.8127.36。
- OpenCat：`cargo build --release --bin opencat`。`OC_GPU_PIPELINE=1 OC_ANGLE_GPU=1`，macOS arm64 使用 Electron 33.4.11 的 ANGLE（Metal）。输出为默认 H.264 MP4（CRF 18）。
- 指标：比较只读视频流。按参考视频的尺寸与帧率归一化，并截取两者较短帧数。MAE 为 RGB 像素平均绝对误差；PSNR 与 SSIM 由 FFmpeg 9.1 计算。
- 环境：macOS arm64（Apple Silicon），12 逻辑核。

## 结果

| 项目 | 帧数 | MAE | PSNR (dB) | SSIM |
| --- | ---: | ---: | ---: | ---: |
| HF-heygen-stripe | 1161 | 1.4616 | 35.17 | 0.986285 |
| claude-design-send-hyperframes-launch | 1479 | 2.7968 | 27.81 | 0.972924 |
| claude-paper-launch | - | 失败 | 失败 | 失败 |
| cloud-render-launch | 1140 | 3.0964 | 24.83 | 0.981072 |
| codex-five-hour-limit-replica | 609 | 1.3351 | 28.60 | 0.992393 |
| figma-launch | 1922 | 2.3473 | 30.05 | 0.973069 |
| frame-md-launch-storyboard | 1808 | 4.2194 | 23.12 | 0.969975 |
| heygen-01-ui-sting | 325 | 1.9991 | 36.64 | 0.996838 |
| heygen-02-bouncy-ui | 364 | 1.2620 | 36.64 | 0.997431 |
| heygen-03-message-sting | 385 | 0.8627 | 34.06 | 0.993575 |
| heygen-04-generate-reel | 354 | 0.6394 | 41.45 | 0.994702 |
| heygen-hero | 1626 | 1.0925 | 32.30 | 0.995016 |
| hyperframes-launch | 1494 | 3.0745 | 29.37 | 0.977089 |
| inspector-launch | 1350 | 3.1229 | 29.83 | 0.977407 |
| k3-promo | 494 | 1.7426 | 32.03 | 0.989370 |
| liquid-brand-refraction | 180 | 0.7700 | 44.45 | 0.996107 |
| pr-to-video-launch | 900 | 1.6880 | 29.24 | 0.984821 |
| sfx-music-launch | 1014 | 2.0899 | 31.21 | 0.992357 |
| spacex-launch | 1185 | 2.5858 | 27.78 | 0.984525 |
| texture-launch-video | 659 | 4.3269 | 23.93 | 0.963990 |
| timeline-launch | 1006 | 1.3653 | 28.83 | 0.990833 |
| variables-launch | 1308 | 1.0934 | 31.95 | 0.988013 |
| vfx-heygen-combined | 788 | 5.8682 | 25.19 | 0.930986 |
| website-to-hyperframes | 1254 | 1.2555 | 33.43 | 0.984726 |

成功比较的 23 个项目汇总：

| 指标 | 平均值 | 最小值 | 最大值 |
| --- | ---: | ---: | ---: |
| MAE | 2.1781 | 0.6394 | 5.8682 |
| PSNR (dB) | 31.21 | 23.12 | 44.45 |
| SSIM | 0.983196 | 0.930986 | 0.997431 |

## 例外说明

- `claude-paper-launch`：HyperFrames 在音频处理阶段失败（`audio_processing_failed`，缺少 `click.mp3`、`toggle.mp3`、`typenew.mp3`），没有产出视频；OpenCat 渲染成功但无法计算对比指标。
- `liquid-brand-refraction`：未安装 `three` 时 HyperFrames 会跳过 Three.js 内容。先执行 `npm ci` 安装 `three@0.181.2`，再同时重渲染两者并计算指标。
- `hyperframes-launch`、`texture-launch-video`、`vfx-heygen-combined`、`heygen-hero` 首次 OpenCat 渲染失败：前三个的 ANGLE 目录指向了 Chrome Headless Shell 的占位 dylib，后者的项目内残留 `.oc-cache` LFS 指针字体。改用真实 ANGLE（Electron 33.4.11）并清除损坏缓存后，4 项均渲染成功并补齐指标。
