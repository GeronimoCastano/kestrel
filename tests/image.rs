//! std.image: reading and writing PNG, JPEG and WebP, and the operations on pixels.
use kestrel::modules::check_source;
use std::process::{Command, Output};

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

fn run(files: &[(&str, &[u8])], source: &str) -> Output {
    let dir = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    for (name, bytes) in files {
        std::fs::write(dir.path().join(name), bytes).unwrap();
    }
    let file = dir.path().join("main.kes");
    std::fs::write(&file, source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg(&file)
        .current_dir(dir.path())
        .output()
        .unwrap()
}

fn stdout(files: &[(&str, &[u8])], source: &str) -> String {
    let output = run(files, source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn good(source: &str) {
    let checked = check_source("image.kes", source);
    assert!(
        checked.checked.is_ok(),
        "{source}\n{:#?}",
        checked.checked.diagnostics
    );
}

// A 2x2 RGB image: red, green, blue, white, written by zlib with a fixed
// Huffman block. The pixel order is row-major.
const KNOWN: &str = "89504e470d0a1a0a0000000d4948445200000002000000020802000000fdd49a730000001249444154789c63f8cfc0c000c20cff8100001fee05fb0bd9688b0000000049454e44ae426082";

// The same shape at 8x8 grey, compressed by zlib into one dynamic Huffman
// block, so the dynamic table path is decoded from bytes another encoder wrote.
const DYNAMIC: &str = "89504e470d0a1a0a0000000d4948445200000008000000080800000000e164e1570000003249444154789c15cab10d003010c2403f14ec3f31210db2d0c19d04017ab9a572365eb18acbfe7e30a1f98deaa69e6865a207e2900976d24791690000000049454e44ae426082";

// 4x1 grey: 0, 64, 128, 255.
const GREY: &str = "89504e470d0a1a0a0000000d4948445200000004000000010800000000dc5750110000000d49444154789c63607068f80f0002c401c038be61910000000049454e44ae426082";

// 2x2 palette indices 0, 1, 2, 3 over red, green, blue, white, with alpha
// 255, 128, 0 for the first three entries.
const PALETTE: &str = "89504e470d0a1a0a0000000d49484452000000020000000208030000004568fd160000000c504c5445ff000000ff000000fffffffffb0060f60000000374524e53ff80007f6d68780000000e49444154789c6360606460620600001100079ea22a120000000049454e44ae426082";

// The same palette indices without a tRNS chunk, so the expansion stays RGB.
const PALETTE_RGB: &str = "89504e470d0a1a0a0000000d49484452000000020000000208030000004568fd160000000c504c5445ff000000ff000000fffffffffb0060f60000000e49444154789c6360606460620600001100079ea22a120000000049454e44ae426082";

// 5x5 RGB with one scanline per filter: None, Sub, Up, Average and Paeth, in
// that order, so a wrong predictor shows up in a later row as well.
const FILTERS: &str = "89504e470d0a1a0a0000000d4948445200000005000000050802000000020db1b20000005b49444154789c015000afff00e7eee7615ef35f30e49b482e15cae701500720ce0b415dfd8c2cd277d0b59b02b224ca70bec9079288ec2ebfc037380393b0ad77364726ca7f41b74daa99040418677da20732922a8ec83aa0c9f43c0b4c252a1050ed5c0000000049454e44ae426082";

// A 24x16 JPEG with 4:2:0 chroma: three squares of red, green and blue over white, black and
// grey. Its Exif data says that the camera was held on its side.
const JPEG: &str = "ffd8ffe000104a46494600010100000100010000ffe100224578696600004d4d002a00000008000101120003000000010006000000000000ffdb0043001b12141714111b1716171e1c1b2028422b28252528513a3d3042605565645f555d5b6a7899816a7190735b5d85b586909ea3abadab6780bcc9baa6c799a8aba4ffdb0043011c1e1e2823284e2b2b4ea46e5d6ea4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4ffc00011080010001803012200021101031101ffc4001f0000010501010101010100000000000000000102030405060708090a0bffc400b5100002010303020403050504040000017d01020300041105122131410613516107227114328191a1082342b1c11552d1f02433627282090a161718191a25262728292a3435363738393a434445464748494a535455565758595a636465666768696a737475767778797a838485868788898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7e8e9eaf1f2f3f4f5f6f7f8f9faffc4001f0100030101010101010101010000000000000102030405060708090a0bffc400b51100020102040403040705040400010277000102031104052131061241510761711322328108144291a1b1c109233352f0156272d10a162434e125f11718191a262728292a35363738393a434445464748494a535455565758595a636465666768696a737475767778797a82838485868788898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae2e3e4e5e6e7e8e9eaf2f3f4f5f6f7f8f9faffda000c03010002110311003f00a357eba0af3bac654afd47897ededd2c5ca2b568af4beb5e44729fffd9";

// 2x1 grey with alpha: 100 opaque, 50 transparent.
const GREY_ALPHA: &str = "89504e470d0a1a0a0000000d49484452000000020000000108040000005e2bb7010000000d4944415478da6348f96fc4000004f60196654068b80000000049454e44ae426082";

// 2x1 RGB at 16 bits per channel: ffff 0000 8000, 0100 0200 0300.
const DEEP: &str = "89504e470d0a1a0a0000000d49484452000000020000000110020000002bd0349e000000154944415478da63f8ff9f81a18181918189819901001b0a0285375a7c4d0000000049454e44ae426082";

// 3x3 grey in the seven passes of Adam7: 0, 20, 40 and so on.
const INTERLACED: &str = "89504e470d0a1a0a0000000d49484452000000030000000308000000010444daf5000000174944415478da636060d060a858c020c2d0c36013900200113f02d15c28c4680000000049454e44ae426082";

const PIXELS: &str = "import std.image\n\
\n\
let picture := image.readPng(\"case.png\")?\n\
print(picture.text())\n\
print(picture.pixel(0, 0))\n\
print(picture.pixel(1, 0))\n\
print(picture.pixel(0, 1))\n\
print(picture.pixel(1, 1))\n";

const REFUSAL: &str = "import std.image\n\
\n\
function message(path : String) : String with Effects =\n\
    match image.readPng(path) {\n\
        picture => \"decoded \" + picture.text(),\n\
        RuntimeError.Parse(text) => text,\n\
        RuntimeError.Io(text) => text,\n\
        _ => \"other error\",\n\
    }\n\
\n\
print(message(\"case.png\"))\n";

#[test]
fn the_module_exposes_the_documented_surface() {
    good(
        "import std.image\n\
         let picture : Image = Image.of(2, 2, 3, Bytes([255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255])?)?\n\
         let width : Int = picture.width()\n\
         let height : Int = picture.height()\n\
         let channels : Int = picture.channels()\n\
         let raw : Bytes = picture.bytes()\n\
         let pixel : List[Int] = picture.pixel(0, 0)\n\
         let tensor : DynTensor[double] = picture.toTensor()\n\
         let fromTensor : Image = Image.fromTensor(tensor)?\n\
         let grey : Image = picture.grayscale()\n\
         let big : Image = picture.resize(4, 4)?\n\
         let cropped : Image = picture.crop(0, 0, 1, 1)?\n\
         let horizontal : Image = picture.flipHorizontal()\n\
         let vertical : Image = picture.flipVertical()\n\
         let label : String = picture.text()\n\
         let png : Bytes = image.encodePng(picture)?\n\
         let parsed : Image = image.parsePng(png)?\n\
         let jpeg : Bytes = image.encodeJpeg(picture)?\n\
         let small : Bytes = image.encodeJpeg(picture, quality = 40)?\n\
         let webp : Bytes = image.encodeWebp(picture, quality = 40)?\n",
    );
}

#[test]
fn a_known_png_decodes_to_exact_pixels() {
    let output = stdout(&[("case.png", &hex(KNOWN))], PIXELS);
    assert_eq!(
        output,
        "Image(2 x 2, RGB)\n[255, 0, 0]\n[0, 255, 0]\n[0, 0, 255]\n[255, 255, 255]\n"
    );
}

#[test]
fn a_png_round_trips_through_the_encoder() {
    let output = stdout(
        &[("case.png", &hex(KNOWN))],
        "import std.image\n\
         let picture := image.readPng(\"case.png\")?\n\
         let again := image.parsePng(image.encodePng(picture)?)?\n\
         print(again.text())\n\
         print(again.pixel(1, 1))\n\
         let grey := image.parsePng(image.encodePng(picture.grayscale())?)?\n\
         print(grey.text())\n\
         print(grey.pixel(0, 0))\n\
         print(grey.pixel(0, 1))\n\
         let rgba := Image.fromTensor(Tensor([1.0, 0.0, 0.0, 0.5, 0.0, 1.0, 0.0, 1.0], shape = (1, 2, 4)))?\n\
         let alpha := image.parsePng(image.encodePng(rgba)?)?\n\
         print(alpha.text())\n\
         print(alpha.pixel(0, 0))\n\
         print(alpha.pixel(1, 0))\n",
    );
    assert_eq!(
        output,
        "Image(2 x 2, RGB)\n[255, 255, 255]\nImage(2 x 2, Grey)\n[76]\n[29]\nImage(2 x 1, RGBA)\n[255, 0, 0, 128]\n[0, 255, 0, 255]\n"
    );
}

#[test]
fn a_png_of_flat_colors_is_small_and_exact() {
    let output = stdout(
        &[],
        "import std.image\n\
         let line := [if x < 150 then 200 else 30 for x in 0..300]\n\
         let picture := Image.of(300, 200, 1, Bytes([v for _y in 0..200 for v in line])?)?\n\
         let png := image.encodePng(picture)?\n\
         print(png.length() < 1000, image.parse(png)?.bytes() == picture.bytes())\n",
    );
    assert_eq!(output, "true true\n");
}

// A blue picture whose right half is transparent. Its colors survive a JPEG within a few steps.
#[test]
fn a_jpeg_keeps_the_colors_and_turns_transparent_parts_white() {
    let output = stdout(
        &[],
        "import std.image\n\
         function near(a : List[Int], b : List[Int]) : Bool = a.zip(b).all(p => (p[0] - p[1]).abs() <= 3)\n\
         let line := [v for x in 0..64 for v in [20, 60, 200, if x < 32 then 255 else 0]]\n\
         let picture := Image.of(64, 48, 4, Bytes([v for _y in 0..48 for v in line])?)?\n\
         image.writeJpeg(picture, \"out.jpg\")?\n\
         let again := image.read(\"out.jpg\")?\n\
         print(again.text(), near(again.pixel(8, 20), [20, 60, 200]), near(again.pixel(56, 20), [255, 255, 255]))\n\
         let grey := image.parse(image.encodeJpeg(picture.grayscale(), quality = 100)?)?\n\
         print(grey.width(), grey.height(), near(grey.pixel(8, 20)[:1], [64]))\n\
         let noise := Image.of(64, 64, 3, Bytes([(i * 7919 + i / 5 * 31) % 256 for i in 0..12288])?)?\n\
         print(image.encodeJpeg(noise, quality = 30)?.length() < image.encodeJpeg(noise, quality = 90)?.length())\n\
         for (quality in [0, 101]) { print(match image.encodeJpeg(noise, quality) { Error(e) => e.message(), _ => \"written\" }) }\n\
         let wide := Image.of(65536, 1, 1, Bytes([0 for _i in 0..65536])?)?\n\
         print(match image.encodeJpeg(wide) { Error(e) => e.message(), _ => \"written\" })\n",
    );
    assert_eq!(
        output,
        "Image(64 x 48, RGB) true true\n64 48 true\ntrue\n\
         std.image: the quality goes from 1 to 100, not 0\n\
         std.image: the quality goes from 1 to 100, not 101\n\
         JPEG: an image of 65536 x 1 pixels is too large to write\n"
    );
}

#[test]
fn palette_images_expand_with_their_transparency() {
    let output = stdout(&[("case.png", &hex(PALETTE))], PIXELS);
    assert_eq!(
        output,
        "Image(2 x 2, RGBA)\n[255, 0, 0, 255]\n[0, 255, 0, 128]\n[0, 0, 255, 0]\n[255, 255, 255, 255]\n"
    );
}

#[test]
fn a_palette_without_transparency_stays_rgb() {
    let output = stdout(&[("case.png", &hex(PALETTE_RGB))], PIXELS);
    assert_eq!(
        output,
        "Image(2 x 2, RGB)\n[255, 0, 0]\n[0, 255, 0]\n[0, 0, 255]\n[255, 255, 255]\n"
    );
}

#[test]
fn greyscale_images_keep_one_channel() {
    let output = stdout(
        &[("case.png", &hex(GREY))],
        "import std.image\n\
         let picture := image.readPng(\"case.png\")?\n\
         print(picture.text())\n\
         print([picture.pixel(x, 0) for x in range(4)])\n\
         print(picture.toTensor().shape())\n\
         print(picture.toTensor().toArray())\n",
    );
    assert_eq!(
        output,
        "Image(4 x 1, Grey)\n[[0], [64], [128], [255]]\n[1, 4, 1]\n[0.0, 0.25098039215686274, 0.5019607843137255, 1.0]\n"
    );
}

#[test]
fn a_dynamic_huffman_block_decodes() {
    let output = stdout(
        &[("case.png", &hex(DYNAMIC))],
        "import std.image\n\
         let picture := image.readPng(\"case.png\")?\n\
         print(picture.text())\n\
         print([picture.pixel(x, 0).at(0) for x in range(8)])\n\
         print([picture.pixel(x, 1).at(0) for x in range(8)])\n\
         print([picture.pixel(x, 7).at(0) for x in range(8)])\n",
    );
    assert_eq!(
        output,
        "Image(8 x 8, Grey)\n[0, 1, 1, 2, 2, 0, 0, 7]\n[0, 0, 255, 1, 7, 1, 2, 0]\n[7, 255, 255, 2, 3, 0, 7, 2]\n"
    );
}

#[test]
fn every_scanline_filter_decodes() {
    let output = stdout(
        &[("case.png", &hex(FILTERS))],
        "import std.image\n\
         let picture := image.readPng(\"case.png\")?\n\
         print(picture.text())\n\
         for (y in range(5)) {\n\
             print([picture.pixel(x, y) for x in range(5)])\n\
         }\n",
    );
    assert_eq!(
        output,
        "Image(5 x 5, RGB)\n\
         [[231, 238, 231], [97, 94, 243], [95, 48, 228], [155, 72, 46], [21, 202, 231]]\n\
         [[80, 7, 32], [30, 18, 97], [123, 15, 237], [167, 225, 100], [119, 150, 255]]\n\
         [[2, 43, 234], [142, 208, 42], [130, 161, 117], [147, 15, 35], [55, 205, 55]]\n\
         [[148, 197, 34], [8, 0, 109], [107, 26, 240], [192, 203, 214], [37, 101, 138]]\n\
         [[172, 44, 159], [170, 7, 209], [60, 68, 126], [51, 5, 30], [238, 249, 90]]\n"
    );
}

#[test]
fn resize_and_grayscale_follow_hand_checked_values() {
    let output = stdout(
        &[("case.png", &hex(KNOWN))],
        "import std.image\n\
         let picture := image.readPng(\"case.png\")?\n\
         let grey := picture.grayscale()\n\
         print(grey.pixel(0, 0))\n\
         print(grey.pixel(1, 0))\n\
         print(grey.pixel(0, 1))\n\
         print(grey.pixel(1, 1))\n\
         let source := Image.fromTensor(Tensor([0.0, 100.0 / 255.0, 200.0 / 255.0, 1.0], shape = (2, 2, 1)))?\n\
         print(source.pixel(0, 0))\n\
         print(source.pixel(1, 0))\n\
         print(source.pixel(0, 1))\n\
         print(source.pixel(1, 1))\n\
         let big := source.resize(4, 4)?\n\
         for (y in range(4)) {\n\
             print([big.pixel(x, y).at(0) for x in range(4)])\n\
         }\n",
    );
    assert_eq!(
        output,
        "[76]\n[150]\n[29]\n[255]\n[0]\n[100]\n[200]\n[255]\n[0, 25, 75, 100]\n[50, 72, 117, 139]\n[150, 167, 200, 216]\n[200, 214, 241, 255]\n"
    );
}

#[test]
fn to_tensor_scales_channels_to_unit_range() {
    let output = stdout(
        &[("case.png", &hex(KNOWN))],
        "import std.image\n\
         let picture := image.readPng(\"case.png\")?\n\
         let tensor := picture.toTensor()\n\
         print(tensor.shape())\n\
         print(tensor.toArray())\n\
         let back := Image.fromTensor(tensor)?\n\
         print(back.pixel(0, 0))\n\
         print(back.pixel(1, 1))\n",
    );
    assert_eq!(
        output,
        "[2, 2, 3]\n[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]\n[255, 0, 0]\n[255, 255, 255]\n"
    );
}

#[test]
fn crop_and_flips_move_pixels() {
    let output = stdout(
        &[("case.png", &hex(KNOWN))],
        "import std.image\n\
         let picture := image.readPng(\"case.png\")?\n\
         let horizontal := picture.flipHorizontal()\n\
         print(horizontal.pixel(0, 0))\n\
         print(horizontal.pixel(1, 0))\n\
         print(horizontal.pixel(0, 1))\n\
         let vertical := picture.flipVertical()\n\
         print(vertical.pixel(0, 0))\n\
         print(vertical.pixel(1, 0))\n\
         print(vertical.pixel(0, 1))\n\
         let column := picture.crop(1, 0, 1, 2)?\n\
         print(column.text())\n\
         print(column.pixel(0, 0))\n\
         print(column.pixel(0, 1))\n",
    );
    assert_eq!(
        output,
        "[0, 255, 0]\n[255, 0, 0]\n[255, 255, 255]\n[0, 0, 255]\n[255, 255, 255]\n[255, 0, 0]\nImage(1 x 2, RGB)\n[0, 255, 0]\n[255, 255, 255]\n"
    );
}

#[test]
fn a_crop_outside_the_image_is_refused() {
    let output = stdout(
        &[("case.png", &hex(KNOWN))],
        "import std.image\n\
         let picture := image.readPng(\"case.png\")?\n\
         let line := match picture.crop(1, 1, 2, 2) {\n\
             cropped => \"decoded \" + cropped.text(),\n\
             RuntimeError.Message(text) => text,\n\
             _ => \"other error\",\n\
         }\n\
         print(line)\n\
         let empty := match picture.resize(0, 4) {\n\
             resized => \"decoded \" + resized.text(),\n\
             RuntimeError.Message(text) => text,\n\
             _ => \"other error\",\n\
         }\n\
         print(empty)\n",
    );
    assert_eq!(
        output,
        "std.image: crop(1, 1, 2, 2) is outside the 2 x 2 image\nstd.image: resize(0, 4) needs a positive size\n"
    );
}

#[test]
fn a_shrunk_image_averages_every_pixel() {
    // Columns of black and white, four to one: a sample of two of them would keep one color.
    let output = stdout(
        &[],
        "import std.image\n\
         let stripes := Image.of(16, 1, 1, Bytes([if i % 4 == 0 then 255 else 0 for i in 0..16])?)?\n\
         let small := stripes.resize(4, 1)?\n\
         print([small.pixel(x, 0).at(0) for x in 0..4])\n\
         let edge := Image.of(2, 1, 4, Bytes([200, 0, 0, 255, 0, 255, 0, 0])?)?\n\
         print(edge.resize(1, 1)?.pixel(0, 0))\n\
         print(edge.resize(3, 1)?.pixel(1, 0))\n",
    );
    let lines = output.lines().collect::<Vec<_>>();
    let shares: Vec<i32> = lines[0]
        .trim_matches(['[', ']'])
        .split(", ")
        .map(|value| value.parse().unwrap())
        .collect();
    assert!(
        shares.iter().all(|value| (40..=90).contains(value)),
        "{output}"
    );
    // Green under the transparent pixel stays out of the red one.
    assert_eq!(&lines[1..], ["[200, 0, 0, 128]"; 2]);
}

#[test]
fn a_photo_comes_out_upright() {
    let output = stdout(
        &[("photo.jpg", &hex(JPEG))],
        "import std.image\n\
         let photo := image.read(\"photo.jpg\")?\n\
         print(photo.text())\n\
         for ((x, y) in [(12, 3), (12, 12), (12, 20), (3, 3), (3, 12), (3, 20)]) { print(photo.pixel(x, y)) }\n",
    );
    let mut lines = output.lines();
    assert_eq!(lines.next(), Some("Image(16 x 24, RGB)"));
    let wanted = [
        [200, 30, 30],
        [30, 200, 30],
        [30, 30, 200],
        [240, 240, 240],
        [10, 10, 10],
        [120, 120, 120],
    ];
    for (line, wanted) in lines.zip(wanted) {
        let found = line.trim_matches(['[', ']']).split(", ");
        for (found, wanted) in found.zip(wanted) {
            let found: i32 = found.parse().unwrap();
            assert!((found - wanted).abs() < 40, "{output}");
        }
    }
}

#[test]
fn the_bytes_say_which_format_a_file_has() {
    let output = stdout(
        &[
            // The name plays no part.
            ("a.png", &hex(JPEG)),
            ("b", &hex(GREY_ALPHA)),
            ("c", &hex(DEEP)),
            ("d", &hex(INTERLACED)),
            ("e", b"RIFF\x10\0\0\0WAVEfmt "),
        ],
        "import std.image\n\
         function show(path : String) : void with Effects =\n\
             match image.read(path) {\n\
                 Error(e) => print(e.message()),\n\
                 p => if p.width() > 9 { print(p.text(), p.width() * p.height()) } else { print(p.text(), [p.pixel(x, y) for y in 0..p.height() for x in 0..p.width()]) },\n\
             }\n\
         for (path in [\"a.png\", \"b\", \"c\", \"d\", \"e\"]) { show(path) }\n",
    );
    assert_eq!(
        output,
        "Image(16 x 24, RGB) 384\n\
         Image(2 x 1, RGBA) [[100, 100, 100, 255], [50, 50, 50, 0]]\n\
         Image(2 x 1, RGB) [[255, 0, 128], [1, 2, 3]]\n\
         Image(3 x 3, Grey) [[0], [20], [40], [60], [80], [100], [120], [140], [160]]\n\
         the data is not a PNG, JPEG or WebP image\n"
    );
}

#[test]
fn read_png_refuses_the_other_formats() {
    let output = stdout(&[("case.png", &hex(JPEG))], REFUSAL);
    assert_eq!(output, "the data is not a PNG image\n");
}

#[test]
fn a_damaged_file_is_refused() {
    let mut broken = hex(KNOWN);
    broken[50] ^= 1;
    let output = stdout(&[("case.png", &broken)], REFUSAL);
    assert_eq!(output, "PNG: the file is damaged (zlib: bad checksum)\n");
    for (file, name) in [(KNOWN, "PNG"), (JPEG, "JPEG")] {
        let whole = hex(file);
        let output = stdout(
            &[("case", &whole[..whole.len() - 30])],
            &REFUSAL
                .replace("readPng", "read")
                .replace("case.png", "case"),
        );
        assert_eq!(output, format!("{name}: the file is cut short\n"));
    }
}

/// An app may bring Wuffs itself, as Kestrel UI does, so no name of our copy can be one of Wuffs' own.
#[test]
fn the_decoder_shares_no_name_with_wuffs() {
    let text = include_str!("../src/wuffs.c");
    let own = |line: &&str| line.starts_with("wuffs_") || line.starts_with("sizeof__wuffs_");
    assert_eq!(text.lines().find(own), None);
}

/// The C that `--emit-c` writes stands alone, with the decoder in it.
#[test]
fn the_written_c_has_the_decoder() {
    let dir = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(dir.path().join("photo.jpg"), hex(JPEG)).unwrap();
    std::fs::write(
        dir.path().join("main.kes"),
        "import std.image\nprint(image.read(\"photo.jpg\")?.text())\n",
    )
    .unwrap();
    let run = |command: &mut Command| {
        let output = command.current_dir(dir.path()).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    run(Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["build", "main.kes", "--emit-c", "main.c"]));
    let text = std::fs::read_to_string(dir.path().join("main.c")).unwrap();
    assert!(text.contains("k_wuffs_jpeg__decoder__decode_frame"));
}

#[test]
fn a_tensor_value_outside_the_unit_range_is_refused() {
    let output = stdout(
        &[],
        "import std.image\n\
         let line := match Image.fromTensor(Tensor([0.0, 1.5], shape = (1, 2, 1))) {\n\
             picture => \"decoded \" + picture.text(),\n\
             RuntimeError.Message(text) => text,\n\
             _ => \"other error\",\n\
         }\n\
         print(line)\n",
    );
    assert_eq!(
        output,
        "std.image: the tensor value 1.5 is outside 0.0 to 1.0\n"
    );
}

// Files of Google's own tools. 3x2: red, green, blue over white, (10, 20, 30) and (90, 80, 70).
const WEBP: &str = "5249464644000000574542505650384c380000002f024000002f40906db341dce6fe5ad32093b6c95f73f36f6664d236ad92bdf36fb0f31f68e491acf90e0ad9468043f70a9cd245f43f8617";

// 2x1 with transparency: (200, 100, 50, 255) and (10, 20, 30, 128).
const WEBP_ALPHA: &str =
    "5249464622000000574542505650384c160000002f010000100f700aa82bf89ec2e37f80c1838ce87f00";

// The first one, with Exif data that says that the camera was held on its side.
const WEBP_TURNED: &str = "524946467800000057454250565038580a000000080000000200000100005650384c380000002f024000002f40906db341dce6fe5ad32093b6c95f73f36f6664d236ad92bdf36fb0f31f68e491acf90e0ad9468043f70a9cd245f43f8617455849461a0000004d4d002a00000008000101120003000000010006000000000000";

// Two pictures, one after the other.
const WEBP_MOVES: &str = "52494646d200000057454250565038580a00000002000000020000010000414e494d06000000ffffffff0000414e4d4650000000000000000000020000010000640000025650384c380000002f024000002f40906db341dce6fe5ad32093b6c95f73f36f6664d236ad92bdf36fb0f31f68e491acf90e0ad9468043f70a9cd245f43f8617414e4d464e000000000000000000020000010000640000005650384c360000002f024000002f40906db341dce6fe5ad32093b68993bef36f7064d236ed3d73f36fa6f31f68e491acf90e040294b1e2814f22fa1fef00";

/// Whether libwebp is on this computer. A program without it says how to get it.
fn has_webp() -> bool {
    let source = "import std.image\n\
        match image.read(\"a.webp\") { Error(e) => print(e.message()), _ => print(\"read\") }\n";
    let output = stdout(&[("a.webp", &hex(WEBP))], source);
    let found = !output.contains("KESTREL_LIBWEBP");
    if !found {
        eprintln!("skipped: libwebp is not installed");
    }
    found
}

#[test]
fn webp_files_decode_to_exact_pixels() {
    if !has_webp() {
        return;
    }
    let whole = hex(WEBP);
    let mut broken = whole.clone();
    broken[21..30].fill(0xff);
    let output = stdout(
        &[
            ("a", &whole),
            ("b", &hex(WEBP_ALPHA)),
            ("c", &hex(WEBP_TURNED)),
            ("d", &hex(WEBP_MOVES)),
            ("e", &whole[..whole.len() - 4]),
            ("f", &whole[..12]),
            ("g", &broken),
        ],
        "import std.image\n\
         function show(path : String) : void with Effects =\n\
             match image.read(path) {\n\
                 Error(e) => print(e.message()),\n\
                 p => print(p.text(), [p.pixel(x, y) for y in 0..p.height() for x in 0..p.width()]),\n\
             }\n\
         for (path in [\"a\", \"b\", \"c\", \"d\", \"e\", \"f\", \"g\"]) { show(path) }\n",
    );
    assert_eq!(
        output,
        "Image(3 x 2, RGB) [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255], [10, 20, 30], [90, 80, 70]]\n\
         Image(2 x 1, RGBA) [[200, 100, 50, 255], [10, 20, 30, 128]]\n\
         Image(2 x 3, RGB) [[255, 255, 255], [255, 0, 0], [10, 20, 30], [0, 255, 0], [90, 80, 70], [0, 0, 255]]\n\
         WebP: the file holds an animation, which is not supported\n\
         WebP: the file is cut short\n\
         WebP: the file is cut short\n\
         WebP: the file is damaged\n"
    );
}

#[test]
fn a_webp_keeps_the_colors_and_the_transparent_parts() {
    if !has_webp() {
        return;
    }
    let output = stdout(
        &[],
        "import std.fs\n\
         import std.image\n\
         function flat(channels : Int, pixel : List[Int]) : Image or Error =\n\
             Image.of(40, 30, channels, Bytes([pixel[i % channels] for i in 0..1200 * channels])?)\n\
         function near(a : List[Int], b : List[Int]) : Bool = a.length() == b.length() && [(a[i] - b[i]).abs() for i in 0..a.length()].all(d => d < 6)\n\
         let color := flat(3, [200, 120, 40])?\n\
         let glass := flat(4, [200, 120, 40, 99])?\n\
         let grey := flat(1, [77])?\n\
         image.writeWebp(color, \"a.webp\", quality = 95)?\n\
         let back := image.read(\"a.webp\")?\n\
         print(back.text(), near(back.pixel(20, 15), [200, 120, 40]))\n\
         let clear := image.parse(image.encodeWebp(glass)?)?\n\
         print(clear.text(), near(clear.pixel(20, 15), [200, 120, 40, 99]))\n\
         let plain := image.parse(image.encodeWebp(grey)?)?\n\
         print(plain.text(), near(plain.pixel(20, 15), [77, 77, 77]))\n\
         let noise := Image.of(64, 64, 3, Bytes([(i * i / 7) % 256 for i in 0..12288])?)?\n\
         print(image.encodeWebp(noise, quality = 10)?.length() < image.encodeWebp(noise, quality = 90)?.length())\n\
         function refused(r : Bytes or Error) : void with Effects = match r { Error(e) => print(e.message()), _ => print(\"written\") }\n\
         refused(image.encodeWebp(color, quality = 0))\n\
         refused(image.encodeWebp(Image.of(16384, 1, 1, Bytes([0 for _ in 0..16384])?)?))\n",
    );
    assert_eq!(
        output,
        "Image(40 x 30, RGB) true\n\
         Image(40 x 30, RGBA) true\n\
         Image(40 x 30, RGB) true\n\
         true\n\
         std.image: the quality goes from 1 to 100, not 0\n\
         WebP: a side of an image has at most 16383 pixels\n"
    );
}

/// A program that meets no WebP picture runs without the library, and one that does gets an Error.
#[test]
fn webp_without_its_library_is_an_error_that_helps() {
    let dir = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(dir.path().join("a.webp"), hex(WEBP)).unwrap();
    std::fs::write(dir.path().join("a.png"), hex(KNOWN)).unwrap();
    std::fs::write(
        dir.path().join("main.kes"),
        "import std.image\n\
         let picture := image.read(\"a.png\")?\n\
         print(picture.text())\n\
         match image.read(\"a.webp\") { Error(e) => print(e.message()), _ => print(\"read\") }\n\
         match image.encodeWebp(picture) { Error(e) => print(e.message()), _ => print(\"written\") }\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["run", "main.kes"])
        .current_dir(dir.path())
        .env("KESTREL_LIBWEBP", "nowhere/libwebp")
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success());
    assert!(text.starts_with("Image(2 x 2, RGB)\n"), "{text}");
    assert_eq!(
        text.matches("libwebp7, Homebrew: webp").count(),
        2,
        "{text}"
    );
}
