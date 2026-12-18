use crate::style::{NodeStyle, impl_node_style_api};

#[derive(Clone)]
pub struct Path {
    pub(crate) data: String,
    pub(crate) view_box: Option<[f32; 4]>,
    pub(crate) style: NodeStyle,
}

impl Path {
    pub fn data(&self) -> &str {
        &self.data
    }

    pub fn view_box(&self) -> Option<[f32; 4]> {
        self.view_box
    }

    pub fn set_view_box(&mut self, view_box: [f32; 4]) {
        self.view_box = Some(view_box);
    }

    pub fn style_ref(&self) -> &NodeStyle {
        &self.style
    }
}

pub fn path(data: impl Into<String>) -> Path {
    Path {
        data: data.into(),
        view_box: None,
        style: NodeStyle::default(),
    }
}

impl_node_style_api!(Path);
