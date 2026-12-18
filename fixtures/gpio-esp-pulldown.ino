// Active-high button on ESP32: the internal pull-down holds GPIO5 LOW when open.
void setup() {
  pinMode(5, INPUT_PULLDOWN);
  pinMode(13, OUTPUT);
}

void loop() {
  bool pressed = digitalRead(5) == HIGH;
  digitalWrite(13, pressed ? HIGH : LOW);
}
