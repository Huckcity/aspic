//! Finding a font program for a font that is not embedded.

use super::truetype::{TtFont, u16_at};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

#[cfg(feature = "bundled-fonts")]
mod bundled {
    pub static SANS: [&[u8]; 4] = [
        include_bytes!("../../fonts/LiberationSans-Regular.ttf"),
        include_bytes!("../../fonts/LiberationSans-Bold.ttf"),
        include_bytes!("../../fonts/LiberationSans-Italic.ttf"),
        include_bytes!("../../fonts/LiberationSans-BoldItalic.ttf"),
    ];
    pub static SERIF: [&[u8]; 4] = [
        include_bytes!("../../fonts/LiberationSerif-Regular.ttf"),
        include_bytes!("../../fonts/LiberationSerif-Bold.ttf"),
        include_bytes!("../../fonts/LiberationSerif-Italic.ttf"),
        include_bytes!("../../fonts/LiberationSerif-BoldItalic.ttf"),
    ];
    pub static MONO: [&[u8]; 4] = [
        include_bytes!("../../fonts/LiberationMono-Regular.ttf"),
        include_bytes!("../../fonts/LiberationMono-Bold.ttf"),
        include_bytes!("../../fonts/LiberationMono-Italic.ttf"),
        include_bytes!("../../fonts/LiberationMono-BoldItalic.ttf"),
    ];
    pub static MATH: &[u8] = include_bytes!("../../fonts/NotoSansMath-Regular.ttf");
    pub static SYMBOLS: &[u8] = include_bytes!("../../fonts/NotoSansSymbols2-Regular.ttf");
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Family {
    Sans,
    Serif,
    Mono,
    Symbol,
    Dingbats,
}

/// A loaded font program.
#[derive(Clone)]
pub struct FontProgram {
    pub data: Arc<Vec<u8>>,
    pub origin: String,
}

impl FontProgram {
    pub fn tt(&self) -> Option<TtFont<'_>> {
        TtFont::parse(&self.data)
    }
}

/// Bundled fallback font.
pub fn bundled(family: Family, bold: bool, italic: bool) -> Option<FontProgram> {
    #[cfg(feature = "bundled-fonts")]
    {
        let i = (bold as usize) | ((italic as usize) << 1);
        let (data, name): (&[u8], &str) = match family {
            Family::Sans => (bundled::SANS[i], "Liberation Sans"),
            Family::Serif => (bundled::SERIF[i], "Liberation Serif"),
            Family::Mono => (bundled::MONO[i], "Liberation Mono"),
            Family::Symbol => (bundled::MATH, "Noto Sans Math"),
            Family::Dingbats => (bundled::SYMBOLS, "Noto Sans Symbols 2"),
        };
        Some(FontProgram {
            data: Arc::new(data.to_vec()),
            origin: format!("bundled {name}"),
        })
    }
    #[cfg(not(feature = "bundled-fonts"))]
    {
        let _ = (family, bold, italic);
        None
    }
}

/// Fonts found in directories, by normalised name.
#[derive(Default)]
struct Index {
    by_name: HashMap<String, PathBuf>,
}

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn name_strings(f: &TtFont) -> Vec<(u16, String)> {
    let mut out = Vec::new();
    let Some(t) = f.table(b"name") else {
        return out;
    };
    let count = u16_at(t, 2).unwrap_or(0) as usize;
    let so = u16_at(t, 4).unwrap_or(0) as usize;
    for i in 0..count {
        let r = 6 + i * 12;
        let (Some(pid), Some(nid), Some(len), Some(off)) = (
            u16_at(t, r),
            u16_at(t, r + 6),
            u16_at(t, r + 8),
            u16_at(t, r + 10),
        ) else {
            break;
        };
        if !matches!(nid, 1 | 2 | 4 | 6) {
            continue;
        }
        let Some(raw) = t.get(so + off as usize..so + off as usize + len as usize) else {
            continue;
        };
        let s = if pid == 3 || pid == 0 {
            let u: Vec<u16> = raw
                .chunks(2)
                .filter(|c| c.len() == 2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16_lossy(&u)
        } else {
            String::from_utf8_lossy(raw).into_owned()
        };
        out.push((nid, s));
    }
    out
}

fn scan_dir(dir: &Path, idx: &mut Index, depth: usize) {
    if depth > 6 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            scan_dir(&p, idx, depth + 1);
            continue;
        }
        let ext = p
            .extension()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext != "ttf" {
            continue;
        }
        let Ok(data) = std::fs::read(&p) else {
            continue;
        };
        let Some(f) = TtFont::parse(&data) else {
            continue;
        };
        if !f.has_glyf() {
            continue;
        }
        let names = name_strings(&f);
        let fam = names
            .iter()
            .find(|(n, _)| *n == 1)
            .map(|(_, s)| s.clone())
            .unwrap_or_default();
        let sub = names
            .iter()
            .find(|(n, _)| *n == 2)
            .map(|(_, s)| s.clone())
            .unwrap_or_default();
        for (nid, s) in &names {
            if *nid == 6 || *nid == 4 {
                idx.by_name.entry(norm(s)).or_insert_with(|| p.clone());
            }
        }
        idx.by_name
            .entry(norm(&format!("{fam}{sub}")))
            .or_insert_with(|| p.clone());
        if sub.eq_ignore_ascii_case("regular") {
            idx.by_name.entry(norm(&fam)).or_insert_with(|| p.clone());
        }
    }
}

fn system_dirs() -> Vec<PathBuf> {
    let mut v = vec![
        PathBuf::from("/usr/share/fonts"),
        PathBuf::from("/usr/local/share/fonts"),
        PathBuf::from("/Library/Fonts"),
        PathBuf::from("/System/Library/Fonts"),
        PathBuf::from("C:\\Windows\\Fonts"),
    ];
    if let Some(h) = std::env::var_os("HOME") {
        let h = PathBuf::from(h);
        v.push(h.join(".fonts"));
        v.push(h.join(".local/share/fonts"));
        v.push(h.join("Library/Fonts"));
    }
    if let Some(w) = std::env::var_os("LOCALAPPDATA") {
        v.push(PathBuf::from(w).join("Microsoft\\Windows\\Fonts"));
    }
    v
}

static INDEX: OnceLock<Mutex<HashMap<Vec<PathBuf>, Arc<Index>>>> = OnceLock::new();
static CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<Vec<u8>>>>> = OnceLock::new();

fn index_for(dirs: &[PathBuf]) -> Arc<Index> {
    let m = INDEX.get_or_init(|| Mutex::new(HashMap::new()));
    let mut g = m.lock().unwrap();
    if let Some(i) = g.get(dirs) {
        return i.clone();
    }
    let mut idx = Index::default();
    for d in dirs {
        scan_dir(d, &mut idx, 0);
    }
    let a = Arc::new(idx);
    g.insert(dirs.to_vec(), a.clone());
    a
}

fn load(p: &Path) -> Option<Arc<Vec<u8>>> {
    let m = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut g = m.lock().unwrap();
    if let Some(d) = g.get(p) {
        return Some(d.clone());
    }
    let d = Arc::new(std::fs::read(p).ok()?);
    g.insert(p.to_path_buf(), d.clone());
    Some(d)
}

/// Look a font up by its PDF name in the given directories (and the system's).
pub fn find_named(name: &str, dirs: &[PathBuf], system: bool) -> Option<FontProgram> {
    let mut all = dirs.to_vec();
    if system {
        all.extend(system_dirs());
    }
    if all.is_empty() {
        return None;
    }
    let idx = index_for(&all);
    let base = super::encoding::strip_subset(name);
    let mut keys = vec![norm(base)];
    // "Arial,Bold" -> "Arial Bold"; "ArialMT" -> "Arial"
    let alt = base.replace(',', " ");
    keys.push(norm(&alt));
    let trimmed = base.trim_end_matches("MT").trim_end_matches("PS");
    keys.push(norm(trimmed));
    for k in keys {
        if let Some(p) = idx.by_name.get(&k)
            && let Some(d) = load(p)
        {
            return Some(FontProgram {
                data: d,
                origin: p.display().to_string(),
            });
        }
    }
    None
}
