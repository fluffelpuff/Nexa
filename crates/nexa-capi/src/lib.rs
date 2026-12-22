//! C interface to the NexaVM; `include/nexa/nexa.h` documents every function.
//!
//! The caller holds an opaque instance, describes what it implements, links and
//! then calls, emits and dispatches. Every function returns a status code. A busy
//! flag rejects use from a callback or from two threads at once, and a panic is
//! caught at the boundary and retires the instance.
#![allow(clippy::missing_safety_doc)]

mod session;

pub use session::{FunctionFn, NexaPatch, NexaValue, OutputFn, Reply};
use session::{PatchFn, Session};
use std::{
    cell::UnsafeCell,
    ffi::{c_char, c_int, c_void, CStr},
    panic::{catch_unwind, AssertUnwindSafe},
    sync::atomic::{AtomicBool, Ordering},
};

/// Changes when a function or structure of this interface changes incompatibly.
pub const API_VERSION: u32 = 1;

pub const OK: c_int = 0;
pub const FAILED: c_int = 1;
pub const BUSY: c_int = 2;
pub const PANICKED: c_int = 3;

/// One VM together with what the host offers it.
pub struct Instance {
    busy: AtomicBool,
    session: UnsafeCell<Session>,
}

/// Runs `action` with exclusive access to the instance.
///
/// # Safety
/// `handle` must be null or a live pointer returned by `nexa_new`.
unsafe fn enter(
    handle: *mut Instance,
    action: impl FnOnce(&mut Session) -> nexa::Result<()>,
) -> c_int {
    let Some(instance) = handle.as_ref() else {
        return FAILED;
    };
    if instance.busy.swap(true, Ordering::Acquire) {
        return BUSY;
    }
    // The flag above makes this the only reference.
    let session = &mut *instance.session.get();
    let status = if session.poisoned {
        PANICKED
    } else {
        match catch_unwind(AssertUnwindSafe(|| action(session))) {
            Ok(Ok(())) => OK,
            Ok(Err(error)) => {
                session.set_error(&error);
                FAILED
            }
            Err(_) => {
                session.poisoned = true;
                session.set_error("internal error in the NexaVM; free this instance");
                PANICKED
            }
        }
    };
    instance.busy.store(false, Ordering::Release);
    status
}

/// Borrows a NUL-terminated UTF-8 argument.
unsafe fn text<'a>(pointer: *const c_char) -> nexa::Result<&'a str> {
    if pointer.is_null() {
        return Err("missing string argument".into());
    }
    CStr::from_ptr(pointer)
        .to_str()
        .map_err(|_| "string argument is not UTF-8".into())
}

/// Borrows `length` items; a null pointer is allowed for none.
unsafe fn slice<'a, T>(pointer: *const T, length: usize) -> nexa::Result<&'a [T]> {
    if length == 0 {
        Ok(&[])
    } else if pointer.is_null() {
        Err("missing array argument".into())
    } else {
        Ok(std::slice::from_raw_parts(pointer, length))
    }
}

#[no_mangle]
pub extern "C" fn nexa_api_version() -> u32 {
    API_VERSION
}

#[no_mangle]
pub extern "C" fn nexa_new() -> *mut Instance {
    catch_unwind(|| {
        Box::into_raw(Box::new(Instance {
            busy: AtomicBool::new(false),
            session: UnsafeCell::new(Session::new()),
        }))
    })
    .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn nexa_free(handle: *mut Instance) -> c_int {
    let Some(instance) = handle.as_ref() else {
        return OK;
    };
    if instance.busy.swap(true, Ordering::Acquire) {
        return BUSY;
    }
    match catch_unwind(AssertUnwindSafe(|| drop(Box::from_raw(handle)))) {
        Ok(()) => OK,
        Err(_) => PANICKED,
    }
}

#[no_mangle]
pub unsafe extern "C" fn nexa_error(handle: *mut Instance) -> *const c_char {
    let Some(instance) = handle.as_ref() else {
        return c"no instance".as_ptr();
    };
    if instance.busy.swap(true, Ordering::Acquire) {
        return c"the instance is busy".as_ptr();
    }
    let message = (*instance.session.get()).error.as_ptr();
    instance.busy.store(false, Ordering::Release);
    message
}

#[no_mangle]
pub unsafe extern "C" fn nexa_load(handle: *mut Instance, data: *const u8, length: usize) -> c_int {
    enter(handle, |s| s.load(slice(data, length)?))
}

#[no_mangle]
pub unsafe extern "C" fn nexa_add_library(
    handle: *mut Instance,
    path: *const c_char,
    data: *const u8,
    length: usize,
) -> c_int {
    enter(handle, |s| s.add_library(text(path)?, slice(data, length)?))
}

#[no_mangle]
pub unsafe extern "C" fn nexa_requirements(
    handle: *mut Instance,
    listing: *mut *const c_char,
) -> c_int {
    enter(handle, |s| {
        let out = listing.as_mut().ok_or("missing output argument")?;
        *out = s.requirements()?;
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn nexa_provide_function(
    handle: *mut Instance,
    name: *const c_char,
    function: Option<FunctionFn>,
    user: *mut c_void,
) -> c_int {
    enter(handle, |s| {
        s.provide_function(text(name)?, function.ok_or("missing function")?, user)
    })
}

#[no_mangle]
pub unsafe extern "C" fn nexa_provide_event(handle: *mut Instance, name: *const c_char) -> c_int {
    enter(handle, |s| s.provide_event(text(name)?))
}

#[no_mangle]
pub unsafe extern "C" fn nexa_provide_component(
    handle: *mut Instance,
    name: *const c_char,
) -> c_int {
    enter(handle, |s| s.provide_component(text(name)?))
}

#[no_mangle]
pub unsafe extern "C" fn nexa_grant(handle: *mut Instance, grant: *const c_char) -> c_int {
    enter(handle, |s| s.grant(text(grant)?))
}

#[no_mangle]
pub unsafe extern "C" fn nexa_on_output(
    handle: *mut Instance,
    function: Option<OutputFn>,
    user: *mut c_void,
) -> c_int {
    enter(handle, |s| {
        s.output = function.map(|f| (f, user));
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn nexa_on_patch(
    handle: *mut Instance,
    function: Option<PatchFn>,
    user: *mut c_void,
) -> c_int {
    enter(handle, |s| s.on_patch(function.map(|f| (f, user))))
}

#[no_mangle]
pub unsafe extern "C" fn nexa_set_limits(
    handle: *mut Instance,
    state_bytes: usize,
    task_bytes: usize,
    max_quanta: u32,
) -> c_int {
    enter(handle, |s| {
        s.set_limits(state_bytes, task_bytes, max_quanta)
    })
}

#[no_mangle]
pub unsafe extern "C" fn nexa_set_load_budget(handle: *mut Instance, bytes: u64) -> c_int {
    enter(handle, |s| s.set_load_budget(bytes))
}

#[no_mangle]
pub unsafe extern "C" fn nexa_set_arguments(
    handle: *mut Instance,
    program: *const c_char,
    arguments: *const *const c_char,
    count: usize,
) -> c_int {
    enter(handle, |s| {
        let list = slice(arguments, count)?
            .iter()
            .map(|a| text(*a).map(str::to_owned))
            .collect::<nexa::Result<Vec<_>>>()?;
        s.set_arguments(text(program)?, list)
    })
}

#[no_mangle]
pub unsafe extern "C" fn nexa_set_environment(
    handle: *mut Instance,
    name: *const c_char,
    value: *const c_char,
) -> c_int {
    enter(handle, |s| s.set_environment(text(name)?, text(value)?))
}

#[no_mangle]
pub unsafe extern "C" fn nexa_link(handle: *mut Instance) -> c_int {
    enter(handle, Session::link)
}

#[no_mangle]
pub unsafe extern "C" fn nexa_call(
    handle: *mut Instance,
    function: *const c_char,
    args: *const NexaValue,
    count: usize,
    result: *mut NexaValue,
) -> c_int {
    enter(handle, |s| {
        let value = s.call(text(function)?, slice(args, count)?)?;
        if let Some(out) = result.as_mut() {
            *out = value;
        }
        Ok(())
    })
}

#[no_mangle]
pub unsafe extern "C" fn nexa_emit(
    handle: *mut Instance,
    event: *const c_char,
    args: *const NexaValue,
    count: usize,
) -> c_int {
    enter(handle, |s| s.emit(text(event)?, slice(args, count)?))
}

#[no_mangle]
pub unsafe extern "C" fn nexa_run_pending(handle: *mut Instance) -> c_int {
    enter(handle, Session::run_pending)
}

#[no_mangle]
pub unsafe extern "C" fn nexa_advance_time(handle: *mut Instance, milliseconds: u32) -> c_int {
    enter(handle, |s| s.advance_time(milliseconds))
}

#[no_mangle]
pub unsafe extern "C" fn nexa_mount(handle: *mut Instance) -> c_int {
    enter(handle, Session::mount)
}

#[no_mangle]
pub unsafe extern "C" fn nexa_unmount(handle: *mut Instance) -> c_int {
    enter(handle, Session::unmount)
}

#[no_mangle]
pub unsafe extern "C" fn nexa_dispatch(
    handle: *mut Instance,
    node: u64,
    event: *const c_char,
    args: *const NexaValue,
    count: usize,
) -> c_int {
    enter(handle, |s| {
        s.dispatch(node, text(event)?, slice(args, count)?)
    })
}

#[no_mangle]
pub unsafe extern "C" fn nexa_return(reply: *mut Reply, value: *const NexaValue) {
    if let (Some(reply), Some(value)) = (reply.as_mut(), value.as_ref()) {
        // A panic here would otherwise cross into the caller's callback.
        let _ = catch_unwind(AssertUnwindSafe(|| reply.set(value)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexa_compiler::compiler;
    use std::ptr::null;

    const PROGRAM: &str = r#"#registry
	function app::Double(int) -> int
	event app::Add(int)
#end

@use app "app"

export fn Twice(int n) int {
	int result = app::Double(n);
	return result;
}

export fn Greeting() string {
	return "hi";
}

fn Main() {
}
"#;

    struct Handle(*mut Instance);
    impl Drop for Handle {
        fn drop(&mut self) {
            // Safety: created by nexa_new and dropped once.
            unsafe { nexa_free(self.0) };
        }
    }

    fn message(vm: &Handle) -> String {
        // Safety: a live instance returns a NUL-terminated message.
        unsafe { CStr::from_ptr(nexa_error(vm.0)) }
            .to_string_lossy()
            .into_owned()
    }

    unsafe fn linked(function: FunctionFn, user: *mut c_void) -> Handle {
        let module = compiler::compile_named_for_language(
            &[PROGRAM],
            false,
            None,
            &[],
            &Default::default(),
            nexa::Language::PlusPlus,
        )
        .unwrap();
        let bytes = nexa::binary::nxbf::encode_module(&module).unwrap();
        let vm = Handle(nexa_new());
        assert_eq!(nexa_load(vm.0, bytes.as_ptr(), bytes.len()), OK);
        assert_eq!(nexa_provide_event(vm.0, c"app::Add".as_ptr()), OK);
        assert_eq!(
            nexa_provide_function(vm.0, c"app::Double".as_ptr(), Some(function), user),
            OK
        );
        assert_eq!(nexa_link(vm.0), OK, "{}", message(&vm));
        vm
    }

    unsafe fn twice(vm: &Handle, n: i64) -> (c_int, i64) {
        let arg = NexaValue {
            kind: session::INT,
            integer: n,
            number: 0.0,
            text: null(),
            length: 0,
        };
        let mut result = arg;
        let status = nexa_call(vm.0, c"Twice".as_ptr(), &arg, 1, &mut result);
        (status, result.integer)
    }

    /// Calls back into the instance, which must be refused, then answers.
    unsafe extern "C" fn reenter(
        user: *mut c_void,
        args: *const NexaValue,
        _: usize,
        reply: *mut Reply,
    ) -> c_int {
        let vm = *user.cast::<*mut Instance>();
        assert_eq!(nexa_run_pending(vm), BUSY);
        assert_eq!(nexa_free(vm), BUSY);
        let mut value = *args;
        value.integer *= 2;
        nexa_return(reply, &value);
        0
    }

    unsafe extern "C" fn fail(
        _: *mut c_void,
        _: *const NexaValue,
        _: usize,
        reply: *mut Reply,
    ) -> c_int {
        let text = c"no network";
        let value = NexaValue {
            kind: session::STRING,
            integer: 0,
            number: 0.0,
            text: text.as_ptr(),
            length: text.count_bytes(),
        };
        nexa_return(reply, &value);
        1
    }

    unsafe extern "C" fn silent(
        _: *mut c_void,
        _: *const NexaValue,
        _: usize,
        _: *mut Reply,
    ) -> c_int {
        0
    }

    #[test]
    fn calls_from_a_callback_are_refused() {
        unsafe {
            let slot = std::cell::Cell::new(std::ptr::null_mut::<Instance>());
            let vm = linked(reenter, slot.as_ptr().cast());
            slot.set(vm.0);
            assert_eq!(twice(&vm, 21), (OK, 42));
        }
    }

    #[test]
    fn a_failing_or_silent_function_fails_the_call() {
        unsafe {
            let vm = linked(fail, std::ptr::null_mut());
            assert_eq!(twice(&vm, 1).0, FAILED);
            assert_eq!(message(&vm), "app::Double failed: no network");
            let vm = linked(silent, std::ptr::null_mut());
            assert_eq!(twice(&vm, 1).0, FAILED);
            assert!(message(&vm).contains("declared type"));
        }
    }

    #[test]
    fn a_panic_retires_only_its_instance() {
        unsafe {
            let broken = linked(silent, std::ptr::null_mut());
            let other = Handle(nexa_new());
            let status = enter(broken.0, |_| panic!("test panic"));
            assert_eq!(status, PANICKED);
            assert_eq!(nexa_run_pending(broken.0), PANICKED);
            assert!(message(&broken).contains("internal error"));
            assert_eq!(nexa_run_pending(other.0), FAILED);
        }
    }

    #[test]
    fn strings_and_misuse_are_reported() {
        unsafe {
            let vm = linked(silent, std::ptr::null_mut());
            let mut result = std::mem::zeroed::<NexaValue>();
            assert_eq!(
                nexa_call(vm.0, c"Greeting".as_ptr(), null(), 0, &mut result),
                OK
            );
            assert_eq!(CStr::from_ptr(result.text), c"hi");
            assert_eq!(
                nexa_call(vm.0, c"Missing".as_ptr(), null(), 0, &mut result),
                FAILED
            );
            assert_eq!(nexa_emit(vm.0, c"app::Other".as_ptr(), null(), 0), FAILED);
            assert_eq!(nexa_mount(vm.0), FAILED);
            assert_eq!(nexa_load(std::ptr::null_mut(), null(), 0), FAILED);
        }
    }

    #[test]
    fn arguments_and_variables_reach_the_program() {
        unsafe {
            let program = include_str!("../../../tests/fixtures/launch.nxpp");
            let module = compiler::compile_named_for_language(
                &[program],
                false,
                None,
                &[],
                &Default::default(),
                nexa::Language::PlusPlus,
            )
            .unwrap();
            let bytes = nexa::binary::nxbf::encode_module(&module).unwrap();
            let vm = Handle(nexa_new());
            assert_eq!(nexa_load(vm.0, bytes.as_ptr(), bytes.len()), OK);
            let arguments = [c"a b".as_ptr(), c"".as_ptr()];
            let (name, city) = (c"demo.nxb".as_ptr(), c"CITY".as_ptr());
            assert_eq!(nexa_set_arguments(vm.0, name, arguments.as_ptr(), 2), OK);
            assert_eq!(nexa_set_environment(vm.0, city, c"Köln".as_ptr()), OK);
            assert_eq!(
                nexa_set_environment(vm.0, c"A=B".as_ptr(), c"".as_ptr()),
                FAILED
            );
            assert_eq!(nexa_link(vm.0), OK, "{}", message(&vm));
            assert_eq!(nexa_set_arguments(vm.0, name, null(), 0), FAILED);
            assert_eq!(nexa_set_environment(vm.0, city, city), FAILED);
            let read = |function: &CStr| {
                let mut result = std::mem::zeroed::<NexaValue>();
                let status = nexa_call(vm.0, function.as_ptr(), null(), 0, &mut result);
                assert_eq!(status, OK, "{}", message(&vm));
                CStr::from_ptr(result.text).to_str().unwrap().to_owned()
            };
            assert_eq!(read(c"Arguments"), "demo.nxb|a b|");
            assert_eq!(read(c"Names"), "CITY");
        }
    }
}
