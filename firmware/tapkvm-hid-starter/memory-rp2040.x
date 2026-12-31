/* RP2040 (Raspberry Pi Pico). The starter has the first 128 kB of the flash. The RAM below
   0x20021000 is for the firmware that it checks and runs. build.rs copies this file to memory.x. */
MEMORY {
    BOOT2 : ORIGIN = 0x10000000, LENGTH = 0x100
    FLASH : ORIGIN = 0x10000100, LENGTH = 128K - 0x100
    RAM   : ORIGIN = 0x20021000, LENGTH = 264K - 0x21000
}

EXTERN(BOOT2_FIRMWARE)

SECTIONS {
    .boot2 ORIGIN(BOOT2) : {
        KEEP(*(.boot2));
    } > BOOT2
} INSERT BEFORE .text;
