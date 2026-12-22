// UART-only bench diagnostic. Same 24-byte records and cadence as esp32-upload.
void setup() {
  Serial.begin(115200);
}

void loop() {
  static unsigned long sequence = 0;
  Serial.printf("SF %08lX %010lu\r\n", sequence++, millis());
  delay(500);
}
