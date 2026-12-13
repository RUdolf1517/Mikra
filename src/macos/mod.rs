//! AppKit uses the Apple Silicon ABI. Views and Carbon registrations stay
//! on the application thread. Audio workers create their own autorelease pools.
use std::{
    cell::Cell,
    ffi::{c_char, c_void, CStr, CString},
    ptr,
};
type Id = *mut c_void;
type Str = *const c_char;
const NIL: Id = ptr::null_mut();
extern "C" {
    fn objc_getClass(name: Str) -> Id;
    fn sel_registerName(name: Str) -> Id;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> Id;
    fn objc_autoreleasePoolPop(pool: Id);
    fn objc_allocateClassPair(parent: Id, name: Str, extra: usize) -> Id;
    fn objc_registerClassPair(class: Id);
    fn class_addMethod(class: Id, selector: Id, implementation: *const c_void, types: Str) -> bool;
    fn class_getMethodImplementation(class: Id, selector: Id) -> *const c_void;
}
struct Pool(Id);
impl Pool {
    unsafe fn new() -> Self {
        Self(objc_autoreleasePoolPush())
    }
}
impl Drop for Pool {
    fn drop(&mut self) {
        unsafe { objc_autoreleasePoolPop(self.0) }
    }
}
// objc_msgSend must use each selector's exact argument and return types.
// In particular an untyped variadic call misplaces floating-point arguments on arm64.
macro_rules! msg {
 ($obj:expr,$name:literal,$ret:ty $(,$ty:ty => $value:expr)* $(,)?) => {{
 let send=std::mem::transmute::<*const (),unsafe extern "C" fn(Id,Id,$($ty),*)->$ret>(objc_msgSend as *const ());
 send($obj,sel_registerName($name.as_ptr()),$($value),*)
 }};
}
unsafe fn class(name: &CStr) -> Id {
    objc_getClass(name.as_ptr())
}
unsafe fn string(text: Str) -> Id {
    msg!(class(c"NSString"),c"stringWithUTF8String:",Id,Str=>text)
}
unsafe fn ns(text: &str) -> Id {
    string(CString::new(text).unwrap().as_ptr())
}
unsafe fn release(obj: Id) {
    msg!(obj, c"release", ())
}
struct Owned(Id);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { release(self.0) }
    }
}
pub mod audio;
mod panel;
pub use panel::*;
