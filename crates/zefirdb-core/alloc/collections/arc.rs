use super::ZefirNewExt;
use crate::alloc::Arc;

fn arc<T>(value: T) -> Arc<T> {
    crate::sync::Arc::new(value)
}

impl<T> ZefirNewExt<T> for Arc<T> {
    fn new(value: T) -> Self {
        arc(value)
    }
}
