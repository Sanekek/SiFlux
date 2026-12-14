// The fixed Uno worker has no debugger, sockets, or VCD I/O. Treat any
// unexpected use as an execution error. Keep signatures checked upstream.
#include <stdio.h>
#include <stdlib.h>
#include "sim_avr.h"
#include "sim_gdb.h"
#include "sim_vcd_file.h"

static _Noreturn void unsupported(void) {
    fputs("GDB and VCD are unavailable in the Uno observer\n", stderr);
    exit(EXIT_FAILURE);
}

int avr_gdb_init(avr_t *avr) { unsupported(); }
void avr_deinit_gdb(avr_t *avr) { unsupported(); }
int avr_gdb_processor(avr_t *avr, int sleep) { unsupported(); }
void avr_gdb_handle_watchpoints(avr_t *avr, uint16_t addr, enum avr_gdb_watch_type type) { unsupported(); }
void avr_vcd_close(avr_vcd_t *vcd) { unsupported(); }
int avr_vcd_start(avr_vcd_t *vcd) { unsupported(); }
int avr_vcd_stop(avr_vcd_t *vcd) { unsupported(); }
