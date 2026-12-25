// Shows a text and counts seconds on an LCD display with two lines of 16 characters and an I2C adapter.
// It needs no extra library.
#include <Wire.h>

// Some displays have 0x3F.
const byte ADDRESS = 0x27;

// What the outputs of the adapter are connected to. The other four carry the data.
const byte TEXT = 0x01;
const byte ENABLE = 0x04;
const byte LIGHT = 0x08;

// Eight lines of five dots.
const byte HEART[] = {B00000, B01010, B11111, B11111, B01110, B00100, B00000, B00000};

void adapter(byte pins) {
  Wire.beginTransmission(ADDRESS);
  Wire.write(pins | LIGHT);
  Wire.endTransmission();
}

// The display takes four bits when ENABLE goes low.
void half(byte bits, byte kind) {
  adapter(bits | kind);
  adapter(bits | kind | ENABLE);
  adapter(bits | kind);
}

void send(byte value, byte kind) {
  half(value & 0xF0, kind);
  half(value << 4, kind);
}

void command(byte value) {
  send(value, 0);
  delay(2);  // Clearing takes this long.
}

// Columns and lines count from 0.
void place(byte column, byte line) {
  command(0x80 + 0x40 * line + column);
}

void write(const char *text) {
  while (*text) send(*text++, TEXT);
}

void setup() {
  Wire.begin();
  delay(50);  // The display starts too.
  const byte start[] = {0x30, 0x30, 0x30, 0x20};  // Only four data lines are connected.
  for (byte bits : start) {
    half(bits, 0);
    delay(5);
  }
  command(0x28);  // Two lines.
  command(0x0C);  // On, without a cursor.
  command(0x01);  // Clear.
  command(0x06);  // Go right after each character.

  command(0x40);  // The first custom character.
  for (byte dots : HEART) send(dots, TEXT);
  place(4, 0);
  write("HELLO ");
  send(0, TEXT);  // The heart.
}

void loop() {
  static int seconds = 0;
  char text[17];
  snprintf(text, sizeof(text), "%d SEC", seconds++);
  place(4, 1);
  write(text);
  delay(1000);
}
