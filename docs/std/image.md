# std.image

PNG images as 8-bit pixels, with the operations a first vision pipeline needs:
decode, encode, resize, crop, flips, greyscale and tensors.

```kestrel
import std.image

let picture := image.readPng("logo.png")?
print(picture.text())                  // Image(640 x 480, RGB)
print(picture.pixel(0, 0))             // [255, 0, 0]

let grey := picture.grayscale()
image.writePng(grey, "logo-grey.png")?
```

A pixel holds one byte per channel, from 0 to 255. The pixels are stored row by
row from the top left, with the channels of one pixel next to each other. An
image has 1 channel (grey), 3 (RGB) or 4 (RGBA).

## Reading and writing

### `readPng(path : String) : Image or Error with Effects`

The image the file holds.

| Argument | Meaning |
|---|---|
| `path : String` | The PNG file to read. |

```kestrel
match image.readPng("photo.png") {
    picture => print(picture.text()),
    RuntimeError.Io(message) => print(message),
    RuntimeError.Parse(message) => print(message),
    _ => print("other error"),
}
```

A missing or unreadable file is `RuntimeError.Io`. A file the codec refuses is
`RuntimeError.Parse`, and the message names what was found.

### `parsePng(bytes : Bytes) : Image or Error`

The image the bytes describe, without touching the file system.

| Argument | Meaning |
|---|---|
| `bytes : Bytes` | The complete contents of a PNG file. |

```kestrel
let data := fs.readBytes("photo.png")?
let picture := image.parsePng(data)?
```

### `writePng(image : Image, path : String) : void or Error with Effects`

Writes the image as a PNG, replacing any file already there.

| Argument | Meaning |
|---|---|
| `image : Image` | The image to write. |
| `path : String` | The file to create. |

```kestrel
image.writePng(picture.resize(320, 240)?, "small.png")?
```

### `encodePng(image : Image) : Bytes or Error`

The PNG bytes of the image, for a caller that stores them itself.

| Argument | Meaning |
|---|---|
| `image : Image` | The image to encode. |

```kestrel
let png := image.encodePng(picture)?
print(png.length())
```

The encoder writes 8-bit grey, RGB or RGBA with filter None, so the output is
larger than a photo editor's file but every PNG reader accepts it.

### What the codec reads

The decoder reads 8-bit PNGs with colour type 0 (grey), 2 (RGB), 3 (palette,
with `PLTE` and `tRNS`) and 6 (RGBA). It checks the CRC-32 of every chunk and
the Adler-32 of the compressed stream.

Every refusal is an error that names what it found:

| What the file holds | The message |
|---|---|
| Interlaced (Adam7) | `png: an interlaced image (Adam7) is not supported` |
| A bit depth other than 8, such as 16 | `png: a bit depth of 16 is not supported` |
| Colour type 4 (grey and alpha), or any type other than 0, 2, 3 and 6 | `png: colour type 4 is not supported` |
| A chunk whose CRC-32 does not match | `png: chunk IDAT has a bad CRC-32` |
| A file that ends inside a chunk | `png: the file ends in the middle of a chunk` |
| A compressed stream that is short or long | `png: the image data is shorter than the header says` |
| A `tRNS` chunk on grey, RGB or RGBA | `png: a tRNS chunk on a grey, RGB or RGBA image is not supported` |
| A palette index past the palette | `png: a palette index is outside the palette` |
| Data after `IEND` | `png: the file has data after the IEND chunk` |

## The Image type

### `Image.of(width : Int, height : Int, channels : Int, data : Bytes) : Image or Error`

An image from a pixel buffer. The buffer holds `width * height * channels`
bytes. The channel count is 1, 3 or 4, and both sizes are positive.

| Argument | Meaning |
|---|---|
| `width : Int` | The image width in pixels. |
| `height : Int` | The image height in pixels. |
| `channels : Int` | 1 for grey, 3 for RGB, 4 for RGBA. |
| `data : Bytes` | One byte per channel, row by row. |

```kestrel
let white := Image.of(2, 2, 3, Bytes([255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255])?)?
print(white.text())    // Image(2 x 2, RGB)
```

`Image(...)` itself is private: `readPng`, `parsePng` and `Image.of` are the
three ways an image comes into being.

| Method | Returns | Meaning |
|---|---|---|
| `width()` | `Int` | The width in pixels. |
| `height()` | `Int` | The height in pixels. |
| `channels()` | `Int` | 1, 3 or 4. |
| `bytes()` | `Bytes` | The pixel buffer itself, row-major. |
| `pixel(x, y)` | `List[Int]` | One value per channel, 0 to 255. |
| `text()` | `String` | `Image(640 x 480, RGB)`. |

An index outside the image stops the program with the call's location, as an
`Array` index does.

## Tensors

### `toTensor() : DynTensor[double]`

The pixels as a tensor of shape `(height, width, channels)` with values from
0.0 to 1.0. A grey image ends in one channel, so its shape is `(H, W, 1)`.

```kestrel
let tensor := picture.toTensor()
print(tensor.shape())     // [480, 640, 3]
print(tensor.toArray())   // [1.0, 0.0, 0.0, ...]
```

### `Image.fromTensor(t : DynTensor[double]) : Image or Error`

The image a tensor describes, scaling 0.0 to 0.0 and 1.0 to 255. The tensor has
rank 3, and its last axis is 1, 3 or 4.

| Argument | Meaning |
|---|---|
| `t : DynTensor[double]` | Pixel values from 0.0 to 1.0. |

```kestrel
let back := Image.fromTensor(tensor)?
print(back.text())        // Image(640 x 480, RGB)
```

A value outside 0.0 to 1.0 is an error instead of a clipped byte, so a model
that divides by the wrong number fails where the mistake is.

## Operations

### `grayscale() : Image`

The luminance of each pixel, as a one-channel image. The weights are Rec. 601:
0.299 red, 0.587 green, 0.114 blue. An alpha channel is dropped.

```kestrel
print(picture.grayscale().text())   // Image(640 x 480, Grey)
```

### `resize(width : Int, height : Int) : Image or Error`

Bilinear resampling to the given size.

| Argument | Meaning |
|---|---|
| `width : Int` | The new width, positive. |
| `height : Int` | The new height, positive. |

```kestrel
let small := picture.resize(320, 240)?
print(small.text())       // Image(320 x 240, RGB)
```

A destination pixel samples at its own centre. The edges clamp, so enlarging
repeats the border while the corners stay exact, and shrinking averages what
falls between the source pixels. A zero or negative size is an error.

### `crop(x : Int, y : Int, width : Int, height : Int) : Image or Error`

The rectangle with its top-left corner at `x`, `y`.

| Argument | Meaning |
|---|---|
| `x : Int` | The left edge in the source image. |
| `y : Int` | The top edge in the source image. |
| `width : Int` | The width of the rectangle, positive. |
| `height : Int` | The height of the rectangle, positive. |

```kestrel
let face := picture.crop(120, 80, 200, 200)?
print(face.text())        // Image(200 x 200, RGB)
```

A rectangle that leaves the image, or a size that is not positive, is an error
naming the request and the image size.

### `flipHorizontal() : Image`

The image with its columns reversed.

### `flipVertical() : Image`

The image with its rows reversed.

```kestrel
let mirror := picture.flipHorizontal()
let upsideDown := picture.flipVertical()
```

## Notes

- The codec is a C11 decoder and encoder inside the compiler; the module above
  it is Kestrel. A program needs no library, no image package and no network.
- `readPng` and `writePng` are the only functions here with `Effects`. Every
  other operation works on the pixels in memory.
- Images are immutable. Each operation returns a new image and leaves its input
  alone.
