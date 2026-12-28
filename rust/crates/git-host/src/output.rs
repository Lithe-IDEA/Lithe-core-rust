//! Interruptible child output. A breakaway process may keep its inherited
//! writers open after the managed process tree has already been disposed.

pub use native::OutputShutdown;

// A reader can be forwarding an earlier message when the child exits.
// Drain only one snapshot of the queued bytes per stream. A descendant
// retaining the writer must not extend that snapshot or postpone EOF.
const MAX_FINAL_BYTES: usize = 1024 * 1024;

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
                remaining: None,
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
        remaining: Option<usize>,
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
                    let remaining = match self.remaining {
                        Some(n) => n,
                        None => {
                            let mut available: libc::c_int = 0;
                            // SAFETY: FIONREAD writes one int. This reader owns
                            // the only read end, so the bytes cannot disappear.
                            if unsafe { libc::ioctl(fds[1].fd, libc::FIONREAD, &mut available) } < 0
                            {
                                return Err(io::Error::last_os_error());
                            }
                            let n = (available.max(0) as usize).min(super::MAX_FINAL_BYTES);
                            self.remaining = Some(n);
                            n
                        }
                    };
                    let take = buf.len().min(remaining);
                    let n = if take == 0 {
                        0
                    } else {
                        self.source.read(&mut buf[..take])?
                    };
                    self.remaining = Some(remaining - n);
                    return Ok(n);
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
            ERROR_BROKEN_PIPE, ERROR_HANDLE_EOF, ERROR_IO_PENDING, ERROR_OPERATION_ABORTED,
            ERROR_PIPE_NOT_CONNECTED, FALSE, TRUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Storage::FileSystem::ReadFile,
        System::{
            Pipes::PeekNamedPipe,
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
                remaining: None,
            };
            Ok((reader, Stdio::from(writer)))
        }

        /// Interrupt pending reads and let the readers drain queued bytes.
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
        remaining: Option<usize>,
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
            loop {
                if self.remaining.is_none() {
                    // SAFETY: The event is owned for the entire read.
                    match unsafe { WaitForSingleObject(self.signal.as_raw_handle(), 0) } {
                        WAIT_OBJECT_0 => self.remaining = Some(self.queued()?),
                        WAIT_TIMEOUT => {}
                        _ => return Err(io::Error::last_os_error()),
                    }
                }
                let take = self.remaining.unwrap_or(buf.len()).min(buf.len());
                if take == 0 {
                    return Ok(0);
                }
                match self.read_chunk(&mut buf[..take]) {
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => return Err(error),
                    Ok(n) => {
                        if let Some(left) = &mut self.remaining {
                            *left -= n;
                        }
                        return Ok(n);
                    }
                }
            }
        }
    }

    impl Reader {
        fn queued(&self) -> io::Result<usize> {
            let mut n = 0;
            // SAFETY: Peek only requests a byte count from our pipe. No
            // competing reader can consume any of those bytes.
            if unsafe {
                PeekNamedPipe(
                    self.pipe.as_raw_handle(),
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut n,
                    std::ptr::null_mut(),
                )
            } == 0
            {
                return read_error(io::Error::last_os_error());
            }
            Ok((n as usize).min(super::MAX_FINAL_BYTES))
        }

        fn read_chunk(&self, buf: &mut [u8]) -> io::Result<usize> {
            let handles = [self.signal.as_raw_handle(), self.event.as_raw_handle()];
            let pipe = self.pipe.as_raw_handle();
            let mut count = 0;
            let mut op = OVERLAPPED {
                hEvent: handles[1],
                ..Default::default()
            };
            let len = buf.len().min(u32::MAX as usize) as u32;
            let mut shutdown = false;
            let mut wait_error = None;
            // SAFETY: ReadFile resets the event for a pending read. The buffer,
            // OVERLAPPED and handles remain live until completion, including on
            // cancellation or wait failure. Only this thread issues reads.
            unsafe {
                if ReadFile(pipe, buf.as_mut_ptr(), len, std::ptr::null_mut(), &mut op) == 0 {
                    let error = io::Error::last_os_error();
                    if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                        return read_error(error);
                    }
                    // A draining read is limited to bytes already in the
                    // pipe. GetOverlappedResult below joins its completion.
                    if self.remaining.is_none() {
                        let wait = WaitForMultipleObjects(2, handles.as_ptr(), FALSE, INFINITE);
                        if wait != WAIT_OBJECT_0 + 1 {
                            shutdown = wait == WAIT_OBJECT_0;
                            if !shutdown {
                                wait_error = Some(io::Error::last_os_error());
                            }
                            CancelIoEx(pipe, &op);
                        }
                    }
                }
                // Always join the operation, including immediate success and
                // cancellation. If completion raced shutdown its bytes already
                // left the pipe and must still be delivered.
                let ok = GetOverlappedResult(pipe, &op, &mut count, TRUE);
                if let Some(error) = wait_error {
                    return Err(error);
                }
                if ok == 0 {
                    let error = io::Error::last_os_error();
                    if shutdown && error.raw_os_error() == Some(ERROR_OPERATION_ABORTED as i32) {
                        return Err(io::ErrorKind::Interrupted.into());
                    }
                    return read_error(error);
                }
            }
            Ok(count as usize)
        }
    }
}
