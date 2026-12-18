// Mega 2560, A15. More light lowers LDR1 resistance and raises A15.
void setup() {
  Serial.begin(9600);
}

void loop() {
  Serial.println(analogRead(A15));
  delay(100);
}
