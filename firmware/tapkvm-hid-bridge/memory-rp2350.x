/* RP2350 (Raspberry Pi Pico 2): 4 MB flash, 520 kB RAM. build.rs copies this file to memory.x.
   The last flash sector (4 kB) stays free: the block for erratum RP2350-E10 in the UF2 file
   goes there (xtask/src/uf2.rs). */
MEMORY {
    FLASH : ORIGIN = 0x10000000, LENGTH = 4096K - 4K
    RAM   : ORIGIN = 0x20000000, LENGTH = 520K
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
