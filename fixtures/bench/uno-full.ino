// Uno bench fixture. Disconnect external wiring before use.
// Fills the flash, checks it, and echoes lines at 115200 baud. D13 gives two short flashes, then a pause.
#include <avr/pgmspace.h>
asm(".pushsection .fini1,\"ax\",@progbits\n"
    ".global padding\n"
    "padding:\n"
    ".set word, 1\n"
    ".rept 14227\n"
    ".set word, (word * 25173 + 13849) & 0xffff\n"
    ".word word\n"
    ".endr\n"
    ".popsection\n");
extern const uint16_t padding[];

bool check() {
  uint16_t seed = 1;
  for (uint16_t i = 0; i < 14227; i++) {
    seed = seed * 25173u + 13849u;
    if (pgm_read_word(&padding[i]) != seed) return false;
  }
  return true;
}

String line;
bool good;
unsigned long next;

void setup() {
  pinMode(LED_BUILTIN, OUTPUT);
  Serial.begin(115200);
  good = check();
}

void loop() {
  unsigned long t = millis() % 1500;
  digitalWrite(LED_BUILTIN, t < 100 || (t >= 250 && t < 350));
  if (millis() >= next) {
    next += 1000;
    Serial.println(good ? "SiFlux Uno full v1, flash ok" : "SiFlux Uno full v1, flash bad");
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
