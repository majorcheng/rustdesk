use std::{cell::Cell, ops, ptr, slice};

use super::ffi::*;

pub struct Frame {
    surface: IOSurfaceRef,
    locked: Cell<bool>,
    bgra: Cell<&'static [u8]>,
    bgra_stride: Cell<usize>,
}

impl Frame {
    pub unsafe fn new(surface: IOSurfaceRef) -> Frame {
        CFRetain(surface);
        IOSurfaceIncrementUseCount(surface);

        Frame {
            surface,
            locked: Cell::new(false),
            bgra: Cell::new(&[]),
            bgra_stride: Cell::new(0),
        }
    }

    #[inline]
    pub fn surface(&self) -> IOSurfaceRef {
        self.surface
    }

    fn ensure_locked(&self) {
        if !self.locked.get() {
            unsafe {
                IOSurfaceLock(self.surface, SURFACE_LOCK_READ_ONLY, ptr::null_mut());
            }
            self.locked.set(true);
        }
    }

    // Views plane 0 in place on demand. The surface stays locked and retained by `Frame`
    // only when CPU pixels are requested (e.g. software codecs or screenshots), leaving
    // the zero-copy VideoToolbox path completely unlocked.
    pub fn ensure_bgra(&self, h: usize) {
        if self.bgra_stride.get() != 0 {
            return;
        }
        self.ensure_locked();
        unsafe {
            let plane0 = IOSurfaceGetBaseAddressOfPlane(self.surface, 0) as *const u8;
            let stride = IOSurfaceGetBytesPerRowOfPlane(self.surface, 0);
            let len = stride.saturating_mul(h);
            if plane0.is_null() || len == 0 || len > IOSurfaceGetAllocSize(self.surface) {
                return;
            }
            self.bgra_stride.set(stride);
            self.bgra.set(slice::from_raw_parts(plane0, len));
        }
    }

    pub fn bgra_bytes(&self, h: usize) -> &[u8] {
        self.ensure_bgra(h);
        self.bgra.get()
    }

    pub fn bgra_stride(&self, h: usize) -> usize {
        self.ensure_bgra(h);
        self.bgra_stride.get()
    }

    pub fn stride(&self) -> usize {
        self.bgra_stride.get()
    }

    pub fn surface_to_bgra(&mut self, h: usize) {
        self.ensure_bgra(h);
    }
}

impl ops::Deref for Frame {
    type Target = [u8];
    fn deref<'a>(&'a self) -> &'a [u8] {
        self.bgra.get()
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        unsafe {
            if self.locked.get() {
                IOSurfaceUnlock(self.surface, SURFACE_LOCK_READ_ONLY, ptr::null_mut());
            }

            IOSurfaceDecrementUseCount(self.surface);
            CFRelease(self.surface);
        }
    }
}
