#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PaintId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PathId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BytesRangeId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EffectId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChildRange {
    pub start: u32,
    pub len: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DrawOpRange {
    pub start_op: u32,
    pub op_len: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SubtreeId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TableRange {
    pub start: u32,
    pub len: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ImageRef {
    Static {
        asset_id: String,
    },
    VideoFrame {
        asset_id: String,
        time_micros: u64,
    },
    Generated {
        id: super::generated_image::GeneratedImageId,
    },
    Encoded {
        data: BytesRangeId,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EffectRef {
    pub hash: u64,
    pub sksl: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ResourceRef {
    StaticImage(String),
    RuntimeEffect(EffectId),
}

#[derive(Clone, Debug, PartialEq)]
pub enum PathOp {
    MoveTo {
        x: f32,
        y: f32,
    },
    LineTo {
        x: f32,
        y: f32,
    },
    QuadTo {
        cx: f32,
        cy: f32,
        x: f32,
        y: f32,
    },
    CubicTo {
        c1x: f32,
        c1y: f32,
        c2x: f32,
        c2y: f32,
        x: f32,
        y: f32,
    },
    Close,
    AddRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    AddRRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
    },
    AddOval {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    AddArc {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        start_angle: f32,
        sweep_angle: f32,
    },
}

impl std::hash::Hash for PathOp {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        match self {
            PathOp::MoveTo { x, y } => {
                0_u8.hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
            }
            PathOp::LineTo { x, y } => {
                1_u8.hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
            }
            PathOp::QuadTo { cx, cy, x, y } => {
                2_u8.hash(state);
                cx.to_bits().hash(state);
                cy.to_bits().hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
            }
            PathOp::CubicTo {
                c1x,
                c1y,
                c2x,
                c2y,
                x,
                y,
            } => {
                3_u8.hash(state);
                c1x.to_bits().hash(state);
                c1y.to_bits().hash(state);
                c2x.to_bits().hash(state);
                c2y.to_bits().hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
            }
            PathOp::Close => {
                4_u8.hash(state);
            }
            PathOp::AddRect {
                x,
                y,
                width,
                height,
            } => {
                5_u8.hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
                width.to_bits().hash(state);
                height.to_bits().hash(state);
            }
            PathOp::AddRRect {
                x,
                y,
                width,
                height,
                radius,
            } => {
                6_u8.hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
                width.to_bits().hash(state);
                height.to_bits().hash(state);
                radius.to_bits().hash(state);
            }
            PathOp::AddOval {
                x,
                y,
                width,
                height,
            } => {
                7_u8.hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
                width.to_bits().hash(state);
                height.to_bits().hash(state);
            }
            PathOp::AddArc {
                x,
                y,
                width,
                height,
                start_angle,
                sweep_angle,
            } => {
                8_u8.hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
                width.to_bits().hash(state);
                height.to_bits().hash(state);
                start_angle.to_bits().hash(state);
                sweep_angle.to_bits().hash(state);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FillType {
    #[default]
    Winding,
    EvenOdd,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EncodedPath {
    pub fill_type: FillType,
    pub ops: Vec<PathOp>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RuntimeEffectChildRef {
    Image(ImageRef),
    Picture(DrawOpRange),
    SubtreePicture(SubtreeId),
    Shader(ShaderSpec),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScriptRuntimeEffectChild {
    Image(ImageRef),
    PictureSubtree { owner_id: String },
}

impl std::hash::Hash for ScriptRuntimeEffectChild {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        match self {
            ScriptRuntimeEffectChild::Image(img) => {
                0_u8.hash(state);
                img.hash(state);
            }
            ScriptRuntimeEffectChild::PictureSubtree { owner_id } => {
                1_u8.hash(state);
                owner_id.hash(state);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShaderSpec {
    pub shader_type: ShaderType,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ShaderType {
    LinearGradient {
        start: (f32, f32),
        end: (f32, f32),
        colors: Vec<(f32, [f32; 4])>,
    },
    RadialGradient {
        center: (f32, f32),
        radius: f32,
        colors: Vec<(f32, [f32; 4])>,
    },
}

impl std::hash::Hash for ShaderType {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        match self {
            ShaderType::LinearGradient { start, end, colors } => {
                0_u8.hash(state);
                start.0.to_bits().hash(state);
                start.1.to_bits().hash(state);
                end.0.to_bits().hash(state);
                end.1.to_bits().hash(state);
                for (stop, rgba) in colors {
                    stop.to_bits().hash(state);
                    for c in rgba {
                        c.to_bits().hash(state);
                    }
                }
            }
            ShaderType::RadialGradient {
                center,
                radius,
                colors,
            } => {
                1_u8.hash(state);
                center.0.to_bits().hash(state);
                center.1.to_bits().hash(state);
                radius.to_bits().hash(state);
                for (stop, rgba) in colors {
                    stop.to_bits().hash(state);
                    for c in rgba {
                        c.to_bits().hash(state);
                    }
                }
            }
        }
    }
}

impl std::hash::Hash for ShaderSpec {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.shader_type.hash(state);
    }
}

impl std::hash::Hash for RuntimeEffectChildRef {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        match self {
            RuntimeEffectChildRef::Image(img) => {
                0_u8.hash(state);
                img.hash(state);
            }
            RuntimeEffectChildRef::Picture(range) => {
                1_u8.hash(state);
                range.hash(state);
            }
            RuntimeEffectChildRef::SubtreePicture(id) => {
                2_u8.hash(state);
                id.hash(state);
            }
            RuntimeEffectChildRef::Shader(spec) => {
                3_u8.hash(state);
                spec.hash(state);
            }
        }
    }
}
