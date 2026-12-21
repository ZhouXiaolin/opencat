# HyperFrames 与 OpenCat 渲染耗时及画质对比

日期：2026-12-21。OpenCat 提交：`d912cd77`（r46 测量；显式 line-height 按 1/64px Chrome LayoutUnit 量化）。机器：Windows x64，16 逻辑核，31.8 GB 内存，NVIDIA GeForce MX250 与 Intel UHD Graphics 630。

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
| OpenCat CPU（软腿） | 23 | 94.80 | 4.12 | 2.16 | 10.12x | 14.40x |
| OpenCat GPU（硬腿） | 23 | 52.47 | 2.28 | 2.04 | 18.29x | 16.74x |

OpenCat 在 24 个项目上全部成功。计入 `claude-paper-launch` 后，OpenCat CPU 总耗时为 97.43 s，OpenCat GPU 总耗时为 54.92 s。

主要结论：

- r45 原测量为 CPU 106.61 s、GPU 62.43 s。r46 复测在更安静的机器状态下进行；同条件串行复测 r45 代码为 CPU 95.75 s、GPU 54.17 s，r46 相对同条件 r45 为 CPU +1.8%、GPU +1.4%，本轮改动对耗时无实质影响。相对 r45 原测量的差异主要来自机器负载，见 2.3 节。
- OpenCat CPU 软腿总耗时是 HF-normal 的 1/10.12。逐项几何平均加速比为 14.40x。
- OpenCat GPU 硬腿总耗时是 HF-normal 的 1/18.29。逐项几何平均加速比为 16.74x。
- OpenCat GPU 相对 OpenCat CPU 的总耗时加速比为 1.81x。小分辨率和短视频项目中，GPU 初始化成本会抵消收益；例如 `heygen-01-ui-sting` CPU 为 0.84 s，GPU 为 1.00 s。
- 大型 WebGL 项目中 GPU 硬腿收益最大。`liquid-brand-refraction` 从 CPU 的 40.62 s 降到 GPU 的 4.88 s，加速 8.32x。
- HF-soft 与 HF-normal 的 23 个成功输出逐字节 MD5 全部相同。HF-soft 总耗时比 HF-normal 低约 7%，但差异来自浏览器启动与探测开销，像素结果没有变化。
- 本轮为单次串行测量，并对 r45 代码做了同条件复测；输出像素因显式行高量化而变化，画质对比见第 3 节。

### 2.2 逐项目耗时

| 项目 | 规格 | 帧区间 | HF-normal | HF-soft | OpenCat CPU | OpenCat GPU | HF-normal/CPU | HF-normal/GPU |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| HF-heygen-stripe | 1920x1080@30 | 565:595 | 36.76 | 34.49 | 2.15 | 1.97 | 17.14x | 18.71x |
| claude-design-send-hyperframes-launch | 1080x1080@30 | 691:721 | 35.43 | 28.63 | 2.65 | 2.32 | 13.34x | 15.25x |
| claude-paper-launch | 1920x1080@30 | 150:180 | 失败 | 失败 | 2.63 | 2.45 | — | — |
| cloud-render-launch | 1920x1080@30 | 555:585 | 30.77 | 29.26 | 1.51 | 1.46 | 20.39x | 21.11x |
| codex-five-hour-limit-replica | 3840x2160@60 | 289:319 | 22.84 | 22.50 | 3.64 | 3.18 | 6.28x | 7.17x |
| figma-launch | 1080x1080@30 | 946:976 | 85.48 | 69.76 | 3.00 | 2.35 | 28.52x | 36.30x |
| frame-md-launch-storyboard | 1920x1080@30 | 889:919 | 52.07 | 52.73 | 3.61 | 2.97 | 14.42x | 17.54x |
| heygen-01-ui-sting | 720x720@30 | 147:177 | 13.88 | 13.35 | 0.84 | 1.00 | 16.46x | 13.81x |
| heygen-02-bouncy-ui | 1080x1080@30 | 167:197 | 12.72 | 12.70 | 0.77 | 1.06 | 16.48x | 12.05x |
| heygen-03-message-sting | 720x720@30 | 177:207 | 15.25 | 14.54 | 0.80 | 1.00 | 19.11x | 15.29x |
| heygen-04-generate-reel | 720x1280@30 | 162:192 | 20.18 | 17.96 | 1.04 | 1.14 | 19.33x | 17.77x |
| heygen-hero | 720x720@30 | 798:828 | 26.20 | 26.36 | 0.89 | 1.00 | 29.50x | 26.12x |
| hyperframes-launch | 1920x1080@30 | 732:762 | 44.36 | 37.02 | 2.62 | 2.46 | 16.96x | 18.06x |
| inspector-launch | 1920x1080@30 | 660:690 | 171.28 | 165.35 | 4.80 | 3.82 | 35.69x | 44.85x |
| k3-promo | 1920x1080@30 | 232:262 | 21.51 | 16.06 | 3.60 | 3.37 | 5.97x | 6.39x |
| liquid-brand-refraction | 1920x1080@30 | 75:105 | 55.70 | 55.65 | 40.62 | 4.88 | 1.37x | 11.40x |
| pr-to-video-launch | 1920x1080@30 | 435:465 | 34.65 | 32.06 | 1.81 | 1.77 | 19.18x | 19.61x |
| sfx-music-launch | 1920x1080@30 | 492:522 | 31.24 | 26.59 | 2.07 | 2.01 | 15.09x | 15.56x |
| spacex-launch | 1920x1080@30 | 577:607 | 28.25 | 22.83 | 1.98 | 2.04 | 14.26x | 13.88x |
| texture-launch-video | 1920x1080@30 | 314:344 | 31.35 | 23.35 | 2.18 | 1.68 | 14.39x | 18.62x |
| timeline-launch | 1920x1080@30 | 488:518 | 28.92 | 23.98 | 1.74 | 1.69 | 16.60x | 17.07x |
| variables-launch | 1920x1080@30 | 639:669 | 66.78 | 72.36 | 4.48 | 3.00 | 14.90x | 22.27x |
| vfx-heygen-combined | 1920x1080@30 | 379:409 | 54.95 | 55.60 | 5.84 | 4.23 | 9.40x | 12.98x |
| website-to-hyperframes | 1920x1080@30 | 612:642 | 38.82 | 38.04 | 2.16 | 2.07 | 17.99x | 18.76x |

表内单位均为秒。`claude-paper-launch` 的 HF 失败原因是原始项目缺少音频文件。

### 2.3 本轮改动：显式 line-height 按 1/64px 量化（r45 → r46，同条件复测）

本轮改动：`shaped_line_height_px` 的 explicit 分支与三条文本路径（measure_text、measure_line、rasterize_glyphs）统一按 `round(lh × 64) / 64` 量化，Buffer 初始 Metrics、run.line_height 与 baseline_offset 使用同一量化值，与 Chrome LayoutUnit（1/64px）模型对齐；Chrome headless 探针验证行框高度与多行堆叠步长精确一致（44.544px × 1.54 → 68.59375px = 4390/64，五行堆叠总高与步长同值）。normal 分支保持整数取整：Chrome 11 字体族 × 17 字号共 187 个样本的 normal 行框高度全部为整数，Hanken Grotesk（upem 1000，fsSelection 0xc0 USE_TYPO_METRICS，比率 1.303）整数取整与 Chrome 完全一致，1/64 量化反而会产生非整数，故不采用。计时对机器负载敏感，下表为同安静条件下串行复测的 r45 与 r46 代码耗时对比，单位秒。

| 项目 | r45 CPU（复测） | r46 CPU | 变化 | r45 GPU（复测） | r46 GPU | 变化 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| HF-heygen-stripe | 2.18 | 2.15 | -1.7% | 1.94 | 1.97 | +1.4% |
| claude-design-send-hyperframes-launch | 2.82 | 2.65 | -5.7% | 2.29 | 2.32 | +1.4% |
| claude-paper-launch | 2.45 | 2.63 | +7.5% | 2.38 | 2.45 | +3.3% |
| cloud-render-launch | 1.49 | 1.51 | +1.1% | 1.45 | 1.46 | +0.3% |
| codex-five-hour-limit-replica | 3.62 | 3.64 | +0.7% | 3.15 | 3.18 | +1.0% |
| figma-launch | 2.74 | 3.00 | +9.5% | 2.52 | 2.35 | -6.7% |
| frame-md-launch-storyboard | 3.50 | 3.61 | +3.2% | 2.92 | 2.97 | +1.6% |
| heygen-01-ui-sting | 0.82 | 0.84 | +2.7% | 0.99 | 1.00 | +1.2% |
| heygen-02-bouncy-ui | 0.79 | 0.77 | -1.9% | 1.05 | 1.06 | +0.1% |
| heygen-03-message-sting | 0.77 | 0.80 | +4.2% | 0.95 | 1.00 | +5.4% |
| heygen-04-generate-reel | 0.98 | 1.04 | +6.0% | 1.12 | 1.14 | +1.7% |
| heygen-hero | 0.92 | 0.89 | -3.1% | 1.02 | 1.00 | -2.1% |
| hyperframes-launch | 2.64 | 2.62 | -1.0% | 2.62 | 2.46 | -6.4% |
| inspector-launch | 4.73 | 4.80 | +1.4% | 3.80 | 3.82 | +0.5% |
| k3-promo | 3.28 | 3.60 | +9.7% | 3.30 | 3.37 | +2.2% |
| liquid-brand-refraction | 40.45 | 40.62 | +0.4% | 4.85 | 4.88 | +0.7% |
| pr-to-video-launch | 1.78 | 1.81 | +1.7% | 1.74 | 1.77 | +1.4% |
| sfx-music-launch | 1.89 | 2.07 | +9.4% | 1.97 | 2.01 | +2.0% |
| spacex-launch | 1.97 | 1.98 | +0.7% | 1.91 | 2.04 | +6.5% |
| texture-launch-video | 2.10 | 2.18 | +4.0% | 1.59 | 1.68 | +5.8% |
| timeline-launch | 1.56 | 1.74 | +11.7% | 1.55 | 1.69 | +9.5% |
| variables-launch | 4.65 | 4.48 | -3.7% | 2.97 | 3.00 | +0.8% |
| vfx-heygen-combined | 5.56 | 5.84 | +5.1% | 4.04 | 4.23 | +4.9% |
| website-to-hyperframes | 2.07 | 2.16 | +4.3% | 2.04 | 2.07 | +1.4% |
| 合计（24 项） | 95.75 | 97.43 | +1.8% | 54.17 | 54.92 | +1.4% |

画质影响见第 3 节：`spacex-launch` 对 HF-normal 段 MAE CPU 从 3.305 变为 3.296，GPU 从 3.338 变为 3.320；单帧 587 的 `#resp` rect 高度 6365.31 → 6365.03，与 Chrome 6364.59 的距离从 0.72px 缩至 0.44px（r46 值为精确 1/64 倍数 6365.03125），offsetHeight 6365 不变；`pr-to-video-launch` 段 MAE 从 1.316 变为 1.318。24 项无单项 MAE 回退超过 0.05，最大单项变化 +0.005（`claude-paper-launch` GPU-CPU）。

## 3. 画质对比

### 3.1 OpenCat 与 HyperFrames 正常渲染的差异

以 HF-normal 输出为基准。数值越小越接近：MAE 越低越好，SSIM 越接近 1 越好，PSNR 越高越好。

| 项目 | CPU MAE | CPU SSIM | CPU PSNR | GPU MAE | GPU SSIM | GPU PSNR | GPU-CPU MAE | GPU-CPU SSIM | GPU-CPU PSNR |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| HF-heygen-stripe | 1.636 | 0.9822 | 35.86 | 1.683 | 0.9821 | 35.74 | 0.730 | 0.9961 | 47.59 |
| claude-design-send-hyperframes-launch | 1.360 | 0.9883 | 38.69 | 1.375 | 0.9882 | 38.57 | 0.788 | 0.9947 | 49.26 |
| claude-paper-launch | — | — | — | — | — | — | 0.193 | 0.9991 | 52.42 |
| cloud-render-launch | 1.143 | 0.9948 | 34.86 | 1.147 | 0.9947 | 34.75 | 0.130 | 0.9995 | 48.23 |
| codex-five-hour-limit-replica | 0.122 | 0.9991 | 43.83 | 0.126 | 0.9991 | 43.62 | 0.050 | 0.9997 | 51.65 |
| figma-launch | 1.175 | 0.9901 | 41.07 | 1.142 | 0.9902 | 41.29 | 0.695 | 0.9943 | 48.21 |
| frame-md-launch-storyboard | 1.583 | 0.9858 | 32.84 | 1.629 | 0.9856 | 32.81 | 0.661 | 0.9971 | 47.88 |
| heygen-01-ui-sting | 2.097 | 0.9963 | 32.76 | 2.138 | 0.9961 | 32.61 | 0.291 | 0.9991 | 45.27 |
| heygen-02-bouncy-ui | 1.256 | 0.9949 | 32.80 | 1.284 | 0.9947 | 32.69 | 0.166 | 0.9994 | 47.05 |
| heygen-03-message-sting | 1.059 | 0.9869 | 35.47 | 1.100 | 0.9866 | 35.32 | 0.488 | 0.9965 | 44.82 |
| heygen-04-generate-reel | 0.737 | 0.9944 | 39.14 | 0.776 | 0.9940 | 38.94 | 0.404 | 0.9978 | 47.97 |
| heygen-hero | 0.598 | 0.9958 | 47.54 | 0.597 | 0.9958 | 47.55 | 0.433 | 0.9975 | 50.10 |
| hyperframes-launch | 1.527 | 0.9896 | 32.33 | 1.523 | 0.9894 | 32.21 | 0.502 | 0.9986 | 45.25 |
| inspector-launch | 2.544 | 0.9632 | 35.67 | 2.594 | 0.9622 | 35.56 | 1.653 | 0.9921 | 44.31 |
| k3-promo | 1.548 | 0.9922 | 35.06 | 1.587 | 0.9922 | 34.98 | 0.313 | 0.9985 | 45.96 |
| liquid-brand-refraction | 34.103 | 0.9579 | 19.16 | 32.995 | 0.9651 | 19.72 | 1.799 | 0.9886 | 31.72 |
| pr-to-video-launch | 1.318 | 0.9750 | 31.60 | 1.427 | 0.9746 | 31.44 | 0.394 | 0.9986 | 48.63 |
| sfx-music-launch | 1.040 | 0.9987 | 52.04 | 1.040 | 0.9987 | 52.05 | 0.018 | 0.9999 | 62.95 |
| spacex-launch | 3.296 | 0.9821 | 27.00 | 3.320 | 0.9814 | 26.76 | 0.715 | 0.9984 | 39.32 |
| texture-launch-video | 1.468 | 0.9948 | 33.94 | 1.466 | 0.9948 | 33.85 | 0.155 | 0.9995 | 49.43 |
| timeline-launch | 0.169 | 0.9988 | 41.83 | 0.174 | 0.9987 | 41.55 | 0.083 | 0.9997 | 49.12 |
| variables-launch | 2.237 | 0.9743 | 37.30 | 2.299 | 0.9742 | 37.29 | 1.198 | 0.9925 | 46.49 |
| vfx-heygen-combined | 1.575 | 0.9899 | 33.98 | 1.581 | 0.9899 | 33.90 | 0.145 | 0.9993 | 50.34 |
| website-to-hyperframes | 0.711 | 0.9948 | 37.98 | 0.717 | 0.9948 | 37.92 | 0.346 | 0.9982 | 49.57 |

汇总（剔除 `claude-paper-launch` 与 `liquid-brand-refraction`，共 22 项）：

| 对比 | 项目数 | 平均 MAE | 平均 SSIM | 最低 SSIM | 平均 PSNR (dB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| OpenCat CPU vs HF-normal | 22 | 1.373 | 0.9892 | 0.9632 | 36.98 |
| OpenCat GPU vs HF-normal | 22 | 1.397 | 0.9890 | 0.9622 | 36.88 |
| OpenCat GPU vs OpenCat CPU（全部 24 项） | 24 | 0.515 | 0.9973 | 0.9886 | 47.65 |

OpenCat CPU 与 OpenCat GPU 对 HF-normal 的平均 SSIM 分别为 0.9892 和 0.9890，平均 PSNR 分别为 36.98 dB 和 36.88 dB。两条腿接近 HF-normal，但不等价于 HF-normal。主要原因包括字体光栅化、抗锯齿、文本度量和子像素定位差异。

OpenCat GPU 与 CPU 的平均 MAE 为 0.515，平均 SSIM 为 0.9973，平均 PSNR 为 47.65 dB。两条腿在绝大多数项目上几乎一致。`liquid-brand-refraction` 的 GPU-CPU MAE 为 1.799，SSIM 为 0.9886，说明硬件 WebGL 光栅与 SwiftShader 存在可测差异。

偏差较大的项目：

- `claude-design-send-hyperframes-launch`：OpenCat CPU 对 HF-normal 的 MAE 为 1.360，SSIM 为 0.9883。此前巡检已确认该项目存在时间线参考漂移。
- `spacex-launch`：CPU MAE 为 3.296，SSIM 为 0.9821。r45 布局量化与本轮显式行高量化后，段 MAE 相对 r45 的 3.305 变为 3.296（GPU 相对 3.338 变为 3.320）；剩余差异来自字体光栅化与 caret 相位。
- `liquid-brand-refraction`：OpenCat CPU/GPU 对 HF-normal 的 MAE 为 34.103/32.995。HyperFrames 缺失 Three.js 模块，因此该行不能用于画质结论。

### 3.2 各模式相对项目 SWGL 参考视频的差异

参考视频为 `hyperframes-launches` 项目 `renders/*_swgl.mp4`。`claude-paper-launch` 无参考视频。单元格格式为 `MAE / SSIM / PSNR`。

| 项目 | HF-normal | OpenCat CPU | OpenCat GPU |
| --- | --- | --- | --- |
| HF-heygen-stripe | 1.23 / 0.9907 / 38.25 | 1.90 / 0.9801 / 34.04 | 1.96 / 0.9800 / 33.96 |
| claude-design-send-hyperframes-launch | 14.55 / 0.9240 / 21.05 | 14.48 / 0.9233 / 21.03 | 14.48 / 0.9232 / 21.03 |
| cloud-render-launch | 1.29 / 0.9934 / 33.90 | 0.72 / 0.9924 / 33.34 | 0.73 / 0.9923 / 33.28 |
| codex-five-hour-limit-replica | 0.08 / 0.9997 / 52.33 | 0.12 / 0.9991 / 43.96 | 0.13 / 0.9991 / 43.65 |
| figma-launch | 1.53 / 0.9876 / 39.98 | 1.83 / 0.9859 / 38.15 | 1.78 / 0.9860 / 38.26 |
| frame-md-launch-storyboard | 2.10 / 0.9801 / 29.85 | 2.49 / 0.9766 / 29.83 | 2.47 / 0.9765 / 29.84 |
| heygen-01-ui-sting | 1.26 / 0.9981 / 38.84 | 1.38 / 0.9954 / 32.23 | 1.41 / 0.9952 / 32.09 |
| heygen-02-bouncy-ui | 3.01 / 0.9937 / 24.37 | 3.51 / 0.9892 / 23.81 | 3.51 / 0.9890 / 23.79 |
| heygen-03-message-sting | 3.05 / 0.9543 / 25.96 | 3.23 / 0.9506 / 25.84 | 3.26 / 0.9503 / 25.84 |
| heygen-04-generate-reel | 1.05 / 0.9966 / 41.32 | 1.34 / 0.9942 / 37.57 | 1.35 / 0.9937 / 37.40 |
| heygen-hero | 1.42 / 0.9960 / 46.22 | 1.55 / 0.9951 / 44.55 | 1.55 / 0.9951 / 44.57 |
| hyperframes-launch | 1.39 / 0.9939 / 40.88 | 1.85 / 0.9916 / 33.20 | 1.90 / 0.9914 / 33.06 |
| inspector-launch | 2.20 / 0.9807 / 36.57 | 3.07 / 0.9621 / 34.12 | 2.76 / 0.9613 / 34.20 |
| k3-promo | 0.74 / 0.9960 / 36.67 | 1.46 / 0.9908 / 32.93 | 1.50 / 0.9907 / 32.86 |
| liquid-brand-refraction | 34.55 / 0.9564 / 19.03 | 1.21 / 0.9951 / 43.31 | 2.68 / 0.9856 / 31.28 |
| pr-to-video-launch | 1.18 / 0.9953 / 37.10 | 1.71 / 0.9751 / 32.21 | 1.92 / 0.9747 / 32.03 |
| sfx-music-launch | 1.67 / 0.9991 / 42.79 | 2.54 / 0.9986 / 42.19 | 2.54 / 0.9986 / 42.19 |
| spacex-launch | 3.88 / 0.9769 / 25.24 | 2.63 / 0.9807 / 26.41 | 2.77 / 0.9800 / 26.20 |
| texture-launch-video | 0.18 / 0.9993 / 48.85 | 1.48 / 0.9947 / 34.05 | 1.48 / 0.9948 / 33.95 |
| timeline-launch | 1.17 / 0.9988 / 45.87 | 1.24 / 0.9981 / 41.11 | 1.25 / 0.9980 / 40.92 |
| variables-launch | 2.61 / 0.9812 / 31.55 | 3.41 / 0.9668 / 30.60 | 3.47 / 0.9667 / 30.62 |
| vfx-heygen-combined | 1.62 / 0.9932 / 33.23 | 1.56 / 0.9879 / 31.87 | 1.56 / 0.9878 / 31.82 |
| website-to-hyperframes | 1.34 / 0.9952 / 38.06 | 1.46 / 0.9936 / 36.17 | 1.46 / 0.9936 / 36.11 |

汇总（剔除 `liquid-brand-refraction`，共 22 项）：

| 模式 | 平均 MAE | 平均 SSIM | 平均 PSNR (dB) |
| --- | ---: | ---: | ---: |
| HF-normal | 2.207 | 0.9874 | 36.77 |
| OpenCat CPU（22 项） | 2.498 | 0.9828 | 33.60 |
| OpenCat GPU（22 项） | 2.511 | 0.9826 | 33.53 |

HF-normal 平均更接近 SWGL 参考：HF-normal SSIM 为 0.9874，OpenCat CPU 为 0.9828，OpenCat GPU 为 0.9826。这与第 3.1 节的浏览器渲染差异一致。`liquid-brand-refraction` 的 HF-normal 对参考 MAE 为 34.55，原因是 HyperFrames 404 缺失 Three.js；OpenCat CPU/GPU 对参考 MAE 为 1.208/2.684，均可正常渲染。相对 r45，OpenCat CPU/GPU 对参考的平均 MAE 从 2.500/2.512 变为 2.498/2.511，改善主要来自 `spacex-launch`（CPU 2.672→2.630，GPU 2.788→2.769），其余项目变化 ≤0.004。

## 4. 结论与限制

- OpenCat 的主要优势是速度。以 HF-normal 为基线，OpenCat CPU 软腿总耗时降至 1/10.12，OpenCat GPU 硬腿总耗时降至 1/18.29。
- OpenCat GPU 硬腿对 WebGL 与高分辨率项目收益最大。OpenCat CPU 软腿在小尺寸项目中启动更轻。
- HyperFrames 的 `--no-browser-gpu` 在本机未改变像素输出。23 个成功项目的 HF-normal 与 HF-soft 输出逐字节相同。
- OpenCat 两条腿相对 HF-normal 的平均 SSIM 分别为 0.9892 和 0.9890。相对 SWGL 参考，HF-normal 略近，OpenCat CPU/GPU 平均 SSIM 分别为 0.9828 和 0.9826。
- 本轮（`d912cd77`）显式 line-height 向 Chrome LayoutUnit 对齐：`shaped_line_height_px` explicit 分支与 measure_text、measure_line、rasterize_glyphs 三条路径统一按 `round(lh × 64) / 64` 量化，Buffer Metrics、run.line_height 与 baseline_offset 同值；Chrome 探针验证行框高度与多行堆叠步长精确一致（44.544px × 1.54 → 68.59375 = 4390/64）。normal 分支保持整数取整：Chrome 187 个样本（11 字体族 × 17 字号）normal 行高全为整数，Hanken Grotesk 整数取整精确一致，1/64 量化反而不匹配。单帧验证：spacex 帧 587 `#resp` rect 高度 6365.31→6365.03（r46 为精确 1/64 倍数 6365.03125），距 Chrome 6364.59 从 0.72px 缩至 0.44px，offsetHeight 6365 与 translateY 5738.4 不变；pr-to-video 帧 445 段 MAE 1.234→1.236。全量 24 项无单项 MAE 回退超过 0.05：spacex 段 MAE CPU 3.305→3.296、GPU 3.338→3.320，最大单项变化 +0.005。同条件复测 CPU 总耗时 95.75→97.43 s、GPU 54.17→54.92 s。仅改 core，engine 未动。
- r46 文本宽度诊断（证据 `out/prof/r46_diag/evidence.json`）：主导字体 Hanken Grotesk / Spline Sans Mono 在代表性样本上的布局宽度与 Chrome 差 ≤0.07px，此前怀疑的约 0.5px 系统性超差不复现；Chrome 行宽为精确 1/64 LayoutUnit 倍数，OpenCat 为 f32 累加，残差为双向量化噪声；尾随 letter-spacing 两引擎行为一致（Auto + 1px：Chrome 44.71875 = 40.71875 + 4×1）。Newsreader italic 30px 宽度差 4.29px（229.35 vs 233.64）的根因是可变字体 opsz 轴未按字号实例化：Chrome 按 opsz=font-size 实例化，OpenCat 用默认 opsz=18 塑形；修复需可变字体轴实例化，留待后续轮次。spacex 帧 587 `#resp` 高度剩余 0.4375px 累计差与文本宽度累计同源，待 opsz 实例化后再评估。
- `pr-to-video-launch` 与 `spacex-launch` 的 SWGL 参考均为 2026-10 旧渲染，与现行管线的系统性差异已在 r45 轮分析。本轮对参考的变化很小：spacex CPU/GPU 参考 MAE 分别下降 0.041/0.019，其余项目 ≤0.004。
- `claude-design-send-hyperframes-launch` 对 SWGL 参考的 MAE 不是回退。该 SWGL 参考是 2026-10 的旧渲染，标题用 hhea 位置；HF-normal 与 r41/r45/r46 用 win 位置，旧参考已过时。
- 本轮为 30 帧片段测量，计时包含启动和媒体准备成本。全片渲染会摊薄固定成本，加速比会低于短片段结果。
- 本轮每项单次测量，未做多轮重复置信区间。机器温度、磁盘缓存和后台进程会带来小幅波动；跨轮次耗时对比以同条件复测为准。
- HyperFrames 版本差异：本次使用本机缓存 v0.9.72。`liquid-brand-refraction` 的 `package.json` 固定 `0.7.94`；版本差异可能影响该项目的文件服务和 Three.js 加载。

原始数据位于 `out/prof/r46_compare/results.json`、`metrics_pair.json`、`metrics_ref.json` 与 `summary.json`；上一轮基线位于 `out/prof/r45_compare/`，同条件复测数据位于 `out/prof/r46_diag/r45re/`。这些数据未纳入 Git。
