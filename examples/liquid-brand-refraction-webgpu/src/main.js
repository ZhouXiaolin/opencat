// liquid-brand-refraction — 真 WebGPU 迁移（three 0.181.2，源工程
// hyperframes-launches/liquid-brand-refraction/js/liquid-pop-v2.js 的逐行移植）。
//
// 迁移约定（与审核口径一一对应）：
//  1. WebGPURenderer 必须 await init() 且 renderer.backend.isWebGPUBackend === true；
//     forceWebGL 不设置，getFallback 直接 throw（禁止静默 WebGL fallback）。
//  2. WebGL 渲染器的输出链语义按材质逐个复刻：WebGPU 的 tone mapping 与
//     输出 sRGB 编码是整帧 blit（Renderer._getFrameBufferTarget + outputColorTransform
//     quad），不做逐材质 toneMapped。因此全局取 NoToneMapping + LinearSRGB
//     （使 _getFrameBufferTarget 返回 null、画面直出 framebuffer），再对每个
//     材质用 renderOutput(output, ...) 补齐它在 WebGL 下的真实行为：
//       - hero/droplet（MeshPhysicalMaterial, toneMapped:true）:
//           WebGL = ACES tone mapping + linear→sRGB。
//       - wordmark/logo（MeshBasicMaterial, toneMapped:false）:
//           WebGL = 无 tone mapping，仅 linear→sRGB（colorspace_fragment）。
//       - background/prism（raw ShaderMaterial）:
//           WebGL = 裸写 framebuffer，无任何变换 → 不设 outputNode。
//  3. makeLiquidMaterial 的 onBeforeCompile 里有两段注入：`#include <begin_vertex>`
//     中的 simplex 顶点位移，以及同一段里对 objectNormal 的切线差分重算。
//     后者在原 WebGL 里是死代码——内置材质的调用序是
//     beginnormal_vertex → defaultnormal_vertex → normal_vertex(vNormal=…) →
//     begin_vertex，vNormal 在赋值前已算完。生效行为只有「位移」：positionNode
//     = 位移后局部坐标，法线保持几何法线（normalNode 不设）。simplex 数学体经
//     wgslFn 逐行移植（floor 版 mod 保持与 GLSL 完全相同的 IEEE 运算序列；
//     getDisplacement 的 *0.12、m 的四次方、D.wyz=(2,.5,1) 均已逐项对照）。
//     顶点输入直读 positionGeometry/normalGeometry（attribute），避免读入
//     positionNode 赋值后的 positionLocal 造成二次位移。
//  4. prism GLSL3 ShaderMaterial 迁移为 NodeMaterial fragmentNode：
//     flat int varying（WGSL 对 int varying 自动 @interpolate(flat)）、
//     COLOR_0/COLOR_1 归一化 u16 属性、gl_FragCoord 的底边原点语义用
//     screenCoordinate 显式翻回（size.y - y）、8 路视频纹理映射与 frost 平方
//     全部保留。
//  5. wordmark 的 onBeforeCompile uv 擦除 discard 用 maskNode 复刻
//     （uv.x > reveal 即 discard，语义与 map_fragment 注入一致）。
//  6. 模型/几何分段/相机/光照/物理材质参数/全部时间线数学不变。
//  7. hf-seek 驱动契约不变；新增 ready / hf-render-complete 可观测约定供
//     引擎在 WebGPU 异步提交后采集。

import * as THREE from 'three/webgpu';
import { GLTFLoader } from 'three/examples/jsm/loaders/GLTFLoader.js';
import {
  Fn, uniform, vec2, vec3, vec4, int, float, cross,
  uv, attribute, positionGeometry, normalGeometry,
  modelWorldMatrix,
  varying, select, wgslFn, texture, mix,
  screenCoordinate, renderOutput, output,
} from 'three/tsl';

const WIDTH = 1920;
const HEIGHT = 1080;
const DURATION = 6;
const POP_AT = 2.8;
const canvas = document.getElementById("liquid-pop-canvas");
const stage = document.querySelector("[data-composition-id]");
const brand = stage.dataset.brand || "heygen-webgl";
const isHeygenWebgl = brand === "heygen-webgl";
const logoAsset = stage.dataset.logoSrc || "assets/media/heygen-prism-official.svg";
const wordmarkAsset =
  stage.dataset.wordmarkSrc ||
  (isHeygenWebgl ? "assets/media/heygen-wordmark-official.svg" : "assets/media/hyperframes-wordmark-official.svg");

// 资产经 dist/assets/media（构建期指向原始工程 assets 的软链）解析，
// import.meta.url = dist/assets/main.js。
const mediaUrl = (p) => new URL(`media/${p}`, import.meta.url).href;

if (!navigator.gpu) {
  throw new Error("[liquid-webgpu] navigator.gpu 不可用：本工程要求原生 WebGPU，禁止 WebGL 回退");
}

const renderer = new THREE.WebGPURenderer({
  canvas,
  alpha: false,
  antialias: true,
  powerPreference: "high-performance",
  // 静默回退点改为 fail-loud：three 默认 getFallback 会 warn + WebGL2 顶包。
  getFallback: () => {
    throw new Error("[liquid-webgpu] WebGPU 不可用，WebGL fallback 已被禁用（fail-loud）");
  },
});
renderer.setSize(WIDTH, HEIGHT, false);
renderer.setPixelRatio(1);
// 关闭整帧输出变换（见文件头第 2 条），色彩行为逐材质复刻。
renderer.outputColorSpace = THREE.LinearSRGBColorSpace;
renderer.toneMapping = THREE.NoToneMapping;
// 原 js:28 renderer.toneMappingExposure = 1.08。逐材质 renderOutput(…, ACES) 的
// ToneMappingNode 默认 exposureNode = rendererReference('toneMappingExposure')
// （three.webgpu.js:9297,9411），ACES 函数内部 color*exposure/0.6（:38086），
// 与 WebGL tonemapping_pars_fragment 完全同式，此处设值即被读走。
renderer.toneMappingExposure = 1.08;

await renderer.init();
if (renderer.backend.isWebGPUBackend !== true) {
  throw new Error(`[liquid-webgpu] renderer.backend 不是 WebGPUBackend（got ${renderer.backend?.constructor?.name}）`);
}

const scene = new THREE.Scene();
const camera = new THREE.PerspectiveCamera(35, WIDTH / HEIGHT, 0.1, 100);
camera.position.set(0, 0, 7);
camera.lookAt(0, 0, 0);

const textureLoader = new THREE.TextureLoader();
const gltfLoader = new GLTFLoader();
const environmentUrl = mediaUrl("equirect-garden.jpg");
// DOM data-* 路径（assets/media/x.svg）剥掉 assets/ 前缀后相对 dist/assets/ 解析
// → dist/assets/media/x.svg（软链）。此前误替换为 media/ 造成 media/media/ 404。
const logoUrl = new URL(logoAsset.replace(/^assets\//, ""), import.meta.url).href;
const wordmarkUrl = new URL(wordmarkAsset.replace(/^assets\//, ""), import.meta.url).href;
const prismUrl = mediaUrl("heygen-prism.glb");

const [gardenEnvironment, subjectAsset, wordmarkTexture] = await Promise.all([
  textureLoader.loadAsync(environmentUrl),
  isHeygenWebgl ? gltfLoader.loadAsync(prismUrl) : textureLoader.loadAsync(logoUrl),
  textureLoader.loadAsync(wordmarkUrl),
]).catch((err) => {
  throw new Error(
    `[liquid-webgpu] 资产加载失败: ${err?.message || err} — env=${environmentUrl} logo=${logoUrl} prism=${prismUrl} wordmark=${wordmarkUrl}`,
  );
});

gardenEnvironment.mapping = THREE.EquirectangularReflectionMapping;
gardenEnvironment.colorSpace = THREE.SRGBColorSpace;
// equirect→PMREM 在初始化期显式完成（three WebGPU 官方推荐路径）。若交给
// CubeMapNode 在一帧内惰性转换，转换会嵌套在主 canvas pass 内部执行；
// 此时建立的材质管线会取到转换目标的 sampleCount(1)，随后被 4x MSAA 的
// canvas pass 复用，Dawn/wgpu 报 "incompatible sample count" 并把整帧
// encoder 作废。显式预转换不改变最终 IBL 纹理内容（同一个 PMREMGenerator）。
const environmentTarget = new THREE.PMREMGenerator(renderer).fromEquirectangular(gardenEnvironment);
scene.environment = environmentTarget.texture;
if (!isHeygenWebgl) {
  subjectAsset.colorSpace = THREE.SRGBColorSpace;
  subjectAsset.minFilter = THREE.LinearMipmapLinearFilter;
  subjectAsset.magFilter = THREE.LinearFilter;
  subjectAsset.anisotropy = Math.min(8, renderer.getMaxAnisotropy());
}
wordmarkTexture.colorSpace = THREE.SRGBColorSpace;
wordmarkTexture.minFilter = THREE.LinearFilter;
wordmarkTexture.magFilter = THREE.LinearFilter;
wordmarkTexture.anisotropy = Math.min(8, renderer.getMaxAnisotropy());

// ---------------------------------------------------------------- 背景
// 原 ShaderMaterial（toneMapped:false, depthTest/Write:false, raw 写出）。
// raw 语义 = 不设 outputNode，全局输出链已关闭。
const backgroundMaterial = new THREE.NodeMaterial();
backgroundMaterial.depthWrite = false;
backgroundMaterial.depthTest = false;
backgroundMaterial.toneMapped = false; // 记录原语义；WebGPU 全局链已关，留作核对
const uFade = uniform(1);
const bgField = Fn(([p, center, spread]) => {
  const d = p.sub(center).div(spread);
  return d.dot(d).mul(1.7).negate().exp();
});
backgroundMaterial.fragmentNode = Fn(() => {
  const cream = vec3(0.957, 0.949, 0.918);
  const sage = vec3(0.839, 0.898, 0.761);
  const teal = vec3(0.494, 0.714, 0.643);
  const mauve = vec3(0.773, 0.588, 0.643);
  let color = cream;
  // 必须用自由函数 mix(x, y, t)：TSL 的 **方法**形式把接收者追加到参数末尾
  // （MathNode 系：a.mix(b, t) → mix(b, t, a)），链式 .mix() 会把 t 变成
  // 颜色向量，背景塌成近白。OperatorNode 系（add/sub/mul/div）才是前插。
  color = mix(color, sage, bgField(uv(), vec2(0.18, 0.64), vec2(0.42, 0.52)).mul(0.72));
  color = mix(color, teal, bgField(uv(), vec2(0.78, 0.72), vec2(0.36, 0.46)).mul(0.58));
  color = mix(color, mauve, bgField(uv(), vec2(0.72, 0.22), vec2(0.38, 0.38)).mul(0.54));
  // 原片元：color *= 0.985 + vUv.y * 0.035（0.985 需包 float() 才是 Node）
  color = color.mul(float(0.985).add(uv().y.mul(0.035)));
  return vec4(mix(cream, color, uFade), 1.0);
})();
const background = new THREE.Mesh(new THREE.PlaneGeometry(15, 8.5), backgroundMaterial);
background.position.set(0, 0, -3.5);
background.renderOrder = -10;
scene.add(background);

scene.add(new THREE.HemisphereLight(0xffffff, 0x7eb6a4, 2.1));
const keyLight = new THREE.DirectionalLight(0xffffff, 3.4);
keyLight.position.set(-4, 5, 6);
scene.add(keyLight);
const rimLight = new THREE.DirectionalLight(0xc596ff, 2.2);
rimLight.position.set(5, -2, 3);
scene.add(rimLight);

// ------------------------------------------------- simplex 位移（wgsl 移植）
// GLSL 原文见原工程 SIMPLEX_NOISE。mod 用 floor 版逐行对齐
// （x - 289*floor(x/289)，与 GLSL mod 的 IEEE 序列一致）；step/select、
// swizzle 逐项对应。单一 fn 以内联整个 snoise（wgslFn 单函数限制）。
const dispFn = wgslFn(`
  fn liquidDisp( p: vec3<f32>, worldP: vec3<f32>, uTime: f32 ) -> f32 {
    let v = p * 1.5 + vec3<f32>(uTime * 0.4) + worldP * 0.1;
    let Cx = 1.0 / 6.0;
    let Cy = 1.0 / 3.0;
    var i = floor(v + vec3<f32>(dot(v, vec3<f32>(Cy, Cy, Cy))));
    let x0 = v - i + vec3<f32>(dot(i, vec3<f32>(Cx, Cx, Cx)));
    let g = step(vec3<f32>(x0.y, x0.z, x0.x), x0.xyz);
    let l = vec3<f32>(1.0) - g;
    let i1 = min(g.xyz, vec3<f32>(l.z, l.x, l.y));
    let i2 = max(g.xyz, vec3<f32>(l.z, l.x, l.y));
    let x1 = x0 - i1 + vec3<f32>(Cx, Cx, Cx);
    let x2 = x0 - i2 + vec3<f32>(Cy, Cy, Cy);
    // 原 GLSL: vec3 x3 = v - D.yyy（v，不是 x0）
    let x3 = v - vec3<f32>(0.5, 0.5, 0.5);
    i = i - 289.0 * floor(i / 289.0);
    let b0 = vec4<f32>(i.z) + vec4<f32>(0.0, i1.z, i2.z, 1.0);
    let c0 = (b0 * 34.0 + 1.0) * b0;
    let pr0 = c0 - 289.0 * floor(c0 / 289.0);
    let b1 = pr0 + vec4<f32>(i.y) + vec4<f32>(0.0, i1.y, i2.y, 1.0);
    let c1 = (b1 * 34.0 + 1.0) * b1;
    let pr1 = c1 - 289.0 * floor(c1 / 289.0);
    let b2 = pr1 + vec4<f32>(i.x) + vec4<f32>(0.0, i1.x, i2.x, 1.0);
    let c2 = (b2 * 34.0 + 1.0) * b2;
    // 原名 p 与函数参数 p 重名；WGSL 禁止遮蔽，改名 perm
    let perm = c2 - 289.0 * floor(c2 / 289.0);
    let n_ = 0.142857142857;
    let ns = vec3<f32>(n_) * vec3<f32>(2.0, 0.5, 1.0) - vec3<f32>(0.0, 1.0, 0.0);
    let j = perm - 49.0 * floor(perm * (ns.z * ns.z));
    let x_ = floor(j * ns.z);
    let y_ = floor(j - 7.0 * x_);
    let x = x_ * ns.x + vec4<f32>(ns.y);
    let y = y_ * ns.x + vec4<f32>(ns.y);
    let h = 1.0 - abs(x) - abs(y);
    let q0 = vec4<f32>(x.xy, y.xy);
    let q1 = vec4<f32>(x.zw, y.zw);
    let s0 = floor(q0) * 2.0 + 1.0;
    let s1 = floor(q1) * 2.0 + 1.0;
    let sh = select(vec4<f32>(-1.0), vec4<f32>(0.0), h > vec4<f32>(0.0));
    let a0 = q0.xzyw + s0.xzyw * sh.xxyy;
    let a1 = q1.xzyw + s1.xzyw * sh.zzww;
    let gp0 = vec3<f32>(a0.xy, h.x);
    let gp1 = vec3<f32>(a0.zw, h.y);
    let gp2 = vec3<f32>(a1.xy, h.z);
    let gp3 = vec3<f32>(a1.zw, h.w);
    let norm = vec4<f32>(1.79284291400159) - 0.85373472095314 * vec4<f32>(dot(gp0, gp0), dot(gp1, gp1), dot(gp2, gp2), dot(gp3, gp3));
    let rp0 = gp0 * norm.x;
    let rp1 = gp1 * norm.y;
    let rp2 = gp2 * norm.z;
    let rp3 = gp3 * norm.w;
    let m = max(vec4<f32>(0.6) - vec4<f32>(dot(x0, x0), dot(x1, x1), dot(x2, x2), dot(x3, x3)), vec4<f32>(0.0));
    // 原返回体: m *= m; return 42*dot(m*m, …) → 共 4 次方，两处平方缺一不可
    let mm = m * m;
    let grads = vec4<f32>(dot(rp0, x0), dot(rp1, x1), dot(rp2, x2), dot(rp3, x3));
    return 42.0 * dot(mm * mm, grads);
  }
`);

// ---------------------------------------------------------------- liquid 材质
// 原 makeLiquidMaterial：MeshPhysicalMaterial 全参数 + onBeforeCompile 顶点位移
// （其中 objectNormal 重算为死代码，见文件头第 3 条）。positionNode = 位移后
// 局部坐标；normalNode 不设，法线保持几何法线。
function makeLiquidMaterial() {
  const uTime = uniform(0);
  const material = new THREE.MeshPhysicalNodeMaterial({
    color: 0xffffff,
    transmission: 1,
    opacity: 1,
    metalness: 0,
    roughness: 0,
    ior: 1.33,
    thickness: 1.5,
    specularIntensity: 2,
    clearcoat: 1,
    clearcoatRoughness: 0,
    dispersion: 1,
    envMapIntensity: 1.2,
    transparent: true,
    attenuationColor: new THREE.Color(0x88ce7f),
    attenuationDistance: 2,
  });
  // 为每个材质独立求值（uTime 不同），节点树不可跨材质共享可变状态。
  // 输入用 positionGeometry（attribute 直读），不用 positionLocal：positionNode
  // 赋值后 positionLocal 变量被改写，后续节点会读到已位移坐标。
  //
  // **只做位移，不重算法线** —— 原 onBeforeCompile 把 objectNormal 的重新赋值
  // 放在 `#include <begin_vertex>` 里，而 WebGL 内置材质的调用序是
  //   beginnormal_vertex → defaultnormal_vertex → normal_vertex(vNormal=…) → begin_vertex
  // 即 vNormal 在赋值之前就已算完，那段切线差分法线是死代码。实测口径：
  // 原工程的折射/高光用的是未位移的光滑球面法线（参考视频的镜片式折射与
  // 干净的边缘高光即此形状）。此处照抄生效行为：positionNode=位移，
  // normalNode 保持默认（几何法线）。
  const buildNodes = (timeNode) => {
    // 原 getDisplacement(p, worldP) = snoise(p*1.5 + uTime*0.4 + worldP*0.1) * 0.12
    const disp = (p, worldPx) => dispFn(p, worldPx, timeNode).mul(0.12);
    const pos = positionGeometry;
    const n = normalGeometry;
    const worldP = modelWorldMatrix.mul(vec4(pos, 1.0));
    return pos.add(n.mul(disp(pos, worldP.xyz)));
  };
  material.positionNode = buildNodes(uTime);
  // WebGL 语义：toneMapped:true 内置材质 = ACES + linear→sRGB（逐材质、内联）。
  // transmission 无重复变换：WebGPU 侧 getTransmissionSample 采样的是
  // viewportMipTexture（framebuffer 前后向快照，three.webgpu.js:23397-23410），
  // 本工程已关整帧输出变换 → 快照内容为原始线性未 tone map，与 WebGL
  // transmission RT（NoToneMapping、无 sRGB 编码）语义一致；ACES/sRGB 只包
  // 本材质最终输出，求值在 transmission 采样之后。
  material.outputNode = renderOutput(output, THREE.ACESFilmicToneMapping, THREE.SRGBColorSpace);
  material.customProgramCacheKey = () => "liquid-refraction-reference-v2";
  material.userData.uniformState = { uTime };
  return material;
}

const heroMaterial = makeLiquidMaterial();
const dropletMaterial = makeLiquidMaterial();
const hero = new THREE.Mesh(new THREE.SphereGeometry(1.5, 128, 128), heroMaterial);
hero.position.y = 0.1;
hero.renderOrder = 4;
scene.add(hero);

const brandMark = new THREE.Group();
let logoAspect = null;
let refractedLogoPlane = null;
let revealedLogoPlane = null;
let prismMesh = null;
let prismFacetTextures = [];

if (isHeygenWebgl) {
  prismFacetTextures = Array.from({ length: 8 }, (_, index) => {
    const video = document.getElementById(`facet-video-${index}`);
    if (!video) throw new Error(`Missing HeyGen prism facet video ${index + 1}`);
    const texture = new THREE.VideoTexture(video);
    // 原 WebGL 视频强制 RGBA8，棱镜 ShaderMaterial 裸采样且不执行视频 EOTF。
    // NoColorSpace 阻止 TextureNode 自动解码，保留原着色器读取的编码值。
    texture.colorSpace = THREE.NoColorSpace;
    texture.minFilter = THREE.LinearFilter;
    texture.magFilter = THREE.LinearFilter;
    texture.wrapS = THREE.RepeatWrapping;
    texture.wrapT = THREE.RepeatWrapping;
    texture.flipY = true;
    return texture;
  });

  const colorAttr = attribute("color", "vec4");
  const color1Attr = attribute("color_1", "vec4");

  // 顶点期 flat int varying（WGSL 对 int varying 自动 @interpolate(flat)）
  // vVideoId = modelFaceIdToVideoId(int(color_1.r * 255.0))，int() 截断语义保留
  const vVideoId = varying(
    (() => {
      const faceId = color1Attr.r.mul(255.0).toInt();
      let vid = select(faceId.equal(0), int(6), int(0));
      vid = select(faceId.equal(1), int(3), vid);
      vid = select(faceId.equal(2), int(4), vid);
      vid = select(faceId.equal(3), int(1), vid);
      vid = select(faceId.equal(4), int(7), vid);
      vid = select(faceId.equal(5), int(2), vid);
      vid = select(faceId.equal(6), int(5), vid);
      vid = select(faceId.equal(7), int(0), vid);
      return vid;
    })(),
    "vVideoId",
  );

  const vIsMainFace = varying(
    select(
      colorAttr.r.lessThan(0.001).and(colorAttr.g.lessThan(0.001)).and(colorAttr.b.lessThan(0.001)),
      int(1),
      int(0),
    ),
    "vIsMainFace",
  );

  const kCornerColors = [vec3(1.000, 0.678, 0.984), vec3(0.082, 0.824, 0.0), vec3(0.0, 0.765, 1.0)];
  const pickCorner = (idx) =>
    select(idx.equal(int(0)), kCornerColors[0], select(idx.equal(int(1)), kCornerColors[1], kCornerColors[2]));

  const vCornerColor = varying(
    (() => {
      const dominant = select(
        colorAttr.x.greaterThan(colorAttr.y),
        select(colorAttr.x.greaterThan(colorAttr.z), int(0), int(2)),
        select(colorAttr.y.greaterThan(colorAttr.z), int(1), int(2)),
      );
      const idxA = dominant.add(int(2)).mod(int(3));
      const idxB = dominant.add(int(1)).mod(int(3));
      const pickA = pickCorner(idxA);
      const pickB = pickCorner(idxB);
      const invA = pickCorner(int(2).sub(idxA));
      const invB = pickCorner(int(2).sub(idxB));
      let cc = vec3(0.0); // default 分支（原 shader 的 default: return vec3(0.0)）
      cc = select(vVideoId.equal(int(0)), pickA, cc);
      cc = select(vVideoId.equal(int(1)), pickB, cc);
      cc = select(vVideoId.equal(int(2)), pickB, cc);
      cc = select(vVideoId.equal(int(3)), pickA, cc);
      cc = select(vVideoId.equal(int(4)), invA, cc);
      cc = select(vVideoId.equal(int(5)), invB, cc);
      cc = select(vVideoId.equal(int(6)), invB, cc);
      cc = select(vVideoId.equal(int(7)), invA, cc);
      return cc;
    })(),
    "vCornerColor",
  );

  const uResolution = uniform(new THREE.Vector2(WIDTH, HEIGHT));
  const videoTexNodes = prismFacetTextures.map((t) => texture(t));

  const prismMaterial = new THREE.NodeMaterial();
  prismMaterial.depthWrite = true;
  prismMaterial.toneMapped = false; // 原语义记录
  prismMaterial.fragmentNode = Fn(() => {
    const vUvNode = uv();
    const surfaceUv = surfaceUvOf(); // gl_FragCoord 底边原点语义（见下）
    const cornerColor = vCornerColor; // 片元期读到的是插值后的 varying
    const isMain = vIsMainFace;
    const vid = vVideoId;
    let albedo = vec4(0.0);
    albedo = select(vid.equal(int(0)), videoTexNodes[0].sample(surfaceUv), albedo);
    albedo = select(vid.equal(int(1)), videoTexNodes[1].sample(surfaceUv), albedo);
    albedo = select(vid.equal(int(2)), videoTexNodes[2].sample(surfaceUv), albedo);
    albedo = select(vid.equal(int(3)), videoTexNodes[3].sample(surfaceUv), albedo);
    albedo = select(vid.equal(int(4)), videoTexNodes[4].sample(surfaceUv), albedo);
    albedo = select(vid.equal(int(5)), videoTexNodes[5].sample(surfaceUv), albedo);
    albedo = select(vid.equal(int(6)), videoTexNodes[6].sample(surfaceUv), albedo);
    albedo = select(vid.equal(int(7)), videoTexNodes[7].sample(surfaceUv), albedo);
    const dist = vUvNode.sub(vec2(0.5)).length();
    const frostEffect = dist.mul(dist).mul(1.5);
    return vec4(select(isMain.equal(int(1)), albedo.rgb.add(frostEffect), cornerColor), 1.0);
  })();
  // gl_FragCoord 具有底边原点语义；screenCoordinate 是 WebGPU 标准顶边原点，
  // 显式翻回：(x, uResolution.y - y)，保证视频映射方向与原 WebGL 一致。
  function surfaceUvOf() {
    const fragGL = vec2(screenCoordinate.x, uResolution.y.sub(screenCoordinate.y));
    return fragGL.div(uResolution).sub(0.5).div(0.75).add(0.5);
  }

  let sourceMesh = null;
  subjectAsset.scene.traverse((object) => {
    if (!sourceMesh && object.isMesh) sourceMesh = object;
  });
  if (!sourceMesh) throw new Error("HeyGen prism GLB contains no mesh");
  prismMesh = new THREE.Mesh(sourceMesh.geometry, prismMaterial);
  prismMesh.scale.setScalar(0.72);
  prismMesh.rotation.order = "YXZ";
  prismMesh.renderOrder = 1;
  prismMesh.frustumCulled = false;
  brandMark.add(prismMesh);
} else {
  const logoTexture = subjectAsset;
  const logoWidth = logoTexture.image.naturalWidth || logoTexture.image.width || 1;
  const logoHeight = logoTexture.image.naturalHeight || logoTexture.image.height || 1;
  logoAspect = logoWidth / logoHeight;
  const maxLogoExtent = 1.54;
  const planeWidth = logoAspect >= 1 ? maxLogoExtent : maxLogoExtent * logoAspect;
  const planeHeight = logoAspect >= 1 ? maxLogoExtent / logoAspect : maxLogoExtent;
  const makeLogoMaterial = (transparent) => {
    const material = new THREE.MeshBasicNodeMaterial({
      map: logoTexture,
      transparent,
      depthWrite: !transparent,
      alphaTest: transparent ? 0 : 0.02,
      toneMapped: false,
      side: THREE.DoubleSide,
    });
    material.outputNode = renderOutput(output, null, THREE.SRGBColorSpace); // 仅 sRGB 编码
    return material;
  };
  const refractedLogoMaterial = makeLogoMaterial(false);
  const revealedLogoMaterial = makeLogoMaterial(true);
  const logoGeometry = new THREE.PlaneGeometry(planeWidth, planeHeight);
  refractedLogoPlane = new THREE.Mesh(logoGeometry, refractedLogoMaterial);
  revealedLogoPlane = new THREE.Mesh(logoGeometry, revealedLogoMaterial);
  refractedLogoPlane.renderOrder = 1;
  revealedLogoPlane.renderOrder = 2;
  brandMark.add(refractedLogoPlane, revealedLogoPlane);
}
brandMark.position.set(0, 0.02, -0.35);
brandMark.rotation.set(0, 0, 0);
brandMark.scale.set(1, 1, 1);
scene.add(brandMark);

// wordmark：onBeforeCompile 的 uv 擦除 discard → maskNode
// （uv.x > uWordmarkReveal 即 discard，语义同 map_fragment 注入）。
const wordmarkWidth = wordmarkTexture.image.naturalWidth || wordmarkTexture.image.width || 1;
const wordmarkHeight = wordmarkTexture.image.naturalHeight || wordmarkTexture.image.height || 1;
const wordmarkAspect = wordmarkWidth / wordmarkHeight;
const finalWordmarkHeight = isHeygenWebgl ? 0.55 : 0.34;
const uWordmarkReveal = uniform(0);
const wordmarkMaterial = new THREE.MeshBasicNodeMaterial({
  map: wordmarkTexture,
  alphaTest: 0.01,
  depthWrite: true,
  toneMapped: false,
  side: THREE.DoubleSide,
});
// setupDiffuseColor 语义：maskNode 为假即 discard（bool(mask).not().discard()），
// 故 mask = (uv.x <= reveal) 恰好复刻原注入的 `if (vMapUv.x > uWordmarkReveal) discard;`
wordmarkMaterial.maskNode = uv().x.lessThanEqual(uWordmarkReveal);
wordmarkMaterial.outputNode = renderOutput(output, null, THREE.SRGBColorSpace);
wordmarkMaterial.customProgramCacheKey = () => `official-wordmark-wipe-${brand}`;
const wordmarkPlane = new THREE.Mesh(
  new THREE.PlaneGeometry(finalWordmarkHeight * wordmarkAspect, finalWordmarkHeight),
  wordmarkMaterial,
);
wordmarkPlane.position.set(isHeygenWebgl ? 0.35 : 0.45, 0.14, -0.35);
wordmarkPlane.renderOrder = 2;
wordmarkPlane.visible = false;
scene.add(wordmarkPlane);

const droplets = [];
const goldenAngle = THREE.MathUtils.degToRad(137.508);
for (let i = 0; i < 15; i += 1) {
  const radius = 0.1 + 0.025 * (i % 5);
  const angle = THREE.MathUtils.degToRad(12) + i * goldenAngle;
  const ring = 1.72 + 0.16 * (i % 4);
  const y = Math.sin(angle * 1.37) * (1.2 + 0.07 * (i % 3));
  const x = Math.cos(angle) * ring;
  const z = -0.15 + 0.16 * ((i % 5) - 2);
  const base = new THREE.Vector3(x, y + 0.1, z);
  const direction = new THREE.Vector3(x, y * 0.88, 0.08 * ((i % 3) - 1)).normalize();
  const mesh = new THREE.Mesh(new THREE.SphereGeometry(radius, 32, 32), dropletMaterial);
  mesh.position.copy(base);
  mesh.userData = {
    base,
    direction,
    delay: (i % 4) / 30,
    travel: 1.65 + 0.18 * (i % 4),
  };
  mesh.renderOrder = 3;
  droplets.push(mesh);
  scene.add(mesh);
}

const clamp01 = (value) => Math.max(0, Math.min(1, value));
const smooth = (value) => {
  const p = clamp01(value);
  return p * p * (3 - 2 * p);
};
const power3In = (value) => Math.pow(clamp01(value), 3);
const power3Out = (value) => 1 - Math.pow(1 - clamp01(value), 3);
const power4In = (value) => Math.pow(clamp01(value), 4);

function liquidClock(time) {
  if (time <= 2.4) return time;
  if (time <= 2.8) return 2.4;
  if (time <= 3.6) return 2.4 + (time - 2.8);
  return 3.2;
}

function renderAt(rawTime) {
  const time = Math.max(0, Math.min(DURATION, Number(rawTime) || 0));
  const establish = smooth(time / 0.6);
  const pressure = power3In((time - 1.8) / 0.6);
  const rupture = power4In((time - POP_AT) / 0.2);
  const fade = smooth((time - 5.4) / 0.6);

  camera.position.z = THREE.MathUtils.lerp(6.55, 7, establish);
  camera.lookAt(0, 0, 0);

  const heroBaseScale = THREE.MathUtils.lerp(1.08, 1, establish);
  const heroX = heroBaseScale * THREE.MathUtils.lerp(1, 1.1, pressure);
  const heroY = heroBaseScale * THREE.MathUtils.lerp(1, 0.78, pressure);
  const heroPopScale = THREE.MathUtils.lerp(1, 0.02, rupture);
  hero.scale.set(heroX * heroPopScale, heroY * heroPopScale, heroBaseScale * heroPopScale);
  hero.visible = time < 3.02;
  if (refractedLogoPlane && revealedLogoPlane) {
    refractedLogoPlane.visible = time < POP_AT;
    revealedLogoPlane.visible = time >= POP_AT;
  }

  const markEstablishScale = THREE.MathUtils.lerp(0.92, 1, smooth(time / 0.6));
  const markPressureScale = time < 1.8 ? markEstablishScale : THREE.MathUtils.lerp(1, 1.06, pressure);
  let markScaleAtTime = markPressureScale;
  let markRotation = 0;
  let markX = 0;
  if (time >= POP_AT && time < 3.0) {
    const recoil = smooth((time - POP_AT) / 0.2);
    markScaleAtTime = THREE.MathUtils.lerp(1.06, 0.97, recoil);
    markRotation = THREE.MathUtils.degToRad(THREE.MathUtils.lerp(0, 4, recoil));
  } else if (time >= 3.0) {
    const dock = smooth((time - 3.0) / 0.4);
    markScaleAtTime = THREE.MathUtils.lerp(0.97, 0.42, dock);
    markRotation = THREE.MathUtils.degToRad(THREE.MathUtils.lerp(4, 0, dock));
    markX = THREE.MathUtils.lerp(0, -1.15, dock);
  }
  brandMark.scale.setScalar(markScaleAtTime);
  brandMark.position.x = markX;
  brandMark.position.y = THREE.MathUtils.lerp(0.02, 0.14, pressure);
  brandMark.rotation.set(0, 0, markRotation);
  const lockupReveal = smooth((time - 3.0) / 0.4);
  uWordmarkReveal.value = lockupReveal;
  wordmarkPlane.visible = time >= 3.0;
  if (prismMesh) {
    const prismTime = Math.min(time, 2.4);
    const settleProgress = clamp01(prismTime / 2.4);
    const settle = 1 - Math.pow(1 - settleProgress, 5);
    const heroX = 0.139 * Math.PI;
    const heroY = -1.17 * Math.PI;
    prismMesh.rotation.x = heroX + (1 - settle) * 0.22 * Math.PI;
    prismMesh.rotation.y = heroY - (1 - settle) * 3 * Math.PI * 2;
    if (time >= 3.4) {
      prismMesh.rotation.x = heroX;
      prismMesh.rotation.y = heroY + 0.55 * (Math.min(time, 5.4) - 3.4);
    }
    prismMesh.rotation.z = 0;
  }

  for (const droplet of droplets) {
    const { base, direction, delay, travel } = droplet.userData;
    if (time < POP_AT + delay) {
      droplet.position.copy(base);
      droplet.scale.setScalar(THREE.MathUtils.lerp(0.62, 1, smooth((time - 0.6) / 1.2)));
      continue;
    }
    const launch = power3Out((time - POP_AT - delay) / 0.8);
    const settle = smooth((time - 3.6) / 0.8);
    droplet.position.copy(base).addScaledVector(direction, travel * launch * (1 - 0.04 * settle));
    droplet.position.y -= 0.3 * launch * launch + 0.1 * settle;
    droplet.scale.setScalar(THREE.MathUtils.lerp(1, 0.76, launch));
  }

  const shaderTime = liquidClock(time);
  heroMaterial.userData.uniformState.uTime.value = shaderTime;
  dropletMaterial.userData.uniformState.uTime.value = shaderTime;
  uFade.value = 1 - fade;
  canvas.style.opacity = String(1 - fade);
  prismFacetTextures.forEach((texture) => {
    const video = texture.image;
    const injectedFrame = video?.nextElementSibling;
    const hasInjectedFrame =
      injectedFrame?.tagName === "IMG" &&
      injectedFrame.classList.contains("__render_frame__") &&
      injectedFrame.complete &&
      injectedFrame.naturalWidth > 0;
    if (hasInjectedFrame || video?.readyState >= 2) texture.needsUpdate = true;
  });

  renderer.render(scene, camera);
  window.__liquidPopState.lastRenderTime = time;
  window.dispatchEvent(new CustomEvent("hf-render-complete", { detail: { time } }));
}

// 便于引擎等消费方观察：ready 前不派发 hf-seek（three WebGPU 首帧管线需异步 init）。
window.__liquidPopState = {
  ready: true,
  backend: renderer.backend.isWebGPUBackend === true ? "webgpu" : "webgl-fallback(rejected)", // init 失败会先 throw
  brand,
  logoAsset,
  wordmarkAsset,
  logoAspect,
  wordmarkAspect,
  heroSegments: [128, 128],
  satelliteCount: droplets.length,
  material: {
    transmission: heroMaterial.transmission,
    ior: heroMaterial.ior,
    thickness: heroMaterial.thickness,
    specularIntensity: heroMaterial.specularIntensity,
    clearcoat: heroMaterial.clearcoat,
    dispersion: heroMaterial.dispersion,
    envMapIntensity: heroMaterial.envMapIntensity,
  },
  orientation: { scaleSign: [1, 1, 1], eulerDegrees: [0, 0, 0] },
  lastRenderTime: null,
};
window.dispatchEvent(new Event("hf-webgpu-ready"));

window.addEventListener("hf-seek", (event) => renderAt(event.detail.time));

// 验证辅助（不改变引擎路径）：?t=<sec> 单帧；?frame=<idx> 按组合 30fps 单帧；
// ?play=1 浏览器目视播放循环。默认保持与原工程一致的首帧 renderAt(0)。
const params = new URLSearchParams(location.search);
if (params.has("t")) {
  renderAt(parseFloat(params.get("t")));
} else if (params.has("frame")) {
  renderAt(parseInt(params.get("frame"), 10) / 30);
} else if (params.has("play")) {
  let pt = parseFloat(params.get("from") || "0");
  const step = () => {
    renderAt(pt);
    pt = (pt + 1 / 30) % DURATION;
    requestAnimationFrame(step);
  };
  requestAnimationFrame(step);
} else {
  renderAt(window.__hfThreeTime || 0);
}
