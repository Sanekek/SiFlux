//! Native Linux Wayland touchpad pinch-to-zoom (`zwp_pointer_gestures_v1`).
//!
//! `winit 0.30` does not bind `zwp_pointer_gestures_v1` on Wayland, so macOS/iOS
//! receive `Event::Zoom` while Linux Wayland does not. This module attaches a
//! dedicated `wl_event_queue` to the existing foreign `wl_display`, binds
//! `zwp_pointer_gestures_v1` to `wl_seat` pointers, and feeds pinch scale deltas
//! back into egui as `Event::Zoom`.

#[cfg(target_os = "linux")]
mod imp {
    use eframe::egui::Context;
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    use std::os::fd::{AsFd, AsRawFd};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use wayland_client::{
        Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
        backend::Backend,
        protocol::{wl_pointer, wl_registry, wl_seat},
    };
    use wayland_protocols::wp::pointer_gestures::zv1::client::{
        zwp_pointer_gesture_pinch_v1, zwp_pointer_gestures_v1,
    };

    struct State {
        gestures: Option<zwp_pointer_gestures_v1::ZwpPointerGesturesV1>,
        seats: Vec<wl_seat::WlSeat>,
        pointers: Vec<(
            wl_seat::WlSeat,
            wl_pointer::WlPointer,
            Option<zwp_pointer_gesture_pinch_v1::ZwpPointerGesturePinchV1>,
        )>,
        last_scale: f64,
        pending: Arc<Mutex<f32>>,
        ctx: Context,
    }

    impl State {
        fn bind_pinches(&mut self, qh: &QueueHandle<Self>) {
            let Some(gestures) = &self.gestures else {
                return;
            };
            for (_, pointer, pinch) in &mut self.pointers {
                if pinch.is_none() {
                    *pinch = Some(gestures.get_pinch_gesture(pointer, qh, ()));
                }
            }
        }

        fn destroy_all(&mut self) {
            for (_, pointer, pinch) in self.pointers.drain(..) {
                if let Some(pinch) = pinch {
                    pinch.destroy();
                }
                pointer.release();
            }
            if let Some(gestures) = self.gestures.take()
                && gestures.version() >= 2
            {
                gestures.release();
            }
            self.seats.clear();
        }
    }

    impl Dispatch<wl_registry::WlRegistry, ()> for State {
        fn event(
            state: &mut Self,
            registry: &wl_registry::WlRegistry,
            event: wl_registry::Event,
            _: &(),
            _: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global { name, interface, version } = event {
                match interface.as_str() {
                    "zwp_pointer_gestures_v1" if state.gestures.is_none() => {
                        state.gestures =
                            Some(registry.bind::<zwp_pointer_gestures_v1::ZwpPointerGesturesV1, _, _>(
                                name,
                                version.min(3),
                                qh,
                                (),
                            ));
                        state.bind_pinches(qh);
                    }
                    "wl_seat" => {
                        let seat = registry.bind::<wl_seat::WlSeat, _, _>(name, version.min(7), qh, ());
                        state.seats.push(seat);
                    }
                    _ => {}
                }
            }
        }
    }

    impl Dispatch<wl_seat::WlSeat, ()> for State {
        fn event(
            state: &mut Self,
            seat: &wl_seat::WlSeat,
            event: wl_seat::Event,
            _: &(),
            _: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(caps) } = event {
                let has_pointer = caps.contains(wl_seat::Capability::Pointer);
                if has_pointer {
                    if !state.pointers.iter().any(|(s, _, _)| s == seat) {
                        let pointer = seat.get_pointer(qh, ());
                        let pinch = state.gestures.as_ref().map(|g| g.get_pinch_gesture(&pointer, qh, ()));
                        state.pointers.push((seat.clone(), pointer, pinch));
                    }
                } else {
                    state.pointers.retain(|(s, pointer, pinch)| {
                        if s == seat {
                            if let Some(pinch) = pinch {
                                pinch.destroy();
                            }
                            pointer.release();
                            false
                        } else {
                            true
                        }
                    });
                }
            }
        }
    }

    impl Dispatch<wl_pointer::WlPointer, ()> for State {
        fn event(
            _: &mut Self,
            _: &wl_pointer::WlPointer,
            _: wl_pointer::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<zwp_pointer_gestures_v1::ZwpPointerGesturesV1, ()> for State {
        fn event(
            _: &mut Self,
            _: &zwp_pointer_gestures_v1::ZwpPointerGesturesV1,
            _: zwp_pointer_gestures_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<zwp_pointer_gesture_pinch_v1::ZwpPointerGesturePinchV1, ()> for State {
        fn event(
            state: &mut Self,
            _: &zwp_pointer_gesture_pinch_v1::ZwpPointerGesturePinchV1,
            event: zwp_pointer_gesture_pinch_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                zwp_pointer_gesture_pinch_v1::Event::Begin { .. } => {
                    state.last_scale = 1.0;
                }
                zwp_pointer_gesture_pinch_v1::Event::Update { scale, .. } => {
                    if let Some(factor) = pinch_step(state.last_scale, scale) {
                        state.last_scale = scale;
                        *state.pending.lock().unwrap_or_else(|e| e.into_inner()) *= factor;
                        state.ctx.request_repaint();
                    } else if scale.is_finite() && scale > 0.0 {
                        state.last_scale = scale;
                    }
                }
                zwp_pointer_gesture_pinch_v1::Event::End { .. } => {
                    state.last_scale = 1.0;
                }
                _ => {}
            }
        }
    }

    pub(crate) fn pinch_step(last_scale: f64, scale: f64) -> Option<f32> {
        if !scale.is_finite() || scale <= 0.0 || !last_scale.is_finite() || last_scale <= 0.0 {
            return None;
        }
        let factor = (scale / last_scale) as f32;
        (factor.is_finite() && factor > 0.0 && (factor - 1.0).abs() > f32::EPSILON).then_some(factor)
    }

    pub struct Pinch {
        pending: Arc<Mutex<f32>>,
        wake_fd: libc::c_int,
        thread: Option<JoinHandle<()>>,
    }

    impl Pinch {
        pub fn start(cc: &eframe::CreationContext<'_>) -> Option<Self> {
            let RawDisplayHandle::Wayland(handle) = cc.display_handle().ok()?.as_raw() else {
                return None;
            };
            // Safety: `eframe` keeps the Wayland display alive until after `App::on_exit`,
            // where `Pinch::stop` joins the listener thread and drops all Wayland proxies.
            let backend = unsafe { Backend::from_foreign_display(handle.display.as_ptr().cast()) };
            let conn = Connection::from_backend(backend);
            let mut queue: EventQueue<State> = conn.new_event_queue();
            let qh = queue.handle();
            let pending = Arc::new(Mutex::new(1.0_f32));
            let mut state = State {
                gestures: None,
                seats: Vec::new(),
                pointers: Vec::new(),
                last_scale: 1.0,
                pending: Arc::clone(&pending),
                ctx: cc.egui_ctx.clone(),
            };
            let _registry = conn.display().get_registry(&qh, ());
            if queue.roundtrip(&mut state).is_err() || state.gestures.is_none() {
                state.destroy_all();
                let _ = conn.flush();
                return None;
            }
            // Second roundtrip receives `wl_seat::Capabilities` and binds pinch gestures.
            let _ = queue.roundtrip(&mut state);
            let wake_fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
            if wake_fd < 0 {
                state.destroy_all();
                let _ = conn.flush();
                return None;
            }
            let thread = std::thread::Builder::new()
                .name("siflux-pinch".into())
                .spawn(move || run_loop(conn, queue, state, _registry, wake_fd))
                .ok()?;
            Some(Self { pending, wake_fd, thread: Some(thread) })
        }

        pub fn take_zoom(&self) -> Option<f32> {
            let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            let factor = std::mem::replace(&mut *guard, 1.0);
            (factor.is_finite() && factor > 0.0 && (factor - 1.0).abs() > f32::EPSILON).then_some(factor)
        }

        pub fn stop(&mut self) {
            if let Some(thread) = self.thread.take() {
                let one: u64 = 1;
                unsafe {
                    let _ = libc::write(self.wake_fd, (&raw const one).cast(), std::mem::size_of::<u64>());
                }
                let _ = thread.join();
                unsafe {
                    libc::close(self.wake_fd);
                }
                self.wake_fd = -1;
            }
        }
    }

    impl Drop for Pinch {
        fn drop(&mut self) {
            self.stop();
        }
    }

    fn run_loop(
        conn: Connection,
        mut queue: EventQueue<State>,
        mut state: State,
        _registry: wl_registry::WlRegistry,
        wake_fd: libc::c_int,
    ) {
        let _ = conn.flush();
        loop {
            if queue.dispatch_pending(&mut state).is_err() {
                break;
            }
            let wl_fd = queue.as_fd().as_raw_fd();
            let mut fds = [
                libc::pollfd { fd: wl_fd, events: libc::POLLIN, revents: 0 },
                libc::pollfd { fd: wake_fd, events: libc::POLLIN, revents: 0 },
            ];
            let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
            if rc < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if fds[1].revents != 0 || (fds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                break;
            }
            // Never call `prepare_read()` or `read_events()` on winit's shared display:
            // winit reads the socket and routes pinch events into our `wl_event_queue`.
            let Ok(mut count) = queue.dispatch_pending(&mut state) else {
                break;
            };
            if count == 0 {
                std::thread::yield_now();
                let Ok(more) = queue.dispatch_pending(&mut state) else {
                    break;
                };
                count += more;
            }
            if count == 0 {
                // Avoid busy-spinning while winit is mid-frame and hasn't read `wl_fd` yet.
                let mut wake = libc::pollfd { fd: wake_fd, events: libc::POLLIN, revents: 0 };
                if unsafe { libc::poll(&mut wake, 1, 2) } > 0 {
                    break;
                }
            }
        }
        state.destroy_all();
        let _ = conn.flush();
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    pub struct Pinch;

    impl Pinch {
        pub fn start(_: &eframe::CreationContext<'_>) -> Option<Self> {
            None
        }

        pub fn take_zoom(&self) -> Option<f32> {
            None
        }

        pub fn stop(&mut self) {}
    }
}

pub use imp::Pinch;

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::imp::pinch_step;

    #[test]
    fn pinch_step_computes_incremental_scale_ratios() {
        let s1 = pinch_step(1.0, 1.25).unwrap();
        assert!((s1 - 1.25).abs() < 1e-6);
        let s2 = pinch_step(1.25, 1.50).unwrap();
        assert!((s2 - 1.2).abs() < 1e-6);
        let out = pinch_step(1.50, 0.75).unwrap();
        assert!((out - 0.5).abs() < 1e-6);
        assert!(pinch_step(1.0, 1.0).is_none());
        assert!(pinch_step(1.0, 0.0).is_none());
        assert!(pinch_step(0.0, 1.2).is_none());
    }
}
