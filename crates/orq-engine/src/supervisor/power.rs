use std::io;
use std::marker::PhantomData;

#[derive(Debug)]
pub struct KeepAwake {
    _same_thread: PhantomData<*const ()>,
}

impl KeepAwake {
    pub fn acquire() -> io::Result<Self> {
        set_system_required(true)?;
        Ok(Self {
            _same_thread: PhantomData,
        })
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        let _ = set_system_required(false);
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn set_system_required(required: bool) -> io::Result<()> {
    use windows_sys::Win32::System::Power::{
        ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
    };

    let flags = if required {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    match unsafe { SetThreadExecutionState(flags) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

#[cfg(not(windows))]
fn set_system_required(_required: bool) -> io::Result<()> {
    Ok(())
}
