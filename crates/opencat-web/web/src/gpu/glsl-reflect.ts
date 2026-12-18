
import { RealOffscreenCanvas } from '../real-offscreen';

let reflectGl: WebGL2RenderingContext | null = null;
const reflectCache = new Map<string, object>();

function reflectContext(): WebGL2RenderingContext {
  reflectGl ??= (() => {
    const canvas = new RealOffscreenCanvas(4, 4);
    const gl = canvas.getContext('webgl2');
    if (!gl) throw new Error('glsl reflect: webgl2 context failed');
    return gl;
  })();
  return reflectGl;
}

function reflect(vs: string, fs: string): object {
  const gl = reflectContext();
  const cached = reflectCache.get(`${vs}\u{0}${fs}`);
  if (cached) return cached;

  const compile = (ty: number, src: string): WebGLShader => {
    const sh = gl.createShader(ty)!;
    gl.shaderSource(sh, src);
    gl.compileShader(sh);
    if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS)) {
      const log = gl.getShaderInfoLog(sh);
      gl.deleteShader(sh);
      throw new Error(`glsl reflect compile failed: ${log}`);
    }
    return sh;
  };
  const v = compile(gl.VERTEX_SHADER, vs);
  const f = compile(gl.FRAGMENT_SHADER, fs);
  const program = gl.createProgram()!;
  gl.attachShader(program, v);
  gl.attachShader(program, f);
  gl.linkProgram(program);
  gl.deleteShader(v);
  gl.deleteShader(f);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
    const log = gl.getProgramInfoLog(program);
    gl.deleteProgram(program);
    throw new Error(`glsl reflect link failed: ${log}`);
  }

  const uniforms: object[] = [];
  const nUniforms = gl.getProgramParameter(program, gl.ACTIVE_UNIFORMS) as number;
  for (let i = 0; i < nUniforms; i++) {
    const u = gl.getActiveUniform(program, i);
    if (!u) continue;
    uniforms.push({ n: u.name, t: u.type, s: Math.max(1, u.size) });
  }
  const attributes: object[] = [];
  const nAttribs = gl.getProgramParameter(program, gl.ACTIVE_ATTRIBUTES) as number;
  for (let i = 0; i < nAttribs; i++) {
    const a = gl.getActiveAttrib(program, i);
    if (!a) continue;
    const loc = gl.getAttribLocation(program, a.name);
    attributes.push({ n: a.name, t: a.type, s: Math.max(1, a.size), l: loc });
  }
  const blocks: object[] = [];
  for (let i = 0; i < 16; i++) {
    const name = gl.getActiveUniformBlockName(program, i);
    if (name === null || name === undefined || name === '') break;
    blocks.push({ n: name, i });
  }
  gl.deleteProgram(program);
  while (gl.getError() !== gl.NO_ERROR) {}

  const result = { uniforms, attributes, blocks };
  reflectCache.set(`${vs}\u{0}${fs}`, result);
  return result;
}

export function installGlslReflector(): void {
  const g = globalThis as unknown as Record<string, unknown>;
  if (typeof g.__opencatGlslReflect === 'function') return;
  g.__opencatGlslReflect = reflect;
}
