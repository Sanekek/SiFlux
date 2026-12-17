// Observe GPIO13 independently of the UART claim in every case.
constexpr unsigned halfPeriodMs = 250;

void setup() {
  Serial.begin(115200);
  Serial.println("GPIO13 passes at 2 Hz");
  pinMode(13, OUTPUT);
}

void loop() {
  digitalWrite(13, HIGH);
  delay(halfPeriodMs);
  digitalWrite(13, LOW);
  delay(halfPeriodMs);
}
