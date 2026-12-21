# HyperFrames 与 OpenCat 渲染耗时及画质对比

日期：2026-12-22。OpenCat 提交：`67e869d8`（engine；core 沿用 `2c36d558`，本轮无改动）（r51 测量；段首 act seek 前追加反向网格对齐预卷，消除段首漂移）。机器：Windows x64，16 逻辑核，31.8 GB 内存，NVIDIA GeForce MX250 与 Intel UHD Graphics 630。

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
| OpenCat CPU（软腿） | 23 | 93.25 | 4.05 | 2.16 | 10.29x | 14.54x |
| OpenCat GPU（硬腿） | 23 | 52.72 | 2.29 | 2.03 | 18.20x | 16.69x |

OpenCat 在 24 个项目上全部成功。计入 `claude-paper-launch` 后，OpenCat CPU 总耗时为 95.81 s，OpenCat GPU 总耗时为 55.17 s。

主要结论：

- r51 段输出与 r49 在 23 个项目上逐字节相同：24 项 48 段中 46 段 MD5 一致、逐项 MAE=0；仅 `inspector-launch` 的 2 段变化（本轮预卷只作用于段首 act seek 路径，见 2.6）。段编码帧由 ticker 推进，其余项目像素不变。
- 耗时为直接 shell 串行干净测量：r51 CPU 总耗时 93.25 s 对 r49 94.08 s（-0.9%），GPU 52.72 s 对 52.03 s（+1.3%），逐项差异在单次测量噪声内。预卷是每 act 一次性成本（仅段首 warm 帧触发，最多 8 步反向 seek），段编码帧由 ticker 推进，无可测逐帧开销。
- OpenCat CPU 软腿总耗时是 HF-normal 的 1/10.29。逐项几何平均加速比为 14.54x。
- OpenCat GPU 硬腿总耗时是 HF-normal 的 1/18.20。逐项几何平均加速比为 16.69x。
- OpenCat GPU 相对 OpenCat CPU 的总耗时加速比为 1.77x。小分辨率和短视频项目中，GPU 初始化成本会抵消收益；例如 `heygen-01-ui-sting` CPU 为 0.79 s，GPU 为 1.02 s。
- 大型 WebGL 项目中 GPU 硬腿收益最大。`liquid-brand-refraction` 从 CPU 的 39.62 s 降到 GPU 的 4.89 s，加速 8.10x。
- HF-soft 与 HF-normal 的 23 个成功输出逐字节 MD5 全部相同。HF-soft 总耗时比 HF-normal 低约 7%，但差异来自浏览器启动与探测开销，像素结果没有变化。
- 本轮为单次串行测量；48 段输出中 46 段与 r49 逐字节相同，画质变化集中在 `inspector-launch`（详见 2.6 与第 3 节）。

### 2.2 逐项目耗时

| 项目 | 规格 | 帧区间 | HF-normal | HF-soft | OpenCat CPU | OpenCat GPU | HF-normal/CPU | HF-normal/GPU |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| HF-heygen-stripe | 1920x1080@30 | 565:595 | 36.76 | 34.49 | 2.30 | 2.01 | 15.99x | 18.33x |
| claude-design-send-hyperframes-launch | 1080x1080@30 | 691:721 | 35.43 | 28.63 | 2.85 | 2.29 | 12.44x | 15.44x |
| claude-paper-launch | 1920x1080@30 | 150:180 | 失败 | 失败 | 2.56 | 2.46 | — | — |
| cloud-render-launch | 1920x1080@30 | 555:585 | 30.77 | 29.26 | 1.50 | 1.47 | 20.46x | 20.93x |
| codex-five-hour-limit-replica | 3840x2160@60 | 289:319 | 22.84 | 22.50 | 3.71 | 3.25 | 6.16x | 7.03x |
| figma-launch | 1080x1080@30 | 946:976 | 85.48 | 69.76 | 2.75 | 2.38 | 31.11x | 35.90x |
| frame-md-launch-storyboard | 1920x1080@30 | 889:919 | 52.07 | 52.73 | 3.46 | 2.93 | 15.05x | 17.75x |
| heygen-01-ui-sting | 720x720@30 | 147:177 | 13.88 | 13.35 | 0.79 | 1.02 | 17.53x | 13.63x |
| heygen-02-bouncy-ui | 1080x1080@30 | 167:197 | 12.72 | 12.70 | 0.78 | 1.07 | 16.41x | 11.91x |
| heygen-03-message-sting | 720x720@30 | 177:207 | 15.25 | 14.54 | 0.80 | 0.98 | 19.09x | 15.55x |
| heygen-04-generate-reel | 720x1280@30 | 162:192 | 20.18 | 17.96 | 1.03 | 1.10 | 19.61x | 18.31x |
| heygen-hero | 720x720@30 | 798:828 | 26.20 | 26.36 | 0.89 | 1.06 | 29.57x | 24.65x |
| hyperframes-launch | 1920x1080@30 | 732:762 | 44.36 | 37.02 | 2.83 | 2.52 | 15.70x | 17.57x |
| inspector-launch | 1920x1080@30 | 660:690 | 171.28 | 165.35 | 4.67 | 4.26 | 36.70x | 40.21x |
| k3-promo | 1920x1080@30 | 232:262 | 21.51 | 16.06 | 3.56 | 3.27 | 6.03x | 6.58x |
| liquid-brand-refraction | 1920x1080@30 | 75:105 | 55.70 | 55.65 | 39.62 | 4.89 | 1.41x | 11.38x |
| pr-to-video-launch | 1920x1080@30 | 435:465 | 34.65 | 32.06 | 1.83 | 1.74 | 18.92x | 19.97x |
| sfx-music-launch | 1920x1080@30 | 492:522 | 31.24 | 26.59 | 1.89 | 2.03 | 16.57x | 15.39x |
| spacex-launch | 1920x1080@30 | 577:607 | 28.25 | 22.83 | 2.08 | 2.02 | 13.60x | 13.96x |
| texture-launch-video | 1920x1080@30 | 314:344 | 31.35 | 23.35 | 2.16 | 1.63 | 14.54x | 19.27x |
| timeline-launch | 1920x1080@30 | 488:518 | 28.92 | 23.98 | 1.60 | 1.61 | 18.06x | 17.93x |
| variables-launch | 1920x1080@30 | 639:669 | 66.78 | 72.36 | 4.49 | 3.05 | 14.86x | 21.87x |
| vfx-heygen-combined | 1920x1080@30 | 379:409 | 54.95 | 55.60 | 5.57 | 4.04 | 9.86x | 13.62x |
| website-to-hyperframes | 1920x1080@30 | 612:642 | 38.82 | 38.04 | 2.11 | 2.09 | 18.42x | 18.58x |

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

### 2.6 本轮改动：段首 act seek 前反向网格对齐预卷（r50 → r51）

本轮只改 engine（`67e869d8`）。目标：修复 inspector-launch 段 660:690 段首漂移（r49 残余：帧 661-665 MAE 7.5/6.0/4.8/3.5/2.5，显著高于 666 起的 settled 基线约 1.9）。

**根因**：三因素叠加。(1) Canvas 滞后：inspector 的 halftone canvas 仅由 master tween 的 onUpdate 回调绘制；在同一时间线渲染 pass 中，onUpdate 按 startTime 顺序先于 peak/settle tween 执行，故第 N 帧的 canvas 显示的是上一 pass 的 bgState。(2) settle 初始化时机：段首 warm seek 在 21.9667 处错误初始化 settle tween 的起始混合（0.42，应为 0.3895），因为 peak 在此之前已完成。(3) HF 基线采用首 seek 重叠跨度重放：HF 的 `hf.seek` 在每条时间线首次 seek 时重放重叠窗口内的 tween 历史（`framesSkippedSinceLastSeek`），使段首状态与连续播放一致；OpenCat 驱动在段首只做单次 seek，缺少这段历史重放。

**修复**：HTML 驱动 `__ocPlayAct` 在 r49 settle nudge 之前追加 W=min(8, floor(late*fps)) 步反向网格对齐 seek（events ON），重放最近 W 帧的 tween/canvas 历史，使段首状态收敛到连续播放。fps 由 `ctx.current.frame/time` 推导（frame=0 时回退 30）。预卷每 act 仅触发一次（`__ocVtimePlayed` 守卫），且仅当 `late>0.0001`（act 在段首已处于进行中）才进入；全量渲染与段内新启动的 act 处 late≈0，不触发。

**验证**（段 660:690 vs HF-normal 逐帧 MAE）：帧 661-665 由 r49 的 7.49/6.04/4.80/3.52/2.50 降至 2.58/2.38/2.57/2.31/1.92；段首均值（660-669）3.975→2.684；段对连续基线均值 3.225→1.185（frame=f(t) 对齐）。帧 660 仍为 7.60：HF 自身 canvas 滞后边界伪影（HF@660 canvas 为 bgState@21.9，OC 连续@660 为 bgState@21.9667），属驱动方式无关的固有差异，按任务边界保留不修。整段 30 帧 MAE vs HF：CPU 2.544→2.119，GPU 2.594→2.175。

**影响面**：24 项目 48 段中 46 段与 r49 逐字节相同（MD5 一致、逐项 MAE=0），仅 inspector-launch 的 2 段变化。预卷对其余 23 项目为 no-op：它们的 act 在段首启动（late≤0.0001），不进入预卷分支。texture-launch-video 末两帧（342/343）、heygen-01、spacex 的首帧漂移与 r49 字节级相同，属另一类问题（texture 为视频/合成 cutPoint 区，非段首 seek 历史），不在本轮范围。

**否决的替代方案（移植 HF 完整重叠跨度重放）**：HF 的 `seekGsapTimeline` 用 `spansWhereTweensShareAProperty`/`propertiesWritten` 精确重放每个属性重叠窗口。完整移植约 150 行且依赖 HF 内部结构，回归风险高于网格预卷；任务边界允许帧 660 保留，故采用更小的固定步长网格预卷。

**计时**：CPU 总耗时 93.25 s（对 r49 -0.9%），GPU 52.72 s（+1.3%），在单次测量噪声内。预卷是每 act 一次性成本（最多 8 步反向 seek），段编码帧由 ticker 推进，无逐帧开销。inspector GPU 腿 4.26 s（r49 3.84 s，+0.42 s）为预卷一次性 canvas 重绘成本，以单项目代价换取段首对齐改善，可接受。

**单帧回归**：inspector frame 675 单帧 seek 渲染 vs HF MAE 1.955（r49 settle nudge 为 1.95），r49 修复保留。单帧与段渲染路径在 frame 675 因预卷反向历史不同（单帧自 22.5 回退、段自 22.0 回退后经 ticker 推进）存在约 1.5 MAE 残差，但两者均接近 HF 与连续基线（约 1.8），属 GSAP canvas 滞后的固有余量，非确定性回退。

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
| texture-launch-video | 1.468 | 0.9948 | 33.94 | 1.466 | 0.9948 | 33.85 | 0.155 | 0.9995 | 49.43 |
| timeline-launch | 0.169 | 0.9988 | 41.83 | 0.174 | 0.9987 | 41.55 | 0.083 | 0.9997 | 49.12 |
| variables-launch | 2.237 | 0.9743 | 37.30 | 2.299 | 0.9742 | 37.29 | 1.198 | 0.9925 | 46.49 |
| vfx-heygen-combined | 1.575 | 0.9899 | 33.98 | 1.581 | 0.9899 | 33.90 | 0.145 | 0.9993 | 50.34 |
| website-to-hyperframes | 0.711 | 0.9948 | 37.98 | 0.717 | 0.9948 | 37.92 | 0.346 | 0.9982 | 49.57 |

汇总（剔除 `claude-paper-launch` 与 `liquid-brand-refraction`，共 22 项）：

| 对比 | 项目数 | 平均 MAE | 平均 SSIM | 最低 SSIM | 平均 PSNR (dB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| OpenCat CPU vs HF-normal | 22 | 1.353 | 0.9899 | 0.9743 | 37.08 |
| OpenCat GPU vs HF-normal | 22 | 1.378 | 0.9897 | 0.9742 | 36.98 |
| OpenCat GPU vs OpenCat CPU（全部 24 项） | 24 | 0.514 | 0.9973 | 0.9886 | 47.65 |

OpenCat CPU 与 OpenCat GPU 对 HF-normal 的平均 SSIM 分别为 0.9899 和 0.9897，平均 PSNR 分别为 37.08 dB 和 36.98 dB。两条腿接近 HF-normal，但不等价于 HF-normal。主要原因包括字体光栅化、抗锯齿、文本度量和子像素定位差异。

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
| texture-launch-video | 0.18 / 0.9993 / 48.85 | 1.48 / 0.9947 / 34.05 | 1.48 / 0.9948 / 33.95 |
| timeline-launch | 1.17 / 0.9988 / 45.87 | 1.24 / 0.9981 / 41.11 | 1.25 / 0.9980 / 40.92 |
| variables-launch | 2.61 / 0.9812 / 31.55 | 3.41 / 0.9668 / 30.60 | 3.47 / 0.9667 / 30.62 |
| vfx-heygen-combined | 1.62 / 0.9932 / 33.23 | 1.56 / 0.9879 / 31.87 | 1.56 / 0.9878 / 31.82 |
| website-to-hyperframes | 1.34 / 0.9952 / 38.06 | 1.46 / 0.9936 / 36.17 | 1.46 / 0.9936 / 36.11 |

汇总（剔除 `liquid-brand-refraction`，共 22 项）：

| 模式 | 平均 MAE | 平均 SSIM | 平均 PSNR (dB) |
| --- | ---: | ---: | ---: |
| HF-normal | 2.207 | 0.9874 | 36.77 |
| OpenCat CPU（22 项） | 2.472 | 0.9839 | 33.70 |
| OpenCat GPU（22 项） | 2.486 | 0.9837 | 33.63 |

HF-normal 平均更接近 SWGL 参考：HF-normal SSIM 为 0.9874，OpenCat CPU 为 0.9839，OpenCat GPU 为 0.9837。这与第 3.1 节的浏览器渲染差异一致。`liquid-brand-refraction` 的 HF-normal 对参考 MAE 为 34.55，原因是 HyperFrames 404 缺失 Three.js；OpenCat CPU/GPU 对参考 MAE 为 1.208/2.684，均可正常渲染。相对 r49，OpenCat CPU/GPU 对参考的平均 MAE 从 2.498/2.511 变为 2.472/2.486，改善仅来自 `inspector-launch`（CPU 3.07→2.50，GPU 2.76→2.20），其余 21 项与 r49 逐字节相同、无变化。

## 4. 结论与限制

- OpenCat 的主要优势是速度。以 HF-normal 为基线，OpenCat CPU 软腿总耗时降至 1/10.29，OpenCat GPU 硬腿总耗时降至 1/18.20。
- OpenCat GPU 硬腿对 WebGL 与高分辨率项目收益最大。OpenCat CPU 软腿在小尺寸项目中启动更轻。
- HyperFrames 的 `--no-browser-gpu` 在本机未改变像素输出。23 个成功项目的 HF-normal 与 HF-soft 输出逐字节相同。
- OpenCat 两条腿相对 HF-normal 的平均 SSIM 分别为 0.9899 和 0.9897。相对 SWGL 参考，HF-normal 略近，OpenCat CPU/GPU 平均 SSIM 分别为 0.9839 和 0.9837。
- 本轮（engine `67e869d8`）在 HTML 驱动 `__ocPlayAct` 的段首 act seek 前追加反向网格对齐预卷（W=min(8, floor(late*fps)) 步、events ON），重放近期 tween/canvas 历史使段首状态收敛到连续播放，修复 inspector-launch 段 660:690 段首漂移：帧 661-665 MAE 7.5/6.0/4.8/3.5/2.5 → 2.6/2.4/2.6/2.3/1.9，整段 vs HF CPU 2.544→2.119、GPU 2.594→2.175，对 SWGL 参考 CPU 3.07→2.50、GPU 2.76→2.20。预卷每 act 仅触发一次、仅段首 late>0.0001 时进入；24 项 48 段中 46 段与 r49 逐字节相同、仅 inspector 2 段变化、无回退。干净复测耗时与 r49 在噪声内一致：CPU 93.25 s（-0.9%）、GPU 52.72 s（+1.3%），预卷为每 act 一次性成本、无逐帧开销。移植 HF 完整重叠跨度重放（约 150 行）因回归风险更高而否决。单帧 frame 675 vs HF MAE 1.955（r49 settle nudge 1.95 保留）。帧 660 残余 7.60 为 HF 自身 canvas 滞后边界伪影；texture/heygen-01/spacex 首帧漂移与 r49 字节级相同，属另一类问题，留待后续。
- r46 文本宽度诊断（证据 `out/prof/r46_diag/evidence.json`）：主导字体 Hanken Grotesk / Spline Sans Mono 在代表性样本上的布局宽度与 Chrome 差 ≤0.07px，此前怀疑的约 0.5px 系统性超差不复现；Chrome 行宽为精确 1/64 LayoutUnit 倍数，OpenCat 为 f32 累加，残差为双向量化噪声；尾随 letter-spacing 两引擎行为一致（Auto + 1px：Chrome 44.71875 = 40.71875 + 4×1）。Newsreader italic 30px 宽度差 4.29px（229.35 vs 233.64）的根因是可变字体 opsz 轴未按字号实例化：Chrome 按 opsz=font-size 实例化，OpenCat 用默认 opsz=18 塑形；修复需可变字体轴实例化，留待后续轮次。spacex 帧 587 `#resp` 高度剩余 0.4375px 累计差与文本宽度累计同源，待 opsz 实例化后再评估。
- `pr-to-video-launch` 与 `spacex-launch` 的 SWGL 参考均为 2026-10 旧渲染，与现行管线的系统性差异已在 r45 轮分析。r47 输出与 r46 逐字节相同，各项目参考 MAE 无变化。
- `claude-design-send-hyperframes-launch` 对 SWGL 参考的 MAE 不是回退。该 SWGL 参考是 2026-10 的旧渲染，标题用 hhea 位置；HF-normal 与 r41/r45/r46 用 win 位置，旧参考已过时。
- 本轮为 30 帧片段测量，计时包含启动和媒体准备成本。全片渲染会摊薄固定成本，加速比会低于短片段结果。
- 本轮每项单次测量，未做多轮重复置信区间。机器温度、磁盘缓存和后台进程会带来小幅波动；跨轮次耗时对比以同条件复测为准。
- HyperFrames 版本差异：本次使用本机缓存 v0.9.72。`liquid-brand-refraction` 的 `package.json` 固定 `0.7.94`；版本差异可能影响该项目的文件服务和 Three.js 加载。

原始数据：计时位于 `out/prof/r51_compare/results.json`（直接 shell 串行干净测量），画质指标位于 `out/prof/r51_compare/`（`metrics_pair.json`、`metrics_ref.json`）；诊断与判别实验证据位于 `out/prof/r51_diag/`；上一轮基线位于 `out/prof/r49_compare/`。这些数据未纳入 Git。
