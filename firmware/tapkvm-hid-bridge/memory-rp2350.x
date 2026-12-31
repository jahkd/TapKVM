/* RP2350 (Raspberry Pi Pico 2). The firmware runs from the RAM: the starter program
   (firmware/tapkvm-hid-starter) copies it from the flash, checks its signature there, and starts it.
   "FLASH" is thus the part of the RAM for the image, after its header of 256 bytes. build.rs copies
   this file to memory.x. */
MEMORY {
    FLASH : ORIGIN = 0x20001000, LENGTH = 128K - 256
    RAM   : ORIGIN = 0x20021000, LENGTH = 520K - 0x21000
}
