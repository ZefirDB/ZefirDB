use super::ZefirAllocExt;
use crate::alloc::BTreeMap;

fn btree_map<K, V>() -> BTreeMap<K, V> {
    std::collections::BTreeMap::new()
}

impl<K, V> ZefirAllocExt for BTreeMap<K, V> {
    fn new() -> Self {
        btree_map()
    }
}
