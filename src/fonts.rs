use ab_glyph::{Font, FontRef};
use egui::FontData;
use std::sync::{Arc, OnceLock};

#[derive(Clone)]
pub struct SharedFont {
    pub name: &'static str,
    pub data: Arc<FontData>,
}

/// Zero-duplication system font store shared by BOTH `egui` and the custom song-change popup.
/// Uses `Arc<egui::FontData>` directly so font bytes are read from disk ONCE and never cloned,
/// and `ab_glyph::FontRef` rasterizes glyphs on demand with ~0 extra heap RAM (eliminating the
/// ~500+ MB eager glyph geometry explosion caused by `fontdue` on CJK fonts).
pub struct FontVault {
    entries: Vec<SharedFont>,
}

static GLOBAL_VAULT: OnceLock<FontVault> = OnceLock::new();

pub fn global_font_vault() -> &'static FontVault {
    GLOBAL_VAULT.get_or_init(FontVault::load_initial)
}

impl FontVault {
    fn load_initial() -> Self {
        let mut entries = Vec::new();

        #[cfg(windows)]
        {
            // Shared once across the entire process (UI + Popup) — covers all global alphabets:
            // - Segoe UI (0.9 MB): Latin, Turkish, Vietnamese, Cyrillic, Greek, Arabic, Hebrew
            // - Microsoft YaHei Light (11.6 MB): Japanese (Hiragana/Katakana/Kanji) + Chinese + CJK brackets
            // - Malgun Gothic Semilight (4.8 MB): Korean (Hangul)
            // - Nirmala UI (5.0 MB): Devanagari (Hindi), Bengali, Tamil, Telugu, Kannada, Malayalam, Sinhala
            // - Leelawadee UI (0.4 MB): Thai, Lao, Khmer
            // - Myanmar Text (0.3 MB): Burmese / Myanmar
            // - Sylfaen (0.3 MB): Georgian, Armenian
            // - Gadugi (0.2 MB): Cherokee, Canadian Aboriginal
            // - Ebrima (1.0 MB): Ethiopic, N'Ko, Tifinagh, Vai
            // - Segoe UI Symbol (2.4 MB): musical & Unicode symbols
            let specs: &[(&'static str, &str, u32)] = &[
                ("win_segoe_ui", r"C:\Windows\Fonts\segoeui.ttf", 0),
                ("win_msyh", r"C:\Windows\Fonts\msyhl.ttc", 0),
                ("win_malgun", r"C:\Windows\Fonts\malgunsl.ttf", 0),
                ("win_nirmala", r"C:\Windows\Fonts\Nirmala.ttc", 0),
                ("win_leelaw", r"C:\Windows\Fonts\LeelawUI.ttf", 0),
                ("win_myanmar", r"C:\Windows\Fonts\mmrtext.ttf", 0),
                ("win_sylfaen", r"C:\Windows\Fonts\sylfaen.ttf", 0),
                ("win_gadugi", r"C:\Windows\Fonts\gadugi.ttf", 0),
                ("win_ebrima", r"C:\Windows\Fonts\ebrima.ttf", 0),
                ("win_segoe_sym", r"C:\Windows\Fonts\seguisym.ttf", 0),
            ];

            for &(name, path, index) in specs {
                if let Ok(bytes) = std::fs::read(path) {
                    if FontRef::try_from_slice_and_index(&bytes, index).is_ok() {
                        let mut fd = FontData::from_owned(bytes);
                        fd.index = index;
                        entries.push(SharedFont {
                            name,
                            data: Arc::new(fd),
                        });
                    }
                }
            }
        }

        Self { entries }
    }

    pub fn entries(&self) -> &[SharedFont] {
        &self.entries
    }

    /// Load a single lightweight bold Latin font (~0.9 MB) for popup headings while
    /// falling back to the shared multi-script `FontVault` for all other scripts.
    pub fn load_bold_primary() -> Option<SharedFont> {
        #[cfg(windows)]
        {
            for path in [r"C:\Windows\Fonts\segoeuib.ttf", r"C:\Windows\Fonts\arialbd.ttf"] {
                if let Ok(bytes) = std::fs::read(path) {
                    if FontRef::try_from_slice_and_index(&bytes, 0).is_ok() {
                        return Some(SharedFont {
                            name: "win_segoe_ui_bold",
                            data: Arc::new(FontData::from_owned(bytes)),
                        });
                    }
                }
            }
        }
        None
    }
}

#[inline]
pub fn font_has_glyph(font: &FontRef<'_>, ch: char) -> bool {
    font.glyph_id(ch).0 != 0
}
