// UART-only CP2102 diagnostic. No external wiring. Wait for "G" at 115200.
// Each request emits eight numbered records and one intentional duplicate.
void setup() {
  Serial.begin(115200);
}

void loop() {
  static unsigned long capture = 0;
  if (Serial.read() != 'G') {
    delay(1);
    return;
  }
  ++capture;
  for (unsigned i = 0; i < 8; ++i) {
    char line[32];
    snprintf(line, sizeof(line), "SF %08lX %010u\r\n", capture, i);
    Serial.print(line);
    if (i == 3) Serial.print(line);
    delay(100);
  }
}
