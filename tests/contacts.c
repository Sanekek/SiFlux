// Test-only translation unit. Feed the real worker one command per slice
// and observe GPIO before each MCU instruction, independent of host timing.
#include "sim_avr.h"
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

static uint16_t commands[57];
static unsigned count, step;
static uint16_t previous, pending;
static int reverse, split;

static void add(unsigned state) {
  const unsigned pins[] = {2, 3, 8};
  if (count >= 57)
    exit(1);
  if (count)
    commands[count] = commands[count - 1];
  for (int i = 0; i < 3; i++) {
    int bit = reverse ? 2 - i : i;
    if (state & (1u << bit))
      commands[count] |= 1u << pins[bit];
    else
      commands[count] &= ~(1u << pins[bit]);
  }
  count++;
}

static ssize_t panel_read(int fd, void *dst, size_t size, off_t offset) {
  if (offset != 5648)
    return pread(fd, dst, size, offset);
  if (size != 16 || pending)
    return -1;
  *(unsigned __int128 *)dst = step == count ? 1 : commands[step++] << 2;
  // Withhold D8 on the first simultaneous D2 + D8 press.
  if (split && *(uint16_t *)dst == (0x104 << 2))
    *(unsigned __int128 *)dst = 4 << 2;
  return 16;
}

static int observe(avr_t *avr) {
  const uint16_t inputs = 0x10c, outputs = 0x3020;
  uint16_t levels = avr->data[0x29] | (avr->data[0x23] << 8);
  uint16_t drive = avr->data[0x2a] | (avr->data[0x24] << 8);
  if (step > 1) {
    uint16_t closed = commands[step - 1];
    if ((levels & inputs) != (inputs ^ closed) ||
        (drive & outputs) != outputs) {
      fprintf(stderr, "Partial input or missing drive at cycle %" PRIu64 "\n",
              avr->cycle);
      exit(1);
    }
    static unsigned last;
    if (last != step) {
      last = step;
      if (step == 2 && previous)
        exit(1);
      uint16_t target =
          ((closed & 4) << 11) | ((closed & 8) << 9) | ((closed & 256) >> 3);
      pending = previous ^ target;
      printf("%" PRIu64 " inputs %04x\n", avr->cycle, levels & inputs);
    }
    uint16_t changed = previous ^ (levels & outputs);
    if (changed & ~pending) {
      fprintf(stderr, "Unexpected LED edge at cycle %" PRIu64 "\n", avr->cycle);
      exit(1);
    }
    if (changed) {
      pending ^= changed;
      printf("%" PRIu64 " outputs %04x\n", avr->cycle, levels & outputs);
    }
  }
  previous = levels & outputs;
  return avr_run(avr);
}

#define main worker
#define pread panel_read
#define avr_run observe
#include "interactive.c"
#undef main

int main(int argc, char **argv) {
  (void)argv;
  reverse = argc == 2;
  split = argc == 3;
  add(0);
  for (unsigned high = 1; high < 8; high++) {
    add(high);
    for (unsigned low = 1; low < high; low++) {
      add(low);
      add(high);
    }
    add(0);
  }
  return worker(1, NULL) || step != 57;
}
