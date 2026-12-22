# HyperFrames 与 OpenCat 渲染耗时及画质对比

日期：2026-12-22。OpenCat 提交：core `76c77527`、`f2daff8f`（r64；运行时 style.filter url(#id) 接入 SVG filter 注册表、CssFilterOp 保留 url_ref 回写、全部 style 代理 has() 排除 innerText/textContent，见 2.17；r80 core 运行时 HTML/WebGL/WebGPU JS 二次精确去重，净减 272 行，48 段 MD5 与 base 逐字节一致，见 2.33；r79 为无代码改动的诊断轮，frame-md-launch-storyboard 残差来自样机内视频解码/字幕回退字体光栅化，见 2.32；r78 为无代码改动的 engine 编码 16bit 中间路径实验轮（heygen-01 改善但 17/23 项目回退，回滚），见 2.31；r77 为无代码改动的诊断轮，heygen-01-ui-sting 残差定位于 engine 编码 RGB→YUV 8bit 位深色偏差，见 2.30；r76 core `text/mod.rs` `chrome_query_weight` 补齐仅含 w500 面家族对 w400 请求的映射（48 段 MD5 与 base 逐字节一致，符号全局化因 pr-to-video GPU +0.0077 被拒），见 2.29；r75 engine 精确等价合并 GPU 执行器重复逻辑与共享 dump helper，净减 116 行，48 段 MD5 与 base 逐字节一致，见 2.28；r74 为无代码改动的 GPU 腿性能诊断轮，回读传输与首帧 flush 两项候选均回滚，见 2.27；r73 为无代码改动的 engine 视频路径单因素实验轮，重采样核/色度 siting 变体均否决，见 2.26；r72 为无代码改动的诊断轮，variables-launch 段 639:669 低 SSIM 残差定位于 engine 视频重采样/合成亚像素差异，core 无缺陷可修，见 2.25；r71 core `text/mod.rs` 符号门控 fallback 追加 Segoe UI Symbol（pr-to-video-launch CPU MAE 1.2272→1.0867、SSIM 0.976947→0.979091，GPU 1.3275→1.1858、SSIM 0.976520→0.978671，claude-design-send 字节不变，见 2.24）；r70 core `text/mod.rs` 非 emoji 文本塑形过滤 Emoji 字体面，符号回退单色字体度量（pr-to-video-launch CPU MAE 1.2451→1.2272、SSIM 0.976334→0.976947，HF-heygen-stripe 亦微降，见 2.23）；r69 core `resolve.rs` flex/grid 子项 blockify（清除 inline_level），修正 span flex item 背景/字形锚定偏移，pr-to-video-launch CPU MAE 1.3184→1.2451、SSIM 0.975016→0.976334，见 2.22；r68 为无代码改动的对齐诊断轮，pr-to-video-launch 段 435:465 SSIM 低由占位符预卷回调、flex 容器盒高差约 12px、回退字形行盒度量与窗口 AA 叠加，均未找到最小安全修复，见 2.21；r67 core `80b19acc` 提取运行时共享助手合并精确重复代码，净减 201 行，48 段输出与 r64 逐字节一致，见 2.20；r65 为无代码改动的诊断轮，liquid-brand-refraction CPU 偶发像素差异定位于 SwiftShader 执行/readback 侧外部库非确定性，见 2.18；r66 为无代码改动的性能诊断轮，四个 CPU 腿高耗时项目热点均为必要栅格化/媒体工作，无最小安全优化，见 2.19。此前 r63 为无代码改动的性能诊断轮，liquid-brand-refraction CPU 腿首帧 23 s SwiftShader 编译成本无受支持落盘缓存路径；r62 为无代码改动的诊断轮，inspector-launch halftone 点阵对齐变体实验负结果；r61 core `ea2f896f` fallback 字体目录元数据跨进程磁盘缓存，见 2.14-2.16。此前 r60 core `678f2135`、`c14e91c6` gsap innerText 补间路由修复与内联 SVG `filter: url(#id)` 各向异性模糊、r59 core `4ed4c245` font-variant-numeric 塑形、r58 engine `c52d9f72` 图像绘制采样统一、r57 core `5d8e7fc1`/engine `8e46e471` 启动优化、r52 修复 texture-launch-video 切点边界帧）。机器：Windows x64，16 逻辑核，31.8 GB 内存，NVIDIA GeForce MX250 与 Intel UHD Graphics 630。

## 1. 测试范围与方法

- 项目：`F:/hyperframes-launches` 下 24 个项目。
- 片段：每个项目取 30 帧。多数项目取参考视频中段；`claude-paper-launch` 取 150:180；`frame-md-launch-storyboard` 取 889:919。
- 输出：H.264 MP4，视频 CRF 18。所有比较只读视频流。
- 计时：逐项串行运行，记录完整进程墙钟时间。计时包含启动、编译或脚本准备、媒体解码、绘制与编码。计时在直接 shell 中执行；代理 shell 工具包装器会给渲染进程附加开销，该路径的测量值系统性偏高约 10%，不能作为计时口径。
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
| OpenCat CPU（软腿） | 23 | 95.11 | 4.14 | 2.13 | 10.09x | 14.34x |
| OpenCat GPU（硬腿） | 23 | 52.67 | 2.29 | 2.01 | 18.21x | 16.75x |

OpenCat 在 24 个项目上全部成功。计入 `claude-paper-launch` 后，OpenCat CPU 总耗时为 97.74 s，OpenCat GPU 总耗时为 55.10 s。HF 两列沿用 r51 测量（本轮未重跑 HF，同一缓存 CLI 与项目源码；HF 输出 mp4 直接复用为画质基线）。r53（engine `cb485547`，一行清理，输出与 r52 逐字节相同）复测 23 项 CPU 总耗时 94.94 s、GPU 52.93 s，对 r52 为 -0.2% / +0.5%，在测量噪声内；表内沿用 r52 测量值，r53 明细见 2.8。

主要结论：

- r53（engine `cb485547`）移除 `execute_render` 中 `take_prev` 后冗余的 `make_current` 调用（一行清理）。24 项 48 段输出与 r52 逐字节相同（MD5 一致、逐项 MAE=0），无画质变化，无逐帧开销。
- r53 复测耗时为直接 shell 串行干净测量：CPU 23 项总耗时 94.94 s 对 r52 95.11 s（-0.2%），GPU 52.93 s 对 52.67 s（+0.5%）；24 项口径 CPU 97.45 s（-0.3%）、GPU 55.35 s（+0.5%），均在单次测量噪声内。r53 另做启动与热点性能探测，为后续优化轮提供依据（见 2.8）。
- r52 段输出与 r51 在 23 个项目上逐字节相同：24 项 48 段中 46 段 MD5 一致、逐项 MAE=0；仅 `texture-launch-video` 的 2 段变化（r52 core 修复只作用于 backdrop-filter 元素自身带 CSS filter 的合成路径，见 2.7）。
- 耗时为直接 shell 串行干净测量：r52 CPU 总耗时 95.11 s 对 r51 93.25 s（+2.0%），GPU 52.67 s 对 52.72 s（-0.1%）。CPU 增幅主要来自 `figma-launch` 单次 3.50 s 的测量噪声（安静条件复测 2.82/2.81 s，与 r51 2.75 s 一致）；r52 修复对 46 个字节不变段无逐帧开销。
- OpenCat CPU 软腿总耗时是 HF-normal 的 1/10.09。逐项几何平均加速比为 14.34x。
- OpenCat GPU 硬腿总耗时是 HF-normal 的 1/18.21。逐项几何平均加速比为 16.75x。
- OpenCat GPU 相对 OpenCat CPU 的总耗时加速比为 1.81x。小分辨率和短视频项目中，GPU 初始化成本会抵消收益；例如 `heygen-01-ui-sting` CPU 为 0.82 s，GPU 为 1.00 s。
- 大型 WebGL 项目中 GPU 硬腿收益最大。`liquid-brand-refraction` 从 CPU 的 40.15 s 降到 GPU 的 4.87 s，加速 8.24x。
- HF-soft 与 HF-normal 的 23 个成功输出逐字节 MD5 全部相同（r51 测量，本轮沿用）。HF-soft 总耗时比 HF-normal 低约 7%，但差异来自浏览器启动与探测开销，像素结果没有变化。
- r52 为单次串行测量；48 段输出中 46 段与 r51 逐字节相同，画质变化集中在 `texture-launch-video`（详见 2.7 与第 3 节）。同段两次渲染 MD5 一致，确定性无回退。r53 复测同为单次串行测量。

### 2.2 逐项目耗时

| 项目 | 规格 | 帧区间 | HF-normal | HF-soft | OpenCat CPU | OpenCat GPU | HF-normal/CPU | HF-normal/GPU |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| HF-heygen-stripe | 1920x1080@30 | 565:595 | 36.76 | 34.49 | 2.13 | 1.96 | 17.24x | 18.80x |
| claude-design-send-hyperframes-launch | 1080x1080@30 | 691:721 | 35.43 | 28.63 | 2.56 | 2.30 | 13.82x | 15.42x |
| claude-paper-launch | 1920x1080@30 | 150:180 | 失败 | 失败 | 2.63 | 2.43 | — | — |
| cloud-render-launch | 1920x1080@30 | 555:585 | 30.77 | 29.26 | 1.51 | 1.45 | 20.40x | 21.19x |
| codex-five-hour-limit-replica | 3840x2160@60 | 289:319 | 22.84 | 22.50 | 4.00 | 3.33 | 5.71x | 6.86x |
| figma-launch | 1080x1080@30 | 946:976 | 85.48 | 69.76 | 3.50 | 2.44 | 24.42x | 34.96x |
| frame-md-launch-storyboard | 1920x1080@30 | 889:919 | 52.07 | 52.73 | 3.56 | 2.95 | 14.63x | 17.64x |
| heygen-01-ui-sting | 720x720@30 | 147:177 | 13.88 | 13.35 | 0.82 | 1.00 | 16.84x | 13.82x |
| heygen-02-bouncy-ui | 1080x1080@30 | 167:197 | 12.72 | 12.70 | 0.80 | 1.03 | 15.90x | 12.31x |
| heygen-03-message-sting | 720x720@30 | 177:207 | 15.25 | 14.54 | 0.76 | 0.96 | 20.17x | 15.87x |
| heygen-04-generate-reel | 720x1280@30 | 162:192 | 20.18 | 17.96 | 1.00 | 1.11 | 20.26x | 18.18x |
| heygen-hero | 720x720@30 | 798:828 | 26.20 | 26.36 | 0.90 | 1.02 | 29.05x | 25.69x |
| hyperframes-launch | 1920x1080@30 | 732:762 | 44.36 | 37.02 | 2.71 | 2.52 | 16.39x | 17.64x |
| inspector-launch | 1920x1080@30 | 660:690 | 171.28 | 165.35 | 4.68 | 4.06 | 36.59x | 42.22x |
| k3-promo | 1920x1080@30 | 232:262 | 21.51 | 16.06 | 3.30 | 3.17 | 6.52x | 6.78x |
| liquid-brand-refraction | 1920x1080@30 | 75:105 | 55.70 | 55.65 | 40.15 | 4.87 | 1.39x | 11.44x |
| pr-to-video-launch | 1920x1080@30 | 435:465 | 34.65 | 32.06 | 1.81 | 1.74 | 19.13x | 19.90x |
| sfx-music-launch | 1920x1080@30 | 492:522 | 31.24 | 26.59 | 1.91 | 2.01 | 16.35x | 15.57x |
| spacex-launch | 1920x1080@30 | 577:607 | 28.25 | 22.83 | 2.13 | 1.99 | 13.26x | 14.20x |
| texture-launch-video | 1920x1080@30 | 314:344 | 31.35 | 23.35 | 2.18 | 1.70 | 14.35x | 18.48x |
| timeline-launch | 1920x1080@30 | 488:518 | 28.92 | 23.98 | 1.71 | 1.61 | 16.94x | 17.93x |
| variables-launch | 1920x1080@30 | 639:669 | 66.78 | 72.36 | 4.88 | 3.23 | 13.69x | 20.68x |
| vfx-heygen-combined | 1920x1080@30 | 379:409 | 54.95 | 55.60 | 6.01 | 4.18 | 9.14x | 13.15x |
| website-to-hyperframes | 1920x1080@30 | 612:642 | 38.82 | 38.04 | 2.10 | 2.05 | 18.45x | 18.96x |

表内单位均为秒。`claude-paper-launch` 的 HF 失败原因是原始项目缺少音频文件。

### 2.3 r47 改动：视频元素内禀宽高元数据注入（r46 → r47）

本轮在 core 与 engine 补全视频元素的内禀宽高元数据，并以受控实验确认视频缩放与颜色路径无需改动。输出像素与 r46 逐字节相同，画质指标与 r46 一致。

**内禀元数据注入（core `2c36d558`、engine `5a3f31a6`）**：core `DomElement::Video` 新增 `intrinsic_width`/`intrinsic_height` 字段（serde camelCase、`skip_serializing_if`），构造点初始化为 None。engine `extract_html_with_base_dir` 在 `splice_nested_hosts` 之后、构造 seed 之前遍历 Video 节点，读取本地或远程视频字节并调用 `probe::probe_video` 写入内禀宽高，按路径去重缓存。JS `attachMediaFace` 从 payload 内禀字段初始化 `videoWidth`/`videoHeight`（此前误用布局 `width`/`height`），`serializeNode` 往返保留内禀字段。验证：variables `hook-c.mp4` 内禀 1080×1920，JS 读回 `videoWidth`/`videoHeight` 为 1080/1920。动态创建的 video 在元数据加载前 `videoWidth` 仍为 0，与 Chrome 行为一致（限制，非回退）。

**视频缩放/颜色受控实验（无引擎改动）**：以 570×960 整数画布、`object-fit:cover`、暂停帧 268（8.933 s）对比 Chrome headless CDP 截图与 OpenCat CPU 单帧。采样核 MAE：linear 2.709 < mitchell 2.752 < catmull 2.883 < nearest 3.279；最佳位移 (0,0)，无对齐偏移；颜色通道均值差 [-0.72, +0.53, -1.40]、相关 0.995。关闭色彩往返对纯 Chrome 参考更优（2.424），但对 HF 基准更差（variables 帧 649 视频区 4.274 vs 4.132），因 HF 自身含色彩往返；基准以 HF 为准，保留往返。当前视频路径（linear 采样、色彩往返对齐 HF）已是基准最优。卡片宽度 571 与 Chrome 570.667 的亚像素差因 r45 variables location 量化回退风险未修。

**计时（干净复测）**：首次 r47 基准运行被并发编译负载中断（表观 CPU +12.6%、GPU +15.6%）。安静条件复测后：CPU 总耗时 95.50 s（r46 94.80 s，+0.7%）、GPU 53.13 s（r46 52.47 s，+1.3%），逐项差异在测量噪声内。24 项 48 段输出与 r46 逐字节相同（MD5 一致、逐项 MAE=0），无单项 MAE 回退超过 0.05。

### 2.4 本轮改动：时间线 seek 后追加 settle nudge（r48 → r49）

本轮只改 engine（`2a1bfde9`）。HTML 驱动 IIFE 的 `__ocPlayAct` 在 `tl.seek(late, false)` 之后追加 `tl.seek(late - 0.0001, true)` 与 `tl.seek(late, false)`，强制 GSAP 以 settled 状态重绘，消除 seek 中间回调产生的陈旧绘制。修复单帧 seek 渲染：inspector-launch frame 675（t=22.500）单帧 MAE 由 7.36 降至 1.95（GPU），与 HF 参考一致；同帧三次渲染 MD5 相同，顺序渲染与单帧渲染逐像素一致。

**段基准不受影响**：段模式编码帧由 GSAP ticker 推进（`__ocVtimePlayed` 守卫使时间线只在首帧 seek 一次），nudge 只作用于被丢弃的 warm 帧与单帧路径。24 项 48 段输出与 r47 逐字节相同（MD5 一致、逐项 MAE=0），无回退无改善。干净复测耗时与 r47 在测量噪声内一致（CPU 94.08 s，-1.5%；GPU 52.03 s，-2.1%），nudge 无可测计时开销。

**否决的替代方案（每帧重置 `__ocVtimePlayed`）**：曾尝试让每帧对全部时间线 play+seek+nudge 以实现"顺序渲染与单帧渲染一致"。实测 inspector 段 MAE 由 2.594 恶化到 3.165：HF 基线为连续播放语义，逐帧 seek 偏离该基线（段首帧 seek 距 HF 约 9.2，ticker 推进约 7.8）。已回退，不采用。

**残余差异（留待后续）**：inspector 段 660-667 仍高于 settled 基线。判别实验（段 650:680 与段 660:690 对照）表明 661-667 的偏高是渲染进程预热瞬态（位置依赖，r47 既有），660 为动画边界固有差异（约 7.5，与驱动方式无关）。二者均非 seek 缺陷，修复需预热机制或更深入分析，本轮不处理。

### 2.5 r50 诊断：文本光栅化覆盖度与可变字体 opsz（无代码改动）

本轮为诊断轮，未改动 core 或 engine。目标是定位 spacex-launch 文本 MAE（CPU 3.296）的根因，并评估可变字体 opsz 按字号实例化。结论：两个子项均无安全的最小修复，按规则停下汇报，不做盲改。输出与 r47/r49 逐字节相同（目标段 MD5 一致），全量基准数据沿用 r49。

**受控实验**（`out/prof/r50_diag/textctl/`）：用 spacex 实际字体（Newsreader、Hanken Grotesk、Spline Sans Mono）构造 11 行文本页（16/20/24/30/40px 与 120px，黑底白字），Chrome headless CDP 截图与 OpenCat 单帧 PNG 对比。真实帧（`out/prof/r50_diag/real/`）取 spacex 段帧 587（followup-type，Hanken Grotesk）。

**覆盖度/笔画根因**：Chrome 经 DirectWrite 光栅化字形掩码（带 hinting，小字号笔画吸附像素网格，显得更 crisp、更重）；OpenCat 取矢量轮廓经 Skia `draw_path` 抗锯齿绘制（更柔和）。直方图显示 Chrome 高亮像素更多、OpenCat 中间调更多；小字号 ink 比（OC/Chrome）0.73-0.94，120px 时接近 1。水平/垂直位移检测确认对齐良好（最优移位 MAE 仍 8.15），差异为覆盖度而非位移。该差异源于平台 hinting 掩码与矢量路径 AA 的固有区别，最小改动无法对齐（需掩码光栅化 + 平台 hinting，属管线重设计），本轮不处理。

**opsz 根因**：Newsreader 为可变字体（wght 200-800、opsz 6-72 默认 18）。Chrome 按 `font-optical-sizing:auto` 以 opsz=font-size 实例化；OpenCat 用默认 opsz=18。但 cosmic-text 0.19（harfrust 塑形 + swash 光栅化）仅支持 wght 轴，无 opsz 钩子；塑形 advance 与轮廓同缺 opsz，单独改轮廓会失配。需上游变体轴支持，非最小改动。且 spacex 目标段 577:607 为 followup-type（Hanken Grotesk，无 opsz 轴），opsz 不影响该段 MAE，故本轮不实施。

**计时与画质**：无代码改动，输出逐字节同 r49，耗时与画质沿用 r49 数据，不重复测量。

### 2.6 r51 改动：段首 act seek 前反向网格对齐预卷（r50 → r51）

本轮只改 engine（`67e869d8`）。目标：修复 inspector-launch 段 660:690 段首漂移（r49 残余：帧 661-665 MAE 7.5/6.0/4.8/3.5/2.5，显著高于 666 起的 settled 基线约 1.9）。

**根因**：三因素叠加。(1) Canvas 滞后：inspector 的 halftone canvas 仅由 master tween 的 onUpdate 回调绘制；在同一时间线渲染 pass 中，onUpdate 按 startTime 顺序先于 peak/settle tween 执行，故第 N 帧的 canvas 显示的是上一 pass 的 bgState。(2) settle 初始化时机：段首 warm seek 在 21.9667 处错误初始化 settle tween 的起始混合（0.42，应为 0.3895），因为 peak 在此之前已完成。(3) HF 基线采用首 seek 重叠跨度重放：HF 的 `hf.seek` 在每条时间线首次 seek 时重放重叠窗口内的 tween 历史（`framesSkippedSinceLastSeek`），使段首状态与连续播放一致；OpenCat 驱动在段首只做单次 seek，缺少这段历史重放。

**修复**：HTML 驱动 `__ocPlayAct` 在 r49 settle nudge 之前追加 W=min(8, floor(late*fps)) 步反向网格对齐 seek（events ON），重放最近 W 帧的 tween/canvas 历史，使段首状态收敛到连续播放。fps 由 `ctx.current.frame/time` 推导（frame=0 时回退 30）。预卷每 act 仅触发一次（`__ocVtimePlayed` 守卫），且仅当 `late>0.0001`（act 在段首已处于进行中）才进入；全量渲染与段内新启动的 act 处 late≈0，不触发。

**验证**（段 660:690 vs HF-normal 逐帧 MAE）：帧 661-665 由 r49 的 7.49/6.04/4.80/3.52/2.50 降至 2.58/2.38/2.57/2.31/1.92；段首均值（660-669）3.975→2.684；段对连续基线均值 3.225→1.185（frame=f(t) 对齐）。帧 660 仍为 7.60：HF 自身 canvas 滞后边界伪影（HF@660 canvas 为 bgState@21.9，OC 连续@660 为 bgState@21.9667），属驱动方式无关的固有差异，按任务边界保留不修。整段 30 帧 MAE vs HF：CPU 2.544→2.119，GPU 2.594→2.175。

**影响面**：24 项目 48 段中 46 段与 r49 逐字节相同（MD5 一致、逐项 MAE=0），仅 inspector-launch 的 2 段变化。预卷对其余 23 项目为 no-op：它们的 act 在段首启动（late≤0.0001），不进入预卷分支。texture-launch-video 末两帧（342/343）、heygen-01、spacex 的首帧漂移与 r49 字节级相同，属另一类问题（texture 为视频/合成 cutPoint 区，非段首 seek 历史），不在本轮范围。

**否决的替代方案（移植 HF 完整重叠跨度重放）**：HF 的 `seekGsapTimeline` 用 `spansWhereTweensShareAProperty`/`propertiesWritten` 精确重放每个属性重叠窗口。完整移植约 150 行且依赖 HF 内部结构，回归风险高于网格预卷；任务边界允许帧 660 保留，故采用更小的固定步长网格预卷。

**计时**：CPU 总耗时 93.25 s（对 r49 -0.9%），GPU 52.72 s（+1.3%），在单次测量噪声内。预卷是每 act 一次性成本（最多 8 步反向 seek），段编码帧由 ticker 推进，无逐帧开销。inspector GPU 腿 4.26 s（r49 3.84 s，+0.42 s）为预卷一次性 canvas 重绘成本，以单项目代价换取段首对齐改善，可接受。

**单帧回归**：inspector frame 675 单帧 seek 渲染 vs HF MAE 1.955（r49 settle nudge 为 1.95），r49 修复保留。单帧与段渲染路径在 frame 675 因预卷反向历史不同（单帧自 22.5 回退、段自 22.0 回退后经 ticker 推进）存在约 1.5 MAE 残差，但两者均接近 HF 与连续基线（约 1.8），属 GSAP canvas 滞后的固有余量，非确定性回退。

### 2.7 本轮改动：backdrop-filter 元素自身 CSS filter 包裹 backdrop 合成结果（r51 → r52）

本轮只改 core（`f0093ce4`）。目标：修复 texture-launch-video 段 314:344 末两帧的动画切点/边界帧状态差异（r51 残余：全局帧 342/343，t=11.4/11.4333，即 shaderSceneCutPoint 切点，逐帧 MAE 9.78/5.71，段内其他帧约 1.0）。

**根因**：诊断（`out/prof/r52_diag/`）先排除两个候选。(1) GSAP 时间线状态：帧 342/343 的卡片 scale/blur 与 HF 文本 bbox 完全一致，状态正确。(2) 视频帧相位：Chrome 与 OC 在 currentTime 0.9/0.9333 均显示 frame 27（pts 舍入），相位一致。真实分歧在 backdrop-filter 与元素自身 CSS filter 的合成顺序。卡片同时带 `backdrop-filter: blur(14px) saturate(1.12)` 与 GSAP 驱动的 `filter: blur(...)` 及 scale 变换（1.45→0.88）。Chrome 规范语义：元素自身 filter 作用于 backdrop-filter 结果（整层含 backdrop）。OC core `save_composite_layer` 原把元素自身 CSS filter 的 SaveLayer 放在 `SaveBackdropLayer` 之后，只包裹元素内容，不包裹 backdrop 图片。

**修复**：把 css-filter SaveLayer 的 push 移到 `SaveBackdropLayer` 之前，使元素自身 filter 包裹 backdrop 图片绘制（12 行移动，无新逻辑）。Restore 顺序不变（content Restore、backdrop Restore、clip Restore，3 save/3 restore）。

**验证**（段 314:344 vs HF-normal 逐帧 MAE，CPU 腿）：帧 342/343 由 r51 的 9.78/5.71 降至 6.32/3.62；段均值 1.468→1.284。GPU 腿帧 342/343 为 6.50/3.59，段均值 1.294。对 SWGL 参考 CPU 1.48→1.32、GPU 1.48→1.33。同段两次渲染 MD5 一致，确定性无回退。r51 的 inspector 预卷改善保留（与 r51 字节相同）。

**残余根因（未修，按规则停下汇报）**：帧 342 残余约 6 MAE 来自 backdrop 快照采样空间。Chrome-CPU 在元素 local space（逆变换）采样 backdrop 快照；OC 在 screen space 采样。元素带 scale 变换（1.45→0.88）时两者不同。证据：HF 基线与 Chrome-CPU 一致（1.30）而非 Chrome-GPU（4.86）；边缘行/列均值（top oc 81 vs ch 147、left 39 vs 93、bottom 48 vs 31、right 56 vs 45）显示 OC 采样窗口随变换偏移；模糊核一致（阶跃边缘剖面相同，sigma 约 14）。模拟 local-space backdrop 采样需重构 backdrop 快照机制（按元素局部空间捕获 backdrop 图片），非最小安全改动，本轮不处理。

**否决的替代方案（backdrop 模糊 sigma 按变换缩放）**：曾在 engine `SaveBackdropLayer` 尝试把 backdrop 模糊 sigma 乘 uniform scale（诊断单帧对比 6.27/3.5，对未修复 6.64/4.01，表面更优）。但干净 Chrome-CPU 捕获证明 HF 基线对应不缩放 sigma 的 Chrome-CPU 模式（锐度 0.87 ≈ HF 0.9），Chrome-GPU 才是缩放模式（0.66）。该方案模拟了错误模式，已完全回退，engine 无改动。

**其他边界尖峰（诊断结论，无安全最小修复）**：HF-heygen-stripe 尾部渐进漂移（1.5→2.16）属 ticker 累积类；vfx-heygen-combined 尾部跳变（2.16/2.10/2.03/1.94）限于文本带（y≈483-590，x≈230-1690），属 r50 已诊断的文本光栅化覆盖度差异类；heygen-01 前 7 帧、spacex 前 5 帧、frame-md 帧 4/9 与 r51 字节相同，属段首/字体光栅化类。均无本轮安全最小修复，如实汇报。

**影响面**：24 项目 48 段中 46 段与 r51 逐字节相同（MD5 一致、逐项 MAE=0），仅 texture-launch-video 的 2 段变化。其余 backdrop 项目（hyperframes-launch、website-to-hyperframes、inspector-launch、heygen-04）输出不变：其 backdrop 元素要么无自身 CSS filter，要么不在变换下，不进入被改路径。

**计时**：CPU 23 项总耗时 95.11 s（对 r51 +2.0%），GPU 52.67 s（-0.1%），在单次测量噪声内。figma-launch CPU 单次 3.50 s 为噪声（安静复测 2.82/2.81 s，与 r51 2.75 s 一致）。修复为 op 重排，无逐帧开销。

### 2.8 r53 改动：execute_render 移除 take_prev 后冗余的 make_current 调用（r52 → r53）与性能探测

本轮只改 engine（`cb485547`），一行清理。`VkRenderSession::execute_render` 在 `take_prev_pixels` 之后再次调用 `gl_session.make_current`；`take_prev_pixels` 内部已完成上下文切换与绑定，该调用冗余，删除。

**验证**：24 项目 48 段输出与 r52 逐字节相同（MD5 一致、逐项 MAE=0），无画质变化。

**计时**：直接 shell 串行干净复测。CPU 23 项总耗时 94.94 s（对 r52 95.11 s，-0.2%）、GPU 52.93 s（52.67 s，+0.5%）；24 项口径 CPU 97.45 s（对 r52 97.74 s，-0.3%）、GPU 55.35 s（55.10 s，+0.5%），均在单次测量噪声内。删除冗余调用不引入逐帧开销。

**性能探测**（`OC_FRAME_TIMING` 单段探针，证据 `out/prof/r53_diag/`）：

- 启动 open 阶段平均约 343 ms/项，其中 parse 约 275 ms、probe_insert 约 104 ms。这是所有项目共担的固定成本，短片段项目中占比显著。
- `liquid-brand-refraction` CPU 腿首帧 readback 约 23.5 s（SwiftShader 首次使用时编译 shader 并回读），后续约 0.7 s/帧。GPU 腿无此成本（4.96 s 全程）。
- `variables-launch` GPU 腿编码尾部 eofdrain 约 778 ms，为编码线程等待帧队列的尾部排空。
- `inspector-launch` GPU 腿 FPpat 光栅化约 715 ms/31 帧，为该类滤镜图案的主要光栅成本。

本轮只保留一行冗余调用删除；上述探测结论作为后续优化轮（启动成本、SwiftShader 首帧、编码尾部排空）的依据，不在本轮实施。

### 2.9 r56 诊断：1/64 量化 rect 系统实验（无代码改动，输出同 r52/r53）

本轮为诊断轮，未改动 core 或 engine（core 沿用 `f0093ce4`、engine 沿用 `cb485547`，无代码提交）。目标：验证"非媒体元素 rect 由 taffy 整数取整改为 Chrome LayoutUnit 的 1/64 精度可提升对齐"。全部受控变体回退，输出与 r52/r53 逐字节相同（目标段 MD5 一致），全量基准数据沿用 r52。

**基线与测量**（`out/prof/r56_diag/`）：HEAD `19a8baac` 渲染 variables-launch 段 639:669 CPU+GPU，MD5 与 r52 基线逐字节一致（cpu `fd6d2cf4…`、gpu `ab163c3c…`），测量路径无漂移。逐帧 MAE/PSNR 由 ffmpeg rawvideo + numpy 自算，SSIM 用 ffmpeg ssim 滤波。

**受控实验**（variables 639:669 段均值 vs HF MAE，CPU 腿）：基线（x/y/w 整数、h 1/64）2.237；A1 全量 1/64（x/y/w/h）2.690（+20.3%）；B x/y 整数、w/h 1/64 2.748（+22.9%，与 r54 复现一致）；C x/y 1/64、w 整数 2.540（+13.5%）。2×2 分解：仅改 w +0.512、仅改 x/y +0.303，四种组合中基线最优；三个变体 30 帧逐帧全部恶化（各变体逐帧 MAE 最小值高于基线逐帧最大值）。GPU 腿同向：基线 2.299、A1 2.752、B 2.818。

**像素边缘归因**：逐行测卡片左边缘亚像素位置（亮度 50% 交叉点）：HF ≈649.42–649.72，基线 ≈649.45–649.69（差 <0.05px，已对齐），A1 ≈648.67–648.90（左移约 0.8px）。即 OpenCat 整数网格已与 Chrome 像素边缘对齐；taffy unrounded 值对该元素带约 0.8px 的系统性偏移（远大于 f32 噪声），整数取整恰好抵消部分偏移，1/64 量化保留该偏移。1/64 方向在本场景被证伪。

**结论与残余**：rect 精度不是该段对齐杠杆；真实残余是 taffy 相对 Blink 的算法级系统性布局偏移（约 0.8px），对齐需改布局计算路径，非最小安全改动，按规则停下汇报。精度混用核查：taffy `round_layout` 只取整 location/size/border/padding、margin 不取整，故 inline_margins 无混用；padding_box 输入本就用 quantized 值；abs fix 的 child_layout 整数 border/padding 不在本段触发路径，未改动。

**计时与画质**：无代码改动，输出逐字节同 r52/r53，耗时与画质沿用 r52 数据，不重复测量。同段两次渲染 MD5 一致，确定性无回退。

### 2.10 r57 改动：启动固定成本优化——字体目录扫描缓存与视频探测流式化（r56 → r57）

本轮针对 r53 性能探测指出的启动固定成本（open 阶段为所有项目共担、短片段占比显著）做两项最小安全优化，core 与 engine 分开提交，输出与 r52 逐字节相同。

**改动一（core `5d8e7fc1`）：系统 fallback 字体目录扫描进程级缓存。** engine 在 HTML 解析阶段经 `extend_font_db_with_dirs` 扫描系统字体目录（`engine_font_fallback_dirs`，一次 `load_fonts_dir` 约 100 ms），core 在 prepare 阶段经 `extend_db_with_fallback_dirs` 对同一批目录再次扫描。core 新增进程级缓存（`OnceLock<Mutex<HashMap<Vec<String>, Vec<FaceInfo>>>>`，键为目录列表）：首扫结果缓存，二次命中后以 `push_face_info` 克隆注入，跳过重复目录扫描。两处目录同源（均 `engine_font_fallback_dirs()` 经 `to_string_lossy`），缓存键一致故命中。face 顺序保持 base/文档字体在前、fallback 目录字体在后追加，fontdb face ID 语义不变（fallback 总在 base 之后重新编号），故字体匹配结果不变。

**改动二（engine `8e46e471`）：视频内禀宽高探测流式化。** `probe_video_dims`（HTML 解析阶段）与 pipeline 视频元数据注入原为 `std::fs::read` 整文件读入后再 `MediaSource::from_memory(bytes.to_vec())` 探测（整文件读取 + 一次 Vec 拷贝）。新增 `probe_video_path`，经 `MediaSource::open(path)` 流式 seek 解析（nom-exif 跳过 mdat，不整文件读入），与 `probe_video` 复用同一 `parse_track_info` 路径。`EngineAssetHandle` 仅有 `cached_path` 字段，`local_path()` 与 `read_bytes()` 同指一个缓存文件，故流式与整文件读取字节同源、`VideoInfoMeta`（width/height/duration_micros）不变。远程 URL 视频仍走 `fetch_remote_bytes` + `from_memory`（不变）。

**验证（MD5）：** 24 项目 48 段（CPU+GPU 各 30 帧）输出与 r52 基线逐字节相同（48/48 MD5 一致），无画质变化，未触碰逐帧渲染与编码路径。

**计时（公平交错复测）：** 单段 1 帧探针（open 与段长无关），base（`opencat_r52.exe`）与 mod 逐次相邻渲染、各取 3 次中位数，消除暖缓存偏差（证据 `out/prof/r57_diag/interleave/`）。此前直接先后串行全量对比中 CPU 腿 open 偏高约 +89% 为暖缓存假象（mod 先跑、其 CPU 腿为各项目首渲冷缓存，base 后跑已暖）；交错相邻测量后 CPU 与 GPU 腿降幅一致，证实为测量顺序假象而非回退。24 项目 × CPU/GPU 合计：

| 阶段 | CPU base→mod | GPU base→mod | 合计 base→mod |
| --- | --- | --- | --- |
| open | 8316→7332 ms（-11.8%） | 8310→7321 ms（-11.9%） | 16626→14653 ms（-11.9%） |
| parse | 6353→6132 ms（-3.5%） | 6361→6116 ms（-3.9%） | 12714→12248 ms（-3.7%） |
| probe_insert | 1230→465 ms（-62.2%） | 1219→469 ms（-61.5%） | 2449→934 ms（-61.9%） |

折合单项：open 约 346→305 ms（-41 ms），其中 probe_insert 约 51→19.5 ms（字体重复扫描消除为主要来源）、parse 约 265→255 ms（视频流式探测）。CPU 与 GPU 腿降幅一致，印证改动与渲染模式无关。注：base probe_insert 为暖态稳态中位数（约 51 ms/项），低于 r53 单次探测的约 104 ms（含较冷字体扫描）；相对降幅以本轮一致口径为准。

**全量总耗时：** 帧渲染与编码逐字节不变且未改动，故全量总耗时降幅等于 open 降幅（约 41 ms/项）。对 r52 基线 24 项总耗时（CPU 97.74 s、GPU 55.10 s）：CPU 腿省约 0.98 s（-1.0%）、GPU 腿省约 0.99 s（-1.8%）、合计约 1.97 s（-1.3%）。本轮为启动固定成本优化，30 帧片段中 open 占比小，总耗时降幅有限；短片段与整片首帧启动收益更明显。

**残余与边界：** 字体缓存为进程级、键为目录列表；目录内容在单次渲染进程生命周期内不变，跨进程不共享。若两处 fallback 目录字符串不一致则缓存键不同、各自成条目（仍正确，仅不命中）。视频流式探测依赖 `local_path()` 恒返回缓存路径（现实现如此）；若未来 handle 支持远程直接探测需另接。woff2 解码已有磁盘缓存（`.oc-cache/fonts/`，基准已热），无额外可测收益，未改动。driver_eval（V8/GSAP）无明显冗余，未重构。

### 2.11 r58 改动：图像绘制采样统一自适应规则，缩小静态图对齐 Chrome 线性重采样（r57 → r58）

本轮只改 engine（`c52d9f72`）。目标是收敛 HF-heygen-stripe 段 565:595 的全屏背景条纹差异（r57 残余 CPU MAE 1.636 / GPU 1.683）。

**根因定位：** 背景 `assets/bg-stripe.png` 原生 2934x1650，经 GSAP `scale:1.04→1.14` 与 xPercent/yPercent 变换显示在 1920x1080 画布上（段内 device_scale≈0.996，整体缩小约 1.38）。受控实验（段 565:595 vs HF，CPU 腿）逐一排除：预缩放核（`static_image_scaled` 的 Mitchell/linear/catmull/nearest/mipmap）仅带来约 0.01 改善（1.636→1.627），mipmap 方向（Linear+MipmapMode::Linear）无效；相位相关无整数位移。真正杠杆在绘制采样：`DrawOp::ImageRect` 此前对 `Static`/`Generated` 图恒用 `SamplingOptions::default()`（Nearest），而 `VideoFrame`/`Encoded` 已用自适应规则（identity→Nearest、device_scale≤1→Linear、否则→Mitchell）。缩小显示的静态图因此以 Nearest 绘制，与 Chrome 的线性重采样产生条纹纹理差异。

**改动（engine `c52d9f72`）：** 统一 `DrawOp::ImageRect` 的采样选择为单一自适应规则（删除按图型的重复分支），使全部图型共用 identity→Nearest、scale≤1→Linear、否则→Mitchell。bg-stripe 的 device_scale≈0.996 落入 Linear 分支。

**逐帧/全量验证（段 vs HF）：** HF-heygen-stripe 565:595：CPU MAE 1.636→1.349、SSIM 0.9822→0.9892、PSNR 35.86→36.21；GPU MAE 1.683→1.413、SSIM 0.9821→0.9891、PSNR 35.74→36.08。heygen-03-message-sting：CPU MAE 1.059→0.932、GPU 1.100→0.972。heygen-01-ui-sting -0.001（噪声）。其余 21 项与 r52 逐字节相同（对 r52 MAE=0）、无回退。24 项全量平均 vs HF：CPU 2.769→2.751、GPU 2.745→2.727（含 liquid-brand-refraction）。同段两次渲染 MD5 一致，确定性无回退。

**计时（直接 Bash 串行，两次复测）：** 23 项 CPU 总耗时 97.38/96.98 s、GPU 53.84/52.71 s（r57/r52 基线 CPU 95.11、GPU 52.67）。GPU 与基线持平（+0.1%）；CPU 总增幅约 +2% 主要由 liquid-brand-refraction 首帧 SwiftShader 编译方差贡献（+2.09 s，该项输出逐字节不变），并被 variables/vfx/codex 等多项负偏移抵消，属单次测量噪声。改动仅把 Nearest 换为 Linear/自适应，无逐帧显著开销。

**否决的替代方案：** 预缩放核与 mipmap 方案（见上，改善约 0.01，不提交）；预缩放目标改为布局尺寸（模拟 Chrome 合成层光栅化）因影响全部图像、风险大且无受控收益，未采用。

### 2.12 r59 改动：font-variant-numeric tabular-nums 与 font-feature-settings 塑形特性支持（r58 → r59）

本轮只改 core（`4ed4c245`）。目标是收敛 heygen-01-ui-sting 段 147:177 大数字计数器 `#d-amt` 的数字宽度差异（r58 残余 CPU MAE 2.096 / GPU 2.137）。

**根因定位：** `#d-amt` 设 `font-variant-numeric: tabular-nums`（字体 HGDisplay=ABCSolarDisplay-Bold.woff2，62px，letter-spacing -2px），JS 每帧改 `#d-head`/`#d-tail` 的 innerText。OpenCat 未实现 tabular-nums：`font-variant-numeric`/`font-feature-settings` 在 lightningcss（alpha.72）属性表中无类型化变体，落到 `Property::Custom` 后被 `apply_custom_property` 的 fallback 分支丢弃，文本塑形也未传 OpenType feature，数字按比例宽度布局，`#d-head` 偏宽导致 `#d-tail` 横向错位。实测帧 0 数字 bbox：OC x=141..310（宽 169）vs HF 139..288（宽 149）；帧 2 同样偏宽。

**改动（core `4ed4c245`）：** `apply_custom_property` 新增 `font-variant-numeric`（识别 `tabular-nums`→tnum=1，其余关键字忽略）与 `font-feature-settings`（通用解析 `"tag" [on|off|<number>]` 列表、`normal`→空、CSS 全局关键字跳过）；`NodeStyle`/`ComputedTextStyle` 增加继承字段 `font_features`（含 fp_struct 维度、全量 Hash、Default、继承合并与 `shape_line_key`/`shape_text_key` 塑形缓存键，避免缓存串味）；`text_attrs` 把特性列表传入 cosmic-text `FontFeatures`，测量与绘制共用同一塑形路径。

**逐帧/全量验证（段 vs HF）：** heygen-01-ui-sting 147:177：CPU MAE 2.096→1.865、SSIM 0.9964→0.9980、PSNR 32.77→37.99；GPU MAE 2.137→1.909、SSIM 0.9961→0.9978、PSNR 32.61→37.46。数字 bbox 帧 0/2：r59 宽 149/148 vs HF 148/148（r58 为 169/163）。其余 23 项与 r58 逐字节相同（MD5 一致，如 spacex），无回退。24 项全量平均 vs HF：CPU 2.7512→2.7411、GPU 2.7274→2.7174。同段两次渲染 MD5 一致（确定性无回退）。

**计时（直接 Bash 串行）：** 24 项 CPU 总耗时 103.82 s、GPU 57.35 s（r58 基线 CPU 99.5、GPU 55.1）。增幅主要由 liquid-brand-refraction CPU 首帧 SwiftShader 编译方差贡献（+2.31 s，该项输出逐字节不变），其余为逐项噪声；本轮仅在 CSS 声明解析与塑形时遍历特性列表（空列表零开销），无逐帧显著成本。

**B（`filter: url(#vsmear)`）诊断与未采用：** `#d-tail` 的 `filter: url(#vsmear)` 引用内联 SVG `<filter><feGaussianBlur stdDeviation="0 2.1">`（纵向各向异性模糊）。lightningcss 将其解析为 `Filter::Url`，`filter_list_to_css_filter` 直接丢弃；解析器亦无 `<filter>` defs 收集逻辑。支持需：收集内联 SVG filter defs 建 id 注册表、把注册表传入 CSS 求值、`CssFilterOp` 扩展各向异性 sigma_x/sigma_y（渲染端 `ImageFilterSpec::Blur` 已支持各向异性）。该改动横切 DOM 解析→CSS 级联→样式，`CssFilterOp` 被 Hash/序列化广泛引用，全量回退风险不可控，且视觉收益仅为尾字纵向柔化，本轮不采用；r59 尾字仍无模糊（HF 有），为 heygen-01 的主要残余差异。

**遗留：** 部分帧（如帧 5）OpenCat `#d-amt` 文本内容与 HF 不一致（多出一个数字字符），为既有问题（r58 同样），与本轮字体特性改动无关，未处理。

### 2.13 r60 改动：gsap innerText 补间路由修复与内联 SVG filter 各向异性模糊（r59 → r60）

本轮只改 core（`678f2135`、`c14e91c6`）。收敛 heygen-01-ui-sting 段 147:177 的两处差异：帧 5 数字串多字符（r59 遗留）与 `#d-tail` 尾字缺纵向模糊（2.12 中诊断未采用，本轮实现）。

**A 根因（core `678f2135`）：** gsap CSSPlugin 以 `p in style` 选择补间路径；真实浏览器对 `innerText` 返回 false，走 `_addComplexStringPropTween`（无单位后缀逻辑）。OpenCat 的 style 代理 `has()` 恒真，且 `_checkPropPrefix` 还会探测 `WebkitInnerText` 变体，导致改走 CSS 路径：起始 token 前导零（"04" 等）被 `parseFloat` 后误判为单位后缀，并追加到结束串末尾，补间结束值被污染（"1,17"→"1,174"），帧 152 渲染出 "5,1416"（宽 176px vs HF 143px）。证据链：OC_TRACE_JS 的 `[tc-set]` 写入长度异常 → gsap 缓存副本插桩确认 `[ace2]` 入口正确而 `_renderComplexString` 的结束串已污染 → 对照浏览器 `in` 语义定位路由分叉。修复：`has()` 小写去厂商前缀后排除 `innerText`/`textContent`。修复后帧 152 数字串宽 144px = HF，tc-set 写入 108 次、无 WebkitInnerText 误路由。

**B 改动（core `c14e91c6`）：** extract 解析树后扫描 `svg` inline 标记，收集 `<filter id>` 内首个 `<feGaussianBlur stdDeviation>`（标签与属性大小写不敏感，支持单值与 `sx sy`）建 id→(sx, sy) 注册表；`EvalContext` 由 Copy 改 Clone 并携带注册表（无 defs 的项目注册表为 None，行为不变），`filter_list_to_css_filter` 将 `Filter::Url(#id)` 映射为各向异性 blur op；`CssFilterOp` 增加 `sy: Option<f32>`（构造、Hash、is_identity 同步），`css_filter_image_filter` 以 `sy` 作 sigma_y（渲染端 `ImageFilterSpec::Blur` 原生支持各向异性）。filter 区域百分比（x/y/width/height）未实现：溢出受 layer bounds 约束，本例纵向 sigma 2.1 的柔化落在 bounds 内，与 HF 目视一致。

**逐帧/全量验证（段 vs HF，本轮统一逐帧统计口径）：** heygen-01-ui-sting 147:177：CPU MAE 1.865→1.835、SSIM 0.9980→0.9982、PSNR 40.13→40.69；GPU MAE 1.909→1.879、SSIM 0.9978→0.9980、PSNR 39.47→40.01。帧 5（全局 152）CPU vs HF：MAE 2.070→1.406、PSNR 29.74→42.33、SSIM 0.9936→0.9974。其余 23 项与 r59 指标差 0.0（22 项输出逐字节一致；claude-paper-launch 无 HF 基线，与 r59 同口径排除）。24 项全量平均 vs HF：CPU 2.7411→2.7398、GPU 2.7174→2.7161。同段 CPU/GPU 各两次独立渲染 MD5 一致（确定性无回退）。

**计时（直接 Bash 串行）：** 24 项 CPU 总耗时 102.92 s、GPU 56.77 s（r59 103.82/57.35、r58 99.5/55.1、r52 97.74/55.1）。r59 的 CPU 抬升主要由 liquid-brand-refraction CPU 首帧 SwiftShader 编译方差贡献（r58 42.24 / r59 44.55 / r60 43.86 s），r60 其余逐项差在噪声内双向分布；本轮新增成本仅解析期一次 svg 标记扫描与每 filter 声明一次哈希查表，无逐帧开销。

**遗留：** 运行时 `el.style.filter = url(#id)` 与 `node_style.js` 中第二处 style 代理 `has()` 恒真未处理；`CssFilterOp` 回写 CSS 文本（`blur(px)`）丢失 sy；filter 区域百分比与多滤镜原语链式合成未实现。

### 2.14 r61 改动：fallback 字体目录元数据跨进程磁盘缓存与启动/首帧成本诊断（r60 → r61）

本轮只改 core（`ea2f896f`）。r57 的进程级缓存消除了同进程内重复扫描，但每个进程首次扫描系统字体目录仍付出固定成本。本轮把该缓存扩展到跨进程，并对 warm frame 脚本测量与首帧 draw 成本做诊断（只读，无代码改动）。

**改动（core `ea2f896f`）：** `push_font_dirs_cached` 进程缓存未命中时改走 `load_fallback_faces`。先镜像 fontdb `load_fonts_dir_impl` 的遍历语义（符号链接 `metadata`/`is_symlink`/`canonicalize` 去重、`ttf`/`ttc`/`otf`/`otc` 八种大小写变体精确匹配、子目录递归）逐目录收集字体文件的路径/大小/mtime 指纹；指纹与目录列表经确定性哈希（`std` `DefaultHasher`，SipHash 固定键，避免 `ahash` 跨进程随机化导致文件名漂移）得名 `~/.opencat/cache/fontdirs-<hash>.json`（`USERPROFILE`/`HOME` 回退 `temp_dir`，core 无 `dirs` 依赖）。读缓存并校验版本、目录列表、文件清单全等则命中，按 scan 原序以 `push_face_info` 语义重建 `FaceInfo`：`Source::File` 懒 mmap 不提前读字体字节，`families` 只存名称、重建赋 `Language::English_UnitedStates`（fontdb 与 cosmic-text 0.19 的匹配/塑形只用名称，已核对源码），index/post_script_name/style/weight/stretch/monospaced 原样保留。任何缺失、损坏、解析失败或指纹不匹配回退 `load_fonts_dir` 扫描并重建；重建经临时文件（pid 后缀）+ `rename` 原子写；含非 `Source::File` face 时不写缓存。复用既有 `serde_json`，无新 crate；只改 `text/mod.rs`，公共 API 语义不变。

**验证（MD5）：** 24 项目 48 段（CPU+GPU 各 30 帧）输出与 r60 基线逐字节相同（48/48 MD5 一致）；base（r60 二进制）同日同条件复跑亦 48/48 一致，对比链自洽。缓存失效测试三项均正确回退重建且渲染 MD5 不变：损坏缓存文件（回退扫描、重建为有效 156 文件/179 face）、篡改指纹（首条目 size+1，检出失配、重建恢复真实值）、重命名用户字体目录中一个字体文件（目录清单变化触发新缓存文件，恢复后原缓存直接命中）。

**计时（公平交错复测）：** 单段 1 帧探针（open 与段长无关），base（r60 二进制）与 mod 逐次相邻渲染、各取 3 次中位数，消除暖缓存偏差（证据 `out/prof/r61_diag/interleave/`）。24 项目 × CPU/GPU 合计：

| 阶段 | CPU base→mod | GPU base→mod | 合计 base→mod |
| --- | --- | --- | --- |
| open | 7690→7317 ms（-4.9%） | 7726→7365 ms（-4.7%） | 15416→14682 ms（-4.8%） |
| parse | 6407→6068 ms（-5.3%） | 6481→6124 ms（-5.5%） | 12888→12192 ms（-5.4%） |
| probe_insert | 483→484 ms（+0.2%） | 477→488 ms（+2.3%） | 960→972 ms（噪声） |

折合单项：open 约 321→306 ms（-15 ms），收益全部来自 parse 阶段（HTML 解析期 `extend_font_db_with_dirs` 首次扫描命中磁盘缓存）。首次无缓存（扫描+写）与二次命中对比：heygen-01 parse 143→119 ms、open 总 460→414 ms；variables-launch parse 230（冷）→201/212 ms（热），base 为 217-229 ms。注：r57 后单次 `load_fonts_dir` 实测约 25-35 ms（此前 100 ms 为 r53 冷态口径，r57 已消除重复扫描），磁盘缓存每进程省约 14-16 ms parse。

**全量总耗时（直接 Bash 串行单次）：** mod CPU 104.73 s、GPU 56.76 s；base（r60 二进制）同日复测 CPU 102.07 s、GPU 60.35 s；r60 历史 CPU 102.92 s、GPU 56.77 s。差异由单次噪声主导：liquid-brand-refraction CPU 首帧 SwiftShader 编译方差（mod 45.41 / base 同日 43.70 / r60 43.86 s，该项输出逐字节不变）与 vfx-heygen-combined GPU base 单次离群 6.07 s（mod 4.27 s 正常）。约 15 ms/项的启动收益小于全量单次 wall 噪声（逐项 ±0.2-1.8 s），全量计时不可分辨；liquid 首帧方差仍是 CPU 腿总耗时主因。

**任务 B 诊断（无代码改动）：**

- warm frame 脚本测量（meas≈175-205 ms × 108 次）：全部发生在 warm frame（S-1，`render/mod.rs` 渲染 `range.start-1` 并丢弃输出，用于初始化）。variables-launch 段 639 CPU 腿 f638（warm）js=284.7、probe=284.7、meas=191.0x108，GPU 腿 meas=204.5x108；稳态帧 f639 meas=0.0x0。根因：scene-04 driver 首 tick 的 1988 次 style 写（稳态帧 70 次）与 108 次几何读交错，每次 style 写 bump `text_writes` 使 `box_for` scope 缓存失效、读时重测——语义等价浏览器 reflow，非重复计算。既有复用层（CROSS 跨帧复用 + `diff_mutations`、`layout_fp_cache`、paint-only 快速路径）已生效，稳态帧 meas=0；一次性成本约占该项 6.4 s wall 的 3%。未发现低风险且不改像素的优化（放宽缓存键有 stale box 风险），记录不改。
- 首帧 draw：GPU 腿 variables f638（warm）draw=384.9 ms、readback=34.1 ms，f639 draw=12.3 ms——首帧 draw 为 ANGLE/Vulkan 初始化、shader 编译与纹理上传的固有成本；CPU 腿首帧 draw 数百 ms（r57 探测 211-967 ms，Skia CPU 全分辨率首帧光栅化）；liquid CPU 腿首帧 SwiftShader readback 约 23.5 s 已在 r53 记录在案。warm frame 机制已将初始化成本移出段帧；r55 已否决异步 readback 方案。记录不改。

**残余与边界：** 指纹按路径排序，与 `read_dir` 枚举顺序无关；目录列表顺序不同则缓存文件名不同（各自成条目，仍正确）。非 UTF-8 路径经 `to_string_lossy`，极端情况下不同路径可映射同一字符串，失配时回退扫描、像素不变。字体文件内容变而大小/mtime 不变检测不到（与构建系统指纹同取舍）。缓存文件约 32 KB（156 文件/179 face）。

### 2.15 r62 诊断：inspector-launch halftone 点阵对齐变体实验（无代码改动，负结果）

本轮只跑受控实验，不改代码。目标对象：inspector-launch 段 660:690 的 halftone 点阵差异。该 canvas backing 1600x1220、CSS 4320x3300，`drawHalftone` 每帧约 7 万个全圆 arc（每点 rgba 颜色/alpha 各异），context2d 把全圆 arc 批为 `FillOvalBatch`，canvas_lower 降为 FillPattern tile + Linear 采样放大合成。帧 15 窗口外（无 UI 窗口遮挡的 halftone 区域）基线：CPU-HF MAE 2.027、GPU-HF 2.190、CPU-GPU 1.920；整段 vs HF：CPU MAE 2.119/PSNR 37.937/SSIM 0.97943，GPU 2.175/37.701/0.97841。基线 A 复跑输出与 r61 逐字节相同。

**变体与结果（每个变体单独构建，渲染 inspector CPU+GPU 660:690，与 HF 基线对比；窗口外 MAE 取帧 15）：**

| 变体 | FillOvalBatch 光栅化 | CPU 帧15 窗口外 | GPU 帧15 窗口外 | 判定 |
| --- | --- | ---: | ---: | --- |
| A 基线 | CPU draw_oval；GPU 且 rx≤1.75 走 4 段三次贝塞尔 draw_path | 2.027 | 2.190 | 现状 |
| B | CPU+GPU 统一 4 段三次贝塞尔 draw_path | 2.231 | 2.190（与 A 逐字节同） | CPU 回退，否决 |
| C | CPU+GPU 统一 Skia `Path::add_oval` + draw_path | 2.027（与 A 逐字节同） | 2.778 | GPU 回退，否决 |
| E | CPU+GPU 统一 draw_oval（回退 c8179646） | 2.027（与 A 逐字节同） | 2.778（与 C 逐字节同） | GPU 回退，否决 |
| C2 | 仅 GPU 去 ≤1.75 阈值（全尺寸贝塞尔） | 同 A | 同 A（B 的 GPU 输出与 A 逐字节同，证明本段无 rx>1.75 的点） | 本段无变化，否决 |
| D | batchColor alpha 取整改截断（context2d.js 与 omp/protocol.rs 两份同步） | 2.016 | 2.186 | 噪声级，否决 |

D 的整段指标：CPU MAE 2.119→2.110、PSNR 37.937→37.952；GPU MAE 2.175→2.176、PSNR 37.701→37.694、SSIM 0.97841→0.97837。改善与回退同在 ±0.015 量级，不满足"明确改善"门槛。

**发现一：CPU 与 GPU 的路径优劣次序相反。** CPU 上 draw_oval 优于贝塞尔（2.027 vs 2.231）；GPU 上贝塞尔优于 draw_oval（2.190 vs 2.778）。GPU 的 draw_oval 对小椭圆覆盖不足（c8179646 引入贝塞尔分支的动机），GPU 贝塞尔补偿了该损失；CPU 的 draw_oval 更接近 HF。现有按腿分裂（CPU draw_oval、GPU 小椭圆贝塞尔）已是路径变体中两腿各自的最优组合，向任一方向统一都会使一腿回退。另测得 Skia 内部表示关系：CPU 上 `add_oval` 路径与 `draw_oval` 输出逐字节相同，GPU 上二者亦逐字节相同。

**发现二：窗口外残差约 2 MAE 非椭圆路径选择主因。** 符号分解：帧 15 窗口外 CPU-HF 带 +0.69/+0.93/+0.67（RGB）系统性亮度偏置，GPU-HF +0.28/+0.48/+0.31；窗口内（无 halftone）区域 CPU 偏置 −0.60/+0.65/−0.17、GPU −1.58/−0.32/−1.20，且窗口内 CPU-GPU 亦差 1.4-1.6 MAE。残差为点覆盖/形状表示差异（Chrome 的 arc 路径表示）、放大采样与全局滤镜等多因素复合，本轮变体中无单一最小改动能收敛。

**发现三：颜色解析逻辑存在两份副本。** halftone 点所在 `@omp parallel for` 循环走 omp/protocol.rs 内嵌 worker 脚本的 `__ocBatchColor` 副本；只改 context2d.js 的 batchColor 时 inspector 输出逐字节不变（首次 D 实验因此无效）。任何取整/解析改动必须两处同步，本轮记录该重复点，不改。

**回退验证：** 全部实验改动恢复后，24 项目 × 48 段全量复跑与 r61 逐字节相同（48/48 MD5 一致，`out/prof/r62_verify/`）。本轮不提交代码改动，保留 r61 基线；halftone 残差归因留待后续轮次引入 Chrome arc 表示与放大采样受控实验后再评估。实验证据（指标脚本、各变体 mp4、帧 15 点阵放大裁剪）位于 `out/prof/r62_diag/`。

### 2.16 r63 诊断：liquid-brand-refraction CPU 腿首帧 23 s（SwiftShader 编译）与 ANGLE blob cache 实验（无代码改动，负结果）

本轮未改动代码（HEAD `df99e013`，core `ea2f896f`）。目标：消除 `liquid-brand-refraction` CPU 腿首帧 readback 约 23.5 s 的固定成本（r53 探测记录；该段 CPU 全程约 40 s，为 24 项 CPU 总耗时的最大单项，GPU 腿仅约 4.9 s）。

**复现（`out/prof/r63_diag/`）：** HEAD 构建渲染段 75:105（`OC_GPU_PIPELINE=0 OC_ANGLE_SWIFTSHADER=1`），wall=43759 ms，首帧 readback=23516 ms，后续约 750-800 ms/帧；mp4 MD5=`2ce12d470ff6a57f78585c586f581299`，与 r61/r62 基线一致。

**API 调查：** `libEGL.dll` 导出 `eglSetBlobCacheFuncsANDROID`，ANGLE 前端 `MemoryProgramCache` 在链接后 serialize→压缩→`BlobCache::put`、链接前 `getProgram`→get 回调→`loadBinary`，键含 shader 源哈希、ANGLE 版本与 GL_RENDERER，跨进程确定。但 SwiftShader `VkPipelineCache::getData` 只返回 initialData+header，内存 `spirvShaders` 缓存不序列化；23 s 主体在 SwiftShader 内部 `optimizeSpirv`（spirv-opt）与 Reactor JIT，`VK_KHR_pipeline_binary` 在该 `vk_swiftshader.dll` 无支持。受支持 API 只覆盖 ANGLE 翻译层，收益低于噪声。

**受控实验（实现后已回滚）：** 动态解析 `eglSetBlobCacheFuncsANDROID` 注册持久化 blob cache（`~/.opencat/cache/angle-blob-<device>-<dllstamp>.bin`，OCAB v1、tmp+rename、64 MB 上限）。暖运行探针证实命中：加载 29 条、66 次 get 命中、0 miss、0 set。交错测量（base/mod 各 3 次中位数）：wall base 43784 → mod 43245 ms，首帧 readback 23361.6 → 23029.5 ms（-332 ms，-1.4%），小于 base 自身散布（±500-900 ms）；mod 3 次 MD5 与基线一致。无明确收益，按规则回滚，工作树与 HEAD 一致。

**附带发现：** 本次 6 次基线/实验渲染中 `il_base_2` 出现一次 MP4 MD5 偏差（`08f05cec…`，其余 5 次 `2ce12d47…`），逐帧 PSNR≈62 dB，差异仅在文字/图形边缘，属既有罕见非确定性（base 无缓存代码），未处理。

**回滚验证：** 回滚后 liquid CPU MD5 与 r61 基线一致；inspector-launch、variables-launch 的 CPU/GPU 输出 MD5 与 r62_verify 全等。证据位于 `out/prof/r63_diag/`。遗留方向：支持 pipeline binary/JIT 缓存的 SwiftShader 构建，或接受现状；不属最小安全改动。

### 2.17 r64 改动：运行时 style.filter url(#id)、CssFilterOp url_ref 与全部 style 代理 has() 对齐（r63 → r64）

本轮只改 core（`76c77527`、`f2daff8f`），补齐 r60 SVG filter 支持遗留并统一 style 代理 `in` 语义；24 项输出与 r61 一致（liquid CPU 既有偶发非确定性另记，见下）。

**A 运行时 `style.filter = url(#id)`（`76c77527`）：** `CssEngine::svg_filters()` 暴露解析期注册表；`resolve` 经 `ScriptHost::set_svg_filters` 传入 `ScriptRealm`，`apply_frame_ctx` 推入 `MutationStore/StyleStore`；`StyleStore` 的 `css_filter_from_value` 与 `style.rs` 的 `parse_css_filter_string` 接受注册表，新增共享 `blur_op_from_filter_url`（CSS 内联与运行时同一路径，支持 `stdDeviation` 各向异性）。受控页 `out/prof/r64_diag/html/combined.html` 帧 5：CSS 内联 `url(#aniso)` 与 JS 运行时 `el.style.filter` 像素 MAD=0.000，两者对锐利参考 MAD=25.864（模糊生效且一致）。

**B 全部 style 代理 `has()`（`f2daff8f`）：** `node_style.js` 新增单源 `styleHas(prop)`（小写、去厂商前缀后排除 `innerText`/`textContent`）并导出 `__ocStyleHas`；`node_style.js`、`tree_api.js`（detachedStyle、styleProxy）、`dom_api.js`（rootStyle）四处代理统一调用。受控矩阵覆盖 9 属性 × 4 代理：新二进制全通过，旧 HEAD 在 4 个否定属性上返回 true；liquid 等 24 项无代码路径经 `has()`，回归不变。

**C `CssFilterOp` 回写：** 新增 `url_ref: Option<String>`（Hash 同步，移除 Copy，`is_identity` 改 `&self`）；`to_css_string` 对带 `url_ref` 的 op 输出 `url(#id)`，roundtrip 保留定义中的 `sy`；渲染端 `css_filter_image_filter` 忽略 `url_ref`，像素不变。

**D filter 区域百分比与多原语链：** 诊断确认渲染端已支持 `ImageFilterSpec::Chain`/`FilterChainSpec`/`source_crop` 与完整 SVG 原语，SVG 元素路径走 usvg 完整链；瓶颈在 CSS filter 提取侧只捕获单个 feGaussianBlur。完整实现需完整 SVG 解析入 core 表征与 bbox 坐标空间 plumbing，属大重构，按规则不做。heygen-01 单原语 sigma 2.1 在当前 layer bounds 内已匹配，无收益。

**回归验证（`out/prof/r64_diag/`）：** 24 项 CPU/GPU 30 帧段对比 r61 base：GPU 24/24 逐字节一致；CPU 23/24 一致，唯一差异为 liquid-brand-refraction（批跑 MD5 `3f5aa85c…` vs base `2ce12d47…`），定向重跑新二进制 3/3、旧二进制 2/2 均复现 base MD5，属运行级既有非确定性（r63 已见 1/6，同签名全帧细微差异约 62 dB），非本轮代码所致。heygen-01-ui-sting 段 147:177 两腿 base vs new 原始像素 MAE=0.0000（无变化）。

**遗留：** liquid-brand-refraction CPU 偶发非确定性（同一二进制不同 MD5，待查）；CSS filter 区域/多原语链（见 D）；r60 遗留项已全部收敛。

### 2.18 r65 诊断：liquid-brand-refraction CPU 腿偶发非确定性（无代码改动，外部库）

本轮无代码改动，工作树与 HEAD `167eee50` 一致。目标：定位 r63（1/6）与 r64（批跑 1/24）观测到的 liquid CPU 段 75:105 MP4 MD5 偶发偏差。

**复现率：** 定向连续 10 次运行 MD5 全部为基线 `2ce12d47…`（0/10 复现）；偏差只在批跑/交错场景出现。历史 3 个样本（基线、r63 偏差、r64 偏差）两两互差，差异局限在 WebGL 液滴带并随液滴轨迹扩展，MAD 0.0065-0.055、max 61；每次运行落在不同变体，非离散双态。

**隔离结论（`out/prof/r65_diag/`）：**
- 编码器排除：基线帧解回 rawvideo 后以 libx264 crf=18 preset=fast threads=4 重编码两次，输出逐字节相同；帧序由 `recv_px` 强校验，编码选项固定。
- 命令流排除：两次运行 GPU 流 dump 各 93,735,316 字节，除头部 8 字节 `GeneratedImageId`（跨进程不同，与像素无关）外逐字节相同；GL 调用序与 8 路视频纹理字节跨运行确定。
- 代码审查排除其余路径：项目 JS 无随机源、帧序强制、预取池跨质量解出同一帧、lane 目标独立。
- 腿别：仅 CPU 腿（ANGLE Vulkan/SwiftShader Subzero）；GPU 腿历轮 24/24 稳定。

**结论：** 录制与编码确定，像素差异局限于 SwiftShader 渲染内容，方差位于 ANGLE/SwiftShader 执行或 readback 一侧，属外部库路径；SwiftShader 无受支持的确定性开关。按规则不硬改，无代码改动。遗留：批跑场景带 dump 复现确认；若坐实 SwiftShader，评估替换 `vk_swiftshader.dll` 或文档化为已知外部库非确定性。

### 2.19 r66 诊断：CPU 腿高耗时项目热点 profiling（无代码改动，负结果）

本轮无代码改动，工作树与 HEAD `a3026117` 一致。目标：在不改像素的约束下，为 liquid 外 CPU 腿耗时最高的项目寻找可安全优化的热路径。

**热路径定位（`out/prof/r66_diag/prof_base/`）：**

| 项目 | CPU 腿 | GPU 腿 | CPU 慢 | 主要耗时 |
| --- | ---: | ---: | ---: | --- |
| variables-launch | 4603 ms | 3298 ms | 39.6% | 视频解码（draw 10.4 s vs raster-ops 2.6 s；90 帧/9 资产，4 prefetch worker，reopens=0） |
| vfx-heygen-combined | 5763 ms | 4318 ms | 33.5% | CPU 腿 GPU 流模拟 gpush 1646 ms；warmup js 2564 ms；open parse 916 ms；blur 1071 ms/11 |
| inspector-launch | 4823 ms | 4606 ms | 4.7% | FillPattern image 5480 ms/30 帧、restore 层合成 2678 ms/4877 次、raster-ops 8800 ms/4 lane |
| codex-five-hour-limit-replica | 3758 ms | 3616 ms | 3.9% | restore 1127 ms/2941 次、prim 397 ms/120 次、单 lane（4K） |

**实测排除的候选：** raster 并行 inspector 6 worker 4943 ms（基准 4823，回退）；codex 4 worker wall 无变化；variables 媒体缓存 64/解码 lane 4/budget 12 4876 ms（基准 4603，回退）；prefetch 8 线程 5041 ms（回退）。增加缓存/线程无收益，CPU 腿 ~13-16 线程并发已接近饱和。

**结论：** inspector 半调 canvas 动画驱动 FillPattern 每帧必重放（CPU Skia vs GPU SwiftShader 差异非冗余）；variables 解码为必要媒体工作；vfx GPU 流模拟为 CPU 腿特有路径，优化需重构；raster 并行度与 `CpuRenderTarget::execute` 缓冲复用已最优（无冗余拷贝）。按规则不硬改，无代码改动。进一步方向属架构改进（CPU 腿复用 Vulkan 栅格化后端、重构 GPU 流执行、解码算法优化），需独立评估。

### 2.20 r67 改动：运行时共享助手合并精确重复代码（r66 → r67）

本轮只改 core（`80b19acc`），范围限定 `script/runtime/` 10 个 JS 文件。目标：规则 7 代码量收缩（多则删之），只做语义完全等价的重复代码合并。实测 `git diff --numstat` +356/−557，**净减 201 行**（目标 250 行未达，剩余候选经核实不可等价合并，如实报告）。

**单一来源 `globalThis.__ocShared`（shared_api.js，+150 行）：** `makeEncoder(table,label)` 合并 webgl/webgpu 逐字重复的 Encoder 与 done() 漂移检查（label 区分 `gl stream`/`wgpu stream`；webgl 不用的 u64、webgpu 不用的 u16 为超集且两路径均不调用）；`utf8`/`typedBytes`/`internBytes` 合并 webgl/webgpu/asset 副本；`plainStyle` 合并 dom rootStyle 与 tree detachedStyle；`siblingAfter`/`siblingBefore` 合并 tree/dom SVG getter；`pngDataUrl` 合并 dom toDataURL 与 html_std attachCanvasExportFace 尾部。

**`node_style.js` 导出（+56/−54）：** `__ocStyleKey`、`__ocStyleMethodAccessor`、`__ocApplyCssText`、`__ocRect4`、`__ocAssertVisualTarget` 供 tree/dom/canvas 复用；内部 box/wrapperBox/rectOf 改 `rect4`，textContent/innerText/innerHTML setter 合并为 `setTextValue`。

**其余等价合并：** `context2d` 两份 addColorStop 合 `makeAddColorStop`、flushPath/beginPath 待处理块合 `flushPendingPath`；`canvas_api` setColorComponents 改用既有 `CanvasKit.Color4f`（≡ clamp 数组）、transform 的 addRect/addRRect 孪生分支合单分支；`webgpu_api` resolveSize 提升复用；`html_std_api` document defineProperty 改既有 `defineMutable`；asset bytesOf 改 typedBytes。

**跳过的相似项：** dom shimWindow querySelector（引用未定义 node 的既有 ReferenceError 行为不可改）、webgl/webgpu resolveSize（sizeFace 步骤不同）、node_style 两处代理陷阱、dom/tree insertBefore/fillInnerHtml、context2d/html_std clipped 块、canvas 各 draw/stroke 前言、html_std RO/IO 观察器骨架（合并需重排控制流）、zeroRect 键序、utf8Decode/TextDecoder 等语义不同项。

**验证（`out/prof/r67_diag/`）：** 构建成功；24 项 CPU+GPU 30 帧段 48/48 MD5 与 r64 基线逐字节一致（liquid CPU 首跑即一致，未触发 r65 已知非确定性）。受控验证：style has() 网格图与 r64 字节相同、node 线束 4 阶段 OK；context2d batchColor 32 个输入（hex 3/4/6/8、rgba 边界/越界/alpha/非法/null 等）结果与原实现逐一相同；gl/wgpu Encoder 链式写入 38 项 done() 字节与漂移错误消息 old/new 完全一致；综合线束 22 阶段（plainStyle、siblings、attrQueryMembers、rect4、setTextValue、cssText、pngDataUrl、addColorStop、flushPath、setColorComponents、transform、resolveSize、defineMutable、intern 错误等）全部 ALL-OK。

### 2.21 r68 诊断：pr-to-video-launch 段 435:465 低 SSIM 定位（无代码改动，负结果）

本轮无代码改动，工作树与 HEAD `dcf8af1b` 一致。目标：定位 `pr-to-video-launch` MAE 1.318 但 SSIM 0.9750（CPU）/0.9746（GPU）的局部结构差异。

**基线复现：** CPU vs HF-normal MAE 1.318 / SSIM 0.975016；GPU 1.427 / 0.974618；SWGL 参考 CPU 1.707 / 0.975189。逐帧 MAE 1.07-1.66 缓升，最大像素差约 200（高对比局部结构）。块级（60px）热点：cmd 气泡文本区 x1020-1695 y480-540（MAE 17-28）、chips 行 x240-480 y700-760（22-28）、think/l0 文本行。像素剖面：chips 行 OC 比 HF 高 12px，inputbar 上移 3px，cmd 文本下移 6px；字形墨迹尺寸与水平起点一致。

**静态探针隔离：** 复刻 composer+feed 去时间线的 `probe.html` 在 Chrome headless 同页对照复现全部差异（排除时间线、空白文本节点、cqw/cqh、字体回退尺寸、窗口几何候选）。

**根因分类：**
1. 占位符可见性（贡献 0.021）：OC 显示 "Reply to Claude…"，HF 不显示。use-skill 时间线在绝对 14.3s（段首 14.5s 前）回调置可见，OC 段首反向预卷（html.rs，suppressEvents=false）回放跨过该回调；HF 逐帧 seek 不跨越。改预卷语义会回退 inspector-launch 修复。
2. composer 盒高度差约 12px（贡献 0.146+0.318）：`.chips` flex 容器比 items 高，整体 composer 上移；静态探针复现，指向布局引擎 flex 交叉尺寸计算。
3. feed 栈垂直盒差（贡献 0.396+0.060）：cmd 下移 6px 源于 think 行高差，✳/⏺ 回退字形行盒度量与 Chrome 不同（墨迹 OC 29 行 vs CH 20 行）。
4. 窗口边缘/圆角 AA：已知亚像素光栅化差异。

SSIM 低因 1-3 类造成文本/细线双影边缘。按规则无最小安全改动、不改代码；后续候选方向：flex 容器交叉尺寸计算（影响多项目）、行盒/回退字形度量、预卷回调副作用权衡。静态夹具 `out/prof/r68_diag/probe.html` 留作回归。

### 2.22 r69 改动：flex/grid 子项 blockify 修正 inline-level flex item 锚定（r68 → r69）

本轮只改 core（`resolve.rs` resolve_div，+14 行）。目标：修复 r68 根因 2（pr-to-video-launch `.chips` flex 容器与 item 盒高差 12px）。

**根因：** taffy flex 行交叉尺寸本身正确（容器高=item 高=42px）。span 等 inline-level 元素作为 flex/grid item 时 OC 未做 CSS blockify，`style.layout.inline_level=true` 使 display/build 走 `inline_bg` 路径；`render/text.rs` 的 `inline_background_box` 以文本基线减 ascent 减 pad_top 锚定背景盒，`pad_y=0` 使字形忽略 padding-top。盒在 710-752，背景与字形锚在基线上，整体上移约一个 pad_top（8.8px），与 Chrome 观测偏移 12px 一致。变体对照确认触发条件：inline-level + 垂直 padding + flex/grid 父；span 改 div、去垂直 padding 均对齐，align-items/line-height 无效。

**改动：** `resolve_div` 在子节点处理阶段，当父 `css_layout.display` 为 Flex 或 Grid 时，对每个子节点置 `inline_level=false`（blockify），与 CSS 规范一致；不写注释/测试，不改 engine，不加 crate。

**夹具验收（`out/prof/r69_diag/`）：** probe.html 修复后 chip 顶 709-710 = 容器顶 710，与 Chrome（712-713）对齐（base 为 701-702）；chips 带对 Chrome MAE 3.03→2.08，metarow 3.20→3.02，其余带不变。残差 3px 属 r68 根因 3/4（行盒/AA）。

**目标段 435:465 vs HF-normal：** CPU MAE 1.3184→1.2451（-0.0733）、SSIM 0.975016→0.976334、PSNR 31.598→32.030；GPU MAE 1.4274→1.3472（-0.0802）、SSIM 0.974618→0.975956、PSNR 31.444→31.867。新二进制 CPU/GPU 各连续两次 MD5 一致。

**48 段全量回归：** 24 项 CPU/GPU 与 base 对比：CPU 23/24、GPU 23/24 逐字节一致，唯一变化项 pr-to-video-launch（预期改善）。全量平均 MAE CPU 2.7398→2.7366、GPU 2.7161→2.7126，无项目回退；liquid CPU 本轮未触发已知非确定性。逐项目表见 `out/prof/r69_diag/regression_table.txt`。

**遗留：** blockify 影响所有 flex/grid 中 inline-level 子项背景/字形锚定，24 项中 23 项逐字节不变证明现网无此类依赖，新页面向 Chrome 对齐；r68 根因 1（占位符预卷回调）、3（回退字形行盒）、4（窗口 AA）未动。

### 2.23 r70 改动：非 emoji 文本塑形过滤 Emoji 字体面，符号回退单色字体度量（r69 → r70）

本轮只改 core（`text/mod.rs`，`shape_font_db` +24/−2）。目标：修复 r68 根因 3 中 `pr-to-video-launch` feed 的 think/l0 行盒与符号字形度量差。

**根因：** feed 中 text-default 符号 U+2733（✳）、U+23FA（⏺）无 FE0F，cosmic-text "other" 回退阶段排序偏好 Emoji 字体面，OC 命中 color emoji 字体（Chromium 用单色符号字体度量）。夹具量测（`out/prof/r70_diag/`）：Chrome `.think` 行盒 42.0px vs OC 基线 35px（栈短约 7px）；cmd/urow 墨迹 OC 下移 5-6px；符号行墨迹 OC 29 行 vs Chrome 20 行。用例排除了 line-height normal 度量/stride 分配/padding 累计。

**改动：** `shape_font_db(db, emoji_first)` 在非 emoji-preferred 文本时克隆 db 并删除 post_script_name 或 family 名含 "Emoji" 的字体面；`with_shape_font_system` 两处 `db.clone()` 改调用它。`text_prefers_emoji` 为真的文本（含 emoji presentation 字符或 VS16）保留 emoji 字体。不改 engine、不加 crate。

**候选与门槛：** v4（db 过滤 + SANS_FIRST 加 Segoe UI Symbol）目标段 CPU 1.0870/GPU 1.1935、夹具 urow 对齐，但 claude-design-send MAE 1.3597→1.8177（+0.458，回退）被拒。基线拉丁回退赢家已与 Chrome 一致（墨迹 540 = Chrome），列表机制无法区分拉丁与符号，按字符切换回退 db 属文本布局重构，超出边界。收敛到 v8（仅 db 过滤），夹具 urow 仍偏约 6px 属遗留。

**目标段 435:465 vs HF-normal：** CPU MAE 1.2451→1.2272（-0.0179）、SSIM 0.976334→0.976947；GPU MAE 1.3472→1.3275（-0.0197）、SSIM 0.975956→0.976520。新二进制目标段三次 CPU / 两次 GPU MD5 一致。

**48 段全量回归：** 24 项 CPU+GPU 与 r69 对比，仅 2 项变化：pr-to-video-launch（改善如上）、HF-heygen-stripe CPU 1.3488→1.3457 / GPU 1.4129→1.4098。claude-design-send 渲染字节相同。平均 MAE CPU -0.0009、GPU -0.0010，最大项目回退 0.0000。表见 `out/prof/r70_diag/metrics_all_v8.txt`。

**遗留与风险：** U+2733/U+23FA 仍不取 Segoe UI Symbol 度量（夹具 urow 偏约 6px），安全修复需按字符切换回退 db 或 cosmic-text 族匹配容忍 weight 差（外部 crate）；`shape_font_db` 剔除 Emoji 面会影响显式指定 Emoji 字体渲染 text-presentation 字符的页面（24 项未观测，纯 emoji 文本由 `text_prefers_emoji` 保留 color emoji）；msgothic 剔除测过对 48 段零影响，未纳入以保持最小 diff。

### 2.24 r71 改动：符号门控 fallback 追加 Segoe UI Symbol（r70 → r71）

本轮只改 core（`text/mod.rs`，+71/−22，唯一改动文件）。目标：补齐 r70 遗留，让 pr-to-video-launch feed 的 text-default 符号 U+2733（✳）命中 Chrome 的 Segoe UI Symbol 单色度量，同时避免 v4 的 claude-design-send 拉丁回退。

**根因（cosmic-text 0.19.0 + fontdb 0.23.0 源码）：** 回退阶段顺序为 DEF_FAM → SCRIPT → COMMON → OTHER。claude-design-send 的 `.vwsub` 为 `RefSans` w400，而 RefSans 面为静态 w500，DEF_FAM 要求 variable weight 匹配，失败；COMMON 十项家族均无 w400 面；最后 OTHER 取首选匹配 RefSans（fontdb 权重规则让 w400 请求命中家族内 w500 面），墨迹宽 540 与 Chrome 一致。把 RefSans 放入 SANS_FIRST 无效（COMMON 有 weight 过滤）；而 Segoe UI Symbol w400 面在 COMMON 必命中，会抢走拉丁行。r71 候选 v9（SANS_FIRST 加 Noto Sans SC + Symbol）使 claude-design-send 回退 +0.945 MAE（行宽 541→561px），否决。

**改动：** 新增两个符号块门控 `SYMBOL_FALLBACK_RANGES`（U+2300–U+23FF、U+2700–U+27BF）：文本含块内字符且不含 emoji-presentation 时，`common_fallback` 的 sans 非 emoji 路径改用 `SANS_FIRST_SYMBOL`（原十项末尾追加 `Segoe UI Symbol`）；其余文本保持原列表。`ShapingFallback` 增加 `symbol_fallback` 字段，FontSystem 缓存键加一维，四个调用点（measure_text、measure_line、rasterize_glyphs、measure_script_text_width）传入 `text_needs_symbol_fallback(text)`。不改 engine、不加依赖、不改外部 crate、不写测试/注释。

**目标段 435:465 vs HF-normal：** CPU MAE 1.2272→1.0867（-0.1405）、SSIM 0.976947→0.979091、PSNR 32.017→33.467；GPU MAE 1.3275→1.1858（-0.1417）、SSIM 0.976520→0.978671、PSNR 31.860→33.275。CPU/GPU 各两次渲染 MD5 一致。

**48 段全量回归：** 46 段 MD5 与 base 逐字节一致（含 claude-design-send CPU/GPU、liquid-brand-refraction CPU/GPU）；仅 pr-to-video-launch 两段变化且为改善。23 个有参考项目平均 MAE CPU 2.7357→2.7296、GPU 2.7116→2.7055，最大项目回退 0。逐项目表见 `out/prof/r71_diag/full48_compare.txt`。

**遗留：** 门控仅覆盖两个符号块，箭头/几何形状等未启用；按整段文本门控，含符号文本中若某运行 DEF_FAM 失败且含拉丁，拉丁可能被 Symbol 接管（48 段未出现）；MONO/SERIF 路径未加 Symbol 回退。

### 2.25 r72 诊断：variables-launch 段 639:669 低 SSIM 定位（无代码改动，负结果）

本轮无代码改动，工作树与 HEAD `dcd3acf9` 一致。目标：定位 variables-launch 对 HF-normal 的残差（CPU MAE 2.2367 / SSIM 0.974252 / PSNR 37.30；GPU 2.2991 / 0.974191 / 37.29），并评估最小安全修复。

**基线复核：** CPU MD5 `fd6d2cf4…`、GPU `ab163c3c…`，与记录一致；复渲染 MD5 相同。逐帧 MAE 平坦 2.17-2.31，无瞬态尖峰。

**热点定位：** 60px 块热点全部在中心视频卡（x 675-1245），最强块 MAE 23.4。区域均值：左卡 2.09、中心卡 4.10、右卡 2.11（GPU 同签名）。放大差异图显示全场边缘重影（头发/衣物/字幕/地板线双重描边），平坦区无系统色调偏移。

**候选否定：** 时间线/动画相位（源帧匹配 fr 266-267、shift (0,0)、时间 std 相等）、媒体帧冻结/offset、卡盒布局几何（边缘过渡列一致）、色彩管线平坦区（oc-ch 均值差 0.25）、滤镜/遮罩时序（reveal 已结束，filter 恒等）、字体/文本（差异区无 OC 文本）、cover 裁剪尺度/偏移（最优 s=0.9995 仅降 0.05）、解码相位错位均否定。残余差异为视频内容亚像素级重采样/合成微差（边缘过渡中点差 0.3-1px）、轻微色度差与双方 mp4 编码噪声（OC 6.63 Mbps vs HF 9.28 Mbps）。

**静态夹具隔离：** 复刻中心卡盒（left 674.67 top 60 w 570.67 h 960，border 1px，radius 24，overflow hidden，video object-fit cover），OC lossless PNG 帧与 Chrome headless 截图对照：oc-chrome 5.886、oc-src 3.993、ch-src 5.912。差异与 mp4 编码无关，归因 engine 视频解码后缩放/合成链路的亚像素重采样与色度 siting（HF 参考同出 Chrome 系管线）。core 侧几何、相位、色调平坦区、滤镜时序已对齐，无 core 缺陷可修；当前证据不足以归一到单一 engine 缺陷，任何猜测式对齐会影响全部视频项目，故不改代码。证据 `out/prof/r72_diag/`。

**后续方向：** engine 视频路径受控重采样滤波核/色度 siting 实验（先夹具后场景，以中心卡纹理为回归靶）；确认 HF 参考侧视频合成 snap 语义；评估编码码率参数。

### 2.26 r73 诊断：engine 视频路径重采样单因素实验（无代码改动，负结果）

本轮只做 engine 视频路径的受控 A/B，无代码改动保留，工作树干净。目标：按 r72 方向验证视频解码缩放/采样/色度 siting/对齐的单一因素能否改善 variables-launch 段 639:669。

**代码定位：** 解码缩放硬编码 `BILINEAR|ACCURATE_RND`；cover 视频带 src 裁剪且 core `media_plan.rs` 不记录 draw size，target 为 None，按源分辨率 1080x1920 解码（缩放 1:1，核为 no-op）。合成 Sampling：identity→Nearest、device_scale≤1.001→Linear、否则 Mitchell；本卡下采样 0.5284 已走 Linear。draw 位置不 snap（r72 已排除）。`hf_roundtrip` 用 SWS_POINT/ITU601/full，色度 nearest 块复制上采样。HF 参考管线为 ffmpeg 抽帧 JPG（q:v 2）+ neighbor+601 full，Chrome libjpeg h2v2 fancy 上采样后经 Skia cover 重采样。

**夹具 A/B（probe frame 27，oc-chrome MAE，基线 5.8842）：** nort 5.6721（-0.212）；scalar/linear 与 base 逐位一致；nearest +0.344；catmull +0.240；D2 色度 fancy 上采样 5.8656（-0.019）。

**场景验证（639:669 vs HF-normal）：** base CPU 2.2367 / GPU 2.2991。nort 夹具改善但场景 CPU +0.127 / GPU +0.124 回退（夹具 Chrome 腿 live 解码与 HF 的 ffmpeg+JPG 管线不同，夹具代理对色彩因素失效），否决。D2 色度上采样 CPU -0.0085 / GPU +0.0044 方向不一致且噪声级，否决并回滚。默认 Linear 采样已最优；解码缩放不适用。

**残差分解：** 亮度主导（dY 2.03 vs 色度 0.50）；卡区偏置约 +0.5 多数为全局（非卡区 +0.4），视频特异残差约 2.2 且集中在低饱和像素；stage-1 矩阵变体间有 1-2 级均匀亮度偏移但测试时刻与场景不匹配，记为遗留方向。JPEG 量化是 HF 独有伪影；码率差属 opencat crate 编码配置。按规则不改代码，证据 `out/prof/r73_diag/`。

### 2.27 r74 诊断：GPU 硬腿性能热点与候选优化（无代码改动，负结果）

本轮无代码改动保留，工作树干净。目标：剖析 GPU 硬腿高耗时项目，寻找输出字节不变的安全 engine 性能优化。

**剖析（OC_GPU_PIPELINE=1 OC_ANGLE_GPU=1，5 项目）：** codex 墙钟由 x264 编码绑定（work 1314ms + eofdrain 1009ms，占 64%），lane 每帧 20.5ms 中 4K 回读传输 16.9ms；variables/frame-md 由 lane 绑定（每帧 draw 13-17ms + prev-rb 回读 13-16ms），编码线程饥饿等待 740-1132ms；figma 由 draw 绑定（19.4ms/帧 + 回读 7.8ms）；liquid 由主线程 JS 绑定（three.js 约 90ms/帧，warm js 1010ms，parse 645ms），lane 空闲。首帧 draw 尖峰 138-558ms（shader 编译），open 阶段约 340ms。

**候选 v1（depth-1 回读后移）：** 假设 prev-rb 是 fence 等待，后移到 draw 之后可隐藏。冒烟像素一致；60 次交错 A/B 的 timing-wall 中位数差在 ±1% 内、符号混杂，无收益。证伪：base 模式下 fence 已完成，7.8-16.9ms 是回读传输本身，重排无法消除（等待只从 prev-rb 移入 readback）。已回滚。

**候选 v2（spare surface 预创建，+7/−1）：** 冒烟 MD5 3/3 一致，但首帧 submit 探针无降幅（20.7→23.7 / 41.9→47.2 / 94.3→92.8ms）；成本是首次 flush 开销而非 surface 创建。已回滚。

**排除方向：** 改编码参数/比特流、workers>1、移除 `finish()`、换回读线程或降分辨率均属重设计或改变输出，规则禁止。无采纳改动，证据 `out/prof/r74_diag/`。

### 2.28 r75 改动：GPU 执行器精确等价合并（r74 → r75）

本轮只改 engine（`gpu/wgpu_executor.rs`、`gpu/stream_executor.rs`、`gpu/mod.rs`，+157/−273，**净减 116 行**，目标 250 行未达；剩余候选经核对不等价或风险过高，不为凑数合并）。

**合并项：** `wgpu_executor.rs` 9 臂共用 `handle_json`、5 处切割拼接共用 `splice_sorted`、9 处空白跳过共用 `skip_ws`、2 处括号配对共用 `paren_close`、2 处浮点读取共用 `f32_at`、`ENC_BEGIN_RENDER_PASS|COMPUTE_PASS` 合并、`texture_format` 兜底臂对齐、4 处 dump 改用 `super::dump_file`；`stream_executor.rs` 2 处回读合并为 `readback_with_probe`、CLEAR/BLIT 掩码展开合并为 `buffer_mask`、`PROGRAM_CREATE|DELETE` 臂合并；`gpu/mod.rs` 新增 `pub(crate) dump_file` 统一 `OC_DUMP_*` 写入。不改 API、错误文本、日志顺序、字节偏移与浮点求值顺序，无可执行测试/注释/新依赖。

**验证（`out/prof/r75_diag/`）：** `cargo check`、`cargo build --release` 通过，无新增警告；48 段全量（24 项 × CPU/GPU）MD5 48/48 与 base 逐字节一致（含 liquid-brand-refraction）；GPU 腿同二进制独立复渲染两次 24/24 MD5 一致。

### 2.29 r76 改动：显式家族 w500 字重匹配补齐（r75 → r76）

本轮只改 core（`text/mod.rs` `chrome_query_weight`，+10/−4，净增 6 行）。目标：补齐 r70/r71 发现的 RefSans 字重匹配路径，并评估将 r71 符号门控收敛为全局符号回退。

**根因与历史：** `chrome_query_weight` 由 `055d4e1c` 引入，处理 TT Norms Pro 的 w450 面：请求 400 且家族内有 (400,500) 面时取最小权重，避开 fontdb 在 400→500 时跳选的 1.2% 横向字宽差。cds 的 RefSans 仅有一个静态 w500 面（`@font-face` 声明 400 700，usWeightClass=500），请求 400 时未被映射，`Attrs` 仍为 400，cosmic-text DEF_FAM 按字重差 0 过滤并落空，经 COMMON 落到 OTHER 才碰巧命中 RefSans。修复：家族无 400 面、无 (400,500) 面、但有 500 面时，将 400 请求映射到 500；保留既有开区间最小权重行为。

**候选：** 字重修复 + 保留 r71 门控（采纳）；字重修复 + 全局 SANS_FIRST 追加 Segoe UI Symbol 并删除门控（否定：pr-to-video GPU MAE 1.1858→1.1935、CPU 1.0867→1.0870、48 段 GPU 均值上升约 0.00033）。静态字体无 wght 轴，weight 参数 400→500 不改变轮廓与栅格化。

**验证（`out/prof/r76_diag/`）：** `cargo check`、`cargo build --release` 通过；48 段全量 CPU 24/24、GPU 24/24 MD5 与 base 逐字节一致（零像素变化）；pr-to-video CPU MAE 1.0867 / GPU 1.1858 保持；cds 字节一致；目标段 CPU/GPU 各两次渲染 MD5 一致。

**遗留：** 仅 w600 面的家族窗口未扩展；全局符号回退仍因回退被拒，保留 r71 符号门控。

### 2.30 r77 诊断：heygen-01-ui-sting 段 147:177 残差（无代码改动，负结果）

本轮无代码改动，工作树干净。目标：定位 heygen-01-ui-sting 对 HF-normal 残差（CPU MAE 1.8354 / SSIM 0.99824 / PSNR 39.15；GPU 1.8786 / 0.997996 / 38.47）。

**热点与根因：** 背景占帧 85.7%，背景贡献 MAE 1.446（内容 0.389；背景占 79%）。CSS 背景 `#f2f4f7` = (242,244,247)，OC 原始 PNG 帧背景为 (242,244,247)（渲染正确）；编码解码后 OC 背景为 (241,242,245)（偏移 -1,-2,-2），HF 为 (242,243,248)（偏移 0,-1,+1），解码差 (-1,-1,-3) 构成段残差主体。

**编码实验：** 纯色输入下 OC 8bit RGBA→YUV swscale（bt709）解码恰好为 (241,242,245)，各 preset（fast/medium/slow/veryfast）与无损均相同；16bit 中间路径为 (242,243,246)，更接近 HF。偏移来自 RGB→YUV 转换位深，与 x264 量化、preset、矩阵选择无关。归属 engine 编码路径 `media/encode.rs`。

**候选否定：** 裁剪/布局（色板夹具 18/18 色 OC==Chrome==CSS）、字体（仅内容区）、滤镜（背景偏移 D/E 均存在）、阴影/圆角/AA（整帧均匀）、媒体帧（无 video 元素）、动画时间线（帧 157 渲染忠实）、OC 渲染层色偏均排除。修复需全局编码改用 16bit 中间或矩阵调整，影响全部段且属匹配参考工具编解码伪影，非最小安全修复，按规则不改代码。证据 `out/prof/r77_diag/`。

### 2.31 r78 诊断：engine 编码 16bit 中间转换实验（无代码改动，负结果）

本轮只做 engine 编码路径受控实验，最终回滚，工作树干净。目标：验证 r77 方向（`media/encode.rs` 的 RGB→YUV 8bit 转换改用 16bit 中间）能否在全量项目上改善对齐。

**候选：** 单文件 `encode.rs`（+18/−14），scaler 输入 `Pixel::RGBA` 改 `Pixel::RGB48LE`，中间帧改 RGB48LE，新增字节复制上变换函数（每像素 `[R,R,G,G,B,B]`，丢弃 alpha）；CRF 18、preset fast、threads、色彩设置与编码器均不变。目标段 heygen-01-ui-sting 147:177 显著改善：CPU MAE 1.8354→1.0520、GPU 1.8786→1.0690，30 帧逐帧均优，背景像素多帧与 HF 完全一致；CPU/GPU 两次渲染 MD5 一致。

**全量结果：** 候选整体回退。CPU 均值 MAE +0.2209、GPU +0.2083；最大回退 heygen-hero +1.2854（CPU）；17/23 项目回退超过 0.05；SSIM -0.0008、PSNR -0.33。非平坦/视频/文本项目均变差（texture +0.43、pr-to-video +0.28、frame-md +0.29、variables +0.18、vfx +0.16）。根因：基线 8bit 对一般内容已与 HF 对齐（偏移 +0.1~0.25），候选 16bit 字节复制引入 +1.0~1.8 全局增亮；仅 heygen-01 近白平坦背景原本偏暗，增亮后碰巧靠近 HF。r77 的全局 16bit 假设只对该特定背景成立。

**结论：** 均值/最大回退/SSIM/PSNR 门槛均不通过。96 个候选输出 ffprobe 校验通过但按规则回滚。证据 `out/prof/r78_diag/`。

### 2.32 r79 诊断：frame-md-launch-storyboard 段 889:919 残差（无代码改动，负结果）

本轮无代码改动，工作树干净。目标：定位 frame-md-launch-storyboard 对 HF-normal 残差（CPU MAE 1.5826 / SSIM 0.985792 / PSNR 32.84；GPU 1.6291 / 0.985603 / 32.81）。

**热点与根因：** 60px 块热点全部在底部字幕带 y=960-1020，最坏块 x=1320-1380（"design.md"）MAE≈44，f04/f09 尖峰同带。残差分两部分：浏览器样机内 `<video>` 元素 `ssframe.mp4`（h264 1080p60，z-index 20）解码/色彩差异占绝对误差 46.7%，属媒体管线；底部字幕带占 37.7%，静态夹具（probe.html）隔离后 OC vs Chrome MAE=15.17，全字形轮廓差，为缺失 webfont 家族（Inter）时字体回退/字形光栅化差异。

**候选否定：** 字重映射（weight700 探针 OC-vs-Chrome 18.17 未收敛）、字幕位移/布局（纯位移仅小幅改善）、r69 flex blockify（字幕 span 为 display:block 不适用）、r70/r71 fallback 门控（已应用且非回归）。字体回退解析对齐需改字体栈逻辑，影响面大；视频解码属媒体管线，均无最小安全修复。证据 `out/prof/r79_diag/`。

### 2.33 r80 改动：运行时 HTML/WebGL/WebGPU JS 二次精确去重（r79 → r80）

本轮只改 core（`script/runtime/` 三个 JS 文件，+157/−429，**净减 272 行**，目标 ≥150 行达成；`shared_api.js` 未改）。

**合并点：** `webgl_api.js`（1747→1559，-188）：`makeRecordingContext` 内新增 `emitU16`/`emitH32`/`emitU16U32`/`emitU32U32`/`emitU16U16U32`/`createRes`/`maskBits` helper，覆盖约 44 处内联 Encoder/emit 样板；`uniform1f/2f/3f/4f/1i` 共用 `emitUniform`（保持 uniName→null 检查→internString/Encoder→填值→emit 语义；`createShader` 保留显式 `emitU16U32` 以写入 u16 type + u32 id，流长度 6）。`html_std_api.js`（3208→3143，-65）：提取 `openTagOf`、`offsetDim`、`gpuContext`、`defCanvasDim`、`resolveStyleValue`，`removeProperty` 压缩，`boxOf` 复用 `ocBox4`，`ocWin` 14 属性循环。`webgpu_api.js`（1350→1331，-19）：`createDescRes` 覆盖 7 个 create 路径，`emitTexCopy` 覆盖 3 个 copyTexture 路径。

**等价边界：** 不改语句/字段/异常文本/属性描述符/键序/副作用顺序；跳过 9 项不等价或高风险候选（既有 uniform*i 名称 bug、`.name` 可见合并、RO/IO 观察器骨架、跨文件 resolveSize、webgpu createBuffer 访问器读取顺序等）。无测试/注释/新依赖。

**验证（`out/prof/r80_diag/`）：** `node --check` 三文件通过，`cargo build --release` 通过；48 段全量（24 项 × CPU/GPU）MD5 48/48 与 base 逐字节一致（含 liquid-brand-refraction CPU）；4 目标 × 2 模式 × 2 次确定性渲染 16/16 MD5 两两一致并与 48 段交叉吻合；webgpu 无项目直接使用，由 Node 双进程 harness 覆盖（21 项 API、pending 流字节、intern 表、句柄计数、异常路径，old/new 逐字节一致）。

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
| inspector-launch | 2.119 | 0.9794 | 37.94 | 2.175 | 0.9784 | 37.70 | 1.646 | 0.9921 | 44.37 |
| k3-promo | 1.548 | 0.9922 | 35.06 | 1.587 | 0.9922 | 34.98 | 0.313 | 0.9985 | 45.96 |
| liquid-brand-refraction | 34.103 | 0.9579 | 19.16 | 32.995 | 0.9651 | 19.72 | 1.799 | 0.9886 | 31.72 |
| pr-to-video-launch | 1.318 | 0.9750 | 31.60 | 1.427 | 0.9746 | 31.44 | 0.394 | 0.9986 | 48.63 |
| sfx-music-launch | 1.040 | 0.9987 | 52.04 | 1.040 | 0.9987 | 52.05 | 0.018 | 0.9999 | 62.95 |
| spacex-launch | 3.296 | 0.9821 | 27.00 | 3.320 | 0.9814 | 26.76 | 0.715 | 0.9984 | 39.32 |
| texture-launch-video | 1.284 | 0.9957 | 34.29 | 1.294 | 0.9956 | 34.14 | 0.157 | 0.9995 | 49.40 |
| timeline-launch | 0.169 | 0.9988 | 41.83 | 0.174 | 0.9987 | 41.55 | 0.083 | 0.9997 | 49.12 |
| variables-launch | 2.237 | 0.9743 | 37.30 | 2.299 | 0.9742 | 37.29 | 1.198 | 0.9925 | 46.49 |
| vfx-heygen-combined | 1.575 | 0.9899 | 33.98 | 1.581 | 0.9899 | 33.90 | 0.145 | 0.9993 | 50.34 |
| website-to-hyperframes | 0.711 | 0.9948 | 37.98 | 0.717 | 0.9948 | 37.92 | 0.346 | 0.9982 | 49.57 |

汇总（剔除 `claude-paper-launch` 与 `liquid-brand-refraction`，共 22 项）：

| 对比 | 项目数 | 平均 MAE | 平均 SSIM | 最低 SSIM | 平均 PSNR (dB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| OpenCat CPU vs HF-normal | 22 | 1.345 | 0.9900 | 0.9743 | 37.10 |
| OpenCat GPU vs HF-normal | 22 | 1.370 | 0.9898 | 0.9742 | 36.99 |
| OpenCat GPU vs OpenCat CPU（全部 24 项） | 24 | 0.514 | 0.9973 | 0.9886 | 47.65 |

相对 r51，CPU 平均 MAE 1.353→1.345、GPU 1.378→1.370，平均 SSIM 与 PSNR 同步改善；改善全部来自 `texture-launch-video`（CPU 1.468→1.284，GPU 1.466→1.294），其余 21 项与 r51 逐字节相同、数值不变。

OpenCat CPU 与 OpenCat GPU 对 HF-normal 的平均 SSIM 分别为 0.9900 和 0.9898，平均 PSNR 分别为 37.10 dB 和 36.99 dB。两条腿接近 HF-normal，但不等价于 HF-normal。主要原因包括字体光栅化、抗锯齿、文本度量和子像素定位差异。

OpenCat GPU 与 CPU 的平均 MAE 为 0.514，平均 SSIM 为 0.9973，平均 PSNR 为 47.65 dB。两条腿在绝大多数项目上几乎一致。`liquid-brand-refraction` 的 GPU-CPU MAE 为 1.799，SSIM 为 0.9886，说明硬件 WebGL 光栅与 SwiftShader 存在可测差异。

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
| inspector-launch | 2.20 / 0.9807 / 36.57 | 2.50 / 0.9864 / 36.36 | 2.20 / 0.9855 / 36.39 |
| k3-promo | 0.74 / 0.9960 / 36.67 | 1.46 / 0.9908 / 32.93 | 1.50 / 0.9907 / 32.86 |
| liquid-brand-refraction | 34.55 / 0.9564 / 19.03 | 1.21 / 0.9951 / 43.31 | 2.68 / 0.9856 / 31.28 |
| pr-to-video-launch | 1.18 / 0.9953 / 37.10 | 1.71 / 0.9751 / 32.21 | 1.92 / 0.9747 / 32.03 |
| sfx-music-launch | 1.67 / 0.9991 / 42.79 | 2.54 / 0.9986 / 42.19 | 2.54 / 0.9986 / 42.19 |
| spacex-launch | 3.88 / 0.9769 / 25.24 | 2.63 / 0.9807 / 26.41 | 2.77 / 0.9800 / 26.20 |
| texture-launch-video | 0.18 / 0.9993 / 48.85 | 1.32 / 0.9956 / 34.40 | 1.33 / 0.9955 / 34.25 |
| timeline-launch | 1.17 / 0.9988 / 45.87 | 1.24 / 0.9981 / 41.11 | 1.25 / 0.9980 / 40.92 |
| variables-launch | 2.61 / 0.9812 / 31.55 | 3.41 / 0.9668 / 30.60 | 3.47 / 0.9667 / 30.62 |
| vfx-heygen-combined | 1.62 / 0.9932 / 33.23 | 1.56 / 0.9879 / 31.87 | 1.56 / 0.9878 / 31.82 |
| website-to-hyperframes | 1.34 / 0.9952 / 38.06 | 1.46 / 0.9936 / 36.17 | 1.46 / 0.9936 / 36.11 |

汇总（剔除 `liquid-brand-refraction`，共 22 项）：

| 模式 | 平均 MAE | 平均 SSIM | 平均 PSNR (dB) |
| --- | ---: | ---: | ---: |
| HF-normal | 2.207 | 0.9874 | 36.77 |
| OpenCat CPU（22 项） | 2.465 | 0.9840 | 33.72 |
| OpenCat GPU（22 项） | 2.479 | 0.9838 | 33.64 |

HF-normal 平均更接近 SWGL 参考：HF-normal SSIM 为 0.9874，OpenCat CPU 为 0.9840，OpenCat GPU 为 0.9838。这与第 3.1 节的浏览器渲染差异一致。`liquid-brand-refraction` 的 HF-normal 对参考 MAE 为 34.55，原因是 HyperFrames 404 缺失 Three.js；OpenCat CPU/GPU 对参考 MAE 为 1.21/2.68，均可正常渲染。相对 r51，OpenCat CPU/GPU 对参考的平均 MAE 从 2.472/2.486 变为 2.465/2.479，改善仅来自 `texture-launch-video`（CPU 1.48→1.32，GPU 1.48→1.33），其余 21 项与 r51 逐字节相同、无变化。

## 4. 结论与限制

- OpenCat 的主要优势是速度。以 HF-normal 为基线，OpenCat CPU 软腿总耗时降至 1/10.09，OpenCat GPU 硬腿总耗时降至 1/18.21。
- OpenCat GPU 硬腿对 WebGL 与高分辨率项目收益最大。OpenCat CPU 软腿在小尺寸项目中启动更轻。
- HyperFrames 的 `--no-browser-gpu` 在本机未改变像素输出。23 个成功项目的 HF-normal 与 HF-soft 输出逐字节相同。
- OpenCat 两条腿相对 HF-normal 的平均 SSIM 分别为 0.9900 和 0.9898。相对 SWGL 参考，HF-normal 略近，OpenCat CPU/GPU 平均 SSIM 分别为 0.9840 和 0.9838。
- r80 改动（core runtime JS，净减 272 行）：`webgl_api.js`、`html_std_api.js`、`webgpu_api.js` 二次合并等价 emit/descriptor/helper 样板；48 段 MD5 48/48 与 base 逐字节一致，16/16 确定性渲染一致，webgpu 由 Node 双进程 harness 逐字节验证。详见 2.33。
- r79 为诊断轮，无代码改动。frame-md-launch-storyboard 段 889:919 热点在底部字幕带（最坏块 MAE≈44）：样机内 video 元素解码/色彩差占 46.7%，字幕缺失 Inter 的字体回退/字形光栅化差占 37.7%（夹具 OC-Chrome MAE 15.17）；无最小安全修复，不改代码。详见 2.32。
- r78 为 engine 编码 16bit 中间转换实验轮，无代码改动。候选使 heygen-01 段 CPU MAE 1.8354→1.0520，但全量 17/23 项目回退（均值 +0.22/+0.21，heygen-hero +1.29），全局增亮偏离 HF，按规则回滚。详见 2.31。
- r77 为诊断轮，无代码改动。heygen-01-ui-sting 段 147:177 残差 79% 来自背景 1-3 级色偏：OC PNG 背景精确等于 CSS `#f2f4f7`，偏移产生于 engine 编码 RGB→YUV 8bit 转换（各 preset 相同，16bit 中间更接近 HF）；无最小安全修复，按规则不改代码。详见 2.30。
- r76 改动（core `text/mod.rs`）：`chrome_query_weight` 对仅含 w500 面的显式家族将 w400 请求映射到 w500（补齐 RefSans DEF_FAM 命中）；48 段 MD5 与 base 逐字节一致，零像素变化；全局符号回退候选使 pr-to-video GPU +0.0077 被拒，保留 r71 门控。详见 2.29。
- r75 改动（engine GPU 执行器，净减 116 行）：`wgpu_executor.rs`/`stream_executor.rs`/`mod.rs` 精确等价合并共享 helper 与重复分支（handle_json、splice_sorted、skip_ws、paren_close、f32_at、readback_with_probe、buffer_mask、dump_file 等）；48 段 MD5 48/48 与 base 逐字节一致，GPU 腿两次复渲染 24/24 一致。详见 2.28。
- r74 为 GPU 硬腿性能诊断轮，无代码改动。剖析 5 个高耗时项目：编码绑定（codex）、lane 回读绑定（variables/frame-md/figma）、主线程 JS 绑定（liquid）；回读后移与 spare surface 预创建两项候选均实测无收益并回滚，证据在 out/prof/r74_diag/。详见 2.27。
- r73 为 engine 视频路径受控实验轮，无代码改动。夹具 A/B 中 nort 改善 -0.212，但场景 CPU +0.127 / GPU +0.124 回退（夹具与 HF 抽帧管线差异导致代理失效）；色度 fancy 上采样 CPU -0.0085 / GPU +0.0044 噪声级；默认 Linear 采样已最优，解码缩放为 1:1 no-op。残差亮度主导、多为全局偏置，按规则不改代码。详见 2.26。
- r72 为诊断轮，无代码改动。variables-launch 段 639:669 残差定位于 engine 视频缩放/合成亚像素重采样差异（夹具 oc-chrome 5.886、oc-src 3.993、ch-src 5.912）；时间线/相位、布局几何、滤镜时序、字体、cover 裁剪与颜色管线均排除；core 无缺陷可修，按规则不改代码。详见 2.25。
- r71 改动（core `text/mod.rs`）：文本含 U+2300–U+23FF 或 U+2700–U+27BF 且非 emoji-presentation 时，sans fallback 末尾追加 Segoe UI Symbol，修正 ✳/⏺ 单色度量并保持拉丁 base 赢家。pr-to-video-launch 段 435:465 CPU MAE 1.2272→1.0867 / SSIM 0.976947→0.979091，GPU 1.3275→1.1858 / 0.976520→0.978671；claude-design-send 字节不变；48 段仅 2 段变化、无回退（均值 CPU 2.7357→2.7296）。详见 2.24。
- r70 改动（core `text/mod.rs`）：非 emoji-preferred 文本塑形用克隆 db 剔除 Emoji 字体面（`shape_font_db`）；修复 text-default 符号 U+2733/U+23FA 命中 color emoji 字体导致 think 行盒 35 vs Chrome 42px、cmd 下移 5-6px。pr-to-video-launch 435:465 CPU MAE 1.2451→1.2272 / SSIM 0.976334→0.976947，GPU 1.3472→1.3275 / 0.975956→0.976520；HF-heygen-stripe -0.0031；48 段仅 2 项变化、无回退（平均 MAE CPU -0.0009 / GPU -0.0010）。v4 加 Segoe UI Symbol 令 claude-design-send 回退 +0.458 被拒。详见 2.23。
- r69 改动（core `resolve.rs`）：flex/grid 子项 blockify 清除 `inline_level`，修复 span flex item 因 `inline_bg` 忽略 padding-top 导致背景/字形整体上移约 8.8-12px。probe 夹具 chip 顶 701-702→709-710（Chrome 712-713），chips 带 MAE 3.03→2.08；pr-to-video-launch 段 435:465 CPU MAE 1.3184→1.2451、SSIM 0.975016→0.976334，GPU 1.4274→1.3472、0.974618→0.975956。48 段全量仅该项目变化、无回退，平均 MAE CPU 2.7398→2.7366、GPU 2.7161→2.7126。详见 2.22。
- r68 诊断（无代码改动）：pr-to-video-launch 段 435:465（MAE 1.318 / SSIM 0.9750 CPU，0.9746 GPU）块级热点为 cmd 文本、chips 行、think 行；像素剖面 chips 高 12px/inputbar 上移 3px/cmd 下移 6px。静态探针 `probe.html` 复现，排除时间线/空白节点/cqw/字体尺寸/窗口几何。根因：占位符预卷回调（0.021）、`.chips` flex 容器盒高差 12px（0.146+0.318）、回退字形行盒度量（0.396+0.060）、窗口 AA。无最小安全修复，留 flex 交叉尺寸/行盒度量候选。证据 `out/prof/r68_diag/`。详见 2.21。
- r67 改动（core `80b19acc`）：运行时共享助手去重，净减 **201 行**（+356/−557，10 个 JS 文件）：`__ocShared` 合并 Encoder/utf8/typedBytes/internBytes/plainStyle/siblings/pngDataUrl，`node_style` 导出 styleKey/方法访问器/applyCssText/rect4/目标校验供 tree/dom/canvas 复用，context2d/canvas/html_std/asset/webgpu 等价合并。48/48 MD5 与 r64 一致；受控线束 22 阶段、颜色 32 输入、Encoder 38 项全部通过。目标 250 行未达，剩余相似块语义不同不合并。详见 2.20。
- r66 诊断（无代码改动）：liquid 外 CPU 腿高耗时四项目 profiling。variables 视频解码（90 帧/9 资产，4 prefetch）、vfx CPU 腿 GPU 流模拟 1646 ms+warmup 2564 ms、inspector 半调 FillPattern 5480 ms/30 帧（动画每帧变化）、codex restore 1127 ms；调参 raster 并行/媒体缓存/prefetch 线程均回退，无最小安全优化。证据 `out/prof/r66_diag/`。详见 2.19。
- r65 诊断（无代码改动）：liquid-brand-refraction CPU 段 75:105 偶发像素差异。定向 10 次 0/10 复现（仅批跑/交错出现），3 个偏差样本两两不同且 MEA 0.0065-0.055/max 61，局限 WebGL 液滴带。rawvideo 重编码两次逐字节相同、GPU 流 dump 除 8 字节 GeneratedImageId 外相同、JS 无随机、帧序强制；仅 CPU 腿（SwiftShader），结论为外部库执行/readback 非确定性，无受支持开关，不硬改。证据 `out/prof/r65_diag/`。详见 2.18。
- r64 改动（core `76c77527`、`f2daff8f`）：补齐 r60 SVG filter 遗留——运行时 `el.style.filter=url(#id)` 接入注册表（受控页 CSS/JS 路径 MAD=0.000）、`CssFilterOp` 保留 `url_ref` 回写 `url(#id)` 不丢 sy、全部四处 style 代理 `has()` 单源排除 innerText/textContent 对齐浏览器 `in`。24 项 GPU 24/24、CPU 23/24 与 r61 逐字节一致；liquid CPU 差异经新 3/3、旧 2/2 重跑复现 base MD5，归因既有运行级非确定性（r63 已见 1/6）。CSS filter 区域/多原语链需大重构，按规则不做。详见 2.17。
- r63 诊断（无代码改动）：`liquid-brand-refraction` CPU 腿首帧 SwiftShader 编译约 23.5 s 的 ANGLE `EGL_ANDROID_blob_cache` 实验：机制可命中（29 条/66 次命中），但仅覆盖 ANGLE 翻译层，首帧 23.36→23.03 s（-1.4%，噪声内），无明确收益、已回滚。SwiftShader `VkPipelineCache` 不序列化、无 `VK_KHR_pipeline_binary`，23 s 主体（spirv-opt + Reactor JIT）无受支持落盘路径。另观测到一次既有罕见非确定性基线 MD5 偏差（1/6）。回滚后目标与抽检 4 腿 MD5 与 r62_verify 一致。详见 2.16。
- r62 诊断（无代码改动）：inspector-launch halftone 点阵 `FillOvalBatch` 光栅化路径受控变体实验（统一贝塞尔、统一 `add_oval`、统一 draw_oval、GPU 去阈值、alpha 截断），均无净收益。CPU 偏好 draw_oval、GPU 偏好三次贝塞尔，现有按腿分裂为两腿各自最优；任一方向统一使一腿回退（CPU 窗口外 2.03→2.23 或 GPU 2.19→2.78）。窗口外残差约 2 MAE 含 +0.7~0.9/通道系统性亮度偏置，归因为点覆盖表示、放大采样与全局滤镜复合，无最小修复收敛；另发现颜色解析在 context2d.js 与 omp/protocol.rs 存在两份副本（`@omp` 并行循环走后者），改动须同步。回退实验代码后全量 48 段与 r61 逐字节相同（48/48 MD5）。详见 2.15。
- r61（core `ea2f896f`）把 r57 的 fallback 字体目录扫描缓存扩展到跨进程：进程缓存未命中时读/写 `~/.opencat/cache/fontdirs-<指纹哈希>.json`（目录列表 + 字体文件路径/大小/mtime 指纹，确定性哈希命名，临时文件 + rename 原子写，任何失配/损坏回退扫描重建），命中按原序重建 FaceInfo（懒 mmap，不提前读字体字节）。24 项 48 段输出与 r60 逐字节相同（MD5 48/48 一致），失效测试（损坏/篡改指纹/重命名字体文件）均正确回退重建、渲染不变。公平交错复测：启动 open -4.8%（合计 15416→14682 ms，约 321→306 ms/项）、parse -5.4%，每进程省约 15 ms；r57 后单次 `load_fonts_dir` 实测约 25-35 ms，低于此前 100 ms 口径。全量单次 wall 差异由 liquid CPU 首帧 SwiftShader 方差与 vfx GPU base 离群主导，启动收益在全量计时中不可分辨。任务 B 诊断：warm frame meas≈191 ms × 108 为 driver 首 tick style 写与几何读交错的一次性 reflow 成本（稳态帧 meas=0，复用层已生效，约占该项 wall 3%），首帧 draw 为管线初始化固有成本，warm frame 机制已将其移出段帧，r55 已否决异步 readback，均记录不改。详见 2.14。
- r57（core `5d8e7fc1`、engine `8e46e471`）优化启动固定成本：core 进程级缓存系统 fallback 字体目录扫描（消除 engine 解析阶段与 core prepare 阶段对同批目录的重复 `load_fonts_dir`），engine 视频内禀宽高探测改 `MediaSource::open` 流式读取（消除整文件读取与 Vec 拷贝）。24 项 48 段输出与 r52 逐字节相同（MD5 48/48 一致），无画质变化。公平交错复测（单段 1 帧、base/mod 相邻、3 次中位数）：启动 open 阶段 -11.9%（约 346→305 ms/项），其中 probe_insert -61.9%（字体重复扫描消除为主）、parse -3.7%（视频流式探测）；CPU 与 GPU 腿降幅一致，此前先后串行 CPU 腿 open +89% 为暖缓存假象。帧渲染编码逐字节不变，全量总耗时降幅等于 open 降幅（约 41 ms/项），对 r52 基线约 CPU -1.0%、GPU -1.8%、合计 -1.3%。详见 2.10。
- r53（engine `cb485547`）移除 `execute_render` 中 `take_prev` 后冗余的 `make_current` 调用（一行清理）。24 项 48 段输出与 r52 逐字节相同（MD5 一致），无画质变化。全量复测 CPU 97.45 s（对 r52 -0.3%）、GPU 55.35 s（+0.5%）（24 项口径），在单次测量噪声内。性能探测（`out/prof/r53_diag/`）：启动 open 阶段平均约 343 ms/项（parse 约 275 ms、probe_insert 约 104 ms）；liquid-brand-refraction CPU 腿首帧 SwiftShader shader 编译/readback 约 23.5 s、后续约 0.7 s/帧；variables-launch GPU 腿编码 eofdrain 约 778 ms；inspector-launch GPU 腿 FPpat 约 715 ms/31 帧。本轮只保留一行冗余调用删除，探测结论留待后续轮次。详见 2.8。
- r52（core `f0093ce4`）把 backdrop-filter 元素自身 CSS filter 的 SaveLayer 移到 SaveBackdropLayer 之前，使元素自身 filter 包裹 backdrop 合成结果（Chrome 规范语义），修复 texture-launch-video 段 314:344 切点边界帧：帧 342/343 vs HF MAE 9.78/5.71 → 6.32/3.62（CPU），段均值 1.468→1.284，GPU 段均值 1.466→1.294，对 SWGL 参考 CPU 1.48→1.32、GPU 1.48→1.33。24 项 48 段中 46 段与 r51 逐字节相同、仅 texture 2 段变化、无回退；全量平均 MAE/PSNR/SSIM 改善（CPU vs HF 1.353→1.345）。诊断先排除 GSAP 状态与视频帧相位（均与 HF 一致），分歧定位为 backdrop-filter 与自身 CSS filter 的合成顺序。帧 342 残余约 6 MAE 的根因是 backdrop 快照采样空间：Chrome-CPU 在元素 local space（逆变换）采样，OC 在 screen space 采样，元素带 scale 变换时不同（HF 基线与 Chrome-CPU 一致而非 Chrome-GPU）；模拟 local-space 采样需重构 backdrop 快照机制，非最小安全改动，按规则停下汇报。backdrop sigma 按变换缩放的替代方案因模拟了 Chrome-GPU 错误模式而否决回退。其他边界尖峰（HF-heygen-stripe 尾部漂移、vfx-heygen-combined 尾部文本带、heygen-01/spacex 首帧、frame-md 帧 4/9）分属 ticker 累积与文本光栅化类，无安全最小修复，留待后续。耗时 CPU +2.0%、GPU -0.1%，在单次测量噪声内（figma 复测确认）。
- r51（engine `67e869d8`）在 HTML 驱动 `__ocPlayAct` 的段首 act seek 前追加反向网格对齐预卷（W=min(8, floor(late*fps)) 步、events ON），重放近期 tween/canvas 历史使段首状态收敛到连续播放，修复 inspector-launch 段 660:690 段首漂移：帧 661-665 MAE 7.5/6.0/4.8/3.5/2.5 → 2.6/2.4/2.6/2.3/1.9，整段 vs HF CPU 2.544→2.119、GPU 2.594→2.175，对 SWGL 参考 CPU 3.07→2.50、GPU 2.76→2.20。预卷每 act 仅触发一次、仅段首 late>0.0001 时进入；24 项 48 段中 46 段与 r49 逐字节相同、仅 inspector 2 段变化、无回退。干净复测耗时与 r49 在噪声内一致：CPU 93.25 s（-0.9%）、GPU 52.72 s（+1.3%），预卷为每 act 一次性成本、无逐帧开销。移植 HF 完整重叠跨度重放（约 150 行）因回归风险更高而否决。单帧 frame 675 vs HF MAE 1.955（r49 settle nudge 1.95 保留）。帧 660 残余 7.60 为 HF 自身 canvas 滞后边界伪影；texture/heygen-01/spacex 首帧漂移与 r49 字节级相同，属另一类问题，留待后续。
- r46 文本宽度诊断（证据 `out/prof/r46_diag/evidence.json`）：主导字体 Hanken Grotesk / Spline Sans Mono 在代表性样本上的布局宽度与 Chrome 差 ≤0.07px，此前怀疑的约 0.5px 系统性超差不复现；Chrome 行宽为精确 1/64 LayoutUnit 倍数，OpenCat 为 f32 累加，残差为双向量化噪声；尾随 letter-spacing 两引擎行为一致（Auto + 1px：Chrome 44.71875 = 40.71875 + 4×1）。Newsreader italic 30px 宽度差 4.29px（229.35 vs 233.64）的根因是可变字体 opsz 轴未按字号实例化：Chrome 按 opsz=font-size 实例化，OpenCat 用默认 opsz=18 塑形；修复需可变字体轴实例化，留待后续轮次。spacex 帧 587 `#resp` 高度剩余 0.4375px 累计差与文本宽度累计同源，待 opsz 实例化后再评估。
- `pr-to-video-launch` 与 `spacex-launch` 的 SWGL 参考均为 2026-10 旧渲染，与现行管线的系统性差异已在 r45 轮分析。r47 输出与 r46 逐字节相同，各项目参考 MAE 无变化。
- `claude-design-send-hyperframes-launch` 对 SWGL 参考的 MAE 不是回退。该 SWGL 参考是 2026-10 的旧渲染，标题用 hhea 位置；HF-normal 与 r41/r45/r46 用 win 位置，旧参考已过时。
- 本轮为 30 帧片段测量，计时包含启动和媒体准备成本。全片渲染会摊薄固定成本，加速比会低于短片段结果。
- 本轮每项单次测量，未做多轮重复置信区间。机器温度、磁盘缓存和后台进程会带来小幅波动；跨轮次耗时对比以同条件复测为准。
- HyperFrames 版本差异：本次使用本机缓存 v0.9.72。`liquid-brand-refraction` 的 `package.json` 固定 `0.7.94`；版本差异可能影响该项目的文件服务和 Three.js 加载。

原始数据：计时位于 `out/prof/r52_compare/results.json`（直接 shell 串行干净测量），画质指标位于 `out/prof/r52_compare/`（`metrics_pair.json`、`metrics_ref.json`、`summary.json`）；r53 计时复测位于 `out/prof/r53_compare/results.json`，性能探测证据位于 `out/prof/r53_diag/`；r57 公平交错计时与 MD5 证据位于 `out/prof/r57_diag/interleave/`、先后串行全量对比位于 `out/prof/r57_compare/`；r61 全量套件与 base 复测位于 `out/prof/r61_compare/`、`out/prof/r61_compare_base/`（各 `results.json`，48 段 MD5 与 r60 一致），公平交错计时与缓存失效测试证据位于 `out/prof/r61_diag/`（`interleave/samples.json`）；r80 证据位于 `out/prof/r80_diag/`；r79 证据位于 `out/prof/r79_diag/`；r78 证据位于 `out/prof/r78_diag/`；r77 证据位于 `out/prof/r77_diag/`；r76 证据位于 `out/prof/r76_diag/`；r75 证据位于 `out/prof/r75_diag/`；r74 证据位于 `out/prof/r74_diag/`；r73 证据位于 `out/prof/r73_diag/`；r72 证据位于 `out/prof/r72_diag/`；r71 证据位于 `out/prof/r71_diag/`；r70 证据位于 `out/prof/r70_diag/`；r69 证据位于 `out/prof/r69_diag/`；r68 证据位于 `out/prof/r68_diag/`；r67 证据位于 `out/prof/r67_diag/`；r66 诊断证据位于 `out/prof/r66_diag/`；r65 诊断证据位于 `out/prof/r65_diag/`；r64 回归与受控证据位于 `out/prof/r64_diag/`；r63 诊断证据位于 `out/prof/r63_diag/`（ANGLE/SwiftShader 源码副本、交错日志、基线二进制与差异图）；r62 变体实验证据位于 `out/prof/r62_diag/`（`metrics_diag.py`、base/b/c/d/e 各变体段 mp4 与帧 15 点阵放大裁剪），回退后全量验证位于 `out/prof/r62_verify/`（48/48 MD5 与 r61 一致）；诊断与判别实验证据位于 `out/prof/r52_diag/`；上一轮基线位于 `out/prof/r51_compare/`，HF 画质基线复用 `out/prof/r28_compare/mp4/hf_gpu/`。这些数据未纳入 Git。
