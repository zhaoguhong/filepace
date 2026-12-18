//! Keep the UI apartment alive for the entire desktop session. In particular
//! the Windows PDF renderer and Direct3D must finish before process teardown.
use std::marker::PhantomData;
use windows::Win32::System::WinRT::{
    RO_INIT_MULTITHREADED, RO_INIT_SINGLETHREADED, RO_INIT_TYPE, RoInitialize, RoUninitialize,
};

// An apartment must be released on the same thread that initialized it.
pub(crate) struct Apartment(PhantomData<*mut ()>);

impl Apartment {
    pub fn ui() -> windows::core::Result<Self> {
        Self::enter(RO_INIT_SINGLETHREADED)
    }

    pub fn worker() -> windows::core::Result<Self> {
        Self::enter(RO_INIT_MULTITHREADED)
    }

    fn enter(mode: RO_INIT_TYPE) -> windows::core::Result<Self> {
        // SAFETY: only successful initializations create a thread-bound guard.
        unsafe { RoInitialize(mode) }?;
        Ok(Self(PhantomData))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: balances this thread's successful call, including S_FALSE.
        unsafe { RoUninitialize() };
    }
}
