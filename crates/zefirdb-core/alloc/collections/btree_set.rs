use super::ZefirAllocExt;
use crate::alloc::BTreeSet;

fn btree_set<T>() -> BTreeSet<T> {
    BTreeSet::new()
}

impl<T> ZefirAllocExt for BTreeSet<T> {
    fn new() -> Self {
        btree_set()
    }
}
