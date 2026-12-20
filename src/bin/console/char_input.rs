//! Read one UTF-8 scalar from stdin without consuming following input.
use std::io::{self, BufRead};

fn scalar(input: &mut impl BufRead) -> io::Result<String> {
    let mut bytes = [0u8; 4];
    if input.read(&mut bytes[..1])? == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "text input ended",
        ));
    }
    let width = match bytes[0] {
        0x00..=0x7f => 1,
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid UTF-8 input",
            ))
        }
    };
    input.read_exact(&mut bytes[1..width])?;
    std::str::from_utf8(&bytes[..width])
        .map(str::to_owned)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub(super) fn read(input: &mut impl BufRead, terminal: bool, echo: bool) -> io::Result<String> {
    if !terminal {
        return scalar(input);
    }
    let mut mode = TerminalMode::enter(echo)?;
    #[cfg(windows)]
    let manual_echo = echo && mode.original_echo();
    let result = scalar(input);
    mode.restore()?;
    let value = result?;
    // Windows requires line input for console-managed echo. Keep immediate
    // input and echo the accepted scalar explicitly when requested.
    #[cfg(windows)]
    if manual_echo {
        TerminalMode::echo(&value)?;
    }
    Ok(value)
}

#[cfg(unix)]
struct TerminalMode(libc::termios, bool);

#[cfg(unix)]
impl TerminalMode {
    fn enter(echo: bool) -> io::Result<Self> {
        // stdin is locked by the caller. Keep the original attributes for restoration.
        unsafe {
            let mut original = std::mem::MaybeUninit::<libc::termios>::uninit();
            if libc::tcgetattr(libc::STDIN_FILENO, original.as_mut_ptr()) != 0 {
                return Err(io::Error::last_os_error());
            }
            let original = original.assume_init();
            let mut mode = original;
            mode.c_lflag &= !(libc::ICANON | libc::ISIG | libc::IEXTEN);
            if !echo {
                mode.c_lflag &= !(libc::ECHO | libc::ECHONL);
            }
            mode.c_iflag &= !libc::IXON;
            mode.c_cc[libc::VMIN] = 1;
            mode.c_cc[libc::VTIME] = 0;
            if libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &mode) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(original, false))
        }
    }
    fn restore(&mut self) -> io::Result<()> {
        if self.1 {
            return Ok(());
        }
        if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.0) } != 0 {
            return Err(io::Error::last_os_error());
        }
        self.1 = true;
        Ok(())
    }
}

#[cfg(windows)]
mod windows {
    use super::io;
    use std::os::windows::io::AsRawHandle;
    type Handle = *mut std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(kind: u32) -> Handle;
        fn GetConsoleMode(handle: Handle, mode: *mut u32) -> i32;
        fn SetConsoleMode(handle: Handle, mode: u32) -> i32;
        fn WriteConsoleW(
            handle: Handle,
            buffer: *const u16,
            count: u32,
            written: *mut u32,
            reserved: *mut std::ffi::c_void,
        ) -> i32;
    }
    pub(super) struct TerminalMode(Handle, u32, bool);
    impl TerminalMode {
        pub(super) fn enter(_echo: bool) -> io::Result<Self> {
            unsafe {
                let handle = GetStdHandle(-10i32 as u32); // STD_INPUT_HANDLE
                let mut original = 0;
                if GetConsoleMode(handle, &mut original) == 0 {
                    return Err(io::Error::last_os_error());
                }
                // Disable processed, line and echo input for immediate character reads.
                if SetConsoleMode(handle, original & !0x0007) == 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(Self(handle, original, false))
            }
        }
        pub(super) fn original_echo(&self) -> bool {
            self.1 & 0x0004 != 0 // ENABLE_ECHO_INPUT
        }
        pub(super) fn echo(value: &str) -> io::Result<()> {
            // Echo belongs to the console, not redirected guest stdout.
            // Use UTF-16 console output independent of the active code page.
            let console = std::fs::OpenOptions::new().write(true).open("CONOUT$")?;
            let units: Vec<u16> = value.encode_utf16().collect();
            let mut written = 0;
            if unsafe {
                WriteConsoleW(
                    console.as_raw_handle(),
                    units.as_ptr(),
                    units.len() as u32,
                    &mut written,
                    std::ptr::null_mut(),
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            if written != units.len() as u32 {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "incomplete console echo",
                ));
            }
            Ok(())
        }
        pub(super) fn restore(&mut self) -> io::Result<()> {
            if self.2 {
                return Ok(());
            }
            if unsafe { SetConsoleMode(self.0, self.1) } == 0 {
                return Err(io::Error::last_os_error());
            }
            self.2 = true;
            Ok(())
        }
    }
}
#[cfg(windows)]
use windows::TerminalMode;

#[cfg(not(any(unix, windows)))]
struct TerminalMode;
#[cfg(not(any(unix, windows)))]
impl TerminalMode {
    fn enter(_echo: bool) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "immediate terminal input unavailable",
        ))
    }
    fn restore(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for TerminalMode {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_one_scalar_and_preserves_the_rest() {
        let mut input = io::Cursor::new("Aä😀\nrest\n".as_bytes());
        for (expected, echo) in [("A", true), ("ä", false), ("😀", true), ("\n", false)] {
            assert_eq!(read(&mut input, false, echo).unwrap(), expected);
        }
        let mut rest = String::new();
        input.read_line(&mut rest).unwrap();
        assert_eq!(rest, "rest\n");
        assert_eq!(
            read(&mut input, false, true).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
    #[test]
    fn rejects_invalid_and_incomplete_utf8() {
        assert_eq!(
            read(&mut io::Cursor::new([0xff]), false, false)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(
            read(&mut io::Cursor::new([0xf0, 0x9f]), false, false)
                .unwrap_err()
                .kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
}
