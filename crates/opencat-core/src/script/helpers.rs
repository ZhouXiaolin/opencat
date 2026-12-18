
use anyhow::anyhow;

use crate::ir::draw_op::ColorU8;
use crate::script::{parse_drrect_coords, parse_image_rect_coords, script_color_from_value};

pub fn script_error(op: &str, message: String) -> anyhow::Error {
    anyhow!("script binding `{op}`: {message}")
}

pub fn parse_color(color: &str, op: &str) -> anyhow::Result<ColorU8> {
    script_color_from_value(color)
        .ok_or_else(|| script_error(op, format!("unsupported color `{color}`")))
}

pub fn parse_image_rect(op: &str, coords: &[f32]) -> anyhow::Result<[f32; 4]> {
    parse_image_rect_coords(coords).ok_or_else(|| {
        script_error(
            op,
            "expected source rect as [x, y, width, height]".to_string(),
        )
    })
}

pub fn parse_drrect(
    op: &str,
    coords: &[f32],
) -> anyhow::Result<(f32, f32, f32, f32, f32, f32, f32, f32, f32, f32)> {
    parse_drrect_coords(coords)
        .ok_or_else(|| script_error(op, "expected 10 coordinate values".to_string()))
}

#[derive(serde::Deserialize, Debug, Clone)]
#[serde(tag = "__opencatShader")]
pub enum ScriptChildSpec {
    #[serde(rename = "image")]
    Image {
        #[serde(rename = "assetId")]
        asset_id: String,
        #[serde(rename = "tileX", default = "default_tile_mode")]
        tile_x: TileModeName,
        #[serde(rename = "tileY", default = "default_tile_mode")]
        tile_y: TileModeName,
    },
    #[serde(rename = "picture")]
    Picture {
        #[serde(rename = "ownerId")]
        owner_id: String,
        #[serde(rename = "tileX", default = "default_tile_mode")]
        _tile_x: TileModeName,
        #[serde(rename = "tileY", default = "default_tile_mode")]
        _tile_y: TileModeName,
    },
    #[serde(rename = "generated")]
    Generated {
        key: String,
        #[serde(rename = "tileX", default = "default_tile_mode")]
        _tile_x: TileModeName,
        #[serde(rename = "tileY", default = "default_tile_mode")]
        _tile_y: TileModeName,
    },
}

#[derive(serde::Deserialize, Debug, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum TileModeName {
    Clamp,
    Repeat,
    Mirror,
    Decal,
}

fn default_tile_mode() -> TileModeName {
    TileModeName::Clamp
}

impl ScriptChildSpec {
    pub fn to_script_child(
        &self,
    ) -> anyhow::Result<crate::ir::draw_types::ScriptRuntimeEffectChild> {
        let child = match self {
            ScriptChildSpec::Image { asset_id, .. } => {
                crate::ir::draw_types::ScriptRuntimeEffectChild::Image(
                    crate::ir::draw_types::ImageRef::Static {
                        asset_id: asset_id.clone(),
                    },
                )
            }
            ScriptChildSpec::Picture { owner_id, .. } => {
                crate::ir::draw_types::ScriptRuntimeEffectChild::PictureSubtree {
                    owner_id: owner_id.clone(),
                }
            }
            ScriptChildSpec::Generated { key, .. } => {
                crate::ir::draw_types::ScriptRuntimeEffectChild::Image(
                    crate::ir::draw_types::ImageRef::Generated {
                        id: crate::ir::GeneratedImageId::from_key(key),
                    },
                )
            }
        };
        Ok(child)
    }
}

pub fn parse_script_children(json: &str) -> Result<Vec<ScriptChildSpec>, anyhow::Error> {
    serde_json::from_str(json).map_err(|e| anyhow::anyhow!("children_json decode: {e}"))
}
