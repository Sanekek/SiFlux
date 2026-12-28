//! The file dialogs of Windows and macOS.
use super::{MultiRequest, Request};
use eframe::egui::Context;
use std::{
    io,
    pin::pin,
    sync::{Arc, mpsc},
    task::{Poll, Wake, Waker},
    thread::{self, Thread},
};

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Runs a future on this thread.
fn wait<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut std::task::Context::from_waker(&waker)) {
            return value;
        }
        thread::park();
    }
}

/// The active window of this thread. Windows keeps the dialog in front of it. macOS finds it alone.
#[cfg(windows)]
struct Owner;

#[cfg(windows)]
mod owner {
    use super::Owner;
    use raw_window_handle::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;

    impl HasWindowHandle for Owner {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            // SAFETY: takes nothing.
            let window = unsafe { GetActiveWindow() } as isize;
            let window = Win32WindowHandle::new(window.try_into().map_err(|_| HandleError::Unavailable)?);
            // SAFETY: a window of this thread, which cannot close while the dialog disables it.
            Ok(unsafe { WindowHandle::borrow_raw(window.into()) })
        }
    }

    impl HasDisplayHandle for Owner {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Ok(DisplayHandle::windows())
        }
    }
}

/// Call this from the window's thread, where macOS wants its dialogs to start. Dropping the request
/// ignores the answer.
pub fn open(ctx: Context, title: &'static str, zip: bool) -> io::Result<Request> {
    let dialog = rfd::AsyncFileDialog::new().set_title(title);
    #[cfg(windows)]
    let dialog = dialog.set_parent(&Owner);
    let (send, result) = mpsc::channel();
    let picked: std::pin::Pin<Box<dyn Future<Output = _> + Send>> = if zip {
        Box::pin(dialog.add_filter("ZIP archive", &["zip"]).pick_file())
    } else {
        Box::pin(dialog.pick_folder())
    };
    thread::Builder::new().name("siflux-chooser".into()).spawn(move || {
        let path = wait(picked).map(|file| file.path().to_path_buf());
        if send.send(Ok(path)).is_ok() {
            ctx.request_repaint();
        }
    })?;
    Ok(Request { result })
}

pub fn open_images(ctx: Context, title: &'static str) -> io::Result<MultiRequest> {
    let dialog = rfd::AsyncFileDialog::new().set_title(title).add_filter("Images", &["png", "jpg", "jpeg", "bmp"]);
    #[cfg(windows)]
    let dialog = dialog.set_parent(&Owner);
    let (send, result) = mpsc::channel();
    let picked = dialog.pick_files();
    thread::Builder::new().name("siflux-chooser".into()).spawn(move || {
        let paths = wait(picked).unwrap_or_default().into_iter().map(|file| file.path().to_path_buf()).collect();
        if send.send(Ok(paths)).is_ok() {
            ctx.request_repaint();
        }
    })?;
    Ok(MultiRequest { result })
}

#[test]
fn waits_for_an_answer_from_another_thread() {
    let (send, receive) = mpsc::channel::<Waker>();
    let other = thread::spawn(move || {
        let waker = receive.recv().unwrap();
        thread::sleep(std::time::Duration::from_millis(30));
        waker.wake();
    });
    let mut asked = false;
    let answer = wait(std::future::poll_fn(|cx| {
        if std::mem::replace(&mut asked, true) {
            return Poll::Ready(7);
        }
        send.send(cx.waker().clone()).unwrap();
        Poll::Pending
    }));
    assert_eq!(answer, 7);
    other.join().unwrap();
}
