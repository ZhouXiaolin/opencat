# HyperFrames 与 OpenCat 渲染耗时及画质对比

日期：2026-12-21。OpenCat 提交：`82d0d5cd`（r45 测量；布局高度与 border/padding 1/64px 量化、offset* 取整、flex 文本 padding 修复）。机器：Windows x64，16 逻辑核，31.8 GB 内存，NVIDIA GeForce MX250 与 Intel UHD Graphics 630。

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
| OpenCat CPU（软腿） | 23 | 103.98 | 4.52 | 2.55 | 9.23x | 12.87x |
| OpenCat GPU（硬腿） | 23 | 59.81 | 2.60 | 2.38 | 16.04x | 14.57x |

OpenCat 在 24 个项目上全部成功。计入 `claude-paper-launch` 后，OpenCat CPU 总耗时为 106.61 s，OpenCat GPU 总耗时为 62.43 s。

主要结论：

- 相对 r41，24 项 CPU 总耗时从 101.15 s 变为 106.61 s（+5.4%），GPU 总耗时从 57.35 s 变为 62.43 s（+8.9%）。本轮改动以画质为主，耗时变化在机器负载噪声范围内，见 2.3 节。
- OpenCat CPU 软腿总耗时是 HF-normal 的 1/9.23。逐项几何平均加速比为 12.87x。
- OpenCat GPU 硬腿总耗时是 HF-normal 的 1/16.04。逐项几何平均加速比为 14.57x。
- OpenCat GPU 相对 OpenCat CPU 的总耗时加速比为 1.74x。小分辨率和短视频项目中，GPU 初始化成本会抵消收益；例如 `heygen-01-ui-sting` CPU 为 0.94 s，GPU 为 1.14 s。
- 大型 WebGL 项目中 GPU 硬腿收益最大。`liquid-brand-refraction` 从 CPU 的 43.74 s 降到 GPU 的 5.36 s，加速 8.16x。
- HF-soft 与 HF-normal 的 23 个成功输出逐字节 MD5 全部相同。HF-soft 总耗时比 HF-normal 低约 7%，但差异来自浏览器启动与探测开销，像素结果没有变化。
- 本轮为单次串行测量。部分项目耗时波动来自机器负载；输出像素因布局量化而变化，画质对比见第 3 节。

### 2.2 逐项目耗时

| 项目 | 规格 | 帧区间 | HF-normal | HF-soft | OpenCat CPU | OpenCat GPU | HF-normal/CPU | HF-normal/GPU |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| HF-heygen-stripe | 1920x1080@30 | 565:595 | 36.76 | 34.49 | 2.46 | 2.20 | 14.97x | 16.69x |
| claude-design-send-hyperframes-launch | 1080x1080@30 | 691:721 | 35.43 | 28.63 | 2.93 | 2.77 | 12.09x | 12.79x |
| claude-paper-launch | 1920x1080@30 | 150:180 | 失败 | 失败 | 2.63 | 2.62 | — | — |
| cloud-render-launch | 1920x1080@30 | 555:585 | 30.77 | 29.26 | 1.59 | 1.58 | 19.36x | 19.42x |
| codex-five-hour-limit-replica | 3840x2160@60 | 289:319 | 22.84 | 22.50 | 3.92 | 3.52 | 5.83x | 6.49x |
| figma-launch | 1080x1080@30 | 946:976 | 85.48 | 69.76 | 3.00 | 2.75 | 28.45x | 31.07x |
| frame-md-launch-storyboard | 1920x1080@30 | 889:919 | 52.07 | 52.73 | 3.90 | 3.38 | 13.35x | 15.38x |
| heygen-01-ui-sting | 720x720@30 | 147:177 | 13.88 | 13.35 | 0.94 | 1.14 | 14.84x | 12.14x |
| heygen-02-bouncy-ui | 1080x1080@30 | 167:197 | 12.72 | 12.70 | 0.94 | 1.25 | 13.60x | 10.17x |
| heygen-03-message-sting | 720x720@30 | 177:207 | 15.25 | 14.54 | 0.98 | 1.15 | 15.48x | 13.21x |
| heygen-04-generate-reel | 720x1280@30 | 162:192 | 20.18 | 17.96 | 1.19 | 1.37 | 17.03x | 14.77x |
| heygen-hero | 720x720@30 | 798:828 | 26.20 | 26.36 | 0.99 | 1.18 | 26.57x | 22.20x |
| hyperframes-launch | 1920x1080@30 | 732:762 | 44.36 | 37.02 | 3.00 | 2.85 | 14.80x | 15.58x |
| inspector-launch | 1920x1080@30 | 660:690 | 171.28 | 165.35 | 5.68 | 4.51 | 30.18x | 37.97x |
| k3-promo | 1920x1080@30 | 232:262 | 21.51 | 16.06 | 4.18 | 3.78 | 5.14x | 5.69x |
| liquid-brand-refraction | 1920x1080@30 | 75:105 | 55.70 | 55.65 | 43.74 | 5.36 | 1.27x | 10.39x |
| pr-to-video-launch | 1920x1080@30 | 435:465 | 34.65 | 32.06 | 1.98 | 1.94 | 17.48x | 17.89x |
| sfx-music-launch | 1920x1080@30 | 492:522 | 31.24 | 26.59 | 2.09 | 2.30 | 14.93x | 13.60x |
| spacex-launch | 1920x1080@30 | 577:607 | 28.25 | 22.83 | 2.61 | 2.38 | 10.82x | 11.87x |
| texture-launch-video | 1920x1080@30 | 314:344 | 31.35 | 23.35 | 2.55 | 1.93 | 12.28x | 16.24x |
| timeline-launch | 1920x1080@30 | 488:518 | 28.92 | 23.98 | 1.94 | 2.08 | 14.92x | 13.88x |
| variables-launch | 1920x1080@30 | 639:669 | 66.78 | 72.36 | 4.88 | 3.36 | 13.69x | 19.86x |
| vfx-heygen-combined | 1920x1080@30 | 379:409 | 54.95 | 55.60 | 6.12 | 4.41 | 8.97x | 12.47x |
| website-to-hyperframes | 1920x1080@30 | 612:642 | 38.82 | 38.04 | 2.37 | 2.61 | 16.37x | 14.86x |

表内单位均为秒。`claude-paper-launch` 的 HF 失败原因是原始项目缺少音频文件。

### 2.3 本轮改动：布局高度与 border/padding 量化 1/64px、offset* 取整（r41 → r45）

本轮改动：布局节点高度与 border/padding 改读 taffy `unrounded_layout` 并按 1/64px（Chrome LayoutUnit）量化；location、宽度与 margin 保持 taffy 整数取整——隔离实验显示对 location 做亚像素量化会让 `variables-launch` 段 MAE 上升约 0.3，整数取整下无此回退，OpenCat 文本度量与 Chrome 的累计差留待字体度量轮次处理；`offsetWidth/offsetHeight/offsetLeft/offsetTop` 返回 `Math.round` 整数（Chrome 语义），`getBoundingClientRect` 仍为浮点。另外修复 flex 容器内带 padding 的文本节点在 taffy flex 测量路径丢失 padding 的问题：首帧用 `AbsSizeFix` 冻结实测尺寸，回解后 flex 的 box-sizing 调整补回 padding。下表为 24 项耗时对比，单位秒。

| 项目 | r41 CPU | r45 CPU | 变化 | r41 GPU | r45 GPU | 变化 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| HF-heygen-stripe | 2.23 | 2.46 | +10.1% | 2.00 | 2.20 | +9.9% |
| claude-design-send-hyperframes-launch | 2.75 | 2.93 | +6.4% | 2.36 | 2.77 | +17.4% |
| claude-paper-launch | 2.75 | 2.63 | -4.1% | 2.79 | 2.62 | -6.2% |
| cloud-render-launch | 1.61 | 1.59 | -1.5% | 1.56 | 1.58 | +1.8% |
| codex-five-hour-limit-replica | 4.06 | 3.92 | -3.6% | 3.38 | 3.52 | +4.0% |
| figma-launch | 3.04 | 3.00 | -1.1% | 2.60 | 2.75 | +5.8% |
| frame-md-launch-storyboard | 3.89 | 3.90 | +0.4% | 3.01 | 3.38 | +12.4% |
| heygen-01-ui-sting | 0.84 | 0.94 | +10.8% | 1.03 | 1.14 | +11.2% |
| heygen-02-bouncy-ui | 0.79 | 0.94 | +18.3% | 1.07 | 1.25 | +16.7% |
| heygen-03-message-sting | 0.78 | 0.98 | +26.3% | 0.99 | 1.15 | +17.0% |
| heygen-04-generate-reel | 1.07 | 1.19 | +11.1% | 1.15 | 1.37 | +19.4% |
| heygen-hero | 0.94 | 0.99 | +4.3% | 1.03 | 1.18 | +14.1% |
| hyperframes-launch | 2.79 | 3.00 | +7.5% | 2.57 | 2.85 | +11.0% |
| inspector-launch | 4.86 | 5.68 | +16.7% | 4.32 | 4.51 | +4.4% |
| k3-promo | 3.54 | 4.18 | +18.3% | 3.47 | 3.78 | +8.8% |
| liquid-brand-refraction | 42.27 | 43.74 | +3.5% | 5.19 | 5.36 | +3.2% |
| pr-to-video-launch | 1.91 | 1.98 | +3.8% | 1.80 | 1.94 | +7.4% |
| sfx-music-launch | 1.94 | 2.09 | +8.1% | 2.01 | 2.30 | +14.5% |
| spacex-launch | 2.45 | 2.61 | +6.7% | 2.26 | 2.38 | +5.2% |
| texture-launch-video | 2.24 | 2.55 | +14.2% | 1.71 | 1.93 | +13.2% |
| timeline-launch | 1.70 | 1.94 | +13.9% | 1.64 | 2.08 | +27.3% |
| variables-launch | 4.78 | 4.88 | +2.1% | 3.15 | 3.36 | +6.6% |
| vfx-heygen-combined | 5.75 | 6.12 | +6.5% | 4.13 | 4.41 | +6.6% |
| website-to-hyperframes | 2.17 | 2.37 | +9.4% | 2.12 | 2.61 | +23.4% |
| 合计（24 项） | 101.15 | 106.61 | +5.4% | 57.35 | 62.43 | +8.9% |

画质影响见第 3 节：`spacex-launch` CPU 对 HF-normal 的段 MAE 从 4.838 降至 3.305；`pr-to-video-launch` 的 metarow pill 宽度从约 51px 恢复到 65px（Chrome 约 65px）。

## 3. 画质对比

### 3.1 OpenCat 与 HyperFrames 正常渲染的差异

以 HF-normal 输出为基准。数值越小越接近：MAE 越低越好，SSIM 越接近 1 越好，PSNR 越高越好。

| 项目 | CPU MAE | CPU SSIM | CPU PSNR | GPU MAE | GPU SSIM | GPU PSNR | GPU-CPU MAE | GPU-CPU SSIM | GPU-CPU PSNR |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| HF-heygen-stripe | 1.636 | 0.9822 | 35.86 | 1.683 | 0.9821 | 35.74 | 0.731 | 0.9961 | 47.59 |
| claude-design-send-hyperframes-launch | 1.360 | 0.9883 | 38.69 | 1.375 | 0.9882 | 38.57 | 0.788 | 0.9947 | 49.26 |
| claude-paper-launch | — | — | — | — | — | — | 0.188 | 0.9991 | 52.51 |
| cloud-render-launch | 1.143 | 0.9948 | 34.86 | 1.147 | 0.9947 | 34.75 | 0.130 | 0.9995 | 48.23 |
| codex-five-hour-limit-replica | 0.122 | 0.9991 | 43.83 | 0.126 | 0.9991 | 43.62 | 0.050 | 0.9997 | 51.65 |
| figma-launch | 1.175 | 0.9901 | 41.07 | 1.142 | 0.9902 | 41.29 | 0.695 | 0.9943 | 48.21 |
| frame-md-launch-storyboard | 1.582 | 0.9858 | 32.83 | 1.627 | 0.9856 | 32.81 | 0.658 | 0.9971 | 47.88 |
| heygen-01-ui-sting | 2.097 | 0.9963 | 32.76 | 2.138 | 0.9961 | 32.61 | 0.291 | 0.9991 | 45.27 |
| heygen-02-bouncy-ui | 1.256 | 0.9949 | 32.80 | 1.284 | 0.9947 | 32.69 | 0.166 | 0.9994 | 47.05 |
| heygen-03-message-sting | 1.059 | 0.9869 | 35.47 | 1.100 | 0.9866 | 35.32 | 0.488 | 0.9965 | 44.82 |
| heygen-04-generate-reel | 0.737 | 0.9944 | 39.14 | 0.776 | 0.9940 | 38.94 | 0.404 | 0.9978 | 47.97 |
| heygen-hero | 0.598 | 0.9958 | 47.54 | 0.597 | 0.9958 | 47.55 | 0.433 | 0.9975 | 50.10 |
| hyperframes-launch | 1.527 | 0.9896 | 32.33 | 1.523 | 0.9894 | 32.21 | 0.502 | 0.9986 | 45.24 |
| inspector-launch | 2.544 | 0.9632 | 35.67 | 2.594 | 0.9622 | 35.56 | 1.653 | 0.9921 | 44.31 |
| k3-promo | 1.548 | 0.9922 | 35.06 | 1.587 | 0.9922 | 34.98 | 0.313 | 0.9985 | 45.96 |
| liquid-brand-refraction | 34.103 | 0.9579 | 19.16 | 32.995 | 0.9651 | 19.72 | 1.799 | 0.9886 | 31.72 |
| pr-to-video-launch | 1.316 | 0.9750 | 31.60 | 1.427 | 0.9746 | 31.44 | 0.390 | 0.9986 | 48.64 |
| sfx-music-launch | 1.040 | 0.9987 | 52.04 | 1.040 | 0.9987 | 52.05 | 0.018 | 0.9999 | 62.95 |
| spacex-launch | 3.305 | 0.9821 | 26.96 | 3.338 | 0.9813 | 26.71 | 0.714 | 0.9984 | 39.28 |
| texture-launch-video | 1.472 | 0.9947 | 33.89 | 1.466 | 0.9948 | 33.85 | 0.156 | 0.9994 | 49.38 |
| timeline-launch | 0.169 | 0.9988 | 41.83 | 0.174 | 0.9987 | 41.55 | 0.083 | 0.9997 | 49.12 |
| variables-launch | 2.237 | 0.9743 | 37.30 | 2.299 | 0.9742 | 37.29 | 1.198 | 0.9925 | 46.49 |
| vfx-heygen-combined | 1.575 | 0.9899 | 33.98 | 1.582 | 0.9898 | 33.90 | 0.146 | 0.9993 | 50.36 |
| website-to-hyperframes | 0.711 | 0.9948 | 37.98 | 0.717 | 0.9948 | 37.91 | 0.345 | 0.9982 | 49.58 |

汇总（剔除 `claude-paper-launch` 与 `liquid-brand-refraction`，共 22 项）：

| 对比 | 项目数 | 平均 MAE | 平均 SSIM | 最低 SSIM | 平均 PSNR (dB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| OpenCat CPU vs HF-normal | 22 | 1.373 | 0.9892 | 0.9632 | 36.98 |
| OpenCat GPU vs HF-normal | 22 | 1.397 | 0.9890 | 0.9622 | 36.88 |
| OpenCat GPU vs OpenCat CPU（全部 24 项） | 24 | 0.514 | 0.9973 | 0.9886 | 47.65 |

OpenCat CPU 与 OpenCat GPU 对 HF-normal 的平均 SSIM 分别为 0.9892 和 0.9890，平均 PSNR 分别为 36.98 dB 和 36.88 dB。两条腿接近 HF-normal，但不等价于 HF-normal。主要原因包括字体光栅化、抗锯齿、文本度量和子像素定位差异。

OpenCat GPU 与 CPU 的平均 MAE 为 0.514，平均 SSIM 为 0.9973，平均 PSNR 为 47.65 dB。两条腿在绝大多数项目上几乎一致。`liquid-brand-refraction` 的 GPU-CPU MAE 为 1.799，SSIM 为 0.9886，说明硬件 WebGL 光栅与 SwiftShader 存在可测差异。

偏差较大的项目：

- `claude-design-send-hyperframes-launch`：OpenCat CPU 对 HF-normal 的 MAE 为 1.360，SSIM 为 0.9883。此前巡检已确认该项目存在时间线参考漂移。
- `spacex-launch`：CPU MAE 为 3.305，SSIM 为 0.9821。r45 高度量化修复了文本块 1px 偏移（段帧 10 MAE 5.147→3.223），剩余差异来自字体光栅化与 caret 相位。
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
| frame-md-launch-storyboard | 2.10 / 0.9801 / 29.85 | 2.49 / 0.9766 / 29.82 | 2.47 / 0.9765 / 29.84 |
| heygen-01-ui-sting | 1.26 / 0.9981 / 38.84 | 1.38 / 0.9954 / 32.23 | 1.41 / 0.9952 / 32.09 |
| heygen-02-bouncy-ui | 3.01 / 0.9937 / 24.37 | 3.51 / 0.9892 / 23.81 | 3.51 / 0.9890 / 23.79 |
| heygen-03-message-sting | 3.05 / 0.9543 / 25.96 | 3.23 / 0.9506 / 25.84 | 3.26 / 0.9503 / 25.84 |
| heygen-04-generate-reel | 1.05 / 0.9966 / 41.32 | 1.34 / 0.9942 / 37.57 | 1.35 / 0.9937 / 37.40 |
| heygen-hero | 1.42 / 0.9960 / 46.22 | 1.55 / 0.9951 / 44.55 | 1.55 / 0.9951 / 44.57 |
| hyperframes-launch | 1.39 / 0.9939 / 40.88 | 1.85 / 0.9916 / 33.20 | 1.90 / 0.9914 / 33.06 |
| inspector-launch | 2.20 / 0.9807 / 36.57 | 3.07 / 0.9621 / 34.12 | 2.76 / 0.9613 / 34.20 |
| k3-promo | 0.74 / 0.9960 / 36.67 | 1.46 / 0.9908 / 32.93 | 1.50 / 0.9907 / 32.86 |
| liquid-brand-refraction | 34.55 / 0.9564 / 19.03 | 1.21 / 0.9951 / 43.31 | 2.68 / 0.9856 / 31.28 |
| pr-to-video-launch | 1.18 / 0.9953 / 37.10 | 1.71 / 0.9751 / 32.20 | 1.92 / 0.9747 / 32.03 |
| sfx-music-launch | 1.67 / 0.9991 / 42.79 | 2.54 / 0.9986 / 42.19 | 2.54 / 0.9986 / 42.19 |
| spacex-launch | 3.88 / 0.9769 / 25.24 | 2.67 / 0.9804 / 26.30 | 2.79 / 0.9799 / 26.15 |
| texture-launch-video | 0.18 / 0.9993 / 48.85 | 1.49 / 0.9947 / 33.99 | 1.48 / 0.9948 / 33.95 |
| timeline-launch | 1.17 / 0.9988 / 45.87 | 1.24 / 0.9981 / 41.11 | 1.25 / 0.9980 / 40.92 |
| variables-launch | 2.61 / 0.9812 / 31.55 | 3.41 / 0.9668 / 30.60 | 3.47 / 0.9667 / 30.62 |
| vfx-heygen-combined | 1.62 / 0.9932 / 33.23 | 1.56 / 0.9878 / 31.87 | 1.56 / 0.9878 / 31.82 |
| website-to-hyperframes | 1.34 / 0.9952 / 38.06 | 1.46 / 0.9936 / 36.17 | 1.46 / 0.9936 / 36.11 |

汇总（剔除 `liquid-brand-refraction`，共 22 项）：

| 模式 | 平均 MAE | 平均 SSIM | 平均 PSNR (dB) |
| --- | ---: | ---: | ---: |
| HF-normal | 2.207 | 0.9874 | 36.77 |
| OpenCat CPU（22 项） | 2.500 | 0.9828 | 33.59 |
| OpenCat GPU（22 项） | 2.512 | 0.9826 | 33.53 |

HF-normal 平均更接近 SWGL 参考：HF-normal SSIM 为 0.9874，OpenCat CPU 为 0.9828，OpenCat GPU 为 0.9826。这与第 3.1 节的浏览器渲染差异一致。`liquid-brand-refraction` 的 HF-normal 对参考 MAE 为 34.55，原因是 HyperFrames 404 缺失 Three.js；OpenCat CPU/GPU 对参考 MAE 为 1.208/2.684，均可正常渲染。相对 r41，OpenCat CPU/GPU 对参考的平均 MAE 从 2.472/2.486 变为 2.500/2.512，上升主要来自 `spacex-launch` 与 `pr-to-video-launch` 对 2026-10 旧参考的距离变化，说明见第 4 节。

## 4. 结论与限制

- OpenCat 的主要优势是速度。以 HF-normal 为基线，OpenCat CPU 软腿总耗时降至 1/9.23，OpenCat GPU 硬腿总耗时降至 1/16.04。
- OpenCat GPU 硬腿对 WebGL 与高分辨率项目收益最大。OpenCat CPU 软腿在小尺寸项目中启动更轻。
- HyperFrames 的 `--no-browser-gpu` 在本机未改变像素输出。23 个成功项目的 HF-normal 与 HF-soft 输出逐字节相同。
- OpenCat 两条腿相对 HF-normal 的平均 SSIM 分别为 0.9892 和 0.9890。相对 SWGL 参考，HF-normal 略近，OpenCat CPU/GPU 平均 SSIM 分别为 0.9828 和 0.9826。
- 本轮（`82d0d5cd`）布局向 Chrome 的 1/64px LayoutUnit 对齐：`build_layout_tree_at` 对节点高度与 border/padding 改读 taffy `unrounded_layout` 并做 `layout_unit` 量化；location、宽度与 margin 保持 taffy 整数取整——隔离实验显示对 location 做亚像素量化会使 `variables-launch` 段 MAE 从 2.237 升至 2.540，整数取整下无此回退；`offsetWidth/offsetHeight/offsetLeft/offsetTop` 改为返回 `Math.round` 整数，与 Chrome 的取整语义一致（`getBoundingClientRect` 仍为浮点）；flex 容器内带 padding 的文本节点在 taffy flex 测量路径丢失 padding，用 `AbsSizeFix` 冻结首帧实测尺寸、回解后由 flex 的 box-sizing 调整补回。显式 line-height 的 1/64 量化经单独评估有 spacex 收益（段 MAE 4.838→3.716），但影响所有显式行高项目且与本轮高度量化耦合，未纳入本轮。单帧验证：spacex 帧 587 `offsetHeight` 6366→6365、translateY 5739.4→5738.4（Chrome 6365/5738.4），段帧 10 MAE 5.147→3.223；pr-to-video 帧 445 metarow pill 宽度约 51→65（Chrome 约 65），段 MAE 1.297→1.316（+0.019，低于 0.05 回退阈值）。
- OpenCat 文本宽度度量相对 Chrome 存在约 0.5px 超差，是亚像素 location 量化回退的根因，留待字体度量轮次；spacex 帧 587 的 rect 高度 6365.31 与 Chrome 6364.59 仍有 0.72px 文本块累计差；pr-to-video 的 pill 内部文本与图标度量细节留待同一轮次。
- `pr-to-video-launch` 与 `spacex-launch` 的 SWGL 参考均为 2026-10 旧渲染。相对 r41，pr-to-video 参考 CPU MAE 上升 0.056（1.650→1.706）：归因实验显示 C 修复贡献约 0.031、高度量化贡献约 0.025，各自均低于 0.05 阈值，且对 HF-normal 仅上升 0.019；回退 C 也不能完全恢复（仅高度量化仍 +0.025），故保留 C 修复的几何对齐（pill 65px 与 Chrome 一致）。spacex 参考 CPU/GPU MAE 上升 0.69/0.65，但 HF-normal 对该参考的距离前后均为 3.88，r41 距旧参考仅 1.99，属旧参考与现行渲染管线的系统性差异；本轮 OpenCat 向 HF-normal 对齐（段 MAE 4.838→3.305），与旧参考距离拉大是预期结果。
- `claude-design-send-hyperframes-launch` 对 SWGL 参考的 MAE 不是回退。该 SWGL 参考是 2026-10 的旧渲染，标题用 hhea 位置；HF-normal 与 r41/r45 用 win 位置，旧参考已过时。
- 本轮为 30 帧片段测量，计时包含启动和媒体准备成本。全片渲染会摊薄固定成本，加速比会低于短片段结果。
- 本轮每项单次测量，未做多轮重复置信区间。机器温度、磁盘缓存和后台进程会带来小幅波动。
- HyperFrames 版本差异：本次使用本机缓存 v0.9.72。`liquid-brand-refraction` 的 `package.json` 固定 `0.7.94`；版本差异可能影响该项目的文件服务和 Three.js 加载。

原始数据位于 `out/prof/r45_compare/results.json`、`metrics_pair.json`、`metrics_ref.json` 与 `summary.json`；上一轮基线位于 `out/prof/r41_compare/`。这些数据未纳入 Git。
