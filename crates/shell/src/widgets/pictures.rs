//! What a Photos widget shows while no photos are chosen for it: the pictures of a folder.
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_SYSTEM,
};
use windows::Win32::UI::Shell::{FOLDERID_Pictures, FOLDERID_Screenshots};

/// How many a widget goes through: at one every few seconds that is hours of them.
pub const MOST: usize = 500;
/// How many files and folders are looked at, for the one who chooses a whole drive.
const LOOKED_AT: usize = 200_000;
const ENDINGS: [&str; 13] =
    ["jpg", "jpeg", "jfif", "png", "webp", "heic", "heif", "avif", "jxl", "gif", "bmp", "tif", "tiff"];

/// The newest pictures in `folder` and the folders in it, newest first; of Windows' Pictures folder
/// when it is empty, then without screenshots and tiny files. It reads the drive: not on a UI thread.
pub fn find(folder: &str) -> Vec<PathBuf> {
    if !folder.is_empty() {
        return newest(Path::new(folder), None, 0);
    }
    let Some(own) = glaze_app::files::known(&FOLDERID_Pictures) else { return Vec::new() };
    newest(&own, glaze_app::files::meant(&FOLDERID_Screenshots).as_deref(), 20 << 10)
}

fn newest(folder: &Path, without: Option<&Path>, least: u64) -> Vec<PathBuf> {
    // Files that only exist online would be downloaded by showing them.
    let skipped = (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS).0;
    let mut found = Vec::new();
    let mut folders = vec![folder.to_owned()];
    let mut left = LOOKED_AT;
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            left -= 1;
            if left == 0 {
                folders.clear();
                break;
            }
            // Comes with the listing: neither follows links nor asks the drive again.
            let Ok(meta) = entry.metadata() else { continue };
            if meta.file_attributes() & skipped != 0 {
                continue;
            }
            let path = entry.path();
            if meta.is_dir() {
                if Some(path.as_path()) != without {
                    folders.push(path);
                }
            } else if meta.is_file()
                && meta.len() >= least
                && path.extension().and_then(|e| e.to_str()).is_some_and(|e| ENDINGS.iter().any(|known| e.eq_ignore_ascii_case(known)))
            {
                found.push((meta.last_write_time(), path));
            }
        }
    }
    found.sort_unstable_by(|a, b| b.cmp(a));
    found.truncate(MOST);
    found.into_iter().map(|(_, path)| path).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    #[test]
    fn a_folders_pictures_come_newest_first_without_what_is_no_photo() {
        let root = crate::widgets::tests::temp("pictures");
        let screenshots = root.join("Screenshots");
        for folder in ["Trip/Day 1", "Screenshots"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        let put = |name: &str, size: usize, age: u64| {
            let path = root.join(name);
            std::fs::write(&path, vec![0; size]).unwrap();
            let at = SystemTime::now() - Duration::from_secs(age);
            std::fs::File::options().write(true).open(&path).unwrap().set_modified(at).unwrap();
            path
        };
        let old = put("old.JPG", 100, 300);
        let new = put("Trip/Day 1/new.heic", 100, 10);
        let small = put("icon.png", 5, 100);
        let screen = put("Screenshots/screen.png", 100, 5);
        put("notes.txt", 100, 1);

        assert_eq!(newest(&root, Some(&screenshots), 50), [new.clone(), old.clone()]);
        assert_eq!(newest(&root, None, 0), [screen, new, small, old]);
        assert!(newest(&root.join("gone"), None, 0).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
