//! Interruptible child output. A breakaway process may keep its inherited
//! writers open after the managed process tree has already been disposed.

pub use native::OutputShutdown;

#[cfg(unix)]
mod native {
    use std::io::{self, PipeReader, PipeWriter, Read};
    use std::os::fd::AsRawFd;
    use std::process::Stdio;
    use std::sync::{Arc, Mutex};

    /// One shutdown signal shared by all of a child's output readers.
    pub struct OutputShutdown {
        signal: Arc<PipeReader>,
        sender: Mutex<Option<PipeWriter>>,
    }

    impl OutputShutdown {
        /// Open the signal pipe before launching the child.
        pub fn new() -> io::Result<Self> {
            let (reader, writer) = io::pipe()?;
            Ok(Self {
                signal: Arc::new(reader),
                sender: Mutex::new(Some(writer)),
            })
        }

        /// The writer becomes a child stream. Only this reader consumes it,
        /// so no other thread can drain bytes between poll and read.
        pub fn pipe(&self) -> io::Result<(impl Read + Send + 'static, Stdio)> {
            let (source, writer) = io::pipe()?;
            let reader = Reader {
                source,
                signal: self.signal.clone(),
            };
            Ok((reader, Stdio::from(writer)))
        }

        /// Closing the sole writer wakes every poll via POLLHUP, including
        /// readers that have not yet started waiting.
        pub fn close(&self) -> io::Result<()> {
            self.sender
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .take();
            Ok(())
        }
    }

    struct Reader {
        source: PipeReader,
        signal: Arc<PipeReader>,
    }

    impl Read for Reader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            let mut fds =
                [self.signal.as_raw_fd(), self.source.as_raw_fd()].map(|fd| libc::pollfd {
                    fd,
                    events: libc::POLLIN,
                    revents: 0,
                });
            loop {
                // SAFETY: Both descriptors stay open and the array is writable
                // for this entire call. No other thread reads the source.
                let count = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, -1) };
                if count < 0 {
                    let error = io::Error::last_os_error();
                    if error.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(error);
                }
                if fds[0].revents != 0 {
                    return Ok(0);
                }
                if fds[1].revents != 0 {
                    match self.source.read(buf) {
                        Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                        result => return result,
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
mod native {
    use crate::platform::{manual_event, output_pair};
    use std::io::{self, Read};
    use std::os::windows::io::{AsRawHandle, OwnedHandle};
    use std::process::Stdio;
    use std::sync::Arc;
    use windows_sys::Win32::{
        Foundation::{
            ERROR_BROKEN_PIPE, ERROR_HANDLE_EOF, ERROR_IO_PENDING, ERROR_PIPE_NOT_CONNECTED, FALSE,
            TRUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Storage::FileSystem::ReadFile,
        System::{
            Threading::{SetEvent, WaitForMultipleObjects, WaitForSingleObject, INFINITE},
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        },
    };

    /// A manual-reset event wakes both child output readers.
    pub struct OutputShutdown(Arc<OwnedHandle>);

    impl OutputShutdown {
        /// Open the shutdown event before launching the child.
        pub fn new() -> io::Result<Self> {
            Ok(Self(Arc::new(manual_event()?)))
        }

        /// Use the same owner-only pipe as the native Git process adapter.
        pub fn pipe(&self) -> io::Result<(impl Read + Send + 'static, Stdio)> {
            let (pipe, writer) = output_pair("backend", false)?;
            let reader = Reader {
                pipe,
                event: manual_event()?,
                signal: self.0.clone(),
            };
            Ok((reader, Stdio::from(writer)))
        }

        /// Interrupt pending reads and prevent any subsequent read.
        pub fn close(&self) -> io::Result<()> {
            // SAFETY: The event is owned until after the call.
            if unsafe { SetEvent(self.0.as_raw_handle()) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }

    struct Reader {
        pipe: OwnedHandle,
        event: OwnedHandle,
        signal: Arc<OwnedHandle>,
    }

    fn read_error(error: io::Error) -> io::Result<usize> {
        match error.raw_os_error().map(|code| code as u32) {
            Some(ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_HANDLE_EOF) => Ok(0),
            _ => Err(error),
        }
    }

    impl Read for Reader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            let handles = [self.signal.as_raw_handle(), self.event.as_raw_handle()];
            // SAFETY: The signal is owned for the entire read.
            match unsafe { WaitForSingleObject(handles[0], 0) } {
                WAIT_OBJECT_0 => return Ok(0),
                WAIT_TIMEOUT => {}
                _ => return Err(io::Error::last_os_error()),
            }
            let pipe = self.pipe.as_raw_handle();
            let mut count = 0;
            let mut op = OVERLAPPED {
                hEvent: handles[1],
                ..Default::default()
            };
            let len = buf.len().min(u32::MAX as usize) as u32;
            // SAFETY: ReadFile resets the event for a pending read. The buffer,
            // OVERLAPPED and handles remain live until completion, including on
            // cancellation or wait failure. Only this thread issues reads.
            unsafe {
                if ReadFile(pipe, buf.as_mut_ptr(), len, std::ptr::null_mut(), &mut op) == 0 {
                    let error = io::Error::last_os_error();
                    if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                        return read_error(error);
                    }
                    let wait = WaitForMultipleObjects(2, handles.as_ptr(), FALSE, INFINITE);
                    if wait != WAIT_OBJECT_0 + 1 {
                        let failure = io::Error::last_os_error();
                        CancelIoEx(pipe, &op);
                        GetOverlappedResult(pipe, &op, &mut count, TRUE);
                        return if wait == WAIT_OBJECT_0 {
                            Ok(0)
                        } else {
                            Err(failure)
                        };
                    }
                }
                // Use the operation's byte count even on immediate success.
                if GetOverlappedResult(pipe, &op, &mut count, TRUE) == 0 {
                    return read_error(io::Error::last_os_error());
                }
            }
            Ok(count as usize)
        }
    }
}
