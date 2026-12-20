// USB UART bench fixture. Terminate each request with LF or CRLF.
void setup() {
  Serial.begin(115200);
  Serial.println("SiFlux ESP32 echo v1");
}

void loop() {
  static char line[255];
  static size_t used = 0;
  static bool overflow = false;
  static unsigned long sequence = 0;
  int byte = Serial.read();
  if (byte < 0) {
    delay(1);
    return;
  }
  if (byte != '\n') {
    if (used < sizeof(line)) {
      line[used++] = static_cast<char>(byte);
    } else {
      overflow = true;
    }
    return;
  }
  if (used && line[used - 1] == '\r') --used;
  if (overflow) {
    Serial.println("ERR too long");
  } else {
    Serial.printf("ESP32 #%lu [%u] ", ++sequence, static_cast<unsigned>(used));
    Serial.write(reinterpret_cast<const uint8_t *>(line), used);
    Serial.println();
  }
  used = 0;
  overflow = false;
}
