// EEPROM, SPI, an I2C bus without devices, and the analog inputs.
#include <EEPROM.h>
#include <SPI.h>
#include <Wire.h>
#if defined(__AVR_ATmega32U4__)
#define MONITOR Serial1
#else
#define MONITOR Serial
#endif

void setup() {
  MONITOR.begin(57600);
  for (int i = 0; i < 8; i++) EEPROM.update(i, 3 * i + 1);
  for (int i = 0; i < 9; i++) MONITOR.println(EEPROM.read(i));
  SPI.begin();
  SPI.beginTransaction(SPISettings(4000000, MSBFIRST, SPI_MODE0));
  MONITOR.println(SPI.transfer(0x5a));
  Wire.begin();
  Wire.beginTransmission(0x3c);
  MONITOR.println(Wire.endTransmission());
}

void loop() {
  MONITOR.println(analogRead(A0));
  delay(5);
}
