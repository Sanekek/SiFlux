// Uno Rev3, simavr 1.7. Keep the original M1 observer independently reproducible.
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "sim_avr.h"
#include "avr_ioport.h"
#include "avr_uart.h"

enum { END = 64000000, D2 = 4, D13 = 32, PINB = 0x23, DDRB = 0x24, PIND = 0x29, DDRD = 0x2a };

static void fail(const char *reason) {
    fprintf(stderr, "Button observation failed: %s\n", reason);
    exit(EXIT_FAILURE);
}

static void drive(avr_t *avr, avr_irq_t *pin, unsigned high) {
    avr_ioport_external_t ext = {.name = 'D', .mask = D2, .value = high ? D2 : 0};
    if (avr_ioctl(avr, AVR_IOCTL_IOPORT_SET_EXTERNAL('D'), &ext))
        fail("external drive");
    avr_raise_irq(pin, high);
}

int main(void) {
    avr_t *avr = avr_make_mcu_by_name("atmega328p");
    if (!avr || avr_init(avr)) fail("MCU");
    avr->frequency = 16000000;
    uint8_t image[32257];
    FILE *flash = fopen("flash.bin", "rb");
    if (!flash) fail("image");
    size_t size = fread(image, 1, sizeof image, flash);
    if (ferror(flash) || fclose(flash) || !size || size % 2 || size >= sizeof image) fail("image size");
    avr_loadcode(avr, image, size, 0);
    avr->codeend = size;
    avr_reset(avr);
    if (avr->pc || avr->cycle || avr->run_cycle_limit != 1 || memcmp(image, avr->flash, size))
        fail("reset or image mismatch");
    uint32_t flags = 0;
    if (avr_ioctl(avr, AVR_IOCTL_UART_SET_FLAGS('0'), &flags)) fail("UART");
    avr_irq_t *pin = avr_io_getirq(avr, AVR_IOCTL_IOPORT_GETIRQ('D'), 2);
    FILE *plan = fopen("drive.txt", "r"), *trace = fopen("button.json", "wx");
    if (!pin || !plan || !trace) fail("I/O");
    uint32_t at[5], high[5];
    for (unsigned i = 0; i < 5; ++i) {
        if (fscanf(plan, "%" SCNu32 " %" SCNu32, &at[i], &high[i]) != 2 || high[i] > 1 ||
            at[i] >= END || (i ? at[i] <= at[i-1] : at[i] != 0)) fail("drive schedule");
    }
    fclose(plan);
    unsigned next = 0, count = 0;
    int previous = -1;
    fputs("{\"samples\":[", trace);
    while (avr->cycle < END) {
        if (next < 5 && avr->cycle >= at[next]) {
            drive(avr, pin, high[next]);
            next++;
        }
        int state = (!!(avr->data[PIND] & D2)) | (!!(avr->data[DDRD] & D2) << 1) |
                    (!!(avr->data[PINB] & D13) << 2) | (!!(avr->data[DDRB] & D13) << 3);
        if (state != previous) {
            if (count == 100000) break;
            fprintf(trace, "%s[%" PRIu64 ",%d,%d,%d,%d]", count++ ? "," : "",
                    (uint64_t)avr->cycle, state & 1, (state >> 1) & 1, (state >> 2) & 1, state >> 3);
            previous = state;
        }
        if (avr->pc >= avr->codeend || avr_run(avr) != cpu_Running) fail("MCU stopped");
    }
    fprintf(trace, "],\"end_exclusive\":%" PRIu64 "}\n", (uint64_t)(avr->cycle < END ? avr->cycle : END));
    if (ferror(trace) || fclose(trace)) fail("trace");
    avr_terminate(avr);
    free(avr);
    return 0;
}
