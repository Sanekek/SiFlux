// Uno bench fixture: echo, a change of the baud rate (B115200) and 5000 numbered lines (S).
char line[80];
byte used;
void setup() {
  Serial.begin(9600);
  Serial.println("SiFlux Uno serial v1");
}
void loop() {
  while (Serial.available()) {
    char c = Serial.read();
    if (c != '\n') {
      if (used < sizeof line - 1) line[used++] = c;
      continue;
    }
    line[used] = 0;
    used = 0;
    if (line[0] == 'B') {
      Serial.println("switch");
      Serial.flush();
      Serial.begin(atol(line + 1));
    } else if (line[0] == 'S') {
      for (unsigned n = 0; n < 5000; n++) {
        Serial.print("n:");
        Serial.println(n);
      }
      Serial.println("end");
    } else {
      Serial.print("echo:");
      Serial.println(line);
    }
  }
}
