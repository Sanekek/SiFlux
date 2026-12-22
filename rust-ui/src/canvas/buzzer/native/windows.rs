use super::{BLOCKS, PATIENCE};
use std::{io, mem::size_of, ptr};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
    Media::{
        Audio::{
            CALLBACK_EVENT, HWAVEOUT, WAVE_FORMAT_PCM, WAVE_MAPPER, WAVEFORMATEX, WAVEHDR, WHDR_DONE,
            waveOutClose, waveOutOpen, waveOutPrepareHeader, waveOutReset, waveOutUnprepareHeader, waveOutWrite,
        },
        MMSYSERR_NOERROR,
    },
    System::Threading::{CreateEventW, WaitForSingleObject},
};

const HEADER: u32 = size_of::<WAVEHDR>() as u32;

struct Block {
    header: WAVEHDR,
    pcm: [u8; 160],
}

pub struct Output {
    device: HWAVEOUT,
    // Set whenever the device finishes a block.
    finished: HANDLE,
    // The device writes to a block until it is unprepared, so they stay behind raw pointers.
    blocks: Vec<*mut Block>,
    next: usize,
}

fn check(code: u32) -> io::Result<()> {
    match code {
        MMSYSERR_NOERROR => Ok(()),
        _ => Err(io::Error::other(format!("Check the sound output in the Windows settings (error {code})"))),
    }
}

impl Output {
    pub fn new() -> io::Result<Self> {
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: 8000,
            nAvgBytesPerSec: 16000,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        // SAFETY: an unnamed event that resets itself, closed on drop.
        let finished = unsafe { CreateEventW(ptr::null(), 0, 0, ptr::null()) };
        if finished.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut output = Self { device: ptr::null_mut(), finished, blocks: Vec::new(), next: 0 };
        // SAFETY: the format and the handle outlive the call, and the event outlives the device.
        check(unsafe {
            waveOutOpen(&mut output.device, WAVE_MAPPER, &format, finished as usize, 0, CALLBACK_EVENT)
        })?;
        for _ in 0..BLOCKS {
            // SAFETY: an all-zero header is valid, and the block stays in place until it is unprepared.
            let block = Box::into_raw(Box::new(Block { header: unsafe { std::mem::zeroed() }, pcm: [0; 160] }));
            unsafe {
                (*block).header.lpData = (&raw mut (*block).pcm).cast();
                (*block).header.dwBufferLength = 160;
                if let Err(e) = check(waveOutPrepareHeader(output.device, &raw mut (*block).header, HEADER)) {
                    drop(Box::from_raw(block));
                    return Err(e);
                }
                // Free to use.
                (*block).header.dwFlags |= WHDR_DONE;
            }
            output.blocks.push(block);
        }
        Ok(output)
    }

    /// Queue a block. Waits while all of them are still to be heard.
    pub fn write(&mut self, pcm: &[u8; 160]) -> io::Result<()> {
        let block = self.blocks[self.next];
        // SAFETY: the block is alive, and the device leaves it alone once it is marked as done.
        unsafe {
            while (&raw const (*block).header.dwFlags).read_volatile() & WHDR_DONE == 0 {
                if WaitForSingleObject(self.finished, PATIENCE.as_millis() as u32) != WAIT_OBJECT_0 {
                    return Err(io::ErrorKind::TimedOut.into());
                }
            }
            (*block).pcm = *pcm;
            check(waveOutWrite(self.device, &raw mut (*block).header, HEADER))?;
        }
        self.next = (self.next + 1) % self.blocks.len();
        Ok(())
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        // SAFETY: a reset returns every block, so all can be unprepared. One that cannot is left to
        // the device instead of freed.
        unsafe {
            if !self.device.is_null() {
                waveOutReset(self.device);
                for &block in &self.blocks {
                    if waveOutUnprepareHeader(self.device, &raw mut (*block).header, HEADER) == MMSYSERR_NOERROR {
                        drop(Box::from_raw(block));
                    }
                }
                waveOutClose(self.device);
            }
            CloseHandle(self.finished);
        }
    }
}
