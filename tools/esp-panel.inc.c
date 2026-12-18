/* SPDX-License-Identifier: GPL-2.0-or-later
 * Linux x86-64 desktop. Single GPIO device, one fresh panel per process.
 * The guest sees only register values. Offsets from Arduino-ESP32 3.3.12
 * soc/gpio_reg.h. Delegate unrelated registers (including straps).
 */
#include "exec/address-spaces.h"
#include "hw/boards.h"

static uint64_t external, active_high, up, down;
static uint32_t mux[64], rtc[64];
static bool classic;

/* Arduino-ESP32 3.3.12 soc/io_mux_reg.h and soc/rtc_io_reg.h.
 * Classic ESP32 uses non-linear IO_MUX offsets and RTC pulls for RTC pads.
 * Keep register readback for the driver's read-modify-write operations. */
static void set_pull(unsigned pin, bool pu, bool pd)
{
    uint64_t mask = 1ULL << pin;
    up = (up & ~mask) | (pu ? mask : 0);
    down = (down & ~mask) | (pd ? mask : 0);
}

static uint64_t pad_read(void *opaque, hwaddr addr, unsigned size)
{
    return ((uint32_t *)opaque)[addr / 4];
}

static void pad_write(void *opaque, hwaddr addr, uint64_t value, unsigned size)
{
    static const uint8_t touch[] = {4, 0, 2, 15, 13, 12, 14, 27};
    static const uint8_t offsets[] = {
        0x44, 0x88, 0x40, 0x84, 0x48, 0x6c, 0x60, 0x64,
        0x68, 0x54, 0x58, 0x5c, 0x34, 0x38, 0x30, 0x3c,
        0x4c, 0x50, 0x70, 0x74, 0x78, 0x7c, 0x80, 0x8c
    };
    ((uint32_t *)opaque)[addr / 4] = value;
    if (opaque == rtc) {
        if (addr == 0x8c) {
            set_pull(32, value & BIT(22), value & BIT(23));
            set_pull(33, value & BIT(27), value & BIT(28));
        } else if (addr == 0x84 || addr == 0x88) {
            set_pull(addr == 0x84 ? 25 : 26, value & BIT(27), value & BIT(28));
        } else if (addr >= 0x94 && addr <= 0xb0) {
            set_pull(touch[(addr - 0x94) / 4], value & BIT(27), value & BIT(28));
        }
    } else if (classic) {
        for (unsigned i = 0; i < ARRAY_SIZE(offsets); i++) {
            if (addr == offsets[i] && !memchr(touch, i, sizeof(touch))) {
                set_pull(i, value & BIT(8), value & BIT(7));
            }
        }
    } else if (addr >= 4 && addr <= 49 * 4) {
        set_pull(addr / 4 - 1, value & BIT(8), value & BIT(7));
    }
}

static void map_pads(hwaddr base, uint32_t *regs)
{
    static const MemoryRegionOps ops = {
        .read = pad_read, .write = pad_write, .endianness = DEVICE_LITTLE_ENDIAN,
        .valid = { .min_access_size = 4, .max_access_size = 4 },
    };
    MemoryRegion *mr = g_new0(MemoryRegion, 1);
    memory_region_init_io(mr, NULL, &ops, regs, "panel-pads", sizeof(mux));
    memory_region_add_subregion_overlap(get_system_memory(), base, mr, 10);
}

static int panel_fd;
static uint64_t contacts, closed, direction, latch;
static QEMUTimer *panel_timer;

static uint64_t panel_levels(void)
{
    uint64_t high = up | (external & ~active_high);
    high = (high & ~closed) | (closed & active_high);
    return (latch & direction) | (high & ~direction);
}

static void panel_tick(void *opaque)
{
    uint64_t command;
    uint64_t opposing = contacts & ((up & down) | (active_high & up) |
                                     (~active_high & down));
    uint64_t floating = contacts & ~(external | up | down | closed);
    if (opposing || floating) {
        unsigned pin = __builtin_ctzll(opposing ? opposing : floating);
        fprintf(stderr, "GPIO%u %s: %s\n", pin,
                opposing ? "Incompatible pull direction" : "Floating input",
                external & (1ULL << pin) ? "use INPUT with the external resistor" :
                active_high & (1ULL << pin) ? "use INPUT_PULLDOWN or a pull-down resistor" :
                "use INPUT_PULLUP or a pull-up resistor");
        exit(1);
    }
    uint64_t state[] = { panel_levels() | (1ULL << 63), direction };
    if (pwrite(panel_fd, state, sizeof(state), 16) != sizeof(state)) {
        perror("GPIO publication");
        exit(1);
    }
    do {
        if (pread(panel_fd, &command, sizeof(command), 8) != sizeof(command)) {
            perror("GPIO command");
            exit(1);
        }
        if (command & 1) {
            uint64_t done = 1;
            if (pwrite(panel_fd, &done, sizeof(done), 32) != sizeof(done)) {
                exit(1);
            }
            qemu_system_shutdown_request(SHUTDOWN_CAUSE_HOST_QMP_QUIT);
            return;
        }
        if (command & 2) {
            g_usleep(10000);
        }
    } while (command & 2);
    closed = (command >> 2) & contacts;
    timer_mod(panel_timer, qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL) + 10000000);
}

static void panel_init(Error **errp)
{
    panel_fd = open("panel", O_RDWR | O_NOFOLLOW | O_CLOEXEC);
    if (panel_fd < 0 || read(panel_fd, &contacts, sizeof(contacts)) != sizeof(contacts) ||
        pread(panel_fd, &external, 8, 40) != 8 ||
        pread(panel_fd, &active_high, 8, 48) != 8 ||
        ((external | active_high) & ~contacts)) {
        error_setg(errp, "Cannot open GPIO panel");
        return;
    }
    const char *name = MACHINE_GET_CLASS(current_machine)->name;
    classic = !strcmp(name, "esp32");
    if (classic) {
        map_pads(0x3ff48400, rtc);
        map_pads(0x3ff49000, mux);
    } else if (!strcmp(name, "esp32s2")) {
        map_pads(0x3f409000, mux);
        map_pads(0x60009000, mux);
    } else {
        map_pads(!strcmp(name, "esp32c6") ? 0x60090000 : 0x60009000, mux);
    }
    panel_timer = timer_new_ns(QEMU_CLOCK_VIRTUAL, panel_tick, NULL);
    /* Classic ESP32 Arduino startup reaches pinMode after 600 ms. */
    timer_mod(panel_timer, 1000000000);
}

static uint64_t panel_read(void *opaque, hwaddr addr, unsigned size)
{
    switch (addr) {
    case 0x04: return (uint32_t)latch;
    case 0x10: return latch >> 32;
    case 0x20: return (uint32_t)direction;
    case 0x2c: return direction >> 32;
    case 0x3c: return (uint32_t)panel_levels();
    case 0x40: return panel_levels() >> 32;
    default: return upstream_gpio_ops.read(opaque, addr, size);
    }
}

static void panel_write(void *opaque, hwaddr addr, uint64_t value, unsigned size)
{
    uint64_t *reg;
    if (addr >= 0x04 && addr <= 0x18) {
        reg = &latch;
        addr -= 0x04;
    } else if (addr >= 0x20 && addr <= 0x34) {
        reg = &direction;
        addr -= 0x20;
    } else {
        upstream_gpio_ops.write(opaque, addr, value, size);
        return;
    }
    unsigned shift = addr >= 12 ? 32 : 0;
    uint64_t bits = (uint64_t)(uint32_t)value << shift;
    switch (addr % 12) {
    case 0: *reg = (*reg & ~(0xffffffffULL << shift)) | bits; break;
    case 4: *reg |= bits; break;
    case 8: *reg &= ~bits; break;
    }
    if (direction & contacts) {
        fprintf(stderr, "Driver conflict on GPIO%d: wired contact configured as output\n",
                __builtin_ctzll(direction & contacts));
        exit(1);
    }
}

static const MemoryRegionOps gpio_ops = {
    .read = panel_read,
    .write = panel_write,
    .endianness = DEVICE_LITTLE_ENDIAN,
    .valid = { .min_access_size = 4, .max_access_size = 4 },
};
