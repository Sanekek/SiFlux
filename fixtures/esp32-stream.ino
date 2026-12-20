// UART-only display load. Send G at 115200 baud for 9,216 x 120 bytes.
void setup() {
  Serial.begin(115200);
}

void loop() {
  if (Serial.read() != 'G') {
    delay(1);
    return;
  }
  for (unsigned i = 0; i < 9216; ++i) {
    char line[121];
    snprintf(line, sizeof(line), "SF %04u %0110u\r\n", i, i);
    Serial.print(line);
  }
}
