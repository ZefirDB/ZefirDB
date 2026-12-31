use super::ZefirAllocExt;
use crate::alloc::LinkedList;

fn linked_list<T>() -> LinkedList<T> {
    std::collections::LinkedList::new()
}

impl<T> ZefirAllocExt for LinkedList<T> {
    fn new() -> Self {
        linked_list()
    }
}
