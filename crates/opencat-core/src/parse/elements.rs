
use crate::style::NodeStyle;

pub(crate) fn resolve_style_ctx(
    css: Option<&crate::css::CssEngine>,
    class_name: &str,
    inline_style: Option<&str>,
    node_id: &str,
    tag: &str,
    sel_ctx: &crate::css::SelectorContext<'_>,
) -> (NodeStyle, crate::css::CssVars) {
    match css {
        Some(engine) => {
            engine.compute_node_style_ctx(class_name, node_id, tag, sel_ctx, inline_style)
        }
        None => {
            let mut style = NodeStyle {
                id: node_id.to_string(),
                ..NodeStyle::default()
            };
            let mut vars = sel_ctx.inherited_vars.cloned().unwrap_or_default();
            if let Some(text) = inline_style {
                match crate::css::CssEngine::from_css_text("", crate::css::EvalContext::default()) {
                    Ok(engine) => engine.apply_inline_style(
                        &mut style,
                        text,
                        sel_ctx.parent_font_px,
                        &mut vars,
                    ),
                    Err(err) => log::warn!("css: 内联 style 引擎不可用：{err}"),
                }
            }
            (style, vars)
        }
    }
}
