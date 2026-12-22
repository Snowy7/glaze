//! `scene.pkg`: the files of a scene in one, uncompressed. A count and a table of paths, offsets
//! and lengths, then the bytes. The layout is known from RePKG (MIT, github.com/notscuffed/repkg).

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};

/// More than any scene has; a damaged count must not reserve memory.
const MOST_FILES: u32 = 65_536;
const LONGEST_PATH: u32 = 4_096;
/// The largest single file taken out of a package.
pub const LARGEST: u64 = 512 << 20;

/// Where each file of a package lies in it.
#[derive(Debug)]
pub struct Package {
    file: PathBuf,
    entries: HashMap<String, (u64, u64)>,
}

impl Package {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = std::io::BufReader::new(File::open(path).with_context(|| format!("opening {}", path.display()))?);
        let size = file.get_ref().metadata()?.len();
        let magic = text(&mut file, 32)?;
        if !magic.starts_with("PKGV") {
            bail!("{} isn't a Wallpaper Engine package", path.display());
        }
        let count = number(&mut file)?;
        if count > MOST_FILES {
            bail!("the package lists {count} files");
        }
        let mut entries = HashMap::new();
        for _ in 0..count {
            let name = text(&mut file, LONGEST_PATH)?;
            let (at, length) = (number(&mut file)?, number(&mut file)?);
            entries.insert(key(&name), (u64::from(at), u64::from(length)));
        }
        let data = file.stream_position()?;
        for (at, length) in entries.values_mut() {
            *at += data;
            if *at + *length > size {
                bail!("the package is cut short");
            }
        }
        Ok(Self { file: path.to_owned(), entries })
    }

    fn read(&self, name: &str) -> Option<Result<Vec<u8>>> {
        let &(at, length) = self.entries.get(&key(name))?;
        Some((|| {
            if length > LARGEST {
                bail!("{name} is too large");
            }
            let mut file = File::open(&self.file)?;
            file.seek(SeekFrom::Start(at))?;
            let mut bytes = vec![0; length as usize];
            file.read_exact(&mut bytes)?;
            Ok(bytes)
        })())
    }
}

/// Paths are compared as Windows does.
fn key(name: &str) -> String {
    name.replace('\\', "/").to_lowercase()
}

fn number(file: &mut impl Read) -> Result<u32> {
    let mut bytes = [0; 4];
    file.read_exact(&mut bytes).context("the package is cut short")?;
    Ok(u32::from_le_bytes(bytes))
}

fn text(file: &mut impl Read, longest: u32) -> Result<String> {
    let length = number(file)?;
    if length > longest {
        bail!("the package is damaged");
    }
    let mut bytes = vec![0; length as usize];
    file.read_exact(&mut bytes).context("the package is cut short")?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// `name` below `dir`, unless it leads out of it.
pub fn inside(dir: &Path, name: &str) -> Option<PathBuf> {
    let path = Path::new(name);
    let stays = path.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    (stays && !name.is_empty()).then(|| dir.join(path))
}

/// The files a scene can name: its package's, those lying beside it, and Wallpaper Engine's own
/// when that is installed.
pub struct Files {
    package: Option<Package>,
    dirs: Vec<PathBuf>,
}

impl Files {
    pub fn of(dir: &Path, assets: Option<&Path>) -> Result<Self> {
        let package = dir.join("scene.pkg");
        Ok(Self {
            package: package.is_file().then(|| Package::open(&package)).transpose()?,
            dirs: std::iter::once(dir).chain(assets).map(Path::to_owned).collect(),
        })
    }

    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        if let Some(found) = self.package.as_ref().and_then(|p| p.read(name)) {
            return found;
        }
        let found = self.dirs.iter().filter_map(|dir| inside(dir, name)).find(|path| path.is_file());
        let path = found.with_context(|| format!("{name} is missing"))?;
        if path.metadata()?.len() > LARGEST {
            bail!("{name} is too large");
        }
        std::fs::read(&path).with_context(|| format!("reading {}", path.display()))
    }

    pub fn json(&self, name: &str) -> Result<serde_json::Value> {
        parse(&self.read(name)?).with_context(|| format!("in {name}"))
    }
}

/// JSON as Wallpaper Engine writes it, sometimes with a byte-order mark.
pub fn parse(bytes: &[u8]) -> Result<serde_json::Value> {
    Ok(serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes))?)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A package with `files` in it.
    pub fn pack(files: &[(&str, &[u8])]) -> Vec<u8> {
        let text = |out: &mut Vec<u8>, s: &str| {
            out.extend((s.len() as u32).to_le_bytes());
            out.extend(s.as_bytes());
        };
        let mut out = Vec::new();
        text(&mut out, "PKGV0019");
        out.extend((files.len() as u32).to_le_bytes());
        let mut at = 0u32;
        for (name, bytes) in files {
            text(&mut out, name);
            out.extend(at.to_le_bytes());
            out.extend((bytes.len() as u32).to_le_bytes());
            at += bytes.len() as u32;
        }
        for (_, bytes) in files {
            out.extend(*bytes);
        }
        out
    }

    #[test]
    fn files_come_from_the_package_then_the_folder_and_never_from_outside() {
        let dir = crate::tests::folder("package");
        let assets = dir.join("assets");
        std::fs::create_dir_all(assets.join("materials")).unwrap();
        std::fs::write(dir.join("scene.pkg"), pack(&[("scene.json", b"{\"a\":1}"), ("materials\\One.tex", b"one")])).unwrap();
        std::fs::write(dir.join("loose.json"), "\u{feff}{}").unwrap();
        std::fs::write(assets.join("materials/halo.tex"), "halo").unwrap();
        std::fs::write(dir.parent().unwrap().join("outside.txt"), "no").unwrap();
        let files = Files::of(&dir, Some(&assets)).unwrap();
        assert_eq!(files.json("scene.json").unwrap()["a"], 1);
        assert_eq!(files.read("materials/one.tex").unwrap(), b"one");
        assert_eq!(files.read("materials/halo.tex").unwrap(), b"halo");
        files.json("loose.json").unwrap();
        for name in ["../outside.txt", "C:/Windows/win.ini", "/outside.txt", "gone.json", ""] {
            assert!(files.read(name).is_err(), "{name}");
        }
    }

    #[test]
    fn a_damaged_package_is_an_error() {
        let dir = crate::tests::folder("damaged");
        let whole = pack(&[("scene.json", b"{}")]);
        for (bytes, why) in [(&whole[..whole.len() - 1], "cut"), (&b"\x04\0\0\0ZIPX"[..], "another kind"), (&b"\xff\xff\xff\xff"[..], "length")] {
            let path = dir.join("scene.pkg");
            std::fs::write(&path, bytes).unwrap();
            assert!(Package::open(&path).is_err(), "{why}");
        }
    }
}
