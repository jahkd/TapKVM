// A pretend ATmega32U4 board for the tests on a PC.
#pragma once
#include <cstdint>
#include <cstring>
#include <deque>
#include <vector>
#define PROGMEM
#define _USING_HID
#define LED_BUILTIN 13
#define OUTPUT 1
#define HIGH 1
#define LOW 0
inline unsigned long now_ms = 0;
inline unsigned long millis() { return now_ms; }
inline void pinMode(int, int) {}
inline void digitalWrite(int, int) {}
struct Port {
  std::deque<uint8_t> in;
  std::vector<uint8_t> out;
  void begin(unsigned long) {}
  int available() { return (int)in.size(); }
  int read() { int b = in.front(); in.pop_front(); return b; }
  void write(const uint8_t *p, size_t n) { out.insert(out.end(), p, p + n); }
};
inline Port Serial1;
struct Usb { bool on = true; bool configured() { return on; } };
inline Usb USBDevice;
struct HIDSubDescriptor { HIDSubDescriptor(const void *, uint16_t) {} };
struct Hid {
  std::vector<std::vector<uint8_t>> sent;  // number of the report, then its data
  void AppendDescriptor(HIDSubDescriptor *) {}
  void SendReport(uint8_t id, const void *p, int n) {
    std::vector<uint8_t> r{id};
    r.insert(r.end(), (const uint8_t *)p, (const uint8_t *)p + n);
    sent.push_back(r);
  }
};
inline Hid &HID() { static Hid h; return h; }
