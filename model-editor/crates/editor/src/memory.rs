//! Handing memory back to the system once it's done with.
//!
//! Opening a model reads its textures and meshes, up to a few hundred MB, and lets
//! go of nearly all of it as soon as the graphics card has them. glibc keeps what is
//! let go of for later, in a separate pool for each thread, so without this the
//! editor goes on holding what its largest models needed. Windows, and other C
//! libraries, are left to themselves.

/// Call once, before any other thread starts.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn set_up() {
    // Blocks from this size up are taken from the system one by one, and go straight
    // back when freed. glibc starts out at 128 KB but raises that to 32 MB as large
    // blocks are freed, which is just what loading textures does. Setting it stops
    // that; small enough for any texture that matters, large enough to stay quick.
    const ON_ITS_OWN: libc::c_int = 1024 * 1024;
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, ON_ITS_OWN);
    }
}

/// Give back what the pools hold but nothing uses. Call when something large is done.
/// It works in the background, a moment later, so that whoever is still letting go
/// of things has finished.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn give_back() {
    let _ = std::thread::Builder::new()
        .name("give-back-memory".into())
        .spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(250));
            unsafe {
                libc::malloc_trim(0);
            }
        });
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn set_up() {}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn give_back() {}
