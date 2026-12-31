# Connection guide: Raspberry Pi 3 or 4, C790 and Raspberry Pi Pico

This guide shows each wire between a Raspberry Pi, the C790 capture board and a Raspberry Pi Pico.

- The C790 gives the picture and the sound of the HDMI source to the Raspberry Pi.
- The Pico is the keyboard and the mouse of the HDMI source. A Pico and a Pico 2 have the same wires.
- An Arduino Micro can replace the Pico. [Its wires](#arduino-micro-instead-of-the-pico) are different, because it uses 5 V.

The drawings show a Raspberry Pi 3B. The 40 pins of a Raspberry Pi 4 and Zero 2 W are the same, but the ports are in other places.
For other adapters and boards, see [HARDWARE.md](HARDWARE.md#boards-without-a-usb-device-port-an-external-keyboardmouse-adapter-d72).

![Normal setup: HDMI from the source to the C790, seven wires to the Raspberry Pi, and USB from the Pico to the source](images/wiring/system-normal.svg)

## The seven wires

| Wire | Raspberry Pi | Goes to | Signal |
|---|---|---|---|
| **A** | pin 38 (GPIO20) | C790 **SD** | sound data |
| **B** | pin 12 (GPIO18) | C790 **SCK** | sound bit clock |
| **C** | pin 35 (GPIO19) | C790 **WFS** | sound left/right clock |
| **D** | pin 39 (GND) | C790 **GND** | ground |
| **E** | pin 6 (GND) | Pico pin 3 (GND) | ground |
| **F** | pin 8 (GPIO14, TXD) | Pico pin 2 (GP1) | keys and mouse |
| **G** | pin 10 (GPIO15, RXD) | Pico pin 1 (GP0) | answer of the Pico |

Other names on some boards: SCK is also BCK, WFS is also LRCK, and SD is also DATA. Each GND pin of the Raspberry Pi is correct for D and E.

The wires go directly to the header of the Raspberry Pi. You need no extension board and no breadboard.

**Never connect these pins:**
- **Raspberry Pi pins 2 and 4 (5V).**
- **Pico pins 39 and 40 (5 V).** The USB cable supplies power to the Pico.
- **C790 OSCK.** TapKVM does not use it.

## Raspberry Pi pins

The drawing shows where each of the seven wires goes.

![Front of a Raspberry Pi 3B with the number and the name of each pin](images/wiring/pi-3b-pins.svg)

If you use an extension board on a breadboard, use the names on that board. The order of its pins can be different.

## Raspberry Pi Pico or Pico 2

A Pico and a Pico 2 use 3.3 V, the same as the Raspberry Pi. Thus wires E, F and G need no other parts.

![Pi pin 10 goes to Pico pin 1, Pi pin 8 goes to Pico pin 2, and Pi pin 6 goes to Pico pin 3](images/wiring/pico-serial.svg)

The drawing shows the front of the Pico, with the USB socket at the top. Pin 1 is at the top left. Pin 40, at the top right, has 5 V.

Install the firmware before you connect the wires. You do this one time. After that, [TapKVM updates the Pico over wires F and G](../firmware/README.md#update-from-tapkvm):

1. Download the UF2 file for your board from the [releases](https://github.com/jahkd/TapKVM/releases). The name of the server release starts with `server-v`.

   | Board | File |
   |---|---|
   | Pico, Pico W | ends with `-pico.uf2` |
   | Pico 2, Pico 2 W | ends with `-pico2.uf2` |

2. Hold the **BOOTSEL** button and connect the Pico to a computer. A USB drive shows.
3. Copy the UF2 file to that drive. The Pico starts again by itself, and the drive goes away.
4. Disconnect the USB cable of the Pico from the computer.

If the drive stays, the file is for the other board. For more about the firmware, see [firmware/README.md](../firmware/README.md).

## C790 sound connector

![Front of the C790 with its sound connector: GND, OSCK, WFS, SD and SCK](images/wiring/c790-sound-pins.svg)

- The connector is a GH1.25 type with 5 contacts. Contact 1 is SCK and contact 5 is GND.
- To use the supplied cable with a breadboard, cut off one plug. Solder a pin to each wire.
- The colours of the cable have no fixed meaning. Use the beep mode of a multimeter to find each wire.
- Keep the sound wires short, if possible less than 15 cm.
- Compare the names on your board with the drawing, because revisions are different.

## Schematic

![Schematic with all signals between the C790, the Raspberry Pi, the Pico and the HDMI source](images/wiring/schematic.svg)

## Connect and set up

1. Install the firmware on the Pico.
2. On the Raspberry Pi, run `sudo /usr/share/tapkvm/setup-pi.sh --serial-adapter` one time. This turns off Bluetooth and the serial console.
3. Switch off the Raspberry Pi and disconnect its power supply.
4. Connect wires E, F and G.
5. Connect wires A, B, C and D.
6. Use the multimeter. Make sure that no 5V pin has a connection to GND or to the seven wires.
7. Connect the flat cable between the CSI connector of the C790 and the CAMERA port.
8. Connect the USB cable of the Pico to the HDMI source.
9. Switch on the Raspberry Pi.
10. Set the adapter:
    ```bash
    sudo tapkvm-server admin config set kvm.adapter=bridge kvm.serial_port=/dev/serial0 kvm.mouse_mode=relative kvm.enabled=1 --now
    ```

**Test the adapter** in *Settings → Remote control* then finds the Pico. On the command line, the same test is `sudo tapkvm-server admin kvm test`.
The LED of a Pico and a Pico 2 is on while the source recognises the keyboard and the mouse. On a Pico W and a Pico 2 W, it stays off.

| Result of the test | Cause |
|---|---|
| The Pico answers | Correct. |
| "No answer" | Wires F and G are in each other's place, or a wire is missing. Or the Pico has no power or no firmware. |
| The two signal wires touch each other | Wires F and G have contact, or both are on one pin. |
| The adapter answered before and is silent now | A wire came off, or the source has no power on its USB port. |

## Loop test

In this test, the Raspberry Pi is its own HDMI source. You need no second machine to test the picture, the keyboard and the mouse.

![Loop test: the HDMI output of the Raspberry Pi goes to the C790, and the USB cable of the Pico goes to the Raspberry Pi](images/wiring/system-loop-test.svg)

1. Connect the HDMI output of the Raspberry Pi to the HDMI input of the C790.
2. Connect the USB cable of the Pico to a USB port of the Raspberry Pi.
3. Make sure that the Raspberry Pi sees the Pico: `lsusb` shows the ID `1209:0001`.
4. Make sure that the picture arrives: `sudo tapkvm-server admin status` shows "input locked".
5. Open the **Live preview** in the admin page. It shows the text screen of the Raspberry Pi.
6. Take control and type a letter. The letter comes on that screen.

**Do not type a password or a command that you do not want to run.** The keys go to the Raspberry Pi itself.

| Result | Cause |
|---|---|
| No picture | The HDMI cable or the flat cable is loose, or the flat cable is in the DISPLAY port. |
| A picture, but no letters | Wire F is on the wrong pin, wire E is missing, or the Pico does not have the firmware. |
| Letters, but no sound | The text screen makes no sound. Use a source with sound, then check wires A to D. |

After the loop test, move two cables. The seven wires stay as they are.
1. Connect the HDMI output of the source to the HDMI input of the C790.
2. Connect the USB cable of the Pico to a USB port of the source.

## Arduino Micro instead of the Pico

The Micro uses 5 V, and the pins of the Raspberry Pi take only 3.3 V. Wires A, B, C and D stay the same. The Micro does not use wire G. It has these wires:

| Wire | Raspberry Pi | Micro | Signal |
|---|---|---|---|
| **E** | pin 6 (GND) | **GND** | ground |
| **F** | pin 8 (GPIO14, TXD) | **RX** | keys and mouse |

**Never connect these pins:**
- **Micro TX directly to the Raspberry Pi.** It sends 5 V. Option 2 below shows the safe connection.
- **Micro 5V and VIN to the Raspberry Pi.** The USB cable supplies power to the Micro.

Put the sketch `firmware/arduino/tapkvm_hid_bridge` on the Micro before you connect the wires. Then do the steps in [Connect and set up](#connect-and-set-up).

The serial port is `/dev/serial0`. Do not select `/dev/ttyACM0` or the name with "Arduino". That is the USB port of the Micro, and the sketch does not read keys from it. The admin page gives this port a mark.

### Arduino Micro pins

![Front of an Arduino Micro. RX and GND are on the right side when the USB socket is up](images/wiring/arduino-micro-pins.svg)

The pin order is from the [pinout of the manufacturer](https://docs.arduino.cc/resources/pinouts/A000053-full-pinout.pdf). On a breadboard, put the Micro across the gap in the middle. If you do not, its left and right pins connect to each other.

### One-way or two-way connection of the Micro

Wires E and F are necessary in both options.

| | Option 1: one-way | Option 2: two-way |
|---|---|---|
| Wires | E and F | E, F and the answer wire |
| Parts | none | a logic level converter, or two resistors |
| Keys and mouse | yes | yes |
| **Test the adapter** | shows a note: "No answer" | finds the Micro |
| TapKVM knows that the Micro stopped | no | yes, when you test it |

#### Option 1: one-way

![Pi pin 8 goes to Micro RX and Pi pin 6 goes to Micro GND. Micro TX has no wire](images/wiring/micro-serial-one-way.svg)

#### Option 2: two-way

**With a logic level converter (recommended).** Use a small board with the sides **LV** (3.3 V) and **HV** (5 V).

![Micro TX goes to HV1 of the converter, and LV1 goes to Pi pin 10. LV gets 3.3 V from Pi pin 1, and HV gets 5 V from the Micro](images/wiring/micro-level-converter.svg)

| Converter | Goes to |
|---|---|
| **LV** | Raspberry Pi pin 1 (3.3 V) |
| **HV** | Micro **5V** |
| **GND** (both sides) | Raspberry Pi pin 6 and Micro **GND** |
| **HV1** | Micro **TX** |
| **LV1** | Raspberry Pi pin 10 (GPIO15, RXD) |

Wire F stays direct. This is the only case where you use the 5V pin of the Micro. It goes to HV and to nothing else.
Before you connect pin 10, measure the voltage between LV1 and GND. It must be about 3.3 V.

**With two resistors.** This does the same work without a converter.

![Micro TX goes through 1 kilo-ohm to an empty row. That row goes to Pi pin 10, and through 2 kilo-ohm to GND](images/wiring/micro-serial-two-way.svg)

1. Put the sketch `firmware/arduino/tapkvm_hid_bridge` on the Micro. Without it, TX has no voltage.
2. Switch off the Raspberry Pi. Disconnect its power supply and the USB cable of the Micro.
3. Connect a 1 kΩ resistor between TX of the Micro and an empty breadboard row.
4. Connect a 2 kΩ resistor between that row and GND.
5. Connect the USB cable of the Micro to a computer. Do not connect pin 10 yet.
6. Measure the voltage between the row and GND. It must be about 3.3 V.
7. Disconnect the USB cable. Connect the row to pin 10 (GPIO15, RXD) of the Raspberry Pi.

| Voltage at the row | Cause |
|---|---|
| about 3.3 V | Correct. |
| about 5 V | The 2 kΩ resistor has no connection. Do not connect the Raspberry Pi. |
| about 1.7 V | The two resistors are in each other's place. |
| 0 V | The 1 kΩ resistor is on the wrong pin, the Micro has no power, or it does not have the sketch. |

These values are calculated, thus always measure first. Two equal resistors between 1 kΩ and 10 kΩ are also good. They give 2.5 V.

With option 1, `tapkvm-server admin kvm test` shows `ready: yes` and a note with "No answer". This is correct, because the Micro has no wire for its answer. Thus only a key that arrives shows that wires E and F are good.

### Schematic with the Micro

![Schematic with all signals between the C790, the Raspberry Pi, the Arduino Micro and the HDMI source](images/wiring/micro-schematic.svg)
