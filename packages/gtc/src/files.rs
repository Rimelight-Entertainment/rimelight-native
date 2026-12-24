//! The files in the game's repository: `gtc.toml`, the type files, the packs and the generated code.

use anyhow::{Context, Result, bail};
use game_content::TypeDef;
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item, Table, value};
use uuid::Uuid;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The website that serves the Space API, such as `https://example.com`.
    pub server: String,
    /// The game's address name on the server.
    pub title: String,
    /// The folder of type files, one per type.
    pub types: PathBuf,
    /// The folder of the baked packs and `content.lock`.
    pub packs: PathBuf,
    /// The folder the images are saved in, outside Git. The game's editor makes its textures from them.
    pub images: PathBuf,
    /// The folders of the generated headers and sources.
    pub headers: PathBuf,
    pub sources: PathBuf,
}

pub struct Project {
    pub root: PathBuf,
    pub config: Config,
}

impl Project {
    /// The project around the current folder: the nearest folder above it with a `gtc.toml`.
    pub fn find() -> Result<Self> {
        let here = std::env::current_dir()?;
        for folder in here.ancestors() {
            let file = folder.join("gtc.toml");
            if file.is_file() {
                let text = read(&file)?;
                let config = toml_edit::de::from_str(&text)
                    .with_context(|| format!("in {}", file.display()))?;
                return Ok(Self {
                    root: folder.to_path_buf(),
                    config,
                });
            }
        }
        bail!("there is no gtc.toml here or in a folder above");
    }

    pub fn path(&self, relative: &Path) -> PathBuf {
        self.root.join(relative)
    }

    fn type_files(&self) -> Result<Vec<PathBuf>> {
        let folder = self.path(&self.config.types);
        let mut files: Vec<PathBuf> = fs::read_dir(&folder)
            .with_context(|| format!("reading {}", folder.display()))?
            .map(|entry| Ok(entry?.path()))
            .collect::<Result<_>>()?;
        files.retain(|f| f.extension().is_some_and(|e| e == "toml"));
        files.sort();
        Ok(files)
    }

    /// Every type file, in file name order.
    pub fn types(&self) -> Result<Vec<TypeDef>> {
        self.type_files()?
            .iter()
            .map(|file| {
                toml_edit::de::from_str(&read(file)?)
                    .with_context(|| format!("in {}", file.display()))
            })
            .collect()
    }

    /// Gives every new type, field and option a permanent id, keeping the rest of its file as it is.
    pub fn write_missing_ids(&self) -> Result<()> {
        for file in self.type_files()? {
            let mut document: DocumentMut = read(&file)?
                .parse()
                .with_context(|| format!("in {}", file.display()))?;
            let added = fill_ids(document.as_table_mut());
            if added > 0 {
                fs::write(&file, document.to_string())?;
                println!("{}: {added} new ids", file.display());
            }
        }
        Ok(())
    }
}

fn fill_ids(table: &mut Table) -> usize {
    let mut added = 0;
    if !table.contains_key("id") {
        table.insert("id", value(Uuid::new_v4().to_string()));
        added += 1;
    }
    for name in ["field", "option", "case"] {
        if let Some(Item::ArrayOfTables(items)) = table.get_mut(name) {
            added += items.iter_mut().map(fill_ids).sum::<usize>();
        }
    }
    added
}

/// The file name of an image, from its hash and what its bytes say it is.
pub fn image_name(hash: &str, bytes: &[u8]) -> String {
    let ending = match bytes {
        [0x89, b'P', ..] => "png",
        [0xff, 0xd8, ..] => "jpg",
        _ => "webp",
    };
    format!("{hash}.{ending}")
}

/// A text file, with Windows line endings turned into plain ones.
pub fn read(path: &Path) -> Result<String> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(text.replace("\r\n", "\n"))
}

/// Writes a file only when its contents change, so an unchanged header doesn't trigger a rebuild.
pub fn write(path: &Path, text: &str) -> Result<bool> {
    if read(path).is_ok_and(|old| old == text) {
        return Ok(false);
    }
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(path, text).with_context(|| format!("writing {}", path.display()))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_missing_ids_are_added_and_comments_stay() {
        let id = "0b0f5a52-7f0e-4d68-9c5e-0a3f3a1c9d10";
        let text = format!("# About it\nid = \"{id}\"\n\n[[field]]\nname = \"size\" # in metres\n");
        let mut document: DocumentMut = text.parse().unwrap();
        assert_eq!(fill_ids(document.as_table_mut()), 1);
        let out = document.to_string();
        assert!(out.contains("# About it") && out.contains("# in metres") && out.contains(id));
        assert_eq!(fill_ids(document.as_table_mut()), 0);
    }
}
