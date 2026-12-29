# Pickwright

**Pick the best photos of a shoot, and see what each one needs.** Open a folder, press `P` or `X`, done. Meanwhile every photo is measured: is it sharp, and where? Is it too dark, crooked, noisy, tinted? Each problem comes with the settings that fix it, and with a note on whether it can be fixed at all.

![The grid with scores, and the advice for one photo](docs/grid.png)

Written in Rust, runs on your own computer. No account and no internet. Your files stay as they are until you export or move them yourself.

## What it tells you

![One photo with its problems, the fixes and the settings to try](docs/single.png)

For every photo you get a score, what it can become after editing, and plain sentences such as "Dark overall: half of the photo is below 21 % brightness" with "Exposure +1.10". `F` shows the photo with those fixes applied.

| It finds | How |
|---|---|
| Out of focus, motion blur | Measures the width of the edges in pixels. Smeared in one direction means movement, soft in all directions means focus |
| Focus missed the face | Compares the eyes with the sharpest place in the photo |
| Too dark, too bright, blown, black | Brightness of all pixels, with the place where detail is lost |
| Low contrast, haze | How much of the brightness range is used |
| Noise | Grain in the smooth parts only |
| Colour cast | The tint of what should be grey |
| Crooked | Horizon and upright lines, in tenths of a degree |
| Colour fringes, strong colours | Purple and green seams on hard edges |
| Sensor dust | Dark spots in the same place in unrelated photos |
| Dark or cut-off faces | Each face by itself |
| Low resolution, heavy compression | Size for print, and the JPEG quality |

The score is about technique. It does not know if a smile is real or a moment matters, and it does not see closed eyes. That is your part.

## Picking

- **Groups.** Photos of the same moment are found by themselves, and the best one is marked. `B` keeps it and rejects the rest.
- **Compare** up to nine photos side by side. Zoom and movement go together, so you compare the same eyelash in all of them.
- **Duel.** Two photos, left or right, until one is left.
- **Suggest picks.** Say how many you need. It takes good photos and avoids showing the same moment twice.
- **Crops.** `T` shows the photo as 4:5, 9:16, 1:1 or 16:9, placed around the people in it.
- **The whole shoot.** Which problem costs you the most photos, which ones you can fix together, and what to do differently next time.

![Three photos of one moment side by side](docs/compare.png)

## Getting them out

Copy or move the picks, save smaller JPEGs with the fixes applied, or write stars and settings as XMP for Lightroom. For clients there is a page in one file: they click the photos they like and send you the list, which you paste back in. New JPEGs keep the date, camera and copyright, but not the location. Nothing is ever overwritten.

## Keys

| | |
|---|---|
| `P` `X` `U` | Pick, reject, take the mark away |
| `1` to `5`, `0` | Stars |
| `6` to `9` | Colour label |
| `Space` | 100 % at the eyes, or at the sharpest place |
| `F` `J` `H` `K` `M` | With fixes, clipping, focus, faces, black and white |
| `G` `E` `C` `V` `R` | Grid, single, compare, duel, whole shoot |
| `[` `]` | Previous and next group |
| `Ctrl+Z` | Undo, for every mark |

`?` shows all of them.

## Install

1. Download the file for your system from the [latest release](https://github.com/diellirexhaj/pickwright/releases/latest) and unpack it.
2. Start `pickwright`, or `pickwright <folder>`.

Or, with [Rust](https://rustup.rs):

```
cargo install --git https://github.com/diellirexhaj/pickwright
```

It is made and tried out on Windows 11. The Linux and Mac versions pass the same automatic tests, but nobody has worked with their window yet.

## Files it reads

JPEG, PNG, WebP, TIFF and BMP. RAW files of the usual makers (CR2, CR3, NEF, ARW, DNG, RAF, ORF, RW2 and more) are shown and measured through the full-size JPEG that the camera stores inside them. HEIC and AVIF work on Windows when the codec from the Microsoft Store is installed. A RAW and a JPEG with the same name count as one photo.

## Without a window

`pickwright-check` gives the same measurements to scripts and agents:

```
pickwright-check <folder>            what each photo needs, as text
pickwright-check <folder> --json     everything, as JSON
pickwright-check <folder> --best 20  the best 20 that do not all show the same
pickwright-check <folder> --page choose.html
                                     a page on which a client chooses
```

## Where things are kept

Marks and measurements are in one small database in `%LOCALAPPDATA%\pickwright`, on Linux in `~/.local/share/pickwright`. A photo is recognised by name, size and date, so marks stay when you move a shoot to another disk.

## Limits

- A photo with a blur of more than 4 pixels is reported as too soft, but the number itself is only rough.
- Faces are found when they look towards the camera. Profiles and very small faces are missed.
- A tilt needs a horizon or straight lines. Without them nothing is said.
- Strong evening colours can be reported as a colour cast. That is why the advice says when to keep them.
- RAW files are judged by the JPEG inside, so lost highlights there may still be in the RAW file.

The pictures above show a generated landscape.

## Licence

MIT. Fonts and the face model are listed in [THIRD-PARTY.md](THIRD-PARTY.md).
