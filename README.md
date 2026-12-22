# OpenCat

OpenCat 是一个面向 HyperFrames 等 HTML 视频框架的兼容运行时。它直接运行项目，并把项目渲染为确定性 MP4。

OpenCat 直接读取 HTML 入口或前端构建产物。它实现项目依赖的 HTML、CSS、JavaScript、时间线、媒体与图形接口。现有项目不需要修改源码。

项目提供两条执行路径：

- **桌面引擎**：原生 Rust 进程。Skia 执行 2D 绘制，ANGLE 执行 WebGL2，wgpu 执行 WebGPU。
- **浏览器引擎**：同一 core 编译为 wasm。CanvasKit 执行 2D 绘制，浏览器原生 WebGL2/WebGPU 执行图形指令，WebCodecs 完成媒体编解码。

两条路径共享同一套解析、布局、脚本与帧契约。每一帧都是时间的纯函数 `f(t)`。

## 项目目的

### 兼容现有 HTML 视频项目

OpenCat 的目标是成为 HyperFrames 类框架的兼容运行时。它接受框架使用的 HTML 入口和构建产物，并实现框架依赖的协议与扩展。当前兼容面覆盖 `hyperframes-launches` 语料使用的组合、轨道、时间窗、转场、音频、时间线、Canvas 与 WebGL2/WebGPU 接口。

### 用离线执行替代逐帧截屏

OpenCat 把浏览器中的交互式动画转换为离线的逐帧渲染管线。core 不依赖窗口、浏览器或平台 API。core 输出自足的绘制指令流，执行宿主负责资源加载、解码、绘制与编码。引擎可以在无界面进程中完整渲染视频。

### 保持确定性

帧输出只由帧号和输入资源决定。直接渲染、乱序渲染和重复渲染都得到同一结果。`@omp` 并行扩展同样保证并行输出与串行输出逐字节一致。

### 复用同一套核心

桌面引擎与浏览器引擎复用同一套 core。2D、WebGL2 和 WebGPU 都通过统一的 op stream 跨边界传输。op stream 的常量表由 Rust 单源生成，避免多端协议漂移。

## 兼容范围

| 层面 | 当前实现 |
| --- | --- |
| HTML 与 CSS | HTML5 解析、block/flex/grid 布局、CSS 求值、系统字体与断行 |
| 脚本 | V8 脚本运行时、DOM/Canvas 垫片、GSAP 时间线、`@omp` 并行扩展 |
| HyperFrames 协议 | 组合标识、`data-start`、`data-track-index`、`<transition>`、音频属性、`__timelines`、seek 扩展 |
| 2D 绘制 | Skia 绘制流、Canvas 2D API、Lottie/Skottie |
| 图形接口 | WebGL2 录制与重放、WebGPU 录制与重放、GLSL 反射 |
| 媒体 | FFmpeg 解码、H.264/AAC 编码；浏览器端使用 WebCodecs |
| 输出目标 | 离线 MP4/PNG 序列、桌面预览、浏览器端渲染 |

## 架构

```
HTML + HyperFrames 工程
          │
          ▼
    opencat-core
    parse → layout → script → render
          │
          │ RenderFrame
          │ 2D DrawOp + WebGL2/WebGPU op stream + media plan
          │
    ┌─────┴──────────────────────┐
    ▼                            ▼
opencat-engine              opencat-web
桌面离线渲染                 浏览器渲染
Skia + ANGLE + wgpu         CanvasKit + 原生 WebGL2/WebGPU
CPU 软腿 / GPU 硬腿          wasm32 + WebCodecs
    │                            │
    ▼                            ▼
RGBA 帧 / MP4               RGBA 帧 / MP4
```

主要 crate：

| crate | 职责 |
| --- | --- |
| `opencat-core` | HTML 标准实现、HyperFrames 扩展、布局、脚本、时间线与逐帧 op stream。零 IO，零平台依赖 |
| `opencat-engine` | 桌面渲染引擎。负责 FFmpeg、V8、Skia、ANGLE、wgpu、字体与窗口预览 |
| `opencat` | CLI 与桌面预览入口 |
| `opencat-web` | wasm 渲染目标与浏览器端执行器 |
| `opencat-web-oracle` | 浏览器端对拍与 headless 渲染入口 |
| `faac` | 内嵌 AAC 编码器 |

详细设计见 [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)。

## 使用

### 构建

```sh
git submodule update --init --recursive
cargo build --release --bin opencat
```

Windows 的可执行文件为 `target\release\opencat.exe`。Linux 纯 CPU 镜像的构建步骤见 [Dockerfile](Dockerfile)。

### 渲染

```sh
./target/release/opencat render examples/k3-promo/dist/index.html out/k3-promo.mp4 \
  --base-dir examples/k3-promo/dist
```

命令格式：

```text
opencat render <input.html> [output.mp4] [--base-dir <dir>] [--frames <spec>] [--segment <start:end>]
opencat view <input.html> [--base-dir <dir>] [--scale <factor>]
```

`render` 默认输出 H.264 MP4。输出路径以 `.png` 结尾时渲染单帧 PNG。`--frames` 指定帧号或帧区间，并输出 PNG 序列。`view` 打开桌面预览窗口。

### 图形后端

| 模式 | 环境变量 | 执行路径 |
| --- | --- | --- |
| GPU 硬腿 | `OC_GPU_PIPELINE=1 OC_ANGLE_GPU=1` | Skia 与 ANGLE/wgpu 走硬件 Vulkan |
| CPU 软腿 | `OC_GPU_PIPELINE=0 OC_ANGLE_SWIFTSHADER=1` | Skia 走 CPU 光栅，WebGL2/WebGPU 走 SwiftShader |

两种模式都通过 `OC_ANGLE_DIR` 指定 ANGLE 库目录。POSIX shell 示例：

```sh
OC_GPU_PIPELINE=1 OC_ANGLE_GPU=1 OC_ANGLE_DIR=<ANGLE目录> \
  ./target/release/opencat render input.html out.mp4
```

## 性能与画质基准

以下数据来自 2026-12-22 的四模式对比（r52 测量；r62 为无代码改动的诊断轮，inspector-launch halftone 点阵对齐变体实验负结果；r61 fallback 字体目录元数据跨进程磁盘缓存，交错复测启动 open -4.8%、约省 15 ms/进程，输出与 r60 逐字节相同；r80 core 运行时 HTML/WebGL/WebGPU JS 二次精确去重（净减 272 行，48/48 段 MD5 一致）；r79 为无代码改动的诊断轮，frame-md-launch-storyboard 残差来自样机内视频解码与字幕回退字体光栅化；r78 为无代码改动的 engine 编码 16bit 中间路径实验轮（全量回退，已回滚）；r77 为无代码改动的诊断轮，heygen-01 残差定位于 engine 编码 RGB→YUV 8bit 转换色偏差；r76 core `text/mod.rs` `chrome_query_weight` 补齐仅含 w500 面家族对 w400 请求的映射（48 段 MD5 字节一致）；r75 engine 精确等价合并 GPU 执行器重复逻辑与共享 dump helper（净减 116 行，48/48 段 MD5 一致）；r74 为无代码改动的 GPU 腿性能诊断轮，回读后移与 spare surface 候选均无收益并回滚；r73 为无代码改动的 engine 视频路径单因素实验轮，重采样核/色度 siting 变体均否决；r72 为无代码改动的诊断轮，variables-launch 段 639:669 低 SSIM 残差定位于 engine 视频重采样/合成亚像素差异（core 无缺陷可修）；r71 core `text/mod.rs` 符号门控 fallback 追加 Segoe UI Symbol（pr-to-video-launch CPU MAE 1.2272→1.0867、SSIM 0.976947→0.979091，GPU 1.3275→1.1858、SSIM 0.976520→0.978671，claude-design-send 字节不变，48 段无回退）；r70 core `text/mod.rs` 非 emoji 文本塑形过滤 Emoji 字体面（pr-to-video-launch CPU MAE 1.2451→1.2272、SSIM 0.976334→0.976947，HF-heygen-stripe 微降，48 段无回退）；r69 core `resolve.rs` flex/grid 子项 blockify 清除 inline_level，修复 inline-level flex item 锚定偏移（pr-to-video-launch CPU MAE 1.3184→1.2451、SSIM 0.975016→0.976334，全量仅该项变化）；r68 为无代码改动的对齐诊断轮，pr-to-video-launch 低 SSIM 定位为占位符预卷回调、flex 容器盒高差 12px、回退字形行盒度量与窗口 AA 叠加；r67 core `80b19acc` 提取运行时共享助手合并精确重复代码净减 201 行（48 段输出与 r64 逐字节一致）；r66 为无代码改动的性能诊断轮，liquid 外 CPU 腿四高耗时项目热点均为必要栅格化/媒体工作、调参无收益；r65 为无代码改动的诊断轮，liquid-brand-refraction CPU 偶发差异定位于 SwiftShader 执行/readback 外部库非确定性；r64 core `76c77527`/`f2daff8f` 补齐运行时 style.filter url(#id) 与全部 style 代理 has() 语义（受控页 CSS/JS 路径 MAD=0.000，24 项输出与 r61 一致，liquid CPU 偶发非确定性另记）；r63 为无代码改动的性能诊断轮，liquid-brand-refraction CPU 腿首帧约 23.5 s SwiftShader 编译成本无受支持落盘缓存路径（ANGLE blob cache 实测噪声内、已回滚）；r62 无代码改动诊断；r60 gsap innerText 补间路由修复与内联 SVG filter 各向异性模糊，heygen-01-ui-sting 段 CPU MAE 1.835、GPU 1.879；r59 font-variant-numeric 塑形、r58 统一图像绘制采样对齐 Chrome、r53/r57 输出与 r52 逐字节相同，见结果说明）。完整方法、逐项目画质表与异常说明见 [docs/render-benchmark/README.md](docs/render-benchmark/README.md)。

### 测试方法

- 测试对象：`F:/hyperframes-launches` 下 24 个 HyperFrames 项目。
- 测试片段：每个项目取 30 帧。输出为 H.264 MP4，视频 CRF 18。
- 计时口径：逐项串行运行，记录完整进程墙钟时间。计时包含启动、编译或脚本准备、媒体解码、绘制与编码。
- 画质口径：`MAE` 为 30 帧 RGB 像素平均绝对误差。`SSIM` 与 `PSNR` 由 FFmpeg 对完整片段计算。比较只读视频流。
- 测试机器：Windows x64，16 逻辑核，31.8 GB 内存，NVIDIA GeForce MX250 与 Intel UHD Graphics 630。
- HyperFrames 版本：本机缓存 CLI v0.9.72。`HF-normal` 使用默认浏览器 GPU 自动探测。`HF-soft` 加 `--no-browser-gpu`。

### 耗时汇总

23 个 HyperFrames 两种模式均成功的项目：

| 模式 | 成功数 | 总耗时 (s) | 平均 (s) | 中位 (s) | 总耗时加速比 | 逐项几何平均加速比 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| HF-normal | 23 | 959.39 | 41.71 | 31.35 | 1.00x | 1.00x |
| HF-soft | 23 | 891.16 | 38.75 | 28.63 | 1.08x | 1.10x |
| OpenCat CPU（软腿） | 23 | 95.11 | 4.14 | 2.13 | 10.09x | 14.34x |
| OpenCat GPU（硬腿） | 23 | 52.67 | 2.29 | 2.01 | 18.21x | 16.75x |

OpenCat 在全部 24 个项目上成功。计入 `claude-paper-launch` 后，OpenCat CPU 总耗时为 97.74 s，OpenCat GPU 总耗时为 55.10 s。HF 两列沿用 r51 测量（本轮未重跑 HF）。

OpenCat GPU 相对 OpenCat CPU 的总耗时加速比为 1.81x。大型 WebGL 项目收益最大：`liquid-brand-refraction` 从 CPU 的 40.15 s 降到 GPU 的 4.87 s，加速 8.24x。小尺寸项目中，GPU 初始化成本可能抵消收益。例如 `heygen-01-ui-sting` 的 CPU 耗时为 0.82 s，GPU 耗时为 1.00 s。

HF-normal 与 HF-soft 在 23 个成功项目上的输出逐字节相同，MD5 全部一致。

### 逐项目耗时

单位为秒。

| 项目 | 规格 | HF-normal | HF-soft | OpenCat CPU | OpenCat GPU |
| --- | --- | ---: | ---: | ---: | ---: |
| HF-heygen-stripe | 1920x1080@30 | 36.76 | 34.49 | 2.13 | 1.96 |
| claude-design-send-hyperframes-launch | 1080x1080@30 | 35.43 | 28.63 | 2.56 | 2.30 |
| claude-paper-launch | 1920x1080@30 | 失败 | 失败 | 2.63 | 2.43 |
| cloud-render-launch | 1920x1080@30 | 30.77 | 29.26 | 1.51 | 1.45 |
| codex-five-hour-limit-replica | 3840x2160@60 | 22.84 | 22.50 | 4.00 | 3.33 |
| figma-launch | 1080x1080@30 | 85.48 | 69.76 | 3.50 | 2.44 |
| frame-md-launch-storyboard | 1920x1080@30 | 52.07 | 52.73 | 3.56 | 2.95 |
| heygen-01-ui-sting | 720x720@30 | 13.88 | 13.35 | 0.82 | 1.00 |
| heygen-02-bouncy-ui | 1080x1080@30 | 12.72 | 12.70 | 0.80 | 1.03 |
| heygen-03-message-sting | 720x720@30 | 15.25 | 14.54 | 0.76 | 0.96 |
| heygen-04-generate-reel | 720x1280@30 | 20.18 | 17.96 | 1.00 | 1.11 |
| heygen-hero | 720x720@30 | 26.20 | 26.36 | 0.90 | 1.02 |
| hyperframes-launch | 1920x1080@30 | 44.36 | 37.02 | 2.71 | 2.52 |
| inspector-launch | 1920x1080@30 | 171.28 | 165.35 | 4.68 | 4.06 |
| k3-promo | 1920x1080@30 | 21.51 | 16.06 | 3.30 | 3.17 |
| liquid-brand-refraction | 1920x1080@30 | 55.70 | 55.65 | 40.15 | 4.87 |
| pr-to-video-launch | 1920x1080@30 | 34.65 | 32.06 | 1.81 | 1.74 |
| sfx-music-launch | 1920x1080@30 | 31.24 | 26.59 | 1.91 | 2.01 |
| spacex-launch | 1920x1080@30 | 28.25 | 22.83 | 2.13 | 1.99 |
| texture-launch-video | 1920x1080@30 | 31.35 | 23.35 | 2.18 | 1.70 |
| timeline-launch | 1920x1080@30 | 28.92 | 23.98 | 1.71 | 1.61 |
| variables-launch | 1920x1080@30 | 66.78 | 72.36 | 4.88 | 3.23 |
| vfx-heygen-combined | 1920x1080@30 | 54.95 | 55.60 | 6.01 | 4.18 |
| website-to-hyperframes | 1920x1080@30 | 38.82 | 38.04 | 2.10 | 2.05 |

### 画质汇总

以 HF-normal 输出为基准。剔除 `claude-paper-launch` 与 `liquid-brand-refraction` 后，共 22 项：

| 对比 | 项目数 | 平均 MAE | 平均 SSIM | 最低 SSIM | 平均 PSNR (dB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| OpenCat CPU vs HF-normal | 22 | 1.345 | 0.9900 | 0.9743 | 37.10 |
| OpenCat GPU vs HF-normal | 22 | 1.370 | 0.9898 | 0.9742 | 36.99 |
| OpenCat GPU vs OpenCat CPU（全部 24 项） | 24 | 0.514 | 0.9973 | 0.9886 | 47.65 |

相对各项目 SWGL 参考视频。剔除 `liquid-brand-refraction` 后，共 22 项：

| 模式 | 平均 MAE | 平均 SSIM | 平均 PSNR (dB) |
| --- | ---: | ---: | ---: |
| HF-normal | 2.207 | 0.9874 | 36.77 |
| OpenCat CPU | 2.465 | 0.9840 | 33.72 |
| OpenCat GPU | 2.479 | 0.9838 | 33.64 |

结果说明：

- OpenCat 两条腿相对 HF-normal 的平均 SSIM 约为 0.990。主要差异来自字体光栅化、抗锯齿、文本度量和子像素定位。
- `claude-design-send-hyperframes-launch` 的 CPU 对 HF-normal MAE 为 1.360，SSIM 为 0.9883。此前已确认该项目存在时间线参考漂移。
- `spacex-launch` 的 CPU 对 HF-normal MAE 为 3.296，SSIM 为 0.9821。r45 布局量化与 r46 显式行高量化后剩余差异来自字体光栅化与 caret 相位。
- `claude-paper-launch` 缺少 `typenew.mp3`、`click.mp3`、`toggle.mp3`。HyperFrames 两种模式均因 `audio_processing_failed` 退出。OpenCat 跳过缺失音频并完成渲染。
- `liquid-brand-refraction` 的 HyperFrames 日志报 Three.js 模块 404。其 HyperFrames 输出缺少 Three.js 内容。该项目耗时保留，画质对比单独标注并排除均值。
- r80 改动（core runtime JS，净减 272 行）：`webgl_api.js`/`html_std_api.js`/`webgpu_api.js` 二次精确合并等价 emit/descriptor/helper 样板；48 段 MD5 48/48 与 base 逐字节一致，16/16 确定性渲染一致，webgpu harness 逐字节一致。详见 docs/render-benchmark/README.md 2.33 节。
- r79 为诊断轮，无代码改动。frame-md-launch-storyboard 段 889:919 热点在底部字幕带；样机内 video 解码/色彩差占 46.7%，字幕回退字体/光栅化差占 37.7%，无最小安全修复。详见 docs/render-benchmark/README.md 2.32 节。
- r78 为 engine 编码 16bit 中间转换实验轮，无代码改动。候选改善 heygen-01（CPU MAE 1.8354→1.0520）但全量 17/23 项目回退（均值 +0.22/+0.21），全局增亮偏离 HF，已回滚。详见 docs/render-benchmark/README.md 2.31 节。
- r77 为诊断轮，无代码改动。heygen-01-ui-sting 段 147:177 背景占 MAE 79%，OC 渲染忠实（背景精确 `#f2f4f7`），差异来自 engine 编码 RGB→YUV 8bit 位深（16bit 中间更接近 HF）；按规则不改代码。详见 docs/render-benchmark/README.md 2.30 节。
- r76 改动（core `text/mod.rs`）：`chrome_query_weight` 在家族仅有 w500 面时把 w400 请求映射为 w500，补齐 RefSans 的 DEF_FAM 命中路径；48 段输出与 base 逐字节一致（零像素变化），pr-to-video 改善保持；全局符号回退候选因回退被拒。详见 docs/render-benchmark/README.md 2.29 节。
- r75 改动（engine GPU 执行器，净减 116 行）：合并 `wgpu_executor.rs`/`stream_executor.rs` 精确重复逻辑并共享 `dump_file`；48 段 MD5 48/48 与 base 逐字节一致，GPU 腿两次复渲染 24/24 一致。详见 docs/render-benchmark/README.md 2.28 节。
- r74 为 GPU 硬腿性能诊断轮，无代码改动。剖析 codex/variables/frame-md/figma/liquid：分别由 x264 编码、lane 回读、主线程 JS 绑定；回读后移（depth-1）与 spare surface 预创建候选均无收益并回滚。详见 docs/render-benchmark/README.md 2.27 节。
- r73 为 engine 视频路径受控实验轮，无代码改动。夹具 A/B 中 nort 夹具改善 -0.212 但场景两腿回退 +0.12；色度 fancy 上采样场景噪声级且方向不一致；默认 Linear 采样已最优，解码缩放 1:1 为 no-op；残差亮度主导且多为全局偏置，按规则不改代码。详见 docs/render-benchmark/README.md 2.26 节。
- r72 为诊断轮，无代码改动。variables-launch 段 639:669 对 HF-normal CPU MAE 2.2367 / SSIM 0.974252，残差热点在中心视频卡（区域 MAE 4.10 vs 侧卡 2.09），放大为全场边缘重影；排除时间线/相位、布局几何、滤镜时序、字体、cover 裁剪与颜色管线，夹具对照确认属 engine 视频重采样/合成亚像素差异，core 无缺陷可修，按规则不改代码。详见 docs/render-benchmark/README.md 2.25 节。
- r71 改动（core `text/mod.rs`）：符号门控 fallback 追加 Segoe UI Symbol，补齐 r70 遗留的 ✳/⏺ 单色度量；v9 把 Symbol 直接加入通用列表会抢走 claude-design-send 拉丁（回退 +0.945），已否决。最终门控只在含 U+2300–U+23FF/U+2700–U+27BF 且非 emoji-presentation 的文本启用。pr-to-video-launch 段 435:465 CPU MAE 1.2272→1.0867 / SSIM 0.976947→0.979091、GPU 1.3275→1.1858 / 0.976520→0.978671；claude-design-send 字节不变；48 段仅 2 段变化、无回退。详见 docs/render-benchmark/README.md 2.24 节。
- r70 改动（core `text/mod.rs`）：非 emoji-preferred 文本塑形过滤 Emoji 字体面，修正 text-default 符号（✳/⏺）回退 color emoji 字体造成的行盒/度量差。pr-to-video-launch 段 435:465 CPU MAE 1.2451→1.2272 / SSIM 0.976334→0.976947，GPU 1.3472→1.3275 / 0.975956→0.976520；HF-heygen-stripe 同步微降；48 段仅 2 项变化、无回退。详见 docs/render-benchmark/README.md 2.23 节。
- r69 改动（core `resolve.rs`）：flex/grid 子项 blockify 清除 `inline_level`，修正 span flex item 的 `inline_bg` 忽略 padding-top 造成的背景/字形上移约 8.8-12px。probe 夹具 chips 带 MAE 3.03→2.08；pr-to-video-launch 段 435:465 CPU 1.3184→1.2451 / SSIM 0.975016→0.976334，GPU 1.4274→1.3472 / 0.974618→0.975956；48 段仅该项目变化、无回退（平均 MAE CPU 2.7398→2.7366、GPU 2.7161→2.7126）。详见 docs/render-benchmark/README.md 2.22 节。
- r68 为对齐诊断轮，无代码改动。pr-to-video-launch 段 435:465 的 SSIM 低（0.975）由 cmd 文本/chips 行/think 行局部错位造成：chips 高 12px、inputbar 上移 3px、cmd 下移 6px；静态探针复现。根因含占位符预卷回调、`.chips` flex 容器盒高差、回退字形行盒度量、窗口 AA，无最小安全修复。详见 docs/render-benchmark/README.md 2.21 节。
- r67 改动（core `80b19acc`）：`script/runtime/` 共享助手去重，净减 201 行（+356/−557，10 个 JS 文件）；48 段 MD5 与 r64 逐字节一致，颜色 32 输入、Encoder 38 项、综合线束 22 阶段通过。详见 docs/render-benchmark/README.md 2.20 节。
- r66 为性能诊断轮，无代码改动。liquid 外 CPU 腿四高耗时项目（variables 视频解码、vfx CPU 腿 GPU 流模拟+warmup、inspector 半调 FillPattern、codex restore）热点 profiling；raster 并行/媒体缓存/prefetch 线程调参均回退，无最小安全优化。详见 docs/render-benchmark/README.md 2.19 节。
- r65 为诊断轮，无代码改动。liquid-brand-refraction CPU 段 75:105 偶发 MD5 偏差定向 10 次 0/10 复现（批跑/交错才出现）；偏差样本两两不同、局限 WebGL 液滴带。编码器重编码、GPU 流 dump（除 8 字节 GeneratedImageId）、JS/帧序均排除，仅 CPU 腿，结论为 SwiftShader 执行/readback 外部库非确定性，无受支持开关、不硬改。详见 docs/render-benchmark/README.md 2.18 节。
- r64 改动（core `76c77527`、`f2daff8f`）：补齐 r60 SVG filter 遗留——运行时 `el.style.filter=url(#id)` 接入 SVG filter 注册表（受控页 CSS 内联与 JS 运行时像素 MAD=0.000）；`CssFilterOp` 新增 `url_ref` 回写 `url(#id)` 不丢 sy；四处 style 代理 `has()` 统一单源排除 innerText/textContent。24 项 GPU 24/24、CPU 23/24 与 r61 逐字节一致；liquid CPU 差异经新二进制 3/3、旧二进制 2/2 重跑复现 base MD5，属既有运行级偶发非确定性（r63 1/6，约 62 dB），未处理。CSS filter 区域百分比与多原语链需大重构，按规则不做。详见 docs/render-benchmark/README.md 2.17 节。
- r63 为性能诊断轮，无代码改动。`liquid-brand-refraction` CPU 腿段 75:105 首帧 readback 约 23.5 s，后续约 0.75 s/帧；该 23 s 主体为 SwiftShader 内部 spirv-opt + Reactor JIT，`VkPipelineCache::getData` 不序列化且无 `VK_KHR_pipeline_binary`。`EGL_ANDROID_blob_cache` 仅覆盖 ANGLE 翻译层，暖缓存 29 条命中但交错 3 次中位首帧 23.36→23.03 s（噪声内），按规则回滚；回滚后目标与抽检 4 腿 MD5 与 r62_verify 一致。另观测到一次既有罕见非确定性基线 MD5 偏差（1/6），未处理。详见 docs/render-benchmark/README.md 2.16 节。
- r62 为诊断轮，无代码改动。inspector-launch 段 660:690 halftone 点阵（backing 1600x1220 放大至 CSS 4320x3300，约 7 万全圆 arc/帧，批为 `FillOvalBatch`）对齐受控变体实验：统一 4 段三次贝塞尔路径使 CPU 窗口外 MAE 2.027→2.231 回退；统一 Skia `add_oval` 路径或统一 draw_oval 使 GPU 2.190→2.778 回退；GPU 去阈值在本段无变化；batchColor alpha 截断改善仅 ±0.015 噪声级。CPU 偏好 draw_oval、GPU 偏好贝塞尔，现有按腿分裂为两腿各自最优，无净收益变体，按规则回退、保留 r61 基线（回退后全量 48 段与 r61 逐字节相同，48/48 MD5）。窗口外残差约 2 MAE 含 +0.7~0.9/通道亮度偏置，归因为点覆盖表示、放大采样与全局滤镜复合；另发现颜色解析在 context2d.js 与 omp/protocol.rs 存在两份副本（`@omp` 并行循环走后者）。详见 docs/render-benchmark/README.md 2.15 节。
- r61（core `ea2f896f`）把 fallback 字体目录扫描缓存扩展到跨进程：进程缓存未命中时先按目录收集字体文件路径/大小/mtime 指纹（镜像 fontdb 遍历语义），经确定性哈希命名 `~/.opencat/cache/fontdirs-<hash>.json`，版本/目录列表/文件清单全等则命中并按原序重建 FaceInfo（`Source::File` 懒 mmap、families 只存名称），任何失配/损坏/失败回退 `load_fonts_dir` 扫描并以临时文件 + rename 原子重建。24 项 48 段输出与 r60 逐字节相同（MD5 48/48）；失效测试（损坏缓存、篡改指纹、重命名字体文件）均正确回退重建、渲染不变。公平交错复测（1 帧探针、相邻、3 次中位数）：open -4.8%（15416→14682 ms，约 321→306 ms/项）、parse -5.4%，每进程省约 15 ms；r57 后单次 `load_fonts_dir` 实测约 25-35 ms。全量单次 wall 差异由 liquid CPU 首帧 SwiftShader 方差与 vfx GPU base 离群主导，启动收益在全量中不可分辨。任务 B 诊断：warm frame meas≈191 ms × 108 为 driver 首 tick 1988 次 style 写与 108 次几何读交错的一次性 reflow 成本（稳态帧 meas=0、复用层已生效，约占该项 wall 3%），首帧 draw（GPU 384.9 ms）为管线初始化固有成本、warm frame 机制已移出段帧，r55 已否决异步 readback，均记录不改。详见 docs/render-benchmark/README.md 2.14 节。
- r60（core `678f2135`、`c14e91c6`）修复 heygen-01-ui-sting 段 147:177 两处差异：A) gsap CSSPlugin 以 `p in style` 选择补间路径，OpenCat style 代理 `has()` 恒真使 innerText 改走 CSS 补间、起始 token 前导零被误判为单位后缀污染结束串（帧 5 渲染出 "5,1416"）；`has()` 排除 innerText/textContent 及厂商前缀变体后帧 5 数字宽 144px = HF。B) 收集内联 SVG `<filter><feGaussianBlur stdDeviation>` 注册表，`filter: url(#id)` 映射为各向异性 blur（`CssFilterOp` 增 sy 字段），`#d-tail` 尾字纵向柔化对齐 HF。段 vs HF：CPU MAE 1.865→1.835、GPU 1.909→1.879；帧 5 CPU MAE 2.070→1.406；其余 23 项与 r59 指标差 0.0、无回退；同段两次 MD5 一致。计时 r60 CPU 102.92 s / GPU 56.77 s（r59 103.82/57.35，差异在噪声内）。详见 docs/render-benchmark/README.md 2.13 节。
- r59（core `4ed4c245`）支持 `font-variant-numeric: tabular-nums` 与 `font-feature-settings`：CSS 解析→继承字段 `font_features`→cosmic-text 塑形传 OpenType feature（tnum 等），修复 heygen-01-ui-sting `#d-amt` 大数字计数器按比例数字布局导致 `#d-tail` 横向错位。段 147:177 vs HF：CPU MAE 2.096→1.865、GPU 2.137→1.909，数字 bbox 帧 0/2 对齐 HF；其余 23 项逐字节不变、无回退；同段两次 MD5 一致。`filter: url(#vsmear)` 各向异性模糊因横切 DOM/CSS/样式风险未采用（见 2.12）。详见 docs/render-benchmark/README.md 2.12 节。
- r58（engine `c52d9f72`）统一 `DrawOp::ImageRect` 采样为自适应规则（identity→Nearest、scale≤1→Linear、否则→Mitchell），修复 `Static`/`Generated` 图恒用 Nearest 导致缩小静态图与 Chrome 线性重采样的条纹差异。HF-heygen-stripe 段 565:595 vs HF：CPU MAE 1.636→1.349、GPU 1.683→1.413；heygen-03-message-sting CPU 1.059→0.932；其余 21 项逐字节不变、无回退；同段两次 MD5 一致。GPU 耗时持平、CPU 在噪声内。预缩放核/mipmap 方向受控实验无效（约 0.01），未采用。详见 docs/render-benchmark/README.md 2.11 节。
- r57（core `5d8e7fc1`、engine `8e46e471`）优化启动固定成本：core 进程级缓存系统 fallback 字体目录扫描（消除 engine 解析与 core prepare 对同批目录的重复扫描），engine 视频内禀宽高探测改流式 `MediaSource::open`（消除整文件读取与拷贝）。24 项 48 段输出与 r52 逐字节相同（MD5 48/48），无画质变化。公平交错复测：启动 open -11.9%（约 346→305 ms/项），probe_insert -61.9%、parse -3.7%；帧渲染编码不变，全量总耗时降幅等于 open 降幅（约 41 ms/项，对 r52 基线约 CPU -1.0%、GPU -1.8%、合计 -1.3%）。详见 docs/render-benchmark/README.md 2.10 节。
- r56 为诊断轮，无代码改动。1/64 量化 rect 系统实验（variables-launch 段 639:669 vs HF MAE，CPU 腿）：基线 2.237，A1 全量 1/64 2.690、B x/y 整数 w/h 1/64 2.748、C x/y 1/64 w 整数 2.540，三变体 30 帧逐帧全部恶化，按规则回退。像素边缘测量：基线整数网格与 Chrome 卡片左边缘差 <0.05px 已对齐，1/64 保留 taffy 相对 Blink 约 0.8px 的系统性偏移、边缘左移约 0.8px，1/64 方向证伪；真实残余为 taffy 算法级布局偏移，非最小安全改动。输出逐字节同 r52/r53，画质与耗时沿用 r52。详见 docs/render-benchmark/README.md 2.9 节。
- r53（engine `cb485547`）移除 `execute_render` 中 `take_prev` 后冗余的 `make_current` 调用（一行清理），24 项 48 段输出与 r52 逐字节相同（MD5 一致），无画质变化。全量复测 CPU 总耗时 97.45 s（对 r52 -0.3%）、GPU 55.35 s（+0.5%）（24 项口径），在单次测量噪声内。性能探测（`out/prof/r53_diag/`）：启动 open 阶段平均约 343 ms/项（parse 约 275 ms、probe_insert 约 104 ms）；liquid-brand-refraction CPU 腿首帧 SwiftShader shader 编译/readback 约 23.5 s、后续约 0.7 s/帧；variables-launch GPU 腿编码 eofdrain 约 778 ms；inspector-launch GPU 腿 FPpat 约 715 ms/31 帧。本轮只保留一行冗余调用删除，探测结论留待后续轮次。详见 docs/render-benchmark/README.md 2.8 节。
- r52（core `f0093ce4`）把 backdrop-filter 元素自身 CSS filter 的 SaveLayer 移到 SaveBackdropLayer 之前，使元素自身 filter 包裹 backdrop 合成结果（Chrome 规范语义），修复 texture-launch-video 段 314:344 切点边界帧：帧 342/343 vs HF MAE 9.78/5.71 → 6.32/3.62（CPU），段均值 1.468→1.284；GPU 段均值 1.466→1.294。24 项 48 段中 46 段与 r51 逐字节相同、仅 texture 2 段变化、无回退；全量平均 MAE/PSNR/SSIM 改善（CPU vs HF 1.353→1.345）。帧 342 残余约 6 MAE 的根因是 backdrop 快照采样空间（Chrome-CPU 在元素 local space 逆变换采样，OC 在 screen space 采样，元素带 scale 变换时不同），模拟该行为需重构 backdrop 快照机制，非最小安全改动，按规则停下汇报；backdrop sigma 按变换缩放方案因模拟 Chrome-GPU 错误模式而否决。耗时 CPU +2.0%、GPU -0.1%，在单次测量噪声内。
- r51（engine `67e869d8`）在 HTML 驱动 `__ocPlayAct` 的段首 act seek 前追加反向网格对齐预卷（W=min(8, floor(late*fps)) 步、events ON），重放近期 tween/canvas 历史使段首状态收敛到连续播放，修复 inspector-launch 段 660:690 段首漂移：帧 661-665 MAE 7.5/6.0/4.8/3.5/2.5 → 2.6/2.4/2.6/2.3/1.9，整段 vs HF CPU 2.544→2.119、GPU 2.594→2.175，对 SWGL 参考 CPU 3.07→2.50、GPU 2.76→2.20。预卷每 act 仅触发一次、仅段首 late>0.0001 时进入；24 项 48 段中 46 段与 r49 逐字节相同、仅 inspector 2 段变化、无回退。干净复测耗时与 r49 在噪声内一致：CPU 93.25 s（-0.9%）、GPU 52.72 s（+1.3%），预卷为每 act 一次性成本、无逐帧开销。移植 HF 完整重叠跨度重放（约 150 行）因回归风险更高而否决。单帧 frame 675 vs HF MAE 1.955（r49 settle nudge 1.95 保留）。帧 660 残余 7.60 为 HF 自身 canvas 滞后边界伪影；texture/heygen-01/spacex 首帧漂移与 r49 字节级相同，属另一类问题，留待后续。
- r50 为诊断轮，无代码改动。受控实验（spacex 实际字体、多字号、Chrome CDP 截图 vs OpenCat 单帧）确认 spacex 文本 MAE 根因：Chrome 经 DirectWrite hinting 掩码光栅化（小字号更 crisp、更重），OpenCat 经矢量轮廓 + Skia 路径 AA（更柔和），属覆盖度固有差异，最小改动无法对齐；可变字体 opsz 需 cosmic-text/harfrust 上游变体轴支持（0.19 仅 wght），且 spacex 目标段为 Hanken Grotesk（无 opsz），不影响该段。输出逐字节同 r49，画质与耗时沿用 r49。详见 docs/render-benchmark/README.md 2.5 节。
- 本轮为 30 帧片段、单次测量。计时包含启动和媒体准备成本。全片渲染会分摊固定成本，加速比会低于本结果。

## 文档与目录

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)：分层、数据契约、渲染后端与设计不变量。
- [docs/render-benchmark/README.md](docs/render-benchmark/README.md)：完整四模式耗时与画质测量报告。
- [docs/html-align/VULKAN-SWEEP-PROFILE-2026-11-15.md](docs/html-align/VULKAN-SWEEP-PROFILE-2026-11-15.md)：Vulkan 对齐性能记录。
- `examples/`：可渲染的 HyperFrames 与 WebGL 示例工程。
- `packages/create-opencat/`：Vite + Tailwind 项目脚手架。构建后自动调用 `opencat render`。
- `scripts/`：回归门禁、SSIM 对比与对齐脚本。
- `tools/`：对齐工具与 ANGLE 运行时文件。
