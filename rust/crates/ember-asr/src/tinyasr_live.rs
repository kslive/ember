//! A TinyASR model session for one capture channel (`TinyASRLiveStream.swift`): frames and
//! replies are serialized per stream so waiting for the recognizer never blocks the caller's UI.

use std::io::Write;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ember_core::TranscriptSegment;

use crate::tinyasr::{TinyASRError, live_updates};

/// One event from the recognizer. An empty partial clears the last provisional line.
#[derive(Debug, Clone, PartialEq)]
pub struct TinyASRLiveUpdate {
    pub committed: Vec<TranscriptSegment>,
    pub partial: Option<TranscriptSegment>,
}

/// Exchange state (Swift's serial queue + `fedSamples` + `pending`).
struct Exchange {
    input: ChildStdin,
    output: ChildStdout,
    fed_samples: usize,
    pending: Vec<u8>,
}

/// Live stream-mode recognizer process. `Send + Sync`; `push` calls are serialized.
pub struct TinyASRLiveStream {
    meeting_id: String,
    exchange: Mutex<Exchange>,
    child: Mutex<Child>,
    stopped: Mutex<bool>,
}

/// `POSIXError(code).localizedDescription`-style message.
fn posix(code: i32) -> TinyASRError {
    TinyASRError::Failed(std::io::Error::from_raw_os_error(code).to_string())
}

impl TinyASRLiveStream {
    pub const MAX_SAMPLES_PER_PUSH: usize = 5120;

    /// Spawns `executable arguments` with piped stdin/stdout (stderr → null) and `F_SETNOSIGPIPE`
    /// on stdin (`TinyASRLiveStream.swift:25-42`).
    pub fn new(executable: &Path, arguments: &[String], meeting_id: &str) -> Result<Self, TinyASRError> {
        let mut child = Command::new(executable)
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let input = child.stdin.take().expect("piped stdin");
        let output = child.stdout.take().expect("piped stdout");
        // SAFETY: fcntl on a pipe fd we own.
        if unsafe { libc::fcntl(input.as_raw_fd(), libc::F_SETNOSIGPIPE, 1) } == -1 {
            let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EIO);
            let _ = child.kill();
            let _ = child.wait();
            return Err(posix(err));
        }
        Ok(Self {
            meeting_id: meeting_id.to_string(),
            exchange: Mutex::new(Exchange { input, output, fed_samples: 0, pending: Vec::new() }),
            child: Mutex::new(child),
            stopped: Mutex::new(false),
        })
    }

    fn is_stopped(&self) -> bool {
        *self.stopped.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Sends one short block and returns its provisional and confirmed text events. Blocks the
    /// calling thread until the reply line arrives (≤ 8 s). Callers that need cancellation call
    /// [`stop`](Self::stop) from another thread (Swift's `onCancel: { self.stop() }`); the pending
    /// push then fails with [`TinyASRError::Cancelled`].
    pub fn push(&self, samples: &[f32]) -> Result<Vec<TinyASRLiveUpdate>, TinyASRError> {
        if samples.is_empty() {
            return Ok(Vec::new());
        }
        if samples.len() > Self::MAX_SAMPLES_PER_PUSH {
            return Err(TinyASRError::Failed(crate::audio_file::FILE_WRITE_UNKNOWN.into()));
        }
        let mut ex = self.exchange.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_stopped() {
            return Err(TinyASRError::Cancelled);
        }
        ex.input.write_all(&Self::pcm_frame(samples))?;
        ex.fed_samples += samples.len();
        let reply = self.read_reply(&mut ex)?;
        live_updates(&reply, &self.meeting_id, ex.fed_samples as f64 / 16000.0)
    }

    /// Terminates the helper (SIGTERM) once; later calls do nothing.
    pub fn stop(&self) {
        let once = {
            let mut s = self.stopped.lock().unwrap_or_else(|e| e.into_inner());
            let was = *s;
            *s = true;
            !was
        };
        if once {
            let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(child.try_wait(), Ok(None)) {
                // SAFETY: signalling our own child (Process.terminate = SIGTERM).
                unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
            }
        }
    }

    /// Frame: `u32 LE count` + `count × i16 LE` of `round(clamp(x, -1, 1) * 32767)`, non-finite → 0.
    pub fn pcm_frame(samples: &[f32]) -> Vec<u8> {
        let mut frame = Vec::with_capacity(4 + 2 * samples.len());
        frame.extend_from_slice(&(samples.len() as u32).to_le_bytes());
        for &sample in samples {
            let clamped = if sample.is_finite() { sample.clamp(-1.0, 1.0) } else { 0.0 };
            // Swift `.rounded()` = schoolbook rounding (half away from zero) = Rust `round`.
            frame.extend_from_slice(&((clamped * 32767.0).round() as i16).to_le_bytes());
        }
        frame
    }

    /// Reads exactly one reply line: `poll(150 ms)` + single `read(8192)` calls, 8 s deadline,
    /// 1 MiB cap (`TinyASRLiveStream.swift:88-117`).
    fn read_reply(&self, ex: &mut Exchange) -> Result<Vec<u8>, TinyASRError> {
        let deadline = Instant::now() + Duration::from_secs(8);
        let fd = ex.output.as_raw_fd();
        loop {
            if let Some(end) = ex.pending.iter().position(|&b| b == b'\n') {
                let line = ex.pending[..end].to_vec();
                ex.pending.drain(..=end);
                return Ok(line);
            }
            if self.is_stopped() {
                return Err(TinyASRError::Cancelled);
            }
            if ex.pending.len() >= 1_048_576 {
                // CocoaError(.fileReadCorruptFile)
                return Err(TinyASRError::Failed("The file couldn’t be opened because it isn’t in the correct format.".into()));
            }
            if Instant::now() >= deadline {
                return Err(posix(libc::ETIMEDOUT));
            }
            let mut pfd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
            // SAFETY: one valid pollfd.
            let ready = unsafe { libc::poll(&mut pfd, 1, 150) };
            if ready == 0 {
                continue;
            }
            if ready < 0 {
                let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EIO);
                if err == libc::EINTR {
                    continue;
                }
                return Err(posix(err));
            }
            let mut bytes = [0u8; 8192];
            // SAFETY: reading into a local buffer of the given length.
            let count = unsafe { libc::read(fd, bytes.as_mut_ptr().cast(), bytes.len()) };
            if count < 0 {
                let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EIO);
                if err == libc::EINTR {
                    continue;
                }
                return Err(posix(err));
            }
            if count == 0 {
                if self.is_stopped() {
                    return Err(TinyASRError::Cancelled);
                }
                return Err(posix(libc::EPIPE));
            }
            ex.pending.extend_from_slice(&bytes[..count as usize]);
        }
    }
}

impl Drop for TinyASRLiveStream {
    fn drop(&mut self) {
        self.stop();
        // Reap the child so no zombie stays behind (Foundation's Process reaps automatically).
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm_frame_uses_little_endian_and_clamps_invalid_samples() {
        assert_eq!(TinyASRLiveStream::pcm_frame(&[0.0, 1.0, -2.0, f32::NAN]), [4, 0, 0, 0, 0, 0, 255, 127, 1, 128, 0, 0]);
    }

    #[test]
    fn stream_reads_small_reply_before_pipe_closes() {
        let stream = std::sync::Arc::new(
            TinyASRLiveStream::new(
                Path::new("/bin/sh"),
                &["-c".into(), "printf '[]\\n'; IFS= read -r line".into()],
                "test",
            )
            .unwrap(),
        );
        let watchdog = {
            let s = stream.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(3));
                s.stop();
            })
        };
        let updates = stream.push(&[0.0]).unwrap();
        assert!(updates.is_empty());
        stream.stop();
        drop(watchdog);
    }
}
