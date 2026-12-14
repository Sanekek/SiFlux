#include <avr/io.h>
#include <util/delay.h>

int main() {
  UBRR0 = 103;  // 9600 baud at 16 MHz, reset framing 8N1
  UCSR0B = _BV(TXEN0);
  for (const char *p = "PASS 2 Hz\r\n"; *p; ++p) {
    while (!(UCSR0A & _BV(UDRE0))) {}
    UDR0 = *p;
  }

  DDRB |= _BV(DDB5);
  for (;;) {
    PORTB |= _BV(PORTB5);
    _delay_ms(500);
    PORTB &= ~_BV(PORTB5);
    _delay_ms(500);
  }
}
