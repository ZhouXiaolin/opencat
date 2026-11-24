// 可重复 bundle 构建：src/ → dist/（标准 HTML，供 opencat render --base-dir dist）。
//
// 用法：node build.mjs
//
// 依赖策略（不安装、不上传）：
//   - three 固定 0.181.2，经 --node-paths 解析到原始工程
//     hyperframes-launches/liquid-brand-refraction/node_modules（其 exports:
//     "./webgpu" → three.webgpu.js，"./tsl" → three.tsl.js；
//     GLTFLoader 内部 import 'three' → three.module.js → three.core.js，
//     与 three.webgpu.js 共享同一 core 实例，无双实例问题）。
//   - esbuild 用本机既有二进制（opencat examples 内 pinned 0.25.12），不下载。
//   - dist/assets/media → 原始工程 assets 的开发期软链（巨量媒体不复制、
//     不入库）；正式产物分发时以实体资产替换该软链即可，路径不变。
import { spawnSync } from "node:child_process";
import { mkdirSync, copyFileSync, readdirSync, lstatSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const ESBUILD = resolve(
  HERE,
  "../../examples/liquid-brand-refraction/node_modules/@esbuild/linux-x64/bin/esbuild",
);
const NODE_PATHS = resolve(
  HERE,
  "../../../hyperframes-launches/liquid-brand-refraction/node_modules",
);
const MEDIA_TARGET = resolve(
  HERE,
  "../../../hyperframes-launches/liquid-brand-refraction/assets",
);

const DIST = join(HERE, "dist");
const DIST_ASSETS = join(DIST, "assets");
mkdirSync(DIST_ASSETS, { recursive: true });

// ---- 版本核验（pinned，不是注释声明）----
const EXPECTED_THREE = "0.181.2";
const EXPECTED_ESBUILD = "0.25.12";
const threePkg = JSON.parse(readFileSync(join(NODE_PATHS, "three", "package.json"), "utf8"));
if (threePkg.version !== EXPECTED_THREE) {
  console.error(`[build] three 版本不符: 期望 ${EXPECTED_THREE}, 实际 ${threePkg.version}（${NODE_PATHS}）`);
  process.exit(1);
}
const esbuildVer = spawnSync(ESBUILD, ["--version"], { encoding: "utf8" });
const esbuildVersion = (esbuildVer.stdout || "").trim();
if (esbuildVer.status !== 0 || esbuildVersion !== EXPECTED_ESBUILD) {
  console.error(`[build] esbuild 版本不符: 期望 ${EXPECTED_ESBUILD}, 实际 ${esbuildVersion || esbuildVer.stderr}`);
  process.exit(1);
}

// 1) bundle：src/main.js → dist/assets/main.js（ESM，含 top-level await）
// esbuild CLI 无 --node-paths 标志，经 NODE_PATH 环境变量注入解析根。
const r = spawnSync(
  ESBUILD,
  [
    join(HERE, "src/main.js"),
    "--bundle",
    "--format=esm",
    "--platform=browser",
    "--target=es2022",
    "--charset=utf8",
    "--legal-comments=inline",
    `--outfile=${DIST_ASSETS}/main.js`,
    "--log-level=info",
  ],
  { stdio: "inherit", env: { ...process.env, NODE_PATH: NODE_PATHS } },
);
if (r.status !== 0) process.exit(r.status ?? 1);

// 2) 入口 HTML：src/index.html → dist/index.html（相对引用不变）
copyFileSync(join(HERE, "src/index.html"), join(DIST, "index.html"));

// 3) 开发期媒体软链（幂等 + 目标核验）：dist/assets/media → 原始 assets
const link = join(DIST_ASSETS, "media");
try {
  const st = lstatSync(link); // 不跟随软链：软链本身存在即复用
  if (!st.isSymbolicLink()) {
    console.error(`[build] ${link} 已存在且不是软链，拒绝覆盖`);
    process.exit(1);
  }
} catch {
  spawnSync("ln", ["-sfn", MEDIA_TARGET, link], { stdio: "inherit" });
}
// 软链真实目标必须与期望 assets 一致，任意旧软链不视为就绪
const linkReal = realpathSync(link);
const targetReal = realpathSync(MEDIA_TARGET);
if (linkReal !== targetReal) {
  console.error(`[build] 媒体软链目标不符: ${link} -> ${linkReal}，期望 ${targetReal}`);
  process.exit(1);
}

// 4) 构建 manifest（实际版本与 realpath 落盘，供静态审核）
const manifest = {
  builtAt: new Date().toISOString(),
  three: { expected: EXPECTED_THREE, actual: threePkg.version, from: realpathSync(join(NODE_PATHS, "three")) },
  esbuild: { expected: EXPECTED_ESBUILD, actual: esbuildVersion, binary: realpathSync(ESBUILD) },
  mediaSymlink: { link, real: linkReal, expected: targetReal },
  entry: join(DIST, "index.html"),
  bundle: join(DIST_ASSETS, "main.js"),
};
writeFileSync(join(HERE, "build-manifest.json"), `${JSON.stringify(manifest, null, 2)}\n`);

const built = readdirSync(DIST_ASSETS).filter((f) => f !== "media");
console.log(`[build] three ${threePkg.version} / esbuild ${esbuildVersion} / media -> ${linkReal}`);
console.log(`[build] dist/ 就绪: index.html, assets/${built.join(", ")}, manifest 已更新`);
console.log(`[build] 渲染入口（示例）: opencat render ${pathToFileURL(join(DIST, "index.html")).href} --base-dir ${DIST} out.mp4`);
