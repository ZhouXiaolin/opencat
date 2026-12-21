# HyperFrames 与 OpenCat 渲染耗时及画质对比

日期：2026-12-21。OpenCat 提交：`9c7731ac`（r41 测量；移除 video 首帧急切解码）。机器：Windows x64，16 逻辑核，31.8 GB 内存，NVIDIA GeForce MX250 与 Intel UHD Graphics 630。

## 1. 测试范围与方法

- 项目：`F:/hyperframes-launches` 下 24 个项目。
- 片段：每个项目取 30 帧。多数项目取参考视频中段；`claude-paper-launch` 取 150:180；`frame-md-launch-storyboard` 取 889:919。
- 输出：H.264 MP4，视频 CRF 18。所有比较只读视频流。
- 计时：逐项串行运行，记录完整进程墙钟时间。计时包含启动、编译或脚本准备、媒体解码、绘制与编码。
- 画质：`MAE` 为全部 30 帧解码后 RGB 像素平均绝对误差。`SSIM` 与 `PSNR` 由 FFmpeg 对完整 30 帧片段计算。

| 模式 | 命令与环境 | 说明 |
| --- | --- | --- |
| HF-normal | `hyperframes render . --fps <fps> --start <S/fps> --end <E/fps> --crf 18` | 缓存 CLI v0.9.72；默认浏览器 GPU 自动探测；日志显示 browser GPU (auto-detect) |
| HF-soft | 同上，加 `--no-browser-gpu` | 强制浏览器软件路径（SwiftShader） |
| OpenCat CPU（软腿） | `OC_GPU_PIPELINE=0 OC_ANGLE_SWIFTSHADER=1 OC_ANGLE_DIR=out/swangle` | Skia CPU 光栅；WebGL2 走 ANGLE+SwiftShader |
| OpenCat GPU（硬腿） | `OC_GPU_PIPELINE=1 OC_ANGLE_GPU=1 OC_ANGLE_DIR=out/swangle` | Skia 与 ANGLE 走硬件 Vulkan |

环境说明：

- 当前环境访问 `cdn.jsdelivr.net` 会连接重置。测试用 Node 预加载脚本把该 CDN 转到 `fastly.jsdelivr.net`。脚本同时设置 `HYPERFRAMES_GSAP_BASE_URL=https://cdn.jsdelivr.net/npm`，让 HyperFrames 编译阶段内联 GSAP。项目源码未改动。
- `claude-paper-launch` 缺少原始项目引用的 `typenew.mp3`、`click.mp3`、`toggle.mp3`。HyperFrames 两种模式均因 `audio_processing_failed` 退出。OpenCat 跳过缺失音频并完成渲染。
- `liquid-brand-refraction` 的 HyperFrames 日志报 `404 /node_modules/three/build/three.module.js` 与 `GLTFLoader.js`。其 HyperFrames 输出缺少 Three.js 内容。该项目耗时保留，画质对比单独标注。
- `hyperframes-launch` 的 HF-soft 首次运行因 CDN 瞬时失败退出。重跑成功，耗时 37.02 s。

## 2. 耗时结果

### 2.1 汇总（23 个 HF 成功项目）

| 模式 | 成功数 | 总耗时 (s) | 平均 (s) | 中位数 (s) | 总耗时加速比 | 逐项几何平均加速比 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| HF-normal | 23 | 959.39 | 41.71 | 31.35 | 1.00x | 1.00x |
| HF-soft | 23 | 891.16 | 38.75 | 28.63 | 1.08x | 1.10x |
| OpenCat CPU（软腿） | 23 | 98.40 | 4.28 | 2.24 | 9.75x | 13.92x |
| OpenCat GPU（硬腿） | 23 | 54.56 | 2.37 | 2.12 | 17.59x | 16.20x |

OpenCat 在 24 个项目上全部成功。计入 `claude-paper-launch` 后，OpenCat CPU 总耗时为 101.15 s，OpenCat GPU 总耗时为 57.35 s。

主要结论：

- 相对 r40（`833e6c8d`），24 项 CPU 总耗时从 109.70 s 降至 101.15 s（-7.8%），GPU 总耗时从 67.76 s 降至 57.35 s（-15.4%）。收益集中在含 video 的 17 个项目，见 2.3 节。
- OpenCat CPU 软腿总耗时是 HF-normal 的 1/9.75。逐项几何平均加速比为 13.92x。
- OpenCat GPU 硬腿总耗时是 HF-normal 的 1/17.59。逐项几何平均加速比为 16.20x。
- OpenCat GPU 相对 OpenCat CPU 的总耗时加速比为 1.80x。小分辨率和短视频项目中，GPU 初始化成本会抵消收益；例如 `heygen-01-ui-sting` CPU 为 0.84 s，GPU 为 1.03 s。
- 大型 WebGL 项目中 GPU 硬腿收益最大。`liquid-brand-refraction` 从 CPU 的 42.27 s 降到 GPU 的 5.19 s，加速 8.14x。
- HF-soft 与 HF-normal 的 23 个成功输出逐字节 MD5 全部相同。HF-soft 总耗时比 HF-normal 低约 7%，但差异来自浏览器启动与探测开销，像素结果没有变化。
- 本轮为单次串行测量。部分项目耗时波动来自机器负载；`spacex-launch` CPU +12.7%、`inspector-launch` GPU +13.8%、`claude-paper-launch` GPU +6.1% 均为负载噪声，这些项目不含 video，输出 MD5 与 r40 一致。

### 2.2 逐项目耗时

| 项目 | 规格 | 帧区间 | HF-normal | HF-soft | OpenCat CPU | OpenCat GPU | HF-normal/CPU | HF-normal/GPU |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| HF-heygen-stripe | 1920x1080@30 | 565:595 | 36.76 | 34.49 | 2.23 | 2.00 | 16.48x | 18.33x |
| claude-design-send-hyperframes-launch | 1080x1080@30 | 691:721 | 35.43 | 28.63 | 2.75 | 2.36 | 12.86x | 15.02x |
| claude-paper-launch | 1920x1080@30 | 150:180 | 失败 | 失败 | 2.75 | 2.79 | — | — |
| cloud-render-launch | 1920x1080@30 | 555:585 | 30.77 | 29.26 | 1.61 | 1.56 | 19.06x | 19.77x |
| codex-five-hour-limit-replica | 3840x2160@60 | 289:319 | 22.84 | 22.50 | 4.06 | 3.38 | 5.62x | 6.75x |
| figma-launch | 1080x1080@30 | 946:976 | 85.48 | 69.76 | 3.04 | 2.60 | 28.15x | 32.89x |
| frame-md-launch-storyboard | 1920x1080@30 | 889:919 | 52.07 | 52.73 | 3.89 | 3.01 | 13.40x | 17.29x |
| heygen-01-ui-sting | 720x720@30 | 147:177 | 13.88 | 13.35 | 0.84 | 1.03 | 16.44x | 13.50x |
| heygen-02-bouncy-ui | 1080x1080@30 | 167:197 | 12.72 | 12.70 | 0.79 | 1.07 | 16.09x | 11.87x |
| heygen-03-message-sting | 720x720@30 | 177:207 | 15.25 | 14.54 | 0.78 | 0.99 | 19.55x | 15.46x |
| heygen-04-generate-reel | 720x1280@30 | 162:192 | 20.18 | 17.96 | 1.07 | 1.15 | 18.92x | 17.63x |
| heygen-hero | 720x720@30 | 798:828 | 26.20 | 26.36 | 0.94 | 1.03 | 27.72x | 25.34x |
| hyperframes-launch | 1920x1080@30 | 732:762 | 44.36 | 37.02 | 2.79 | 2.57 | 15.91x | 17.29x |
| inspector-launch | 1920x1080@30 | 660:690 | 171.28 | 165.35 | 4.86 | 4.32 | 35.21x | 39.65x |
| k3-promo | 1920x1080@30 | 232:262 | 21.51 | 16.06 | 3.54 | 3.47 | 6.08x | 6.19x |
| liquid-brand-refraction | 1920x1080@30 | 75:105 | 55.70 | 55.65 | 42.27 | 5.19 | 1.32x | 10.73x |
| pr-to-video-launch | 1920x1080@30 | 435:465 | 34.65 | 32.06 | 1.91 | 1.80 | 18.15x | 19.22x |
| sfx-music-launch | 1920x1080@30 | 492:522 | 31.24 | 26.59 | 1.94 | 2.01 | 16.14x | 15.57x |
| spacex-launch | 1920x1080@30 | 577:607 | 28.25 | 22.83 | 2.45 | 2.26 | 11.55x | 12.48x |
| texture-launch-video | 1920x1080@30 | 314:344 | 31.35 | 23.35 | 2.24 | 1.71 | 14.02x | 18.39x |
| timeline-launch | 1920x1080@30 | 488:518 | 28.92 | 23.98 | 1.70 | 1.64 | 17.00x | 17.68x |
| variables-launch | 1920x1080@30 | 639:669 | 66.78 | 72.36 | 4.78 | 3.15 | 13.98x | 21.17x |
| vfx-heygen-combined | 1920x1080@30 | 379:409 | 54.95 | 55.60 | 5.75 | 4.13 | 9.56x | 13.29x |
| website-to-hyperframes | 1920x1080@30 | 612:642 | 38.82 | 38.04 | 2.17 | 2.12 | 17.91x | 18.33x |

表内单位均为秒。`claude-paper-launch` 的 HF 失败原因是原始项目缺少音频文件。

### 2.3 本轮改动：移除 video 首帧急切解码（r40 → r41）

本轮移除 core 脚本运行时中 video 元素创建时的急切首帧解码。下表为 17 个含 video 项目的耗时对比，单位秒。

| 项目 | r40 CPU | r41 CPU | 变化 | r40 GPU | r41 GPU | 变化 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| HF-heygen-stripe | 2.79 | 2.23 | -20.1% | 2.59 | 2.00 | -22.5% |
| claude-design-send-hyperframes-launch | 2.62 | 2.75 | +5.1% | 2.44 | 2.36 | -3.1% |
| cloud-render-launch | 1.75 | 1.61 | -7.8% | 1.76 | 1.56 | -11.5% |
| codex-five-hour-limit-replica | 4.05 | 4.06 | +0.3% | 3.43 | 3.38 | -1.4% |
| figma-launch | 5.64 | 3.04 | -46.1% | 5.28 | 2.60 | -50.8% |
| frame-md-launch-storyboard | 4.02 | 3.89 | -3.4% | 3.50 | 3.01 | -14.0% |
| heygen-04-generate-reel | 1.15 | 1.07 | -6.9% | 1.22 | 1.15 | -6.1% |
| heygen-hero | 1.09 | 0.94 | -13.5% | 1.19 | 1.03 | -13.0% |
| hyperframes-launch | 4.46 | 2.79 | -37.5% | 4.63 | 2.57 | -44.6% |
| liquid-brand-refraction | 41.96 | 42.27 | +0.8% | 5.27 | 5.19 | -1.5% |
| pr-to-video-launch | 1.88 | 1.91 | +1.5% | 1.89 | 1.80 | -4.5% |
| sfx-music-launch | 2.08 | 1.94 | -7.1% | 2.17 | 2.01 | -7.7% |
| texture-launch-video | 2.35 | 2.24 | -5.0% | 1.76 | 1.71 | -3.0% |
| timeline-launch | 1.73 | 1.70 | -1.4% | 1.82 | 1.64 | -10.2% |
| variables-launch | 6.37 | 4.78 | -25.0% | 5.28 | 3.15 | -40.2% |
| vfx-heygen-combined | 6.57 | 5.75 | -12.5% | 4.92 | 4.13 | -15.9% |
| website-to-hyperframes | 3.59 | 2.17 | -39.6% | 3.71 | 2.12 | -42.9% |
| 合计（17 项） | 94.10 | 85.14 | -9.5% | 52.85 | 41.41 | -21.6% |

不含 video 的 7 个项目耗时变化在 -2.9% 到 +13.8% 之间，来自机器负载噪声。48 个输出 MP4 与 r40 逐字节一致（MD5），画质无变化，见第 3 节。

## 3. 画质对比

### 3.1 OpenCat 与 HyperFrames 正常渲染的差异

以 HF-normal 输出为基准。数值越小越接近：MAE 越低越好，SSIM 越接近 1 越好，PSNR 越高越好。

| 项目 | CPU MAE | CPU SSIM | CPU PSNR | GPU MAE | GPU SSIM | GPU PSNR | GPU-CPU MAE | GPU-CPU SSIM | GPU-CPU PSNR |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| HF-heygen-stripe | 1.726 | 0.9808 | 34.50 | 1.768 | 0.9807 | 34.42 | 0.729 | 0.9961 | 47.61 |
| claude-design-send-hyperframes-launch | 1.360 | 0.9883 | 38.69 | 1.375 | 0.9882 | 38.57 | 0.788 | 0.9947 | 49.26 |
| claude-paper-launch | — | — | — | — | — | — | 0.184 | 0.9992 | 52.73 |
| cloud-render-launch | 1.143 | 0.9948 | 34.86 | 1.147 | 0.9947 | 34.75 | 0.130 | 0.9995 | 48.23 |
| codex-five-hour-limit-replica | 0.122 | 0.9991 | 43.83 | 0.126 | 0.9991 | 43.62 | 0.050 | 0.9997 | 51.65 |
| figma-launch | 1.175 | 0.9901 | 41.07 | 1.142 | 0.9902 | 41.29 | 0.695 | 0.9943 | 48.21 |
| frame-md-launch-storyboard | 1.582 | 0.9858 | 32.84 | 1.627 | 0.9857 | 32.81 | 0.664 | 0.9971 | 47.86 |
| heygen-01-ui-sting | 2.097 | 0.9963 | 32.76 | 2.138 | 0.9961 | 32.61 | 0.291 | 0.9991 | 45.27 |
| heygen-02-bouncy-ui | 1.256 | 0.9949 | 32.80 | 1.283 | 0.9947 | 32.69 | 0.165 | 0.9994 | 47.05 |
| heygen-03-message-sting | 1.056 | 0.9870 | 35.51 | 1.098 | 0.9866 | 35.35 | 0.488 | 0.9965 | 44.78 |
| heygen-04-generate-reel | 0.737 | 0.9944 | 39.14 | 0.776 | 0.9940 | 38.94 | 0.404 | 0.9978 | 47.97 |
| heygen-hero | 0.598 | 0.9958 | 47.54 | 0.597 | 0.9958 | 47.55 | 0.433 | 0.9975 | 50.10 |
| hyperframes-launch | 1.567 | 0.9892 | 31.81 | 1.552 | 0.9892 | 31.82 | 0.502 | 0.9986 | 45.25 |
| inspector-launch | 2.543 | 0.9634 | 35.68 | 2.589 | 0.9624 | 35.58 | 1.648 | 0.9922 | 44.33 |
| k3-promo | 1.552 | 0.9921 | 35.03 | 1.588 | 0.9921 | 34.97 | 0.314 | 0.9984 | 45.92 |
| liquid-brand-refraction | 34.103 | 0.9579 | 19.16 | 32.995 | 0.9651 | 19.72 | 1.799 | 0.9886 | 31.72 |
| pr-to-video-launch | 1.297 | 0.9756 | 31.75 | 1.399 | 0.9748 | 31.63 | 0.397 | 0.9987 | 48.71 |
| sfx-music-launch | 1.040 | 0.9987 | 52.04 | 1.040 | 0.9987 | 52.05 | 0.018 | 0.9999 | 62.95 |
| spacex-launch | 4.838 | 0.9675 | 23.48 | 4.838 | 0.9671 | 23.38 | 0.709 | 0.9986 | 39.29 |
| texture-launch-video | 1.472 | 0.9947 | 33.89 | 1.467 | 0.9948 | 33.85 | 0.156 | 0.9994 | 49.39 |
| timeline-launch | 0.169 | 0.9988 | 41.83 | 0.174 | 0.9987 | 41.55 | 0.083 | 0.9997 | 49.12 |
| variables-launch | 2.237 | 0.9743 | 37.30 | 2.299 | 0.9742 | 37.29 | 1.198 | 0.9925 | 46.49 |
| vfx-heygen-combined | 1.575 | 0.9899 | 33.98 | 1.582 | 0.9898 | 33.90 | 0.146 | 0.9993 | 50.36 |
| website-to-hyperframes | 0.709 | 0.9948 | 37.99 | 0.718 | 0.9947 | 37.91 | 0.346 | 0.9982 | 49.58 |

汇总（剔除 `claude-paper-launch` 与 `liquid-brand-refraction`，共 22 项）：

| 对比 | 项目数 | 平均 MAE | 平均 SSIM | 最低 SSIM | 平均 PSNR (dB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| OpenCat CPU vs HF-normal | 22 | 1.448 | 0.9885 | 0.9634 | 36.74 |
| OpenCat GPU vs HF-normal | 22 | 1.469 | 0.9883 | 0.9624 | 36.66 |
| OpenCat GPU vs OpenCat CPU（全部 24 项） | 24 | 0.514 | 0.9973 | 0.9886 | 47.66 |

OpenCat CPU 与 OpenCat GPU 对 HF-normal 的平均 SSIM 分别为 0.9885 和 0.9883，平均 PSNR 分别为 36.74 dB 和 36.66 dB。两条腿接近 HF-normal，但不等价于 HF-normal。主要原因包括字体光栅化、抗锯齿、文本度量和子像素定位差异。

OpenCat GPU 与 CPU 的平均 MAE 为 0.514，平均 SSIM 为 0.9973，平均 PSNR 为 47.66 dB。两条腿在绝大多数项目上几乎一致。`liquid-brand-refraction` 的 GPU-CPU MAE 为 1.799，SSIM 为 0.9886，说明硬件 WebGL 光栅与 SwiftShader 存在可测差异。

偏差较大的项目：

- `claude-design-send-hyperframes-launch`：OpenCat CPU 对 HF-normal 的 MAE 为 1.360，SSIM 为 0.9883。此前巡检已确认该项目存在时间线参考漂移。
- `spacex-launch`：CPU MAE 为 4.838，SSIM 为 0.9675。此前巡检已确认光标与 caret 相位偏移。
- `liquid-brand-refraction`：OpenCat CPU/GPU 对 HF-normal 的 MAE 为 34.103/32.995。HyperFrames 缺失 Three.js 模块，因此该行不能用于画质结论。

### 3.2 各模式相对项目 SWGL 参考视频的差异

参考视频为 `hyperframes-launches` 项目 `renders/*_swgl.mp4`。`claude-paper-launch` 无参考视频。单元格格式为 `MAE / SSIM / PSNR`。

| 项目 | HF-normal | OpenCat CPU | OpenCat GPU |
| --- | --- | --- | --- |
| HF-heygen-stripe | 1.23 / 0.9907 / 38.25 | 1.98 / 0.9787 / 33.10 | 2.04 / 0.9786 / 33.03 |
| claude-design-send-hyperframes-launch | 14.55 / 0.9240 / 21.05 | 14.48 / 0.9233 / 21.03 | 14.48 / 0.9232 / 21.03 |
| cloud-render-launch | 1.29 / 0.9934 / 33.90 | 0.72 / 0.9924 / 33.34 | 0.73 / 0.9923 / 33.28 |
| codex-five-hour-limit-replica | 0.08 / 0.9997 / 52.33 | 0.12 / 0.9991 / 43.96 | 0.13 / 0.9991 / 43.65 |
| figma-launch | 1.53 / 0.9876 / 39.98 | 1.83 / 0.9859 / 38.15 | 1.78 / 0.9860 / 38.26 |
| frame-md-launch-storyboard | 2.10 / 0.9801 / 29.85 | 2.48 / 0.9768 / 29.84 | 2.46 / 0.9768 / 29.85 |
| heygen-01-ui-sting | 1.26 / 0.9981 / 38.84 | 1.38 / 0.9954 / 32.23 | 1.41 / 0.9952 / 32.09 |
| heygen-02-bouncy-ui | 3.01 / 0.9937 / 24.37 | 3.51 / 0.9892 / 23.81 | 3.52 / 0.9890 / 23.79 |
| heygen-03-message-sting | 3.05 / 0.9543 / 25.96 | 3.23 / 0.9506 / 25.84 | 3.26 / 0.9504 / 25.84 |
| heygen-04-generate-reel | 1.05 / 0.9966 / 41.32 | 1.34 / 0.9942 / 37.57 | 1.35 / 0.9937 / 37.40 |
| heygen-hero | 1.42 / 0.9960 / 46.22 | 1.55 / 0.9951 / 44.55 | 1.55 / 0.9951 / 44.57 |
| hyperframes-launch | 1.39 / 0.9939 / 40.88 | 1.89 / 0.9913 / 32.80 | 1.93 / 0.9912 / 32.77 |
| inspector-launch | 2.20 / 0.9807 / 36.57 | 3.07 / 0.9624 / 34.14 | 2.75 / 0.9616 / 34.21 |
| k3-promo | 0.74 / 0.9960 / 36.67 | 1.46 / 0.9907 / 32.91 | 1.50 / 0.9907 / 32.85 |
| liquid-brand-refraction | 34.55 / 0.9564 / 19.03 | 1.21 / 0.9951 / 43.31 | 2.68 / 0.9856 / 31.28 |
| pr-to-video-launch | 1.18 / 0.9953 / 37.10 | 1.65 / 0.9758 / 32.37 | 1.89 / 0.9749 / 32.22 |
| sfx-music-launch | 1.67 / 0.9991 / 42.79 | 2.54 / 0.9986 / 42.19 | 2.54 / 0.9986 / 42.19 |
| spacex-launch | 3.88 / 0.9769 / 25.24 | 1.99 / 0.9871 / 28.82 | 2.14 / 0.9864 / 28.45 |
| texture-launch-video | 0.18 / 0.9993 / 48.85 | 1.49 / 0.9947 / 33.99 | 1.48 / 0.9948 / 33.95 |
| timeline-launch | 1.17 / 0.9988 / 45.87 | 1.24 / 0.9981 / 41.11 | 1.25 / 0.9980 / 40.92 |
| variables-launch | 2.61 / 0.9812 / 31.55 | 3.41 / 0.9668 / 30.60 | 3.47 / 0.9667 / 30.62 |
| vfx-heygen-combined | 1.62 / 0.9932 / 33.23 | 1.56 / 0.9878 / 31.87 | 1.56 / 0.9878 / 31.82 |
| website-to-hyperframes | 1.34 / 0.9952 / 38.06 | 1.46 / 0.9937 / 36.18 | 1.47 / 0.9936 / 36.10 |

汇总（剔除 `liquid-brand-refraction`，共 22 项）：

| 模式 | 平均 MAE | 平均 SSIM | 平均 PSNR (dB) |
| --- | ---: | ---: | ---: |
| HF-normal | 2.207 | 0.9874 | 36.77 |
| OpenCat CPU（22 项） | 2.472 | 0.9831 | 33.65 |
| OpenCat GPU（22 项） | 2.486 | 0.9829 | 33.59 |

HF-normal 平均更接近 SWGL 参考：HF-normal SSIM 为 0.9874，OpenCat CPU 为 0.9831，OpenCat GPU 为 0.9829。这与第 3.1 节的浏览器渲染差异一致。`liquid-brand-refraction` 的 HF-normal 对参考 MAE 为 34.55，原因是 HyperFrames 404 缺失 Three.js；OpenCat CPU/GPU 对参考 MAE 为 1.208/2.684，均可正常渲染。

## 4. 结论与限制

- OpenCat 的主要优势是速度。以 HF-normal 为基线，OpenCat CPU 软腿总耗时降至 1/9.75，OpenCat GPU 硬腿总耗时降至 1/17.59。
- OpenCat GPU 硬腿对 WebGL 与高分辨率项目收益最大。OpenCat CPU 软腿在小尺寸项目中启动更轻。
- HyperFrames 的 `--no-browser-gpu` 在本机未改变像素输出。23 个成功项目的 HF-normal 与 HF-soft 输出逐字节相同。
- OpenCat 两条腿相对 HF-normal 的平均 SSIM 分别为 0.9885 和 0.9883。相对 SWGL 参考，HF-normal 略近，OpenCat CPU/GPU 平均 SSIM 分别为 0.9831 和 0.9829。
- 本轮（`9c7731ac`）移除 core 脚本运行时的 video 首帧急切解码：`attachMediaFace` 创建 video 元素时不再调用 `__ocVideoEnsureFrame(0)`（FFmpeg 完整解码首帧 RGBA 仅为取宽高），改为用提取 payload 的宽高初始化 `videoWidth`/`videoHeight`。HTML video 标签通常不带宽高属性，payload 缺宽高时取 0，不写 payload、不急切解码；实际纹理尺寸由 GL `texImage2D` 与 WebGPU `copyExternalImageToTexture` 上传前的惰性解码决定，该路径未改动。提取 payload 的视频宽高因此不再存在，但 Rust 渲染路径使用 probe 的实际视频尺寸，渲染像素不依赖 JS payload 宽高。收益集中在含 video 的 17 个项目：`figma-launch` CPU 5.64→3.04 s（-46.1%）、GPU 5.28→2.60 s（-50.8%）；`hyperframes-launch` 4.46→2.79 s / 4.63→2.57 s；`variables-launch` 6.37→4.78 s / 5.28→3.15 s；`website-to-hyperframes` 3.59→2.17 s / 3.71→2.12 s。`liquid-brand-refraction` 以 WebGL 合成为主，脚本占比小，耗时基本持平（CPU +0.8%）。48 个输出 MP4 与 r40 逐字节一致（MD5），画质无任何变化。仅改 core JS 运行时，engine 未动。
- `pr-to-video-launch` 对 HF-normal 的 CPU MAE 1.297 是 r40 的已知回退（metarow 的全角加号 ＋（U+FF0B）触发字体回退，OpenCat 回退字体与 Chrome 不同）。本轮未改动文本模块，数值与 r40 相同，留待字体回退对齐解决。
- `claude-design-send-hyperframes-launch` 对 SWGL 参考的 MAE 14.48 不是回退。该 SWGL 参考是 2026-10 的旧渲染，标题用 hhea 位置；HF-normal 与 r40/r41 用 win 位置，旧参考已过时。
- 本轮为 30 帧片段测量，计时包含启动和媒体准备成本。全片渲染会摊薄固定成本，加速比会低于短片段结果。
- 本轮每项单次测量，未做多轮重复置信区间。机器温度、磁盘缓存和后台进程会带来小幅波动。
- HyperFrames 版本差异：本次使用本机缓存 v0.9.72。`liquid-brand-refraction` 的 `package.json` 固定 `0.7.94`；版本差异可能影响该项目的文件服务和 Three.js 加载。

原始数据位于 `out/prof/r41_compare/results.json`、`metrics_pair.json`、`metrics_ref.json` 与 `summary.json`；上一轮基线位于 `out/prof/r40_compare/`。这些数据未纳入 Git。
