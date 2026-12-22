"""Offline Linux wire-format test. Synthetic PIN/DDR data, no firmware or simavr."""
from pathlib import Path
import struct
import subprocess
import tempfile

worker = Path(__file__).resolve().parents[1] / "tools" / "interactive.c"
# Compile the shipping worker against a minimal register fixture. Advance a
# single cycle per call and request stop after a single virtual 10 ms block.
mock = r"""
#include <fcntl.h>
#include <stdint.h>
#include <stdlib.h>
#include <unistd.h>
#include <string.h>
typedef uint64_t avr_cycle_count_t;
typedef struct { unsigned char data[512], flash[512]; unsigned frequency, pc,
    run_cycle_limit, codeend, flashend, avcc, vcc; uint64_t cycle; } avr_t;
typedef int avr_irq_t;
typedef struct { unsigned kind, src; } avr_adc_mux_t;
typedef struct { char name; unsigned mask, value; } avr_ioport_external_t;
enum { ADC_MUX_SINGLE, ADC_IRQ_ADC0, ADC_IRQ_OUT_TRIGGER, UART_IRQ_OUTPUT,
       UART_IRQ_INPUT, UART_IRQ_OUT_XOFF, cpu_Running };
#define AVR_IOCTL_ADC_GETIRQ 0
#define AVR_IOCTL_UART_GETIRQ(port) (port)
#define AVR_IOCTL_UART_SET_FLAGS(port) (port)
#define AVR_IOCTL_IOPORT_GETIRQ(port) (port)
#define AVR_IOCTL_IOPORT_SET_EXTERNAL(port) (port)
static avr_t *avr_make_mcu_by_name(const char *name) {
    avr_t *a = calloc(1, sizeof *a);
    a->flashend=253953;
    a->run_cycle_limit=1;
    return a;
}
static int avr_init(avr_t *a) { return 0; }
static void avr_loadcode(avr_t *a,void *code,int size,int n){memcpy(a->flash,code,size);}
static void avr_reset(avr_t *a){}
static void avr_terminate(avr_t *a){}
static int avr_ioctl(avr_t *a,int port,void *args){return 0;}
static avr_irq_t *avr_io_getirq(avr_t *a,int port,int bit){static int irq;return &irq;}
static void avr_irq_register_notify(avr_irq_t *i,void (*cb)(avr_irq_t *,uint32_t,void *),void *ctx){}
static void avr_raise_irq(avr_irq_t *i,unsigned value){}
static int avr_run(avr_t *a) {
    uint64_t t=++a->cycle;
    a->data[0x24]=32;
    a->data[0x23]=(a->flash[0] ? t%2 : t>=7 && t<10) ? 32 : 0;
    a->data[0x106]=a->data[0x107]=128;
    if(t==a->frequency/100){
        int fd=open("panel",O_RDWR);
        if(pwrite(fd,"\1",1,5648)!=1) abort();
        close(fd);
    }
    return cpu_Running;
}
"""
with tempfile.TemporaryDirectory(prefix="Logic µ ") as d:
    root = Path(d)
    for h in ("avr_adc.h", "avr_ioport.h", "avr_uart.h", "sim_avr.h"):
        (root / h).write_text(mock if h == "sim_avr.h" else "")
    subprocess.run(["cc", "-std=gnu11", "-O2", "-I.", str(worker), "-o", "mock"],
                   cwd=root, check=True, timeout=30)

    def run(mode="", mega=False):
        panel = bytearray(5700 if mode == "sampled" else 8912)
        panel[5632:5648] = (1 << (69 if mega else 13)).to_bytes(16, "little")
        if mode == "adc":
            struct.pack_into("<HH", panel, 5696, 1, 5000)
            panel[4115] = 1
            for i in range(100):
                struct.pack_into("<H", panel, 5700 + i * 32, 20 * i)
        (root / "panel").write_bytes(panel)
        (root / "flash.bin").write_bytes(bytes([int(mode == "overflow"), 0]))
        subprocess.run(["./mock"] + (["--atmega2560"] if mega else []),
                       cwd=root, timeout=5, check=True)
        return (root / "panel").read_bytes()

    assert len(run("sampled")) == 5700
    data = run()
    assert struct.unpack_from("<Q", data, 8904) == (5,)
    assert [struct.unpack_from("<QQ8xQ", data, 8912 + 72 * i) for i in range(5)] == [
        (0, 0, 0), (1, 0, 8192), (7, 8192, 8192), (10, 0, 8192), (160000, 0, 8192)]
    data = run(mega=True)
    assert struct.unpack_from("<QQ", data, 8912 + 72 + 16) == (32, 0)
    data = run("adc")
    assert struct.unpack_from("<Q", data, 8904) == (104,)
    assert struct.unpack_from("<Q32xH", data, 8912 + 72 * 4) == (1600, 20)
    data = run("overflow")
    assert len(data) == 8912 + 65536 * 72
    assert struct.unpack_from("<Q", data, 8904) == ((1 << 63) + 65536,)
    print("Mock AVR capture: sampled, short pulse, Mega D69, ADC, saturation passed")
