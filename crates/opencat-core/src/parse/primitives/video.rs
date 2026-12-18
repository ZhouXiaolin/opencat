use crate::style::{NodeStyle, impl_node_style_api};
use crate::{Node, media::VideoFrameTiming};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum VideoSource {
    Path(String),
    Url(String),
}

#[derive(Clone)]
pub struct Video {
    source: VideoSource,
    timing: VideoFrameTiming,
    children: Vec<Node>,
    pub(crate) style: NodeStyle,
}

impl Video {
    pub fn child<T: Into<Node>>(mut self, child: T) -> Self {
        self.children.push(child.into());
        self
    }

    pub fn children_ref(&self) -> &[Node] {
        &self.children
    }

    pub(crate) fn set_children(&mut self, children: Vec<Node>) {
        self.children = children;
    }

    pub fn source(&self) -> &VideoSource {
        &self.source
    }

    pub fn timing(&self) -> VideoFrameTiming {
        self.timing
    }

    pub fn with_timing(mut self, timing: VideoFrameTiming) -> Self {
        self.timing = timing;
        self
    }

    pub fn style_ref(&self) -> &NodeStyle {
        &self.style
    }
}

pub fn video(path: impl Into<String>) -> Video {
    Video {
        source: VideoSource::Path(path.into()),
        timing: VideoFrameTiming::default(),
        children: Vec::new(),
        style: NodeStyle::default(),
    }
}

pub fn video_url(url: impl Into<String>) -> Video {
    Video {
        source: VideoSource::Url(url.into()),
        timing: VideoFrameTiming::default(),
        children: Vec::new(),
        style: NodeStyle::default(),
    }
}

impl_node_style_api!(Video);
