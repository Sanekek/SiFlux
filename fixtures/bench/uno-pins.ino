// Uno bench fixture: what pins and peripherals do without wires, to compare with the simulator.
// Drives every pin except D0 and D1. Disconnect external wiring before use.
#include <EEPROM.h>
#include <SPI.h>
#include <Wire.h>
#include <avr/sleep.h>
#include <avr/wdt.h>
const byte duties[] = {1, 64, 200, 254};
const unsigned tones[] = {100, 440, 1000, 5000, 20000};
const int modes[] = {RISING, FALLING, CHANGE};
const uint32_t clocks[] = {8000000, 4000000, 1000000, 125000};
volatile unsigned hits, pc[3], dog;
void hit() { hits++; }
ISR(PCINT0_vect) { pc[0]++; }
ISR(PCINT1_vect) { pc[1]++; }
ISR(PCINT2_vect) { pc[2]++; }
ISR(WDT_vect) { dog++; }

uint32_t levels() { uint32_t m = 0; for (byte p = 2; p < 20; p++) m |= (uint32_t)digitalRead(p) << p; return m; }
void rest() { for (byte p = 2; p < 20; p++) { pinMode(p, INPUT_PULLUP); } delay(1); }
void say(const __FlashStringHelper *name, long value) { Serial.print(name); Serial.print(' '); Serial.println(value); Serial.flush(); }

void setup() {
  Serial.begin(115200);
  Serial.println(F("SiFlux Uno pins v1"));
  rest();
  // D13 has the LED on it.
  Serial.print(F("all pulled up ")); Serial.println(levels() | 1UL << 13, HEX);
  for (byte p = 2; p < 20; p++) {
    pinMode(p, OUTPUT); digitalWrite(p, LOW); delayMicroseconds(50);
    uint32_t low = levels() | 1UL << 13;
    digitalWrite(p, HIGH); delayMicroseconds(50);
    uint32_t high = levels() | 1UL << 13;
    if (p == 13) { digitalWrite(p, LOW); low = digitalRead(13); digitalWrite(p, HIGH); high = digitalRead(13); }
    Serial.print(F("pin ")); Serial.print(p); Serial.print(' '); Serial.print(low, HEX); Serial.print(' '); Serial.println(high, HEX);
    pinMode(p, INPUT_PULLUP);
  }
  // Writing a one to PINx switches an output.
  pinMode(7, OUTPUT); digitalWrite(7, LOW); PIND = 1 << 7; say(F("toggle"), digitalRead(7)); PIND = 1 << 7; say(F("toggle"), digitalRead(7)); rest();

  const byte pwm[] = {3, 5, 6, 9, 10, 11};
  for (byte i = 0; i < 6; i++) for (byte duty : duties) {
    pinMode(pwm[i], OUTPUT); analogWrite(pwm[i], duty); delay(10);
    unsigned long h = pulseIn(pwm[i], HIGH, 20000), l = pulseIn(pwm[i], LOW, 20000);
    Serial.print(F("pwm ")); Serial.print(pwm[i]); Serial.print(' '); Serial.print(duty); Serial.print(' '); Serial.print(h); Serial.print(' '); Serial.println(l);
    Serial.flush(); digitalWrite(pwm[i], LOW);
  }
  rest();
  for (unsigned f : tones) {
    tone(8, f); delay(30); unsigned long h = pulseIn(8, HIGH, 50000), l = pulseIn(8, LOW, 50000); noTone(8);
    Serial.print(F("tone ")); Serial.print(f); Serial.print(' '); Serial.print(h); Serial.print(' '); Serial.println(l); Serial.flush();
  }
  rest();
  for (byte p = 2; p < 4; p++) for (int mode : modes) {
    pinMode(p, OUTPUT); digitalWrite(p, LOW); attachInterrupt(digitalPinToInterrupt(p), hit, mode); delay(1); hits = 0;
    for (byte i = 0; i < 25; i++) { digitalWrite(p, HIGH); digitalWrite(p, LOW); }
    detachInterrupt(digitalPinToInterrupt(p)); Serial.print(F("interrupt ")); Serial.print(p); Serial.print(' '); say(F(""), hits);
  }
  rest();
  PCMSK0 = 1 << 0; PCMSK1 = 1 << 2; PCMSK2 = 1 << 4; PCIFR = 7; PCICR = 7;
  const byte change[] = {8, A2, 4};
  for (byte p : change) { pinMode(p, OUTPUT); for (byte i = 0; i < 10; i++) { digitalWrite(p, LOW); digitalWrite(p, HIGH); } }
  PCICR = 0; say(F("pin change B"), pc[0]); say(F("pin change C"), pc[1]); say(F("pin change D"), pc[2]); rest();

  // Timer1: capture on D8 and counting on D5.
  byte a = TCCR1A, b = TCCR1B;
  TCCR1A = 0; TCCR1B = 1 << ICES1 | 1; pinMode(8, OUTPUT); PORTB &= ~1; TIFR1 = 1 << ICF1; cli(); TCNT1 = 0;
  PORTB |= 1; asm volatile("nop\n nop\n nop\n nop"); uint16_t first = ICR1; TIFR1 = 1 << ICF1; PORTB &= ~1; delayMicroseconds(100); PORTB |= 1; asm volatile("nop\n nop\n nop\n nop"); uint16_t second = ICR1; sei();
  say(F("capture at"), first); say(F("capture distance"), second - first);
  TCCR1B = 7; TCNT1 = 0; pinMode(5, OUTPUT); PORTD &= ~(1 << 5);
  for (byte i = 0; i < 200; i++) { PORTD |= 1 << 5; delayMicroseconds(2); PORTD &= ~(1 << 5); delayMicroseconds(2); }
  say(F("clock input count"), TCNT1); TCCR1A = a; TCCR1B = b; rest();

  // Millisecond clock against its own microseconds.
  unsigned long m = millis(), u = micros(); while (millis() - m < 500) {} say(F("micros in 500 ms, by 100"), (micros() - u) / 100);

  // The writes take the time of an oscillator inside the chip.
  byte old[4]; for (byte i = 0; i < 4; i++) old[i] = EEPROM.read(1000 + i);
  u = micros(); for (byte i = 0; i < 4; i++) EEPROM.write(1000 + i, i * 37 + 5); eeprom_busy_wait(); u = micros() - u;
  bool good = true; for (byte i = 0; i < 4; i++) good &= EEPROM.read(1000 + i) == byte(i * 37 + 5);
  say(F("eeprom good"), good); say(F("~eeprom us for 4"), u);
  for (byte i = 0; i < 4; i++) EEPROM.update(1000 + i, old[i]);

  cli(); wdt_reset(); WDTCSR = 1 << WDCE | 1 << WDE; WDTCSR = 1 << WDIE | 1 << WDP2; sei(); dog = 0; u = micros(); while (dog < 4) {} u = micros() - u;
  say(F("~watchdog us for 4 of 256 ms"), u);
  // Power-down stops the clocks, so only the watchdog wakes it.
  Serial.flush(); set_sleep_mode(SLEEP_MODE_PWR_DOWN); dog = 0; m = millis(); wdt_reset(); sleep_enable(); sleep_cpu(); sleep_disable();
  say(F("woken by"), dog); say(F("ms counted in power-down"), millis() - m);
  cli(); WDTCSR = 1 << WDCE | 1 << WDE; WDTCSR = 0; sei();
  set_sleep_mode(SLEEP_MODE_IDLE); m = millis(); for (byte i = 0; i < 100; i++) sleep_mode(); say(F("ms for 100 idle sleeps"), millis() - m);

  SPI.begin(); pinMode(12, INPUT_PULLUP);
  for (uint32_t clock : clocks) {
    SPI.beginTransaction(SPISettings(clock, MSBFIRST, SPI_MODE0)); uint16_t crc = 0; TCCR1A = 0; TCCR1B = 1; cli(); TCNT1 = 0;
    byte got = SPI.transfer(0xA5); uint16_t t = TCNT1; sei(); SPI.endTransaction();
    Serial.print(F("spi ")); Serial.print(clock); Serial.print(' '); Serial.print(got, HEX); Serial.print(' '); Serial.println(t); Serial.flush();
  }
  SPI.end(); rest();
  Serial.println(F("before i2c")); Serial.flush();
  Wire.begin(); Wire.setWireTimeout(25000, true); byte found = 0, other = 0;
  for (byte n = 8; n < 120; n++) { Wire.beginTransmission(n); byte e = Wire.endTransmission(); if (!e) found++; else if (e != 2) other++; }
  say(F("i2c found"), found); say(F("i2c other errors"), other);
  Wire.beginTransmission(0x3C); Wire.write(0); say(F("i2c status"), Wire.endTransmission()); say(F("i2c read"), Wire.requestFrom(0x3C, 2)); Wire.end();
  Serial.println(F("end"));
}
void loop() {}
