/* SPDX-License-Identifier: GPL-2.0-or-later
 * Linux x86-64 desktop. Single GPIO device, one fresh panel per process.
 * The guest sees only register values. Offsets from Arduino-ESP32 3.3.12
 * soc/gpio_reg.h. Delegate unrelated registers (including straps).
 */
static int panel_fd;
static uint64_t contacts, closed, direction, latch;
static QEMUTimer *panel_timer;

static uint64_t panel_levels(void)
{
    return (latch & direction) | (contacts & ~closed);
}

static void panel_tick(void *opaque)
{
    uint64_t command;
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
    closed = command >> 2;
    timer_mod(panel_timer, qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL) + 10000000);
}

static void panel_init(Error **errp)
{
    panel_fd = open("panel", O_RDWR | O_NOFOLLOW | O_CLOEXEC);
    if (panel_fd < 0 || read(panel_fd, &contacts, sizeof(contacts)) != sizeof(contacts)) {
        error_setg(errp, "Cannot open GPIO panel");
        return;
    }
    panel_timer = timer_new_ns(QEMU_CLOCK_VIRTUAL, panel_tick, NULL);
    timer_mod(panel_timer, 500000000);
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
