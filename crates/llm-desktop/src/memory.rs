//! glibc keeps what was freed in up to eight pools per core, and what the pictures needed while
//! they were unpacked stays there for good. Two pools and giving back early keep the app small.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod glibc {
    use std::ffi::c_int;
    extern "C" {
        fn mallopt(param: c_int, value: c_int) -> c_int;
        fn malloc_trim(pad: usize) -> c_int;
    }
    const M_TRIM_THRESHOLD: c_int = -1;
    const M_MMAP_THRESHOLD: c_int = -3;
    const M_ARENA_MAX: c_int = -8;

    pub fn set_up() {
        // Before any other thread is there.
        unsafe {
            mallopt(M_ARENA_MAX, 2);
            mallopt(M_MMAP_THRESHOLD, 128 << 10);
            mallopt(M_TRIM_THRESHOLD, 128 << 10);
        }
    }

    pub fn give_back() {
        unsafe { malloc_trim(1 << 20) };
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
mod glibc {
    pub fn set_up() {}
    pub fn give_back() {}
}

pub use glibc::{give_back, set_up};
