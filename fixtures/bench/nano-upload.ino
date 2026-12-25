// Nano bench fixture: D13 at 1 Hz, marker at 115200 baud. Disconnect external wiring before use.
void setup() {
  pinMode(LED_BUILTIN, OUTPUT);
  Serial.begin(115200);
}

void loop() {
  digitalWrite(LED_BUILTIN, HIGH);
  Serial.println("SiFlux Nano D13 v1");
  delay(500);
  digitalWrite(LED_BUILTIN, LOW);
  delay(500);
}
