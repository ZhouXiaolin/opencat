use crate::media::VideoFrameTiming;
use crate::style::{NodeStyle, impl_node_style_api};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LottieSource {
    Unset,
    Path(String),
    Url(String),
}

#[derive(Clone)]
pub struct Lottie {
    source: LottieSource,
    timing: VideoFrameTiming,
    pub(crate) style: NodeStyle,
}

impl Lottie {
    pub fn source(&self) -> &LottieSource {
        &self.source
    }

    pub fn timing(&self) -> VideoFrameTiming {
        self.timing
    }

    pub fn with_timing(mut self, timing: VideoFrameTiming) -> Self {
        self.timing = timing;
        self
    }

    pub fn path(mut self, path: impl Into<String>) -> Self {
        self.source = LottieSource::Path(path.into());
        self
    }

    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.source = LottieSource::Url(url.into());
        self
    }

    pub fn style_ref(&self) -> &NodeStyle {
        &self.style
    }
}

impl_node_style_api!(Lottie);

pub fn lottie() -> Lottie {
    Lottie {
        source: LottieSource::Unset,
        timing: VideoFrameTiming::default(),
        style: NodeStyle::default(),
    }
}
