// Calls into http_runtime.c for one HTTP request. The Kestrel side in src/http.kes
// owns the arguments, the headers, the Response record and the errors a caller
// sees; this file only crosses the boundary with the transfer.
impl Emitter<'_> {
    fn http_rhs(&self, operation: &str, atoms: &[Atom], result: Ty) -> Result<String, String> {
        let args = atoms.iter().map(|atom| self.atom(atom)).collect::<Vec<_>>();
        match operation {
            // request(method, url, body, headers, timeoutMs, maxBytes) : (status, body, headers) or Error
            // requestBytes gives the body as Bytes, which share String's native form.
            "request" | "requestBytes" if args.len() == 6 => {
                let (id, success, failure, payload) = self.fallible_cases(result)?;
                let Some(Ty::Record(tuple)) = payload else {
                    return Err("An HTTP request needs a tuple result".into());
                };
                Ok(format!(
                    "(({{ int64_t status_; KString text_; KString headers_; KError error_; k_http_request({}, {}, {}, {}, {}, {}, {}, &status_, &text_, &headers_, &error_) ? k_aggregate_{id}_{success}(k_aggregate_{tuple}_tuple(status_, text_, headers_)) : k_aggregate_{id}_{failure}(error_); }}))",
                    operation == "request",
                    args[0],
                    args[1], args[2], args[3], args[4], args[5]
                ))
            }
            _ => Err(format!("Unsupported HTTP operation {operation}")),
        }
    }
}
