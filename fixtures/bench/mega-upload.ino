// Mega 2560 bench fixture. Disconnect external wiring before use.
void setup() {
  pinMode(LED_BUILTIN, OUTPUT);
  Serial.begin(115200);
}

void loop() {
  digitalWrite(LED_BUILTIN, HIGH);
  Serial.println("SiFlux Mega 2560 D13 v1");
  delay(250);
  digitalWrite(LED_BUILTIN, LOW);
  delay(250);
}
