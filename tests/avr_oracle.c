// Test only: simavr 1.7 as a second opinion for the simulator in avr/. See tests/avr.py.
//
//   oracle CHIP step                      one instruction per case, stdin to stdout
//   oracle CHIP trace FILE HZ CYCLES MV   every pin change and serial byte, MV on each ADC channel
//   oracle CHIP time FILE HZ CYCLES       nothing but the CPU loop, for speed
#include "avr_adc.h"
#include "avr_uart.h"
#include "sim_avr.h"
#include "sim_gdb.h"
#include "sim_vcd_file.h"
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void fail(const char *reason) {
  fprintf(stderr, "oracle: %s\n", reason);
  exit(1);
}

// Both sides fill memory from the same generator.
static uint32_t state = 1;
static uint32_t next(void) {
  state ^= state << 13;
  state ^= state >> 17;
  return state ^= state << 5;
}

struct __attribute__((packed)) input {
  uint32_t pc; // words
  uint16_t code[3], sp;
  uint8_t registers[32], sreg, rampz, eind;
};
struct __attribute__((packed)) output {
  uint32_t pc, cycles, ram;
  uint16_t sp;
  uint8_t registers[32], sreg, rampz, gpior;
};

static void step(avr_t *avr, uint32_t ram_start) {
  for (uint32_t i = 0; i <= avr->flashend; i++)
    avr->flash[i] = next();
  for (uint32_t i = ram_start; i <= avr->ramend; i++)
    avr->data[i] = next();
  avr->codeend = avr->flashend + 1;
  struct input in;
  while (fread(&in, sizeof in, 1, stdin) == 1) {
    uint8_t *code = avr->flash + 2 * in.pc, saved[6];
    memcpy(saved, code, 6);
    memcpy(code, in.code, 6);
    memcpy(avr->data, in.registers, 32);
    for (int i = 0; i < 8; i++)
      avr->sreg[i] = in.sreg >> i & 1;
    avr->data[0x5d] = in.sp;
    avr->data[0x5e] = in.sp >> 8;
    if (avr->flashend > 0xffff)
      avr->data[0x5b] = in.rampz;
    if (avr->flashend > 0x1ffff)
      avr->data[0x5c] = in.eind;
    avr->pc = 2 * in.pc;
    avr->state = cpu_Running;
    uint64_t before = avr->cycle;
    avr_run(avr);
    memcpy(code, saved, 6);
    struct output out = {.pc = avr->pc / 2,
                         .cycles = avr->cycle - before,
                         .sp = avr->data[0x5d] | avr->data[0x5e] << 8,
                         .rampz = avr->flashend > 0xffff ? avr->data[0x5b] : 0,
                         .gpior = avr->data[0x3e]};
    memcpy(out.registers, avr->data, 32);
    for (int i = 0; i < 8; i++)
      out.sreg |= avr->sreg[i] << i;
    uint32_t hash = 2166136261u;
    for (uint32_t i = ram_start; i <= avr->ramend; i++)
      hash = (hash ^ avr->data[i]) * 16777619u;
    out.ram = hash;
    fwrite(&out, sizeof out, 1, stdout);
  }
}

static avr_t *mcu;
static void sent(avr_irq_t *irq, uint32_t value, void *uart) {
  (void)irq;
  printf("serial %" PRIu64 " %d %u\n", (uint64_t)mcu->cycle, (int)(intptr_t)uart, value);
}

static uint32_t millivolts;
static void convert(avr_irq_t *irq, uint32_t value, void *context) {
  (void)irq, (void)context;
  union {
    uint32_t raw;
    avr_adc_mux_t mux;
  } channel = {.raw = value};
  avr_irq_t *input = avr_io_getirq(mcu, AVR_IOCTL_ADC_GETIRQ, ADC_IRQ_ADC0 + channel.mux.src);
  if (channel.mux.kind == ADC_MUX_SINGLE && input)
    avr_raise_irq(input, millivolts);
}

static void load(avr_t *avr, char **args) {
  static uint8_t image[262144];
  FILE *file = fopen(args[0], "rb");
  if (!file)
    fail("image");
  size_t size = fread(image, 1, sizeof image, file);
  fclose(file);
  avr_loadcode(avr, image, size, 0);
  avr->codeend = size;
  avr->frequency = atoi(args[1]);
  avr->vcc = avr->avcc = 5000;
  avr_reset(avr);
}

int main(int argc, char **argv) {
  if (argc < 3 || !(mcu = avr_make_mcu_by_name(argv[1])) || avr_init(mcu))
    fail("chip");
  avr_t *avr = mcu;
  if (!strcmp(argv[2], "step")) {
    step(avr, strstr(argv[1], "0") ? 0x200 : 0x100);
    return 0;
  }
  if (argc < 6)
    fail("arguments");
  load(avr, argv + 3);
  uint64_t end = strtoull(argv[5], NULL, 10);
  for (char uart = '0'; uart < '4'; uart++) {
    uint32_t flags = 0;
    avr_irq_t *tx = avr_io_getirq(avr, AVR_IOCTL_UART_GETIRQ(uart), UART_IRQ_OUTPUT);
    if (tx && !avr_ioctl(avr, AVR_IOCTL_UART_SET_FLAGS(uart), &flags) && argc == 7)
      avr_irq_register_notify(tx, sent, (void *)(intptr_t)(uart - '0'));
  }
  if (argc == 6) {
    while (avr->cycle < end)
      if (avr_run(avr) != cpu_Running && avr->state != cpu_Sleeping)
        fail("stopped");
    printf("%" PRIu64 "\n", (uint64_t)avr->cycle);
    return 0;
  }
  millivolts = atoi(argv[6]);
  avr_irq_t *trigger = avr_io_getirq(avr, AVR_IOCTL_ADC_GETIRQ, ADC_IRQ_OUT_TRIGGER);
  if (trigger)
    avr_irq_register_notify(trigger, convert, NULL);
  const int big = strstr(argv[1], "0") != NULL;
  uint16_t last[11] = {0};
  while (avr->cycle < end) {
    if (avr_run(avr) != cpu_Running && avr->state != cpu_Sleeping)
      fail("stopped");
    for (int p = 0; p < (big ? 11 : 6); p++) {
      int address = p < 7 ? 0x20 + 3 * p : 0x100 + 3 * (p - 7);
      uint16_t now = avr->data[address] | avr->data[address + 1] << 8;
      if (now != last[p]) {
        printf("pins %" PRIu64 " %c %u %u\n", (uint64_t)avr->cycle, "ABCDEFGHJKL"[p], now & 255, now >> 8);
        last[p] = now;
      }
    }
  }
  return 0;
}

// simavr calls its debugger and trace writer from everywhere. This test needs neither.
static _Noreturn void unsupported(void) {
  fputs("the oracle has no debugger or trace files\n", stderr);
  exit(EXIT_FAILURE);
}
int avr_gdb_init(avr_t *avr) { unsupported(); }
void avr_deinit_gdb(avr_t *avr) { unsupported(); }
int avr_gdb_processor(avr_t *avr, int sleep) { unsupported(); }
void avr_gdb_handle_watchpoints(avr_t *avr, uint16_t addr, enum avr_gdb_watch_type type) { unsupported(); }
void avr_vcd_close(avr_vcd_t *vcd) { unsupported(); }
int avr_vcd_start(avr_vcd_t *vcd) { unsupported(); }
int avr_vcd_stop(avr_vcd_t *vcd) { unsupported(); }
