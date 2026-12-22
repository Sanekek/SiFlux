use super::{BLOCKS, PATIENCE};
use std::{
    ffi::c_void,
    io, ptr,
    sync::mpsc::{self, Receiver, Sender},
};

/// `AudioStreamBasicDescription`
#[repr(C)]
struct Format {
    sample_rate: f64,
    id: u32,
    flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels_per_frame: u32,
    bits_per_channel: u32,
    reserved: u32,
}

/// The start of `AudioQueueBuffer`. The queue makes and frees them.
#[repr(C)]
struct Buffer {
    capacity: u32,
    data: *mut c_void,
    size: u32,
}

type Queue = *mut c_void;
type Callback = extern "C" fn(*mut c_void, Queue, *mut Buffer);

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioQueueNewOutput(
        format: *const Format,
        callback: Callback,
        data: *mut c_void,
        run_loop: *const c_void,
        mode: *const c_void,
        flags: u32,
        queue: *mut Queue,
    ) -> i32;
    fn AudioQueueAllocateBuffer(queue: Queue, size: u32, buffer: *mut *mut Buffer) -> i32;
    fn AudioQueueEnqueueBuffer(queue: Queue, buffer: *mut Buffer, count: u32, packets: *const c_void) -> i32;
    fn AudioQueueStart(queue: Queue, time: *const c_void) -> i32;
    fn AudioQueueDispose(queue: Queue, immediate: u8) -> i32;
}

struct Free(*mut Buffer);

// SAFETY: a buffer is used by the queue's thread or by ours, never by both.
unsafe impl Send for Free {}

/// Runs on the queue's own thread when a buffer was heard.
extern "C" fn heard(data: *mut c_void, _: Queue, buffer: *mut Buffer) {
    // SAFETY: `data` is the sender that lives as long as the queue.
    let _ = unsafe { &*data.cast::<Sender<Free>>() }.send(Free(buffer));
}

pub struct Output {
    queue: Queue,
    free: Receiver<Free>,
    // The queue points to it.
    _heard: Box<Sender<Free>>,
}

fn check(code: i32) -> io::Result<()> {
    match code {
        0 => Ok(()),
        _ => Err(io::Error::other(format!("Check the sound output in System Settings (error {code})"))),
    }
}

impl Output {
    pub fn new() -> io::Result<Self> {
        let format = Format {
            sample_rate: 8000.,
            id: u32::from_be_bytes(*b"lpcm"),
            // Signed whole numbers, packed.
            flags: 4 | 8,
            bytes_per_packet: 2,
            frames_per_packet: 1,
            bytes_per_frame: 2,
            channels_per_frame: 1,
            bits_per_channel: 16,
            reserved: 0,
        };
        let (send, free) = mpsc::channel();
        let sender = Box::new(send.clone());
        let mut output = Self { queue: ptr::null_mut(), free, _heard: sender };
        let data = (&raw const *output._heard).cast_mut().cast();
        // SAFETY: the format outlives the call, and the sender outlives the queue.
        unsafe {
            check(AudioQueueNewOutput(&format, heard, data, ptr::null(), ptr::null(), 0, &mut output.queue))?;
            for _ in 0..BLOCKS {
                let mut buffer = ptr::null_mut();
                check(AudioQueueAllocateBuffer(output.queue, 160, &mut buffer))?;
                let _ = send.send(Free(buffer));
            }
            check(AudioQueueStart(output.queue, ptr::null()))?;
        }
        Ok(output)
    }

    /// Queue a block. Waits while all of them are still to be heard.
    pub fn write(&mut self, pcm: &[u8; 160]) -> io::Result<()> {
        let Free(buffer) = self.free.recv_timeout(PATIENCE).map_err(|_| io::ErrorKind::TimedOut)?;
        // SAFETY: the queue gave this buffer of 160 bytes back, or has not had it yet.
        unsafe {
            ptr::copy_nonoverlapping(pcm.as_ptr(), (*buffer).data.cast(), pcm.len());
            (*buffer).size = pcm.len() as u32;
            check(AudioQueueEnqueueBuffer(self.queue, buffer, 0, ptr::null()))
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        if !self.queue.is_null() {
            // SAFETY: stops at once, calls back no more and frees the buffers.
            unsafe { AudioQueueDispose(self.queue, 1) };
        }
    }
}
