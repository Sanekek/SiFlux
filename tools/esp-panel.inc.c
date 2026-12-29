/* SPDX-License-Identifier: GPL-2.0-or-later
 * Single GPIO device, one fresh panel per process.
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

#ifdef _WIN32
#include <windows.h>

static HANDLE panel_fd = INVALID_HANDLE_VALUE;

static bool panel_open(void)
{
    /* Refuse symlinks and junctions, then check that the handle is a regular file. */
    HANDLE h = CreateFileA("panel", GENERIC_READ | GENERIC_WRITE,
                           FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
                           OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        return false;
    }
    BY_HANDLE_FILE_INFORMATION info;
    if (!GetFileInformationByHandle(h, &info) ||
        (info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT))) {
        CloseHandle(h);
        return false;
    }
    panel_fd = h;
    return true;
}

static bool panel_pread(void *buf, size_t len, uint64_t off)
{
    uint8_t *p = buf;
    while (len > 0) {
        OVERLAPPED ov = {0};
        ov.Offset = (DWORD)off;
        ov.OffsetHigh = (DWORD)(off >> 32);
        DWORD got = 0;
        if (!ReadFile(panel_fd, p, (DWORD)len, &got, &ov) || got == 0) {
            return false;
        }
        p += got;
        off += got;
        len -= got;
    }
    return true;
}

static bool panel_pwrite(const void *buf, size_t len, uint64_t off)
{
    const uint8_t *p = buf;
    while (len > 0) {
        OVERLAPPED ov = {0};
        ov.Offset = (DWORD)off;
        ov.OffsetHigh = (DWORD)(off >> 32);
        DWORD put = 0;
        if (!WriteFile(panel_fd, p, (DWORD)len, &put, &ov) || put == 0) {
            return false;
        }
        p += put;
        off += put;
        len -= put;
    }
    return true;
}
#else
static int panel_fd = -1;

static bool panel_open(void)
{
    panel_fd = open("panel", O_RDWR | O_NOFOLLOW | O_CLOEXEC);
    return panel_fd >= 0;
}

static bool panel_pread(void *buf, size_t len, uint64_t off)
{
    return pread(panel_fd, buf, len, (off_t)off) == (ssize_t)len;
}

static bool panel_pwrite(const void *buf, size_t len, uint64_t off)
{
    return pwrite(panel_fd, buf, len, (off_t)off) == (ssize_t)len;
}
#endif

static uint64_t contacts, closed, direction, latch;
static QEMUTimer *panel_timer;

/* Arduino-ESP32 3.3.12 hal/adc_ll.h and soc/{sens,apb_saradc}_reg.h.
 * Host supplies (unit << 4 | channel) slots and ideal millivolts. A block
 * is owned by one side at a time. The guest cannot address the panel. */
static uint64_t adc_pins;
static uint8_t adc_keys[16];
static uint16_t adc_rows[100][16];
static uint32_t sar[64];
static unsigned start1, start2, full_scale;
static int64_t block_start;

static unsigned conversion(unsigned unit, unsigned channel)
{
    int64_t ns = qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL) - block_start;
    unsigned row = MIN(ns / 100000, 99);
    for (unsigned i = 0; i < 16; i++) {
        if (adc_keys[i] == ((unit << 4) | channel)) {
            return (adc_rows[row][i] * full_scale + 1650) / 3300;
        }
    }
    fprintf(stderr, "ADC%u channel %u is not connected for analog input\n", unit, channel);
    exit(1);
}

static uint64_t sar_read(void *opaque, hwaddr addr, unsigned size)
{
    return sar[addr / 4];
}

static void sar_write(void *opaque, hwaddr addr, uint64_t value, unsigned size)
{
    uint32_t v = value;
    if (start1 && (addr == start1 || addr == start2)) {
        unsigned pads = (v >> 19) & 1023;
        v &= ~0x1ffffU;
        if (v & BIT(17)) {
            /* Driver self-calibration disconnects all external pads. */
            v |= BIT(16);
            if (pads) {
                v |= conversion(addr == start1 ? 1 : 2, __builtin_ctz(pads));
            }
        }
    } else if (!start1 && addr == 0x20 && (v & BIT(29))) {
        unsigned ch = (v >> 25) & 15;
        sar[0x2c / 4] = ch == 15 ? 0 : conversion(1, ch);
        sar[0x44 / 4] |= BIT(31);
    } else if (!start1 && addr == 0x4c) {
        sar[0x44 / 4] &= ~v;
    }
    sar[addr / 4] = v;
}

static void map_sar(hwaddr base)
{
    static const MemoryRegionOps ops = {
        .read = sar_read, .write = sar_write, .endianness = DEVICE_LITTLE_ENDIAN,
        .valid = { .min_access_size = 4, .max_access_size = 4 },
    };
    MemoryRegion *mr = g_new0(MemoryRegion, 1);
    memory_region_init_io(mr, NULL, &ops, sar, "panel-sar", sizeof(sar));
    memory_region_add_subregion_overlap(get_system_memory(), base, mr, 10);
}

static void adc_block(void)
{
    uint64_t ready;
    if (!panel_pread(&ready, 8, 80) || ready != 1 ||
        !panel_pread(adc_rows, sizeof(adc_rows), 88)) {
        fprintf(stderr, "Invalid ADC block\n");
        exit(1);
    }
    ready = 0;
    if (!panel_pwrite(&ready, 8, 80)) {
        exit(1);
    }
    block_start = qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL);
}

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
    if (!panel_pwrite(state, sizeof(state), 16)) {
        fprintf(stderr, "GPIO publication failed\n");
        exit(1);
    }
    do {
        if (!panel_pread(&command, sizeof(command), 8)) {
            fprintf(stderr, "GPIO command failed\n");
            exit(1);
        }
        if (command & 1) {
            uint64_t done = 1;
            if (!panel_pwrite(&done, sizeof(done), 32)) {
                exit(1);
            }
            qemu_system_shutdown_request(SHUTDOWN_CAUSE_HOST_QMP_QUIT);
            return;
        }
        if (command & 2) {
            g_usleep(10000);
        }
        if (adc_pins && !(command & 2)) {
            uint64_t ready;
            if (!panel_pread(&ready, 8, 80)) {
                exit(1);
            }
            if (!ready) {
                g_usleep(1000);
                continue;
            }
            adc_block();
        }
        if (!(command & 2)) {
            break;
        }
    } while (true);
    closed = (command >> 2) & contacts;
    timer_mod(panel_timer, qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL) + 10000000);
}

static void panel_init(Error **errp)
{
    if (!panel_open() || !panel_pread(&contacts, sizeof(contacts), 0) ||
        !panel_pread(&external, 8, 40) ||
        !panel_pread(&active_high, 8, 48) ||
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
    if (!panel_pread(&adc_pins, 8, 56) ||
        !panel_pread(adc_keys, 16, 64) || (adc_pins & contacts)) {
        error_setg(errp, "Invalid ADC panel");
        return;
    }
    if (adc_pins) {
        bool s2 = !strcmp(name, "esp32s2");
        full_scale = s2 ? 8191 : 4095;
        if (classic || s2 || !strcmp(name, "esp32s3")) {
            start1 = classic ? 0x54 : 0x0c;
            start2 = classic ? 0x94 : 0x30;
            map_sar(classic ? 0x3ff48800 : 0x60008800);
            if (s2) {
                map_sar(0x3f408800);
            }
        } else {
            map_sar(!strcmp(name, "esp32c6") ? 0x6000e000 : 0x60040000);
        }
        adc_block();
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
    if (direction & adc_pins) {
        fprintf(stderr, "Driver conflict on GPIO%d: ADC input configured as output\n",
                __builtin_ctzll(direction & adc_pins));
        exit(1);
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
