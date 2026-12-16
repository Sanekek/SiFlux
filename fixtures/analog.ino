// Use the live wiper slider during F5 simulation. The virtual buzzer
// activates above three quarters of the ADC range.
void setup() {
  pinMode(7, OUTPUT);
  Serial.begin(9600);
}

void loop() {
  int reading = analogRead(A0);
  digitalWrite(7, reading >= 768 ? HIGH : LOW);
  Serial.println(reading);
  delay(25);
}
