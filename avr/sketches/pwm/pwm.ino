// Every PWM pin at its own duty, then a changing one, and tone().
void setup() {
  for (uint8_t pin = 2; pin < 14; pin++) {
    if (digitalPinToTimer(pin) != NOT_ON_TIMER) {
      pinMode(pin, OUTPUT);
      analogWrite(pin, 20 * pin - 30);
    }
  }
  delay(20);
  tone(8, 440, 30);
  delay(50);
}

void loop() {
  static uint8_t duty;
  analogWrite(9, duty += 5);
  delay(3);
}
