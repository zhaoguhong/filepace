//! History and filter snapshots can outlive the directory cache. Store a common
//! parent once, without keeping entries or a large hash table alive.
use super::*;

#[derive(Clone, Default)]
pub(super) enum SavedSelection {
    #[default]
    Empty,
    Paths(HashSet<PathBuf>),
    Names {
        parent: PathBuf,
        names: Arc<String>,
        count: usize,
    },
}

impl SavedSelection {
    pub fn pack(paths: &HashSet<PathBuf>) -> Option<Self> {
        if paths.is_empty() {
            return Some(Self::Empty);
        }
        if paths.len() < 128 {
            return None;
        }
        let first = paths.iter().next()?;
        let parent = first.parent()?;
        let sample = parent.join("x");
        let prefix = sample.as_os_str().as_encoded_bytes();
        let prefix = &prefix[..prefix.len() - 1];
        let mut names = String::with_capacity(paths.len() * 16);
        for path in paths {
            let name = path.file_name()?.to_str()?;
            // Preserve spelling and non-Unicode paths verbatim in the fallback.
            if path.as_os_str().as_encoded_bytes().strip_prefix(prefix) != Some(name.as_bytes())
                || name.contains('\0')
            {
                return None;
            }
            names.push_str(name);
            names.push('\0');
        }
        names.shrink_to_fit();
        Some(Self::Names {
            parent: parent.to_owned(),
            names: Arc::new(names),
            count: paths.len(),
        })
    }

    pub fn restore(self) -> HashSet<PathBuf> {
        match self {
            Self::Empty => HashSet::new(),
            Self::Paths(paths) => paths,
            Self::Names {
                parent,
                names,
                count,
            } => {
                let mut paths = HashSet::with_capacity(count);
                paths.extend(names.split_terminator('\0').map(|name| parent.join(name)));
                paths
            }
        }
    }
}

impl From<HashSet<PathBuf>> for SavedSelection {
    fn from(paths: HashSet<PathBuf>) -> Self {
        Self::pack(&paths).unwrap_or(Self::Paths(paths))
    }
}
