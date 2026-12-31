//! Shared counting and fault-injecting global allocator for integration test binaries.

#![allow(dead_code)]

/// Bytes this thread has asked the allocator for.
///
/// Thread-local rather than a single counter, because the harness runs tests in parallel and a
/// shared one would be measuring every other test at the same time. `const`-initialised so reading
/// it cannot itself allocate and re-enter the allocator. `realloc` is counted as well as `alloc`,
/// since a `String` reaching its size mostly does it by growing.
pub struct Counting;

thread_local! {
  static ALLOCATED: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
  static ALLOC_COUNT: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
  /// Refuse any single allocation strictly larger than this, on this thread only.
  static DENY_ABOVE: core::cell::Cell<usize> = const { core::cell::Cell::new(usize::MAX) };
  /// Refuse ONLY the 1-based `DENY_NTH`-th allocation request on this thread (`0` = disabled),
  /// serving every request before and after it.
  static DENY_NTH: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
  static DENY_NTH_SEEN: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

pub fn allocated() -> usize {
  ALLOCATED.with(core::cell::Cell::get)
}

pub fn alloc_count() -> usize {
  ALLOC_COUNT.with(core::cell::Cell::get)
}

/// Runs `body` with allocations over `bytes` refused on this thread.
///
/// The switch is turned off before `body`'s value is inspected, so an assertion that fails inside
/// the caller can still allocate its own panic message.
pub fn denying_above<T>(bytes: usize, body: impl FnOnce() -> T) -> T {
  DENY_ABOVE.with(|deny| deny.set(bytes));
  let outcome = body();
  DENY_ABOVE.with(|deny| deny.set(usize::MAX));
  outcome
}

/// Runs `body` refusing ONLY the 1-based `nth` allocation request on this thread, while serving
/// all other allocations (including `String` growth for `Display::to_string()`).
pub fn denying_nth<T>(nth: usize, body: impl FnOnce() -> T) -> T {
  DENY_NTH_SEEN.with(|seen| seen.set(0));
  DENY_NTH.with(|target| target.set(nth));
  let outcome = body();
  DENY_NTH.with(|target| target.set(0));
  DENY_NTH_SEEN.with(|seen| seen.set(0));
  outcome
}

fn denied(size: usize) -> bool {
  let by_size = DENY_ABOVE
    .try_with(|deny| size > deny.get())
    .unwrap_or(false);
  if by_size {
    return true;
  }
  DENY_NTH
    .try_with(|target| {
      let nth = target.get();
      if nth == 0 {
        return false;
      }
      DENY_NTH_SEEN
        .try_with(|seen| {
          let next = seen.get().saturating_add(1);
          seen.set(next);
          next == nth
        })
        .unwrap_or(false)
    })
    .unwrap_or(false)
}

unsafe impl core::alloc::GlobalAlloc for Counting {
  unsafe fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
    if denied(layout.size()) {
      return core::ptr::null_mut();
    }
    let _ = ALLOCATED.try_with(|bytes| bytes.set(bytes.get() + layout.size()));
    let _ = ALLOC_COUNT.try_with(|count| count.set(count.get() + 1));
    unsafe { core::alloc::GlobalAlloc::alloc(&std::alloc::System, layout) }
  }

  unsafe fn dealloc(&self, pointer: *mut u8, layout: core::alloc::Layout) {
    unsafe { core::alloc::GlobalAlloc::dealloc(&std::alloc::System, pointer, layout) }
  }

  unsafe fn realloc(
    &self,
    pointer: *mut u8,
    layout: core::alloc::Layout,
    new_size: usize,
  ) -> *mut u8 {
    // Null leaves the original block untouched, which is what `realloc` is specified to do on
    // failure and what `RawVec` relies on to keep the string it could not grow.
    if denied(new_size) {
      return core::ptr::null_mut();
    }
    let _ = ALLOCATED.try_with(|bytes| bytes.set(bytes.get() + new_size));
    let _ = ALLOC_COUNT.try_with(|count| count.set(count.get() + 1));
    unsafe { core::alloc::GlobalAlloc::realloc(&std::alloc::System, pointer, layout, new_size) }
  }
}

#[global_allocator]
static COUNTING: Counting = Counting;
