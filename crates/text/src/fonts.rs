//! Font database: bundled fonts (always available, also on the web), the optional craft-fonts
//! Japanese fonts ([`crate::craft_fonts`], when built with `CRAFT_FONTS_DIR`), optional system
//! fonts from platform font directories and the Windows font registry, user-registered font data,
//! and PostScript-name lookup for PSD import.

use std::collections::HashMap;
use std::sync::Arc;

use parley::FontContext;
use parley::fontique::{Blob, Collection, CollectionOptions, FontStyle, GenericFamily, SourceCache};
use skrifa::raw::FileRef;
use skrifa::{MetadataProvider, string::StringId};

/// Family used when a style names no family or an unknown one.
pub const DEFAULT_FAMILY: &str = "Inter";
/// Bundled monospace family.
pub const MONO_FAMILY: &str = "JetBrains Mono";

// The font files are embedded once, here. The UI (`ui-egui` theme) uses these same statics:
// a second `include_bytes!` of the same file elsewhere put a second 1.5 MB copy into the wasm.
pub static INTER_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");
pub static INTER_MEDIUM: &[u8] = include_bytes!("../../../assets/fonts/Inter-Medium.ttf");
pub static INTER_SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf");
pub static JETBRAINS_MONO_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf");

/// Fonts shipped with Photocraft (OFL; licences in `assets/fonts`).
pub static BUNDLED: &[(&str, &[u8])] = &[
    ("Inter-Regular.ttf", INTER_REGULAR),
    ("Inter-Medium.ttf", INTER_MEDIUM),
    ("Inter-SemiBold.ttf", INTER_SEMIBOLD),
    ("JetBrainsMono-Regular.ttf", JETBRAINS_MONO_REGULAR),
];

/// Families tried (if installed) after the requested one, for missing glyphs. The CJK families
/// ([`crate::cjk::families`]) go between these two lists, in the UI locale's script order.
const FALLBACK_CANDIDATES: &[&str] = &["Noto Sans", "Segoe UI", "DejaVu Sans", "Geeza Pro", "Arial Hebrew", "Noto Sans Arabic", "Noto Sans Hebrew"];
/// Broad-coverage and emoji fonts, tried after the CJK script fonts so shared Han characters get
/// the locale's forms instead of Arial Unicode's.
const FALLBACK_LAST: &[&str] = &["Arial Unicode MS", "Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji"];

/// Every fallback family candidate, CJK ordered for `order` (see [`crate::cjk::script_order`]).
pub fn fallback_candidates(order: &[crate::cjk::CjkScript; 4]) -> Vec<&'static str> {
    let mut v = FALLBACK_CANDIDATES.to_vec();
    for s in order {
        // craft-fonts' Japanese fonts (if built in) go ahead of the installed Japanese fonts, in
        // the Japanese slot of the locale order, so shared Han keeps the locale's forms.
        if *s == crate::cjk::CjkScript::Japanese {
            v.extend(crate::craft_fonts::japanese_families());
        }
        v.extend_from_slice(crate::cjk::families(*s));
    }
    v.extend_from_slice(FALLBACK_LAST);
    v
}

/// One face in the database (for font menus).
#[derive(Clone, Debug, PartialEq)]
pub struct FaceInfo {
    pub family: String,
    /// CSS weight (100–900); variable fonts report their default.
    pub weight: f32,
    pub italic: bool,
    /// Variation axes: (tag, min, default, max).
    pub axes: Vec<(String, f32, f32, f32)>,
}

/// Names supplied by a font family. Only the canonical name identifies the family in documents.
#[derive(Clone, Debug)]
pub struct FontFamilyNames {
    pub canonical: String,
    aliases: Vec<FamilyAlias>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FamilyAlias {
    language: String,
    name: String,
}

impl FontFamilyNames {
    /// Font-authored label in the requested UI language, falling back to the canonical name.
    pub fn display_name(&self, locale: &str) -> &str {
        let locale = locale.to_ascii_lowercase();
        let mut best = (0, self.canonical.as_str());
        for alias in &self.aliases {
            let rank = language_match(&locale, &alias.language);
            if rank > best.0 {
                best = (rank, &alias.name);
            }
        }
        best.1
    }

    /// Alternate names from all faces and languages, for search.
    pub fn aliases(&self) -> impl Iterator<Item = &str> {
        self.aliases.iter().map(|alias| alias.name.as_str())
    }
}

fn language_match(locale: &str, language: &str) -> u8 {
    let (locale_base, _) = locale.split_once('-').unwrap_or((locale, ""));
    let (language_base, _) = language.split_once('-').unwrap_or((language, ""));
    if locale_base == "en" || language.is_empty() || locale_base != language_base {
        return 0;
    }
    if locale == language {
        return 4;
    }
    if locale_base == "zh" {
        let script = |tag: &str| {
            tag.split('-').skip(1).find_map(|part| match part {
                "hans" | "cn" | "sg" | "my" => Some(false),
                "hant" | "tw" | "hk" | "mo" => Some(true),
                _ => None,
            })
        };
        match (script(locale), script(language)) {
            (Some(a), Some(b)) if a == b => 3,
            (_, None) => 2,
            _ => 1,
        }
    } else {
        1
    }
}

/// Result of a PostScript-name lookup.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedFont {
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    /// True when the exact face was found; false for a heuristic family guess.
    pub exact: bool,
}

pub struct FontDb {
    pub(crate) fcx: FontContext,
    system_loaded: bool,
    /// PostScript name → (family, weight, italic), filled lazily.
    ps_cache: HashMap<String, Option<ResolvedFont>>,
    fallbacks: Vec<String>,
}

impl Default for FontDb {
    fn default() -> Self {
        Self::new()
    }
}

impl FontDb {
    /// Bundled fonts only (deterministic: used by tests and the web build).
    pub fn new() -> Self {
        let collection = Collection::new(CollectionOptions { shared: false, system_fonts: false });
        let mut db = FontDb {
            fcx: FontContext { collection, source_cache: SourceCache::default() },
            system_loaded: false,
            ps_cache: HashMap::new(),
            fallbacks: Vec::new(),
        };
        for (_, bytes) in BUNDLED {
            db.register_font_data(bytes.to_vec());
        }
        // The optional craft-fonts (empty unless built with CRAFT_FONTS_DIR; always empty on
        // wasm32), before any system font.
        for f in crate::craft_fonts::CRAFT_FONTS.iter().filter(|f| f.is_japanese()) {
            db.register_static_font(f.bytes);
        }
        db.refresh_generics();
        db
    }

    /// Bundled fonts plus the fonts installed on this machine (no-op on the web).
    pub fn with_system_fonts() -> Self {
        let mut db = Self::new();
        db.load_system_fonts();
        db
    }

    /// Loads installed font paths once. Fontique memory-maps the files for rendering when a face
    /// is first used.
    pub fn load_system_fonts(&mut self) {
        if self.system_loaded {
            return;
        }
        self.system_loaded = true;
        #[cfg(not(target_arch = "wasm32"))]
        {
            // One call per file: fontique's directory scan is much slower on large folders.
            let mut files = Vec::new();
            for d in system_font_dirs() {
                collect_font_files(&d, 0, &mut files);
            }
            #[cfg(target_os = "windows")]
            {
                // Local files normally live in the font directories, but Windows also accepts
                // registrations pointing directly to files in other folders.
                let mut seen: std::collections::HashSet<_> = files.iter().map(|path| path.as_os_str().to_ascii_lowercase()).collect();
                files.extend(windows_registered_font_files().filter(|path| seen.insert(path.as_os_str().to_ascii_lowercase())));
            }
            // PingFang (the macOS Chinese UI font) lives outside the font folders.
            if cfg!(target_os = "macos") {
                files.extend(crate::cjk::mac_pingfang());
            }
            for f in files {
                self.fcx.collection.load_fonts_from_paths([f]);
            }
            self.ps_cache.clear();
            self.refresh_generics();
        }
    }

    /// Registers font data (TTF/OTF, or every face of a TTC/OTC). Returns the family names added.
    pub fn register_font_data(&mut self, bytes: Vec<u8>) -> Vec<String> {
        self.register_blob(Blob::new(Arc::new(bytes)))
    }

    /// Registers embedded font data without copying it.
    fn register_static_font(&mut self, bytes: &'static [u8]) -> Vec<String> {
        self.register_blob(Blob::new(Arc::new(bytes)))
    }

    fn register_blob(&mut self, blob: Blob<u8>) -> Vec<String> {
        let added = self.fcx.collection.register_fonts(blob, None);
        let mut names = Vec::new();
        for (id, _) in added {
            if let Some(n) = self.fcx.collection.family_name(id)
                && !names.iter().any(|x: &String| x == n)
            {
                names.push(n.to_string());
            }
        }
        // Deterministic order, user-facing families first: a collection's registration order isn't
        // stable, and macOS ships private UI faces (".Hiragino Kaku Gothic Interface") whose
        // metrics differ from the public family's.
        names.sort_by_key(|n| (is_hidden_family(n), n.to_lowercase()));
        self.ps_cache.clear();
        self.refresh_generics();
        names
    }

    fn refresh_generics(&mut self) {
        let c = &mut self.fcx.collection;
        if let Some(inter) = c.family_id(DEFAULT_FAMILY) {
            for g in [GenericFamily::SansSerif, GenericFamily::Serif, GenericFamily::SystemUi, GenericFamily::UiSansSerif] {
                if c.generic_families(g).next().is_none() {
                    c.set_generic_families(g, std::iter::once(inter));
                }
            }
        }
        if let Some(mono) = c.family_id(MONO_FAMILY) {
            for g in [GenericFamily::Monospace, GenericFamily::UiMonospace] {
                if c.generic_families(g).next().is_none() {
                    c.set_generic_families(g, std::iter::once(mono));
                }
            }
        }
        let order = crate::cjk::ui_script_order();
        self.fallbacks = fallback_candidates(&order).into_iter().filter(|f| c.family_id(f).is_some()).map(str::to_string).collect();
    }

    /// Families available after the requested one (bundled default + installed coverage fonts).
    pub(crate) fn fallback_stack(&self) -> impl Iterator<Item = &str> {
        std::iter::once(DEFAULT_FAMILY).chain(self.fallbacks.iter().map(String::as_str))
    }

    /// All family names, sorted.
    pub fn families(&mut self) -> Vec<String> {
        // Private system faces (a leading '.', e.g. macOS ".SF NS") are hidden, as in Photoshop.
        let mut v: Vec<String> = self.fcx.collection.family_names().filter(|n| !is_hidden_family(n)).map(str::to_string).collect();
        v.sort_by_key(|s| s.to_lowercase());
        v.dedup();
        v
    }

    /// Family display names from OpenType typographic and legacy family records. This catalog is
    /// separate from font resolution and has no effect on shaping or PostScript-name lookup.
    pub fn family_names(&mut self) -> Vec<FontFamilyNames> {
        self.families()
            .into_iter()
            .map(|canonical| {
                let mut aliases = Vec::new();
                if let Some(family) = self.fcx.collection.family_by_name(&canonical) {
                    // Use the default face first so display names stay consistent across styles.
                    let default = family.default_font_index();
                    let faces = family.fonts();
                    for face in faces.get(default).into_iter().chain(faces.iter().enumerate().filter_map(|(i, face)| (i != default).then_some(face))) {
                        // Keep only names. Avoid pinning every installed font in the shaping cache.
                        let Some(blob) = face.load(None) else { continue };
                        let Ok(font) = skrifa::FontRef::from_index(blob.as_ref(), face.index()) else { continue };
                        for id in [StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME] {
                            for record in font.localized_strings(id) {
                                let name = record.to_string();
                                if name.trim().is_empty() || is_hidden_family(&name) {
                                    continue;
                                }
                                let language = record.language().unwrap_or_default().to_ascii_lowercase();
                                let alias = FamilyAlias { language, name };
                                if !aliases.contains(&alias) {
                                    aliases.push(alias);
                                }
                            }
                        }
                    }
                }
                FontFamilyNames { canonical, aliases }
            })
            .collect()
    }

    pub fn has_family(&mut self, name: &str) -> bool {
        self.fcx.collection.family_id(name).is_some()
    }

    /// Faces of a family (weights, italics, variation axes).
    pub fn faces(&mut self, family: &str) -> Vec<FaceInfo> {
        let Some(info) = self.fcx.collection.family_by_name(family) else {
            return Vec::new();
        };
        info.fonts()
            .iter()
            .map(|f| FaceInfo {
                family: info.name().to_string(),
                weight: f.weight().value(),
                italic: !matches!(f.style(), FontStyle::Normal),
                axes: f.axes().iter().map(|a| (a.tag.to_string(), a.min, a.default, a.max)).collect(),
            })
            .collect()
    }

    /// Finds a face by PostScript name (as stored in PSD files): exact match by reading the
    /// `name` table of candidate faces, else a heuristic split (`Arial-BoldMT` → Arial, 700).
    pub fn resolve_postscript(&mut self, ps: &str) -> ResolvedFont {
        if let Some(Some(r)) = self.ps_cache.get(ps) {
            return r.clone();
        }
        let guess = guess_from_postscript(ps);
        let exact = self.find_exact(ps, &guess.family);
        let r = exact.unwrap_or_else(|| {
            // Keep the guessed family only if we have it; otherwise let fallback pick.
            let mut g = guess.clone();
            if !self.has_family(&g.family)
                && let Some(f) = self.families().into_iter().find(|f| f.replace(' ', "").eq_ignore_ascii_case(&g.family.replace(' ', "")))
            {
                g.family = f;
            }
            g
        });
        self.ps_cache.insert(ps.to_string(), Some(r.clone()));
        r
    }

    fn find_exact(&mut self, ps: &str, family_guess: &str) -> Option<ResolvedFont> {
        let first_word = family_guess.split(' ').next().unwrap_or(family_guess).to_lowercase();
        let candidates: Vec<String> = self.families().into_iter().filter(|f| f.to_lowercase().replace(' ', "").starts_with(&first_word)).collect();
        for fam in candidates {
            let Some(info) = self.fcx.collection.family_by_name(&fam) else {
                continue;
            };
            for font in info.fonts() {
                let Some(blob) = font.load(Some(&mut self.fcx.source_cache)) else {
                    continue;
                };
                let Ok(fr) = skrifa::FontRef::from_index(blob.as_ref(), font.index()) else {
                    continue;
                };
                let name = fr.localized_strings(StringId::POSTSCRIPT_NAME).english_or_first().map(|s| s.to_string());
                if name.as_deref() == Some(ps) {
                    return Some(ResolvedFont {
                        family: info.name().to_string(),
                        weight: font.weight().value().round() as u16,
                        italic: !matches!(font.style(), FontStyle::Normal),
                        exact: true,
                    });
                }
            }
        }
        None
    }
}

/// Number of faces in a font file (1 for TTF/OTF, n for TTC/OTC, 0 if unreadable).
pub fn face_count(bytes: &[u8]) -> usize {
    match FileRef::new(bytes) {
        Ok(FileRef::Font(_)) => 1,
        Ok(FileRef::Collection(c)) => c.len() as usize,
        Err(_) => 0,
    }
}

/// Heuristic PostScript-name split: `MyriadPro-BoldIt` → ("Myriad Pro", 700, italic).
pub fn guess_from_postscript(ps: &str) -> ResolvedFont {
    let (fam, style) = ps.split_once('-').unwrap_or((ps, ""));
    let fam = fam.trim_end_matches("MT").trim_end_matches("PS").trim_end_matches("Std").trim_end_matches("Pro");
    let pro = ps.split_once('-').map_or(ps, |p| p.0);
    let suffix = if pro.ends_with("Pro") {
        " Pro"
    } else if pro.ends_with("Std") {
        " Std"
    } else {
        ""
    };
    // Split camel case: "TimesNewRoman" → "Times New Roman".
    let mut family = String::new();
    let chars: Vec<char> = fam.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if i > 0 && c.is_uppercase() && (chars[i - 1].is_lowercase() || chars.get(i + 1).is_some_and(|n| n.is_lowercase()) && chars[i - 1].is_uppercase()) {
            family.push(' ');
        }
        family.push(c);
    }
    family.push_str(suffix);
    let s = style.to_lowercase();
    let weight = if s.contains("thin") || s.contains("hairline") {
        100
    } else if s.contains("extralight") || s.contains("ultralight") {
        200
    } else if s.contains("light") {
        300
    } else if s.contains("medium") {
        500
    } else if s.contains("semibold") || s.contains("demibold") || s.contains("demi") {
        600
    } else if s.contains("extrabold") || s.contains("ultrabold") || s.contains("heavy") {
        800
    } else if s.contains("black") {
        900
    } else if s.contains("bold") {
        700
    } else {
        400
    };
    let italic = s.contains("italic") || s.ends_with("it") || s.contains("oblique");
    ResolvedFont { family: family.trim().to_string(), weight, italic, exact: false }
}

#[cfg(not(target_arch = "wasm32"))]
fn collect_font_files(dir: &std::path::Path, depth: u32, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth < 8 {
                collect_font_files(&p, depth + 1, out);
            }
        } else if supported_font_file(&p) {
            out.push(p);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn supported_font_file(path: &std::path::Path) -> bool {
    path.extension().and_then(|x| x.to_str()).is_some_and(|x| matches!(x.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc" | "otc"))
}

#[cfg(target_os = "windows")]
fn windows_font_path() -> std::path::PathBuf {
    std::env::var_os("WINDIR")
        .or_else(|| std::env::var_os("SystemRoot"))
        .map_or_else(|| std::path::PathBuf::from(r"C:\Windows"), std::path::PathBuf::from)
        .join("Fonts")
}

#[cfg(target_os = "windows")]
fn windows_user_font_path() -> Option<std::path::PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|root| std::path::PathBuf::from(root).join(r"AppData\Local")))
        .map(|local| local.join(r"Microsoft\Windows\Fonts"))
}

#[cfg(target_os = "windows")]
fn windows_registered_font_files() -> impl Iterator<Item = std::path::PathBuf> {
    use windows_registry::{CURRENT_USER, LOCAL_MACHINE};
    const FONTS_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts";
    [(LOCAL_MACHINE, Some(windows_font_path())), (CURRENT_USER, windows_user_font_path())].into_iter().flat_map(|(root, directory)| {
        let paths = root
            .open(FONTS_KEY)
            .and_then(|key| Ok(key.values()?.filter_map(|(_, value)| registry_font_path(&value, directory.as_deref())).collect::<Vec<_>>()));
        paths.unwrap_or_default()
    })
}

#[cfg(target_os = "windows")]
fn registry_font_path(value: &windows_registry::Value, directory: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
    use windows_registry::Type;
    let wide = value.as_wide();
    let path = wide.split(|value| *value == 0).next()?;
    let path = match value.ty() {
        Type::String => OsString::from_wide(path),
        Type::ExpandString => {
            let text = String::from_utf16(path).ok()?;
            let parts = text.split('%');
            if parts.clone().count().is_multiple_of(2) {
                return None;
            }
            let mut result = OsString::new();
            for (index, part) in parts.enumerate() {
                if index % 2 == 0 {
                    result.push(part);
                } else {
                    result.push(std::env::var_os(part)?);
                }
            }
            result
        }
        _ => return None,
    };
    let path = PathBuf::from(path);
    if !supported_font_file(&path) {
        return None;
    }
    if path.is_absolute() {
        Some(path)
    } else if path.file_name() == Some(path.as_os_str()) {
        Some(directory?.join(path))
    } else {
        None
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn system_font_dirs() -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut v = Vec::new();
    if cfg!(target_os = "macos") {
        v.push(PathBuf::from("/System/Library/Fonts"));
        v.push(PathBuf::from("/Library/Fonts"));
        if let Some(h) = &home {
            v.push(h.join("Library/Fonts"));
        }
    } else if !cfg!(target_os = "windows") {
        v.push(PathBuf::from("/usr/share/fonts"));
        v.push(PathBuf::from("/usr/local/share/fonts"));
        // Inside a Flatpak sandbox the host's system and per-user fonts are mounted here
        // (`/usr/share/fonts` is the runtime's own small set). Missing dirs are skipped.
        v.push(PathBuf::from("/run/host/fonts"));
        v.push(PathBuf::from("/run/host/user-fonts"));
        if let Some(d) = std::env::var_os("XDG_DATA_HOME") {
            v.push(PathBuf::from(d).join("fonts"));
        }
        if let Some(h) = &home {
            v.push(h.join(".local/share/fonts"));
            v.push(h.join(".fonts"));
        }
    }
    #[cfg(target_os = "windows")]
    {
        v.push(windows_font_path());
        v.extend(windows_user_font_path());
    }
    v
}

/// A platform-private family (macOS names its UI faces with a leading '.'): never listed or
/// picked by default.
pub fn is_hidden_family(name: &str) -> bool {
    name.starts_with('.')
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    #[test]
    fn family_names_match_requested_chinese_script_and_fall_back_to_the_canonical_id() {
        use super::{FamilyAlias, FontFamilyNames};

        let family = FontFamilyNames {
            canonical: "Example".into(),
            aliases: [("zh-tw", "傳統字體"), ("zh-cn", "简体字体"), ("en-us", "Example")]
                .into_iter()
                .map(|(language, name)| FamilyAlias { language: language.into(), name: name.into() })
                .collect(),
        };
        assert_eq!(family.display_name("zh-Hans"), "简体字体");
        assert_eq!(family.display_name("zh-Hant"), "傳統字體");
        assert_eq!(family.display_name("en"), "Example");
        assert_eq!(family.display_name("ja"), "Example");
        assert_eq!(family.canonical, "Example");
        assert!(family.aliases().any(|name| name == "傳統字體"));
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn installed_simsun_keeps_its_render_id_and_exposes_its_font_authored_chinese_name() {
        let mut fonts = super::FontDb::with_system_fonts();
        if !fonts.has_family("SimSun") {
            return;
        }
        let canonical = fonts.families();
        let resolved = fonts.resolve_postscript("SimSun");
        let catalog = fonts.family_names();
        let family = catalog.iter().find(|font| font.canonical == "SimSun").expect("canonical SimSun in the catalog");
        assert_eq!(family.display_name("zh-Hans"), "宋体");
        assert_eq!(family.display_name("en"), "SimSun");
        assert_eq!(fonts.families(), canonical);
        assert_eq!(fonts.resolve_postscript("SimSun"), resolved);
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn installed_font_registrations_resolve_local_filenames_and_external_paths() {
        use std::path::Path;
        use windows_registry::Value;

        let system = Path::new(r"C:\Windows\Fonts");
        let user = Path::new(r"C:\Users\test\AppData\Local\Microsoft\Windows\Fonts");
        for (record, directory, expected) in [
            ("ARIAL.TTF", Some(system), Some(system.join("ARIAL.TTF"))),
            ("我的字体.otf", Some(user), Some(user.join("我的字体.otf"))),
            (r"D:\Custom\字库.ttc", None, Some(Path::new(r"D:\Custom\字库.ttc").to_path_buf())),
            ("absent-directory.ttf", None, None),
            (r"..\relative.ttf", Some(system), None),
            ("vgaoem.fon", Some(system), None),
        ] {
            assert_eq!(super::registry_font_path(&Value::from(record), directory), expected, "{record}");
        }
        assert_eq!(super::registry_font_path(&Value::from(32_u32), Some(system)), None);
    }

    #[test]
    fn hidden_families_sort_last_and_are_not_listed() {
        assert!(super::is_hidden_family(".Hiragino Kaku Gothic Interface"));
        assert!(!super::is_hidden_family("Hiragino Sans"));
        let mut v = [".Hiragino Kaku Gothic Interface".to_string(), "Hiragino Kaku Gothic ProN".to_string()];
        v.sort_by_key(|n| (super::is_hidden_family(n), n.to_lowercase()));
        assert_eq!(v[0], "Hiragino Kaku Gothic ProN");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn scans_flatpak_host_fonts() {
        let dirs = super::system_font_dirs();
        assert!(dirs.iter().any(|d| d.ends_with("run/host/fonts")));
        assert!(dirs.iter().any(|d| d.ends_with("run/host/user-fonts")));
    }

    /// The bundled UI fonts cover Czech (the `cs` UI language) on their own: every letter with a
    /// diacritic and the Czech quotation marks, so no system fallback font is needed.
    #[test]
    fn bundled_fonts_cover_czech() {
        use skrifa::MetadataProvider;
        let czech = "aábcčdďeéěfghiíjklmnňoópqrřsštťuúůvwxyýzž„“";
        let letters: String = czech.chars().chain(czech.chars().flat_map(char::to_uppercase)).collect();
        for (name, bytes) in super::BUNDLED {
            let font = skrifa::FontRef::new(bytes).expect("bundled font parses");
            let cmap = font.charmap();
            let missing: String = letters.chars().filter(|c| cmap.map(*c).is_none_or(|g| g.to_u32() == 0)).collect();
            assert!(missing.is_empty(), "{name} lacks Czech glyphs: {missing}");
        }
    }

    /// The bundled UI fonts cover French (the `fr` UI language) on their own: every accented
    /// letter, the ligatures, the guillemets and the no-break space used before `: ; ? !`.
    #[test]
    fn bundled_fonts_cover_french() {
        use skrifa::MetadataProvider;
        let french = "àâæçéèêëîïôœùûüÿ";
        let letters: String = french.chars().chain(french.chars().flat_map(char::to_uppercase)).chain("«»\u{a0}’".chars()).collect();
        for (name, bytes) in super::BUNDLED {
            let font = skrifa::FontRef::new(bytes).expect("bundled font parses");
            let cmap = font.charmap();
            let missing: String = letters.chars().filter(|c| cmap.map(*c).is_none_or(|g| g.to_u32() == 0)).collect();
            assert!(missing.is_empty(), "{name} lacks French glyphs: {missing:?}");
        }
    }

    #[test]
    fn missing_font_dirs_are_skipped() {
        let mut files = Vec::new();
        super::collect_font_files(std::path::Path::new("/nonexistent/photocraft/fonts"), 0, &mut files);
        assert!(files.is_empty());
    }
}
