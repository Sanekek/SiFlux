// Private simavr 1.7 worker for the two Uno fixtures. The Rust parent supplies
// a fresh working directory and enforces the wall-clock and process limits.
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "sim_avr.h"
#include "sim_io.h"
#include "avr_uart.h"

enum {
    CLOCK_HZ = 16000000,
    END = 4 * CLOCK_HZ,
    MAX_EVENTS = 100000,
    PINB_ADDR = 0x23,
    DDRB_ADDR = 0x24,
    PB5_MASK = 1 << 5,
};

static void fail(const char *message) {
    fprintf(stderr, "simavr observer: %s\n", message);
    exit(EXIT_FAILURE);
}

static void uart_output(avr_irq_t *irq, uint32_t value, void *context) {
    (void)irq;
    static size_t count;
    if (count >= 4096 || value > UINT8_MAX || fputc((int)value, context) == EOF)
        fail("invalid UART output, overflow or write error");
    count++;
}

static void load_application(avr_t *avr) {
    uint8_t bytes[32256 + 1];
    FILE *image = fopen("flash.bin", "rb");
    if (!image)
        fail("cannot open flash.bin");
    size_t size = fread(bytes, 1, sizeof bytes, image);
    if (ferror(image) || !size || size == sizeof bytes || size % 2 || fclose(image))
        fail("invalid Uno application");
    avr_loadcode(avr, bytes, size, 0);
    if (memcmp(avr->flash, bytes, size))
        fail("flash contents differ from application");
    avr->codeend = size;
}

int main(void) {
    avr_t *avr = avr_make_mcu_by_name("atmega328p");
    if (!avr || avr_init(avr))
        fail("cannot initialize ATmega328P");
    avr->frequency = CLOCK_HZ;
    load_application(avr);
    avr_reset(avr);
    if (avr->cycle || avr->pc || avr->run_cycle_limit != 1)
        fail("unexpected reset state or instruction batching");

    FILE *trace = fopen("gpio.json", "wx");
    FILE *uart = fopen("uart.bin", "wbx");
    if (!trace || !uart)
        fail("cannot create evidence files");
    uint32_t flags = 0;
    avr_irq_t *tx = avr_io_getirq(avr, AVR_IOCTL_UART_GETIRQ('0'), UART_IRQ_OUTPUT);
    if (!tx || avr_ioctl(avr, AVR_IOCTL_UART_SET_FLAGS('0'), &flags))
        fail("UART0 unavailable");
    avr_irq_register_notify(tx, uart_output, uart);

    // Sample reset and every instruction boundary. A DDR write can raise
    // notifications before simavr has committed the direction and pin level.
    fputs("{\"events\":[", trace);
    unsigned count = 0;
    int previous = -1;
    while (avr->cycle < END) {
        int output = !!(avr->data[DDRB_ADDR] & PB5_MASK);
        int high = !!(avr->data[PINB_ADDR] & PB5_MASK);
        int state = output * 2 + high;
        if (state != previous) {
            if (count == MAX_EVENTS)
                break;
            fprintf(trace, "%s{\"cycle\":%" PRIu64 ",\"output\":%s,\"high\":%s}",
                    count ? "," : "", (uint64_t)avr->cycle,
                    output ? "true" : "false", high ? "true" : "false");
            previous = state;
            count++;
        }
        if (avr->pc >= avr->codeend || avr_run(avr) != cpu_Running)
            fail("execution left the running application");
    }
    int truncated = avr->cycle < END;
    fprintf(trace, "],\"end_exclusive\":%" PRIu64 ",\"truncated\":%s}\n",
            (uint64_t)(truncated ? avr->cycle : END), truncated ? "true" : "false");
    if (ferror(trace) || fclose(trace) || fclose(uart))
        fail("cannot finish evidence files");
    avr_terminate(avr);
    free(avr);
    return EXIT_SUCCESS;
}
