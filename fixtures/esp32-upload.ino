// UART-only bench fixture. Keep external wiring disconnected.
void setup() {
  Serial.begin(115200);
}

void loop() {
  Serial.println("SiFlux ESP32 serial v1");
  delay(500);
}
