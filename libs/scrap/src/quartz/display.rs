use std::mem;

use super::ffi::*;

#[derive(PartialEq, Eq, Debug, Clone, Copy)]
#[repr(C)]
pub struct Display(u32);

fn native_pixel_size(display: u32) -> Option<(usize, usize)> {
    unsafe {
        let modes = CGDisplayCopyAllDisplayModes(display, std::ptr::null_mut());
        if modes.is_null() {
            return None;
        }
        let mut res = None;
        for i in 0..CFArrayGetCount(modes) {
            let mode = CFArrayGetValueAtIndex(modes, i) as CGDisplayModeRef;
            if mode.is_null() || CGDisplayModeGetIOFlags(mode) & DISPLAY_MODE_NATIVE_FLAG == 0 {
                continue;
            }
            let (w, h) = (
                CGDisplayModeGetPixelWidth(mode),
                CGDisplayModeGetPixelHeight(mode),
            );
            if w > 0 && h > 0 {
                res = Some((w, h));
                break;
            }
        }
        CFRelease(modes);
        res
    }
}

impl Display {
    pub fn primary() -> Display {
        Display(unsafe { CGMainDisplayID() })
    }

    pub fn online() -> Result<Vec<Display>, CGError> {
        unsafe {
            #[allow(invalid_value)]
            let mut arr: [u32; 16] = mem::MaybeUninit::uninit().assume_init();
            let mut len: u32 = 0;

            match CGGetOnlineDisplayList(16, arr.as_mut_ptr(), &mut len) {
                CGError::Success => (),
                x => return Err(x),
            }

            let mut res = Vec::with_capacity(16);
            for i in 0..len as usize {
                res.push(Display(*arr.get_unchecked(i)));
            }
            Ok(res)
        }
    }

    pub fn id(self) -> u32 {
        self.0
    }

    pub fn width(self) -> usize {
        unsafe { CGDisplayPixelsWide(self.0) }
    }

    pub fn height(self) -> usize {
        unsafe { CGDisplayPixelsHigh(self.0) }
    }

    /// Capture size, which follows the Retina backing scale only when the caller
    /// asks for it. `width()`/`height()` stay the physical size the peer reports.
    pub fn capture_width(self, retina: bool) -> usize {
        self.capture_size(retina).0
    }

    pub fn capture_height(self, retina: bool) -> usize {
        self.capture_size(retina).1
    }

    // On Retina displays macOS may render into a framebuffer larger than the panel when the
    // user picks a scaled mode, so cap the size at the panel's own pixel size: the extra
    // pixels cost CPU and bandwidth while showing nothing the user can see.
    fn capture_size(self, retina: bool) -> (usize, usize) {
        let s = self.backing_scale();
        let w = scale_dimension(self.width(), s, retina);
        let h = scale_dimension(self.height(), s, retina);
        match native_pixel_size(self.0) {
            Some((pw, ph)) => (w.min(pw), h.min(ph)),
            None => (w, h),
        }
    }

    pub fn is_builtin(self) -> bool {
        unsafe { CGDisplayIsBuiltin(self.0) != 0 }
    }

    pub fn is_primary(self) -> bool {
        unsafe { CGDisplayIsMain(self.0) != 0 }
    }

    pub fn is_active(self) -> bool {
        unsafe { CGDisplayIsActive(self.0) != 0 }
    }

    pub fn is_online(self) -> bool {
        unsafe { CGDisplayIsOnline(self.0) != 0 }
    }

    pub fn scale(self) -> f64 {
        self.backing_scale()
    }

    fn backing_scale(self) -> f64 {
        let s = unsafe { BackingScaleFactor(self.0) as f64 };
        if s > 1. {
            s
        } else {
            1.
        }
    }

    pub fn bounds(self) -> CGRect {
        unsafe { CGDisplayBounds(self.0) }
    }
}

fn scale_dimension(len: usize, scale: f64, retina: bool) -> usize {
    if retina && scale > 1.0 {
        ((len as f64) * scale).round() as usize
    } else {
        len
    }
}
