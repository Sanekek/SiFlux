#!/bin/sh
# Rebuild uno.elf and mega.elf: build.sh <folder with avr-g++>. Paths look like those of a real build.
set -e
source=$(cd "$(dirname "$0")" && pwd)
compiler=$(cd "$1/.." && pwd)
folder=$(mktemp -d)
mkdir -p "$folder/work/blink" "$folder/work/libraries/Motor"
sed 's/motor.h/..\/libraries\/Motor\/motor.h/' "$source/blink.cpp" >"$folder/work/blink/blink.ino"
cp "$source/motor.h" "$source/motor.cpp" "$folder/work/libraries/Motor"
cd "$folder/work/blink"
for board in uno:atmega328p mega:atmega2560; do
  for file in blink.ino ../libraries/Motor/motor.cpp; do
    "$compiler/bin/avr-g++" -mmcu="${board#*:}" -DF_CPU=16000000L -c -x c++ -g -Og -fno-forward-propagate -std=gnu++11 -fno-exceptions \
      -ffunction-sections -fdata-sections -fdebug-prefix-map="$folder=" \
      -fdebug-prefix-map="$compiler=/compiler" "$file" -o "$folder/$(basename "$file").o"
  done
  "$compiler/bin/avr-g++" -mmcu="${board#*:}" -Wl,--gc-sections "$folder"/*.o -o "$source/${board%:*}.elf"
done
rm -r "$folder"
