// Active-low button on Uno: the internal pull-up holds D2 HIGH when open.
void setup() {
  pinMode(2, INPUT_PULLUP);
  pinMode(LED_BUILTIN, OUTPUT);
}

void loop() {
  bool pressed = digitalRead(2) == LOW;
  digitalWrite(LED_BUILTIN, pressed ? HIGH : LOW);
}
