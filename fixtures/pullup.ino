#include <avr/io.h>

int main() {
  DDRB &= ~_BV(DDB5);
  PORTB |= _BV(PORTB5);  // Weak pull-up while D13 is still an input.
  for (;;) {}
}
