// Uno Rev3, simavr 1.7. Keep the original M1 observer independently
// reproducible.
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
    uint64_t end = avr->cycle + 160000;
    while (avr->cycle < end) {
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
