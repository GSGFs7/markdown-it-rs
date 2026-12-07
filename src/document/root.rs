use crate::common::extset::RootExtSet;

/// Root node of the AST.
#[derive(Debug, Default)]
pub struct Root {
    pub ext: RootExtSet,
}

impl Root {
    pub fn new() -> Self {
        Self {
            ext: RootExtSet::new(),
        }
    }
}
