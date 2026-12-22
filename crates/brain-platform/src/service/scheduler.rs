//! Whether a task runs, asked of Task Scheduler itself: `schtasks` prints the state only as a word
//! in the language Windows is set to, and a start that `IgnoreNew` refuses overwrites its result.

use std::io;

#[cfg(windows)]
use ::windows::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, RPC_E_CHANGED_MODE},
    System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
    System::TaskScheduler::{ITaskService, TASK_STATE_RUNNING, TaskScheduler},
    System::Variant::VARIANT,
};
#[cfg(windows)]
use ::windows::core::{BSTR, Result};

/// Whether this person's task `name` runs. One that is not there does not.
#[cfg(windows)]
pub fn task_runs(name: &str) -> io::Result<bool> {
    match state(name) {
        Ok(state) => Ok(state == TASK_STATE_RUNNING.0),
        Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(false),
        Err(e) => Err(io::Error::other(format!(
            "asking after the task {name}: {e}"
        ))),
    }
}

#[cfg(windows)]
fn state(name: &str) -> Result<i32> {
    // SAFETY: a repeat call only counts up, and the apartment ends with the thread. A thread that
    // already started COM in the other mode can still make the client.
    let started = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if started.is_err() && started != RPC_E_CHANGED_MODE {
        return Err(started.into());
    }
    let here = VARIANT::default();
    // SAFETY: the class id names the Task Scheduler client, which implements the interface, and
    // each call is made on a live object. Empty variants name this computer and this person.
    unsafe {
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        service.Connect(&here, &here, &here, &here)?;
        let folder = service.GetFolder(&BSTR::from("\\"))?;
        Ok(folder.GetTask(&BSTR::from(name))?.State()?.0)
    }
}

#[cfg(not(windows))]
pub fn task_runs(_name: &str) -> io::Result<bool> {
    Err(io::ErrorKind::Unsupported.into())
}
