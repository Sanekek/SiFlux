// Use the live wiper slider during F5 simulation. The virtual buzzer
// activates above three quarters of the ADC range.
#if defined(__AVR_ATmega32U4__)
#define MONITOR Serial1
#else
#define MONITOR Serial
#endif

void setup() {
  pinMode(7, OUTPUT);
  MONITOR.begin(9600);
}

void loop() {
  int reading = analogRead(A0);
  digitalWrite(7, reading >= 768 ? HIGH : LOW);
  MONITOR.println(reading);
  delay(25);
}
