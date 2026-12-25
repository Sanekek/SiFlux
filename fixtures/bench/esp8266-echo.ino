// NodeMCU bench fixture. Disconnect external wiring before use.
// The LED at the antenna gives two short flashes, then pauses. Lines come back at 115200 baud.
String line;
unsigned long next;

void setup() {
  pinMode(D4, OUTPUT);
  Serial.begin(115200);
}

void loop() {
  unsigned long t = millis() % 1500;
  digitalWrite(D4, !(t < 100 || (t >= 250 && t < 350)));  // On when low.
  if (millis() >= next) {
    next += 1000;
    Serial.printf("SiFlux ESP8266 echo v1, flash %u of %u\r\n", ESP.getFlashChipSize(), ESP.getFlashChipRealSize());
  }
  while (Serial.available()) {
    char c = Serial.read();
    if (c == '\n') {
      Serial.println("echo:" + line);
      line = "";
    } else {
      line += c;
    }
  }
}
