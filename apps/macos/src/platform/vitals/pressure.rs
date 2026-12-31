//! One process-wide memory pressure source. The callback only records a
//! signal. Evicting pages and scheduling renders belong to the UI thread.

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::LazyLock;

use dispatch2::{
    _dispatch_source_type_memorypressure, dispatch_source_memorypressure_flags_t as Flags,
    DispatchObject, DispatchQueue, DispatchRetained, DispatchSource,
};
use note_ui::platform::MemoryPressure;

const NORMAL: usize = Flags::DISPATCH_MEMORYPRESSURE_NORMAL.0 as usize;
const WARN: usize = Flags::DISPATCH_MEMORYPRESSURE_WARN.0 as usize;
const CRITICAL: usize = Flags::DISPATCH_MEMORYPRESSURE_CRITICAL.0 as usize;

static LAST: AtomicUsize = AtomicUsize::new(NORMAL);
static SOURCE: LazyLock<DispatchRetained<DispatchSource>> = LazyLock::new(|| {
    // SAFETY: libdispatch owns this static type descriptor. Memory pressure
    // sources take a zero handle and a mask of the requested pressure levels.
    let source = unsafe {
        DispatchSource::new(
            std::ptr::addr_of!(_dispatch_source_type_memorypressure).cast_mut(),
            0,
            NORMAL | WARN | CRITICAL,
            Some(DispatchQueue::main()),
        )
    };
    source.set_event_handler_f(record);
    source.activate();
    source
});

extern "C" fn record(_: *mut c_void) {
    // Dispatch only permits reading source data during the event handler.
    LAST.store(SOURCE.data(), Ordering::Relaxed);
}

fn level(flags: usize) -> MemoryPressure {
    if flags & CRITICAL != 0 {
        MemoryPressure::Critical
    } else if flags & WARN != 0 {
        MemoryPressure::Warning
    } else {
        MemoryPressure::Normal
    }
}

pub(super) fn current() -> MemoryPressure {
    LazyLock::force(&SOURCE);
    level(LAST.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressure_events_use_the_strongest_signal() {
        assert_eq!(level(NORMAL), MemoryPressure::Normal);
        assert_eq!(level(WARN), MemoryPressure::Warning);
        assert_eq!(level(CRITICAL), MemoryPressure::Critical);
        assert_eq!(level(WARN | CRITICAL), MemoryPressure::Critical);
    }

    #[test]
    fn one_source_monitors_the_application() {
        let _ = current();
        assert_eq!(SOURCE.mask(), NORMAL | WARN | CRITICAL);
    }
}
