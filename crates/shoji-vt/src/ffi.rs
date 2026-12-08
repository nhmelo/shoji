//! What shoji-vt needs from every libghostty call: result codes and object ownership.

#![allow(
    unsafe_code,
    reason = "owns libghostty objects; each call has a safety argument"
)]

use std::ptr::{self, NonNull};

use shoji_vt_sys as sys;

use crate::VtError;

/// Turns the result of a libghostty call into ours.
///
/// Running out of memory is the one failure libghostty reports for valid arguments.
///
/// # Panics
///
/// Panics on any other error: it means shoji-vt passed libghostty invalid arguments,
/// which is a bug in this crate.
pub(crate) fn check(result: sys::GhosttyResult, action: &'static str) -> Result<(), VtError> {
    match result {
        sys::GhosttyResult::GHOSTTY_SUCCESS => Ok(()),
        sys::GhosttyResult::GHOSTTY_OUT_OF_MEMORY => Err(VtError::OutOfMemory { action }),
        other => panic!(
            "libghostty rejected {action} with result {}: shoji-vt passed invalid arguments",
            other.0
        ),
    }
}

/// A libghostty object that shoji-vt owns and frees when dropped.
pub(crate) struct Owned<T> {
    ptr: NonNull<T>,
    free: unsafe extern "C" fn(*mut T),
}

impl<T> Owned<T> {
    /// Creates an object with libghostty's `new` function for it, using the default
    /// allocator, and takes ownership of it.
    ///
    /// # Errors
    ///
    /// Returns [`VtError::OutOfMemory`] if libghostty can't allocate the object.
    ///
    /// # Safety
    ///
    /// `new` must be a libghostty constructor that takes an allocator and an out-pointer
    /// for the object, and `free` the function that frees what it creates.
    pub(crate) unsafe fn create(
        new: unsafe extern "C" fn(*const sys::GhosttyAllocator, *mut *mut T) -> sys::GhosttyResult,
        free: unsafe extern "C" fn(*mut T),
        action: &'static str,
    ) -> Result<Self, VtError> {
        // SAFETY: the caller guarantees `new`'s signature means what it says; a null
        // allocator selects the default one.
        let new = |out| unsafe { new(ptr::null(), out) };
        // SAFETY: `new` stores the object `free` frees (the caller's guarantee).
        unsafe { Self::create_with(new, free, action) }
    }

    /// Like [`Owned::create`], for constructors that take more than an allocator:
    /// `new` calls the constructor with the out-pointer it's given.
    ///
    /// # Errors
    ///
    /// Returns [`VtError::OutOfMemory`] if libghostty can't allocate the object.
    ///
    /// # Safety
    ///
    /// `new` must store an object in its argument when it returns success, and `free`
    /// must be the function that frees that object.
    pub(crate) unsafe fn create_with(
        new: impl FnOnce(*mut *mut T) -> sys::GhosttyResult,
        free: unsafe extern "C" fn(*mut T),
        action: &'static str,
    ) -> Result<Self, VtError> {
        let mut ptr = ptr::null_mut();
        check(new(&raw mut ptr), action)?;
        let ptr =
            NonNull::new(ptr).expect("a libghostty constructor that succeeded stored an object");
        Ok(Self { ptr, free })
    }

    /// The object, valid until `self` is dropped.
    pub(crate) fn as_ptr(&self) -> *mut T {
        self.ptr.as_ptr()
    }
}

impl<T> Drop for Owned<T> {
    fn drop(&mut self) {
        // SAFETY: `ptr` came from the constructor `free` belongs with (see `create_with`) and is
        // freed only here.
        unsafe { (self.free)(self.ptr.as_ptr()) };
    }
}
