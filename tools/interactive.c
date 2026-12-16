// Uno Rev3, simavr 1.7. Keep the original M1 observer independently
// reproducible.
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
    fail("invalid UART0 byte");
  tail->bytes[tail->total++ % sizeof tail->bytes] = (uint8_t)value;
}

// Optional single-message mailbox after the ADC block. Only the host
// publishes a nonzero length. Only the worker clears it, after injection.
enum { RX_READY = 5316, RX_LENGTH, RX_DATA };
struct receiver {
  avr_irq_t *input;
  uint8_t full, ready, length, offset, bytes[255];
};

static void flow(avr_irq_t *irq, uint32_t value, void *context) {
  (void)irq;
  struct receiver *rx = context;
  rx->full = value != 0;
}

static void receive(int fd, avr_t *avr, struct receiver *rx) {
  // ATmega328P UCSR0B.RXEN0. simavr signals FIFO backpressure via XOFF.
  uint8_t enabled = !!(avr->data[0xc1] & (1 << 4));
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
enum { ADC_MASK = 4114, ADC_READY, ADC_DATA, ADC_ROWS = 100 };
struct stimulus {
  avr_t *avr;
  uint8_t mask;
  avr_cycle_count_t start;
  uint16_t mv[ADC_ROWS][6];
};

static void convert(avr_irq_t *irq, uint32_t value, void *context) {
  (void)irq;
  struct stimulus *s = context;
  union {
    uint32_t raw;
    avr_adc_mux_t mux;
  } channel = {.raw = value};
  unsigned pin = channel.mux.src;
  if (channel.mux.kind != ADC_MUX_SINGLE || pin >= 6 ||
      !(s->mask & (1u << pin)))
    fail("analogRead requires a connected A0-A5 channel");
  if ((s->avr->data[0x7c] >> 6) != 1)
    fail("ADC requires DEFAULT (5 V AVCC) reference");
  size_t row = (s->avr->cycle - s->start) / 1600;
  // A conversion can complete just across the last instruction boundary.
  if (row >= ADC_ROWS)
    row = ADC_ROWS - 1;
  avr_irq_t *input =
      avr_io_getirq(s->avr, AVR_IOCTL_ADC_GETIRQ, ADC_IRQ_ADC0 + pin);
  if (!input || s->mv[row][pin] > 5000)
    fail("invalid ADC input");
  avr_raise_irq(input, s->mv[row][pin]);
}

int main(void) {
  enum { PINB = 0x23, PIND = 0x29 };
  avr_t *avr = avr_make_mcu_by_name("atmega328p");
  if (!avr || avr_init(avr))
    fail("MCU");
  avr->frequency = 16000000;
  uint8_t image[32257];
  FILE *flash = fopen("flash.bin", "rb");
  if (!flash)
    fail("image");
  size_t size = fread(image, 1, sizeof image, flash);
  if (ferror(flash) || fclose(flash) || !size || size % 2 ||
      size >= sizeof image)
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
      avr_io_getirq(avr, AVR_IOCTL_UART_GETIRQ('0'), UART_IRQ_OUTPUT);
  if (!tx || avr_ioctl(avr, AVR_IOCTL_UART_SET_FLAGS('0'), &flags))
    fail("UART");
  avr_irq_register_notify(tx, uart_output, &tail);
  // Linux x86-64. Command at 0, sample at 2, input and pull masks at 6.
  int fd = open("panel", O_RDWR);
  uint16_t masks[2];
  if (fd < 0 || pread(fd, masks, sizeof masks, 6) != sizeof masks ||
      (masks[0] & ~0x3ffc) || (masks[1] & ~masks[0]))
    fail("panel");
  uint16_t inputs = masks[0], internal = inputs & ~masks[1];
  avr_irq_t *pins[14] = {0};
  for (int i = 2; i <= 13; i++)
    if (inputs & (1u << i)) {
      pins[i] =
          avr_io_getirq(avr, AVR_IOCTL_IOPORT_GETIRQ(i < 8 ? 'D' : 'B'), i % 8);
      if (!pins[i])
        fail("GPIO");
    }
  struct stimulus analog = {.avr = avr};
  // The fixed digital fixture ends before ADC_MASK.
  ssize_t length = pread(fd, &analog.mask, 1, ADC_MASK);
  if (length < 0 || (analog.mask & ~0x3f))
    fail("ADC mask");
  if (analog.mask) {
    avr->vcc = avr->avcc = 5000;
    avr_irq_t *trigger =
        avr_io_getirq(avr, AVR_IOCTL_ADC_GETIRQ, ADC_IRQ_OUT_TRIGGER);
    if (!trigger)
      fail("ADC trigger");
    avr_irq_register_notify(trigger, convert, &analog);
  }
  struct receiver rx = {0};
  // Older panels and the fixed GPIO fixture end before this extension.
  ssize_t mailbox = pread(fd, &rx.ready, 1, RX_READY);
  if (mailbox < 0 || rx.ready)
    fail("UART mailbox");
  if (mailbox) {
    rx.input = avr_io_getirq(avr, AVR_IOCTL_UART_GETIRQ('0'), UART_IRQ_INPUT);
    avr_irq_t *xoff =
        avr_io_getirq(avr, AVR_IOCTL_UART_GETIRQ('0'), UART_IRQ_OUT_XOFF);
    if (!rx.input || !xoff)
      fail("UART input IRQ");
    avr_irq_register_notify(xoff, flow, &rx);
  }
  uint16_t previous = 0xffff;
  for (;;) {
    uint16_t command;
    if (pread(fd, &command, sizeof command, 0) != sizeof command)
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
    uint16_t high = inputs & ~command;
    if (previous != high) {
      // SET_EXTERNAL replaces a whole port. Install both masks before
      // raising changed pins in Uno order, with no intervening MCU step.
      for (int bank = 0; bank < 2; bank++) {
        int port = bank ? 'B' : 'D';
        avr_ioport_external_t ext = {.name = port,
                                     .mask = inputs >> (8 * bank),
                                     .value = high >> (8 * bank)};
        if (ext.mask &&
            avr_ioctl(avr, AVR_IOCTL_IOPORT_SET_EXTERNAL(port), &ext))
          fail("drive");
      }
      for (int i = 2; i <= 13; i++)
        if (pins[i] && ((previous ^ high) & (1u << i) || previous == 0xffff))
          avr_raise_irq(pins[i], (high >> i) & 1);
      previous = high;
    }
    if (mailbox)
      receive(fd, avr, &rx);
    uint64_t end = avr->cycle + 160000;
    while (avr->cycle < end) {
      // ATmega328P DDRC and PORTC. Feedback and internal pulls would
      // change the external circuit and cannot be ignored.
      if (analog.mask & (avr->data[0x27] | avr->data[0x28]))
        fail("ADC network requires high-impedance inputs without pull-ups");
      uint16_t conflict =
          inputs & (avr->data[PIND + 1] | (avr->data[PINB + 1] << 8));
      uint16_t floating =
          internal & ~(avr->data[PIND + 2] | (avr->data[PINB + 2] << 8));
      if (conflict || (avr->cycle >= 1600000 && floating)) {
        unsigned bad = conflict ? conflict : floating;
        for (int i = 2; i <= 13; i++)
          if (bad & (1u << i))
            fprintf(stderr, "D%d ", i);
        fail(conflict ? "Driver conflict: contact configured as OUTPUT"
                      : "Floating input: use INPUT_PULLUP or a pull-up "
                        "resistor to 5V");
      }
      if (avr->pc >= avr->codeend || avr_run(avr) != cpu_Running)
        fail("MCU stopped");
    }
    if (tail.total != published) {
      // Invalidate the count during replacement. Readers check it twice.
      uint64_t busy = UINT64_MAX;
      if (pwrite(fd, &busy, 8, 10) != 8 ||
          pwrite(fd, tail.bytes, sizeof tail.bytes, 18) != sizeof tail.bytes ||
          pwrite(fd, &tail.total, 8, 10) != 8)
        fail("UART panel");
      published = tail.total;
    }
    uint32_t levels = avr->data[PIND] | (avr->data[PINB] << 8);
    uint32_t directions = avr->data[PIND + 1] | (avr->data[PINB + 1] << 8);
    uint32_t state = 1 | (levels & 0x3ffc) | ((directions & 0x3ffc) << 16);
    if (pwrite(fd, &state, sizeof state, 2) != sizeof state)
      fail("output");
    usleep(1000);
  }
  close(fd);
  avr_terminate(avr);
  free(avr);
  return 0;
}
