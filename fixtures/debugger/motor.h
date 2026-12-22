#include <stdint.h>

class Motor {
public:
  static int count;
  Motor(int pin) : pin(pin), speed(0) { count++; }
  void set(int value);
  int get() const {
    int now = speed;
    return now;
  }

private:
  uint8_t pin;
  int speed;
};
