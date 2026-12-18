
use crate::script::js_context::JsContext;

pub const NODE_STYLE_RUNTIME: &str = include_str!("node_style.js");
pub const TREE_API_RUNTIME: &str = include_str!("tree_api.js");
pub const CANVAS_API_RUNTIME: &str = include_str!("canvas_api.js");
pub const GL_OPCODES_RUNTIME: &str = include_str!("gl-opcodes.generated.js");
pub const WGPU_OPCODES_RUNTIME: &str = include_str!("wgpu-opcodes.generated.js");
pub const WEBGL_API_RUNTIME: &str = include_str!("webgl_api.js");
pub const WEBGPU_API_RUNTIME: &str = include_str!("webgpu_api.js");
pub const ASSET_API_RUNTIME: &str = include_str!("asset_api.js");
pub const DOM_API_RUNTIME: &str = include_str!("dom_api.js");
pub const CONTEXT2D_RUNTIME: &str = include_str!("context2d.js");

pub const HTML_STD_API_RUNTIME: &str = include_str!("html_std_api.js");
pub const SHARED_API_RUNTIME: &str = include_str!("shared_api.js");
pub const HYPERFRAMES_API_RUNTIME: &str = include_str!("hyperframes_api.js");
pub const DIST_MODULE_RUNTIME: &str = include_str!("dist_module_runtime.js");

pub const ANIMATION_RUNTIME: &str = concat!(
    include_str!("animation/bootstrap.js"),
    "\n",
    include_str!("animation/core.js"),
    "\n",
    include_str!("animation/properties/style_props.js"),
    "\n",
    include_str!("animation/properties/color.js"),
    "\n",
    include_str!("animation/properties/filter.js"),
    "\n",
    include_str!("animation/properties/utils.js"),
);

pub const JS_PLATFORM_SHIM: &str = include_str!("js_platform_shim.js");

pub const VOCAB_RUNTIME: &str = include_str!("protocol-vocab.generated.js");

pub const RUNTIME_MANIFEST: &[(&str, &str)] = &[
    ("vocab", VOCAB_RUNTIME),
    ("node_style", NODE_STYLE_RUNTIME),
    ("canvas", CANVAS_API_RUNTIME),
    ("js_platform", JS_PLATFORM_SHIM),
    ("shared", SHARED_API_RUNTIME),
    ("dom", DOM_API_RUNTIME),
    ("tree", TREE_API_RUNTIME),
    ("context2d", CONTEXT2D_RUNTIME),
    ("gl_opcodes", GL_OPCODES_RUNTIME),
    ("wgpu_opcodes", WGPU_OPCODES_RUNTIME),
    ("webgl", WEBGL_API_RUNTIME),
    ("webgpu", WEBGPU_API_RUNTIME),
    ("asset", ASSET_API_RUNTIME),
    ("animation", ANIMATION_RUNTIME),
    ("hyperframes", HYPERFRAMES_API_RUNTIME),
    ("html_std", HTML_STD_API_RUNTIME),
    ("dist_module", DIST_MODULE_RUNTIME),
];

pub fn install_runtime(ctx: &impl JsContext) -> anyhow::Result<()> {
    for (name, src) in RUNTIME_MANIFEST {
        ctx.eval(src)
            .map_err(|e| anyhow::anyhow!("runtime 段 {name} 安装失败: {e}"))?;
    }
    Ok(())
}
