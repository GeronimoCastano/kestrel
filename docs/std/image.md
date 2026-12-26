# std.image

PNG, JPEG and WebP pictures as 8-bit pixels, with the operations a first vision
pipeline needs: read, write, resize, crop, flips, greyscale and tensors.

```kestrel
import std.image

let photo := image.read("beach.jpg")?
print(photo.text())                  // Image(4032 x 3024, RGB)
print(photo.pixel(0, 0))             // [203, 224, 241]

let small := photo.resize(400, 300)?
image.writeJpeg(small, "beach-small.jpg")?
```

A pixel holds one byte per channel, from 0 to 255. The pixels are stored row by
row from the top left, with the channels of one pixel next to each other. An
image has 1 channel (grey), 3 (RGB) or 4 (RGBA).

## Reading and writing

### `read(path : String) : Image or Error with Effects`

The image that a PNG, JPEG or WebP file holds. The bytes say which format it is,
so the name of the file plays no part.

| Argument | Meaning |
|---|---|
| `path : String` | The file to read. |

```kestrel
match image.read("photo.jpg") {
    RuntimeError.Io(message) => print(message),
    RuntimeError.Parse(message) => print(message),
    Error(e) => print(e.message()),
    picture => print(picture.text()),
}
```

A missing or unreadable file is `RuntimeError.Io`. A file that is no such image
is `RuntimeError.Parse`, and the message says what is wrong.

A phone stores a photo the way its sensor saw it and notes how it was held. `read`
follows that note, so the picture is upright.

### `parse(bytes : Bytes) : Image or Error`

The image the bytes describe, without touching the file system, for a download
or an upload.

| Argument | Meaning |
|---|---|
| `bytes : Bytes` | The complete contents of a PNG, JPEG or WebP file. |

```kestrel
let data := fs.readBytes("photo.jpg")?
let picture := image.parse(data)?
```

A server that takes a photo from a form and answers with a thumbnail:

```kestrel
import std.http
import std.image

function thumbnail(q : Request) : BytesResponse or Error with Effects {
    if let Some(photo) := q.file("photo") {
        match image.parse(photo.data) {
            Error(e) => return BytesResponse(400, e.message().bytes()),
            picture => {
                let width := picture.width().min(400)
                let height := (picture.height() * width / picture.width()).max(1)
                let small := picture.resize(width, height)?
                return BytesResponse(200, image.encodeJpeg(small)?, "Content-Type: image/jpeg")
            },
        }
    }
    return BytesResponse(400, "Send a photo".bytes())
}

http.serve(8080, thumbnail, maxBytes = 20000000)?
```

### `readPng(path : String) : Image or Error with Effects`

Like `read`, for a program that takes PNG files and no other format.

### `parsePng(bytes : Bytes) : Image or Error`

Like `parse`, for PNG data and no other format.

### `writeJpeg(image : Image, path : String, quality : Int = 85) : void or Error with Effects`

Writes the image as a JPEG, replacing any file already there. Take JPEG for photos: a 12-megapixel
photo needs about 1 MB, and more than 20 MB as a PNG.

| Argument | Meaning |
|---|---|
| `image : Image` | The image to write. |
| `path : String` | The file to create. |
| `quality : Int` | From 1, the smallest file, to 100, the best picture. |

```kestrel
let photo := image.read("holiday.jpg")?
image.writeJpeg(photo.resize(400, 300)?, "thumbnail.jpg", quality = 75)?
```

JPEG has no transparency. A transparent part turns white, as it would look on paper. The colors change
by a few steps, so a picture that you edit again and again is better off as a PNG.

### `encodeJpeg(image : Image, quality : Int = 85) : Bytes or Error`

The JPEG bytes of the image, for a reply of a server or an upload.

| Argument | Meaning |
|---|---|
| `image : Image` | The image to encode. |
| `quality : Int` | From 1 to 100. Any other number is an `Error`. |

### `writeWebp(image : Image, path : String, quality : Int = 80) : void or Error with Effects`

Writes the image as a WebP, replacing any file already there. Browsers show WebP, and a photo needs about
a third less space than a JPEG that looks the same. Transparent parts stay.

| Argument | Meaning |
|---|---|
| `image : Image` | The image to write, with at most 16,383 pixels on a side. |
| `path : String` | The file to create. |
| `quality : Int` | From 1, the smallest file, to 100, the best picture. |

```kestrel
image.writeWebp(photo.resize(400, 300)?, "thumbnail.webp")?
```

### `encodeWebp(image : Image, quality : Int = 80) : Bytes or Error`

The WebP bytes of the image, for a reply of a server with `Content-Type: image/webp`.

| Argument | Meaning |
|---|---|
| `image : Image` | The image to encode. |
| `quality : Int` | From 1 to 100. Any other number is an `Error`. |

WebP needs Google's library, libwebp: `apt install libwebp7` on Debian and Ubuntu, `brew install webp`
on macOS. It loads when a program reads or writes its first WebP file, and other programs do without it. If the
library is elsewhere, put its path in `KESTREL_LIBWEBP`.

### `writePng(image : Image, path : String) : void or Error with Effects`

Writes the image as a PNG, replacing any file already there. A PNG keeps every pixel as it is. Take it
for drawings, screenshots, masks and pictures with transparent parts.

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

PNG and JPEG files come from
[stb_image_write](https://github.com/nothings/stb). An image of more than 536 million bytes of pixels,
or a JPEG with more than 65,535 pixels on a side, is an `Error`.

### What a file may hold

| Format | What is read |
|---|---|
| PNG | Every color type and bit depth, interlaced or not. 16-bit channels keep their upper 8 bits. |
| JPEG | Baseline and progressive, in grey, color and CMYK. |
| WebP | With and without loss, and with transparency. An animation is an `Error`. |

A grey file gives one channel, a file with transparency four, and every other
file three. The data may come from anywhere: [Wuffs](https://github.com/google/wuffs)
reads PNG and JPEG, a library in a language that rules out reads and writes outside a buffer.
Install the updates of libwebp when your server takes WebP files from strangers.

| What is wrong with the file | The message |
|---|---|
| It is something else, such as a GIF | `the data is not a PNG, JPEG or WebP image` |
| It ends too early | `JPEG: the file is cut short` |
| Its contents contradict each other | `PNG: the file is damaged (zlib: bad checksum)` |
| It claims more than 268 million pixels | `PNG: the image has 60000 x 60000 pixels, and 1 to 268 million are supported` |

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

`Image(...)` itself is private. An image comes from a file, from `Image.of` or from
a tensor.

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

The image at another size, with linear resampling.

| Argument | Meaning |
|---|---|
| `width : Int` | The new width, positive. |
| `height : Int` | The new height, positive. |

```kestrel
let small := picture.resize(320, 240)?
print(small.text())       // Image(320 x 240, RGB)
```

A larger image blends the neighbors of each new pixel. A smaller one averages every
pixel that the new one stands for, so a photo at thumbnail size stays smooth. The
color under a transparent pixel does not show in its neighbors. The result matches
`BILINEAR` of Pillow, up to rounding. A zero or negative size is an error.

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

- PNG and JPEG need no library, no image package and no network. The first build with
  `std.image` compiles the decoder, which takes a few seconds, and later builds reuse it.
- The functions that name a file are the only ones here with `Effects`. Every other
  operation works on the pixels in memory.
- Images are immutable. Each operation returns a new image and leaves its input
  alone.
