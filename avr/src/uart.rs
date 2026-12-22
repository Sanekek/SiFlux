//! Asynchronous serial ports, bit by bit on the TX pin and byte by byte towards the program.
use crate::{Avr, Event, Gap, NEVER, slot};
use std::collections::VecDeque;

const DOUBLE_SPEED: u8 = 0x02;
const RECEIVE_INTERRUPT: u8 = 0x80;
const SENT_INTERRUPT: u8 = 0x40;
const EMPTY_INTERRUPT: u8 = 0x20;
const RECEIVER: u8 = 0x10;
const TRANSMITTER: u8 = 0x08;
/// Two buffered bytes plus the one waiting in the shift register.
const RECEIVE_BUFFER: usize = 3;

#[derive(Clone, Copy, Debug)]
struct Frame {
    byte: u8,
    /// Levels on the line, first bit lowest.
    bits: u16,
    length: u8,
    /// The bit on the line now.
    position: u8,
    started: u64,
    bit_cycles: u64,
}

impl Frame {
    /// Cycle and position of the next level change, or of the end.
    fn next(&self) -> (u64, u8) {
        let level = |i: u8| self.bits >> i & 1;
        let position =
            (self.position + 1..self.length).find(|&i| level(i) != level(self.position)).unwrap_or(self.length);
        (self.started + u64::from(position) * self.bit_cycles, position)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Uart {
    status: u8,
    control: u8,
    format: u8,
    divisor: u16,
    divisor_high: u8,
    sending: Option<Frame>,
    waiting: Option<(u8, bool)>,
    pub sent: bool,
    received: VecDeque<u8>,
    overrun: bool,
    /// Bytes on their way to the RX pin.
    line: VecDeque<u8>,
}

impl Default for Uart {
    fn default() -> Self {
        Self {
            status: 0,
            control: 0,
            format: 0x06,
            divisor: 0,
            divisor_high: 0,
            sending: None,
            waiting: None,
            sent: false,
            received: VecDeque::new(),
            overrun: false,
            line: VecDeque::new(),
        }
    }
}

impl Uart {
    fn data_bits(&self) -> u8 {
        if self.control & 4 != 0 { 9 } else { 5 + (self.format >> 1 & 3) }
    }

    const fn has_parity(&self) -> bool {
        self.format & 0x20 != 0
    }

    fn length(&self) -> u8 {
        2 + self.data_bits() + u8::from(self.has_parity()) + (self.format >> 3 & 1)
    }

    const fn bit_cycles(&self) -> u64 {
        (if self.status & DOUBLE_SPEED != 0 { 8 } else { 16 }) * (self.divisor as u64 + 1)
    }

    fn frame(&self, byte: u8, ninth: bool, started: u64) -> Frame {
        let size = self.data_bits();
        let data = (u16::from(byte) | u16::from(ninth) << 8) & ((1 << size) - 1);
        let odd = self.format & 0x10 != 0;
        let parity = (data.count_ones() & 1 == 1) != odd;
        // Start bit low, data, optional parity, then the line stays high.
        let after = if self.has_parity() { u16::from(parity) | !1 } else { !0 };
        let bits = data << 1 | after << (size + 1);
        Frame { byte, bits, length: self.length(), position: 0, started, bit_cycles: self.bit_cycles() }
    }

    const fn empty(&self) -> bool {
        self.waiting.is_none()
    }
}

impl Avr {
    /// Send a byte to a UART's RX pin, after the bytes already on their way. It arrives at the
    /// speed the program chose, and is lost like on a real board if nobody reads it in time.
    pub fn receive(&mut self, uart: usize, byte: u8) {
        self.uarts[uart].line.push_back(byte);
        if self.due[slot::RECEIVE + uart] == NEVER {
            self.start_receiving(uart, self.cycle);
        }
    }

    /// Whether the program switched the receiver on.
    pub fn is_receiving(&self, uart: usize) -> bool {
        self.uarts[uart].control & RECEIVER != 0
    }

    /// Whether the program switched the transmitter on.
    pub fn is_sending(&self, uart: usize) -> bool {
        self.uarts[uart].control & TRANSMITTER != 0
    }

    /// Bytes that have not reached the RX pin yet.
    pub fn receive_backlog(&self, uart: usize) -> usize {
        self.uarts[uart].line.len()
    }

    fn start_receiving(&mut self, n: usize, at: u64) {
        let uart = &self.uarts[n];
        if !uart.line.is_empty() {
            self.schedule(slot::RECEIVE + n, at + u64::from(uart.length()) * uart.bit_cycles());
        }
    }

    pub(crate) fn receive_due(&mut self, n: usize, at: u64) {
        let uart = &mut self.uarts[n];
        let byte = uart.line.pop_front();
        if let Some(byte) = byte.filter(|_| uart.control & RECEIVER != 0) {
            if uart.received.len() < RECEIVE_BUFFER {
                let size = uart.data_bits();
                uart.received.push_back(if size < 8 { byte & ((1 << size) - 1) } else { byte });
            } else {
                uart.overrun = true;
            }
        }
        self.uart_requests(n);
        self.start_receiving(n, at);
    }

    pub(crate) fn send_due(&mut self, n: usize, at: u64) {
        let Some(mut frame) = self.uarts[n].sending else { return };
        let (_, position) = frame.next();
        if position < frame.length {
            frame.position = position;
            self.uarts[n].sending = Some(frame);
            self.schedule(slot::SEND + n, frame.next().0);
        } else {
            self.emit(at, Event::Serial { uart: n as u8, byte: frame.byte });
            let uart = &mut self.uarts[n];
            uart.sending = uart.waiting.take().map(|(byte, ninth)| uart.frame(byte, ninth, at));
            uart.sent = uart.sending.is_none();
            if let Some(next) = uart.sending {
                self.schedule(slot::SEND + n, next.next().0);
            }
            self.uart_requests(n);
        }
        self.uart_pin(n, at);
    }

    /// The transmitter owns its pin while it is on or still busy. The idle line is high.
    fn uart_pin(&mut self, n: usize, at: u64) {
        let Some(spec) = self.spec.uarts.iter().find(|u| u.index == n) else { return };
        let uart = &self.uarts[n];
        let level = match uart.sending {
            Some(frame) => Some(frame.bits >> frame.position & 1 != 0),
            None => (uart.control & TRANSMITTER != 0).then_some(true),
        };
        self.force(spec.tx, level, at);
    }

    pub(crate) fn uart_requests(&mut self, n: usize) {
        let Some(spec) = self.spec.uarts.iter().find(|u| u.index == n) else { return };
        let uart = &self.uarts[n];
        let on = |enable, state| uart.control & enable != 0 && state;
        let received = on(RECEIVE_INTERRUPT, !uart.received.is_empty());
        let empty = on(EMPTY_INTERRUPT, uart.empty());
        let sent = on(SENT_INTERRUPT, uart.sent);
        self.request(spec.vector, received);
        self.request(spec.vector + 1, empty);
        self.request(spec.vector + 2, sent);
    }

    pub(crate) fn read_uart(&mut self, n: usize, offset: u8) -> u8 {
        let uart = &mut self.uarts[n];
        match offset {
            0 => {
                uart.status
                    | u8::from(!uart.received.is_empty()) << 7
                    | u8::from(uart.sent) << 6
                    | u8::from(uart.empty()) << 5
                    | u8::from(uart.overrun) << 3
            }
            1 => uart.control,
            2 => uart.format,
            4 => uart.divisor as u8,
            5 => (uart.divisor >> 8) as u8,
            _ => {
                let byte = uart.received.pop_front().unwrap_or(0);
                uart.overrun = false;
                self.uart_requests(n);
                byte
            }
        }
    }

    pub(crate) fn write_uart(&mut self, n: usize, offset: u8, value: u8, at: u64) {
        let uart = &mut self.uarts[n];
        match offset {
            0 => {
                uart.status = value & 0x03;
                uart.sent &= value & 0x40 == 0;
            }
            1 => {
                uart.control = value;
                if value & RECEIVER == 0 {
                    uart.received.clear();
                    uart.overrun = false;
                }
                self.uart_pin(n, at);
            }
            2 => {
                uart.format = value;
                if value & 0xc0 != 0 {
                    self.note(Gap::SynchronousSerial);
                }
            }
            4 => uart.divisor = u16::from_le_bytes([value, uart.divisor_high]),
            5 => uart.divisor_high = value & 0x0f,
            _ => {
                let ninth = uart.control & 1 != 0;
                if uart.control & TRANSMITTER != 0 && uart.sending.is_none() {
                    let frame = uart.frame(value, ninth, at);
                    uart.sending = Some(frame);
                    self.schedule(slot::SEND + n, frame.next().0);
                    self.uart_pin(n, at);
                } else if uart.control & TRANSMITTER != 0 && uart.waiting.is_none() {
                    uart.waiting = Some((value, ninth));
                }
            }
        }
        self.uart_requests(n);
    }
}
