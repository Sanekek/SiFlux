// Timer 1 interrupts from two compare units, a pin-change interrupt and direct port access.
volatile unsigned ticks;

ISR(TIMER1_COMPA_vect) {
  PORTB ^= 1;
  ticks++;
}
ISR(TIMER1_COMPB_vect) {
  PORTB ^= 2;
}

void setup() {
  DDRB |= 7;
  noInterrupts();
  TCCR1A = 0;
  TCCR1B = _BV(WGM12) | _BV(CS11);
  OCR1A = 1999;
  OCR1B = 700;
  TIMSK1 = _BV(OCIE1A) | _BV(OCIE1B);
  interrupts();
}

void loop() {
  if (ticks >= 25) {
    noInterrupts();
    ticks = 0;
    interrupts();
    PORTB ^= 4;
  }
}
