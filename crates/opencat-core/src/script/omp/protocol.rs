
use std::sync::Arc;

use serde_json::Value as JsonValue;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IsolateWrite {
    pub arg: usize,
    pub idx: u32,
    pub acc: bool,
    pub val: f64,
}

#[derive(Debug, Default)]
pub struct RowOut {
    pub writes: Vec<IsolateWrite>,
    pub ovals: Vec<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharedKind {
    F64 = 0,
    F32 = 1,
    U8Clamped = 2,
    U8 = 3,
    I8 = 4,
    U16 = 5,
    I16 = 6,
    U32 = 7,
    I32 = 8,
}

impl SharedKind {
    pub const ALL: [SharedKind; 9] = [
        Self::F64,
        Self::F32,
        Self::U8Clamped,
        Self::U8,
        Self::I8,
        Self::U16,
        Self::I16,
        Self::U32,
        Self::I32,
    ];

    #[inline]
    pub fn code(self) -> u32 {
        self as u32
    }

    pub fn ts_ctor(self) -> &'static str {
        match self {
            Self::F64 => "Float64Array",
            Self::F32 => "Float32Array",
            Self::U8Clamped => "Uint8ClampedArray",
            Self::U8 => "Uint8Array",
            Self::I8 => "Int8Array",
            Self::U16 => "Uint16Array",
            Self::I16 => "Int16Array",
            Self::U32 => "Uint32Array",
            Self::I32 => "Int32Array",
        }
    }

    pub fn elem_size(self) -> usize {
        match self {
            Self::F64 => 8,
            Self::F32 | Self::U32 | Self::I32 => 4,
            Self::U16 | Self::I16 => 2,
            Self::U8Clamped | Self::U8 | Self::I8 => 1,
        }
    }
}

#[test]
fn shared_kind_wire_table() {
    let names: Vec<_> = SharedKind::ALL.iter().map(|k| k.ts_ctor()).collect();
    assert_eq!(
        names,
        [
            "Float64Array",
            "Float32Array",
            "Uint8ClampedArray",
            "Uint8Array",
            "Int8Array",
            "Uint16Array",
            "Int16Array",
            "Uint32Array",
            "Int32Array"
        ]
    );
    for (i, k) in SharedKind::ALL.iter().enumerate() {
        assert_eq!(k.code(), i as u32);
    }
    let sizes: Vec<_> = SharedKind::ALL.iter().map(|k| k.elem_size()).collect();
    assert_eq!(sizes, [8, 4, 1, 1, 1, 2, 2, 4, 4]);
}

#[derive(Debug, Clone)]
pub struct SharedBuf {
    pub kind: SharedKind,
    pub data: Arc<[u8]>,
}

pub struct FrameEnv {
    pub args_json: Arc<str>,
    pub shared: Arc<[SharedBuf]>,
    pub prng: Arc<[f64]>,
    pub stride: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SlotKind {
    Plain,
    Prng,
    Array,
    ArrayRw,
    Ctx,
}

#[derive(Clone)]
pub struct Bundle {
    pub key: Arc<str>,
    pub src: Arc<str>,
    pub kinds: Arc<[SlotKind]>,
}

pub trait JsWorker {
    fn eval_bundle(&mut self, bundle: &Bundle) -> Result<(), String>;
    fn run_header(&mut self, bundle: &Bundle, env: &FrameEnv) -> Result<Vec<f64>, String>;
    fn run_row(
        &mut self,
        bundle: &Bundle,
        env: &FrameEnv,
        row: usize,
        row_val: f64,
    ) -> Result<RowOut, String>;
}

pub fn build_bundle(ir: &JsonValue) -> Result<Bundle, String> {
    let args = ir
        .get("args")
        .and_then(|v| v.as_array())
        .ok_or("args missing")?;
    let captures = ir
        .get("captures")
        .and_then(|v| v.as_object())
        .unwrap_or(&serde_json::Map::new())
        .clone();
    let mut kinds = Vec::with_capacity(args.len());
    let mut params = Vec::with_capacity(args.len());
    for name in args.iter() {
        let name = name.as_str().ok_or("args item not a string")?;
        let kind = match captures.get(name).and_then(|v| v.as_str()) {
            Some("array") => SlotKind::Array,
            Some("array_rw") => SlotKind::ArrayRw,
            Some("prng") => SlotKind::Prng,
            Some("ctx") => SlotKind::Ctx,
            _ => SlotKind::Plain,
        };
        kinds.push(kind);
        params.push(name.to_string());
    }
    let header = ir
        .get("header")
        .and_then(|v| v.as_str())
        .ok_or("header missing")?;
    let var = ir
        .get("var")
        .and_then(|v| v.as_str())
        .ok_or("var missing")?;
    let body = ir
        .get("body")
        .and_then(|v| v.as_str())
        .ok_or("body missing")?;
    if var.is_empty() {
        return Err("loop var not parsed".into());
    }
    let fns = ir
        .get("fns")
        .and_then(|v| v.as_object())
        .ok_or("fns missing")?;
    let mut fn_src = String::new();
    for (_, src) in fns {
        let src = src.as_str().ok_or("fn src not a string")?;
        fn_src.push_str(src);
        fn_src.push('\n');
    }
    let private = ir
        .get("private")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str())
                .map(|s| format!("let {s};\n"))
                .collect::<String>()
        })
        .unwrap_or_default();
    let mut red_vars: Vec<String> = Vec::new();
    let mut red_init_src = String::new();
    let mut red_emit_src = String::new();
    if let Some(rs) = ir.get("reduction").and_then(|v| v.as_array()) {
        for r in rs {
            let Some(op) = r.get(0).and_then(|v| v.as_str()) else {
                return Err("reduction op missing".into());
            };
            let init = match op {
                "+" => 0.0,
                "*" => 1.0,
                _ => return Err(format!("reduction op `{op}` not supported")),
            };
            let Some(names) = r.get(1).and_then(|v| v.as_array()) else {
                return Err("reduction list missing".into());
            };
            for n in names {
                let Some(n) = n.as_str() else {
                    return Err("reduction name not a string".into());
                };
                let k = red_vars.len();
                red_vars.push(n.to_string());
                red_init_src.push_str(&format!("  {n} = {init};\n"));
                red_emit_src.push_str(&format!(
                    "    __ocSlots[__ocN] = {}; __ocSlots[__ocN + 1] = 0; __ocSlots[__ocN + 2] = 0; __ocSlots[__ocN + 3] = {n}; __ocN += 4;\n",
                    1000 + k,
                ));
            }
        }
    }
    let red_decls = red_vars
        .iter()
        .map(|n| format!("let {n};"))
        .collect::<Vec<_>>()
        .join(" ");
    if !red_vars.is_empty() {
        let need = red_vars.len() * 4;
        red_emit_src.insert_str(
            0,
            &format!(
                "    if (__ocN + {need} > __ocSlots.length) __ocSlotsGrow(__ocN + {need});
"
            ),
        );
    }
    let ctx_names: Vec<&String> = params
        .iter()
        .enumerate()
        .filter(|(i, _)| kinds[*i] == SlotKind::Ctx)
        .map(|(_, n)| n)
        .collect();
    let ctx_shim_src = if ctx_names.is_empty() {
        String::from("  let __ocOvalsBuf = null;\n  let __ocOvalsN = 0;")
    } else {
        r#"  let __ocOvalsBuf = new Float64Array(1 << 13);
  let __ocOvalsN = 0;
  function __ocOvalsGrow(need) {
    let m = __ocOvalsBuf.length;
    while (m < need) m *= 2;
    const t = new Float64Array(m);
    t.set(__ocOvalsBuf.subarray(0, __ocOvalsN));
    __ocOvalsBuf = t;
  }
  function __ocBatchColor(v, out) {
    if (v === undefined || v === null) return false;
    const s = String(v).trim();
    const c0 = s.charCodeAt(0);
    if (c0 === 35) { // '#'
      const hex = s.length === 4 ? s[1] + s[1] + s[2] + s[2] + s[3] + s[3]
        : (s.length === 7 || s.length === 9 ? s.slice(1, 7) : null);
      if (!hex) return false;
      const h = parseInt(hex, 16);
      if (!(h >= 0)) return false;
      const a = s.length === 9 ? parseInt(s.slice(7, 9), 16) : 255;
      if (!(a >= 0)) return false;
      out[0] = (h >> 16) & 255; out[1] = (h >> 8) & 255; out[2] = h & 255; out[3] = a;
      return true;
    }
    if (c0 === 114 && s.length > 10 && s.charCodeAt(1) === 103
      && s.charCodeAt(2) === 98 && s.charCodeAt(3) === 97
      && s.charCodeAt(4) === 40) { // rgba(
      let p = 5;
      const n = s.length;
      for (let k = 0; k < 4; k++) {
        while (p < n && (s.charCodeAt(p) === 32 || s.charCodeAt(p) === 9)) p++;
        const start = p;
        let seenDot = false, fv = 0, frac = 0;
        const scaled = k === 3; // alpha 分量是 0..1
        while (p < n) {
          const ch = s.charCodeAt(p);
          if (ch === (k < 3 ? 44 : 41)) break; // ',' or ')'
          if (ch >= 48 && ch <= 57) { fv = fv * 10 + (ch - 48); if (seenDot) frac += 1; p++; continue; }
          if (ch === 46 && !seenDot) { seenDot = true; p++; continue; }
          return false;
        }
        if (p === start || p >= n) return false;
        const v2 = frac > 0 ? fv / Math.pow(10, frac) : fv;
        if (!(v2 >= 0)) return false;
        out[k] = scaled ? (v2 > 1 ? 255 : Math.round(v2 * 255)) : (v2 > 255 ? 255 : Math.round(v2));
        p++;
      }
      if (p !== n) return false;
      return true;
    }
    return false;
  }
  function __ocCtx() {
    const c = {
      state: { globalAlpha: 1 },
      __ocStyle: "\u0023000000",
      __ocStyleSet: false,
      __ocPend: null,
      __ocPendB: [0, 0, 0],
      __ocColB: [0, 0, 0, 0],
      beginPath() { this.__ocPend = null; },
      arc(x, y, r, a0, a1, ccw) {
        let sweep = a1 - a0;
        const tau = Math.PI * 2;
        if (ccw) { while (sweep > 0) sweep -= tau; while (sweep < -tau) sweep += tau; }
        else { while (sweep < 0) sweep += tau; while (sweep > tau) sweep -= tau; }
        if (!(Math.abs(sweep) >= tau - 1e-6)) throw new Error("omp ctx: non-full-circle arc");
        if (this.__ocPend) throw new Error("omp ctx: second arc without beginPath");
        const p = this.__ocPendB;
        p[0] = x;
        p[1] = y;
        p[2] = r;
        this.__ocPend = p;
      },
      fill() {
        const o = this.__ocPend;
        if (!o) throw new Error("omp ctx: fill without pending oval");
        // 串行语义里 fillStyle 跨迭代继承 = 行间依赖，并行不可复现；要求
        // 本迭代先设色，否则整条循环毒化回退串行（像素与串行一致）。
        if (!this.__ocStyleSet) throw new Error("omp ctx: fill before fillStyle in this iteration");
        this.__ocPend = null;
        const col = this.__ocColB;
        if (!__ocBatchColor(this.__ocStyle, col)) {
          throw new Error("omp ctx: unsupported fillStyle " + this.__ocStyle);
        }
        if (__ocOvalsN + 7 > __ocOvalsBuf.length) __ocOvalsGrow(__ocOvalsN + 7);
        const ob = __ocOvalsBuf;
        const on = __ocOvalsN;
        ob[on] = o[0];
        ob[on + 1] = o[1];
        ob[on + 2] = o[2];
        ob[on + 3] = col[0];
        ob[on + 4] = col[1];
        ob[on + 5] = col[2];
        ob[on + 6] = col[3];
        __ocOvalsN = on + 7;
      },
    };
    Object.defineProperty(c, "fillStyle", {
      get() { return this.__ocStyle; },
      set(v) { this.__ocStyle = v; this.__ocStyleSet = true; },
    });
    // 词表外的诚实失败面（零每-op 拦截开销）：**方法**调用落 plain 对象
    // 缺方法 = TypeError throw → 行错误毒化（免费）；**属性**读得
    // undefined——由 §6 强制双腿对拍兜住（Proxy get/set 陷阱实测
    // inspector 语料 +14ms/帧 ≈ +48% take wall，2026-11-15 否决）。
    return c;
  }"#
        .to_string()
    };
    let dangling_check = match ctx_names.first() {
        Some(n) => format!(
            "    if ({n} && {n}.__ocPend) throw new Error(\"omp ctx: dangling oval at row end\");\n"
        ),
        None => String::new(),
    };
    let rw_slots: Vec<usize> = kinds
        .iter()
        .enumerate()
        .filter(|(_, k)| **k == SlotKind::ArrayRw)
        .map(|(i, _)| i)
        .collect();
    let row_reset = ctx_names
        .iter()
        .map(|n| format!("    {n}.__ocStyleSet = false;\n"))
        .collect::<String>();
    let rw_reset = rw_slots
        .iter()
        .map(|i| {
            let n = &params[*i];
            format!("    {n} = __ocSnap{i}.slice(); {n}.__ocOmpArr = {i}; {n}.__ocSnap = 1;\n")
        })
        .collect::<String>();
    let prng_guard = if kinds.contains(&SlotKind::Prng) {
        r#"    if (__ocPrngBuf !== null && __ocPrngCur !== __ocPrngBuf.length) {
      throw new Error("omp prng: row consumed " + __ocPrngCur + " of " + __ocPrngBuf.length + " presampled values");
    }
"#
        .to_string()
    } else {
        String::new()
    };
    let mut decl_parts: Vec<String> = params
        .iter()
        .enumerate()
        .map(|(i, n)| match kinds[i] {
            SlotKind::Ctx => format!("const {n} = __ocCtx();"),
            _ => format!("let {n};"),
        })
        .collect();
    for i in &rw_slots {
        decl_parts.push(format!("let __ocSnap{i};"));
    }
    if !red_vars.is_empty() {
        decl_parts.push(red_decls);
    }
    let cap_decls = decl_parts.join(" ");
    let mut set_body = Vec::with_capacity(params.len());
    for (i, name) in params.iter().enumerate() {
        let v = format!("v{i}");
        set_body.push(match kinds[i] {
            SlotKind::Prng => format!("  {name} = __ocNext;"),
            SlotKind::Ctx => continue,
            SlotKind::ArrayRw => format!(
                "  {name} = {v};\n  __ocSnap{i} = {name}.slice();\n  {name}.__ocOmpArr = {i}; {name}.__ocSnap = 1;"
            ),
            _ => format!("  {name} = {v};"),
        });
    }
    let set_body = set_body.join("\n");
    let set_params = (0..params.len())
        .map(|i| format!("v{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let src = format!(
        r#"(function () {{
  let __ocPrngBuf = null, __ocPrngCur = 0;
  function __ocNext() {{
    if (__ocPrngCur >= __ocPrngBuf.length) throw new Error("prng overrun");
    return __ocPrngBuf[__ocPrngCur++];
  }}
  let __ocSlots = new Float64Array(1 << 16), __ocN = 0;
  let __ocOut = null;
  function __ocSlotsGrow(need) {{
    let m = __ocSlots.length;
    while (m < need) m *= 2;
    const t = new Float64Array(m);
    t.set(__ocSlots);
    __ocSlots = t;
  }}
  // 写回通道：Set/Acc 落行私有缓冲（copy-in 零字节的另一半——写也不出
  // worker，行末只 flush 每槽终值）。协议锁定帧初值 0（Acc = 0+Σ），
  // 缓冲复现任意 Set/Acc 组合的槽终值，flush 全按 Set 产出（acc=0）。
  // mark 数组去重 + list 保插入序：同槽 4 次合 1，写量缩 4 倍。
  // 缓冲按 (worker, 数组槽) 常驻——按行分配全长 Float64Array + Uint8Array
  // 再丢弃是分配churn大头（222 行/帧 × 全长 10MB 级），行末只按 dirty
  // list 清零（O(脏) 非 O(全长)），Acc 的「帧初值 0」由槽清零保证。
  const __ocBufs = [], __ocMarks = [], __ocLists = [];
  function __ocBuf(a, len) {{
    let b = __ocBufs[a];
    if (!b) {{
      b = __ocBufs[a] = new Float64Array(len);
      __ocMarks[a] = new Uint8Array(len);
      __ocLists[a] = [];
    }}
    return b;
  }}
  function __ocOmpSet(tok, i, v) {{
    const a = tok.__ocOmpArr;
    __ocBuf(a, tok.len !== undefined ? tok.len : tok.length)[i] = v;
    if (!__ocMarks[a][i]) {{ __ocMarks[a][i] = 1; __ocLists[a].push(i); }}
    // rw 槽写穿工作副本（行内 read-after-write = 串行语义）；写-only
    // 令牌无 __ocSnap 标记，跳过。
    if (tok.__ocSnap) tok[i] = v;
  }}
  function __ocOmpAcc(tok, i, v) {{
    const a = tok.__ocOmpArr;
    __ocBuf(a, tok.len !== undefined ? tok.len : tok.length)[i] += v;
    if (!__ocMarks[a][i]) {{ __ocMarks[a][i] = 1; __ocLists[a].push(i); }}
    if (tok.__ocSnap) tok[i] += v;
  }}
{ctx_shim_src}
{fn_src}
  {cap_decls}
  function __ocSetCaps({set_params}) {{
{set_body}
  }}
  function __ocHeader() {{
    const __ocYs = [];
    for ({header}) {{ __ocYs.push({var}); }}
    return __ocYs;
  }}
  function __ocRow({var}) {{
    __ocN = 0;
    __ocOvalsN = 0;
{row_reset}{rw_reset}{private}{red_init_src}{body}
{prng_guard}    for (let __ocA = 0; __ocA < __ocLists.length; __ocA++) {{
      const __ocL = __ocLists[__ocA];
      if (!__ocL) continue;
      const __ocB = __ocBufs[__ocA];
      const __ocMk = __ocMarks[__ocA];
      for (let __ocK = 0; __ocK < __ocL.length; __ocK++) {{
        if (__ocN + 4 > __ocSlots.length) __ocSlotsGrow(__ocN + 4);
        const __ocI = __ocL[__ocK];
        __ocSlots[__ocN] = __ocA;
        __ocSlots[__ocN + 1] = __ocI;
        __ocSlots[__ocN + 2] = 0;
        __ocSlots[__ocN + 3] = __ocB[__ocI];
        __ocN += 4;
        // 槽清零：Acc 的帧初值 0 合同 + mark 复位（O(脏) 非 O(全长)）。
        __ocB[__ocI] = 0;
        __ocMk[__ocI] = 0;
      }}
      __ocL.length = 0;
    }}
{red_emit_src}{dangling_check}    // 行产出 = 单段 Float64Array：头 [n_slots, n_ovals] + slots 四元组
    // + ovals 七元组。一次 copy_contents 跨 API，host 按头分段。
    // out 缓冲按 worker 常驻 grow-only：Rust 侧在同行 worker 的下一次
    // run_row 之前已 copy_contents 完毕（行执行逐 worker 串行），复用安全。
    // 本函数所有模板局部量一律 `__oc` 前缀——行体是插在同一函数作用域里的，
    // 裸名（旧版的 out/a/i/k/buf/need…）会遮蔽用户 capture 与循环变量，
    // 使其变成 TDZ（`Cannot access 'out' before initialization`）。
    const __ocNv = __ocOvalsN;
    const __ocNeed = 2 + __ocN + __ocNv;
    if (!__ocOut || __ocOut.length < __ocNeed) {{
      let m = 1 << 16;
      while (m < __ocNeed) m *= 2;
      __ocOut = new Float64Array(m);
    }}
    const __ocRowOut = __ocOut;
    __ocRowOut[0] = __ocN / 4;
    __ocRowOut[1] = __ocNv / 7;
    if (__ocN > 0) __ocRowOut.set(__ocSlots.subarray(0, __ocN), 2);
    if (__ocNv > 0) __ocRowOut.set(__ocOvalsBuf.subarray(0, __ocNv), 2 + __ocN);
    // subarray 视图：length = 已用量（Rust 侧 copy_contents 只拷已用段）。
    return __ocRowOut.subarray(0, __ocNeed);
  }}
  return {{
    __ocHeader,
    __ocRow,
    __ocSetCaps,
    __ocNext,
    __ocSetPrng(buf) {{ __ocPrngBuf = buf; __ocPrngCur = 0; }},
  }};
}})()"#
    );
    Ok(Bundle {
        key: Arc::from(ir.to_string().as_str()),
        src: Arc::from(src.as_str()),
        kinds: kinds.into(),
    })
}
