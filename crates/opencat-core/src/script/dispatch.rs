
use anyhow::{Result, anyhow};
use serde_json::Value;

use crate::for_each_binding;
use crate::ir::draw_op::{ColorF32, DRRectSpec, DrawOp, Radii4, Rect4};
use crate::ir::draw_types::{ImageRef, PaintId, PathOp};
use crate::script::animate::state::random_from_seed;
use crate::script::recorder::{MutationRecorder, MutationStore};
use crate::script::{line_cap_from_name, line_join_from_name, object_fit_from_name};
use crate::text::measure_script_text_width;

trait IntoNodeResult {
    fn into_result(self) -> Result<()>;
}

impl IntoNodeResult for () {
    #[inline]
    fn into_result(self) -> Result<()> {
        Ok(())
    }
}

impl IntoNodeResult for Result<()> {
    #[inline]
    fn into_result(self) -> Result<()> {
        self
    }
}

pub fn dispatch_binding(store: &mut MutationStore, name: &str, args: &[Value]) -> Result<Value> {
    macro_rules! handle {
        (node $rec:ident $id:ident $bn:ident
            ($id_param:ident : &str $(, $p:ident : $t:ty)*) $($body:tt)*) => {{
            if name == stringify!($bn) {
                #[allow(unused_variables)]
                let $rec = &mut *store as &mut dyn MutationRecorder;
                #[allow(unused_variables)]
                let $id_param: &str = args.get(0)
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("{}: missing arg 0 (id: &str)", stringify!($bn)))?;
                let mut __idx: usize = 1;
                $(
                    #[allow(unused_variables)]
                    let $p: $t = serde_json::from_value(
                        args.get(__idx).cloned().unwrap_or(Value::Null),
                    )
                        .map_err(|e| anyhow!("{}: arg {} decode: {}", stringify!($bn), __idx, e))?;
                    __idx += 1;
                )*
                let _ = __idx;
                let mut __call = || -> Result<()> {
                    { $($body)* }.into_result()
                };
                let __r: Result<()> = __call();
                __r.map_err(|e| anyhow!("{}: {}", stringify!($bn), e))?;
                return Ok(Value::Null);
            }
        }};

        (cmd $st:ident $bn:ident ($($p:ident : $t:ty),*) -> $ret:ty $body:block) => {{
            if name == stringify!($bn) {
                let mut __idx: usize = 0;
                $(
                    let $p: $t = serde_json::from_value(
                        args.get(__idx).cloned().unwrap_or(Value::Null),
                    )
                        .map_err(|e| anyhow!("{}: arg {} decode: {}", stringify!($bn), __idx, e))?;
                    __idx += 1;
                )*
                let _ = __idx;
                let $st = &mut *store;
                let mut __call = || -> Result<$ret> { $body };
                let __result: $ret = __call()
                    .map_err(|e| anyhow!("{}: {}", stringify!($bn), e))?;
                return serde_json::to_value(__result)
                    .map_err(|e| anyhow!("{}: encode return: {}", stringify!($bn), e));
            }
        }};

        (qry $st:ident $bn:ident ($($p:ident : $t:ty),*) -> $ret:ty $body:block) => {{
            if name == stringify!($bn) {
                let mut __idx: usize = 0;
                $(
                    let $p: $t = serde_json::from_value(
                        args.get(__idx).cloned().unwrap_or(Value::Null),
                    )
                        .map_err(|e| anyhow!("{}: arg {} decode: {}", stringify!($bn), __idx, e))?;
                    __idx += 1;
                )*
                let _ = __idx;
                let $st = &*store;
                let mut __call = || -> Result<$ret> { $body };
                let __result: $ret = __call()
                    .map_err(|e| anyhow!("{}: {}", stringify!($bn), e))?;
                return serde_json::to_value(__result)
                    .map_err(|e| anyhow!("{}: encode return: {}", stringify!($bn), e));
            }
        }};

        (pure $bn:ident ($($p:ident : $t:ty),*) -> $ret:ty $body:block) => {{
            if name == stringify!($bn) {
                let mut __idx: usize = 0;
                $(
                    let $p: $t = serde_json::from_value(
                        args.get(__idx).cloned().unwrap_or(Value::Null),
                    )
                        .map_err(|e| anyhow!("{}: arg {} decode: {}", stringify!($bn), __idx, e))?;
                    __idx += 1;
                )*
                let _ = __idx;
                let mut __call = || -> Result<$ret> { $body };
                let __result: $ret = __call()
                    .map_err(|e| anyhow!("{}: {}", stringify!($bn), e))?;
                return serde_json::to_value(__result)
                    .map_err(|e| anyhow!("{}: encode return: {}", stringify!($bn), e));
            }
        }};
    }

    for_each_binding!(rec id store handle);

    Err(anyhow!("unknown binding: {name}"))
}

pub fn for_each_binding_name(mut f: impl FnMut(&str)) {
    macro_rules! emit {
        (node $rec:ident $id:ident $bn:ident $($rest:tt)*) => {
            f(stringify!($bn));
        };
        (cmd  $st:ident $bn:ident $($rest:tt)*) => {
            f(stringify!($bn));
        };
        (qry  $st:ident $bn:ident $($rest:tt)*) => {
            f(stringify!($bn));
        };
        (pure $bn:ident $($rest:tt)*) => {
            f(stringify!($bn));
        };
    }
    for_each_binding!(rec id store emit);
}

pub fn binding_shim_js() -> String {
    let mut buf = String::with_capacity(16 * 1024);
    for_each_binding_name(|n| {
        if n == "video_frame_pixels" {
            buf.push_str(
                "globalThis.__video_frame_pixels=function(a,b){\
                 if(typeof globalThis.__opencatVideoFrame==='function'){\
                 return globalThis.__opencatVideoFrame(a,b);}\
                 return __opencatCallNative('video_frame_pixels',Array.from(arguments));};\n",
            );
            return;
        }
        if n == "image_decode_pixels" {
            buf.push_str(
                "globalThis.__image_decode_pixels=function(a){\
                 if(typeof globalThis.__opencatImageDecode==='function'){\
                 return globalThis.__opencatImageDecode(a instanceof Uint8Array?a:new Uint8Array(a));}\
                 return __opencatCallNative('image_decode_pixels',Array.from(arguments));};\n",
            );
            return;
        }
        buf.push_str("globalThis.__");
        buf.push_str(n);
        buf.push_str("=function(){return __opencatCallNative('");
        buf.push_str(n);
        buf.push_str("',Array.from(arguments));};\n");
    });
    buf
}
