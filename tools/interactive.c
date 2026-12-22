// Private simavr 1.7 worker for live AVR circuits. It shares the `panel` file with the desktop.
#include "avr_adc.h"
#include "avr_ioport.h"
#include "avr_uart.h"
#include "sim_avr.h"
#include <fcntl.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static void fail(const char *reason) {
  fprintf(stderr, "Digital simulation failed: %s\n", reason);
  exit(EXIT_FAILURE);
}

// The desktop reads the latest tail, including output before its first poll.
struct uart_tail {
  uint64_t total;
  uint8_t bytes[4096];
};

static void uart_output(avr_irq_t *irq, uint32_t value, void *context) {
  (void)irq;
  struct uart_tail *tail = context;
  if (value > UINT8_MAX)
    fail("invalid UART byte");
  tail->bytes[tail->total++ % sizeof tail->bytes] = (uint8_t)value;
}

// Optional single-message mailbox after the ADC block. Only the host
// publishes a nonzero length. Only the worker clears it, after injection.
enum { RX_READY = 5316, RX_LENGTH, RX_DATA };
struct receiver {
  avr_irq_t *input;
  uint8_t control, full, ready, length, offset, bytes[255];
};

static void flow(avr_irq_t *irq, uint32_t value, void *context) {
  (void)irq;
  struct receiver *rx = context;
  rx->full = value != 0;
}

static void receive(int fd, avr_t *avr, struct receiver *rx) {
  // UCSRnB.RXENn. simavr signals FIFO backpressure via XOFF.
  uint8_t enabled = !!(avr->data[rx->control] & (1 << 4));
  if (enabled != rx->ready) {
    rx->ready = enabled;
    if (pwrite(fd, &enabled, 1, RX_READY) != 1)
      fail("UART receive status");
  }
  if (!enabled)
    return;
  if (!rx->length) {
    if (pread(fd, &rx->length, 1, RX_LENGTH) != 1)
      fail("UART input length");
    if (!rx->length)
      return;
    if (pread(fd, rx->bytes, rx->length, RX_DATA) != rx->length)
      fail("UART input");
  }
  while (!rx->full && rx->offset < rx->length)
    avr_raise_irq(rx->input, rx->bytes[rx->offset++]);
  if (rx->offset == rx->length) {
    rx->offset = rx->length = 0;
    if (pwrite(fd, &rx->length, 1, RX_LENGTH) != 1)
      fail("UART input acknowledgement");
  }
}

// A single producer publishes one complete 10 ms block before setting
// ready. The MCU never advances past a block while the next one is missing.
enum { ADC_READY = 4115, ADC_MASK = 5696, ADC_DATA = 5700, ADC_ROWS = 100 };
struct stimulus {
  avr_t *avr;
  uint16_t mask, reference;
  uint8_t logical[16];
  avr_cycle_count_t start;
  uint16_t mv[ADC_ROWS][16];
};

static void convert(avr_irq_t *irq, uint32_t value, void *context) {
  (void)irq;
  struct stimulus *s = context;
  union {
    uint32_t raw;
    avr_adc_mux_t mux;
  } channel = {.raw = value};
  unsigned src = channel.mux.src;
  if (channel.mux.kind != ADC_MUX_SINGLE || src >= 16 ||
      !(s->mask & (1u << s->logical[src])))
    fail("analogRead requires a connected ADC channel");
  unsigned pin = s->logical[src];
  if ((s->avr->data[0x7c] >> 6) != 1)
    fail("ADC requires DEFAULT (AVCC) reference");
  size_t row = (s->avr->cycle - s->start) / (s->avr->frequency / 10000);
  // A conversion can complete just across the last instruction boundary.
  if (row >= ADC_ROWS)
    row = ADC_ROWS - 1;
  avr_irq_t *input =
      avr_io_getirq(s->avr, AVR_IOCTL_ADC_GETIRQ, ADC_IRQ_ADC0 + src);
  if (!input || s->mv[row][pin] > s->reference)
    fail("invalid ADC input");
  avr_raise_irq(input, s->mv[row][pin]);
}

// Arduino AVR core 1.8.8 variant tables in digital pin order.
// Include analog-capable GPIO once. D24-D29 on 32U4 are aliases.
typedef unsigned __int128 mask_t;
#define BIT(i) ((mask_t)1 << (i))
static const char standard[] = "D0D1D2D3D4D5D6D7B0B1B2B3B4B5C0C1C2C3C4C5";
static const char mega[] =
    "E0E1E4E5G5E3H3H4H5H6B4B5B6B7J1J0H1H0D3D2D1D0"
    "A0A1A2A3A4A5A6A7C7C6C5C4C3C2C1C0D7G2G1G0"
    "L7L6L5L4L3L2L1L0B3B2B1B0F0F1F2F3F4F5F6F7K0K1K2K3K4K5K6K7";
static const char usb[] = "D2D3D1D0D4C6D7E6B4B5B6B7D6C7B3B1B2B0F7F6F5F4F1F0";

struct channel {
  uint16_t addr;
  uint8_t bit;
  avr_irq_t *irq;
};

// Optional Linux little-endian extension after the wide ADC mailbox.
// Append immutable records before publishing their count. The high bit
// signals loss. A saturated capture must never stop the simulation.
enum { TRACE_COUNT = 8904, TRACE_DATA = 8912, TRACE_LIMIT = 65536 };
struct trace_row {
  uint64_t cycle;
  uint8_t levels[16], outputs[16];
  uint16_t mv[16];
};
_Static_assert(sizeof(struct trace_row) == 72, "trace protocol");

struct capture {
  struct trace_row batch[512];
  uint64_t published;
  unsigned used, count, indices[70];
  mask_t levels, outputs;
  const uint16_t *row;
  int enabled;
};

static void flush_trace(int fd, struct capture *c) {
  if (!c->used)
    return;
  ssize_t bytes = c->used * sizeof(struct trace_row);
  if (pwrite(fd, c->batch, bytes,
             TRACE_DATA + c->published * sizeof(struct trace_row)) != bytes)
    fail("trace data");
  c->published += c->used;
  c->used = 0;
  if (pwrite(fd, &c->published, 8, TRACE_COUNT) != 8)
    fail("trace count");
}

static void capture_step(int fd, struct capture *c, struct channel *pins,
                         struct stimulus *analog) {
  avr_t *avr = analog->avr;
  mask_t levels = 0, outputs = 0;
  for (unsigned j = 0; j < c->count; j++) {
    unsigned i = c->indices[j];
    if (avr->data[pins[i].addr] & pins[i].bit)
      levels |= BIT(i);
    if (avr->data[pins[i].addr + 1] & pins[i].bit)
      outputs |= BIT(i);
  }
  size_t n = analog->mask
                 ? (avr->cycle - analog->start) / (avr->frequency / 10000)
                 : 0;
  const uint16_t *row = analog->mv[n < ADC_ROWS ? n : ADC_ROWS - 1];
  if (c->row && levels == c->levels && outputs == c->outputs &&
      (row == c->row || !memcmp(row, c->row, 32))) {
    c->row = row;
    return;
  }
  if (c->published == TRACE_LIMIT) {
    uint64_t full = c->published | (UINT64_C(1) << 63);
    if (pwrite(fd, &full, 8, TRACE_COUNT) != 8)
      fail("trace overflow");
    c->enabled = 0;
    return;
  }
  struct trace_row *out = &c->batch[c->used++];
  out->cycle = avr->cycle;
  memcpy(out->levels, &levels, 16);
  memcpy(out->outputs, &outputs, 16);
  memcpy(out->mv, row, 32);
  c->levels = levels;
  c->outputs = outputs;
  c->row = row;
  if (c->used == 512)
    flush_trace(fd, c);
}

int main(int argc, char **argv) {
  static const struct {
    const char *model, *map;
    size_t limit;
  } targets[] = {{"atmega328p", standard, 32256},
                 {"atmega168", standard, 14336},
                 {"atmega1280", mega, 126976},
                 {"atmega2560", mega, 253952},
                 {"atmega32u4", usb, 28672}};
  int index = 0;
  for (int i = 1; i < 5; i++)
    if (argc > 1 && !strncmp(argv[1], "--", 2) &&
        !strcmp(argv[1] + 2, targets[i].model))
      index = i;
  int next = 1 + (index != 0);
  int slow = index < 2 && argc > next && !strcmp(argv[next], "--8mhz");
  if (argc != next + slow)
    fail("unexpected target");
  const char *map = targets[index].map;
  const int count = strlen(map) / 2;
  const char uart = index == 4 ? '1' : '0';
  avr_t *avr = avr_make_mcu_by_name(targets[index].model);
  if (!avr || avr_init(avr) || targets[index].limit > avr->flashend + 1)
    fail("MCU");
  avr->frequency = slow ? 8000000 : 16000000;
  static uint8_t image[253953];
  FILE *flash = fopen("flash.bin", "rb");
  if (!flash)
    fail("image");
  size_t size = fread(image, 1, targets[index].limit + 1, flash);
  if (ferror(flash) || fclose(flash) || !size || size % 2 ||
      size > targets[index].limit)
    fail("image size");
  avr_loadcode(avr, image, size, 0);
  avr->codeend = size;
  avr_reset(avr);
  if (avr->pc || avr->cycle || avr->run_cycle_limit != 1 ||
      memcmp(image, avr->flash, size))
    fail("reset or image mismatch");
  uint32_t flags = 0;
  struct uart_tail tail = {0};
  uint64_t published = 0;
  avr_irq_t *tx =
      avr_io_getirq(avr, AVR_IOCTL_UART_GETIRQ(uart), UART_IRQ_OUTPUT);
  if (!tx || avr_ioctl(avr, AVR_IOCTL_UART_SET_FLAGS(uart), &flags))
    fail("UART");
  avr_irq_register_notify(tx, uart_output, &tail);
  // Linux x86-64 little endian. Preserve UART and ADC offsets.
  int fd = open("panel", O_RDWR);
  mask_t masks[3], active_high;
  if (fd < 0 || pread(fd, masks, sizeof masks, 5600) != sizeof masks ||
      pread(fd, &active_high, sizeof active_high, 5584) != sizeof active_high ||
      (active_high & ~masks[1]) || ((masks[0] | masks[2]) >> count) ||
      (masks[1] & ~masks[0]) || (masks[0] & masks[2]))
    fail("panel");
  mask_t inputs = masks[0], internal = inputs & ~masks[1],
         wired = inputs | masks[2];
  struct channel pins[70] = {0};
  for (int i = 0; i < count; i++) {
    char port = map[2 * i];
    unsigned bit = map[2 * i + 1] - '0';
    // PINx, DDRx and PORTx are consecutive. Extended I/O skips I.
    pins[i].addr = port <= 'G' ? 0x20 + 3 * (port - 'A')
                               : 0x100 + 3 * (port - 'H' - (port > 'I'));
    pins[i].bit = 1u << bit;
    if (inputs & BIT(i)) {
      pins[i].irq = avr_io_getirq(avr, AVR_IOCTL_IOPORT_GETIRQ(port), bit);
      if (!pins[i].irq)
        fail("GPIO");
    }
  }
  struct stimulus analog = {.avr = avr};
  // ADC blocks are in Arduino A-pin order. Convert the MCU mux back
  // to that order and guard the corresponding DDR and PORT registers.
  const uint8_t usb_mux[] = {7, 6, 5, 4, 1, 0, 8, 10, 11, 12, 13, 9};
  const uint8_t usb_gpio[] = {18, 19, 20, 21, 22, 23, 4, 6, 8, 9, 10, 12};
  int channels = map == usb ? 12 : map == mega ? 16 : 8;
  uint16_t guards[16];
  uint8_t bits[16];
  int guarded = 0;
  memset(analog.logical, 16, sizeof analog.logical);
  if (pread(fd, &analog.mask, 2, ADC_MASK) != 2 || (analog.mask >> channels))
    fail("ADC mask");
  if (analog.mask) {
    if (pread(fd, &analog.reference, 2, ADC_MASK + 2) != 2 ||
        (analog.reference != 5000 && analog.reference != 3300))
      fail("ADC reference");
    avr->vcc = avr->avcc = analog.reference;
    for (int n = 0; n < channels; n++) {
      if (!(analog.mask & (1u << n)))
        continue;
      analog.logical[map == usb ? usb_mux[n] : n] = n;
      if (map == standard && n >= 6)
        continue; // ADC6 and ADC7 have no GPIO alias.
      int d = map == usb ? usb_gpio[n] : (map == mega ? 54 : 14) + n;
      if (wired & BIT(d))
        fail("ADC pin already wired as GPIO");
      guards[guarded] = pins[d].addr + 1;
      bits[guarded++] = pins[d].bit;
    }
    avr_irq_t *trigger =
        avr_io_getirq(avr, AVR_IOCTL_ADC_GETIRQ, ADC_IRQ_OUT_TRIGGER);
    if (!trigger)
      fail("ADC trigger");
    avr_irq_register_notify(trigger, convert, &analog);
  }
  struct receiver rx = {.control = uart == '1' ? 0xc9 : 0xc1};
  // simavr 1.7 avr_uart_reset enables TX for debug printf. Restore the
  // reset TXEN value on wired pins before executing any firmware.
  const uint16_t control[] = {rx.control, 0xc9, 0xd1, 0x131};
  const int tx_pin[] = {1, 18, 16, 14};
  const int rx_pin[] = {0, 19, 17, 15};
  uint8_t check[4] = {0};
  int ports = map == mega ? 4 : 1;
  for (int i = 0; i < ports; i++) {
    if (wired & BIT(tx_pin[i])) {
      avr->data[control[i]] &= ~0x08;
      check[i] |= 0x08;
    }
    if (wired & BIT(rx_pin[i]))
      check[i] |= 0x10;
  }
  ssize_t mailbox = pread(fd, &rx.ready, 1, RX_READY);
  if (mailbox < 0 || rx.ready)
    fail("UART mailbox");
  if (mailbox) {
    rx.input = avr_io_getirq(avr, AVR_IOCTL_UART_GETIRQ(uart), UART_IRQ_INPUT);
    avr_irq_t *xoff =
        avr_io_getirq(avr, AVR_IOCTL_UART_GETIRQ(uart), UART_IRQ_OUT_XOFF);
    if (!rx.input || !xoff)
      fail("UART input IRQ");
    avr_irq_register_notify(xoff, flow, &rx);
  }
  struct capture trace = {0};
  ssize_t ext = pread(fd, &trace.published, 8, TRACE_COUNT);
  if ((ext != 0 && ext != 8) || trace.published)
    fail("trace header");
  trace.enabled = ext == 8;
  for (int i = 0; i < count; i++)
    if (wired & BIT(i))
      trace.indices[trace.count++] = i;
  mask_t previous = ~(mask_t)0;
  for (;;) {
    mask_t command;
    if (pread(fd, &command, sizeof command, 5648) != sizeof command)
      fail("input");
    if (command & 1)
      break;
    if (command & 2) {
      usleep(10000);
      continue;
    }
    if (analog.mask) {
      uint8_t ready;
      if (pread(fd, &ready, 1, ADC_READY) != 1 || ready > 1)
        fail("ADC status");
      if (!ready) {
        usleep(1000);
        continue;
      }
      ready = 0;
      if (pread(fd, analog.mv, sizeof analog.mv, ADC_DATA) !=
              sizeof analog.mv ||
          pwrite(fd, &ready, 1, ADC_READY) != 1)
        fail("ADC block");
      analog.start = avr->cycle;
    }
    mask_t high = inputs & (~(command >> 2) ^ active_high);
    if (previous != high) {
      // Install each port's complete drive before delivering IRQs in pin order.
      for (char port = 'A'; port <= 'L'; port++) {
        avr_ioport_external_t ext = {.name = port};
        for (int i = 0; i < count; i++)
          if (map[2 * i] == port && pins[i].irq) {
            ext.mask |= pins[i].bit;
            if (high & BIT(i))
              ext.value |= pins[i].bit;
          }
        if (ext.mask &&
            avr_ioctl(avr, AVR_IOCTL_IOPORT_SET_EXTERNAL(port), &ext))
          fail("drive");
      }
      for (int i = 0; i < count; i++)
        if (pins[i].irq &&
            (previous == ~(mask_t)0 || ((previous ^ high) & BIT(i))))
          avr_raise_irq(pins[i].irq, !!(high & BIT(i)));
      previous = high;
    }
    if (mailbox)
      receive(fd, avr, &rx);
    uint64_t end = avr->cycle + avr->frequency / 100;
    // One anchor per block, then every observed instruction-boundary
    // change. The previous ADC block may have been replaced in place.
    trace.row = NULL;
    while (avr->cycle < end) {
      if (trace.enabled)
        capture_step(fd, &trace, pins, &analog);
      for (int i = 0; i < guarded; i++) {
        uint16_t ddr = guards[i];
        if (bits[i] & (avr->data[ddr] | avr->data[ddr + 1]))
          fail("ADC network requires high-impedance inputs without pull-ups");
      }
      for (int i = 0; i < ports; i++)
        if (avr->data[control[i]] & check[i])
          fail("UART enabled on a wired GPIO pin");
      for (mask_t remaining = inputs; remaining; remaining &= remaining - 1) {
        uint64_t low = remaining;
        int i =
            low ? __builtin_ctzll(low) : 64 + __builtin_ctzll(remaining >> 64);
        struct channel *pin = &pins[i];
        int conflict = avr->data[pin->addr + 1] & pin->bit;
        // MCUCR.PUD overrides PORTx pull-ups on all supported AVRs.
        int pull = !(avr->data[0x55] & 0x10) &&
                   (avr->data[pin->addr + 2] & pin->bit);
        if (!conflict && (active_high & BIT(i)) && pull) {
          fprintf(stderr, "D%d ", i);
          fail("Opposing pulls: use INPUT with an external pull-down");
        }
        if (conflict ||
            (avr->cycle >= avr->frequency / 10 && (internal & BIT(i)) &&
             !pull)) {
          fprintf(stderr, "D%d ", i);
          fail(conflict
                   ? "Driver conflict: contact configured as OUTPUT"
                   : "Floating input: use INPUT_PULLUP or a pull-up resistor");
        }
      }
      if (avr->pc >= avr->codeend || avr_run(avr) != cpu_Running)
        fail("MCU stopped");
    }
    flush_trace(fd, &trace);
    if (tail.total != published) {
      // Invalidate the count during replacement. Readers check it twice.
      uint64_t busy = UINT64_MAX;
      if (pwrite(fd, &busy, 8, 10) != 8 ||
          pwrite(fd, tail.bytes, sizeof tail.bytes, 18) != sizeof tail.bytes ||
          pwrite(fd, &tail.total, 8, 10) != 8)
        fail("UART panel");
      published = tail.total;
    }
    mask_t state[2] = {BIT(127), 0};
    for (int i = 0; i < count; i++) {
      if (avr->data[pins[i].addr] & pins[i].bit)
        state[0] |= BIT(i);
      if (avr->data[pins[i].addr + 1] & pins[i].bit)
        state[1] |= BIT(i);
    }
    if (pwrite(fd, state, sizeof state, 5664) != sizeof state)
      fail("output");
    usleep(1000);
  }
  // Preserve the final quiet interval and the last instruction's GPIO state.
  if (trace.enabled && trace.published) {
    trace.row = NULL;
    capture_step(fd, &trace, pins, &analog);
    flush_trace(fd, &trace);
  }
  close(fd);
  avr_terminate(avr);
  free(avr);
  return 0;
}
