// Scrolls a text over a row of MAX7219 modules. It needs no library.
const byte CLK = 13, CS = 10, DIN = 11;
const byte MODULES = 4;
const char TEXT[] = "HELLO WORLD";

// Five columns for each letter from A to Z, with the top dot in the lowest bit.
const byte FONT[26][5] = {
  {0x7E, 0x11, 0x11, 0x11, 0x7E}, {0x7F, 0x49, 0x49, 0x49, 0x36}, {0x3E, 0x41, 0x41, 0x41, 0x22},
  {0x7F, 0x41, 0x41, 0x22, 0x1C}, {0x7F, 0x49, 0x49, 0x49, 0x41}, {0x7F, 0x09, 0x09, 0x09, 0x01},
  {0x3E, 0x41, 0x49, 0x49, 0x7A}, {0x7F, 0x08, 0x08, 0x08, 0x7F}, {0x00, 0x41, 0x7F, 0x41, 0x00},
  {0x20, 0x40, 0x41, 0x3F, 0x01}, {0x7F, 0x08, 0x14, 0x22, 0x41}, {0x7F, 0x40, 0x40, 0x40, 0x40},
  {0x7F, 0x02, 0x0C, 0x02, 0x7F}, {0x7F, 0x04, 0x08, 0x10, 0x7F}, {0x3E, 0x41, 0x41, 0x41, 0x3E},
  {0x7F, 0x09, 0x09, 0x09, 0x06}, {0x3E, 0x41, 0x51, 0x21, 0x5E}, {0x7F, 0x09, 0x19, 0x29, 0x46},
  {0x46, 0x49, 0x49, 0x49, 0x31}, {0x01, 0x01, 0x7F, 0x01, 0x01}, {0x3F, 0x40, 0x40, 0x40, 0x3F},
  {0x1F, 0x20, 0x40, 0x20, 0x1F}, {0x3F, 0x40, 0x38, 0x40, 0x3F}, {0x63, 0x14, 0x08, 0x14, 0x63},
  {0x07, 0x08, 0x70, 0x08, 0x07}, {0x61, 0x51, 0x49, 0x45, 0x43},
};
const int WIDTH = (sizeof(TEXT) - 1) * 6;

void send(byte target, byte value) {
  shiftOut(DIN, CLK, MSBFIRST, target);
  shiftOut(DIN, CLK, MSBFIRST, value);
}

// Gives every module the same command.
void sendAll(byte target, byte value) {
  digitalWrite(CS, LOW);
  for (byte i = 0; i < MODULES; i++) send(target, value);
  digitalWrite(CS, HIGH);
}

// The dots of the text at this column.
byte column(int x) {
  if (x < 0 || x >= WIDTH || x % 6 == 5) return 0;
  char letter = TEXT[x / 6];
  return letter >= 'A' && letter <= 'Z' ? FONT[letter - 'A'][x % 6] : 0;
}

// Shows the part of the text that starts at this column.
void draw(int start) {
  for (byte row = 0; row < 8; row++) {
    digitalWrite(CS, LOW);
    // What is sent first ends up in the module on the left.
    for (byte module = 0; module < MODULES; module++) {
      byte dots = 0;
      for (byte x = 0; x < 8; x++) dots = dots << 1 | (column(start + module * 8 + x) >> row & 1);
      send(row + 1, dots);
    }
    digitalWrite(CS, HIGH);
  }
}

void setup() {
  digitalWrite(CS, HIGH);
  pinMode(CLK, OUTPUT);
  pinMode(CS, OUTPUT);
  pinMode(DIN, OUTPUT);
  sendAll(15, 0);  // No display test.
  sendAll(9, 0);   // Dots instead of digits.
  sendAll(11, 7);  // All eight rows.
  sendAll(10, 2);  // Brightness from 0 to 15.
  draw(WIDTH);
  sendAll(12, 1);  // The modules start shut down.
}

void loop() {
  for (int start = -8 * MODULES; start < WIDTH; start++) {
    draw(start);
    delay(40);
  }
}
