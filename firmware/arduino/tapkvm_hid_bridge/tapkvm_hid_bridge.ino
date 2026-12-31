// TapKVM HID bridge for Arduino boards (DECISIONS.md D72).
//
// The board's USB port plugs into the HDMI source and shows up there as a
// keyboard, an absolute pointer and a relative mouse. TapKVM tells it what to
// press over a serial line (115200 baud, 8N1) on the board's hardware serial
// pins. Wiring and settings: docs/WIRING.md. Wire format:
// crates/tapkvm-hid-proto/src/lib.rs (this file is a second implementation of
// it; the Rust firmware in ../../tapkvm-hid-bridge is the first).
//
// Works only on boards whose main chip has USB itself:
//   * ATmega32U4: Arduino Leonardo, Micro, SparkFun/clone "Pro Micro"
//   * SAMD21:     Arduino Zero (native port), MKR boards, Nano 33 IoT
//   * ESP32-S2 / ESP32-S3 boards (Arduino Nano ESP32, "DevKit" boards with a
//     port marked USB or OTG); in the IDE set Tools → USB Mode → USB-OTG
//     (TinyUSB)
//
// Does NOT work, because the USB socket on these goes to a USB-to-serial
// chip, not to the processor: Arduino Uno, Mega, classic Nano, Nano Every,
// NodeMCU / Wemos D1 (ESP8266), and ESP32 boards without S2/S3 in the name.
//
// STATUS: compiled for and used on an Arduino Micro. Keys and relative mouse
// moves arrive over the serial wire, with one-way wiring. Not tested yet: the
// absolute mouse, two-way wiring (the board's TX to the RX of TapKVM), and
// the other boards above. Unlike the Pico firmware, the three devices share
// one USB interface with report IDs, so a PC's BIOS setup screen may not
// accept this keyboard; operating systems and DVRs do.
//
// SPDX-License-Identifier: MIT

#include <Arduino.h>

// ---------------------------------------------------------------- protocol
static const uint8_t HEAD0 = 0x58, HEAD1 = 0x56;  // "XV"
static const uint8_t T_KEYBOARD = 0x01, T_MOUSE_ABS = 0x02, T_MOUSE_REL = 0x03;
static const uint8_t T_PING = 0x10, T_ALIVE = 0x11, T_PONG = 0x90;
static const uint8_t PROTOCOL_VERSION = 1;
static const uint8_t MAX_DATA = 32;
static const unsigned long BAUD = 115200;

// Report IDs on the single HID interface.
static const uint8_t ID_KEYBOARD = 1, ID_MOUSE_ABS = 2, ID_MOUSE_REL = 3;

// The report descriptors of tapkvm-hid-proto with a report ID (0x85, n) added
// after each "application collection" start.
static const uint8_t REPORT_DESC[] PROGMEM = {
  // Keyboard: modifiers, reserved, 6 keys; 5 LED outputs.
  0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x85, ID_KEYBOARD,
  0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02,
  0x95, 0x01, 0x75, 0x08, 0x81, 0x03, 0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05,
  0x91, 0x02, 0x95, 0x01, 0x75, 0x03, 0x91, 0x03, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65,
  0x05, 0x07, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00, 0xC0,
  // Absolute pointer: 3 buttons, X and Y 0..32767, wheel.
  0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x85, ID_MOUSE_ABS,
  0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03,
  0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x03, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31,
  0x15, 0x00, 0x26, 0xFF, 0x7F, 0x75, 0x10, 0x95, 0x02, 0x81, 0x02, 0x09, 0x38, 0x15, 0x81, 0x25,
  0x7F, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06, 0xC0, 0xC0,
  // Relative mouse: 3 buttons, dx, dy, wheel.
  0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x85, ID_MOUSE_REL,
  0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03,
  0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x03, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31,
  0x09, 0x38, 0x15, 0x81, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x03, 0x81, 0x06, 0xC0, 0xC0,
};

// ------------------------------------------------------------ USB per core
#if defined(ARDUINO_ARCH_ESP32)

// ESP32-S2 / S3 (TinyUSB). Serial pins: change them to suit your board.
#include "USB.h"
#include "USBHID.h"
#ifndef TAPKVM_RX_PIN
#define TAPKVM_RX_PIN 44
#endif
#ifndef TAPKVM_TX_PIN
#define TAPKVM_TX_PIN 43
#endif

static USBHID hid;
class TapKvmHid : public USBHIDDevice {
 public:
  TapKvmHid() {
    static bool added = false;
    if (!added) {
      added = true;
      hid.addDevice(this, sizeof(REPORT_DESC));
    }
  }
  uint16_t _onGetDescriptor(uint8_t *buffer) override {
    memcpy(buffer, REPORT_DESC, sizeof(REPORT_DESC));
    return sizeof(REPORT_DESC);
  }
};
static TapKvmHid device;

static void usbBegin() {
  hid.begin();
  USB.productName("TapKVM HID bridge");
  USB.manufacturerName("TapKVM");
  USB.begin();
  Serial1.begin(BAUD, SERIAL_8N1, TAPKVM_RX_PIN, TAPKVM_TX_PIN);
}
static bool usbConfigured() { return hid.ready(); }
static void usbSend(uint8_t id, const uint8_t *data, uint8_t len) { hid.SendReport(id, data, len); }

#else

// ATmega32U4 and SAMD (the Arduino "PluggableUSB" HID). Serial1 = pins 0 (RX)
// and 1 (TX) on a Leonardo/Micro/Pro Micro; 13/14 on MKR; RX/TX on Nano 33 IoT.
#include <HID.h>
#if !defined(_USING_HID)
#error "This board has no USB device support: see the list at the top of this file."
#endif

static void usbBegin() {
  static HIDSubDescriptor node(REPORT_DESC, sizeof(REPORT_DESC));
  HID().AppendDescriptor(&node);
  Serial1.begin(BAUD);
}
static bool usbConfigured() { return USBDevice.configured(); }
static void usbSend(uint8_t id, const uint8_t *data, uint8_t len) { HID().SendReport(id, data, len); }

#endif

// ------------------------------------------------------------ frame parser
// Same rules as tapkvm_hid_proto::Parser: noise, a wrong sum or an impossible
// length are skipped and the search for the next "XV" goes on.
static uint8_t buf[MAX_DATA + 5];
static uint8_t have = 0;

static uint8_t sumOf(const uint8_t *p, uint8_t n) {
  uint8_t s = 0;
  while (n--) s += *p++;
  return s;
}

static void sendFrame(uint8_t type, const uint8_t *data, uint8_t len) {
  uint8_t out[MAX_DATA + 5];
  out[0] = HEAD0;
  out[1] = HEAD1;
  out[2] = type;
  out[3] = len;
  memcpy(out + 4, data, len);
  out[4 + len] = sumOf(out, 4 + len);
  Serial1.write(out, 5 + len);
}

// A server from 1.7.1 on says each second that it is there (T_ALIVE). After
// LINK_MS without any frame from such a server, all keys and buttons go up:
// nothing stays held down when the wire or the server fails (D246).
static const unsigned long LINK_MS = 3000;
static bool watching = false;  // the server sends T_ALIVE
static unsigned long lastFrame = 0;

static void releaseAll() {
  static const uint8_t none[8] = {0};
  if (!usbConfigured()) return;
  usbSend(ID_KEYBOARD, none, 8);
  usbSend(ID_MOUSE_REL, none, 4);
}

static void checkLink(unsigned long now) {
  if (!watching || now - lastFrame < LINK_MS) return;
  watching = false;
  releaseAll();
}

static void onFrame(uint8_t type, const uint8_t *data, uint8_t len) {
  lastFrame = millis();
  if (type == T_ALIVE) {
    watching = true;
    return;
  }
  if (type == T_PING) {
    // Version, "the source has set up the device", and the lock lights (not read here).
    const uint8_t pong[3] = {PROTOCOL_VERSION, (uint8_t)(usbConfigured() ? 1 : 0), 0};
    sendFrame(T_PONG, pong, 3);
    return;
  }
  // A report of the wrong length is not forwarded: the source would read it
  // as something else.
  if (!usbConfigured()) return;
  if (type == T_KEYBOARD && len == 8) usbSend(ID_KEYBOARD, data, len);
  else if (type == T_MOUSE_ABS && len == 6) usbSend(ID_MOUSE_ABS, data, len);
  else if (type == T_MOUSE_REL && len == 4) usbSend(ID_MOUSE_REL, data, len);
}

static void onByte(uint8_t b) {
  if (have == 0) {
    if (b == HEAD0) buf[have++] = b;
    return;
  }
  if (have == 1) {
    if (b == HEAD1) buf[have++] = b;
    else have = (b == HEAD0) ? 1 : 0;
    return;
  }
  buf[have++] = b;
  if (have == 4 && buf[3] > MAX_DATA) {
    have = 0;
    return;
  }
  if (have < 4) return;
  const uint8_t total = buf[3] + 5;
  if (have < total) return;
  have = 0;
  if (sumOf(buf, total - 1) == buf[total - 1]) onFrame(buf[2], buf + 4, buf[3]);
}

void setup() {
  pinMode(LED_BUILTIN, OUTPUT);
  usbBegin();
}

void loop() {
  // LED on while the source has recognised the keyboard/mouse.
  digitalWrite(LED_BUILTIN, usbConfigured() ? HIGH : LOW);
  while (Serial1.available() > 0) onByte((uint8_t)Serial1.read());
  checkLink(millis());
}
