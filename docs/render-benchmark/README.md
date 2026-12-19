# HyperFrames 与 OpenCat 渲染耗时及画质对比

日期：2026-12-19。OpenCat 提交：`54cbf584`（r32 测量；含 font-kerning 与 font-variant-ligatures 控制）。机器：Windows x64，16 逻辑核，31.8 GB 内存，NVIDIA GeForce MX250 与 Intel UHD Graphics 630。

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
| OpenCat CPU（软腿） | 23 | 108.89 | 4.73 | 3.19 | 8.81x | 11.80x |
| OpenCat GPU（硬腿） | 23 | 66.55 | 2.89 | 2.81 | 14.42x | 13.29x |

OpenCat 在 24 个项目上全部成功。计入 `claude-paper-launch` 后，OpenCat CPU 总耗时为 112.40 s，OpenCat GPU 总耗时为 69.85 s。

主要结论：

- OpenCat CPU 软腿总耗时是 HF-normal 的 1/8.81。逐项几何平均加速比为 11.80x。
- OpenCat GPU 硬腿总耗时是 HF-normal 的 1/14.42。逐项几何平均加速比为 13.29x。
- OpenCat GPU 相对 OpenCat CPU 的总耗时加速比为 1.64x。小分辨率和短视频项目中，GPU 初始化成本会抵消收益；例如 `heygen-01-ui-sting` CPU 为 0.94 s，GPU 为 1.27 s。
- 大型 WebGL 项目中 GPU 硬腿收益最大。`liquid-brand-refraction` 从 CPU 的 41.14 s 降到 GPU 的 4.68 s，加速 8.78x。
- HF-soft 与 HF-normal 的 23 个成功输出逐字节 MD5 全部相同。HF-soft 总耗时比 HF-normal 低约 7%，但差异来自浏览器启动与探测开销，像素结果没有变化。

### 2.2 逐项目耗时

| 项目 | 规格 | 帧区间 | HF-normal | HF-soft | OpenCat CPU | OpenCat GPU | HF-normal/CPU | HF-normal/GPU |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| HF-heygen-stripe | 1920x1080@30 | 565:595 | 36.76 | 34.49 | 3.19 | 3.05 | 11.51x | 12.05x |
| claude-design-send-hyperframes-launch | 1080x1080@30 | 691:721 | 35.43 | 28.63 | 3.20 | 2.81 | 11.08x | 12.62x |
| claude-paper-launch | 1920x1080@30 | 150:180 | 失败 | 失败 | 3.51 | 3.31 | — | — |
| cloud-render-launch | 1920x1080@30 | 555:585 | 30.77 | 29.26 | 2.17 | 2.10 | 14.16x | 14.67x |
| codex-five-hour-limit-replica | 3840x2160@60 | 289:319 | 22.84 | 22.50 | 5.36 | 4.47 | 4.26x | 5.11x |
| figma-launch | 1080x1080@30 | 946:976 | 85.48 | 69.76 | 6.07 | 5.33 | 14.08x | 16.05x |
| frame-md-launch-storyboard | 1920x1080@30 | 889:919 | 52.07 | 52.73 | 4.76 | 3.93 | 10.93x | 13.24x |
| heygen-01-ui-sting | 720x720@30 | 147:177 | 13.88 | 13.35 | 0.94 | 1.27 | 14.82x | 10.92x |
| heygen-02-bouncy-ui | 1080x1080@30 | 167:197 | 12.72 | 12.70 | 1.01 | 1.31 | 12.64x | 9.70x |
| heygen-03-message-sting | 720x720@30 | 177:207 | 15.25 | 14.54 | 0.91 | 1.39 | 16.81x | 10.99x |
| heygen-04-generate-reel | 720x1280@30 | 162:192 | 20.18 | 17.96 | 1.23 | 1.38 | 16.46x | 14.65x |
| heygen-hero | 720x720@30 | 798:828 | 26.20 | 26.36 | 1.10 | 1.27 | 23.73x | 20.56x |
| hyperframes-launch | 1920x1080@30 | 732:762 | 44.36 | 37.02 | 4.40 | 4.38 | 10.08x | 10.12x |
| inspector-launch | 1920x1080@30 | 660:690 | 171.28 | 165.35 | 4.77 | 3.31 | 35.91x | 51.76x |
| k3-promo | 1920x1080@30 | 232:262 | 21.51 | 16.06 | 3.51 | 3.26 | 6.13x | 6.59x |
| liquid-brand-refraction | 1920x1080@30 | 75:105 | 55.70 | 55.65 | 41.14 | 4.68 | 1.35x | 11.89x |
| pr-to-video-launch | 1920x1080@30 | 435:465 | 34.65 | 32.06 | 1.92 | 1.86 | 18.06x | 18.61x |
| sfx-music-launch | 1920x1080@30 | 492:522 | 31.24 | 26.59 | 2.07 | 2.00 | 15.07x | 15.66x |
| spacex-launch | 1920x1080@30 | 577:607 | 28.25 | 22.83 | 2.23 | 2.20 | 12.69x | 12.87x |
| texture-launch-video | 1920x1080@30 | 314:344 | 31.35 | 23.35 | 2.25 | 1.85 | 13.96x | 16.94x |
| timeline-launch | 1920x1080@30 | 488:518 | 28.92 | 23.98 | 1.75 | 1.73 | 16.52x | 16.68x |
| variables-launch | 1920x1080@30 | 639:669 | 66.78 | 72.36 | 5.23 | 4.92 | 12.77x | 13.57x |
| vfx-heygen-combined | 1920x1080@30 | 379:409 | 54.95 | 55.60 | 6.39 | 4.83 | 8.59x | 11.37x |
| website-to-hyperframes | 1920x1080@30 | 612:642 | 38.82 | 38.04 | 3.29 | 3.21 | 11.80x | 12.11x |

表内单位均为秒。`claude-paper-launch` 的 HF 失败原因是原始项目缺少音频文件。

## 3. 画质对比

### 3.1 OpenCat 与 HyperFrames 正常渲染的差异

以 HF-normal 输出为基准。数值越小越接近：MAE 越低越好，SSIM 越接近 1 越好，PSNR 越高越好。

| 项目 | CPU MAE | CPU SSIM | CPU PSNR | GPU MAE | GPU SSIM | GPU PSNR | GPU-CPU MAE | GPU-CPU SSIM | GPU-CPU PSNR |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| HF-heygen-stripe | 1.751 | 0.9807 | 33.99 | 1.790 | 0.9806 | 33.93 | 0.730 | 0.9961 | 47.62 |
| claude-design-send-hyperframes-launch | 3.460 | 0.9531 | 28.25 | 3.465 | 0.9530 | 28.22 | 0.763 | 0.9948 | 49.16 |
| claude-paper-launch | — | — | — | — | — | — | 0.182 | 0.9992 | 52.82 |
| cloud-render-launch | 1.142 | 0.9948 | 34.86 | 1.146 | 0.9947 | 34.76 | 0.129 | 0.9995 | 48.17 |
| codex-five-hour-limit-replica | 0.122 | 0.9991 | 43.83 | 0.126 | 0.9991 | 43.62 | 0.050 | 0.9997 | 51.65 |
| figma-launch | 1.560 | 0.9897 | 40.45 | 1.542 | 0.9898 | 40.63 | 0.737 | 0.9937 | 47.69 |
| frame-md-launch-storyboard | 2.041 | 0.9790 | 30.07 | 2.086 | 0.9789 | 30.06 | 0.660 | 0.9971 | 47.94 |
| heygen-01-ui-sting | 2.105 | 0.9962 | 32.73 | 2.143 | 0.9960 | 32.60 | 0.291 | 0.9991 | 45.26 |
| heygen-02-bouncy-ui | 1.251 | 0.9950 | 32.85 | 1.276 | 0.9948 | 32.74 | 0.164 | 0.9994 | 47.01 |
| heygen-03-message-sting | 1.034 | 0.9873 | 36.05 | 1.078 | 0.9869 | 35.82 | 0.452 | 0.9969 | 45.09 |
| heygen-04-generate-reel | 2.167 | 0.9939 | 35.31 | 2.222 | 0.9936 | 35.17 | 0.416 | 0.9977 | 48.14 |
| heygen-hero | 2.326 | 0.9959 | 45.57 | 2.329 | 0.9958 | 45.53 | 0.500 | 0.9966 | 48.50 |
| hyperframes-launch | 1.588 | 0.9890 | 31.60 | 1.584 | 0.9888 | 31.50 | 0.499 | 0.9986 | 45.45 |
| inspector-launch | 2.609 | 0.9633 | 35.55 | 2.915 | 0.9590 | 34.95 | 1.841 | 0.9896 | 42.74 |
| k3-promo | 1.524 | 0.9925 | 35.63 | 1.562 | 0.9925 | 35.58 | 0.327 | 0.9983 | 45.68 |
| liquid-brand-refraction | 34.131 | 0.9577 | 19.14 | 33.008 | 0.9650 | 19.71 | 1.808 | 0.9885 | 31.60 |
| pr-to-video-launch | 1.067 | 0.9885 | 32.27 | 1.153 | 0.9883 | 32.16 | 0.393 | 0.9988 | 48.83 |
| sfx-music-launch | 1.095 | 0.9988 | 47.76 | 1.096 | 0.9988 | 47.74 | 0.061 | 0.9997 | 58.03 |
| spacex-launch | 4.874 | 0.9672 | 23.42 | 4.870 | 0.9668 | 23.33 | 0.705 | 0.9986 | 39.33 |
| texture-launch-video | 1.496 | 0.9944 | 33.41 | 1.496 | 0.9944 | 33.27 | 0.157 | 0.9994 | 49.23 |
| timeline-launch | 0.224 | 0.9982 | 39.04 | 0.236 | 0.9980 | 38.60 | 0.083 | 0.9997 | 49.11 |
| variables-launch | 2.404 | 0.9738 | 37.16 | 2.478 | 0.9737 | 37.13 | 1.196 | 0.9925 | 46.48 |
| vfx-heygen-combined | 1.583 | 0.9898 | 33.95 | 1.587 | 0.9898 | 33.86 | 0.145 | 0.9993 | 50.37 |
| website-to-hyperframes | 1.933 | 0.9947 | 38.21 | 1.938 | 0.9947 | 38.09 | 0.337 | 0.9982 | 49.59 |

汇总（剔除 `claude-paper-launch` 与 `liquid-brand-refraction`，共 22 项）：

| 对比 | 项目数 | 平均 MAE | 平均 SSIM | 最低 SSIM | 平均 PSNR (dB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| OpenCat CPU vs HF-normal | 22 | 1.789 | 0.9871 | 0.9531 | 35.54 |
| OpenCat GPU vs HF-normal | 22 | 1.824 | 0.9867 | 0.9530 | 35.42 |
| OpenCat GPU vs OpenCat CPU（全部 24 项） | 24 | 0.526 | 0.9971 | 0.9885 | 47.31 |

OpenCat CPU 与 OpenCat GPU 对 HF-normal 的平均 SSIM 分别为 0.9871 和 0.9867，平均 PSNR 分别为 35.54 dB 和 35.42 dB。两条腿接近 HF-normal，但不等价于 HF-normal。主要原因包括字体光栅化、抗锯齿、文本度量和子像素定位差异。

OpenCat GPU 与 CPU 的平均 MAE 为 0.526，平均 SSIM 为 0.9971，平均 PSNR 为 47.31 dB。两条腿在绝大多数项目上几乎一致。`liquid-brand-refraction` 的 GPU-CPU MAE 为 1.808，SSIM 为 0.9885，说明硬件 WebGL 光栅与 SwiftShader 存在可测差异。

偏差较大的项目：

- `claude-design-send-hyperframes-launch`：OpenCat CPU 对 HF-normal 的 MAE 为 3.460，SSIM 为 0.9531。此前巡检已确认该项目存在时间线参考漂移。
- `spacex-launch`：CPU MAE 为 4.874，SSIM 为 0.9672。此前巡检已确认光标与 caret 相位偏移。
- `liquid-brand-refraction`：OpenCat CPU/GPU 对 HF-normal 的 MAE 为 34.131/33.008。HyperFrames 缺失 Three.js 模块，因此该行不能用于画质结论。

### 3.2 各模式相对项目 SWGL 参考视频的差异

参考视频为 `hyperframes-launches` 项目 `renders/*_swgl.mp4`。`claude-paper-launch` 无参考视频。单元格格式为 `MAE / SSIM / PSNR`。

| 项目 | HF-normal | OpenCat CPU | OpenCat GPU |
| --- | --- | --- | --- |
| HF-heygen-stripe | 1.23 / 0.9907 / 38.25 | 2.00 / 0.9786 / 32.76 | 2.06 / 0.9786 / 32.71 |
| claude-design-send-hyperframes-launch | 14.55 / 0.9240 / 21.05 | 12.43 / 0.9546 / 21.96 | 12.43 / 0.9545 / 21.97 |
| cloud-render-launch | 1.29 / 0.9934 / 33.90 | 0.72 / 0.9923 / 33.31 | 0.73 / 0.9922 / 33.24 |
| codex-five-hour-limit-replica | 0.08 / 0.9997 / 52.33 | 0.12 / 0.9991 / 43.96 | 0.13 / 0.9991 / 43.65 |
| figma-launch | 1.53 / 0.9876 / 39.98 | 1.64 / 0.9860 / 38.57 | 1.61 / 0.9860 / 38.68 |
| frame-md-launch-storyboard | 2.10 / 0.9801 / 29.85 | 2.35 / 0.9759 / 29.65 | 2.34 / 0.9758 / 29.65 |
| heygen-01-ui-sting | 1.26 / 0.9981 / 38.84 | 1.38 / 0.9954 / 32.26 | 1.41 / 0.9952 / 32.15 |
| heygen-02-bouncy-ui | 3.01 / 0.9937 / 24.37 | 3.53 / 0.9890 / 23.77 | 3.54 / 0.9888 / 23.76 |
| heygen-03-message-sting | 3.05 / 0.9543 / 25.96 | 3.22 / 0.9507 / 25.86 | 3.25 / 0.9504 / 25.85 |
| heygen-04-generate-reel | 1.05 / 0.9966 / 41.32 | 2.72 / 0.9936 / 34.49 | 2.76 / 0.9932 / 34.36 |
| heygen-hero | 1.42 / 0.9960 / 46.22 | 2.13 / 0.9955 / 45.34 | 2.12 / 0.9954 / 45.35 |
| hyperframes-launch | 1.39 / 0.9939 / 40.88 | 1.91 / 0.9911 / 32.60 | 1.95 / 0.9909 / 32.49 |
| inspector-launch | 2.20 / 0.9807 / 36.57 | 3.15 / 0.9622 / 33.94 | 3.18 / 0.9580 / 33.53 |
| k3-promo | 0.74 / 0.9960 / 36.67 | 1.42 / 0.9912 / 33.59 | 1.45 / 0.9912 / 33.52 |
| liquid-brand-refraction | 34.55 / 0.9564 / 19.03 | 1.19 / 0.9951 / 43.43 | 2.68 / 0.9856 / 31.32 |
| pr-to-video-launch | 1.18 / 0.9953 / 37.10 | 1.43 / 0.9894 / 32.85 | 1.64 / 0.9891 / 32.73 |
| sfx-music-launch | 1.67 / 0.9991 / 42.79 | 1.33 / 0.9988 / 47.63 | 1.33 / 0.9988 / 47.62 |
| spacex-launch | 3.88 / 0.9769 / 25.24 | 2.00 / 0.9870 / 28.76 | 2.15 / 0.9863 / 28.40 |
| texture-launch-video | 0.18 / 0.9993 / 48.85 | 1.50 / 0.9944 / 33.53 | 1.50 / 0.9944 / 33.38 |
| timeline-launch | 1.17 / 0.9988 / 45.87 | 1.29 / 0.9975 / 38.77 | 1.31 / 0.9973 / 38.33 |
| variables-launch | 2.61 / 0.9812 / 31.55 | 3.01 / 0.9675 / 30.85 | 3.07 / 0.9673 / 30.87 |
| vfx-heygen-combined | 1.62 / 0.9932 / 33.23 | 1.57 / 0.9878 / 31.88 | 1.56 / 0.9878 / 31.83 |
| website-to-hyperframes | 1.34 / 0.9952 / 38.06 | 1.76 / 0.9942 / 36.63 | 1.76 / 0.9942 / 36.59 |

汇总（剔除 `liquid-brand-refraction`，共 22 项）：

| 模式 | 平均 MAE | 平均 SSIM | 平均 PSNR (dB) |
| --- | ---: | ---: | ---: |
| HF-normal | 2.207 | 0.9874 | 36.77 |
| OpenCat CPU（22 项） | 2.392 | 0.9851 | 33.77 |
| OpenCat GPU（22 项） | 2.422 | 0.9848 | 33.67 |

HF-normal 平均更接近 SWGL 参考：HF-normal SSIM 为 0.9874，OpenCat CPU 为 0.9851，OpenCat GPU 为 0.9848。这与第 3.1 节的浏览器渲染差异一致。`liquid-brand-refraction` 的 HF-normal 对参考 MAE 为 34.55，原因是 HyperFrames 404 缺失 Three.js；OpenCat CPU/GPU 对参考 MAE 为 1.19/33.01，均可正常渲染。

## 4. 结论与限制

- OpenCat 的主要优势是速度。以 HF-normal 为基线，OpenCat CPU 软腿总耗时降至 1/8.81，OpenCat GPU 硬腿总耗时降至 1/14.42。
- OpenCat GPU 硬腿对 WebGL 与高分辨率项目收益最大。OpenCat CPU 软腿在小尺寸项目中启动更轻。
- HyperFrames 的 `--no-browser-gpu` 在本机未改变像素输出。23 个成功项目的 HF-normal 与 HF-soft 输出逐字节相同。
- OpenCat 两条腿相对 HF-normal 的平均 SSIM 约为 0.986。相对 SWGL 参考，HyperFrames 略近，OpenCat 仍保持 0.984 以上平均 SSIM。
- 本轮（`54cbf584`）支持 `font-kerning` 与 `font-variant-ligatures` 控制。`heygen-01-ui-sting` 对 HF-normal 的 CPU MAE 从 3.055 降至 2.105，SSIM 从 0.9877 升至 0.9962；`heygen-02-bouncy-ui` 的 CPU MAE 从 1.362 降至 1.251；`heygen-03` 与 `heygen-04` 指标同向改善。无回退。
- 本轮为 30 帧片段测量，计时包含启动和媒体准备成本。全片渲染会摊薄固定成本，加速比会低于短片段结果。
- 本轮每项单次测量，未做多轮重复置信区间。机器温度、磁盘缓存和后台进程会带来小幅波动。
- HyperFrames 版本差异：本次使用本机缓存 v0.9.72。`liquid-brand-refraction` 的 `package.json` 固定 `0.7.94`；版本差异可能影响该项目的文件服务和 Three.js 加载。

原始数据位于 `out/prof/r32_compare/results.json`、`metrics_pair.json`、`metrics_ref.json` 与 `summary.json`；上一轮基线位于 `out/prof/r31_compare/`。这些数据未纳入 Git。
