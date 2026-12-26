// Calls into image_runtime.c, and the build of the decoder behind it. The Kestrel side in
// src/image.kes owns Image, its operations and the errors a caller sees.

/// The part of std.image in the program. `alone` puts the decoder in too; otherwise the program
/// links the object of `image_codec`.
fn image_runtime(alone: bool) -> String {
    let codec = if alone {
        image_codec_source("static")
    } else {
        "extern int k_image_codec(const uint8_t *data, size_t length, int64_t *width_value, \
         int64_t *height_value, int64_t *channels_value, uint8_t **pixels_value, char message[160], \
         void *const webp[2]);\n\
         extern int k_image_write(const uint8_t *pixels, int64_t width, int64_t height, \
         int64_t channels, int64_t quality, uint8_t **bytes, size_t *length, char message[160]);\n"
            .to_owned()
    };
    codec + include_str!("image_runtime.c")
}

/// Wuffs and stb_image_write with the formats that `std.image` has, and the wrapper around it as one function with this linkage.
fn image_codec_source(linkage: &str) -> String {
    let mut text = String::from(
        "#include <stdio.h>\n#define WUFFS_IMPLEMENTATION\n#define WUFFS_CONFIG__STATIC_FUNCTIONS\n#define WUFFS_CONFIG__MODULES\n",
    );
    for module in "ADLER32 BASE CRC32 DEFLATE JPEG PNG ZLIB".split(' ') {
        writeln!(text, "#define WUFFS_CONFIG__MODULE__{module}").unwrap();
    }
    text += include_str!("wuffs.c");
    text += "\n#define STB_IMAGE_WRITE_IMPLEMENTATION\n#define STB_IMAGE_WRITE_STATIC\n#define STBI_WRITE_NO_STDIO\n";
    text += include_str!("stb_image_write.h");
    writeln!(text, "#define K_CODEC_API {linkage}").unwrap();
    text + include_str!("image_codec.c")
}

/// The object of the decoder, for a program that links it.
fn image_codec(folder: &Path) -> Result<PathBuf, String> {
    let mut command = clang_command();
    command
        .args(["-std=c11", "-O2", "-w"])
        .args(thread_flags())
        .args(sanitizer_flags());
    if cfg!(windows) && !mingw() {
        command.arg("-D_CRT_SECURE_NO_WARNINGS");
    }
    objects::object("image", &image_codec_source(""), command, folder)
}

impl Emitter<'_> {
    fn image_rhs(
        &self,
        operation: &str,
        atoms: &[Atom],
        result: Ty,
    ) -> Result<String, String> {
        let args = atoms
            .iter()
            .map(|atom| self.atom(atom))
            .collect::<Vec<_>>()
            .join(", ");
        match operation {
            "decode" => {
                let (id, success, failure, payload) = self.fallible_cases(result)?;
                let Some(Ty::Record(tuple)) = payload else {
                    return Err("An image decode needs a tuple result".into());
                };
                Ok(format!(
                    "(({{ int64_t width_, height_, channels_; KString pixels_; KError error_; k_image_decode({args}, &width_, &height_, &channels_, &pixels_, &error_) ? k_aggregate_{id}_{success}(k_aggregate_{tuple}_tuple(width_, height_, channels_, pixels_)) : k_aggregate_{id}_{failure}(error_); }}))"
                ))
            }
            "encode" => {
                let (id, success, failure, payload) = self.fallible_cases(result)?;
                if payload != Some(Ty::String) {
                    return Err("An image encode needs a Bytes result".into());
                }
                Ok(format!(
                    "(({{ KString file_; KError error_; k_image_encode({args}, &file_, &error_) ? k_aggregate_{id}_{success}(file_) : k_aggregate_{id}_{failure}(error_); }}))"
                ))
            }
            "grey" | "crop" | "flip" | "resize" => Ok(format!("k_image_{operation}({args})")),
            _ => Err(format!("Unsupported image operation {operation}")),
        }
    }
}
