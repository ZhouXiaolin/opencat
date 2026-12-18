
use std::path::PathBuf;

const NOTO_SANS_SC: &[u8] = include_bytes!("../../../assets/NotoSansSC-Regular.otf");
const NOTO_COLOR_EMOJI: &[u8] = include_bytes!("../../../assets/NotoColorEmoji.ttf");

pub struct HtmlDefaultFontFace {
    pub family: &'static str,
    pub file: &'static str,
    pub bytes: &'static [u8],
}

pub fn html_default_font_faces() -> Vec<HtmlDefaultFontFace> {
    vec![
        HtmlDefaultFontFace {
            family: "Inter",
            file: "Inter-400.ttf",
            bytes: include_bytes!("../../../assets/Inter-400.ttf"),
        },
        HtmlDefaultFontFace {
            family: "Inter",
            file: "Inter-500.ttf",
            bytes: include_bytes!("../../../assets/Inter-500.ttf"),
        },
        HtmlDefaultFontFace {
            family: "Inter",
            file: "Inter-600.ttf",
            bytes: include_bytes!("../../../assets/Inter-600.ttf"),
        },
        HtmlDefaultFontFace {
            family: "Inter",
            file: "Inter-700.ttf",
            bytes: include_bytes!("../../../assets/Inter-700.ttf"),
        },
        HtmlDefaultFontFace {
            family: "Inter",
            file: "Inter-800.ttf",
            bytes: include_bytes!("../../../assets/Inter-800.ttf"),
        },
        HtmlDefaultFontFace {
            family: "Inter",
            file: "Inter-900.ttf",
            bytes: include_bytes!("../../../assets/Inter-900.ttf"),
        },
        HtmlDefaultFontFace {
            family: "JetBrains Mono",
            file: "JetBrainsMono-Regular.ttf",
            bytes: include_bytes!("../../../assets/JetBrainsMono-Regular.ttf"),
        },
        HtmlDefaultFontFace {
            family: "JetBrains Mono",
            file: "JetBrainsMono-500.ttf",
            bytes: include_bytes!("../../../assets/JetBrainsMono-500.ttf"),
        },
        HtmlDefaultFontFace {
            family: "JetBrains Mono",
            file: "JetBrainsMono-Bold.ttf",
            bytes: include_bytes!("../../../assets/JetBrainsMono-Bold.ttf"),
        },
    ]
}

pub fn engine_default_font_faces() -> Vec<Vec<u8>> {
    vec![NOTO_SANS_SC.to_vec(), NOTO_COLOR_EMOJI.to_vec()]
}

pub fn engine_font_fallback_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/usr/share/fonts"),
        PathBuf::from("/usr/local/share/fonts"),
        PathBuf::from("/System/Library/Fonts"),
        PathBuf::from("/Library/Fonts"),
        PathBuf::from("C:/Windows/Fonts"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        dirs.push(home.join(".fonts"));
        dirs.push(home.join(".local/share/fonts"));
        dirs.push(home.join("Library/Fonts"));
        dirs.push(home.join("AppData/Local/Microsoft/Windows/Fonts"));
    }
    dirs.retain(|dir| dir.is_dir());
    dirs
}

