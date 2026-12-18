// Two independent active-low buttons on Uno control two LEDs.
void setup() {
  pinMode(2, INPUT_PULLUP);
  pinMode(4, INPUT_PULLUP);
  pinMode(13, OUTPUT);
  pinMode(12, OUTPUT);
}

void loop() {
  digitalWrite(13, digitalRead(2) == LOW ? HIGH : LOW);
  digitalWrite(12, digitalRead(4) == LOW ? HIGH : LOW);
}
