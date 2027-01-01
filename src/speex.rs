use std::ffi::c_void;
extern "C" {
    fn speex_preprocess_state_init(size: i32, rate: i32) -> *mut c_void;
    fn speex_preprocess_state_destroy(state: *mut c_void);
    fn speex_preprocess_run(state: *mut c_void, data: *mut i16) -> i32;
    fn speex_preprocess_ctl(state: *mut c_void, request: i32, param: *mut i32) -> i32;
}
pub struct Suppressor(std::ptr::NonNull<c_void>);
// Each handle owns a separate C state. Only exclusive methods access it.
unsafe impl Send for Suppressor {}
unsafe impl Sync for Suppressor {}
impl Suppressor {
    pub fn new(rate: u32) -> Self {
        let ptr = unsafe { speex_preprocess_state_init(480, rate as i32) };
        Self(std::ptr::NonNull::new(ptr).expect("Speex initialization"))
    }
    pub fn run(&mut self, frame: &mut [i16; 480], mut db: i32) {
        // SPEEX_PREPROCESS_SET_NOISE_SUPPRESS from speex_preprocess.h.
        unsafe {
            speex_preprocess_ctl(self.0.as_ptr(), 18, &mut db);
            speex_preprocess_run(self.0.as_ptr(), frame.as_mut_ptr());
        }
    }
}
impl Drop for Suppressor {
    fn drop(&mut self) {
        unsafe { speex_preprocess_state_destroy(self.0.as_ptr()) }
    }
}
