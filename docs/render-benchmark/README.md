# HyperFrames 与 OpenCat 渲染耗时及画质对比

日期：2026-12-20。OpenCat 提交：`0fc8483d`（r37 测量；含视频帧抽取色彩往返与解码精确舍入对齐）。机器：Windows x64，16 逻辑核，31.8 GB 内存，NVIDIA GeForce MX250 与 Intel UHD Graphics 630。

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
| OpenCat CPU（软腿） | 23 | 107.38 | 4.67 | 2.76 | 8.93x | 12.29x |
| OpenCat GPU（硬腿） | 23 | 66.15 | 2.88 | 2.52 | 14.50x | 13.55x |

OpenCat 在 24 个项目上全部成功。计入 `claude-paper-launch` 后，OpenCat CPU 总耗时为 110.19 s，OpenCat GPU 总耗时为 68.90 s。

主要结论：

- OpenCat CPU 软腿总耗时是 HF-normal 的 1/8.93。逐项几何平均加速比为 12.29x。
- OpenCat GPU 硬腿总耗时是 HF-normal 的 1/14.50。逐项几何平均加速比为 13.55x。
- OpenCat GPU 相对 OpenCat CPU 的总耗时加速比为 1.62x。小分辨率和短视频项目中，GPU 初始化成本会抵消收益；例如 `heygen-01-ui-sting` CPU 为 0.84 s，GPU 为 1.16 s。
- 大型 WebGL 项目中 GPU 硬腿收益最大。`liquid-brand-refraction` 从 CPU 的 41.38 s 降到 GPU 的 5.33 s，加速 7.76x。
- HF-soft 与 HF-normal 的 23 个成功输出逐字节 MD5 全部相同。HF-soft 总耗时比 HF-normal 低约 7%，但差异来自浏览器启动与探测开销，像素结果没有变化。
- 本轮为单次串行测量。部分项目耗时波动来自机器负载；`claude-design-send-hyperframes-launch` 等项目的耗时变化不代表渲染路径改变。

### 2.2 逐项目耗时

| 项目 | 规格 | 帧区间 | HF-normal | HF-soft | OpenCat CPU | OpenCat GPU | HF-normal/CPU | HF-normal/GPU |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| HF-heygen-stripe | 1920x1080@30 | 565:595 | 36.76 | 34.49 | 2.89 | 2.77 | 12.71x | 13.29x |
| claude-design-send-hyperframes-launch | 1080x1080@30 | 691:721 | 35.43 | 28.63 | 2.76 | 2.52 | 12.85x | 14.07x |
| claude-paper-launch | 1920x1080@30 | 150:180 | 失败 | 失败 | 2.82 | 2.76 | — | — |
| cloud-render-launch | 1920x1080@30 | 555:585 | 30.77 | 29.26 | 1.83 | 1.90 | 16.81x | 16.24x |
| codex-five-hour-limit-replica | 3840x2160@60 | 289:319 | 22.84 | 22.50 | 4.09 | 3.79 | 5.58x | 6.03x |
| figma-launch | 1080x1080@30 | 946:976 | 85.48 | 69.76 | 5.60 | 5.30 | 15.26x | 16.14x |
| frame-md-launch-storyboard | 1920x1080@30 | 889:919 | 52.07 | 52.73 | 4.20 | 3.58 | 12.41x | 14.54x |
| heygen-01-ui-sting | 720x720@30 | 147:177 | 13.88 | 13.35 | 0.84 | 1.16 | 16.46x | 11.98x |
| heygen-02-bouncy-ui | 1080x1080@30 | 167:197 | 12.72 | 12.70 | 0.81 | 1.18 | 15.65x | 10.76x |
| heygen-03-message-sting | 720x720@30 | 177:207 | 15.25 | 14.54 | 0.79 | 1.09 | 19.20x | 14.03x |
| heygen-04-generate-reel | 720x1280@30 | 162:192 | 20.18 | 17.96 | 1.14 | 1.36 | 17.66x | 14.82x |
| heygen-hero | 720x720@30 | 798:828 | 26.20 | 26.36 | 1.12 | 1.30 | 23.48x | 20.11x |
| hyperframes-launch | 1920x1080@30 | 732:762 | 44.36 | 37.02 | 4.58 | 4.48 | 9.69x | 9.89x |
| inspector-launch | 1920x1080@30 | 660:690 | 171.28 | 165.35 | 4.82 | 3.29 | 35.57x | 52.03x |
| k3-promo | 1920x1080@30 | 232:262 | 21.51 | 16.06 | 3.36 | 3.23 | 6.40x | 6.66x |
| liquid-brand-refraction | 1920x1080@30 | 75:105 | 55.70 | 55.65 | 41.38 | 5.33 | 1.35x | 10.44x |
| pr-to-video-launch | 1920x1080@30 | 435:465 | 34.65 | 32.06 | 1.92 | 1.87 | 18.09x | 18.50x |
| sfx-music-launch | 1920x1080@30 | 492:522 | 31.24 | 26.59 | 2.17 | 2.29 | 14.36x | 13.66x |
| spacex-launch | 1920x1080@30 | 577:607 | 28.25 | 22.83 | 2.30 | 2.17 | 12.28x | 13.05x |
| texture-launch-video | 1920x1080@30 | 314:344 | 31.35 | 23.35 | 2.31 | 1.89 | 13.55x | 16.61x |
| timeline-launch | 1920x1080@30 | 488:518 | 28.92 | 23.98 | 1.78 | 1.80 | 16.25x | 16.05x |
| variables-launch | 1920x1080@30 | 639:669 | 66.78 | 72.36 | 6.61 | 5.26 | 10.10x | 12.68x |
| vfx-heygen-combined | 1920x1080@30 | 379:409 | 54.95 | 55.60 | 6.48 | 4.89 | 8.49x | 11.25x |
| website-to-hyperframes | 1920x1080@30 | 612:642 | 38.82 | 38.04 | 3.59 | 3.71 | 10.81x | 10.48x |

表内单位均为秒。`claude-paper-launch` 的 HF 失败原因是原始项目缺少音频文件。

## 3. 画质对比

### 3.1 OpenCat 与 HyperFrames 正常渲染的差异

以 HF-normal 输出为基准。数值越小越接近：MAE 越低越好，SSIM 越接近 1 越好，PSNR 越高越好。

| 项目 | CPU MAE | CPU SSIM | CPU PSNR | GPU MAE | GPU SSIM | GPU PSNR | GPU-CPU MAE | GPU-CPU SSIM | GPU-CPU PSNR |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| HF-heygen-stripe | 1.716 | 0.9810 | 34.58 | 1.755 | 0.9810 | 34.51 | 0.730 | 0.9961 | 47.61 |
| claude-design-send-hyperframes-launch | 2.980 | 0.9537 | 28.33 | 2.996 | 0.9536 | 28.31 | 0.791 | 0.9947 | 49.12 |
| claude-paper-launch | — | — | — | — | — | — | 0.182 | 0.9992 | 52.82 |
| cloud-render-launch | 1.142 | 0.9948 | 34.86 | 1.146 | 0.9947 | 34.76 | 0.129 | 0.9995 | 48.17 |
| codex-five-hour-limit-replica | 0.122 | 0.9991 | 43.83 | 0.126 | 0.9991 | 43.62 | 0.050 | 0.9997 | 51.65 |
| figma-launch | 1.175 | 0.9901 | 41.07 | 1.142 | 0.9902 | 41.29 | 0.695 | 0.9943 | 48.21 |
| frame-md-launch-storyboard | 1.575 | 0.9860 | 32.89 | 1.623 | 0.9858 | 32.85 | 0.662 | 0.9971 | 47.86 |
| heygen-01-ui-sting | 2.105 | 0.9962 | 32.73 | 2.143 | 0.9960 | 32.60 | 0.291 | 0.9991 | 45.26 |
| heygen-02-bouncy-ui | 1.251 | 0.9950 | 32.85 | 1.276 | 0.9948 | 32.74 | 0.164 | 0.9994 | 47.01 |
| heygen-03-message-sting | 1.034 | 0.9873 | 36.05 | 1.078 | 0.9869 | 35.82 | 0.452 | 0.9969 | 45.09 |
| heygen-04-generate-reel | 2.167 | 0.9939 | 35.31 | 2.222 | 0.9936 | 35.17 | 0.416 | 0.9977 | 48.14 |
| heygen-hero | 0.598 | 0.9958 | 47.54 | 0.597 | 0.9958 | 47.55 | 0.433 | 0.9975 | 50.10 |
| hyperframes-launch | 1.588 | 0.9890 | 31.60 | 1.584 | 0.9888 | 31.50 | 0.499 | 0.9986 | 45.45 |
| inspector-launch | 2.546 | 0.9634 | 35.57 | 2.899 | 0.9590 | 34.96 | 1.851 | 0.9896 | 42.66 |
| k3-promo | 1.524 | 0.9925 | 35.63 | 1.562 | 0.9925 | 35.58 | 0.327 | 0.9983 | 45.68 |
| liquid-brand-refraction | 34.103 | 0.9579 | 19.16 | 32.995 | 0.9651 | 19.72 | 1.799 | 0.9886 | 31.72 |
| pr-to-video-launch | 1.049 | 0.9889 | 32.40 | 1.131 | 0.9886 | 32.29 | 0.389 | 0.9987 | 48.87 |
| sfx-music-launch | 1.040 | 0.9987 | 52.04 | 1.040 | 0.9987 | 52.05 | 0.018 | 0.9999 | 62.95 |
| spacex-launch | 4.874 | 0.9672 | 23.42 | 4.870 | 0.9668 | 23.33 | 0.705 | 0.9986 | 39.33 |
| texture-launch-video | 1.499 | 0.9944 | 33.41 | 1.500 | 0.9944 | 33.27 | 0.158 | 0.9994 | 49.22 |
| timeline-launch | 0.224 | 0.9982 | 39.04 | 0.236 | 0.9980 | 38.60 | 0.083 | 0.9997 | 49.11 |
| variables-launch | 2.237 | 0.9743 | 37.30 | 2.299 | 0.9742 | 37.29 | 1.198 | 0.9925 | 46.49 |
| vfx-heygen-combined | 1.579 | 0.9898 | 33.95 | 1.583 | 0.9898 | 33.86 | 0.145 | 0.9992 | 50.37 |
| website-to-hyperframes | 0.698 | 0.9949 | 38.49 | 0.707 | 0.9949 | 38.36 | 0.346 | 0.9982 | 49.58 |

汇总（剔除 `claude-paper-launch` 与 `liquid-brand-refraction`，共 22 项）：

| 对比 | 项目数 | 平均 MAE | 平均 SSIM | 最低 SSIM | 平均 PSNR (dB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| OpenCat CPU vs HF-normal | 22 | 1.578 | 0.9875 | 0.9537 | 36.04 |
| OpenCat GPU vs HF-normal | 22 | 1.614 | 0.9871 | 0.9536 | 35.92 |
| OpenCat GPU vs OpenCat CPU（全部 24 项） | 24 | 0.521 | 0.9972 | 0.9886 | 47.60 |

OpenCat CPU 与 OpenCat GPU 对 HF-normal 的平均 SSIM 分别为 0.9875 和 0.9871，平均 PSNR 分别为 36.04 dB 和 35.92 dB。两条腿接近 HF-normal，但不等价于 HF-normal。主要原因包括字体光栅化、抗锯齿、文本度量和子像素定位差异。

OpenCat GPU 与 CPU 的平均 MAE 为 0.521，平均 SSIM 为 0.9972，平均 PSNR 为 47.60 dB。两条腿在绝大多数项目上几乎一致。`liquid-brand-refraction` 的 GPU-CPU MAE 为 1.799，SSIM 为 0.9886，说明硬件 WebGL 光栅与 SwiftShader 存在可测差异。

偏差较大的项目：

- `claude-design-send-hyperframes-launch`：OpenCat CPU 对 HF-normal 的 MAE 为 2.980，SSIM 为 0.9537。此前巡检已确认该项目存在时间线参考漂移。
- `spacex-launch`：CPU MAE 为 4.874，SSIM 为 0.9672。此前巡检已确认光标与 caret 相位偏移。
- `liquid-brand-refraction`：OpenCat CPU/GPU 对 HF-normal 的 MAE 为 34.103/32.995。HyperFrames 缺失 Three.js 模块，因此该行不能用于画质结论。

### 3.2 各模式相对项目 SWGL 参考视频的差异

参考视频为 `hyperframes-launches` 项目 `renders/*_swgl.mp4`。`claude-paper-launch` 无参考视频。单元格格式为 `MAE / SSIM / PSNR`。

| 项目 | HF-normal | OpenCat CPU | OpenCat GPU |
| --- | --- | --- | --- |
| HF-heygen-stripe | 1.23 / 0.9907 / 38.25 | 1.97 / 0.9789 / 33.16 | 2.03 / 0.9789 / 33.11 |
| claude-design-send-hyperframes-launch | 14.55 / 0.9240 / 21.05 | 12.96 / 0.9538 / 21.89 | 12.96 / 0.9537 / 21.89 |
| cloud-render-launch | 1.29 / 0.9934 / 33.90 | 0.72 / 0.9923 / 33.31 | 0.73 / 0.9922 / 33.24 |
| codex-five-hour-limit-replica | 0.08 / 0.9997 / 52.33 | 0.12 / 0.9991 / 43.96 | 0.13 / 0.9991 / 43.65 |
| figma-launch | 1.53 / 0.9876 / 39.98 | 1.83 / 0.9859 / 38.15 | 1.78 / 0.9860 / 38.26 |
| frame-md-launch-storyboard | 2.10 / 0.9801 / 29.85 | 2.47 / 0.9769 / 29.85 | 2.46 / 0.9768 / 29.85 |
| heygen-01-ui-sting | 1.26 / 0.9981 / 38.84 | 1.38 / 0.9954 / 32.26 | 1.41 / 0.9952 / 32.15 |
| heygen-02-bouncy-ui | 3.01 / 0.9937 / 24.37 | 3.53 / 0.9890 / 23.77 | 3.54 / 0.9888 / 23.76 |
| heygen-03-message-sting | 3.05 / 0.9543 / 25.96 | 3.22 / 0.9507 / 25.86 | 3.25 / 0.9504 / 25.85 |
| heygen-04-generate-reel | 1.05 / 0.9966 / 41.32 | 2.72 / 0.9936 / 34.49 | 2.76 / 0.9932 / 34.36 |
| heygen-hero | 1.42 / 0.9960 / 46.22 | 1.55 / 0.9951 / 44.55 | 1.55 / 0.9951 / 44.57 |
| hyperframes-launch | 1.39 / 0.9939 / 40.88 | 1.91 / 0.9911 / 32.60 | 1.95 / 0.9909 / 32.49 |
| inspector-launch | 2.20 / 0.9807 / 36.57 | 3.09 / 0.9623 / 33.97 | 3.17 / 0.9580 / 33.55 |
| k3-promo | 0.74 / 0.9960 / 36.67 | 1.42 / 0.9912 / 33.59 | 1.45 / 0.9912 / 33.52 |
| liquid-brand-refraction | 34.55 / 0.9564 / 19.03 | 1.21 / 0.9951 / 43.31 | 2.68 / 0.9856 / 31.28 |
| pr-to-video-launch | 1.18 / 0.9953 / 37.10 | 1.41 / 0.9898 / 32.98 | 1.62 / 0.9894 / 32.86 |
| sfx-music-launch | 1.67 / 0.9991 / 42.79 | 2.54 / 0.9986 / 42.19 | 2.54 / 0.9986 / 42.19 |
| spacex-launch | 3.88 / 0.9769 / 25.24 | 2.00 / 0.9870 / 28.76 | 2.15 / 0.9863 / 28.40 |
| texture-launch-video | 0.18 / 0.9993 / 48.85 | 1.51 / 0.9944 / 33.50 | 1.52 / 0.9944 / 33.36 |
| timeline-launch | 1.17 / 0.9988 / 45.87 | 1.29 / 0.9975 / 38.77 | 1.31 / 0.9973 / 38.33 |
| variables-launch | 2.61 / 0.9812 / 31.55 | 3.41 / 0.9668 / 30.60 | 3.47 / 0.9667 / 30.62 |
| vfx-heygen-combined | 1.62 / 0.9932 / 33.23 | 1.56 / 0.9879 / 31.88 | 1.56 / 0.9878 / 31.83 |
| website-to-hyperframes | 1.34 / 0.9952 / 38.06 | 1.45 / 0.9938 / 36.55 | 1.45 / 0.9938 / 36.50 |

汇总（剔除 `liquid-brand-refraction`，共 22 项）：

| 模式 | 平均 MAE | 平均 SSIM | 平均 PSNR (dB) |
| --- | ---: | ---: | ---: |
| HF-normal | 2.207 | 0.9874 | 36.77 |
| OpenCat CPU（22 项） | 2.458 | 0.9851 | 33.48 |
| OpenCat GPU（22 项） | 2.490 | 0.9847 | 33.38 |

HF-normal 平均更接近 SWGL 参考：HF-normal SSIM 为 0.9874，OpenCat CPU 为 0.9851，OpenCat GPU 为 0.9847。这与第 3.1 节的浏览器渲染差异一致。`liquid-brand-refraction` 的 HF-normal 对参考 MAE 为 34.55，原因是 HyperFrames 404 缺失 Three.js；OpenCat CPU/GPU 对参考 MAE 为 1.208/2.684，均可正常渲染。

## 4. 结论与限制

- OpenCat 的主要优势是速度。以 HF-normal 为基线，OpenCat CPU 软腿总耗时降至 1/8.93，OpenCat GPU 硬腿总耗时降至 1/14.50。
- OpenCat GPU 硬腿对 WebGL 与高分辨率项目收益最大。OpenCat CPU 软腿在小尺寸项目中启动更轻。
- HyperFrames 的 `--no-browser-gpu` 在本机未改变像素输出。23 个成功项目的 HF-normal 与 HF-soft 输出逐字节相同。
- OpenCat 两条腿相对 HF-normal 的平均 SSIM 分别为 0.9875 和 0.9871。相对 SWGL 参考，HF-normal 略近，OpenCat CPU/GPU 平均 SSIM 分别为 0.9851 和 0.9847。
- 本轮（`f70c981e`、`0fc8483d`）对齐视频帧抽取与解码色彩往返：引擎 `hf_roundtrip_frame` 改用 swscale 复现 HyperFrames 的 BT.601 full-range 前向转换，逆向保留 SIMD 路径；`YuvRgbScaler` 改用 GBRAP 兼容输出并启用 `ACCURATE_RND`。对 HF-normal：`heygen-hero` CPU MAE 从 2.326 降至 0.598，`website-to-hyperframes` 从 1.933 降至 0.698，`figma-launch` 从 1.560 降至 1.175，`variables-launch` 从 2.404 降至 2.237，`sfx-music-launch` 从 1.095 降至 1.040，`frame-md-launch-storyboard` 从 1.672 降至 1.575；22 项 CPU 平均 MAE 从 1.767 降至 1.578，GPU 从 1.803 降至 1.614。相对 SWGL 参考，平均 CPU MAE 从 2.382 升至 2.458，GPU 从 2.414 升至 2.490，主要由 `sfx-music-launch`、`claude-design-send-hyperframes-launch`、`variables-launch`、`frame-md-launch-storyboard`、`figma-launch` 的回退造成；`heygen-hero` 与 `website-to-hyperframes` 对参考 MAE 分别下降 0.575 与 0.311。本轮以当前 HF-normal 的视频抽取路径为主对齐目标，两个参考集存在取向差异。
- 其余 15 个项目输出逐字节不变；本轮仅改 engine，core 未变。
- 本轮为 30 帧片段测量，计时包含启动和媒体准备成本。全片渲染会摊薄固定成本，加速比会低于短片段结果。
- 本轮每项单次测量，未做多轮重复置信区间。机器温度、磁盘缓存和后台进程会带来小幅波动。
- HyperFrames 版本差异：本次使用本机缓存 v0.9.72。`liquid-brand-refraction` 的 `package.json` 固定 `0.7.94`；版本差异可能影响该项目的文件服务和 Three.js 加载。

原始数据位于 `out/prof/r37_compare/results.json`、`metrics_pair.json`、`metrics_ref.json` 与 `summary.json`；上一轮基线位于 `out/prof/r36_compare/`。这些数据未纳入 Git。
