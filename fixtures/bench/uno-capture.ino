// Uno bench fixture: how late Timer1 notices edges on D8 and D5. Disconnect external wiring before use.
#define WAIT(n) __builtin_avr_delay_cycles(n)

void result(const char *name, byte n, uint16_t value, bool captured = true) {
  Serial.print(name); Serial.print(' '); Serial.print(n); Serial.print(' '); Serial.print(value);
  Serial.println(captured ? "" : " none"); Serial.flush();
}

// The count that Timer1 captures when D8 changes N cycles later. With a width, the pin changes back.
template <byte CONTROL, byte N, byte WIDTH = 0> void capture(const char *name) {
  const bool rise = CONTROL & 1 << ICES1;
  cli();
  if (rise) PORTB &= ~1; else PORTB |= 1;
  WAIT(20);
  TCCR1B = CONTROL; TIFR1 = 1 << ICF1; GTCCR = 1 << TSM | 1 << PSRSYNC; TCNT1 = 0; ICR1 = 0; GTCCR = 0;
  WAIT(N);
  if (rise) PORTB |= 1; else PORTB &= ~1;
  if (WIDTH) { WAIT(WIDTH - 2); PORTB &= ~1; }
  WAIT(40);
  uint16_t count = ICR1; bool captured = TIFR1 >> ICF1 & 1;
  sei();
  result(name, WIDTH ? WIDTH : N, count, captured);
}

// What the program reads N cycles after an edge: the count of clock pin D5, and the capture flag of D8.
template <byte N> void visible() {
  cli(); PORTD &= ~32; TCCR1B = 7; TCNT1 = 0; WAIT(20); PORTD |= 32; WAIT(N); byte count = TCNT1L; sei();
  result("clock", N, count);
  cli(); PORTB &= ~1; TCCR1B = 1 << ICES1 | 1; TIFR1 = 1 << ICF1; WAIT(20); PORTB |= 1; WAIT(N); byte flags = TIFR1; sei();
  result("flag", N, flags >> ICF1 & 1);
}

template <byte CONTROL, byte N> struct Upto {
  static void run(const char *name) { Upto<CONTROL, N - 1>::run(name); capture<CONTROL, N>(name); }
};
template <byte CONTROL> struct Upto<CONTROL, 0> {
  static void run(const char *name) { capture<CONTROL, 0>(name); }
};

void setup() {
  Serial.begin(115200); Serial.println(F("SiFlux Uno capture v1")); Serial.flush();
  pinMode(8, OUTPUT); pinMode(5, OUTPUT); TCCR1A = 0;
  const byte RISE = 1 << ICES1, FILTER = 1 << ICNC1;
  Upto<RISE | 2, 16>::run("rise/8");
  Upto<2, 8>::run("fall/8");
  Upto<RISE | 1, 3>::run("rise/1");
  Upto<RISE | FILTER | 2, 8>::run("filtered/8");
  Upto<RISE | FILTER | 1, 3>::run("filtered/1");
  capture<RISE | FILTER | 1, 0, 2>("pulse");
  capture<RISE | FILTER | 1, 0, 3>("pulse");
  capture<RISE | FILTER | 1, 0, 4>("pulse");
  capture<RISE | FILTER | 1, 0, 5>("pulse");
  visible<0>(); visible<1>(); visible<2>(); visible<3>();
  // The datasheet says that ICR1 can only be written while it sets the top. An Uno takes the value anyway.
  TCCR1B = 0; ICR1 = 0x1234; result("written", 0, ICR1);
  Serial.println(F("end"));
}
void loop() {}
