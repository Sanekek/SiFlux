// Private simavr 1.7 worker for AVR D13 checks. The Rust parent supplies
// a fresh working directory and enforces the wall-clock and process limits.
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "sim_avr.h"
#include "sim_io.h"
#include "avr_uart.h"

enum {
    MAX_EVENTS = 100000,
    PINB_ADDR = 0x23,
    DDRB_ADDR = 0x24,
    PINC_ADDR = 0x26,
    DDRC_ADDR = 0x27,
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

static void load_application(avr_t *avr, size_t limit) {
    static uint8_t bytes[253952 + 1];
    if (limit >= sizeof bytes || limit > avr->flashend + 1)
        fail("invalid application limit");
    FILE *image = fopen("flash.bin", "rb");
    if (!image)
        fail("cannot open flash.bin");
    size_t size = fread(bytes, 1, limit + 1, image);
    if (ferror(image) || !size || size > limit || size % 2 || fclose(image))
        fail("invalid AVR application");
    avr_loadcode(avr, bytes, size, 0);
    if (memcmp(avr->flash, bytes, size))
        fail("flash contents differ from application");
    avr->codeend = size;
}

int main(int argc, char **argv) {
    static const struct {
        const char *model;
        uint32_t flash_end, ram_end, limit;
        uint8_t address_size, pin, pin_addr, ddr_addr;
        char uart;
    } targets[] = {
        {"atmega328p", 0x7fff, 0x8ff, 32256, 2, 5, PINB_ADDR, DDRB_ADDR, '0'},
        {"atmega168", 0x3fff, 0x4ff, 14336, 2, 5, PINB_ADDR, DDRB_ADDR, '0'},
        {"atmega1280", 0x1ffff, 0x21ff, 126976, 2, 7, PINB_ADDR, DDRB_ADDR, '0'},
        {"atmega2560", 0x3ffff, 0x21ff, 253952, 3, 7, PINB_ADDR, DDRB_ADDR, '0'},
        {"atmega32u4", 0x7fff, 0xaff, 28672, 2, 7, PINC_ADDR, DDRC_ADDR, '1'},
    };
    unsigned index = 0;
    if (argc > 1) {
        if (!strcmp(argv[1], "--atmega168"))
            index = 1;
        else if (!strcmp(argv[1], "--atmega1280"))
            index = 2;
        else if (!strcmp(argv[1], "--atmega2560"))
            index = 3;
        else if (!strcmp(argv[1], "--atmega32u4"))
            index = 4;
    }
    int next = 1 + (index != 0);
    int slow = index < 2 && argc > next && !strcmp(argv[next], "--8mhz");
    if (argc != next + slow)
        fail("unexpected observer arguments");
    const uint32_t clock_hz = slow ? 8000000 : 16000000;
    const uint64_t end = 4 * clock_hz;
    const uint8_t mask = 1 << targets[index].pin;
    avr_t *avr = avr_make_mcu_by_name(targets[index].model);
    if (!avr || avr_init(avr))
        fail("cannot initialize AVR");
    if (avr->flashend != targets[index].flash_end ||
        avr->ramend != targets[index].ram_end ||
        avr->address_size != targets[index].address_size)
        fail("unexpected AVR memory layout");
    avr->frequency = clock_hz;
    load_application(avr, targets[index].limit);
    avr_reset(avr);
    if (avr->cycle || avr->pc || avr->run_cycle_limit != 1)
        fail("unexpected reset state or instruction batching");

    FILE *trace = fopen("gpio.json", "wx");
    FILE *uart = fopen("uart.bin", "wbx");
    if (!trace || !uart)
        fail("cannot create evidence files");
    uint32_t flags = 0;
    avr_irq_t *tx = avr_io_getirq(avr, AVR_IOCTL_UART_GETIRQ(targets[index].uart), UART_IRQ_OUTPUT);
    if (!tx || avr_ioctl(avr, AVR_IOCTL_UART_SET_FLAGS(targets[index].uart), &flags))
        fail("selected UART unavailable");
    avr_irq_register_notify(tx, uart_output, uart);

    // Sample reset and every instruction boundary. A DDR write can raise
    // notifications before simavr has committed the direction and pin level.
    fputs("{\"events\":[", trace);
    unsigned count = 0;
    int previous = -1;
    while (avr->cycle < end) {
        int output = !!(avr->data[targets[index].ddr_addr] & mask);
        int high = !!(avr->data[targets[index].pin_addr] & mask);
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
    int truncated = avr->cycle < end;
    fprintf(trace, "],\"end_exclusive\":%" PRIu64 ",\"truncated\":%s}\n",
            (uint64_t)(truncated ? avr->cycle : end), truncated ? "true" : "false");
    if (ferror(trace) || fclose(trace) || fclose(uart))
        fail("cannot finish evidence files");
    avr_terminate(avr);
    free(avr);
    return EXIT_SUCCESS;
}
