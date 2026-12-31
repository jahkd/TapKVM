#include <cstdio>
#include <cstdlib>
#include "../tapkvm_hid_bridge/tapkvm_hid_bridge.ino"

using Bytes = std::vector<uint8_t>;
static int checks = 0;
#define CHECK(c) do { checks++; if (!(c)) { std::printf("FAIL line %d: %s\n", __LINE__, #c); std::exit(1); } } while (0)

static Bytes frame(uint8_t type, Bytes data) {
  Bytes f{HEAD0, HEAD1, type, (uint8_t)data.size()};
  f.insert(f.end(), data.begin(), data.end());
  f.push_back(sumOf(f.data(), (uint8_t)f.size()));
  return f;
}
static std::vector<Bytes> feed(Bytes b) {
  HID().sent.clear();
  Serial1.in.insert(Serial1.in.end(), b.begin(), b.end());
  loop();
  return HID().sent;
}
static std::vector<Bytes> wait(unsigned long ms) {
  now_ms += ms;
  return feed({});
}

int main() {
  const Bytes key{0, 0, 4, 0, 0, 0, 0, 0};
  const std::vector<Bytes> pressed{{1, 0, 0, 4, 0, 0, 0, 0, 0}};
  const std::vector<Bytes> released{{1, 0, 0, 0, 0, 0, 0, 0, 0}, {3, 0, 0, 0, 0}};
  setup();
  // A server before 1.7.1: no signs of life, so a held key stays held, as before.
  CHECK(feed(frame(T_KEYBOARD, key)) == pressed);
  CHECK(wait(60000).empty());
  // A newer server: the key goes up 3 seconds after the last frame, one time.
  CHECK(feed(frame(T_ALIVE, {0})).empty());
  CHECK(feed(frame(T_KEYBOARD, key)) == pressed);
  CHECK(wait(2999).empty());
  CHECK(wait(1) == released);
  CHECK(wait(10000).empty());
  // While it speaks, nothing goes up, also when the clock starts again from 0.
  now_ms = (unsigned long)-1500;
  feed(frame(T_ALIVE, {0}));
  for (int i = 0; i < 5; i++) { CHECK(wait(1000).empty()); feed(frame(T_ALIVE, {0})); }
  // The answer to "are you there", with 3 bytes for the server.
  Serial1.out.clear();
  feed(frame(T_PING, {}));
  CHECK(Serial1.out == frame(T_PONG, {1, 1, 0}));
  // A wrong sum, a wrong length and questions about firmware send nothing to the source.
  Bytes bad = frame(T_KEYBOARD, key);
  bad.back() ^= 1;
  CHECK(feed(bad).empty());
  CHECK(feed(frame(T_KEYBOARD, {4})).empty());
  CHECK(feed(frame(0x20, {1, 2, 3, 4, 5, 6, 7, 8})).empty());
  std::printf("Arduino sketch: %d checks passed\n", checks);
}
