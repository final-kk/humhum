use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    static COUNT: Cell<Option<usize>> = const { Cell::new(None) };
}

struct CountingAllocator;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

fn count() {
    let _ = COUNT.try_with(|slot| {
        if let Some(total) = slot.get() { slot.set(Some(total + 1)); }
    });
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count();
        unsafe { System.dealloc(ptr, layout) }
    }
}

pub(crate) fn without_heap<T>(operation: impl FnOnce() -> T) -> T {
    COUNT.set(Some(0));
    let result = operation();
    assert_eq!(COUNT.replace(None), Some(0), "heap allocation or release on the audio thread");
    result
}
