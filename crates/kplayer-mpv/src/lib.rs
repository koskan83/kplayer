//! Minimal safe wrapper around libmpv, loaded at runtime so the project builds without it.

pub mod rescue;

use libloading::Library;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;
use std::ptr;

const FORMAT_FLAG: c_int = 3;
const FORMAT_DOUBLE: c_int = 5;

const EVENT_NONE: c_int = 0;
const EVENT_SHUTDOWN: c_int = 1;
const EVENT_LOG_MESSAGE: c_int = 2;
const EVENT_COMMAND_REPLY: c_int = 5;
const EVENT_END_FILE: c_int = 7;
const EVENT_FILE_LOADED: c_int = 8;
const EVENT_CLIENT_MESSAGE: c_int = 16;
const END_FILE_REASON_ERROR: c_int = 4;

#[repr(C)]
struct RawEvent {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

/// Leading fields of `mpv_event_end_file`.
#[repr(C)]
struct RawEndFile {
    reason: c_int,
    error: c_int,
}

/// `mpv_event_client_message`.
#[repr(C)]
struct RawMessage {
    count: c_int,
    args: *const *const c_char,
}

/// Leading fields of `mpv_event_log_message`.
#[repr(C)]
struct RawLog {
    prefix: *const c_char,
    level: *const c_char,
    text: *const c_char,
}

type Handle = *mut c_void;

struct Api {
    initialize: unsafe extern "C" fn(Handle) -> c_int,
    terminate_destroy: unsafe extern "C" fn(Handle),
    set_option_string: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    set_property_string: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    get_property: unsafe extern "C" fn(Handle, *const c_char, c_int, *mut c_void) -> c_int,
    get_property_string: unsafe extern "C" fn(Handle, *const c_char) -> *mut c_char,
    command: unsafe extern "C" fn(Handle, *mut *const c_char) -> c_int,
    command_async: unsafe extern "C" fn(Handle, u64, *mut *const c_char) -> c_int,
    request_log_messages: unsafe extern "C" fn(Handle, *const c_char) -> c_int,
    wait_event: unsafe extern "C" fn(Handle, f64) -> *mut RawEvent,
    error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    free: unsafe extern "C" fn(*mut c_void),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    FileLoaded,
    PlaybackFailed(String),
    /// A line that mpv logs as an error. Those of one poll may come after what they explain.
    Error(String),
    /// The words of a `script-message` command, for keys that are bound to one.
    Message(Vec<String>),
    /// What became of a command that was queued with this number.
    Reply(u64, Result<()>),
    Shutdown,
}

/// A player instance. Not `Send`: events are polled from the thread that owns it.
pub struct Mpv {
    handle: Handle,
    api: Api,
    // Dropped after `terminate_destroy` has run in `Drop`.
    _lib: Library,
}

fn cstring(s: &str) -> Result<CString> {
    CString::new(s).map_err(|_| Error(format!("text contains a NUL byte: {s:?}")))
}

impl Mpv {
    /// Loads libmpv from `library` and starts it with the given options.
    pub fn new(library: &Path, options: &[(&str, &str)]) -> Result<Self> {
        let load_error = |e: libloading::Error| Error(format!("{}: {e}", library.display()));

        // SAFETY: the signatures below match mpv/client.h (client API 2.x), and the
        // library is kept alive in `_lib` for as long as the function pointers are used.
        let (handle, api, lib) = unsafe {
            let lib = Library::new(library).map_err(load_error)?;
            macro_rules! sym {
                ($name:literal) => {
                    *lib.get($name).map_err(load_error)?
                };
            }
            let create: unsafe extern "C" fn() -> Handle = sym!(b"mpv_create\0");
            let api = Api {
                initialize: sym!(b"mpv_initialize\0"),
                terminate_destroy: sym!(b"mpv_terminate_destroy\0"),
                set_option_string: sym!(b"mpv_set_option_string\0"),
                set_property_string: sym!(b"mpv_set_property_string\0"),
                get_property: sym!(b"mpv_get_property\0"),
                get_property_string: sym!(b"mpv_get_property_string\0"),
                command: sym!(b"mpv_command\0"),
                command_async: sym!(b"mpv_command_async\0"),
                request_log_messages: sym!(b"mpv_request_log_messages\0"),
                wait_event: sym!(b"mpv_wait_event\0"),
                error_string: sym!(b"mpv_error_string\0"),
                free: sym!(b"mpv_free\0"),
            };
            (create(), api, lib)
        };
        if handle.is_null() {
            return Err(Error("mpv_create failed".into()));
        }

        let mpv = Self { handle, api, _lib: lib };
        for (name, value) in options {
            let (n, v) = (cstring(name)?, cstring(value)?);
            let code = unsafe { (mpv.api.set_option_string)(mpv.handle, n.as_ptr(), v.as_ptr()) };
            mpv.check(code, name)?;
        }
        let code = unsafe { (mpv.api.initialize)(mpv.handle) };
        mpv.check(code, "initialize")?;
        let code = unsafe { (mpv.api.request_log_messages)(mpv.handle, c"error".as_ptr()) };
        mpv.check(code, "log messages")?;
        Ok(mpv)
    }

    fn message(&self, code: c_int) -> String {
        // SAFETY: mpv_error_string always returns a static string.
        unsafe { CStr::from_ptr((self.api.error_string)(code)) }
            .to_string_lossy()
            .into_owned()
    }

    fn check(&self, code: c_int, what: &str) -> Result<()> {
        if code < 0 {
            Err(Error(format!("{what}: {}", self.message(code))))
        } else {
            Ok(())
        }
    }

    pub fn command(&self, args: &[&str]) -> Result<()> {
        let owned = args.iter().map(|a| cstring(a)).collect::<Result<Vec<_>>>()?;
        let mut raw: Vec<_> = owned.iter().map(|a| a.as_ptr()).collect();
        raw.push(ptr::null());
        let code = unsafe { (self.api.command)(self.handle, raw.as_mut_ptr()) };
        self.check(code, args.first().unwrap_or(&"command"))
    }

    /// Queues a command without waiting for it, for ones that touch the network.
    pub fn command_async(&self, args: &[&str]) -> Result<()> {
        self.command_reply(0, args)
    }

    /// The same for ones that take long; `Event::Reply` tells when it is done. The number is not zero.
    pub fn command_reply(&self, number: u64, args: &[&str]) -> Result<()> {
        let owned = args.iter().map(|a| cstring(a)).collect::<Result<Vec<_>>>()?;
        let mut raw: Vec<_> = owned.iter().map(|a| a.as_ptr()).collect();
        raw.push(ptr::null());
        // mpv copies the arguments before returning.
        let code = unsafe { (self.api.command_async)(self.handle, number, raw.as_mut_ptr()) };
        self.check(code, args.first().unwrap_or(&"command"))
    }

    pub fn set(&self, name: &str, value: &str) -> Result<()> {
        let (n, v) = (cstring(name)?, cstring(value)?);
        let code = unsafe { (self.api.set_property_string)(self.handle, n.as_ptr(), v.as_ptr()) };
        self.check(code, name)
    }

    /// `None` when the property is unavailable, for example before a file is loaded.
    pub fn get_f64(&self, name: &str) -> Option<f64> {
        let n = cstring(name).ok()?;
        let mut out = 0f64;
        let code = unsafe {
            (self.api.get_property)(self.handle, n.as_ptr(), FORMAT_DOUBLE, (&raw mut out).cast())
        };
        (code >= 0).then_some(out)
    }

    pub fn get_bool(&self, name: &str) -> Option<bool> {
        let n = cstring(name).ok()?;
        let mut out: c_int = 0;
        let code = unsafe {
            (self.api.get_property)(self.handle, n.as_ptr(), FORMAT_FLAG, (&raw mut out).cast())
        };
        (code >= 0).then_some(out != 0)
    }

    pub fn get_string(&self, name: &str) -> Option<String> {
        let n = cstring(name).ok()?;
        // SAFETY: a non-null result is an mpv-allocated string that we copy, then free.
        unsafe {
            let p = (self.api.get_property_string)(self.handle, n.as_ptr());
            if p.is_null() {
                return None;
            }
            let s = CStr::from_ptr(p).to_string_lossy().into_owned();
            (self.api.free)(p.cast());
            Some(s)
        }
    }

    /// Drains pending events without blocking.
    pub fn poll_events(&self) -> Vec<Event> {
        let mut events = Vec::new();
        loop {
            // SAFETY: the returned event is valid until the next wait_event call.
            let ev = unsafe { &*(self.api.wait_event)(self.handle, 0.0) };
            match ev.event_id {
                EVENT_NONE => return events,
                EVENT_SHUTDOWN => {
                    events.push(Event::Shutdown);
                    return events;
                }
                EVENT_FILE_LOADED => events.push(Event::FileLoaded),
                EVENT_COMMAND_REPLY if ev.reply_userdata != 0 => {
                    events.push(Event::Reply(ev.reply_userdata, self.check(ev.error, "command")));
                }
                EVENT_LOG_MESSAGE if !ev.data.is_null() => {
                    // SAFETY: a valid string, alive until the next wait_event call.
                    let text = unsafe { CStr::from_ptr((*ev.data.cast::<RawLog>()).text) };
                    events.push(Event::Error(text.to_string_lossy().trim_end().into()));
                }
                EVENT_CLIENT_MESSAGE if !ev.data.is_null() => {
                    // SAFETY: mpv gives `count` valid strings, alive until the next wait_event call.
                    let words = unsafe {
                        let raw = &*ev.data.cast::<RawMessage>();
                        (0..usize::try_from(raw.count).unwrap_or(0))
                            .map(|i| CStr::from_ptr(*raw.args.add(i)).to_string_lossy().into_owned())
                            .collect()
                    };
                    events.push(Event::Message(words));
                }
                EVENT_END_FILE if !ev.data.is_null() => {
                    let end = unsafe { &*ev.data.cast::<RawEndFile>() };
                    if end.reason == END_FILE_REASON_ERROR {
                        events.push(Event::PlaybackFailed(self.message(end.error)));
                    }
                }
                _ => {}
            }
        }
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        unsafe { (self.api.terminate_destroy)(self.handle) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_library_is_an_error() {
        let err = Mpv::new(Path::new("no-such-libmpv.dll"), &[]).err().unwrap();
        assert!(err.0.contains("no-such-libmpv.dll"));
    }
}
