// Three independent active-low contacts. D2 has an external pull-up.
void setup() {
  Serial.begin(9600);
  pinMode(2, INPUT);
  pinMode(3, INPUT_PULLUP);
  pinMode(8, INPUT_PULLUP);
  pinMode(13, OUTPUT);
  pinMode(12, OUTPUT);
  pinMode(5, OUTPUT);
}

void loop() {
  bool red = digitalRead(2) == LOW;
  bool green = digitalRead(3) == LOW;
  bool blue = digitalRead(8) == LOW;
  // A simultaneous change can land between digitalRead calls. Require
  // two matching scans before updating the LEDs and reporting a state.
  static int candidate = -1;
  int state = red | (green << 1) | (blue << 2);
  if (candidate != state) {
    candidate = state;
    return;
  }
  digitalWrite(13, red);
  digitalWrite(12, green);
  digitalWrite(5, blue);

  static int previous = -1;
  if (state != previous) {
    Serial.print("RGB ");
    Serial.print(red);
    Serial.print(green);
    Serial.println(blue);
    previous = state;
  }
}
