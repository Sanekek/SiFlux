// Text, numbers and clocks over serial, with more output than the buffer holds.
#if defined(__AVR_ATmega32U4__)
#define MONITOR Serial1
#else
#define MONITOR Serial
#endif

void setup() {
  MONITOR.begin(115200);
  MONITOR.println(F("Text in flash that is longer than the sixty-four byte transmit buffer of the core"));
  MONITOR.println(3.14159, 4);
  MONITOR.println(-1234567L);
  MONITOR.println(0xbeef, HEX);
}

void loop() {
  static unsigned count;
  MONITOR.print(count++);
  MONITOR.print(' ');
  MONITOR.println(millis() / 100);
  delay(7);
}
