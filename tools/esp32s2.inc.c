/* SPDX-License-Identifier: GPL-2.0-or-later
 * Experimental single-core ESP32-S2 machine for the pinned Espressif QEMU.
 * Included by esp32s3.c to reuse the LX7 instruction translator. Register
 * offsets follow Arduino-ESP32 3.3.12 soc/esp32s2/register/soc headers.
 * One boot per process. Only the GPIO13 fixture path has been exercised.
 */

#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

static XtensaCPU *s2_cpu;

static uint8_t s2_flash[4194304];

static uint32_t s2_regs[0x100000 / 4];

static uint64_t s2_read(void *o, hwaddr a, unsigned size)
{
    uint32_t v = s2_regs[a / 4];
    /* Power-on reset, counter snapshots and instantaneous RTC calibration
     * against a 40 MHz crystal and nominal 90 kHz slow clock. */
    if (a == 0x8038) {
        v = 1;
    }
    if (a == 0x23038) {
        v = BIT(30);
    }
    if (a == 0x1f068 && (v & BIT(31))) {
        v |= BIT(15);
    }
    if (a == 0x1f06c) {
        v = (((s2_regs[0x1f068 / 4] >> 16) & 0x7fff) * 40000 / 90) << 7;
    }
    if (a == 0x8010) {
        v = qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL) * 9 / 100000;
    }
    if (a == 0x800c) {
        v = BIT(30);
    }
    /* Deterministic test data for boot. No entropy or security simulation. */
    if (a == 0x35110) {
        v = s2_regs[a / 4] = v * 1664525U + 1013904223U;
    }
    /* Both caches idle, synchronous cache operations complete immediately. */
    if (a == 0xf011c) {
        v = 0x1001;
    }
    if (a == 0xf0040 || a == 0xf0000) {
        v |= 0x2a82a00;
    }
    return v;
}

static void s2_write(void *o, hwaddr a, uint64_t v, unsigned size)
{
    /* The S2 system timer advances at 80 MHz. */
    if (a == 0x23038) {
        uint64_t now = qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL) * 2 / 25;
        s2_regs[0x23040 / 4] = now;
        s2_regs[0x2303c / 4] = now >> 32;
    }
    if (!a) {
        if (putchar(v) == EOF || fflush(stdout)) {
            exit(5);
        }
        return;
    }
    /* SPI1 command, status and quad reads. Flash contents are immutable. */
    if (a == 0x2000) {
        uint32_t *spi = s2_regs + 0x2000 / 4;
        static unsigned status;
        if (v == BIT(18)) {
            switch (spi[8] & 255) {
            case 0x9f:
                spi[22] = 0x1640ef;
                break;
            case 1:
                status = spi[22];
                break;
            case 5:
                spi[22] = status & 255;
                break;
            case 0x35:
                spi[22] = status >> 8;
                break;
            }
        }
        if (v == BIT(28)) {
            spi[22] = 0x1640ef;
        }
        if (v == BIT(27)) {
            spi[11] = 0;
        }
        if (v == BIT(31) || (v == BIT(18) && (spi[8] & 255) == 0xeb)) {
            unsigned addr = spi[1] & 0xffffff;
            if (addr >= sizeof(s2_flash)) {
                exit(3);
            }
            memcpy(spi + 22, s2_flash + addr, MIN(64, sizeof(s2_flash) - addr));
        }
        v = 0;
    }
    /* Populate mapped 64 KiB flash pages on IBUS0/1 and IBUS2. */
    if (a >= 0xf1020 && a < 0xf1300 && v >= 0x8000 && v < 0x8040) {
        unsigned p = (a - 0xf1000) / 4;
        cpu_physical_memory_write(p >= 128 ? 0x3f000000 + ((p - 128) << 16)
                                           : 0x40000000 + (p << 16),
                                  s2_flash + ((v - 0x8000) << 16), 65536);
    }
    s2_regs[a / 4] = v;
    /* CPU clock selection drives CCOUNT and FreeRTOS tick interrupts. */
    if (a == 0xc0018 || a == 0xc008c) {
        unsigned freq = 40;
        if (((s2_regs[0xc008c / 4] >> 10) & 3) == 1) {
            freq = 80 * (1 + (s2_regs[0xc0018 / 4] & 3));
            if (freq > 240) {
                exit(4);
            }
        }
        clock_update_hz(s2_cpu->clock, freq * 1000000);
    }
    /* Route FROM_CPU_0 through the interrupt matrix for task yields. */
    if (a == 0xc0058) {
        const XtensaConfig *cfg = s2_cpu->env.config;
        for (int i = 0; i < cfg->nextint; i++) {
            if (cfg->extint[i] == s2_regs[0xc2070 / 4]) {
                qemu_set_irq(xtensa_get_extints(&s2_cpu->env)[i], v & 1);
            }
        }
    }
}

static const MemoryRegionOps s2_ops = {
    .read = s2_read, .write = s2_write, .endianness = DEVICE_LITTLE_ENDIAN};

static MemoryRegion *s2_ram(const char *name, hwaddr base, size_t size)
{
    MemoryRegion *m = g_new0(MemoryRegion, 1);
    memory_region_init_ram(m, NULL, name, size, &error_fatal);
    memory_region_add_subregion(get_system_memory(), base, m);
    return m;
}

static void s2_alias(MemoryRegion *m, hwaddr base, hwaddr off, size_t size)
{
    MemoryRegion *a = g_new0(MemoryRegion, 1);
    memory_region_init_alias(a, NULL, "s2_alias", m, off, size);
    memory_region_add_subregion_overlap(get_system_memory(), base, a, base == 0x60000000 ? -1 : 1);
}

static void s2_reset(void *o)
{
    cpu_reset(CPU(o));
    XTENSA_CPU(o)->env.pc = 0x40000400;
}

static void s2_init(MachineState *ms)
{
#ifdef _WIN32
    _setmode(_fileno(stdout), _O_BINARY);
#endif
    FILE *f = fopen("flash.bin", "rb");
    if (!f || fread(s2_flash, 1, sizeof(s2_flash), f) != sizeof(s2_flash)) {
        exit(3);
    }
    fclose(f);
    XtensaCPU *cpu = XTENSA_CPU(cpu_create(TYPE_ESP32S3_CPU));
    s2_cpu = cpu;
    cpu->env.ext = qemu_memalign(16, sizeof(CPUXtensaEsp32s3State));
    memset(cpu->env.ext, 0, sizeof(CPUXtensaEsp32s3State));
    qemu_register_reset(s2_reset, cpu);
    MemoryRegion *rom = s2_ram("s2rom", 0x40000000, 0x20000);
    s2_alias(rom, 0x3ffa0000, 0x10000, 0x10000);
    if (load_image_targphys("esp32s2-rom.bin", 0x40000000, 0x20000) != 0x20000) {
        exit(2);
    }
    MemoryRegion *ram = s2_ram("s2ram", 0x3ffb0000, 0x50000);
    s2_alias(ram, 0x40020000, 0, 0x50000);
    memory_region_set_readonly(rom, true);
    s2_ram("mmu", 0x61802000, 0x2000);
    s2_ram("rtc", 0x50000000, 0x2000);
    s2_alias(s2_ram("fast", 0x3ff9e000, 0x2000), 0x40070000, 0, 0x2000);
    MemoryRegion *io = g_new0(MemoryRegion, 1);
    memory_region_init_io(io, NULL, &s2_ops, NULL, "s2io", 0x100000);
    memory_region_add_subregion_overlap(get_system_memory(), 0x3f400000, io, -1);
    s2_alias(io, 0x60000000, 0, 0x100000);
    s2_alias(io, 0x61800000, 0xf0000, 0x1000);
    s2_alias(io, 0x61801000, 0xf1000, 0x1000);
    s2_ram("drom", 0x3f000000, 0x400000);
    s2_ram("irom", 0x40080000, 0x780000);
    DeviceState *sha = qdev_new(TYPE_ESP32S3_SHA);
    DeviceState *dma = qdev_new(TYPE_ESP32S3_GDMA);
    object_property_set_link(OBJECT(dma), "soc_mr", OBJECT(ram), &error_fatal);
    sysbus_realize_and_unref(SYS_BUS_DEVICE(dma), &error_fatal);
    ESP_SHA(sha)->gdma = ESP_GDMA(dma);
    sysbus_realize_and_unref(SYS_BUS_DEVICE(sha), &error_fatal);
    sysbus_mmio_map(SYS_BUS_DEVICE(sha), 0, 0x6003b000);
    /* The common observer samples OUT and ENABLE writes, including the APB alias. */
    DeviceState *gpio = qdev_new(TYPE_ESP32_GPIO);
    qdev_prop_set_uint32(gpio, "strap_mode", 0xa);
    sysbus_realize_and_unref(SYS_BUS_DEVICE(gpio), &error_fatal);
    sysbus_mmio_map(SYS_BUS_DEVICE(gpio), 0, 0x3f404000);
    MemoryRegion *bank = sysbus_mmio_get_region(SYS_BUS_DEVICE(gpio), 0);
    s2_alias(bank, 0x60004000, 0, memory_region_size(bank));
}

static void s2_class(MachineClass *mc)
{
    mc->desc = "Experimental S2";
    mc->init = s2_init;
    mc->default_ram_size = 0;
}
DEFINE_MACHINE("esp32s2", s2_class)
