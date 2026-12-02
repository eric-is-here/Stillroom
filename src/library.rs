use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Review {
    pub rating: u8,
    pub pick: bool,
    pub rejected: bool,
}

#[derive(Default, Deserialize, Serialize)]
pub struct Reviews(pub BTreeMap<String, Review>);

impl Reviews {
    pub fn load(path: &Path) -> Result<Self, String> {
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| error.to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.to_string()),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        let mut temporary =
            tempfile::NamedTempFile::new_in(path.parent().unwrap_or_else(|| Path::new(".")))
                .map_err(|error| error.to_string())?;
        temporary
            .write_all(&bytes)
            .map_err(|error| error.to_string())?;
        temporary
            .as_file()
            .sync_all()
            .map_err(|error| error.to_string())?;
        temporary.persist(path).map_err(|error| error.to_string())?;
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Filter {
    #[default]
    All,
    Unrated,
    Rated,
    Rejected,
}

impl Filter {
    pub fn matches(self, review: &Review) -> bool {
        match self {
            Self::All => true,
            Self::Unrated => review.rating == 0 && !review.rejected,
            Self::Rated => review.rating > 0 && !review.rejected,
            Self::Rejected => review.rejected,
        }
    }
}

pub fn is_raw(path: &Path) -> bool {
    matches!(
        extension(path).as_str(),
        "3fr"
            | "ari"
            | "arw"
            | "bay"
            | "cap"
            | "cr2"
            | "cr3"
            | "crw"
            | "dcs"
            | "dcr"
            | "dng"
            | "drf"
            | "eip"
            | "erf"
            | "fff"
            | "gpr"
            | "iiq"
            | "k25"
            | "kdc"
            | "mdc"
            | "mef"
            | "mos"
            | "mrw"
            | "nef"
            | "nrw"
            | "orf"
            | "pef"
            | "ptx"
            | "pxn"
            | "r3d"
            | "raf"
            | "raw"
            | "rwl"
            | "rw2"
            | "rwz"
            | "sr2"
            | "srf"
            | "srw"
            | "x3f"
    )
}

pub fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

pub fn is_photo(path: &Path) -> bool {
    is_raw(path)
        || matches!(
            extension(path).as_str(),
            "jpg" | "jpeg" | "png" | "tif" | "tiff" | "webp" | "bmp" | "gif" | "ppm"
        )
}

pub fn scan(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let mut photos = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(directory) = folders.pop() {
        for entry in
            fs::read_dir(&directory).map_err(|error| format!("{}: {error}", directory.display()))?
        {
            let entry = entry.map_err(|error| error.to_string())?;
            let kind = entry.file_type().map_err(|error| error.to_string())?;
            if kind.is_dir() {
                folders.push(entry.path());
            } else if kind.is_file() && is_photo(&entry.path()) {
                photos.push(entry.path());
            }
        }
    }
    photos.sort_by_cached_key(|path| path.to_string_lossy().to_lowercase());
    Ok(photos)
}

pub fn photo_identity(path: &Path) -> (String, Option<u64>) {
    let metadata = fs::metadata(path).ok();
    let size = metadata.as_ref().map(|value| value.len());
    let modified = metadata
        .and_then(|value| value.modified().ok())
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |duration| duration.as_nanos());
    (format!("{}:{}:{modified}", path.to_string_lossy(), size.unwrap_or(0)), size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_raw_and_regular_extensions_case_insensitively() {
        assert!(is_raw(Path::new("Sony.ARW")));
        assert!(is_photo(Path::new("Canon.CR3")));
        assert!(is_photo(Path::new("preview.JPEG")));
        assert!(!is_photo(Path::new("notes.txt")));
    }

    #[test]
    fn rejected_photos_are_excluded_from_rating_filters() {
        let review = Review {
            rating: 5,
            rejected: true,
            pick: false,
        };
        assert!(Filter::All.matches(&review));
        assert!(Filter::Rejected.matches(&review));
        assert!(!Filter::Rated.matches(&review));
        assert!(!Filter::Unrated.matches(&review));
    }

    #[test]
    fn reviews_round_trip_without_losing_unicode_paths() {
        let mut reviews = Reviews::default();
        reviews.0.insert(
            "相片/sony.arw:100:1".into(),
            Review {
                rating: 4,
                pick: true,
                rejected: false,
            },
        );
        let encoded = serde_json::to_vec(&reviews).unwrap();
        let decoded: Reviews = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded.0["相片/sony.arw:100:1"].rating, 4);
        assert!(decoded.0["相片/sony.arw:100:1"].pick);
    }

    #[test]
    fn scans_nested_photos_without_including_unrelated_files() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("nested")).unwrap();
        fs::write(root.path().join("nested/sony.ARW"), []).unwrap();
        fs::write(root.path().join("preview.jpg"), []).unwrap();
        fs::write(root.path().join("notes.txt"), []).unwrap();
        let photos = scan(root.path()).unwrap();
        assert_eq!(photos.len(), 2);
        assert!(photos.iter().any(|path| path.ends_with("sony.ARW")));
    }

    #[test]
    fn saves_and_replaces_existing_reviews() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("reviews.json");
        let mut reviews = Reviews::load(&path).unwrap();
        reviews.0.insert(
            "sony".into(),
            Review {
                rating: 3,
                ..Default::default()
            },
        );
        reviews.save(&path).unwrap();
        reviews.0.get_mut("sony").unwrap().rating = 5;
        reviews.save(&path).unwrap();
        assert_eq!(Reviews::load(&path).unwrap().0["sony"].rating, 5);
    }

    #[test]
    fn corrupt_reviews_are_reported_instead_of_reset() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("reviews.json");
        fs::write(&path, b"invalid json").unwrap();
        assert!(Reviews::load(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"invalid json");
    }
}
