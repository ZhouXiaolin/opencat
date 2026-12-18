use crate::fonts::{FontFamilyIndex, merge_faces_into_db};
use crate::parse::document::DeclaredScript;
use crate::script::ScriptDriver;

pub fn join_scripts(scripts: Vec<String>) -> Option<String> {
    if scripts.is_empty() {
        None
    } else {
        Some(scripts.join("\n"))
    }
}

pub fn script_driver_from_decls(
    scripts: Vec<DeclaredScript>,
) -> anyhow::Result<Option<ScriptDriver>> {
    if scripts.is_empty() {
        return Ok(None);
    }

    let all_inline = scripts
        .iter()
        .all(|s| matches!(s, DeclaredScript::Inline(_)));
    if all_inline {
        let joined = scripts
            .into_iter()
            .map(|s| match s {
                DeclaredScript::Inline(t) => t,
                DeclaredScript::External { .. } => unreachable!(),
            })
            .collect::<Vec<_>>()
            .join("\n");
        return Ok(Some(ScriptDriver::from_source(&joined)?));
    }

    let mut pieces_inline = Vec::new();
    let mut externals = Vec::new();
    for s in scripts {
        match s {
            DeclaredScript::Inline(t) => pieces_inline.push(t),
            DeclaredScript::External { locator } => externals.push(locator),
        }
    }

    if externals.len() == 1 && pieces_inline.is_empty() {
        return Ok(Some(ScriptDriver::from_external(externals.remove(0))));
    }

    Ok(Some(ScriptDriver::from_pieces(pieces_inline, externals)))
}

pub fn build_font_resources(
    base_db: fontdb::Database,
    manifest: &crate::fonts::FontManifest,
    bytes_by_id: &std::collections::HashMap<String, Vec<u8>>,
) -> anyhow::Result<(fontdb::Database, FontFamilyIndex)> {
    merge_faces_into_db(base_db, manifest, bytes_by_id).map_err(|e| anyhow::anyhow!("{e}"))
}
