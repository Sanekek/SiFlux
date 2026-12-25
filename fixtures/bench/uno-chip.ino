// Uno bench fixture: what the chip computes and how many cycles it takes, to compare with the simulator.
// Only uses D13, Timer1, the ADC with its internal inputs, and serial. Touches no other pin.
#include <EEPROM.h>
#include <avr/pgmspace.h>
#include <util/crc16.h>

volatile uint8_t v8;
volatile int16_t i1 = -12345, i2 = 77, ir;
volatile int32_t l1 = -123456789, l2 = 9876, lr;
volatile float f1 = 3.14159f, f2 = -0.0271828f, fr;
const char text[] PROGMEM = "The quick brown fox";
char buffer[40];
uint16_t idle;

#define COUNT(name, code) { \
    cli(); TIFR1 = 1; TCNT1 = 0; asm volatile("" ::: "memory"); code; asm volatile("" ::: "memory"); \
    uint16_t t = TCNT1; bool over = TIFR1 & 1; TIFR1 = 1; sei(); \
    Serial.print(F("cycles " name " ")); if (over) Serial.print('>'); Serial.println(t - idle); Serial.flush(); }

// Every pair of bytes, once with only the carry flag set and once with only the zero flag. The CRC covers both registers and all flags.
#define PAIRS(name, op) { \
    uint16_t crc = 0xffff; \
    for (uint8_t flags = 1; flags < 3; flags++) { uint8_t a = 0; do { uint8_t b = 0; do { \
      uint8_t x = a, y = b, s, lo, hi; \
      asm volatile("in __tmp_reg__, __SREG__\n push __tmp_reg__\n cli\n out __SREG__, %5\n" op "\n in %2, __SREG__\n" \
        " mov %3, r0\n mov %4, r1\n pop r0\n out __SREG__, r0\n clr r1\n" \
        : "+a"(x), "+a"(y), "=&d"(s), "=&d"(lo), "=&d"(hi) : "d"(flags) : "r0"); \
      crc = _crc16_update(crc, x); crc = _crc16_update(crc, y); crc = _crc16_update(crc, s); \
      if (sizeof(name) > 1 && name[0] == '*') { crc = _crc16_update(crc, lo); crc = _crc16_update(crc, hi); } \
    } while (++b); } while (++a); } \
    Serial.print(F("flags ")); Serial.print(F(name)); Serial.print(' '); Serial.println(crc, HEX); }

void bits(const __FlashStringHelper *name, float f) {
  uint32_t u;
  memcpy(&u, &f, 4);
  Serial.print(F("float "));
  Serial.print(name);
  Serial.print(' ');
  Serial.println(u, HEX);
}

void setup() {
  pinMode(LED_BUILTIN, OUTPUT);
  Serial.begin(115200);
  Serial.println(F("SiFlux Uno chip v1"));
  Serial.flush();
  TCCR1A = 0; TCCR1B = 1; TCCR1C = 0; TIMSK1 = 0;
  cli(); TCNT1 = 0; asm volatile("" ::: "memory"); asm volatile("" ::: "memory"); idle = TCNT1; sei();
  Serial.print(F("idle ")); Serial.println(idle); Serial.flush();

  COUNT("nop", asm volatile("nop"))
  COUNT("digitalWrite", digitalWrite(13, HIGH))
  COUNT("digitalRead", v8 = digitalRead(13))
  COUNT("pinMode", pinMode(13, OUTPUT))
  COUNT("mul16", ir = i1 * i2)
  COUNT("div16", ir = i1 / i2)
  COUNT("mul32", lr = l1 * l2)
  COUNT("div32", lr = l1 / l2)
  COUNT("fadd", fr = f1 + f2)
  COUNT("fmul", fr = f1 * f2)
  COUNT("fdiv", fr = f1 / f2)
  COUNT("sin", fr = sin(f1))
  COUNT("sqrt", fr = sqrt(f1))
  COUNT("pow", fr = pow(f1, f2))
  COUNT("strcpy_P", strcpy_P(buffer, text))
  COUNT("ltoa", ltoa(l1, buffer, 10))
  COUNT("dtostrf", dtostrf(f1, 8, 4, buffer))
  COUNT("eeprom read", v8 = EEPROM.read(5))
  COUNT("micros", lr = micros())
  COUNT("delayMicroseconds(3)", delayMicroseconds(3))
  COUNT("delayMicroseconds(1000)", delayMicroseconds(1000))
  COUNT("shiftOut-like", for (uint8_t i = 0; i < 8; i++) { digitalWrite(13, i & 1); })
  COUNT("spm lpm loop", for (uint8_t i = 0; i < 200; i++) v8 = pgm_read_byte(text + (i & 15)))

  bits(F("add"), f1 + f2); bits(F("mul"), f1 * f2); bits(F("div"), f1 / f2);
  bits(F("sin"), sin(f1)); bits(F("sqrt"), sqrt(f1)); bits(F("pow"), pow(f1, 2.5f)); bits(F("atan2"), atan2(f1, f2));

  PAIRS("add", "add %0,%1") PAIRS("adc", "adc %0,%1") PAIRS("sub", "sub %0,%1") PAIRS("sbc", "sbc %0,%1")
  PAIRS("cp", "cp %0,%1") PAIRS("cpc", "cpc %0,%1") PAIRS("and", "and %0,%1") PAIRS("or", "or %0,%1")
  PAIRS("eor", "eor %0,%1") PAIRS("com", "com %0") PAIRS("neg", "neg %0") PAIRS("inc", "inc %0")
  PAIRS("dec", "dec %0") PAIRS("asr", "asr %0") PAIRS("lsr", "lsr %0") PAIRS("ror", "ror %0")
  PAIRS("swap", "swap %0") PAIRS("*mul", "mul %0,%1") PAIRS("*muls", "muls %0,%1") PAIRS("*mulsu", "mulsu %0,%1")
  PAIRS("*fmul", "fmul %0,%1") PAIRS("*fmuls", "fmuls %0,%1") PAIRS("*fmulsu", "fmulsu %0,%1")
  Serial.flush();

  // With interrupts, as sketches use them. Timer1 counts in steps of 64 cycles here.
  TCCR1B = 3;
  TCNT1 = 0; delay(100); uint16_t t = TCNT1; Serial.print(F("steps delay(100) ")); Serial.println(t); Serial.flush();
  TCNT1 = 0; analogRead(A0); analogRead(A0); analogRead(A0); analogRead(A0); t = TCNT1;
  Serial.print(F("steps analogRead x4 ")); Serial.println(t); Serial.flush();
  TCNT1 = 0; Serial.print(F("0123456789012345678901234567890123456789")); Serial.flush(); t = TCNT1;
  Serial.println(); Serial.print(F("steps serial 40 ")); Serial.println(t); Serial.flush();
  Serial.println(F("done"));
  Serial.flush();
  // The inputs that the chip has inside: 1.1 V and ground, against 5 V.
  ADMUX = 0x4E; delay(20); ADCSRA |= 1 << ADSC; while (ADCSRA & 1 << ADSC) {} ADCSRA |= 1 << ADSC; while (ADCSRA & 1 << ADSC) {}
  Serial.print(F("adc 1.1V ")); Serial.println(ADC);
  ADMUX = 0x4F; delay(20); ADCSRA |= 1 << ADSC; while (ADCSRA & 1 << ADSC) {}
  Serial.print(F("adc GND ")); Serial.println(ADC);
  Serial.println(F("end"));
}
void loop() {}
