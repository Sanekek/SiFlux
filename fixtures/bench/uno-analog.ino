// Uno bench fixture: analog inputs that the sketch sets itself, the comparator, the thermometer and the clock.
// Nothing may be wired to the board.
long mean(byte mux, byte n = 32) { ADMUX = mux; delay(20); long s = 0; for (byte i = 0; i < n + 2; i++) { ADCSRA |= 1 << ADSC; while (ADCSRA & 1 << ADSC) {} if (i > 1) s += ADC; } return s * 10 / n; }
void setup() {
  Serial.begin(115200);
  Serial.println(F("SiFlux Uno analog v1"));
  for (byte p = 0; p < 6; p++) {
    byte pin = A0 + p; Serial.print('A'); Serial.print(p);
    pinMode(pin, OUTPUT); digitalWrite(pin, LOW); Serial.print(F(" low ")); Serial.print(analogRead(pin));
    digitalWrite(pin, HIGH); Serial.print(F(" high ")); Serial.print(analogRead(pin));
    pinMode(pin, INPUT_PULLUP); delay(1); Serial.print(F(" pull-up ")); Serial.println(analogRead(pin));
    pinMode(pin, INPUT);
  }
  long vcc = 11253000L / mean(0x4E); Serial.print(F("supply mV if the reference is 1.1 V ")); Serial.println(vcc);
  Serial.print(F("thermometer ")); Serial.println(mean(0xC8));
  pinMode(6, OUTPUT); pinMode(7, OUTPUT); ACSR = 0; ADCSRB = 0;
  for (byte i = 0; i < 4; i++) { digitalWrite(6, i & 1); digitalWrite(7, i >> 1); delay(1); Serial.print(F("comparator ")); Serial.print(i & 1); Serial.print(i >> 1); Serial.print(' '); Serial.println(ACSR >> ACO & 1); }
  Serial.println(F("end"));
}
unsigned long next = 2000;
void loop() { if (millis() >= next) { Serial.print(F("tick ")); Serial.println(next); next += 5000; } }
