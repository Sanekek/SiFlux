// Switch on Leonardo: closing D2 to GND turns the LED on D13 on.
void setup() {
  pinMode(2, INPUT_PULLUP);
  pinMode(LED_BUILTIN, OUTPUT);
}

void loop() {
  bool closed = digitalRead(2) == LOW;
  digitalWrite(LED_BUILTIN, closed ? HIGH : LOW);
}
