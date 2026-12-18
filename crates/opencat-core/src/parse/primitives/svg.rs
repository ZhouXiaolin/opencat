use std::path::PathBuf;
use std::sync::Arc;

use crate::parse::html::SvgInnerPaintCtx;
use crate::style::{NodeStyle, impl_node_style_api};

#[derive(Clone)]
pub struct Svg {
    pub(crate) src: PathBuf,
    pub(crate) inline: Option<String>,
    pub(crate) width: Option<f32>,
    pub(crate) height: Option<f32>,
    pub(crate) preserve_aspect_ratio: Option<String>,
    pub(crate) inner_paint: Option<Arc<SvgInnerPaintCtx>>,
    pub(crate) style: NodeStyle,
}

impl Svg {
    pub fn src(&self) -> &PathBuf {
        &self.src
    }

    pub fn inline(&self) -> Option<&str> {
        self.inline.as_deref()
    }

    pub fn width(&self) -> Option<f32> {
        self.width
    }

    pub fn height(&self) -> Option<f32> {
        self.height
    }

    pub fn preserve_aspect_ratio(&self) -> Option<&str> {
        self.preserve_aspect_ratio.as_deref()
    }

    pub fn style_ref(&self) -> &NodeStyle {
        &self.style
    }
}

pub fn svg(src: impl Into<PathBuf>) -> Svg {
    Svg {
        src: src.into(),
        inline: None,
        width: None,
        height: None,
        preserve_aspect_ratio: None,
        inner_paint: None,
        style: NodeStyle::default(),
    }
}

impl_node_style_api!(Svg);
