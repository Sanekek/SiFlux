// Shows which board settings reached an ESP32-S3. Keep external wiring disconnected.
// The last test finds an on-board W5500 with the pins of a LilyGO T-ETH-Elite.
#include <ETH.h>
#include <FFat.h>
#include <SPI.h>
#include <SPIFFS.h>
#include <esp_ota_ops.h>

const int SCK_PIN = 48, MISO_PIN = 47, MOSI_PIN = 21, CS_PIN = 45;

// A program that needs the bigger app space, if there is one.
#ifdef ARDUINO_PARTITION_app3M_fat9M_16MB
const int PADDING = 2000000;
#else
const int PADDING = 16;
#endif
struct Padding {
  uint8_t first, middle[PADDING], last;
};
extern const Padding padding = {7, {}, 9};

// The built-in USB port also reports when Serial goes to the USB-UART chip.
#if ARDUINO_USB_CDC_ON_BOOT
#define report_port Serial
#else
HWCDC report_port;
#endif

String report;

void testPsram() {
  size_t count = ESP.getMaxAllocPsram() / 4;
  uint32_t *data = count ? (uint32_t *)ps_malloc(count * 4) : nullptr;
  size_t bad = 0;
  if (data) {
    for (size_t i = 0; i < count; i++) data[i] = i * 2654435761u;
    for (size_t i = 0; i < count; i++) bad += data[i] != i * 2654435761u;
    free(data);
  }
  report += String(" psram=") + ESP.getPsramSize() + " tested=" + (data ? count * 4 : 0) + " bad=" + bad;
}

void testFiles() {
  bool fat = FFat.begin(true), spiffs = !fat && SPIFFS.begin(true);
  fs::FS &files = fat ? (fs::FS &)FFat : (fs::FS &)SPIFFS;
  bool same = false;
  if (fat || spiffs) {
    String text(esp_random());
    File out = files.open("/test.txt", "w");
    out.print(text);
    out.close();
    File in = files.open("/test.txt");
    same = in.readString() == text;
    in.close();
  }
  report += String(fat ? " fat=" : " spiffs=") + (fat ? FFat.totalBytes() : SPIFFS.totalBytes()) + " same=" + same;
}

void testEthernet() {
  SPI.begin(SCK_PIN, MISO_PIN, MOSI_PIN, -1);
  bool found = ETH.begin(ETH_PHY_W5500, 1, CS_PIN, -1, -1, SPI);
  delay(3000);
  report += String(" w5500=") + found + " link=" + ETH.linkUp();
}

void setup() {
  Serial.begin(115200);
  report_port.begin(115200);
  const esp_partition_t *app = esp_ota_get_running_partition(), *next = esp_ota_get_next_update_partition(NULL);
  const volatile Padding &pad = padding;
  report = String("SETTINGS cdc=") + ARDUINO_USB_CDC_ON_BOOT + " flash=" + ESP.getFlashChipSize()
           + " mode=" + ESP.getFlashChipMode() + " app=" + app->size + " second=" + (next && next != app)
           + " sketch=" + ESP.getSketchSize() + " padding=" + (pad.first + pad.last);
  testPsram();
  testFiles();
  testEthernet();
}

void loop() {
  report_port.println(report + " END");
  Serial.println("Serial goes here");
  delay(500);
}
