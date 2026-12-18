// Active-high button on Mega: the external 10 kohm pull-down holds D2 LOW.
void setup() {
  pinMode(2, INPUT);
  pinMode(LED_BUILTIN, OUTPUT);
}

void loop() {
  bool pressed = digitalRead(2) == HIGH;
  digitalWrite(LED_BUILTIN, pressed ? HIGH : LOW);
}
