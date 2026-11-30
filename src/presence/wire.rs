//! Bounded Discord framing. A single absolute deadline covers partial I/O,
//! pings, unrelated events, and the command acknowledgment.
use serde_json::Value;
use socket2::{Domain, SockAddr, Socket, Type};
use std::{
    io::{self, Read, Write},
    os::fd::AsRawFd,
    os::unix::net::UnixStream,
    path::Path,
    time::Instant,
};

const MAX_FRAME: usize = 64 * 1024;

pub(super) struct Channel(UnixStream);

impl Channel {
    pub(super) fn connect(path: &Path, deadline: Instant) -> Result<Self, String> {
        let socket = Socket::new(Domain::UNIX, Type::STREAM, None).map_err(io_error)?;
        let address = SockAddr::unix(path).map_err(io_error)?;
        socket
            .connect_timeout(&address, remaining(deadline)?)
            .map_err(io_error)?;
        socket.set_nonblocking(true).map_err(io_error)?;
        let fd: std::os::fd::OwnedFd = socket.into();
        Ok(Self(fd.into()))
    }

    pub(super) fn send(
        &mut self,
        opcode: u32,
        value: &Value,
        deadline: Instant,
    ) -> Result<(), String> {
        let data = serde_json::to_vec(value).map_err(|_| "Discord IPC JSON encoding failed")?;
        if data.len() > MAX_FRAME {
            return Err("Discord IPC frame exceeds size limit".into());
        }
        let mut frame = Vec::with_capacity(data.len() + 8);
        frame.extend_from_slice(&opcode.to_le_bytes());
        frame.extend_from_slice(&(data.len() as u32).to_le_bytes());
        frame.extend_from_slice(&data);
        let mut pending = frame.as_slice();
        while !pending.is_empty() {
            self.wait(libc::POLLOUT, deadline)?;
            match self.0.write(pending) {
                Ok(0) => return Err("Discord IPC socket closed during write".into()),
                Ok(count) => pending = &pending[count..],
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                    ) =>
                {
                    continue
                }
                Err(error) => return Err(io_error(error)),
            }
        }
        Ok(())
    }

    fn read(&mut self, mut pending: &mut [u8], deadline: Instant) -> Result<(), String> {
        while !pending.is_empty() {
            self.wait(libc::POLLIN, deadline)?;
            match self.0.read(pending) {
                Ok(0) => return Err("Discord IPC socket closed during read".into()),
                Ok(count) => pending = &mut pending[count..],
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                    ) =>
                {
                    continue
                }
                Err(error) => return Err(io_error(error)),
            }
        }
        Ok(())
    }

    fn wait(&self, events: i16, deadline: Instant) -> Result<(), String> {
        loop {
            let millis = remaining(deadline)?
                .as_millis()
                .saturating_add(1)
                .min(i32::MAX as u128);
            let mut fd = libc::pollfd {
                fd: self.0.as_raw_fd(),
                events,
                revents: 0,
            };
            // SAFETY: fd points to one initialized pollfd for this owned, live
            // socket; poll only writes revents and cannot outlive the borrow.
            let result = unsafe { libc::poll(&mut fd, 1, millis as i32) };
            if result > 0 {
                // HUP/ERR also wake us: read/write reports EOF or the OS error.
                return Ok(());
            }
            if result == 0 {
                continue; // Recheck the absolute deadline, including rounding.
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(io_error(error));
            }
        }
    }

    pub(super) fn frame(&mut self, deadline: Instant) -> Result<Value, String> {
        loop {
            let mut header = [0; 8];
            self.read(&mut header, deadline)?;
            let opcode = u32::from_le_bytes(header[..4].try_into().expect("four-byte opcode"));
            let size =
                u32::from_le_bytes(header[4..].try_into().expect("four-byte length")) as usize;
            if size > MAX_FRAME {
                return Err("Discord IPC frame exceeds size limit".into());
            }
            let mut data = vec![0; size];
            self.read(&mut data, deadline)?;
            let value = serde_json::from_slice(&data).map_err(|_| "Discord IPC JSON is invalid")?;
            match opcode {
                1 => return Ok(value),
                2 => return Err("Discord closed the IPC connection".into()),
                3 => self.send(4, &value, deadline)?,
                4 => continue,
                _ => return Err("Discord IPC opcode is invalid".into()),
            }
        }
    }
}

fn remaining(deadline: Instant) -> Result<std::time::Duration, String> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|duration| !duration.is_zero())
        .ok_or_else(|| "Discord IPC operation timed out".into())
}

fn io_error(error: io::Error) -> String {
    // Include OS diagnostics, never the listening payload or remote error data.
    format!("Discord IPC I/O failed: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn nonreading_peer_cannot_block_writes_past_deadline() {
        let (sender, _nonreading_peer) = UnixStream::pair().unwrap();
        socket2::SockRef::from(&sender)
            .set_send_buffer_size(1024)
            .unwrap();
        sender.set_nonblocking(true).unwrap();
        let mut channel = Channel(sender);
        let start = Instant::now();
        let result = channel.send(
            1,
            &Value::String("x".repeat(64000)),
            start + Duration::from_millis(100),
        );
        assert!(result.unwrap_err().contains("timed out"));
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn oversized_outgoing_frames_are_rejected_before_writing() {
        let (sender, _peer) = UnixStream::pair().unwrap();
        sender.set_nonblocking(true).unwrap();
        let mut channel = Channel(sender);
        assert!(channel
            .send(
                1,
                &Value::String("x".repeat(65537)),
                Instant::now() + Duration::from_secs(1),
            )
            .unwrap_err()
            .contains("size limit"));
    }
}
