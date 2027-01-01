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

extern "C" {
    fn speex_echo_state_init(frame: i32, tail: i32) -> *mut c_void;
    fn speex_echo_state_destroy(s: *mut c_void);
    fn speex_echo_ctl(s: *mut c_void, request: i32, value: *mut i32) -> i32;
    fn speex_echo_cancellation(s: *mut c_void, mic: *const i16, play: *const i16, out: *mut i16);
}
pub struct Canceller(std::ptr::NonNull<c_void>);
// The state belongs exclusively to one mutable filter lane.
unsafe impl Send for Canceller {}
unsafe impl Sync for Canceller {}
impl Canceller {
    pub fn new() -> Self {
        unsafe {
            let ptr = std::ptr::NonNull::new(speex_echo_state_init(480, 9600)).unwrap();
            let mut rate = 48000;
            speex_echo_ctl(ptr.as_ptr(), 24, &mut rate);
            Self(ptr)
        }
    }
    pub fn run(&mut self, input: &[i16; 480], reference: &[i16; 480]) -> [i16; 480] {
        let mut out = [0; 480];
        unsafe {
            speex_echo_cancellation(
                self.0.as_ptr(),
                input.as_ptr(),
                reference.as_ptr(),
                out.as_mut_ptr(),
            )
        }
        out
    }
}
impl Drop for Canceller {
    fn drop(&mut self) {
        unsafe { speex_echo_state_destroy(self.0.as_ptr()) }
    }
}

#[test]
fn echo_reduces_delayed_reference() {
    let mut a = Canceller::new();
    let mut prev = [0; 480];
    let mut seed = 7u32;
    let (mut before, mut after) = (0f64, 0f64);
    for frame in 0..400 {
        let input = prev.map(|x| x / 2);
        let reference = std::array::from_fn(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as i16 / 4
        });
        let out = a.run(&input, &reference);
        if frame > 300 {
            for i in 0..480 {
                before += (input[i] as f64).powi(2);
                after += (out[i] as f64).powi(2)
            }
        }
        prev = reference;
    }
    println!("echo reduction {} dB", 10. * (before / after).log10());
    assert!(after < before * 0.1)
}
