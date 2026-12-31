/* RP2350 (Raspberry Pi Pico 2). The starter has the first 128 kB of the flash. The RAM below
   0x20021000 is for the firmware that it checks and runs. build.rs copies this file to memory.x. */
MEMORY {
    FLASH : ORIGIN = 0x10000000, LENGTH = 128K
    RAM   : ORIGIN = 0x20021000, LENGTH = 520K - 0x21000
}

/* The boot ROM looks for the image definition block in the first 4 kB of the flash. */
SECTIONS {
    .start_block : ALIGN(4)
    {
        KEEP(*(.start_block));
    } > FLASH
} INSERT AFTER .vector_table;

/* .text starts after the block, at a multiple of 8. */
_stext = (ADDR(.start_block) + SIZEOF(.start_block) + 7) & ~7;
