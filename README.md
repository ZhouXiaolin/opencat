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

## 渲染对比

渲染对比只使用 core/engine CLI（`opencat render`）与原始 HyperFrames CLI（`npx --yes hyperframes@0.9.72 render`）。两者渲染同一批 HyperFrames 项目，再对输出视频计算全片 MAE、PSNR 与 SSIM。

```sh
cargo build --release --bin opencat
uv run --with numpy python3 scripts/render-compare.py
```

- 项目来源：`/Users/solaren/Projects/hyperframes-launches` 下全部含 `index.html` 的项目（含 `heygen-apple-motion/` 子目录，共 24 个）。
- 渲染参数：HyperFrames 使用 `--crf 18`；OpenCat 使用默认 H.264 CRF 18（`OC_GPU_PIPELINE=1 OC_ANGLE_GPU=1`）。
- 指标口径：比较只读视频流；按参考视频尺寸与帧率归一化，并截取两者较短帧数。MAE 为 RGB 像素平均绝对误差，PSNR 与 SSIM 由 FFmpeg 计算。
- 结果：`out/render-compare/summary.json`；完整表格见 [docs/render-benchmark/README.md](docs/render-benchmark/README.md)。

## 文档与目录

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)：分层、数据契约、渲染后端与设计不变量。
- [docs/render-benchmark/README.md](docs/render-benchmark/README.md)：全量渲染对比结果。
- `examples/`：可渲染的 HyperFrames 与 WebGL 示例工程。
- `packages/create-opencat/`：Vite + Tailwind 项目脚手架。构建后自动调用 `opencat render`。
- `scripts/`：全量渲染对比脚本。
- `tools/`：ANGLE 运行时目录（`angle-linux/`、`angle-mac/`）与 Skia 预编译包（`skia-binaries/`）。
