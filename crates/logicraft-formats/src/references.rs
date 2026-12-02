use std::path::Path;

/// Maximum nesting used by the circuit file readers.
pub(crate) const REFERENCE_LIMIT: usize = 32;

#[derive(Debug)]
pub(crate) enum ReferenceError {
    Cycle,
    Depth,
}

/// The files and embedded definitions on the current branch of a load.
/// Descending borrows the parent, so a failed load cannot leave a file active.
pub(crate) struct References<'a> {
    parent: Option<&'a References<'a>>,
    file: Option<&'a Path>,
    remaining: usize,
}

impl<'a> References<'a> {
    pub(crate) fn root(file: Option<&'a Path>, remaining: usize) -> Self {
        Self {
            parent: None,
            file,
            remaining,
        }
    }

    pub(crate) fn file<'b>(&'b self, path: &'b Path) -> Result<References<'b>, ReferenceError> {
        let mut ancestor = Some(self);
        while let Some(reference) = ancestor {
            if reference.file == Some(path) {
                return Err(ReferenceError::Cycle);
            }
            ancestor = reference.parent;
        }
        self.descend(Some(path))
    }

    pub(crate) fn is_root(&self) -> bool {
        self.parent.is_none()
    }

    pub(crate) fn embedded(&self) -> Result<References<'_>, ReferenceError> {
        self.descend(None)
    }

    fn descend<'b>(&'b self, file: Option<&'b Path>) -> Result<References<'b>, ReferenceError> {
        let remaining = self.remaining.checked_sub(1).ok_or(ReferenceError::Depth)?;
        Ok(References {
            parent: Some(self),
            file,
            remaining,
        })
    }
}

#[cfg(test)]
#[test]
fn reference_depth_counts_embedded_scopes_and_files_on_each_branch() {
    let root = References::root(Some(Path::new("/root.logicraft")), 2);
    let embedded = root.embedded().unwrap();
    let child_path = Path::new("/child.logicraft");
    let child = embedded.file(child_path).unwrap();
    assert!(matches!(
        child.file(Path::new("/root.logicraft")),
        Err(ReferenceError::Cycle)
    ));
    assert!(matches!(child.embedded(), Err(ReferenceError::Depth)));
    assert!(matches!(
        child.file(Path::new("/leaf.logicraft")),
        Err(ReferenceError::Depth)
    ));
    assert!(root.file(child_path).is_ok());
    assert!(embedded.file(Path::new("/leaf.logicraft")).is_ok());
}
