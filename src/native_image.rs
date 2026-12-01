// Calls into image_runtime.c for the PNG codec. The Kestrel side in
// src/image.kes owns Image, its operations and the errors a caller sees; this
// file only crosses the boundary with the codec.
impl Emitter<'_> {
    fn image_rhs(
        &self,
        operation: &str,
        atoms: &[Atom],
        result: Ty,
        at: String,
    ) -> Result<String, String> {
        let args = atoms.iter().map(|atom| self.atom(atom)).collect::<Vec<_>>();
        match operation {
            "decode" => {
                let (id, success, failure, payload) = self.fallible_cases(result)?;
                let Some(Ty::Record(tuple)) = payload else {
                    return Err("A PNG decode needs a tuple result".into());
                };
                Ok(format!(
                    "(({{ int64_t width_, height_, channels_; KString pixels_; KError error_; k_png_decode({}, &width_, &height_, &channels_, &pixels_, &error_, {at}) ? k_aggregate_{id}_{success}(k_aggregate_{tuple}_tuple(width_, height_, channels_, pixels_)) : k_aggregate_{id}_{failure}(error_); }}))",
                    args[0]
                ))
            }
            "encode" => {
                let (id, success, failure, payload) = self.fallible_cases(result)?;
                if payload != Some(Ty::String) {
                    return Err("A PNG encode needs a Bytes result".into());
                }
                Ok(format!(
                    "(({{ KString png_; KError error_; k_png_encode({}, {}, {}, {}, &png_, &error_, {at}) ? k_aggregate_{id}_{success}(png_) : k_aggregate_{id}_{failure}(error_); }}))",
                    args[0], args[1], args[2], args[3]
                ))
            }
            _ => Err(format!("Unsupported image operation {operation}")),
        }
    }
}
