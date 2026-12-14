#include "timing.h"

void setup() {
  pinMode(LED_BUILTIN, OUTPUT);
  Serial.begin(9600);
  Serial.println("Blink ready");
}

void loop() {
  digitalWrite(LED_BUILTIN, HIGH);
  delay(HALF_PERIOD_MS);
  digitalWrite(LED_BUILTIN, LOW);
  delay(HALF_PERIOD_MS);
}
