use std::ffi::c_void;

pub const VERSION: u32 = 1;
pub type Emit = unsafe extern "C" fn(*mut c_void, *const f32, usize, u32) -> i32;
pub type Decode =
    unsafe extern "C" fn(*const u16, usize, Option<Emit>, *mut c_void, *mut u8, usize) -> i32;
