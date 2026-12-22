#include "motor.h"

int Motor::count;

void Motor::set(int value) {
  if (value > 10)
    value = 10;
  speed = value;
}
