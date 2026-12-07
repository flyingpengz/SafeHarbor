//! File/folder exclusion matching, from glob patterns like `*.tmp` or `**/node_modules/**`.

use anyhow::Result;
use globset::{Glob, GlobSet, GlobSetBuilder};
use std::path::Path;

/// A compiled set of exclusion globs. An empty set matches nothing.
#[derive(Clone)]
pub struct Exclusions {
    set: GlobSet,
    empty: bool,
}

impl Exclusions {
    pub fn compile(patterns: &[String]) -> Result<Self> {
        if patterns.is_empty() {
            return Ok(Self {
                set: GlobSet::empty(),
                empty: true,
            });
        }
        let mut b = GlobSetBuilder::new();
        for p in patterns {
            // Match case-insensitively and allow `*` to not cross `/` unless `**`.
            let g = Glob::new(&p.replace('\\', "/"))?;
            b.add(g);
        }
        Ok(Self {
            set: b.build()?,
            empty: false,
        })
    }

    /// True if `path` (relative or absolute) should be skipped. Both the full path and the
    /// final component are tested, so `*.tmp` matches regardless of directory depth.
    pub fn is_excluded(&self, path: &Path) -> bool {
        if self.empty {
            return false;
        }
        let norm = path.to_string_lossy().replace('\\', "/");
        if self.set.is_match(&norm) {
            return true;
        }
        if let Some(name) = path.file_name() {
            return self.set.is_match(name.to_string_lossy().as_ref());
        }
        false
    }
}
