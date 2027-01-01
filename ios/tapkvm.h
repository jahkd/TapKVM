// The engine of TapKVM for Swift (ios/src/lib.rs). All texts are UTF-8 and end with 0.
#ifndef TAPKVM_H
#define TAPKVM_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// What the app gives the engine. The engine calls these from its own threads.
typedef struct {
    // Seal (or open) `len` bytes of `data` into `out`. The answer is the length, or -1.
    intptr_t (*seal)(bool open, const uint8_t *data, size_t len, uint8_t *out, size_t room);
    // Show a picture: `w` x `h` pixels, 4 bytes each (red, green, blue, 255). It is valid only during the call.
    void (*picture)(const uint8_t *rgba, size_t w, size_t h);
    // One line for the log of the system.
    void (*log)(const char *line);
    // Open the sound device. The answer is its rate in Hz, or 0. It then gets its sound from tapkvm_sound.
    uint32_t (*sound_open)(void);
    void (*sound_close)(void);
    // A new Opus decoder (48 kHz, two channels), or NULL.
    void *(*opus_new)(void);
    // Decode a packet into at most `room` samples. The answer is how many samples, or -1.
    intptr_t (*opus_decode)(void *decoder, const uint8_t *packet, size_t len, float *out, size_t room);
    void (*opus_free)(void *decoder);
    // Open the video hardware, or NULL.
    void *(*video_open)(void);
    // Decode one access unit and show its picture. 1: it shows. 0: none came yet. -1: the hardware failed.
    int32_t (*video_decode)(void *decoder, const uint8_t *unit, size_t len);
    void (*video_close)(void *decoder);
} TapkvmApp;

// Start the engine, once. `folder`: where the boxes are kept. `model`: the name of the device.
void tapkvm_start(const char *folder, const char *model, const char *device, TapkvmApp app);
// A call of the engine with JSON arguments. Give the answer back with tapkvm_free. NULL: no such call.
char *tapkvm_call(const char *name, const char *arguments);
void tapkvm_free(char *answer);
// Fill `out` with `frames` frames of two channels, for the sound device.
void tapkvm_sound(float *out, size_t frames);
// The sound device is gone: the engine opens the new one.
void tapkvm_sound_lost(void);
#endif
