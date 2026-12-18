
pub mod attr {
    macro_rules! protocol_attrs {
        ($($name:ident => $key:literal),* $(,)?) => {
            pub const PROTOCOL_ATTRS: &[(&str, &str)] = &[$((stringify!($name), $key)),*];
            $(
                pub const $name: &str = $key;
            )*
        };
    }

    protocol_attrs! {
        COMPOSITION_ID => "data-composition-id",
        COMPOSITION_SRC => "data-composition-src",
        START => "data-start",
        DURATION => "data-duration",
        WIDTH => "data-width",
        HEIGHT => "data-height",
        FPS => "data-fps",
        MEDIA_START => "data-media-start",
        VOLUME => "data-volume",
        COLOR_MATRIX => "data-color-matrix",
        HIDE_AFTER_END => "data-hide-after-end",
    }
}

pub use attr::PROTOCOL_ATTRS;

pub trait AttrSource {
    fn attr(&self, name: &str) -> Option<&str>;
    fn num(&self, name: &str) -> Option<f64> {
        self.attr(name).and_then(|v| v.trim().parse().ok())
    }
    fn flag(&self, name: &str) -> Option<bool> {
        self.attr(name).map(|v| v.is_empty() || v == "true")
    }
    fn text(&self, name: &str) -> Option<String> {
        self.attr(name)
            .map(str::to_string)
            .filter(|s| !s.is_empty())
    }
}

#[derive(Debug, Default, Clone)]
pub struct ElementProtocol {
    pub composition_id: Option<String>,
    pub composition_src: Option<String>,
    pub start: Option<f64>,
    pub duration: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub fps: Option<f64>,
    pub media_start: Option<f64>,
    pub color_matrix: Option<String>,
    pub hide_after_end: Option<bool>,
}

impl ElementProtocol {
    pub fn read(src: &impl AttrSource) -> Self {
        Self {
            composition_id: src.text(attr::COMPOSITION_ID),
            composition_src: src.text(attr::COMPOSITION_SRC),
            start: src.num(attr::START),
            duration: src.num(attr::DURATION),
            width: src.num(attr::WIDTH),
            height: src.num(attr::HEIGHT),
            fps: src.num(attr::FPS),
            media_start: src.num(attr::MEDIA_START),
            color_matrix: src.text(attr::COLOR_MATRIX),
            hide_after_end: src.flag(attr::HIDE_AFTER_END),
        }
    }
}
