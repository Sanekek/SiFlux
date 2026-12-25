// Mega 2560 bench fixture. Disconnect external wiring before use.
// Fills 247 KB of flash, checks it, and echoes lines at 115200 baud. D13 gives two short flashes, then a pause.
#include <avr/pgmspace.h>

// Behind the program, so that its own tables stay in the first 64 KB.
asm(".pushsection .fini1,\"ax\",@progbits\n"
    ".global padding\n"
    "padding:\n"
    ".set word, 1\n"
    ".rept 123500\n"
    ".set word, (word * 25173 + 13849) & 0xffff\n"
    ".word word\n"
    ".endr\n"
    ".popsection\n");
extern const uint16_t padding[];

bool check() {
  uint32_t at = pgm_get_far_address(padding);
  uint16_t seed = 1;
  for (uint32_t i = 0; i < 123500; i++, at += 2) {
    seed = seed * 25173u + 13849u;
    if (pgm_read_word_far(at) != seed) return false;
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
    Serial.println(good ? "SiFlux Mega full v1, flash ok" : "SiFlux Mega full v1, flash bad");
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
