use crate::{
    parse::node::Node,
    parse::primitives::ImageSource,
    style::{NodeStyle, impl_node_style_api},
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CanvasAsset {
    pub asset_id: String,
    pub source: ImageSource,
}

#[derive(Clone)]
pub struct Canvas {
    pub(crate) style: NodeStyle,
    pub(crate) assets: Vec<CanvasAsset>,
    pub(crate) hidden_children: Vec<Node>,
    /// HTML 画布位图尺寸（width/height 属性，缺一侧按规范 300×150 补）。
    /// 绘制坐标在位图空间，渲染时缩放铺满 CSS 盒；`None` =
    /// 绘制坐标即 CSS px。
    pub(crate) bitmap: Option<(f32, f32)>,
}

impl Canvas {
    pub fn style_ref(&self) -> &NodeStyle {
        &self.style
    }

    pub fn assets_ref(&self) -> &[CanvasAsset] {
        &self.assets
    }

    pub fn hidden_child(mut self, child: Node) -> Self {
        self.hidden_children.push(child);
        self
    }

    pub fn hidden_children_ref(&self) -> &[Node] {
        &self.hidden_children
    }

    pub(crate) fn set_hidden_children(&mut self, children: Vec<Node>) {
        self.hidden_children = children;
    }
}

pub fn canvas() -> Canvas {
    Canvas {
        style: NodeStyle::default(),
        assets: Vec::new(),
        hidden_children: Vec::new(),
        bitmap: None,
    }
}

impl_node_style_api!(Canvas);
