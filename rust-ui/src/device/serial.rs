//! Linux physical serial monitor UI and confirmation flow.
//! Build trust never grants device consent. Opening a port holds it exclusively
//! until disconnected. Extra-safety mode prompts before every connection.
use crate::{
    App, Dialog, Result,
    device::ports::{
        HeaderIcon, MODAL_WIDTH, PickerResult, Ports, action_button, friendly_bridge, modal_footer, modal_header,
        serial_hint, target_card,
    },
    theme::{self, MUTED, TEAL},
};
use eframe::egui::*;
use embedded_lab::desktop::{
    Board, UART_MESSAGE_LIMIT,
    ports::{
        Port,
        monitor::{self, Decision, ReadStatus, Review, WriteError},
    },
    serial::{LineEnd, LineEnds},
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc::{self, SyncSender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const READ_SIZE: usize = 4096;
pub(crate) const RING_LIMIT: usize = 1_048_576;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Opening,
    Connected,
    Disconnected(String),
}

/// Why a session ended that the user did not end.
struct Ended {
    reason: String,
    /// The board is gone from its USB port.
    unplugged: bool,
}

struct Shared {
    total: u64,
    budget_base: u64,
    rx_burst: bool,
    bytes: Vec<u8>,
    lines: LineEnds,
    status: Status,
    ended: Option<Ended>,
    baud: u32,
    tx_pending: bool,
    tx_error: Option<String>,
}

impl Shared {
    fn new(status: Status, baud: u32) -> Self {
        Self {
            total: 0,
            budget_base: 0,
            rx_burst: false,
            bytes: Vec::new(),
            lines: LineEnds::default(),
            status,
            ended: None,
            baud,
            tx_pending: false,
            tx_error: None,
        }
    }

    fn end(&mut self, reason: String, unplugged: bool) {
        self.status = Status::Disconnected(reason.clone());
        self.ended = Some(Ended { reason, unplugged });
        self.tx_pending = false;
    }

    // Keep the shared lock across enqueue and publication so a fast worker
    // cannot clear the pending flag before the sender sets it.
    fn queue(&mut self, tx: &SyncSender<Vec<u8>>, bytes: &[u8]) -> bool {
        if self.status != Status::Connected || self.tx_pending || tx.try_send(bytes.to_vec()).is_err() {
            return false;
        }
        self.tx_pending = true;
        self.tx_error = None;
        true
    }

    fn receive(&mut self, chunk: &[u8], baud: u32, elapsed: Duration) {
        self.push(chunk);
        // 8N1 uses ten bits per byte. Allow one read of queued data and
        // 5% rate variation. Preserve the warning even after RX slows down.
        let nominal = elapsed.as_nanos() * u128::from(baud) / 10_000_000_000;
        let received = self.total.saturating_sub(self.budget_base);
        self.rx_burst |= u128::from(received) > nominal + nominal / 20 + READ_SIZE as u128;
    }

    fn push(&mut self, chunk: &[u8]) {
        self.total = self.total.saturating_add(chunk.len() as u64);
        if chunk.len() >= RING_LIMIT {
            self.bytes.clear();
            self.bytes.extend_from_slice(&chunk[chunk.len() - RING_LIMIT..]);
            return;
        }
        let overflow = (self.bytes.len() + chunk.len()).saturating_sub(RING_LIMIT);
        if overflow > 0 {
            self.bytes.drain(..overflow);
        }
        self.bytes.extend_from_slice(chunk);
    }
}

pub(crate) struct Physical {
    pub(crate) tty: String,
    pub(crate) location: String,
    pub(crate) baud: u32,
    pub(crate) allow_tx: bool,
    stop: Arc<AtomicBool>,
    desired_baud: Arc<AtomicU32>,
    tx: Option<SyncSender<Vec<u8>>>,
    shared: Arc<Mutex<Shared>>,
    handle: Option<JoinHandle<()>>,
    pub(crate) status: Status,
    pub(crate) tx_pending: bool,
    pub(crate) tx_error: Option<String>,
    pub(crate) rx_burst: bool,
    pub(crate) data: (u64, Vec<u8>),
    /// When the lines ended that the plotter has not read yet.
    pub(crate) lines: Vec<LineEnd>,
}

impl Drop for Physical {
    fn drop(&mut self) {
        self.disconnect();
    }
}

impl Physical {
    fn start(review: Review, allow_tx: bool, ctx: Context) -> Result<Self> {
        let (port, location, baud) = review.target();
        let tty = port.tty.clone();
        let location = location.to_owned();
        let decision = if allow_tx {
            Decision::ConfirmBoardResetMonitorAndSend
        } else {
            Decision::ConfirmBoardResetAndMonitor
        };
        let grant = review.decide(decision)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let desired_baud = Arc::new(AtomicU32::new(baud));
        let wanted_baud = desired_baud.clone();
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(1);
        let shared = Arc::new(Mutex::new(Shared::new(Status::Opening, baud)));
        let buf_ref = shared.clone();
        let handle = thread::Builder::new().name("siflux-serial-monitor".into()).spawn(move || {
            let started = Instant::now();
            let mut budget_started = started;
            let mut active_baud = baud;
            let mut session = match grant.open() {
                Ok(session) => session,
                Err(error) => {
                    if let Ok(mut guard) = buf_ref.lock() {
                        guard.end(error.to_string(), false);
                    }
                    ctx.request_repaint();
                    return;
                }
            };
            if let Ok(mut guard) = buf_ref.lock() {
                guard.status = Status::Connected;
            }
            ctx.request_repaint();
            let mut chunk = [0u8; READ_SIZE];
            let mut last_check = Instant::now();
            let mut ended = None;
            while !stop_flag.load(Ordering::Relaxed) {
                let target_baud = wanted_baud.load(Ordering::Relaxed);
                if target_baud != active_baud {
                    match session.set_baud(target_baud) {
                        Ok(()) => {
                            active_baud = target_baud;
                            budget_started = Instant::now();
                            if let Ok(mut guard) = buf_ref.lock() {
                                guard.baud = target_baud;
                                guard.budget_base = guard.total;
                            }
                            ctx.request_repaint();
                        }
                        Err(error) => {
                            wanted_baud.store(active_baud, Ordering::Relaxed);
                            if let Ok(mut guard) = buf_ref.lock() {
                                guard.baud = active_baud;
                                guard.tx_error = Some(error.to_string());
                            }
                            ctx.request_repaint();
                        }
                    }
                }
                match rx.try_recv() {
                    Ok(payload) => match session.write(&payload) {
                        Ok(_) => {
                            if let Ok(mut guard) = buf_ref.lock() {
                                guard.tx_pending = false;
                                guard.tx_error = None;
                            }
                            ctx.request_repaint();
                        }
                        Err(WriteError::Rejected(msg)) => {
                            if let Ok(mut guard) = buf_ref.lock() {
                                guard.tx_pending = false;
                                guard.tx_error = Some(msg);
                            }
                            ctx.request_repaint();
                        }
                        Err(WriteError::Disconnected(msg)) => {
                            if let Ok(mut guard) = buf_ref.lock() {
                                guard.tx_pending = false;
                                guard.tx_error = Some(msg.clone());
                            }
                            ended = Some(msg);
                            break;
                        }
                        Err(WriteError::Uncertain(msg)) => {
                            if let Ok(mut guard) = buf_ref.lock() {
                                guard.tx_pending = false;
                                guard.tx_error = Some(msg.clone());
                            }
                            ended = Some(msg);
                            break;
                        }
                    },
                    Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => {}
                }
                match session.read(&mut chunk) {
                    ReadStatus::Bytes(n) => {
                        if let Ok(mut guard) = buf_ref.lock() {
                            guard.receive(&chunk[..n], active_baud, budget_started.elapsed());
                            let end = guard.total;
                            guard.lines.arrived(&chunk[..n], end, active_baud, started.elapsed());
                        }
                        ctx.request_repaint();
                    }
                    ReadStatus::Empty => {
                        if last_check.elapsed() >= Duration::from_millis(500) {
                            last_check = Instant::now();
                            if let Err(error) = session.check_connected() {
                                ended = Some(error.to_string());
                                break;
                            }
                        }
                        thread::sleep(Duration::from_millis(15));
                    }
                    ReadStatus::Closed(error) => {
                        ended = Some(error);
                        break;
                    }
                }
            }
            // Linux closes the port shortly before it removes the device.
            let deadline = Instant::now() + Duration::from_millis(500);
            let mut unplugged = false;
            while ended.is_some() && !unplugged && !stop_flag.load(Ordering::Relaxed) && Instant::now() < deadline
            {
                thread::sleep(Duration::from_millis(20));
                unplugged = session.is_unplugged();
            }
            drop(session);
            if let Ok(mut guard) = buf_ref.lock() {
                match ended {
                    Some(reason) => guard.end(reason, unplugged),
                    None => {
                        guard.status = Status::Disconnected("Disconnected by user".into());
                        guard.tx_pending = false;
                    }
                }
            }
            ctx.request_repaint();
        })?;
        Ok(Self {
            tty,
            location,
            baud,
            allow_tx,
            stop,
            desired_baud,
            tx: allow_tx.then_some(tx),
            shared,
            handle: Some(handle),
            status: Status::Opening,
            tx_pending: false,
            tx_error: None,
            rx_burst: false,
            data: (0, Vec::new()),
            lines: Vec::new(),
        })
    }

    /// A session on a port that received this. `ended` says that the board was unplugged.
    #[cfg(test)]
    pub(crate) fn received(bytes: &[u8], ended: bool) -> Self {
        let mut shared = Shared::new(Status::Connected, 115200);
        shared.push(bytes);
        if ended {
            shared.end("USB connection lost".into(), true);
        }
        Self::pretend(shared)
    }

    #[cfg(test)]
    fn pretend(shared: Shared) -> Self {
        Self {
            tty: "ttyUSB0".into(),
            location: "3-1".into(),
            baud: 115200,
            allow_tx: false,
            stop: Default::default(),
            desired_baud: Default::default(),
            tx: None,
            shared: Arc::new(Mutex::new(shared)),
            handle: None,
            status: Status::Opening,
            tx_pending: false,
            tx_error: None,
            rx_burst: false,
            data: (0, vec![]),
            lines: vec![],
        }
    }

    pub(crate) fn send(&mut self, bytes: &[u8]) -> bool {
        if !self.allow_tx
            || !self.is_active()
            || self.tx_pending
            || bytes.is_empty()
            || bytes.len() > UART_MESSAGE_LIMIT
        {
            return false;
        }
        let Some(tx) = &self.tx else { return false };
        let Ok(mut guard) = self.shared.lock() else { return false };
        if !guard.queue(tx, bytes) {
            return false;
        }
        self.tx_pending = true;
        self.tx_error = None;
        true
    }

    pub(crate) fn set_baud(&mut self, baud: u32) -> bool {
        if !self.is_active() || !monitor::is_supported_baud(baud) {
            return false;
        }
        self.baud = baud;
        self.desired_baud.store(baud, Ordering::Relaxed);
        true
    }

    pub(crate) fn is_active(&self) -> bool {
        self.handle.is_some() && !matches!(self.status, Status::Disconnected(_))
    }

    fn sync_from_shared(&mut self) {
        if let Ok(mut guard) = self.shared.lock() {
            self.status = guard.status.clone();
            self.baud = guard.baud;
            self.rx_burst = guard.rx_burst;
            self.tx_pending = guard.tx_pending;
            self.tx_error.clone_from(&guard.tx_error);
            if self.data.0 != guard.total {
                self.data.0 = guard.total;
                self.data.1.clone_from(&guard.bytes);
                self.lines.append(&mut guard.lines.take());
            }
        }
    }

    pub(crate) fn poll(&mut self) -> bool {
        self.sync_from_shared();
        if self.handle.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some(handle) = self.handle.take()
        {
            let _ = handle.join();
            self.tx = None;
            self.sync_from_shared();
        }
        self.is_active()
    }

    fn take_ended(&mut self) -> Option<Ended> {
        self.shared.lock().ok()?.ended.take()
    }

    /// Synchronously stop the reader thread and release the tty and USB locks.
    pub(crate) fn disconnect(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.tx = None;
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        self.sync_from_shared();
        if !matches!(self.status, Status::Disconnected(_)) {
            self.status = Status::Disconnected("Disconnected by user".into());
        }
    }

    pub(crate) fn status_label(&self) -> (Color32, String) {
        match &self.status {
            Status::Opening => (theme::rgb(0xdfbf93), format!("Opening /dev/{}…", self.tty)),
            Status::Connected => {
                let mode = if self.allow_tx { "Read/write" } else { "Read-only" };
                (TEAL, format!("/dev/{} · {mode}", self.tty))
            }
            Status::Disconnected(reason) => {
                (theme::rgb(0xdfbf93), format!("Disconnected · /dev/{} · {reason}", self.tty))
            }
        }
    }
}

pub(crate) struct QuickConnect {
    pub(crate) tty: String,
    /// Only reads, for an assistant.
    asked: bool,
    hint: Option<&'static str>,
    handle: JoinHandle<std::result::Result<Review, String>>,
}

impl App {
    /// Say in the status bar that the board went away. Another one could take its place.
    pub(crate) fn poll_serial_end(&mut self) {
        let Some(physical) = &mut self.monitor.physical else { return };
        let Some(Ended { reason, unplugged }) = physical.take_ended() else { return };
        let tty = &physical.tty;
        if !unplugged {
            self.notice = format!("Serial monitor closed /dev/{tty}. {reason}");
            return;
        }
        self.notice = format!("The board on /dev/{tty} was disconnected.");
        if self.selected_port.as_ref().is_some_and(|port| port.tty == *tty) {
            self.agent.uploads.board_left();
        }
        if self.selected_port.as_ref().is_some_and(|port| port.tty == *tty && port.connection.is_some()) {
            self.selected_port = None;
            self.notice += " Connect it and choose its port again.";
        }
    }

    pub(crate) fn ask_serial_connect(&mut self, ctx: &Context) {
        let baud = if monitor::is_supported_baud(self.monitor.baud) { self.monitor.baud } else { 115200 };
        if !self.confirm_hardware
            && let Some(port) = self.selected_port.clone()
        {
            self.start_quick_serial(ctx, port, baud, false);
            return;
        }
        self.dialog = Some(Dialog::SerialConnect(Box::new(Flow::new(ctx, baud, self.selected_port.clone()))));
    }

    pub(crate) fn start_quick_serial(&mut self, ctx: &Context, port: Port, baud: u32, asked: bool) {
        let tty = port.tty.clone();
        let hint = serial_hint(self.board(), &port);
        let wake = ctx.clone();
        match thread::Builder::new().name("serial-monitor-review".into()).spawn(move || {
            let res = monitor::review(&port, baud).map_err(|e| e.to_string());
            wake.request_repaint();
            res
        }) {
            Ok(handle) => {
                self.notice = format!("Connecting to /dev/{tty}…");
                self.serial_connect = Some(QuickConnect { tty, asked, hint, handle });
            }
            Err(error) => {
                self.notice = format!("Could not connect. {error}");
                self.asked_serial_failed(error.to_string());
            }
        }
    }

    pub(crate) fn poll_quick_serial(&mut self, ctx: &Context) {
        let Some(pending) = self.serial_connect.take() else {
            return;
        };
        if !pending.handle.is_finished() {
            ctx.request_repaint_after(Duration::from_millis(50));
            self.serial_connect = Some(pending);
            return;
        }
        let checked = pending.handle.join().unwrap_or_else(|_| Err("Device check failed.".into()));
        if pending.asked {
            if self.reads_board() {
                self.read_for_assistant(ctx, checked);
            }
            return;
        }
        match checked {
            Ok(review) => {
                self.monitor.disconnect_physical();
                match Physical::start(review, true, ctx.clone()) {
                    Ok(session) => {
                        self.monitor.set_physical(session);
                        self.monitor.open_serial();
                        self.notice = format!("Connected to /dev/{}", pending.tty);
                        if let Some(hint) = pending.hint {
                            self.notice += ". ";
                            self.notice += hint;
                        }
                    }
                    Err(error) => {
                        self.notice = format!("Could not connect. {error}");
                    }
                }
            }
            Err(error) => {
                self.notice = format!("Could not connect. {error}");
            }
        }
    }
}

impl App {
    /// Opens the port without a way to send anything, and shows no panel.
    fn read_for_assistant(&mut self, ctx: &Context, checked: std::result::Result<Review, String>) {
        let session =
            checked.and_then(|review| Physical::start(review, false, ctx.clone()).map_err(|e| e.to_string()));
        match session {
            Ok(session) => self.monitor.set_physical(session),
            Err(error) => self.asked_serial_failed(error),
        }
    }
}

pub(crate) enum Flow {
    Pick { ports: Ports, baud: u32 },
    Checking { handle: JoinHandle<std::result::Result<Review, String>>, baud: u32 },
    Confirm { review: Box<Review>, checked: bool, allow_tx: bool },
    Failed(String),
}

impl Flow {
    pub(crate) fn new(ctx: &Context, baud: u32, selected: Option<Port>) -> Self {
        let baud = if monitor::is_supported_baud(baud) { baud } else { 115200 };
        if let Some(port) = selected {
            let wake = ctx.clone();
            match thread::Builder::new().name("serial-monitor-review".into()).spawn(move || {
                let res = monitor::review(&port, baud).map_err(|error| error.to_string());
                wake.request_repaint();
                res
            }) {
                Ok(handle) => return Self::Checking { handle, baud },
                Err(error) => return Self::Failed(error.to_string()),
            }
        }
        Self::Pick { ports: Ports::load(ctx), baud }
    }

    fn take(&mut self) -> Self {
        std::mem::replace(self, Self::Failed(String::new()))
    }

    pub(crate) fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        if let Self::Pick { ports, baud } = self {
            let outcome = ports.show_picker(
                ui,
                "Connect serial monitor",
                None,
                HeaderIcon::Serial,
                "Connect",
                app.selected_port.as_ref(),
                |ui| {
                    ui.label(RichText::new("Baud").color(MUTED).size(11.5));
                    let list = ComboBox::from_id_salt("physical-serial-baud")
                        .width(116.)
                        .truncate()
                        .selected_text(RichText::new(format!("{baud} baud")).size(11.5).color(theme::INK));
                    crate::theme::drop_down(ui, list, |ui| {
                        for &rate in monitor::BAUD_RATES {
                            if crate::theme::option_row(ui, *baud == rate, &rate.to_string()).clicked() {
                                *baud = rate;
                            }
                        }
                    });
                },
            );
            return match outcome {
                PickerResult::Keep => true,
                PickerResult::Cancel => false,
                PickerResult::Picked(port) => {
                    app.selected_port = Some(port.clone());
                    app.on_board = true;
                    let chosen = *baud;
                    if !app.confirm_hardware {
                        app.start_quick_serial(ui.ctx(), port, chosen, false);
                        return false;
                    }
                    let wake = ui.ctx().clone();
                    match thread::Builder::new().name("serial-monitor-review".into()).spawn(move || {
                        let res = monitor::review(&port, chosen).map_err(|error| error.to_string());
                        wake.request_repaint();
                        res
                    }) {
                        Ok(handle) => *self = Self::Checking { handle, baud: chosen },
                        Err(error) => *self = Self::Failed(error.to_string()),
                    }
                    ui.ctx().request_repaint();
                    true
                }
            };
        }

        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        ui.set_width(MODAL_WIDTH);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let (_, closed) = modal_header(ui, MODAL_WIDTH, "Connect serial monitor", None, HeaderIcon::Serial, true);
        if closed || escape {
            return false;
        }
        match self {
            Self::Failed(reason) => {
                Frame::NONE.inner_margin(Margin::symmetric(16, 15)).show(ui, |ui| {
                    ui.set_width(MODAL_WIDTH - 32.);
                    ui.add(
                        Label::new(
                            RichText::new(format!("Could not connect. {reason}"))
                                .color(Color32::LIGHT_RED)
                                .size(12.),
                        )
                        .wrap(),
                    );
                });
                let close = modal_footer(ui, MODAL_WIDTH, |ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        action_button(ui, "Close", true, true).clicked()
                    })
                    .inner
                });
                return !close;
            }
            Self::Checking { handle, baud } => {
                Frame::NONE.inner_margin(Margin::symmetric(16, 20)).show(ui, |ui| {
                    ui.set_width(MODAL_WIDTH - 32.);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.;
                        ui.spinner();
                        ui.label(RichText::new("Checking the selected USB connection…").size(12.).color(MUTED));
                    });
                });
                let cancel = modal_footer(ui, MODAL_WIDTH, |ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        action_button(ui, "Cancel", false, true).clicked()
                    })
                    .inner
                });
                if escape || cancel {
                    return false;
                }
                if !handle.is_finished() {
                    ui.ctx().request_repaint_after(Duration::from_millis(50));
                    return true;
                }
                let _ = *baud;
                if let Self::Checking { handle, .. } = self.take() {
                    match handle.join().unwrap_or_else(|_| Err("Device check failed.".into())) {
                        Ok(review) => {
                            *self = Self::Confirm { review: Box::new(review), checked: false, allow_tx: false }
                        }
                        Err(message) => *self = Self::Failed(message),
                    }
                }
            }
            Self::Confirm { review, checked, allow_tx } => {
                let (port, location, baud) = review.target();
                match confirmation(ui, MODAL_WIDTH, app.board(), port, location, baud, checked, allow_tx) {
                    Choice::Wait => return true,
                    Choice::Cancel => return false,
                    Choice::Back => {
                        let chosen = baud;
                        *self = Self::Pick { ports: Ports::load(ui.ctx()), baud: chosen };
                    }
                    Choice::Approve => {
                        if let Self::Confirm { review, checked: true, allow_tx } = self.take() {
                            app.monitor.disconnect_physical();
                            match Physical::start(*review, allow_tx, ui.ctx().clone()) {
                                Ok(session) => {
                                    app.monitor.set_physical(session);
                                    app.monitor.open_serial();
                                    app.notice.clear();
                                    return false;
                                }
                                Err(error) => *self = Self::Failed(error.to_string()),
                            }
                        }
                    }
                }
            }
            Self::Pick { .. } => unreachable!("handled above"),
        }
        ui.ctx().request_repaint();
        true
    }
}

#[derive(PartialEq, Debug)]
enum Choice {
    Wait,
    Cancel,
    Back,
    Approve,
}

#[allow(clippy::too_many_arguments)]
fn confirmation(
    ui: &mut Ui,
    width: f32,
    board: Board,
    port: &Port,
    location: &str,
    baud: u32,
    checked: &mut bool,
    allow_tx: &mut bool,
) -> Choice {
    let mode = if *allow_tx { "Read/write" } else { "Read-only" };
    Frame::NONE.inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
        ui.set_width(width - 32.);
        ui.spacing_mut().item_spacing = vec2(8., 10.);
        target_card(
            ui,
            &[
                ("Port", format!("/dev/{} · {} (USB {location})", port.tty, friendly_bridge(port)), true),
                ("Settings", format!("{baud} baud · 8N1 · {mode}"), false),
                (
                    "USB",
                    format!(
                        "{:04x}:{:04x} · {} · Serial: {}",
                        port.vendor,
                        port.product,
                        port.driver.as_deref().unwrap_or("Unknown"),
                        port.serial.as_deref().unwrap_or("Unavailable")
                    ),
                    false,
                ),
            ],
        );
        let opens = "Opening a serial port can reset the board and holds exclusive access until disconnected.";
        for note in std::iter::once(opens).chain(serial_hint(board, port)) {
            ui.add(Label::new(RichText::new(note).color(MUTED).size(11.5)).wrap());
        }
        ui.checkbox(allow_tx, "Allow sending messages (TX) during this session");
        ui.checkbox(checked, "Confirmed board, USB port and baud rate");
    });
    modal_footer(ui, width, |ui| {
        let back = action_button(ui, "Change port", false, true).clicked();
        let (cancel, approve) = ui
            .with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let approve = action_button(ui, "Connect", true, *checked).clicked();
                let cancel = action_button(ui, "Cancel", false, true).clicked();
                (cancel, approve)
            })
            .inner;
        if cancel {
            Choice::Cancel
        } else if back {
            Choice::Back
        } else if approve {
            Choice::Approve
        } else {
            Choice::Wait
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port() -> Port {
        Port {
            tty: "ttyUSB0".into(),
            vendor: 0x1a86,
            product: 0x7523,
            driver: Some("ch341".into()),
            serial: None,
            connection: None,
        }
    }

    fn frame(ctx: &Context, click: Option<Pos2>, mut draw: impl FnMut(&mut Ui)) -> Vec<(String, Rect)> {
        let events = click.map(|pos| crate::tests::click_events(pos).to_vec()).unwrap_or_default();
        let output = ctx.run(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 550.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    ui.set_width(510.);
                    draw(ui);
                });
            },
        );
        output
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                Shape::Text(t) if !t.galley.elided => {
                    Some((t.galley.text().into(), Rect::from_min_size(t.pos, t.galley.size())))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn pending_send_blocks_another_even_after_worker_takes_payload() {
        let (tx, rx) = mpsc::sync_channel(1);
        let mut shared = Shared::new(Status::Opening, 115200);
        assert!(!shared.queue(&tx, b"early"));
        shared.status = Status::Connected;
        assert!(shared.queue(&tx, b"one"));
        assert_eq!(rx.try_recv().unwrap(), b"one");
        assert!(!shared.queue(&tx, b"two"));
        shared.tx_pending = false;
        shared.status = Status::Disconnected("closed".into());
        assert!(!shared.queue(&tx, b"late"));
        assert!(rx.try_recv().is_err());
        drop(rx);
        shared.status = Status::Connected;
        assert!(!shared.queue(&tx, b"lost"));
        assert!(!shared.tx_pending);
    }

    #[test]
    fn a_lost_board_leaves_the_status_bar_and_the_selection() {
        let (_fixture, mut app, _) = crate::tests::desktop();
        let own_serial = port();
        let shared_chip = Port { connection: Some("3-1:14".into()), ..port() };
        for (port, unplugged, kept, notice) in [
            (&shared_chip, true, false, "was disconnected. Connect it and choose its port again."),
            (&own_serial, true, true, "was disconnected."),
            (&shared_chip, false, true, "Serial monitor closed /dev/ttyUSB0. Port busy"),
        ] {
            let mut shared = Shared::new(Status::Connected, 115200);
            shared.end("Port busy".into(), unplugged);
            app.selected_port = Some(port.clone());
            app.notice = "Connected to /dev/ttyUSB0".into();
            app.monitor.physical = Some(Physical::pretend(shared));
            app.poll_serial_end();
            assert_eq!(app.selected_port.is_some(), kept, "{notice}");
            assert!(app.notice.ends_with(notice), "{}", app.notice);
            // Said once. A later message stays.
            app.notice = "Later".into();
            app.poll_serial_end();
            assert_eq!(app.notice, "Later");
        }
    }

    #[test]
    fn rx_burst_is_session_local_and_never_filters_repeated_records() {
        let mut shared = Shared::new(Status::Connected, 115200);
        let record = b"SF 00000017 0000011528\r\n";
        for _ in 0..10 {
            shared.receive(&record.repeat(170), 115200, Duration::from_millis(150));
        }
        assert!(shared.rx_burst);
        shared.receive(record, 115200, Duration::from_secs(10));
        assert!(shared.rx_burst);
        assert_eq!(shared.bytes, record.repeat(1701));
        assert_eq!(shared.total, 1701 * 24);
        assert!(!Shared::new(Status::Opening, 115200).rx_burst);
    }

    #[test]
    fn rx_budget_allows_queue_and_rate_margin_at_selected_baud() {
        let mut shared = Shared::new(Status::Connected, 115200);
        shared.receive(&[0; 4096], 9600, Duration::ZERO);
        shared.receive(&[0; 1008], 9600, Duration::from_secs(1));
        assert!(!shared.rx_burst);
        shared.receive(b"x", 9600, Duration::from_secs(1));
        assert!(shared.rx_burst);
        let mut fast = Shared::new(Status::Connected, 115200);
        fast.receive(&[0; 8192], 115200, Duration::from_secs(1));
        assert!(!fast.rx_burst);
    }

    #[test]
    fn numbered_replies_retain_exact_tail_across_partial_reads() {
        let payload = "a".repeat(249);
        let mut replies = Vec::new();
        for i in 0..4000 {
            replies.extend_from_slice(format!("ESP32 #{} [254] s{i:04}{payload}\r\n", 2380 + i).as_bytes());
        }
        let mut shared = Shared::new(Status::Connected, 115200);
        for (index, chunk) in replies.chunks(173).enumerate() {
            shared.receive(chunk, 115200, Duration::from_millis(16 * index as u64));
        }
        assert!(!shared.rx_burst);
        assert_eq!(shared.total, 1_096_000);
        assert_eq!(shared.total - shared.bytes.len() as u64, 47_424);
        assert_eq!(shared.bytes, replies[47_424..]);
    }

    #[test]
    fn shared_ring_bounds_memory_and_tracks_total() {
        let mut shared = Shared::new(Status::Connected, 115200);
        let first = vec![b'a'; RING_LIMIT];
        shared.push(&first);
        assert_eq!(shared.total, RING_LIMIT as u64);
        assert_eq!(shared.bytes.len(), RING_LIMIT);
        shared.push(b"hello");
        assert_eq!(shared.total, RING_LIMIT as u64 + 5);
        assert_eq!(shared.bytes.len(), RING_LIMIT);
        assert!(shared.bytes.ends_with(b"hello"));
        let huge = vec![b'z'; RING_LIMIT + 10];
        shared.push(&huge);
        assert_eq!(shared.bytes.len(), RING_LIMIT);
        assert!(shared.bytes.iter().all(|&b| b == b'z'));
    }

    #[test]
    fn confirmation_warns_about_reset_and_needs_separate_click() {
        let ctx = Context::default();
        theme::setup(&ctx);
        let mut checked = false;
        let mut allow_tx = false;
        let mut draw = |click| {
            let mut choice = Choice::Wait;
            let labels = frame(&ctx, click, |ui| {
                ui.heading("Connect serial monitor");
                choice = confirmation(
                    ui,
                    MODAL_WIDTH,
                    Board::default(),
                    &port(),
                    "3-2",
                    115200,
                    &mut checked,
                    &mut allow_tx,
                );
            });
            (choice, labels, allow_tx)
        };
        draw(None);
        let (_, labels, _) = draw(None);
        let pos = |label: &str| {
            labels
                .iter()
                .find(|(s, _)| s.contains(label))
                .unwrap_or_else(|| panic!("{label} missing in {labels:?}"))
                .1
                .center()
        };
        for label in ["ttyUSB0", "1a86:7523", "USB 3-2", "115200 baud", "Read-only", "reset"] {
            assert!(pos(label).y < 520.);
        }
        let connect = labels.iter().find(|(s, _)| s == "Connect").unwrap().1.center();
        assert_eq!(draw(Some(connect)).0, Choice::Wait);
        let (choice, _, tx_enabled) = draw(Some(pos("Confirmed")));
        assert_eq!(choice, Choice::Wait);
        assert!(!tx_enabled);
        let (choice, _, tx_enabled) = draw(Some(pos("Allow sending")));
        assert_eq!(choice, Choice::Wait);
        assert!(tx_enabled);
        assert_eq!(draw(Some(connect)).0, Choice::Approve);
    }
}
