// A web page that switches the LED of an ESP8266 board, over Wi-Fi and with a name on the network.
#include <ESP8266HTTPClient.h>
#include <ESP8266WebServer.h>
#include <ESP8266WiFi.h>
#include <ESP8266mDNS.h>
#include <LittleFS.h>
#include <SPI.h>
#include <Servo.h>
#include <SoftwareSerial.h>
#include <WiFiClientSecure.h>
#include <Wire.h>

const char NETWORK[] = "your network";
const char PASSWORD[] = "your password";

ESP8266WebServer server(80);
Servo servo;
SoftwareSerial port(14, 12);
volatile unsigned presses;

void IRAM_ATTR pressed() { presses = presses + 1; }

void switchLed() {
  digitalWrite(LED_BUILTIN, !digitalRead(LED_BUILTIN));
  server.send(200, "text/plain", String("Presses: ") + presses);
}

int fetch(const String &url) {
  WiFiClientSecure client;
  client.setInsecure();
  HTTPClient http;
  if (!http.begin(client, url)) return -1;
  int status = http.GET();
  http.end();
  return status;
}

void setup() {
  Serial.begin(115200);
  port.begin(9600);
  pinMode(LED_BUILTIN, OUTPUT);
  pinMode(0, INPUT_PULLUP);
  attachInterrupt(digitalPinToInterrupt(0), pressed, FALLING);
  Wire.begin();
  SPI.begin();
  servo.attach(13);
  LittleFS.begin();
  WiFi.mode(WIFI_STA);
  WiFi.begin(NETWORK, PASSWORD);
  while (WiFi.status() != WL_CONNECTED) delay(100);
  MDNS.begin("siflux");
  server.on("/", switchLed);
  server.begin();
  Serial.printf("http://siflux.local %d\n", fetch("https://example.com/"));
}

void loop() {
  MDNS.update();
  server.handleClient();
}
