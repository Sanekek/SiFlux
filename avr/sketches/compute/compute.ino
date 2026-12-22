// Nothing but arithmetic: integers, floats, strings, sorting and recursion. Prints checksums.
#if defined(__AVR_ATmega32U4__)
#define MONITOR Serial1
#else
#define MONITOR Serial
#endif

uint32_t crc(uint32_t sum, const void *data, size_t size) {
  for (const uint8_t *p = (const uint8_t *)data; size--; p++) {
    sum ^= *p;
    for (uint8_t bit = 0; bit < 8; bit++) sum = sum >> 1 ^ (sum & 1 ? 0xedb88320 : 0);
  }
  return sum;
}

int compare(const void *a, const void *b) {
  return *(const int *)a < *(const int *)b ? -1 : *(const int *)a > *(const int *)b;
}

unsigned long ackermann(unsigned long m, unsigned long n) {
  return !m ? n + 1 : ackermann(m - 1, n ? ackermann(m, n - 1) : 1);
}

void setup() {
  MONITOR.begin(9600);
}

void loop() {
  static uint32_t seed = 1;
  int values[64];
  for (int &value : values) value = seed = seed * 1103515245 + 12345;
  qsort(values, 64, sizeof *values, compare);
  MONITOR.println(crc(~0, values, sizeof values), HEX);
  float f = seed / 1000.0;
  float results[] = {sin(f), sqrt(f), exp(f / 1e7), log(f + 1), atan2(f, 3), pow(f, 0.3), fmod(f, 7)};
  MONITOR.println(crc(~0, results, sizeof results), HEX);
  char text[40];
  snprintf(text, sizeof text, "%ld %08lx %d", (long)seed / 7, seed % 1000003, (int)(seed >> 9) * -3);
  MONITOR.println(text);
  MONITOR.println(ackermann(2, seed & 15));
  int64_t wide = (int64_t)seed * seed / 12345 % 1000000007;
  MONITOR.println(crc(~0, &wide, sizeof wide), HEX);
}
