//! The media folder. The page refers to files by name only, so it can never
//! reach anything outside it.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "bmp", "gif", "webp"];

pub struct Library {
    directory: PathBuf,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Entry {
    pub name: String,
    pub bytes: u64,
}

impl Library {
    pub fn new(directory: PathBuf) -> std::io::Result<Self> {
        fs::create_dir_all(&directory)?;
        Ok(Self { directory })
    }

    pub fn list(&self) -> Vec<Entry> {
        let mut entries: Vec<_> = fs::read_dir(&self.directory)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|file| {
                let name = file.file_name().into_string().ok()?;
                valid(&name).then_some(Entry {
                    bytes: file.metadata().ok()?.len(),
                    name,
                })
            })
            .collect();
        entries.sort_by_key(|e| e.name.to_lowercase());
        entries
    }

    /// The path of an existing file.
    pub fn resolve(&self, name: &str) -> Option<PathBuf> {
        let path = self.directory.join(name);
        (valid(name) && path.is_file()).then_some(path)
    }

    /// A place for an incoming upload; the extension hides it from `list`.
    pub fn temporary(&self) -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        self.directory.join(format!("{number}.upload"))
    }

    /// Moves a finished upload into place, never replacing another file.
    /// Returns the final name.
    pub fn add(&self, upload: &Path, name: &str) -> std::io::Result<String> {
        let path = Path::new(name);
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let extension = path.extension().unwrap_or_default().to_string_lossy();
        for number in 1.. {
            let candidate = match number {
                1 => name.to_owned(),
                _ => format!("{stem} ({number}).{extension}"),
            };
            let target = self.directory.join(&candidate);
            if !target.exists() {
                fs::rename(upload, &target)?;
                return Ok(candidate);
            }
            if fs::read(&target)? == fs::read(upload)? {
                fs::remove_file(upload)?;
                return Ok(candidate);
            }
        }
        unreachable!("some number is free")
    }

    pub fn remove(&self, name: &str) -> std::io::Result<()> {
        match self.resolve(name) {
            Some(path) => fs::remove_file(path),
            None => Err(std::io::ErrorKind::NotFound.into()),
        }
    }
}

/// A plain file name with a supported extension that Windows accepts literally.
pub fn valid(name: &str) -> bool {
    let extension = Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let reserved = ["con", "prn", "aux", "nul", "conin$", "conout$"];
    let numbered = ["com", "lpt"];
    let lower = stem.to_lowercase();
    name.len() <= 200
        && !stem.is_empty()
        && !name.contains(|c: char| c.is_control() || r#"\/:*?"<>|"#.contains(c))
        && !reserved.contains(&lower.as_str())
        && !(lower.chars().count() == 4 && numbered.iter().any(|n| lower.starts_with(n)))
        && extension.is_some_and(|e| EXTENSIONS.contains(&e.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_media_names() {
        for good in ["a.gif", "Джинкс танц.GIF", "a.b.webp", "a (2).png"] {
            assert!(valid(good), "{good}");
        }
        for bad in [
            "",
            ".gif",
            "..",
            "../a.gif",
            r"..\a.gif",
            "C:a.gif",
            "a.gif:x",
            "a.exe",
            "gif",
            "nul.gif",
            "COM1.png",
            "lpt¹.png",
            "a\n.gif",
            "/a.gif",
            "a.gif/",
        ] {
            assert!(!valid(bad), "{bad}");
        }
    }

    #[test]
    fn uploads_never_replace_files() {
        let directory =
            std::env::temp_dir().join(format!("omni-lcd-library-{}", std::process::id()));
        let library = Library::new(directory.clone()).unwrap();
        let add = |bytes: &[u8]| {
            let upload = library.temporary();
            fs::write(&upload, bytes).unwrap();
            library.add(&upload, "a.gif").unwrap()
        };
        assert_eq!(add(b"one"), "a.gif");
        assert_eq!(add(b"one"), "a.gif");
        assert_eq!(add(b"two"), "a (2).gif");
        let names: Vec<_> = library.list().into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["a (2).gif", "a.gif"]);
        assert!(library.resolve("../a.gif").is_none());
        library.remove("a.gif").unwrap();
        assert!(library.resolve("a.gif").is_none());
        fs::remove_dir_all(directory).unwrap();
    }
}
