// Nano bench fixture: two short flashes, then a pause. Echoes lines at 9600 baud. Disconnect external wiring before use.
String line;

void setup() {
  pinMode(LED_BUILTIN, OUTPUT);
  Serial.begin(9600);
  Serial.println("SiFlux Nano echo v2");
}

void loop() {
  unsigned long t = millis() % 1500;
  digitalWrite(LED_BUILTIN, t < 100 || (t >= 250 && t < 350));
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
