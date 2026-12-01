//! std.image: the PNG codec and the pixel operations built on top of it.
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

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    crc ^ 0xffff_ffff
}

// Rebuilds the IHDR of a valid PNG with another depth, colour type or interlace,
// keeping the chunk valid so that only the field under test is refused.
fn patched(png: &[u8], depth: u8, colour: u8, interlace: u8) -> Vec<u8> {
    let mut out = png.to_vec();
    out[24] = depth;
    out[25] = colour;
    out[28] = interlace;
    let crc = crc32(&out[12..29]);
    out[29..33].copy_from_slice(&crc.to_be_bytes());
    out
}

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
         let parsed : Image = image.parsePng(png)?\n",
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
        "Image(4 x 1, Grey)\n[[0], [64], [128], [255]]\n[1, 4, 1]\n[0.0, 0.25098039215686274, 0.50196078431372548, 1.0]\n"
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
fn a_bad_crc_is_refused_with_its_chunk() {
    let mut broken = hex(KNOWN);
    broken[50] ^= 1;
    let output = stdout(&[("case.png", &broken)], REFUSAL);
    assert_eq!(output, "png: chunk IDAT has a bad CRC-32\n");
}

#[test]
fn a_truncated_file_is_refused() {
    let known = hex(KNOWN);
    let output = stdout(&[("case.png", &known[..known.len() - 20])], REFUSAL);
    assert_eq!(output, "png: the file ends in the middle of a chunk\n");
}

#[test]
fn an_interlaced_image_is_refused() {
    let output = stdout(&[("case.png", &patched(&hex(KNOWN), 8, 2, 1))], REFUSAL);
    assert_eq!(
        output,
        "png: an interlaced image (Adam7) is not supported\n"
    );
}

#[test]
fn a_sixteen_bit_image_is_refused() {
    let output = stdout(&[("case.png", &patched(&hex(KNOWN), 16, 2, 0))], REFUSAL);
    assert_eq!(output, "png: a bit depth of 16 is not supported\n");
}

#[test]
fn an_unsupported_colour_type_is_refused() {
    let output = stdout(&[("case.png", &patched(&hex(KNOWN), 8, 4, 0))], REFUSAL);
    assert_eq!(output, "png: colour type 4 is not supported\n");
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
