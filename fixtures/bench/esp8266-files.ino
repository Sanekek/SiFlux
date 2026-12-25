// NodeMCU bench fixture. Disconnect external wiring before use.
// Pads the program to about 800 KB, checks the padding, and writes and reads a file. The LED blinks at 1 Hz.
#include <ESP8266WiFi.h>
#include <LittleFS.h>

struct Padding {
  uint32_t words[128 * 1024];
  static constexpr uint32_t next(uint32_t x) { return x * 1664525 + 1013904223; }
  constexpr Padding() : words() {
    uint32_t x = 1;
    for (uint32_t &word : words) word = x = next(x);
  }
};
constexpr Padding padding PROGMEM;
String report;

void setup() {
  pinMode(D4, OUTPUT);
  Serial.begin(115200);
  WiFi.persistent(false);
  WiFi.mode(WIFI_OFF);
  bool pad = true;
  uint32_t x = 1;
  for (const uint32_t &word : padding.words) pad &= pgm_read_dword(&word) == (x = Padding::next(x));
  bool file = LittleFS.format() && LittleFS.begin();
  File f = LittleFS.open("/µ.txt", "w");
  f.print("kept");
  f.close();
  f = LittleFS.open("/µ.txt", "r");
  file = file && f.readString() == "kept";
  report = String("SiFlux ESP8266 files v1, padding ") + (pad ? "ok" : "bad") + ", file " + (file ? "ok" : "bad") +
           ", program " + ESP.getSketchSize() + ", " + ESP.getResetReason();
}

void loop() {
  Serial.println(report);
  digitalWrite(D4, LOW);
  delay(500);
  digitalWrite(D4, HIGH);
  delay(500);
}
