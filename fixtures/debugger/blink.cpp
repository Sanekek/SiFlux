// The sketch of the debugger tests in src/live/debug/tests.rs, which name its lines.
// fixtures/debugger/build.sh compiles it.
#include "motor.h"
#include <avr/interrupt.h>
#include <avr/io.h>
#include <avr/pgmspace.h>
#include <util/delay.h>

enum Mode { IDLE, RUNNING = 5 };
struct Point {
  int x;
  uint8_t y;
  unsigned low : 3;
  signed high : 5;
  Point *next;
};

// Like the String of Arduino.
class String {
  char *buffer;
  unsigned capacity, len;

public:
  String(char *buffer, unsigned len) : buffer(buffer), capacity(len), len(len) {}
};

volatile uint8_t ticks;
int counter = -7;
long total = 100000;
float ratio = 1.5;
bool ready = true;
char letter = 'A';
char text[8] = "h\n";
Mode mode = RUNNING;
Point points[2] = {{1, 2, 3, -4, points}, {-5, 6, 7, 8, points}};
Point *selected = &points[1];
int grid[2][3] = {{1, 2, 3}, {4, 5, 6}};
const char *message = "ok";
int (*action)(int);
const uint8_t table[] PROGMEM = {9, 8, 7};
int unused;
String name(text, 1);
Motor motor(3);

// Makes the compiler believe that something else reads a variable.
void keep(const volatile void *variable) {
  asm volatile("" : : "r"(variable) : "memory");
}

ISR(TIMER0_OVF_vect) {
  ticks++;
}

int sum(int n) {
  if (n == 0)
    return 0;
  return n + sum(n - 1);
}

int twice(int value) {
  int result = value * 2;
  return result;
}

void add(long &into, const Point &from) {
  char copy[12];
  for (uint8_t i = 0; i < sizeof(copy); i++)
    copy[i] = 'a' + i + ticks;
  copy[from.y] = 0;
  into += from.x + copy[0];
}

int history[4];

// The compiler puts the upper half of a long into the registers of value once nobody needs it.
__attribute__((noinline)) int smooth(int *history, int value) {
  history[ticks & 3] = value;
  long all = 0;
  for (uint8_t i = 0; i < 4; i++)
    all += history[i];
  return all / 4;
}

// Multiplying calls a helper that leaves something else in the registers of the parameters.
__attribute__((noinline)) int scale(int value, int from, int to) {
  long wide = (long)value * to;
  long half = from / 2;
  return (wide + half) / from;
}

int overflow(int n) {
  volatile int big[40];
  big[0] = n;
  return overflow(n + 1) + big[0];
}

void setup() {
  action = twice;
  keep(&ratio), keep(&ready), keep(&letter), keep(text), keep(&mode);
  keep(&selected), keep(grid), keep(&message), keep(&name);
  counter = smooth(history, counter);
  history[0] = scale(300, 1024, 700);
  TCCR0B = 3;
  TIMSK0 = 1;
  sei();
}

void loop() {
  static uint8_t calls = 0;
  calls++;
  for (int i = 0; i < 3; i++) {
    total += twice(i);
  }
  counter = sum(3);
  motor.set(counter + motor.get());
  add(total, points[1]);
  _delay_ms(1);
  PORTB = pgm_read_byte(&table[counter & 1]);
  if (PIND & 4)
    counter = overflow(0);
}

int main() {
  setup();
  for (;;)
    loop();
}
